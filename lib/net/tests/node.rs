//! The node runtime end to end on loopback: nodes that name each other on
//! every protocol, admission and the limiter in front of the listeners,
//! and connects that share one handshake.
//!
//! Run: `cargo test -p aiden-net --features testing --test node --
//! --nocapture` (timings print as `MEASURE <name>=<value>`).

mod support;

use std::{
	collections::HashSet,
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_net::{
	Admission, Admit, Listener, Net, NetError, NodeId, NodeKey, PathStats, PeerBook, PeerConn,
	PeerInfo, ProtocolOpts, Way, limit,
	testing::{
		self, AllowAll, AllowSet, StaticBook,
		shim::{Fault, Shim},
	},
};
use tokio::{task::JoinSet, time::timeout};

use crate::support::{LOOPBACK, WAIT, measure, ms};

/// A protocol both nodes of a test declare.
const P: &[u8] = b"test/p";
/// A second declared protocol.
const Q: &[u8] = b"test/q";
/// A third declared protocol.
const R: &[u8] = b"test/r";

/// A fresh node key.
fn key() -> NodeKey {
	NodeKey::generate_ephemeral().expect("a node key")
}

/// A peer book that knows `node` at `way` alone.
fn book_of(node: &Net, way: Way) -> Arc<dyn PeerBook> {
	Arc::new(StaticBook::new([(node.id(), vec![way])]))
}

/// Every accepted connection lands in `into` with the node that accepted
/// it, until the listener closes.
fn collect(
	mut listener: Listener,
	me: NodeId,
	into: Arc<Mutex<Vec<(NodeId, PeerConn)>>>,
) -> tokio::task::JoinHandle<()> {
	tokio::spawn(async move {
		while let Some(conn) = listener.accept().await {
			into.lock().push((me, conn));
		}
	})
}

/// The quarter megabyte a fresh connection sends first.
#[cfg(target_os = "linux")]
const BURST: u64 = 262_159;

/// A fresh loopback connection's first quarter megabyte loses no data
/// packet, five times over: every GSO batch noq builds at the node
/// runtime's MTU bound fits one UDP send. An oversized batch can be refused
/// whole by Linux. Linux only: noq has no GSO on macOS.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quarter_megabyte_on_fresh_loopback_connections_loses_no_packet() {
	for round in 0..5 {
		let mut nodes = testing::mesh(2, &[support::BENCH]);
		let client = nodes.pop().expect("two nodes");
		let server = nodes.pop().expect("two nodes");
		support::serve(
			server
				.listen(support::BENCH, ProtocolOpts::default())
				.expect("listen"),
		);
		let conn = timeout(WAIT, client.connect(server.id(), support::BENCH))
			.await
			.expect("the connect ends")
			.expect("connect");
		let stream = conn.open_stream().await.expect("a stream");
		timeout(WAIT, support::sink(stream.send, stream.recv, BURST, None))
			.await
			.expect("the burst ends");
		let stats = conn.path_stats().expect("the handshake's path");
		let lost = stats.lost_packets.saturating_sub(stats.lost_plpmtud_probes);
		measure(&format!("burst.round{round}.lost_packets"), lost as f64);
		measure(&format!("burst.round{round}.mtu"), f64::from(stats.current_mtu));
		measure(&format!("burst.round{round}.cwnd"), stats.cwnd as f64);
		assert_eq!(
			lost, 0,
			"round {round}: {lost} data packets lost (MTU {}, cwnd {})",
			stats.current_mtu, stats.cwnd
		);
		drop(conn);
		client.shutdown().await;
		server.shutdown().await;
	}
}

