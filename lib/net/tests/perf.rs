//! The node runtime's timing budgets on loopback: cold and warm connects,
//! a stream echo, bulk throughput (direct and through the relay), and
//! what an idle mesh costs in CPU and keep-alive traffic.
//!
//! Meaningful in a release build only. The full runs are ignored; run them
//! one at a time (each measures the whole process):
//!
//! ```text
//! cargo test --release -p aiden-net --features testing --test perf -- \
//!     --ignored --nocapture --test-threads=1
//! ```
//!
//! The `smoke_` variants run the connect, echo and throughput paths briefly
//! in every build, with bounds loose enough for a debug build sharing the
//! machine with other tests. Every number prints as `MEASURE <name>=<value>`.

mod support;

use std::{
	sync::Arc,
	time::{Duration, Instant},
};

use aiden_net::{
	Net, PeerBook, PeerConn, ProtocolOpts, Way,
	testing::{self, AllowAll, StaticBook},
};
use tokio::time::timeout;

use crate::support::{BENCH, WAIT, mbit, measure, ms, percentile, us};

/// A served node and a dialer with a warm connection to it.
struct Warm {
	/// Serves the bench protocol.
	server: Net,
	/// Holds the pooled connection.
	client: Net,
	/// The pooled connection.
	conn:   PeerConn,
}

/// Two mesh nodes, the first serving the bench protocol, the second
/// connected to it.
async fn warm() -> Warm {
	let mut nodes = testing::mesh(2, &[BENCH]);
	let client = nodes.pop().expect("two nodes");
	let server = nodes.pop().expect("two nodes");
	support::serve(
		server
			.listen(BENCH, ProtocolOpts::default())
			.expect("listen"),
	);
	let conn = timeout(WAIT, client.connect(server.id(), BENCH))
		.await
		.expect("the connect ends")
		.expect("connect");
	Warm { server, client, conn }
}

/// `samples` cold connects to one served node, each from a fresh node (no
/// pool, no session ticket): p50 and p99.
async fn cold_connect(samples: usize) -> (Duration, Duration) {
	let server = support::node(vec![BENCH], Arc::new(StaticBook::default()), Arc::new(AllowAll));
	support::serve(
		server
			.listen(BENCH, ProtocolOpts::default())
			.expect("listen"),
	);
	let way = Way::from(server.local_addr().expect("the server's address"));
	let mut took = Vec::with_capacity(samples);
	for _ in 0..samples {
		let book: Arc<dyn PeerBook> = Arc::new(StaticBook::new([(server.id(), vec![way.clone()])]));
		let client = support::node(vec![BENCH], book, Arc::new(AllowAll));
		let start = Instant::now();
		let conn = timeout(WAIT, client.connect(server.id(), BENCH))
			.await
			.expect("the connect ends")
			.expect("connect");
		took.push(start.elapsed());
		conn.close(0, b"done");
		tokio::spawn(async move { client.shutdown().await });
	}
	(percentile(&mut took, 0.5), percentile(&mut took, 0.99))
}

/// `samples` pooled connects on a warm pool: p50.
async fn warm_connect(samples: usize) -> Duration {
	let warm = warm().await;
	let id = warm.conn.stable_id();
	let mut took = Vec::with_capacity(samples);
	for _ in 0..samples {
		let start = Instant::now();
		let conn = warm
			.client
			.connect(warm.server.id(), BENCH)
			.await
			.expect("a pooled connect");
		took.push(start.elapsed());
		assert_eq!(conn.stable_id(), id, "the pool hands out the warm connection");
	}
	percentile(&mut took, 0.5)
}

/// `samples` one-byte echoes on fresh streams of a warm connection: p50,
/// and the connection's round trip.
async fn echo(samples: usize) -> (Duration, Duration) {
	let warm = warm().await;
	let mut took = Vec::with_capacity(samples);
	for _ in 0..samples {
		took.push(support::echo(&warm.conn).await);
	}
	let rtt = warm.conn.rtt().expect("a round trip by now");
	(percentile(&mut took, 0.5), rtt)
}

