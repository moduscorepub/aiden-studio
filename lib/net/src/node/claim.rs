//! Serving protocols: the claims a node's [`Listener`]s hold, at most one
//! per declared protocol, and how a connection the node admitted reaches
//! the listener of its protocol (or is closed: nothing serves the protocol
//! now, or its listener's backlog is full).

use std::{collections::HashMap, sync::Arc, time::Duration};

use parking_lot::Mutex;

use super::{
	ListenError, ProtocolOpts, close,
	link::{Hub, WeakConn},
	net::{Net, Turned},
	pool::{PeerConn, READY},
};
use crate::Conn;

/// How long a listener waits to open the ready stream on a connection it
/// hands out: a dialer that allows no stream from the listener is closed
/// rather than holding up the listener.
const SIGNAL: Duration = Duration::from_secs(1);
/// How many delivered connections a listener remembers before it first
/// forgets the closed ones.
const PRUNE_AT: usize = 16;

/// The protocols a node declares, and who serves which.
pub(super) struct Claims {
	/// The protocols TLS offers, in order of preference.
	pub(super) declared: Vec<&'static [u8]>,
	/// The live claims, by protocol.
	by_alpn:             HashMap<&'static [u8], Claim>,
	/// Whether the node shut down: nothing is claimed any more.
	pub(super) closed:   bool,
	/// The id of the last claim.
	last_id:             u64,
}

/// A protocol's claim: where its admitted connections go.
struct Claim {
	/// Which claim (a listener releases its own only).
	id:      u64,
	/// The stream limits set on each connection delivered.
	opts:    ProtocolOpts,
	/// The listener's backlog.
	sender:  flume::Sender<PeerConn>,
	/// The backlog's other end, to close what the listener never took when
	/// the node shuts down.
	backlog: flume::Receiver<PeerConn>,
}

impl Claims {
	/// No claims on `declared`.
	pub(super) fn new(declared: Vec<&'static [u8]>) -> Self {
		Self { declared, by_alpn: HashMap::new(), closed: false, last_id: 0 }
	}

	/// The declared protocol `alpn`, as the static name the node declared.
	pub(super) fn declared(&self, alpn: &[u8]) -> Option<&'static [u8]> {
		self
			.declared
			.iter()
			.copied()
			.find(|declared| *declared == alpn)
	}

	/// Hands `conn`, admitted, to the listener of its protocol, with that
	/// protocol's stream limits. Closes it when nothing serves the protocol
	/// ([`close::NOT_SERVING`]) or the backlog is full ([`close::BUSY`]).
	pub(super) fn deliver(&self, conn: PeerConn) -> Result<(), Turned> {
		let Some(claim) = self.by_alpn.get(conn.alpn) else {
			conn.close(close::NOT_SERVING, b"not serving");
			return Err(Turned::NotServing);
		};
		limit(&conn.conn, claim.opts);
		match claim.sender.try_send(conn) {
			Ok(()) => Ok(()),
			Err(flume::TrySendError::Full(conn)) => {
				conn.close(close::BUSY, b"busy");
				Err(Turned::Busy)
			},
			Err(flume::TrySendError::Disconnected(conn)) => {
				conn.close(close::NOT_SERVING, b"not serving");
				Err(Turned::NotServing)
			},
		}
	}

	/// Ends every claim (the node shuts down or is gone): pending accepts
	/// end, later claims fail. Returns the connections no listener took.
	pub(super) fn close_all(&mut self) -> Vec<PeerConn> {
		self.closed = true;
		self
			.by_alpn
			.drain()
			.flat_map(|(_, claim)| claim.backlog.drain().collect::<Vec<_>>())
			.collect()
	}
}

/// Sets how many streams the peer may open on `conn` at once.
pub(super) fn limit(conn: &Conn, opts: ProtocolOpts) {
	conn.set_stream_limits(opts.bidi, opts.uni);
}

