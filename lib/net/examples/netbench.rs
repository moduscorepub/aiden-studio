//! The node runtime between two hosts: cold connects, a stream echo and
//! bulk throughput over a real network, for the LAN budgets (cold connect
//! p50 within the round trip plus 3 ms, at least 900 Mbit/s over gigabit
//! Ethernet), uploaded and, with `--download-bytes`, downloaded.
//!
//! One host serves the bench protocol (`netbench/1`: a stream echoes,
//! sinks or sources, by its first byte); the other connects to it by its
//! node id and direct way. Both run without a relay, admit every node and
//! know their peer from the command line. A download measures the
//! server-to-client direction from the side that dials, so it works from a
//! host whose firewall turns away inbound UDP (it cannot serve).
//!
//! On `xeon.internal` (192.168.1.69), with a key kept across runs so the
//! id stays the same:
//!
//! ```text
//! cargo run --release -p aiden-net --features testing --example netbench -- \
//!     serve --listen 0.0.0.0:8377 --key-dir ~/.cache/netbench
//! ```
//!
//! It prints `node <id>`. On this Mac, with that id:
//!
//! ```text
//! cargo run --release -p aiden-net --features testing --example netbench -- \
//!     connect --to udp:192.168.1.69:8377 --id <id> --samples 200 --bytes 1073741824 \
//!     --download-bytes 1073741824
//! ```
//!
//! The client prints `MEASURE lan.<name>=<value>` lines (the QUIC round
//! trip, echo times, cold connect p50/p99, throughput, and
//! `download_throughput_mbit` when asked) and a `CHECK` line per budget,
//! and exits 1 when one fails. With a download, the client also
//! measures the path MTU, the mean datagram size and the datagrams it took
//! in per one it sent back, and the server prints an `INFO` line per bulk
//! connection with what sending cost it (losses, congestion events, window).

#[path = "../tests/support/mod.rs"]
mod support;

use std::{
	collections::HashMap,
	io,
	net::{Ipv4Addr, Ipv6Addr, SocketAddr},
	path::PathBuf,
	process::ExitCode,
	sync::Arc,
	time::{Duration, Instant},
};

use aiden_i18n::tr;
use aiden_net::{
	ConnectionError, DEFAULT_MESH_PORT, KeyFiles, ListenError, Net, NetError, NodeId, NodeKey,
	PathStats, PeerBook, ProtocolOpts, Way,
	testing::{AllowAll, StaticBook},
};

use crate::support::{BENCH, mbit, measure, ms, percentile};

#[path = "support/i18n.rs"]
mod i18n;

/// The command synopsis, quoted literally.
const USAGE: &str = "  netbench serve [--listen ADDR] [--key-dir DIR]
  netbench connect --to udp:HOST:PORT --id NODE_ID [--samples N] [--bytes N] [--download-bytes N]";

/// What to run.
enum Command {
	/// Serve the bench protocol.
	Serve {
		/// The UDP address to bind.
		listen:  SocketAddr,
		/// Where the node key lives (`None`: a throwaway key).
		key_dir: Option<PathBuf>,
	},
	/// Measure against a server.
	Connect {
		/// The server's direct way.
		to:       Way,
		/// The server's node id.
		id:       NodeId,
		/// Cold connects and echoes to time.
		samples:  usize,
		/// Bytes to send for the throughput.
		bytes:    u64,
		/// Bytes to ask the server for, for the download throughput.
		download: Option<u64>,
	},
}