/// Nodes ask each other for an ACK per [`aiden_net::tls::ACK_EVERY`]
/// packets rather than QUIC's two: downloading 16 MiB, the client hears
/// the server's request and sends back at most one datagram per four it
/// takes in (at QUIC's default it would be one per two). Each of those
/// datagrams is a system call on both ends, and without UDP receive offload
/// (macOS) the receiver already spends one per datagram it reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_is_acknowledged_once_per_several_packets() {
	let mut nodes = testing::mesh(2, &[support::BENCH]);
	let client = nodes.pop().expect("two nodes");
	let server = nodes.pop().expect("two nodes");
	support::serve(
		server
			.listen(support::BENCH, ProtocolOpts::default())
			.expect("listen"),
	);
	let conn = timeout(WAIT, client.connect(server.id(), support::BENCH))
		.await
		.expect("the connect ends")
		.expect("connect");
	let before = conn.path_stats().expect("the handshake's path");
	let stream = conn.open_stream().await.expect("a stream");
	timeout(WAIT, support::download(stream.send, stream.recv, 16 << 20))
		.await
		.expect("the download ends");
	let after = conn.path_stats().expect("the handshake's path");
	let came = after.udp_rx.datagrams - before.udp_rx.datagrams;
	assert!(
		after.current_mtu <= 1280 - 40 - 8,
		"UDP payload {} exceeds the 1280-byte IP MTU",
		after.current_mtu
	);
	let went = after.udp_tx.datagrams - before.udp_tx.datagrams;
	measure("download.datagrams_per_reply", came as f64 / went.max(1) as f64);
	assert!(after.frame_rx.ack_frequency >= 1, "the server asks for its ACK frequency");
	assert!(went * 4 <= came, "{went} datagrams sent back for {came} received");
	drop(conn);
	client.shutdown().await;
	server.shutdown().await;
}

/// A server node and a client node that reaches it through a shim with
/// `latency` each way (so round trips outweigh a loaded host's scheduling
/// noise), connected on the bench protocol.
async fn through_shim(latency: Duration) -> (Net, Net, Shim, PeerConn) {
	let book = Arc::new(StaticBook::default());
	let server =
		support::node(vec![support::BENCH], Arc::new(StaticBook::default()), Arc::new(AllowAll));
	let client = support::node(
		vec![support::BENCH],
		Arc::clone(&book) as Arc<dyn PeerBook>,
		Arc::new(AllowAll),
	);
	let shim = Shim::start(server.local_addr().expect("the server's address"))
		.await
		.expect("the shim");
	shim.set_latency(latency);
	book.insert(server.id(), vec![Way::from(shim.addr())]);
	support::serve(
		server
			.listen(support::BENCH, ProtocolOpts::default())
			.expect("listen"),
	);
	let conn = timeout(WAIT, client.connect(server.id(), support::BENCH))
		.await
		.expect("the connect ends")
		.expect("connect");
	(server, client, shim, conn)
}

/// Packets `conn` declared lost between `before` and `after`, data and
/// MTU probes alike.
const fn lost_between(before: &PathStats, after: &PathStats) -> u64 {
	after.lost_packets - before.lost_packets
}

/// A path that reorders costs a node no resent data: over a 40 ms round
/// trip, every fifth datagram arrives 10 ms after the rest (as when a
/// sender's transmit queues interleave, several later packets overtaking
/// it), and fewer than 2 % of a megabyte's packets are declared lost. At
/// QUIC's packet threshold of three, about every fifth one would be.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reordering_path_costs_no_resent_packets() {
	let (server, client, shim, conn) = through_shim(Duration::from_millis(20)).await;
	shim.set(Fault::Reorder { every: 5, late: Duration::from_millis(10) });
	let before = conn.path_stats().expect("the handshake's path");
	let stream = conn.open_stream().await.expect("a stream");
	timeout(WAIT, support::sink(stream.send, stream.recv, 1 << 20, None))
		.await
		.expect("the upload ends");
	let after = conn.path_stats().expect("the handshake's path");
	let sent = after.sent_packets - before.sent_packets;
	let lost = lost_between(&before, &after);
	let spurious = after.spurious_congestion_events - before.spurious_congestion_events;
	measure("reorder.sent_packets", sent as f64);
	measure("reorder.lost_packets", lost as f64);
	measure("reorder.spurious_congestion_events", spurious as f64);
	assert!(lost * 50 <= sent, "{lost} of {sent} packets declared lost");
	drop(conn);
	client.shutdown().await;
	server.shutdown().await;
}

