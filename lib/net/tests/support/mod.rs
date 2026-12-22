//! What the node runtime's functional and timing tests, its benchmarks and
//! the cross-host bench binary share: nodes on loopback, the bench protocol
//! (one ALPN whose streams echo, sink or source, picked by their first
//! byte), percentiles and `MEASURE` lines.

#![allow(dead_code, reason = "each test, bench and example uses a part of it")]

use std::{
	net::{IpAddr, Ipv4Addr, SocketAddr},
	sync::Arc,
	time::{Duration, Instant},
};

use aiden_net::{
	Admission, Conn, Listener, Net, NetConfig, NodeId, NodeKey, PeerBook, PeerConn, RecvStream,
	SendStream, infra::Infra,
};
use tokio::task::JoinHandle;

/// The bench protocol's ALPN: a stream's first byte picks [`ECHO`],
/// [`SINK`] or [`SOURCE`].
pub const BENCH: &[u8] = b"netbench/1";
/// First byte of a stream whose bytes come back as they arrive.
pub const ECHO: u8 = b'e';
/// First byte of a stream whose bytes are counted; the count (8 bytes,
/// little endian) comes back once the stream finishes.
pub const SINK: u8 = b's';
/// First byte of a stream that asks for bytes: the count follows (8 bytes,
/// little endian), and the server sends that many zero bytes back, then
/// finishes the stream (throughput in the server-to-client direction).
pub const SOURCE: u8 = b'd';
/// How long a test waits for what should happen at once.
pub const WAIT: Duration = Duration::from_secs(10);
/// Port 0 on IPv4 loopback, where test nodes bind.
pub const LOOPBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
/// What the sink sends per write.
const CHUNK: usize = 1 << 20;

/// A node configuration bound at `direct`, without a relay: what
/// every test node and the bench binary run. Legacy keys are accepted
/// whatever the date ([`NetConfig::legacy_until`]), so a test of a node
/// from before the hybrid keys holds after the cutoff too.
pub fn config(
	key: NodeKey,
	alpns: Vec<&'static [u8]>,
	book: Arc<dyn PeerBook>,
	admission: Arc<dyn Admission>,
	direct: SocketAddr,
) -> NetConfig {
	let mut config = NetConfig::new(key, alpns, book, admission);
	config.direct = Some(direct);
	config.infra = Infra::none();
	config.legacy_until = u64::MAX;
	config
}

/// A fresh key of a node upgraded from an Ed25519 key: its hybrid key and,
/// beside it, its legacy one, whose id is the second value.
pub fn upgraded_key() -> (NodeKey, NodeId) {
	let key = NodeKey::generate_ephemeral_with_legacy().expect("a node key");
	let legacy = key.legacy_id().expect("a legacy id");
	(key, legacy)
}

/// A node on loopback with a fresh key.
pub fn node(
	alpns: Vec<&'static [u8]>,
	book: Arc<dyn PeerBook>,
	admission: Arc<dyn Admission>,
) -> Net {
	let key = NodeKey::generate_ephemeral().expect("a node key");
	Net::bind(config(key, alpns, book, admission, LOOPBACK)).expect("the node binds")
}

/// Answers every connection `listener` delivers with the bench protocol,
/// until the listener closes.
pub fn serve(mut listener: Listener) -> JoinHandle<()> {
	tokio::spawn(async move {
		while let Some(conn) = listener.accept().await {
			tokio::spawn(answer_streams(conn));
		}
	})
}

/// Answers the streams the peer opens on `conn` until it closes.
pub async fn answer_streams(conn: PeerConn) {
	while let Ok(stream) = conn.accept_stream().await {
		tokio::spawn(answer(stream.send, stream.recv));
	}
}

/// Answers one bench stream: echoes it, counts it or sends what it asks
/// for, as its first byte says.
pub async fn answer(mut send: SendStream, mut recv: RecvStream) {
	let mut mode = [0u8; 1];
	if recv.read_exact(&mut mode).await.is_err() {
		return;
	}
	match mode[0] {
		ECHO => {
			let mut buf = [0u8; 4096];
			while let Ok(Some(len)) = recv.read(&mut buf).await {
				if send.write_all(&buf[..len]).await.is_err() {
					return;
				}
			}
		},
		SINK => {
			let mut total = 0u64;
			while let Ok(Some(chunk)) = recv.read_chunk(usize::MAX).await {
				total += chunk.len() as u64;
			}
			if send.write_all(&total.to_le_bytes()).await.is_err() {
				return;
			}
		},
		SOURCE => {
			let mut count = [0u8; 8];
			if recv.read_exact(&mut count).await.is_err() {
				return;
			}
			let chunk = vec![0u8; CHUNK];
			let mut left = u64::from_le_bytes(count);
			while left > 0 {
				let len = left.min(CHUNK as u64) as usize;
				if send.write_all(&chunk[..len]).await.is_err() {
					return;
				}
				left -= len as u64;
			}
		},
		_ => return,
	}
	let _ = send.finish();
}