/// Why a run failed.
#[derive(Debug, thiserror::Error)]
enum Error {
	/// The command line is wrong.
	#[error("{0}")]
	Usage(String),
	/// The node key cannot be made or loaded.
	#[error("{}", tr!("cli.key"))]
	Key(#[source] io::Error),
	/// The node cannot bind.
	#[error("{}", tr!("cli.bind"))]
	Bind(#[source] io::Error),
	/// The bench protocol cannot be claimed.
	#[error("{}", tr!("cli.bench.listen"))]
	Listen(#[source] ListenError),
	/// The server cannot be reached.
	#[error("{}", tr!("cli.connect"))]
	Connect(#[source] NetError),
	/// A stream cannot be opened.
	#[error("{}", tr!("cli.stream"))]
	Stream(#[source] ConnectionError),
}

/// The `--flag value` pairs after the command.
struct Flags<'a>(HashMap<&'a str, &'a str>);

impl<'a> Flags<'a> {
	/// The pairs in `args`.
	fn new(args: &'a [String]) -> Result<Self, Error> {
		let mut flags = HashMap::new();
		let mut args = args.iter();
		while let Some(flag) = args.next() {
			let value = args
				.next()
				.ok_or_else(|| Error::Usage(tr!("cli.needs_value", flag = flag)))?;
			flags.insert(flag.as_str(), value.as_str());
		}
		Ok(Self(flags))
	}

	/// `flag`'s value, parsed, if given.
	fn take<T: std::str::FromStr>(&mut self, flag: &str) -> Result<Option<T>, Error>
	where
		T::Err: std::fmt::Display,
	{
		self
			.0
			.remove(flag)
			.map(|value| {
				value.parse::<T>().map_err(|error| {
					Error::Usage(tr!(
						"cli.invalid_value",
						flag = flag,
						value = value,
						error = error.to_string(),
					))
				})
			})
			.transpose()
	}

	/// Fails on a flag nothing took.
	fn finish(self) -> Result<(), Error> {
		match self.0.keys().next() {
			Some(flag) => Err(Error::Usage(tr!("cli.unknown_flag", flag = *flag))),
			None => Ok(()),
		}
	}
}

/// The command `args` (without the program name) name.
fn parse(args: &[String]) -> Result<Command, Error> {
	let (command, rest) = args
		.split_first()
		.ok_or_else(|| Error::Usage(tr!("cli.no_command").into_owned()))?;
	let mut flags = Flags::new(rest)?;
	let command = match command.as_str() {
		"serve" => Command::Serve {
			listen:  flags
				.take("--listen")?
				.unwrap_or_else(|| SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_MESH_PORT))),
			key_dir: flags.take("--key-dir")?,
		},
		"connect" => {
			let to = flags
				.take("--to")?
				.ok_or_else(|| Error::Usage(tr!("cli.required", command = "connect", flag = "--to")))?;
			let id = flags
				.take::<String>("--id")?
				.ok_or_else(|| Error::Usage(tr!("cli.required", command = "connect", flag = "--id")))?;
			let id = NodeId::parse(&id).map_err(|error| {
				Error::Usage(tr!("cli.flag_error", flag = "--id", error = error.to_string()))
			})?;
			let samples = flags.take("--samples")?.unwrap_or(200);
			if samples == 0 {
				return Err(Error::Usage(tr!("cli.minimum_one", flag = "--samples")));
			}
			let bytes = flags.take("--bytes")?.unwrap_or(1 << 30);
			let download = flags.take("--download-bytes")?;
			if download == Some(0) {
				return Err(Error::Usage(tr!("cli.minimum_one", flag = "--download-bytes")));
			}
			Command::Connect { to, id, samples, bytes, download }
		},
		other => return Err(Error::Usage(tr!("cli.unknown_command", command = other))),
	};
	flags.finish()?;
	Ok(command)
}

fn main() -> ExitCode {
	i18n::use_system_locale();
	let args: Vec<String> = std::env::args().skip(1).collect();
	let command = match parse(&args) {
		Ok(command) => command,
		Err(error) => {
			eprintln!("netbench: {error}\n{}\n{USAGE}", tr!("cli.usage"));
			return ExitCode::from(2);
		},
	};
	let runtime = match tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.build()
	{
		Ok(runtime) => runtime,
		Err(error) => {
			eprintln!("netbench: {}", tr!("cli.runtime", error = error.to_string()));
			return ExitCode::FAILURE;
		},
	};
	let result = runtime.block_on(async move {
		match command {
			Command::Serve { listen, key_dir } => serve(listen, key_dir).await,
			Command::Connect { to, id, samples, bytes, download } => {
				connect(to, id, samples, bytes, download).await
			},
		}
	});
	match result {
		Ok(code) => code,
		Err(error) => {
			eprintln!("netbench: {error}");
			let mut cause = std::error::Error::source(&error);
			while let Some(error) = cause {
				eprintln!("{}", tr!("cli.cause", error = error.to_string()));
				cause = error.source();
			}
			ExitCode::FAILURE
		},
	}
}

/// Serves the bench protocol on `listen` until Ctrl-C.
async fn serve(listen: SocketAddr, key_dir: Option<PathBuf>) -> Result<ExitCode, Error> {
	let key = match &key_dir {
		Some(dir) => NodeKey::load_or_create(dir, KeyFiles::NODE),
		None => NodeKey::generate_ephemeral(),
	}
	.map_err(Error::Key)?;
	let book: Arc<dyn PeerBook> = Arc::new(StaticBook::default());
	let net = Net::bind(support::config(key, vec![BENCH], book, Arc::new(AllowAll), listen))
		.map_err(Error::Bind)?;
	let mut listener = net
		.listen(BENCH, ProtocolOpts::default())
		.map_err(Error::Listen)?;
	let bound = net.local_addr().map_err(Error::Bind)?;
	println!("node {}", net.id());
	println!(
		"{}",
		tr!(
			"cli.bench.serving",
			protocol = BENCH.escape_ascii().to_string(),
			bound = bound.to_string()
		)
	);
	for way in net.local_ways() {
		println!("way {way}");
	}
	let serving = tokio::spawn(async move {
		while let Some(conn) = listener.accept().await {
			tokio::spawn(async move {
				support::answer_streams(conn.clone()).await;
				if let Some(stats) = conn.path_stats().filter(|stats| stats.sent_bytes >= BULK) {
					sending(&stats);
				}
			});
		}
	});
	let _ = tokio::signal::ctrl_c().await;
	serving.abort();
	net.shutdown().await;
	Ok(ExitCode::SUCCESS)
}

/// A fresh client node bound at `local` that knows the server from `book`.
fn client(book: &Arc<dyn PeerBook>, local: SocketAddr) -> Result<Net, Error> {
	let key = NodeKey::generate_ephemeral().map_err(Error::Key)?;
	let config = support::config(key, vec![BENCH], Arc::clone(book), Arc::new(AllowAll), local);
	Net::bind(config).map_err(Error::Bind)
}

/// How much a connection must have sent for the server to report it
/// ([`sending`]): a download's, not a cold connect's or the echoes'.
const BULK: u64 = 1 << 20;

/// What sending cost a finished connection's path, from the server's
/// counters: losses and congestion events (a receiver that drops datagrams
/// shows here, not on its own side), the congestion window and the MTU.
fn sending(stats: &PathStats) {
	let lost = stats.lost_packets.saturating_sub(stats.lost_plpmtud_probes);
	println!(
		"INFO sent {} bytes in {} packets: {lost} lost ({:.3} %), {} congestion events ({} \
		 spurious), cwnd {} bytes, mtu {}, rtt {:.3} ms",
		stats.sent_bytes,
		stats.sent_packets,
		lost as f64 * 100.0 / stats.sent_packets.max(1) as f64,
		stats.congestion_events,
		stats.spurious_congestion_events,
		stats.cwnd,
		stats.current_mtu,
		ms(stats.rtt),
	);
}

/// What receiving the download cost the path, from the client's counters
/// `before` and `after` it: the path MTU, the datagrams' mean size, and
/// how many datagrams came in per one sent back (nearly all ACKs), with
/// whether the server asked for its ACK frequency.
fn receiving(before: &PathStats, after: &PathStats) {
	let came = after.udp_rx.datagrams - before.udp_rx.datagrams;
	let bytes = after.udp_rx.bytes - before.udp_rx.bytes;
	let went = after.udp_tx.datagrams - before.udp_tx.datagrams;
	let acks = (after.frame_tx.acks + after.frame_tx.path_acks)
		- (before.frame_tx.acks + before.frame_tx.path_acks);
	println!(
		"INFO download: {came} datagrams in, {went} out, {acks} ACK frames sent; {} ACK frequency \
		 requests heard",
		after.frame_rx.ack_frequency
	);
	measure("lan.download.path_mtu", f64::from(after.current_mtu));
	measure("lan.download.datagram_bytes", bytes as f64 / came.max(1) as f64);
	measure("lan.download.datagrams_per_reply", came as f64 / went.max(1) as f64);
}

/// Times `samples` cold connects (each from a fresh node) and echoes, then
/// `bytes` over one stream, and (`download`) that many bytes back from the
/// server over another, against the server `id` at `to`.
async fn connect(
	to: Way,
	id: NodeId,
	samples: usize,
	bytes: u64,
	download: Option<u64>,
) -> Result<ExitCode, Error> {
	let local = match &to {
		Way::Direct { host, .. } if host.parse::<Ipv6Addr>().is_ok() => {
			SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
		},
		Way::Direct { .. } => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
		Way::Relay => {
			return Err(Error::Usage(tr!("cli.bench.udp_way", flag = "--to", scheme = "udp:")));
		},
	};
	let book: Arc<dyn PeerBook> = Arc::new(StaticBook::new([(id, vec![to.clone()])]));

	println!(
		"{}",
		tr!("cli.cold_connects", samples = samples, node = id.to_string(), way = to.to_string())
	);
	let mut cold = Vec::with_capacity(samples);
	for _ in 0..samples {
		let net = client(&book, local)?;
		let start = Instant::now();
		let conn = net.connect(id, BENCH).await.map_err(Error::Connect)?;
		cold.push(start.elapsed());
		conn.close(0, b"done");
		tokio::spawn(async move { net.shutdown().await });
	}

	let net = client(&book, local)?;
	let conn = net.connect(id, BENCH).await.map_err(Error::Connect)?;
	println!("{}", tr!("cli.echoes", samples = samples));
	let mut echoes = Vec::with_capacity(samples);
	for _ in 0..samples {
		echoes.push(support::echo(&conn).await);
	}
	let rtt = conn.rtt().unwrap_or_default();
	println!("{}", tr!("cli.send_bytes", bytes = bytes));
	let stream = conn.open_stream().await.map_err(Error::Stream)?;
	let (sent, took) = support::sink(stream.send, stream.recv, bytes, None).await;
	let downloaded = match download {
		Some(bytes) => {
			println!("{}", tr!("cli.receive_bytes", bytes = bytes));
			let before = conn.path_stats();
			let stream = conn.open_stream().await.map_err(Error::Stream)?;
			let downloaded = support::download(stream.send, stream.recv, bytes).await;
			if let (Some(before), Some(after)) = (before, conn.path_stats()) {
				receiving(&before, &after);
			}
			Some(downloaded)
		},
		None => None,
	};
	conn.close(0, b"done");
	net.shutdown().await;

	let (p50, p99) = (percentile(&mut cold, 0.5), percentile(&mut cold, 0.99));
	let rate = mbit(sent, took);
	measure("lan.rtt_ms", ms(rtt));
	measure("lan.echo.min_ms", ms(percentile(&mut echoes, 0.0)));
	measure("lan.echo.p50_ms", ms(percentile(&mut echoes, 0.5)));
	measure("lan.cold_connect.p50_ms", ms(p50));
	measure("lan.cold_connect.p99_ms", ms(p99));
	measure("lan.cold_connect.p50_over_rtt_ms", ms(p50.saturating_sub(rtt)));
	measure("lan.throughput_mbit", rate);
	let connects = p50 <= rtt + Duration::from_millis(3);
	let moves = rate >= 900.0;
	let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
	println!(
		"CHECK cold connect p50 {:.3} ms <= rtt {:.3} ms + 3 ms: {}",
		ms(p50),
		ms(rtt),
		verdict(connects)
	);
	println!("CHECK throughput {rate:.0} Mbit/s >= 900 Mbit/s: {}", verdict(moves));
	let fetches = downloaded.is_none_or(|(received, took)| {
		let rate = mbit(received, took);
		measure("lan.download_throughput_mbit", rate);
		let ok = rate >= 900.0;
		println!("CHECK download throughput {rate:.0} Mbit/s >= 900 Mbit/s: {}", verdict(ok));
		ok
	});
	Ok(if connects && moves && fetches {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	})
}
