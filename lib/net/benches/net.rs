//! Criterion benchmarks of the node runtime on loopback: a cold connect
//! (fresh dialer, no pool, no session ticket), a warm pooled connect, a
//! one-byte echo on a fresh stream of a warm connection, and `64 MiB` over
//! one stream.
//!
//! Run: `cargo bench -p aiden-net --features testing --bench net`

#[path = "../tests/support/mod.rs"]
mod support;

use std::{
	sync::Arc,
	time::{Duration, Instant},
};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use aiden_net::{
	PeerBook, ProtocolOpts, Way,
	testing::{self, AllowAll, StaticBook},
};
use tokio::runtime::Runtime;

use crate::support::BENCH;

/// What one throughput sample sends.
const BULK: u64 = 64 << 20;

/// The runtime every benchmark runs on.
fn runtime() -> Runtime {
	tokio::runtime::Builder::new_multi_thread()
		.worker_threads(4)
		.enable_all()
		.build()
		.expect("a runtime")
}

/// Connects from a fresh node each iteration to one served node.
fn cold_connect(c: &mut Criterion) {
	let runtime = runtime();
	let (server, way) = runtime.block_on(async {
		let server = support::node(vec![BENCH], Arc::new(StaticBook::default()), Arc::new(AllowAll));
		support::serve(
			server
				.listen(BENCH, ProtocolOpts::default())
				.expect("listen"),
		);
		let way = Way::from(server.local_addr().expect("the server's address"));
		(server, way)
	});
	let target = server.id();
	c.bench_function("connect/cold", |b| {
		b.to_async(&runtime).iter_custom(|iters| {
			let way = way.clone();
			async move {
				let mut total = Duration::ZERO;
				for _ in 0..iters {
					let book: Arc<dyn PeerBook> =
						Arc::new(StaticBook::new([(target, vec![way.clone()])]));
					let client = support::node(vec![BENCH], book, Arc::new(AllowAll));
					let start = Instant::now();
					let conn = client.connect(target, BENCH).await.expect("connect");
					total += start.elapsed();
					conn.close(0, b"done");
					tokio::spawn(async move { client.shutdown().await });
				}
				total
			}
		});
	});
	runtime.block_on(server.shutdown());
}

/// A pooled connect, a stream echo and a bulk transfer on one warm
/// connection.
fn warm(c: &mut Criterion) {
	let runtime = runtime();
	let (nodes, conn) = runtime.block_on(async {
		let nodes = testing::mesh(2, &[BENCH]);
		support::serve(
			nodes[0]
				.listen(BENCH, ProtocolOpts::default())
				.expect("listen"),
		);
		let conn = nodes[1]
			.connect(nodes[0].id(), BENCH)
			.await
			.expect("connect");
		(nodes, conn)
	});
	let (server, client) = (nodes[0].id(), &nodes[1]);
	c.bench_function("connect/warm", |b| {
		b.to_async(&runtime).iter(|| async move {
			client
				.connect(server, BENCH)
				.await
				.expect("a pooled connect")
		});
	});
	c.bench_function("stream/echo", |b| {
		b.to_async(&runtime).iter_custom(|iters| {
			let conn = conn.clone();
			async move {
				let mut total = Duration::ZERO;
				for _ in 0..iters {
					total += support::echo(&conn).await;
				}
				total
			}
		});
	});
	let mut bulk = c.benchmark_group("stream");
	bulk.throughput(Throughput::Bytes(BULK)).sample_size(10);
	bulk.bench_function("throughput_64mib", |b| {
		b.to_async(&runtime).iter_custom(|iters| {
			let conn = conn.clone();
			async move {
				let mut total = Duration::ZERO;
				for _ in 0..iters {
					let stream = conn.open_stream().await.expect("a stream");
					total += support::sink(stream.send, stream.recv, BULK, None).await.1;
				}
				total
			}
		});
	});
	bulk.finish();
	runtime.block_on(async {
		for node in &nodes {
			node.shutdown().await;
		}
	});
}

criterion_group!(benches, cold_connect, warm);
criterion_main!(benches);
