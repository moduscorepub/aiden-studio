//! An endpoint outlives the socket the system takes away from it. iOS
//! reclaims a suspended app's sockets: they turn defunct, receives fail
//! with `ENOTCONN` and sends with `EPIPE`. An endpoint that took that for
//! the end of its socket would stop for good, and every dial after the app
//! came back would fail until it restarted; instead its socket moves to a
//! fresh one and it dials again.
//!
//! macOS defuncts a process's sockets the way iOS does when asked
//! (`pid_shutdown_sockets`), which the test does to its own: it runs in a
//! process of its own, alone in its binary.
//!
//! Run: `cargo test -p aiden-net --features testing --test defunct`.
#![cfg(target_vendor = "apple")]

use std::{
	net::{Ipv4Addr, SocketAddr, UdpSocket},
	sync::Arc,
	time::Duration,
};

use parking_lot::Mutex;
use aiden_net::{
	NodeKey,
	direct::Candidates,
	punch::{self, PunchConfig},
	race,
	tls::{self, ClientAuth, DEFAULT_UDP_PAYLOAD, TlsOpts},
};
use tokio::time::timeout;

unsafe extern "C" {
	/// XNU's `pid_shutdown_sockets`: defuncts the sockets of process `pid`
	/// at `level`, as iOS does to a suspended app's. Exported by libSystem.
	fn pid_shutdown_sockets(pid: libc::c_int, level: libc::c_int) -> libc::c_int;
}

/// `SHUTDOWN_SOCKET_LEVEL_DISCONNECT_ALL`: every socket.
const DISCONNECT_ALL: libc::c_int = 2;

/// How long a dial on loopback may take.
const WAIT: Duration = Duration::from_secs(5);

/// The protocol both ends speak.
fn opts() -> TlsOpts {
	TlsOpts {
		alpns:           vec![b"defunct".as_slice()],
		idle:            Duration::from_secs(10),
		bidi:            4,
		uni:             4,
		early_data:      false,
		client_auth:     ClientAuth::Off,
		max_udp_payload: DEFAULT_UDP_PAYLOAD,
		congestion:      tls::Congestion::Cubic,
		legacy_until:    aiden_net::LEGACY_UNTIL,
	}
}

/// Defuncts every socket of this process.
fn take_sockets() {
	let pid = libc::c_int::try_from(std::process::id()).expect("a pid");
	// SAFETY: a plain syscall on this process; it only changes the state of
	// its sockets, whose next operations then fail.
	let taken = unsafe { pid_shutdown_sockets(pid, DISCONNECT_ALL) };
	assert_eq!(taken, 0, "pid_shutdown_sockets: {}", std::io::Error::last_os_error());
}

/// Dials `server` (keyed `key`) at `to` from `from` and waits for both
/// ends.
async fn dial(from: &noq::Endpoint, to: SocketAddr, server: &noq::Endpoint, key: &NodeKey) {
	let seen = Arc::new(Mutex::new(None));
	let trusted = vec![key.fingerprint().to_owned()];
	let config = tls::client_config(trusted, seen, &opts()).expect("config");
	let dialing = from
		.connect_with(config, to, "defunct")
		.expect("the endpoint dials");
	let accepting = async { server.accept().await.expect("an incoming connection").await };
	let (dialed, accepted) = timeout(WAIT, async { tokio::join!(dialing, accepting) })
		.await
		.expect("the handshake ends in time");
	dialed.expect("dialed");
	accepted.expect("accepted");
}

/// A loopback address.
const LOOPBACK: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// A server on a fresh loopback socket, as noq binds one.
fn serve(key: &NodeKey) -> noq::Endpoint {
	let config = tls::server_config(key, &opts()).expect("server config");
	noq::Endpoint::server(config, LOOPBACK).expect("bind")
}

/// An endpoint on `socket` as a node binds it ([`punch::bind`], here
/// without a link to a relay: its UDP socket is the same), serving with
/// `key` when given.
fn node(socket: UdpSocket, key: Option<&NodeKey>) -> noq::Endpoint {
	let server = key.map(|key| tls::server_config(key, &opts()).expect("server config"));
	let defaults = if server.is_some() {
		PunchConfig::for_server()
	} else {
		PunchConfig::for_client()
	};
	let punch = PunchConfig { stun_servers: Some(Vec::new()), portmap: false, ..defaults };
	punch::bind(socket, noq::EndpointConfig::default(), server, None, Candidates::None, punch)
		.expect("a node endpoint")
		.endpoint
}

/// Where `endpoint` is reached on loopback.
fn at(endpoint: &noq::Endpoint) -> SocketAddr {
	let port = endpoint.local_addr().expect("an address").port();
	SocketAddr::new(LOOPBACK.ip(), port)
}

/// Endpoints whose sockets the system took dial again: a direct way's
/// ([`race::Dialer`]) and a node's ([`punch::bind`]); a node that serves
/// takes its port again, so clients reach it where they did before.
#[tokio::test(flavor = "multi_thread")]
async fn endpoints_carry_on_after_the_system_takes_their_sockets() {
	let key = NodeKey::generate_ephemeral().expect("a key");
	let dialer = race::Dialer::new();
	let direct = dialer.endpoint(false).expect("a direct endpoint");
	let client = node(UdpSocket::bind(LOOPBACK).expect("a socket"), None);
	let host = node(UdpSocket::bind(LOOPBACK).expect("a socket"), Some(&key));
	let hosted = at(&host);
	let before = serve(&key);
	for endpoint in [&direct, &client] {
		dial(endpoint, at(&before), &before, &key).await;
	}
	let early = noq::Endpoint::client(LOOPBACK).expect("a client");
	dial(&early, hosted, &host, &key).await;

	take_sockets();
	// Long enough for the endpoints to hear of it.
	tokio::time::sleep(Duration::from_millis(200)).await;

	let after = serve(&key);
	for endpoint in [&direct, &client] {
		dial(endpoint, at(&after), &after, &key).await;
	}
	let fresh = noq::Endpoint::client(LOOPBACK).expect("a fresh client");
	dial(&fresh, hosted, &host, &key).await;
}