/// A node serving one protocol ([`Net::listen`]): the connections admitted
/// for it arrive here, in order, up to the node's backlog of them.
///
/// The claim is the listener's alone until it is dropped or closed, so a
/// role behind a protocol turns off by dropping its listener and on again
/// by listening anew. Dropping it releases the claim at once and closes
/// the connections it never took ([`close::NOT_SERVING`], their dialers
/// get [`NetError::NotServing`](crate::NetError::NotServing)); the ones it
/// took stay open, the role's to drain. [`Listener::close`] closes those
/// too.
pub struct Listener {
	/// The protocol.
	alpn:      &'static [u8],
	/// The claim.
	id:        u64,
	/// The backlog.
	backlog:   flume::Receiver<PeerConn>,
	/// The node's claims.
	claims:    Arc<Mutex<Claims>>,
	/// Where taken connections are announced and watched.
	hub:       Arc<Hub>,
	/// The connections taken, to close on [`Listener::close`].
	delivered: Vec<WeakConn>,
	/// How many `delivered` may hold before the closed ones are forgotten.
	prune_at:  usize,
	/// Whether the claim is released.
	released:  bool,
}

impl Listener {
	/// The protocol it serves.
	pub const fn alpn(&self) -> &'static [u8] {
		self.alpn
	}

	/// The next connection admitted for the protocol, its dialer told it is
	/// taken (the ready signal its connect waits for). `None` once the node
	/// shut down.
	pub async fn accept(&mut self) -> Option<PeerConn> {
		loop {
			let conn = self.backlog.recv_async().await.ok()?;
			if self.claims.lock().closed {
				conn.close(close::RESTARTING, b"restarting");
				return None;
			}
			if !matches!(tokio::time::timeout(SIGNAL, signal(&conn.conn)).await, Ok(true)) {
				conn.close(0, b"no ready stream");
				continue;
			}
			self.remember(&conn);
			self.hub.watch(&conn);
			return Some(conn);
		}
	}

	/// Releases the claim (as dropping the listener does) and closes every
	/// connection it took that is still open with `code` and `reason`
	/// (the embedding daemon's role after it drained them: `3 restarting`,
	/// say). Returns once they are closed.
	pub async fn close(mut self, code: u32, reason: &[u8]) {
		self.release();
		let delivered: Vec<Conn> = self
			.delivered
			.drain(..)
			.filter_map(|conn| conn.upgrade())
			.collect();
		for conn in &delivered {
			conn.close(code, reason);
		}
		for conn in &delivered {
			conn.closed().await;
		}
	}

	/// Keeps `conn` among the connections taken, forgetting closed ones
	/// once there are twice as many as at the last look.
	fn remember(&mut self, conn: &PeerConn) {
		if self.delivered.len() >= self.prune_at {
			self.delivered.retain(|weak| {
				weak
					.upgrade()
					.is_some_and(|conn| conn.close_reason().is_none())
			});
			self.prune_at = (self.delivered.len() * 2).max(PRUNE_AT);
		}
		self.delivered.push(WeakConn::of(&conn.conn));
	}

	/// Releases the claim once, and closes what the backlog still holds
	/// ([`close::NOT_SERVING`]).
	fn release(&mut self) {
		if !std::mem::replace(&mut self.released, true) {
			let mut claims = self.claims.lock();
			if claims
				.by_alpn
				.get(self.alpn)
				.is_some_and(|claim| claim.id == self.id)
			{
				claims.by_alpn.remove(self.alpn);
			}
		}
		for conn in self.backlog.drain() {
			conn.close(close::NOT_SERVING, b"not serving");
		}
	}
}

impl Drop for Listener {
	fn drop(&mut self) {
		self.release();
	}
}

/// Tells the dialer of `conn` that its connection is taken: [`READY`] on
/// the first stream this side opens. `false` when the connection is gone.
async fn signal(conn: &Conn) -> bool {
	let Ok(mut stream) = conn.open_uni().await else {
		return false;
	};
	stream.write_all(&[READY]).await.is_ok() && stream.finish().is_ok()
}