/// Tolerating reordering does not slow down finding real loss: over a
/// 20 ms round trip that drops 2 % of datagrams either way, a quarter
/// megabyte arrives within two seconds, and the packets declared lost are
/// the ones the shim dropped (give or take two: an ACK-only packet the
/// shim dropped is never declared, a loss found after the last ACK is not
/// yet).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_loss_is_found_and_resent_promptly() {
	let (server, client, shim, conn) = through_shim(Duration::from_millis(10)).await;
	shim.set(Fault::Drop(2));
	let before = conn.path_stats().expect("the handshake's path");
	let (dropped_before, _) = shim.dropped();
	let start = Instant::now();
	let stream = conn.open_stream().await.expect("a stream");
	timeout(WAIT, support::sink(stream.send, stream.recv, 1 << 18, None))
		.await
		.expect("the upload ends");
	let took = start.elapsed();
	let after = conn.path_stats().expect("the handshake's path");
	let dropped = shim.dropped().0 - dropped_before;
	let lost = lost_between(&before, &after);
	measure("loss.upload_ms", ms(took));
	measure("loss.dropped", dropped as f64);
	measure("loss.lost_packets", lost as f64);
	assert!(took <= Duration::from_secs(2), "a quarter megabyte took {took:?}");
	assert!(lost.abs_diff(dropped) <= 2, "{lost} declared lost for {dropped} dropped");
	drop(conn);
	client.shutdown().await;
	server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_nodes_serve_three_protocols_and_name_each_other() {
	let alpns = [P, Q, R];
	let nodes = testing::mesh(3, &alpns);
	let accepted = Arc::new(Mutex::new(Vec::new()));
	let mut serving = Vec::new();
	for net in &nodes {
		for alpn in alpns {
			let listener = net
				.listen(alpn, ProtocolOpts::default())
				.expect("a declared protocol is free to claim");
			serving.push(collect(listener, net.id(), Arc::clone(&accepted)));
		}
	}

	let mut dials = JoinSet::new();
	for from in &nodes {
		for to in &nodes {
			if from.id() == to.id() {
				continue;
			}
			for alpn in alpns {
				let (from, to) = (from.clone(), to.id());
				dials.spawn(async move {
					let conn = from.connect(to, alpn).await;
					(from.id(), to, alpn, conn)
				});
			}
		}
	}
	let mut dialed = HashSet::new();
	let mut held = Vec::new();
	while let Some(joined) = timeout(WAIT, dials.join_next())
		.await
		.expect("every connect ends")
	{
		let (from, to, alpn, conn) = joined.expect("the connect task");
		let conn = conn.unwrap_or_else(|error| {
			panic!("{from} to {to} on {}: {error}", alpn.escape_ascii());
		});
		assert_eq!(conn.peer().node, to, "a dialed conn names the node dialed");
		assert_eq!(conn.alpn(), alpn);
		dialed.insert((from, to, alpn));
		held.push(conn);
	}
	assert_eq!(dialed.len(), 3 * 2 * 3, "every node to every other on every protocol");
	assert_eq!(held.len(), dialed.len(), "every dialed conn held open until the end");

	// A connect returns once the listener took the conn; its push follows.
	let deadline = Instant::now() + WAIT;
	while accepted.lock().len() < dialed.len() {
		assert!(Instant::now() < deadline, "only {} conns accepted", accepted.lock().len());
		tokio::time::sleep(Duration::from_millis(10)).await;
	}
	let accepted: HashSet<_> = accepted
		.lock()
		.iter()
		.map(|(me, conn)| (conn.peer().node, *me, conn.alpn()))
		.collect();
	assert_eq!(accepted, dialed, "every accepted conn names its dialer, once per dial");
	for task in serving {
		task.abort();
	}
}

/// An [`AllowSet`] that counts how often it is asked.
struct Counting {
	/// Who is let in.
	allow: AllowSet,
	/// Calls so far.
	calls: AtomicUsize,
}