/// One echo on a fresh stream of `conn`: the time from opening the stream
/// to hearing the byte back (the stream is then finished and drained, off
/// the clock).
pub async fn echo(conn: &PeerConn) -> Duration {
	let start = Instant::now();
	let mut stream = conn.open_stream().await.expect("a stream");
	stream
		.send
		.write_all(&[ECHO, 1])
		.await
		.expect("the echo request");
	let mut back = [0u8; 1];
	stream.recv.read_exact(&mut back).await.expect("the echo");
	let took = start.elapsed();
	assert_eq!(back, [1], "the byte sent comes back");
	stream.send.finish().expect("the stream finishes");
	let _ = stream.recv.read_to_end(1).await;
	took
}

/// Sends `bytes` zero bytes to a sink over `send` (stopping early once
/// `limit` has passed, when given), and waits for its count on `recv`:
/// the bytes sent and the time from the first byte to the count.
pub async fn sink(
	mut send: SendStream,
	mut recv: RecvStream,
	bytes: u64,
	limit: Option<Duration>,
) -> (u64, Duration) {
	let chunk = vec![0u8; CHUNK];
	let start = Instant::now();
	send.write_all(&[SINK]).await.expect("the sink request");
	let mut sent = 0u64;
	while sent < bytes {
		let len = (bytes - sent).min(CHUNK as u64) as usize;
		send.write_all(&chunk[..len]).await.expect("a sink write");
		sent += len as u64;
		if limit.is_some_and(|limit| start.elapsed() >= limit) {
			break;
		}
	}
	send.finish().expect("the stream finishes");
	let mut count = [0u8; 8];
	recv.read_exact(&mut count).await.expect("the sink's count");
	let took = start.elapsed();
	assert_eq!(u64::from_le_bytes(count), sent, "the sink got every byte");
	(sent, took)
}

/// Asks a source on (`send`, `recv`) for `bytes` bytes and reads them to
/// the end: the bytes received and the time from the request to the last
/// byte.
pub async fn download(mut send: SendStream, mut recv: RecvStream, bytes: u64) -> (u64, Duration) {
	let start = Instant::now();
	let mut request = [0u8; 9];
	request[0] = SOURCE;
	request[1..].copy_from_slice(&bytes.to_le_bytes());
	send.write_all(&request).await.expect("the source request");
	send.finish().expect("the request finishes");
	let mut received = 0u64;
	while let Some(chunk) = recv.read_chunk(usize::MAX).await.expect("a source read") {
		received += chunk.len() as u64;
	}
	let took = start.elapsed();
	assert_eq!(received, bytes, "the source sent every byte");
	(received, took)
}

/// The `p` quantile (0 to 1, nearest rank) of `samples`, which it sorts.
pub fn percentile(samples: &mut [Duration], p: f64) -> Duration {
	assert!(!samples.is_empty(), "no samples");
	samples.sort_unstable();
	let rank = ((samples.len() as f64 * p).ceil() as usize).clamp(1, samples.len());
	samples[rank - 1]
}

/// Prints a measurement as the line the acceptance logs collect.
pub fn measure(name: &str, value: f64) {
	println!("MEASURE {name}={value:.3}");
}

/// `took` in milliseconds.
pub fn ms(took: Duration) -> f64 {
	took.as_secs_f64() * 1e3
}

/// `took` in microseconds.
pub fn us(took: Duration) -> f64 {
	took.as_secs_f64() * 1e6
}

/// The rate of `bytes` in `took`, in Mbit/s.
pub fn mbit(bytes: u64, took: Duration) -> f64 {
	bytes as f64 * 8.0 / took.as_secs_f64() / 1e6
}

/// UDP payload bytes `conn` has sent and received so far.
pub fn udp_bytes(conn: &Conn) -> u64 {
	let stats = conn.quic().stats();
	stats.udp_tx.bytes + stats.udp_rx.bytes
}