/// `bytes` over one bidirectional stream of a warm connection: Mbit/s.
async fn throughput(bytes: u64) -> f64 {
	let warm = warm().await;
	let stream = warm.conn.open_stream().await.expect("a stream");
	let (sent, took) = support::sink(stream.send, stream.recv, bytes, None).await;
	mbit(sent, took)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn cold_direct_connect_on_loopback_is_within_two_milliseconds_at_p50() {
	let (p50, p99) = cold_connect(500).await;
	measure("loopback.cold_connect.p50_ms", ms(p50));
	measure("loopback.cold_connect.p99_ms", ms(p99));
	assert!(p50 <= Duration::from_millis(2), "p50 {p50:?}");
	assert!(p99 <= Duration::from_millis(10), "p99 {p99:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smoke_cold_direct_connect() {
	let (p50, p99) = cold_connect(20).await;
	measure("smoke.cold_connect.p50_ms", ms(p50));
	measure("smoke.cold_connect.p99_ms", ms(p99));
	assert!(p50 <= Duration::from_millis(50), "p50 {p50:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn a_warm_pooled_connect_takes_under_twenty_microseconds_at_p50() {
	let p50 = warm_connect(10_000).await;
	measure("loopback.warm_connect.p50_us", us(p50));
	assert!(p50 <= Duration::from_micros(20), "p50 {p50:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smoke_warm_pooled_connect() {
	let p50 = warm_connect(200).await;
	measure("smoke.warm_connect.p50_us", us(p50));
	assert!(p50 <= Duration::from_micros(500), "p50 {p50:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn a_stream_echo_on_a_warm_connection_takes_a_round_trip_and_200_microseconds() {
	let (p50, rtt) = echo(2_000).await;
	let bound = rtt + Duration::from_micros(200);
	measure("loopback.echo.p50_us", us(p50));
	measure("loopback.echo.rtt_us", us(rtt));
	measure("loopback.echo.bound_us", us(bound));
	assert!(p50 <= bound, "p50 {p50:?} over one round trip ({rtt:?}) and 200 µs");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smoke_stream_echo() {
	let (p50, rtt) = echo(50).await;
	measure("smoke.echo.p50_us", us(p50));
	measure("smoke.echo.rtt_us", us(rtt));
	assert!(p50 <= rtt + Duration::from_millis(5), "p50 {p50:?}, rtt {rtt:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn a_gibibyte_over_one_loopback_stream_moves_at_two_gigabits() {
	let rate = throughput(1 << 30).await;
	measure("loopback.throughput_mbit", rate);
	assert!(rate >= 2000.0, "{rate:.0} Mbit/s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smoke_loopback_throughput() {
	let rate = throughput(32 << 20).await;
	measure("smoke.throughput_mbit", rate);
	assert!(rate >= 100.0, "{rate:.0} Mbit/s");
}

/// Two nodes that know no direct way to each other, through the relay core
/// on loopback (`testing::relay`, TLS and the WebSocket included), one
/// serving the bench protocol.
mod relay {
	use std::{sync::Arc, time::Duration};

	use aiden_net::{
		Net, NodeKey, PathKind, ProtocolOpts,
		infra::{Infra, ProxyMode},
		relay::RelayTarget,
		testing::{AllowAll, StaticBook, relay::LoopbackRelay},
	};
	use tokio::time::timeout;

	use crate::support::{self, BENCH, LOOPBACK, WAIT};

	/// A node on loopback linked to `relay`, with no ways in its book.
	fn node(relay: &LoopbackRelay) -> Net {
		let key = NodeKey::generate_ephemeral().expect("a key");
		let book = Arc::new(StaticBook::default());
		let mut config = support::config(key, vec![BENCH], book, Arc::new(AllowAll), LOOPBACK);
		config.infra = Infra { relay: Some(RelayTarget::new(relay.url())), proxy: ProxyMode::Off };
		Net::bind(config).expect("a node binds")
	}

	/// Up to `bytes` (or `limit`'s worth) through the relay over one
	/// stream: Mbit/s.
	pub async fn throughput(bytes: u64, limit: Duration) -> f64 {
		let relay = LoopbackRelay::start().await.expect("the relay starts");
		let serving = node(&relay);
		support::serve(
			serving
				.listen(BENCH, ProtocolOpts::default())
				.expect("listen"),
		);
		let dialing = node(&relay);
		timeout(WAIT, async {
			while relay.links() < 2 {
				tokio::time::sleep(Duration::from_millis(10)).await;
			}
		})
		.await
		.expect("both nodes link to the relay");
		let conn = timeout(WAIT, dialing.connect(serving.id(), BENCH))
			.await
			.expect("the connect ends")
			.expect("a connection through the relay");
		assert_eq!(conn.path(), PathKind::Relayed, "the bytes go through the relay");
		let stream = conn.open_stream().await.expect("a stream");
		let (sent, took) = support::sink(stream.send, stream.recv, bytes, Some(limit)).await;
		dialing.shutdown().await;
		serving.shutdown().await;
		support::mbit(sent, took)
	}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn a_relayed_stream_moves_at_fifty_megabits() {
	let rate = relay::throughput(1 << 30, Duration::from_secs(60)).await;
	measure("relay.throughput_mbit", rate);
	assert!(rate >= 50.0, "{rate:.1} Mbit/s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn smoke_relay_throughput() {
	let rate = relay::throughput(4 << 20, Duration::from_secs(10)).await;
	measure("smoke.relay.throughput_mbit", rate);
	assert!(rate >= 5.0, "{rate:.1} Mbit/s");
}

/// An idle mesh's CPU time and keep-alive traffic.
#[cfg(unix)]
mod idle {
	use std::{
		sync::Arc,
		time::{Duration, Instant},
	};

	use parking_lot::Mutex;
	use aiden_net::{LinkState, PeerConn, ProtocolOpts, testing};
	use tokio::time::timeout;

	use crate::support::{self, WAIT};

	/// This process's CPU time so far (user and system) and its context
	/// switches, voluntary and not: a thread that sleeps and wakes switches
	/// once per wakeup.
	fn usage() -> (Duration, u64) {
		let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
		// SAFETY: `getrusage` fills the struct it is given; `RUSAGE_SELF` is a
		// valid target.
		let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
		assert_eq!(status, 0, "getrusage");
		// SAFETY: zeroed, then filled by the successful call.
		let usage = unsafe { usage.assume_init() };
		let time = |at: libc::timeval| {
			Duration::from_secs(at.tv_sec as u64) + Duration::from_micros(at.tv_usec as u64)
		};
		let switches = usage.ru_nvcsw as u64 + usage.ru_nivcsw as u64;
		(time(usage.ru_utime) + time(usage.ru_stime), switches)
	}

	/// What an idle mesh costs each node: CPU in percent of one core,
	/// wakeups (context switches) per second, and the most UDP bytes per
	/// second any node sent and received.
	pub struct Idle {
		/// CPU per node, in percent of one core.
		pub cpu:     f64,
		/// Context switches per second per node.
		pub wakeups: f64,
		/// UDP bytes per second on the busiest node.
		pub bytes:   f64,
	}

	/// An idle 5-node mesh, each pair holding 6 maintained connections (one
	/// per protocol, dialed by the lower-indexed node), watched for `watch`
	/// (the whole process's CPU and wakeups, shared out per node).
	pub async fn mesh(watch: Duration) -> Idle {
		const NODES: usize = 5;
		const ALPNS: [&[u8]; 6] = [b"idle/1", b"idle/2", b"idle/3", b"idle/4", b"idle/5", b"idle/6"];
		let nodes = testing::mesh(NODES, &ALPNS);
		let accepted: Vec<Arc<Mutex<Vec<PeerConn>>>> = (0..NODES).map(|_| Arc::default()).collect();
		for (net, accepted) in nodes.iter().zip(&accepted) {
			for alpn in ALPNS {
				let mut listener = net.listen(alpn, ProtocolOpts::default()).expect("listen");
				let accepted = Arc::clone(accepted);
				tokio::spawn(async move {
					while let Some(conn) = listener.accept().await {
						accepted.lock().push(conn);
					}
				});
			}
		}
		let mut links = Vec::new();
		for (i, from) in nodes.iter().enumerate() {
			for to in &nodes[i + 1..] {
				for alpn in ALPNS {
					links.push((i, from.maintain(to.id(), alpn)));
				}
			}
		}
		for (_, link) in &links {
			timeout(
				WAIT,
				link
					.watch()
					.wait_for(|state| *state == LinkState::Connected),
			)
			.await
			.expect("every link comes up")
			.map(|_| ())
			.expect("the link is maintained");
		}
		let per_node = (NODES - 1) * ALPNS.len();
		let deadline = Instant::now() + WAIT;
		while accepted
			.iter()
			.map(|conns| conns.lock().len())
			.sum::<usize>()
			< links.len()
		{
			assert!(Instant::now() < deadline, "not every link was accepted");
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		let ends: Vec<Vec<PeerConn>> = (0..NODES)
			.map(|node| {
				let mut ends: Vec<PeerConn> = links
					.iter()
					.filter(|(from, _)| *from == node)
					.map(|(_, link)| link.current().expect("a connected link's connection"))
					.collect();
				ends.extend(accepted[node].lock().iter().cloned());
				assert_eq!(ends.len(), per_node, "node {node}'s connection ends");
				ends
			})
			.collect();
		let bytes =
			|ends: &[PeerConn]| -> u64 { ends.iter().map(|conn| support::udp_bytes(conn)).sum() };

		// Past the handshakes' bursts.
		tokio::time::sleep(Duration::from_secs(2)).await;
		let ((cpu, switches), start) = (usage(), Instant::now());
		let before: Vec<u64> = ends.iter().map(|ends| bytes(ends)).collect();
		tokio::time::sleep(watch).await;
		let elapsed = start.elapsed().as_secs_f64();
		let (cpu_now, switches_now) = usage();
		let cpu = cpu_now.saturating_sub(cpu).as_secs_f64();
		let switches = switches_now.saturating_sub(switches) as f64;
		let busiest = ends
			.iter()
			.zip(&before)
			.map(|(ends, before)| (bytes(ends) - before) as f64 / elapsed)
			.fold(0.0, f64::max);
		for (_, link) in &links {
			assert_eq!(*link.watch().borrow(), LinkState::Connected, "an idle link stays up");
		}
		let nodes = NODES as f64;
		Idle {
			cpu:     cpu / elapsed / nodes * 100.0,
			wakeups: switches / elapsed / nodes,
			bytes:   busiest,
		}
	}
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "perf: cargo test --release -p aiden-net --features testing --test perf -- --ignored \
            --nocapture --test-threads=1"]
async fn an_idle_mesh_costs_a_fifth_of_a_percent_cpu_and_four_kilobytes_a_second_per_node() {
	let idle::Idle { cpu, wakeups, bytes } = idle::mesh(Duration::from_secs(30)).await;
	measure("mesh.cpu_percent_per_node", cpu);
	measure("mesh.wakeups_per_s_per_node", wakeups);
	measure("mesh.udp_bytes_per_s_per_node", bytes);
	assert!(cpu <= 0.2, "{cpu:.3} % CPU per node");
	assert!(bytes <= 4000.0, "{bytes:.0} B/s on the busiest node");
}