impl Net {
	/// Claims `alpn` to serve it with `opts`' stream limits: the
	/// connections the node admits for it from now on go to the returned
	/// [`Listener`] (see there for how the claim ends).
	///
	/// # Errors
	/// [`ListenError::NotDeclared`] when the node did not declare `alpn`
	/// (at bind, or with [`Net::declare`]); [`ListenError::AlreadyClaimed`]
	/// while a listener holds it; [`ListenError::Closed`] once the node shut
	/// down.
	pub fn listen(&self, alpn: &'static [u8], opts: ProtocolOpts) -> Result<Listener, ListenError> {
		let mut claims = self.0.claims.lock();
		if claims.closed {
			return Err(ListenError::Closed);
		}
		let Some(alpn) = claims.declared(alpn) else {
			return Err(ListenError::NotDeclared);
		};
		if claims.by_alpn.contains_key(alpn) {
			return Err(ListenError::AlreadyClaimed);
		}
		let (sender, backlog) = flume::bounded(self.0.backlog);
		claims.last_id += 1;
		let id = claims.last_id;
		let claim = Claim { id, opts, sender, backlog: backlog.clone() };
		claims.by_alpn.insert(alpn, claim);
		drop(claims);
		Ok(Listener {
			alpn,
			id,
			backlog,
			claims: Arc::clone(&self.0.claims),
			hub: Arc::clone(&self.0.hub),
			delivered: Vec::new(),
			prune_at: PRUNE_AT,
			released: false,
		})
	}

	/// The protocols a listener holds now, in declared order.
	pub fn claimed(&self) -> Vec<&'static [u8]> {
		let claims = self.0.claims.lock();
		claims
			.declared
			.iter()
			.copied()
			.filter(|alpn| claims.by_alpn.contains_key(alpn))
			.collect()
	}

	/// The protocols the node declares (TLS offers them; each may be
	/// claimed), in order of preference.
	pub fn declared(&self) -> Vec<&'static [u8]> {
		self.0.claims.lock().declared.clone()
	}
}

/// The listener lifecycle on real nodes over loopback QUIC: one test per
/// row of the claim table (listen, drop, close, shutdown; dials to an
/// unclaimed, an undeclared and a full protocol).
#[cfg(test)]
mod tests {
	use std::net::{Ipv4Addr, SocketAddr};

	use super::*;
	use crate::{
		ConnectionError, NetConfig, NetError, NodeKey, Way,
		infra::Infra,
		testing::{AllowAll, StaticBook, mesh},
	};

	/// A protocol the test nodes declare.
	const A: &[u8] = b"test/a";
	/// Another one.
	const B: &[u8] = b"test/b";
	/// One they do not declare.
	const UNDECLARED: &[u8] = b"test/undeclared";
	/// How long any step of a test may take before it counts as hung.
	const BOUND: Duration = Duration::from_secs(10);

	/// `what`, which must finish within [`BOUND`].
	async fn within<T>(what: impl Future<Output = T>) -> T {
		tokio::time::timeout(BOUND, what)
			.await
			.expect("finished in time")
	}