impl Admission for Counting {
	fn admit(&self, peer: &PeerInfo, alpn: &[u8]) -> Admit {
		self.calls.fetch_add(1, Ordering::SeqCst);
		self.allow.admit(peer, alpn)
	}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_outside_the_allow_set_is_refused_before_any_listener_and_then_blocked() {
	let (inside, outside) = (key(), key());
	let insider_id = inside.id();
	let admission =
		Arc::new(Counting { allow: AllowSet::new([insider_id]), calls: AtomicUsize::new(0) });
	let target = support::node(
		vec![P],
		Arc::new(StaticBook::default()),
		Arc::clone(&admission) as Arc<dyn Admission>,
	);
	let way = Way::from(target.local_addr().expect("the target's address"));
	let outsider = Net::bind(support::config(
		outside,
		vec![P],
		book_of(&target, way.clone()),
		Arc::new(AllowAll),
		LOOPBACK,
	))
	.expect("the outsider binds");
	let insider = Net::bind(support::config(
		inside,
		vec![P],
		book_of(&target, way),
		Arc::new(AllowAll),
		LOOPBACK,
	))
	.expect("the insider binds");
	let mut listener = target.listen(P, ProtocolOpts::default()).expect("listen");
	let calls = || admission.calls.load(Ordering::SeqCst);

	let failures = limit::MAX_FAILURES as usize;
	for attempt in 1..=failures {
		let refused = outsider.connect(target.id(), P).await.err();
		assert!(matches!(refused, Some(NetError::Refused { .. })), "attempt {attempt}: {refused:?}");
		assert_eq!(calls(), attempt, "admission is asked once per attempt");
	}
	let blocked = outsider.connect(target.id(), P).await.err();
	assert!(matches!(blocked, Some(NetError::Refused { .. })), "after the limit: {blocked:?}");
	assert_eq!(calls(), failures, "a blocked node is refused before admission is asked");
	assert!(
		timeout(Duration::from_millis(300), listener.accept())
			.await
			.is_err(),
		"the listener never sees the outsider"
	);

	// The limiter counts the node, not its address: another node on the
	// same loopback address still gets in.
	let (dialed, accepted) =
		tokio::join!(insider.connect(target.id(), P), timeout(WAIT, listener.accept()));
	let dialed = dialed.expect("an allowed node on the same address gets in");
	let accepted = accepted
		.expect("delivered in time")
		.expect("the listener is open");
	assert_eq!(dialed.peer().node, target.id());
	assert_eq!(accepted.peer().node, insider_id);
	assert_eq!(calls(), failures + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hundred_concurrent_connects_make_one_handshake() {
	const CALLERS: usize = 100;
	let nodes = testing::mesh(2, &[P]);
	let (a, b) = (&nodes[0], &nodes[1]);
	let mut listener = b.listen(P, ProtocolOpts::default()).expect("listen");
	let mut connects = JoinSet::new();
	for _ in 0..CALLERS {
		let (a, to) = (a.clone(), b.id());
		connects.spawn(async move { a.connect(to, P).await });
	}
	let first = timeout(WAIT, listener.accept())
		.await
		.expect("the handshake reaches the listener")
		.expect("the listener is open");
	assert_eq!(first.peer().node, a.id());

	let mut conns = HashSet::new();
	let mut answered = 0;
	while let Some(joined) = timeout(WAIT, connects.join_next())
		.await
		.expect("every connect ends")
	{
		let conn = joined.expect("the connect task").expect("connect");
		assert_eq!(conn.peer().node, b.id());
		conns.insert(conn.stable_id());
		answered += 1;
	}
	assert_eq!(answered, CALLERS);
	assert_eq!(conns.len(), 1, "every caller holds the one connection");
	assert!(
		timeout(Duration::from_millis(500), listener.accept())
			.await
			.is_err(),
		"a second handshake reached the listener"
	);
	let from_a = b
		.connections()
		.into_iter()
		.filter(|info| info.peer.node == a.id() && info.alpn == P)
		.count();
	measure("concurrent_connect.handshakes", from_a as f64);
	assert_eq!(from_a, 1, "the target holds one connection from the dialer");
}
