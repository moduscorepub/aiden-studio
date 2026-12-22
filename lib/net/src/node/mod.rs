//! The node runtime and its vocabulary.
//!
//! The runtime (feature `server`, as it binds a serving endpoint with the
//! node's key): `Net` binds a node's endpoint (direct UDP, and the relay
//! link) behind one pre-authentication gate, hands the connections it admits to
//! the `Listener` that claims their protocol, and dials peers through a pool
//! of connections (`PeerConn`) that `Link`s keep up.
//!
//! The vocabulary: the port it binds by default, the close codes on its
//! connections, per-protocol stream limits ([`ProtocolOpts`]) and its errors
//! ([`NetError`], [`WayError`], [`ListenError`]).

#[cfg(feature = "server")]
mod claim;
#[cfg(feature = "server")]
mod link;
#[cfg(feature = "server")]
mod net;
#[cfg(feature = "server")]
mod pool;

use std::{io, sync::Arc, time::Duration};

use aiden_i18n::tr;

#[cfg(feature = "server")]
pub use self::{
	claim::Listener,
	link::Link,
	net::{Net, NetConfig},
	pool::PeerConn,
};
use crate::{NodeId, Way};

/// The UDP port a mesh node binds by default, beside Aiden's 8376 so the two
/// run side by side.
pub const DEFAULT_MESH_PORT: u16 = 8377;

/// QUIC application close codes on a node's connections: what a dialer
/// reads from the close to tell a refusal from a restart.
///
/// No connection is closed as a duplicate: when two nodes dial each other
/// at once both connections stay, each carrying its dialer's requests (a
/// node pools only the connections it dialed).
pub mod close {
	/// Refused: [`Admit::Refuse`](crate::Admit::Refuse), or the source is
	/// rate-limited. Reason `denied`.
	pub const DENIED: u32 = 1;
	/// The node is restarting or shutting down; reconnect. Reason
	/// `restarting`.
	pub const RESTARTING: u32 = 3;
	/// The node declares the protocol but nothing serves it now (a role
	/// that is off). Reason `not serving`.
	pub const NOT_SERVING: u32 = 5;
	/// The protocol's listener has too many connections it has not taken
	/// yet; retry with backoff. Reason `busy`.
	pub const BUSY: u32 = 6;
}

/// Stream limits for one protocol's connections, set on each connection
/// when it is admitted, so they differ per protocol on one endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolOpts {
	/// How many bidirectional streams the peer may have open toward this
	/// node at once.
	pub bidi: u32,
	/// How many unidirectional streams the peer may have open toward this
	/// node at once.
	pub uni:  u32,
}

impl Default for ProtocolOpts {
	/// QUIC's usual 100 of each.
	fn default() -> Self {
		Self { bidi: 100, uni: 100 }
	}
}

/// Why a node cannot claim a protocol to serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ListenError {
	/// The protocol is not among those the node declared when it bound:
	/// TLS does not offer it, so no peer could connect for it.
	#[error("{}", tr!("listen.not_declared"))]
	NotDeclared,
	/// A live listener holds the protocol; drop or close it first.
	#[error("{}", tr!("listen.already_claimed"))]
	AlreadyClaimed,
	/// The node is shut down.
	#[error("{}", tr!("listen.closed"))]
	Closed,
}

/// Why a connection to a peer could not be had.
///
/// `Clone`: one failed dial answers every caller that waited on it.
#[derive(Clone, Debug, thiserror::Error)]
pub enum NetError {
	/// The peer book has no way to the node.
	#[error("{}", tr!("connect.no_ways"))]
	NoWays,
	/// Every way failed; what each one did, in the order they were tried.
	#[error("{}", tr!("connect.unreachable", count = .tried.len()))]
	Unreachable {
		/// Each way tried and why it failed.
		tried: Vec<(Way, WayError)>,
	},
	/// The peer refused the connection ([`close::DENIED`]): not admitted,
	/// or rate-limited.
	#[error("{}", tr!("connect.refused", reason = .reason))]
	Refused {
		/// The reason the peer gave.
		reason: String,
	},
	/// This node is shut down.
	#[error("{}", tr!("connect.closed"))]
	Closed,
	/// The peer declares the protocol but does not serve it now
	/// ([`close::NOT_SERVING`]): the role behind it is off there.
	#[error("{}", tr!("connect.not_serving", alpn = .alpn.escape_ascii().to_string()))]
	NotServing {
		/// The protocol.
		alpn: &'static [u8],
	},
	/// The peer does not speak the protocol at all: TLS found no common
	/// ALPN.
	#[error("{}", tr!("connect.no_protocol", alpn = .alpn.escape_ascii().to_string()))]
	NoProtocol {
		/// The protocol.
		alpn: &'static [u8],
	},
	/// The peer's listener for the protocol is full ([`close::BUSY`]);
	/// retry with backoff.
	#[error("{}", tr!("connect.busy", alpn = .alpn.escape_ascii().to_string()))]
	Busy {
		/// The protocol.
		alpn: &'static [u8],
	},
}

/// Why one way to a peer failed.
///
/// `Clone` (errors without it are shared): one failed dial answers every
/// caller that waited on it.
#[derive(Clone, Debug, thiserror::Error)]
pub enum WayError {
	/// The way's host name did not resolve.
	#[error("{}", tr!("way.resolve", host = .host))]
	Resolve {
		/// The name.
		host:  String,
		/// The resolver's error.
		#[source]
		error: Arc<io::Error>,
	},
	/// This node could not make the TLS configuration for the dial (its
	/// key was refused).
	#[error("{}", tr!("way.tls"))]
	Tls(#[source] Arc<io::Error>),
	/// QUIC refused to start the connection (an address it cannot send
	/// to, no endpoint for the address family).
	#[error("{}", tr!("way.connect"))]
	Connect(#[from] noq::ConnectError),
	/// The handshake or the connection failed (no answer, refused, TLS).
	#[error("{}", tr!("way.connection"))]
	Connection(#[from] noq::ConnectionError),
	/// The relay could not route to the node (no relay, the relay
	/// unreachable, the node not linked to it).
	#[error("{}", tr!("way.relay"))]
	Relay(#[source] crate::relay::RelayError),
	/// Whoever answered holds another key.
	#[error("{}", tr!("way.wrong_key", seen = .seen, expected = .expected.to_string()))]
	WrongKey {
		/// The node dialed.
		expected: NodeId,
		/// The fingerprint of the key that answered.
		seen:     String,
	},
	/// No answer within the dial deadline.
	#[error("{}", tr!("way.timeout", duration = format!("{:?}", .0)))]
	Timeout(Duration),
}