	/// A node on loopback declaring `alpns`, with a backlog of `backlog`.
	fn node(alpns: &[&'static [u8]], backlog: usize) -> Net {
		let key = NodeKey::generate_ephemeral().expect("key");
		let book = Arc::new(StaticBook::default());
		let mut cfg = NetConfig::new(key, alpns.to_vec(), book, Arc::new(AllowAll));
		cfg.infra = Infra::none();
		cfg.direct = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
		cfg.listen_backlog = backlog;
		Net::bind(cfg).expect("bind")
	}

	/// A byte from `from`'s side of a fresh stream reaches `to`.
	async fn talk(from: &PeerConn, to: &PeerConn) {
		let mut sent = within(from.open_stream()).await.expect("open a stream");
		sent.send.write_all(b"x").await.expect("write");
		let mut got = within(to.accept_stream()).await.expect("accept the stream");
		let mut byte = [0_u8];
		within(got.recv.read_exact(&mut byte)).await.expect("read");
		assert_eq!(byte, *b"x");
	}

	/// The application close a connection ended with.
	async fn closed_with(conn: &PeerConn) -> (u32, Vec<u8>) {
		match within(conn.closed()).await {
			ConnectionError::ApplicationClosed(close) => {
				let code = u32::try_from(close.error_code.into_inner()).expect("a u32 code");
				(code, close.reason.to_vec())
			},
			other => panic!("not closed by the application: {other}"),
		}
	}

	#[tokio::test]
	async fn a_protocol_has_one_claim_until_its_listener_drops() {
		let nets = mesh(1, &[A, B]);
		let net = &nets[0];
		let held = net.listen(A, ProtocolOpts::default()).expect("first claim");
		assert_eq!(held.alpn(), A);
		let again = net.listen(A, ProtocolOpts::default()).err();
		assert_eq!(again, Some(ListenError::AlreadyClaimed));
		assert_eq!(net.claimed(), [A], "the first claim is untouched");
		let other = net
			.listen(B, ProtocolOpts::default())
			.expect("another protocol");
		assert_eq!(net.claimed(), [A, B]);
		drop(held);
		assert_eq!(net.claimed(), [B], "dropping releases at once");
		let back = net
			.listen(A, ProtocolOpts::default())
			.expect("listen after a drop");
		assert_eq!(back.alpn(), A);
		drop(other);
		assert_eq!(net.declared(), [A, B]);
	}

	#[tokio::test]
	async fn only_a_declared_protocol_of_a_running_node_is_claimed() {
		let nets = mesh(2, &[A]);
		let (a, b) = (&nets[0], &nets[1]);
		let refused = b.listen(UNDECLARED, ProtocolOpts::default()).err();
		assert_eq!(refused, Some(ListenError::NotDeclared));
		let mut listener = b.listen(A, ProtocolOpts::default()).expect("claim");
		let (dialed, taken) = tokio::join!(a.connect(b.id(), A), listener.accept());
		let (dialed, _taken) = (dialed.expect("connected"), taken.expect("delivered"));
		let pending = tokio::spawn(async move { listener.accept().await.is_none() });
		within(b.shutdown()).await;
		assert!(within(pending).await.expect("join"), "a pending accept ends at shutdown");
		assert_eq!(b.listen(A, ProtocolOpts::default()).err(), Some(ListenError::Closed));
		let (code, reason) = closed_with(&dialed).await;
		assert_eq!((code, &reason[..]), (close::RESTARTING, &b"restarting"[..]));
		let after = within(b.connect(a.id(), A)).await.expect_err("shut down");
		assert!(matches!(after, NetError::Closed), "{after}");
	}

	#[tokio::test]
	async fn a_dial_to_an_unclaimed_protocol_is_not_served_and_to_an_undeclared_one_not_spoken() {
		let nets = mesh(2, &[A]);
		let (a, b) = (&nets[0], &nets[1]);
		let unclaimed = within(a.connect(b.id(), A))
			.await
			.expect_err("nothing serves A");
		assert!(matches!(unclaimed, NetError::NotServing { alpn } if alpn == A), "{unclaimed}");
		let undeclared = within(a.connect(b.id(), UNDECLARED))
			.await
			.expect_err("b does not speak it");
		assert!(
			matches!(undeclared, NetError::NoProtocol { alpn } if alpn == UNDECLARED),
			"{undeclared}"
		);
		// Claimed now, the protocol is served to the next dial.
		let mut listener = b.listen(A, ProtocolOpts::default()).expect("claim");
		let (dialed, taken) = tokio::join!(a.connect(b.id(), A), listener.accept());
		assert_eq!(dialed.expect("connected").peer().node, b.id());
		assert_eq!(taken.expect("delivered").peer().node, a.id());
	}

	#[tokio::test]
	async fn a_taken_connection_outlives_its_listener_and_close_ends_its_own() {
		let nets = mesh(2, &[A]);
		let (a, b) = (&nets[0], &nets[1]);
		let mut first = b.listen(A, ProtocolOpts::default()).expect("claim");
		let (dialed, taken) = tokio::join!(a.connect(b.id(), A), first.accept());
		let (kept, kept_there) = (dialed.expect("connected"), taken.expect("delivered"));
		drop(first);
		talk(&kept, &kept_there).await;
		assert!(kept.close_reason().is_none(), "dropping the listener leaves it open");

		let mut second = b
			.listen(A, ProtocolOpts::default())
			.expect("listen after a drop");
		let way = Way::from(b.local_addr().expect("address"));
		let (dialed, taken) = tokio::join!(a.dial(&way, Some(b.id()), A), second.accept());
		let (ended, ended_there) = (dialed.expect("dialed"), taken.expect("delivered"));
		talk(&ended_there, &ended).await;
		within(second.close(close::RESTARTING, b"restarting")).await;
		let (code, reason) = closed_with(&ended).await;
		assert_eq!((code, &reason[..]), (close::RESTARTING, &b"restarting"[..]));
		talk(&kept, &kept_there).await;
		assert!(kept.close_reason().is_none(), "another listener's connection stays open");
	}

	#[tokio::test]
	async fn a_full_backlog_turns_the_next_dial_away_busy() {
		let a = node(&[A], 128);
		let b = node(&[A], 1);
		let mut listener = b.listen(A, ProtocolOpts::default()).expect("claim");
		let way = Way::from(b.local_addr().expect("address"));
		let dial = || {
			let (a, way, id) = (a.clone(), way.clone(), b.id());
			tokio::spawn(async move { a.dial(&way, Some(id), A).await })
		};
		let (mut one, mut two) = (dial(), dial());
		// One waits in the backlog for the listener, the other finds it full.
		let (busy, first) = within(async {
			tokio::select! {
				done = &mut one => (done, true),
				done = &mut two => (done, false),
			}
		})
		.await;
		let waiting = if first { two } else { one };
		let busy = busy.expect("join").expect_err("the backlog was full");
		assert!(matches!(busy, NetError::Busy { alpn } if alpn == A), "{busy}");
		let taken = within(listener.accept()).await.expect("the waiting one");
		let dialed = within(waiting).await.expect("join").expect("taken at last");
		assert_eq!(taken.peer().node, a.id());
		talk(&dialed, &taken).await;
		// Dropped with nothing waiting, the protocol is unclaimed again.
		drop(listener);
		let unclaimed = within(a.dial(&way, Some(b.id()), A))
			.await
			.expect_err("unclaimed");
		assert!(matches!(unclaimed, NetError::NotServing { .. }), "{unclaimed}");
	}

	#[tokio::test]
	async fn dropping_a_listener_closes_what_it_never_took_as_not_serving() {
		let a = node(&[A], 128);
		let b = node(&[A], 128);
		let listener = b.listen(A, ProtocolOpts::default()).expect("claim");
		let way = Way::from(b.local_addr().expect("address"));
		let (a2, way2, id) = (a.clone(), way.clone(), b.id());
		let waiting = tokio::spawn(async move { a2.dial(&way2, Some(id), A).await });
		// The dial is admitted into the backlog, then its listener goes.
		within(async {
			while b
				.0
				.claims
				.lock()
				.by_alpn
				.get(A)
				.is_some_and(|claim| claim.backlog.is_empty())
			{
				tokio::time::sleep(Duration::from_millis(5)).await;
			}
		})
		.await;
		drop(listener);
		let error = within(waiting)
			.await
			.expect("join")
			.expect_err("never taken");
		assert!(matches!(error, NetError::NotServing { alpn } if alpn == A), "{error}");
	}

	#[tokio::test]
	async fn a_protocol_declared_after_bind_is_offered_and_served() {
		let nets = mesh(2, &[A]);
		let (a, b) = (&nets[0], &nets[1]);
		assert_eq!(b.listen(B, ProtocolOpts::default()).err(), Some(ListenError::NotDeclared));
		b.declare(B).expect("declare");
		b.declare(B).expect("declaring twice is fine");
		assert_eq!(b.declared(), [A, B]);
		let mut listener = b.listen(B, ProtocolOpts::default()).expect("claim");
		let (dialed, taken) = tokio::join!(a.connect(b.id(), B), listener.accept());
		let (dialed, taken) = (dialed.expect("connected"), taken.expect("delivered"));
		assert_eq!(dialed.alpn(), B);
		talk(&dialed, &taken).await;
	}

	#[tokio::test]
	async fn the_pool_hands_out_one_connection_per_peer_and_protocol() {
		let nets = mesh(2, &[A]);
		let (a, b) = (&nets[0], &nets[1]);
		let mut listener = b.listen(A, ProtocolOpts::default()).expect("claim");
		let (first, taken) = tokio::join!(a.connect(b.id(), A), listener.accept());
		let (first, _taken) = (first.expect("connected"), taken.expect("delivered"));
		let again = within(a.connect(b.id(), A)).await.expect("pooled");
		assert!(Arc::ptr_eq(&first.peer, &again.peer), "the same connection");
		assert_eq!(a.connections().len(), 1);
		assert_eq!(b.connections().len(), 1);
	}
}
