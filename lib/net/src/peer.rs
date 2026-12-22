//! Peers: who a connection reaches ([`PeerInfo`]), the two seams a node
//! runtime consults about them ([`PeerBook`] for where to dial,
//! [`Admission`] for who may connect), and what it reports about them
//! ([`PeerEvent`], [`ConnInfo`], [`LinkState`]).
//!
//! The runtime stores no membership. The embedding daemon implements both
//! seams over its own records (members, presence, join tickets, grants);
//! [`crate::testing`] has static ones for tests and a dev mesh.

use std::{net::SocketAddr, time::Duration};

use noq::ConnectionError;

use crate::{Network, NodeId, PathKind, Way};

/// The peer at the other end of a connection, as the TLS handshake proved
/// it and the path shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
	/// The peer, proven by the handshake: the key of the certificate it
	/// presented (hybrid, or a legacy Ed25519 one).
	pub node:    NodeId,
	/// The legacy Ed25519 node that vouched for the peer's hybrid key in
	/// its certificate (a valid alias, before the cutoff): the same peer,
	/// as those that knew it before the hybrid keys know it. A dial of
	/// that id reached this peer; records of that id are this peer's, to
	/// re-key to [`PeerInfo::node`].
	pub alias:   Option<NodeId>,
	/// The way the connection took. Dialed: the way that won the race.
	/// Accepted: [`Way::Direct`] to the peer's address, or [`Way::Relay`]
	/// when it came through the relay.
	pub way:     Way,
	/// How its packets travel.
	pub path:    PathKind,
	/// The peer's UDP address on a direct path; `None` through the relay.
	pub addr:    Option<SocketAddr>,
	/// The private network the direct path runs over (Tailscale, Cloudflare
	/// Mesh), as this host's interfaces show it; `None` on the LAN, the
	/// Internet and through the relay.
	pub network: Option<Network>,
}

/// Where to dial a node: the runtime asks for a node's ways on every dial
/// that has no live pooled connection, and reports which way won.
///
/// Implemented by the embedding daemon over its membership and presence
/// records; it is read per dial, so the implementation keeps its view
/// current itself (there is no change notification). Both methods run on
/// the dialing task and must not block: answer from memory.
pub trait PeerBook: Send + Sync + 'static {
	/// The ways to `node`, most preferred first. Empty for a node it does
	/// not know, which fails the dial with [`NetError::NoWays`].
	///
	/// [`NetError::NoWays`]: crate::NetError::NoWays
	fn ways(&self, node: &NodeId) -> Vec<Way>;

	/// `way` reached `node`: the runtime races it first next time anyway,
	/// and an implementation may remember it (put it first in
	/// [`ways`](Self::ways)) across restarts. The default remembers nothing.
	fn reached(&self, _node: &NodeId, _way: &Way) {}
}

/// Who may connect, per protocol: called for every incoming connection
/// after the TLS handshake proved the peer and before any listener sees
/// it, once per (connection, ALPN).
///
/// Implemented by the embedding daemon: members on every protocol they are
/// granted, and whatever its enrolment needs. A node that is not yet a
/// member (a device joining with a ticket) is the implementor's decision:
/// it receives the ALPN, so it may [`Admit::Accept`] non-members on its
/// join protocol alone and check their ticket in that protocol's handler.
///
/// Called on the accepting task: it must not block (answer from memory).
pub trait Admission: Send + Sync + 'static {
	/// Whether `peer` may use protocol `alpn`.
	fn admit(&self, peer: &PeerInfo, alpn: &[u8]) -> Admit;
}

/// An [`Admission`] decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
	/// Hand the connection to the protocol's listener.
	Accept,
	/// Close it with [`close::DENIED`](crate::close::DENIED); the failure
	/// counts toward the peer's rate limit.
	Refuse,
}

/// A change in a connection to a peer on one protocol, broadcast to every
/// event receiver of the node.
///
/// Events are per (node, ALPN): one QUIC connection carries one protocol,
/// so a peer with three protocols up sends three `Connected`. A consumer
/// that tracks node reachability filters on its own ALPN.
///
/// Delivery is best effort: the broadcast holds 1024 events, and a
/// receiver that falls behind gets `Lagged` and resyncs from the node's
/// connection list ([`ConnInfo`]).
#[derive(Clone, Debug)]
pub struct PeerEvent {
	/// The peer.
	pub node: NodeId,
	/// The protocol of the connection.
	pub alpn: &'static [u8],
	/// What happened.
	pub kind: PeerEventKind,
}

/// What happened to a connection ([`PeerEvent`]).
///
/// Two signals of trouble, on two time scales:
/// - [`Stalled`](Self::Stalled) fires when nothing has arrived for the stall
///   window, 3.0 to 3.5 s with keep-alives every second. It is the fast
///   reachability signal; the connection may still recover.
/// - [`Lost`](Self::Lost) fires when the connection is gone: closed by either
///   side, or silent for the whole idle timeout (30 s by default).
#[derive(Clone, Debug)]
pub enum PeerEventKind {
	/// A connection came up, dialed or accepted.
	Connected {
		/// The way it took.
		way:  Way,
		/// Its path at handshake.
		path: PathKind,
	},
	/// Nothing arrived for the stall window.
	Stalled,
	/// Packets arrive again after [`Stalled`](Self::Stalled).
	Resumed,
	/// The connection moved to another path: to a direct one that
	/// validated, or back to the relay when the direct one fell silent.
	PathChanged {
		/// The path carrying it now.
		path: PathKind,
		/// The peer's address on it (`None` through the relay).
		addr: Option<SocketAddr>,
	},
	/// The connection is closed.
	Lost {
		/// Why: the idle timeout, a close by either side (with its code), a
		/// reset.
		error: ConnectionError,
	},
}

/// One live connection, for status and diagnostics (`doctor`): which peer,
/// over which way and network, on which protocol, how far away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnInfo {
	/// The peer and the way, path and network of the connection when it
	/// came up.
	pub peer: PeerInfo,
	/// Its protocol.
	pub alpn: &'static [u8],
	/// The current round-trip estimate, once there is one.
	pub rtt:  Option<Duration>,
	/// The path carrying it now.
	pub path: PathKind,
}

/// Where a maintained link to a peer stands, as its watchers see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
	/// Dialing, first time or after a loss.
	Connecting,
	/// Up.
	Connected,
	/// Up, but nothing arrived for the stall window (see
	/// [`PeerEventKind::Stalled`]); the link asks the endpoint to recheck
	/// its paths and keeps waiting.
	Stalled,
	/// Down; the next dial starts in `retry_in` (backoff, 0 to 2 s).
	Lost {
		/// Time until the next attempt.
		retry_in: Duration,
	},
}
