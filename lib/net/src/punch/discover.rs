//! Local interfaces and STUN reflection on the punch socket.

use std::{
	net::{IpAddr, Ipv4Addr, SocketAddr},
	time::Duration,
};

use aiden_os::net;
use tokio::{
	task::JoinSet,
	time::{MissedTickBehavior, interval},
};

use super::{
	mux::UdpHandle,
	stun,
	types::{HostInfo, Nat, PunchConfig},
};
use crate::{direct::is_virtual, tailscale::is_tailnet};

const STUN_SERVERS: [(&str, u16); 4] = [
	("stun.cloudflare.com", 3478),
	("stun.l.google.com", 19302),
	("stun1.l.google.com", 19302),
	("global.stun.twilio.com", 3478),
];
const STUN_TIMEOUT: Duration = Duration::from_millis(1500);
const RETRY_INTERVAL: Duration = Duration::from_millis(300);

/// The host's usable interface addresses and default route, without STUN.
#[must_use]
pub fn local_host_info() -> HostInfo {
	let primary = net::primary();
	let mut preferred = HostInfo::default();
	let mut fallback = HostInfo::default();
	for address in net::addresses().unwrap_or_default() {
		if !address.up || is_virtual(&address.interface) {
			continue;
		}
		let info = if primary
			.as_ref()
			.is_some_and(|p| p.interface == address.interface)
		{
			&mut preferred
		} else {
			&mut fallback
		};
		match address.ip.to_canonical() {
			IpAddr::V4(ip)
				if !ip.is_unspecified()
					&& !ip.is_loopback()
					&& !ip.is_link_local()
					&& !is_tailnet(IpAddr::V4(ip)) =>
			{
				info.local_v4.get_or_insert(ip);
				if ip.is_private() {
					info.lan.get_or_insert(ip);
				}
			},
			// Global unicast space (2000::/3), excluding local and multicast
			// addresses.
			IpAddr::V6(ip) if ip.segments()[0] & 0xe000 == 0x2000 => {
				info.ipv6.get_or_insert(ip);
			},
			_ => {},
		}
	}
	HostInfo {
		local_v4: preferred.local_v4.or(fallback.local_v4),
		lan: preferred.lan.or(fallback.lan),
		ipv6: preferred.ipv6.or(fallback.ipv6),
		gateway: match primary.and_then(|p| p.router) {
			Some(IpAddr::V4(ip)) => Some(ip),
			_ => None,
		},
		..preferred
	}
}

struct Reflection {
	server:  SocketAddr,
	txn:     [u8; 12],
	request: Vec<u8>,
	mapped:  Option<SocketAddr>,
}

/// Queries STUN servers on the punch socket, returning answers in server order.
/// Run only one reflection at a time per socket.
pub async fn stun_reflect(
	udp: &UdpHandle,
	servers: &[SocketAddr],
	timeout: Duration,
) -> Vec<(SocketAddr, SocketAddr)> {
	if servers.is_empty() {
		return Vec::new();
	}

	let mut queries: Vec<_> = servers
		.iter()
		.filter_map(|&server| {
			let txn = stun::random_txn().ok()?;
			Some(Reflection { server, txn, request: stun::request(txn, "aiden"), mapped: None })
		})
		.collect();
	let rx = udp.stun_rx();
	let mut remaining = queries.len();
	let _ = tokio::time::timeout(timeout, async {
		let mut retry = interval(RETRY_INTERVAL);
		retry.set_missed_tick_behavior(MissedTickBehavior::Skip);
		while remaining != 0 {
			tokio::select! {
				_ = retry.tick() => {
					for query in queries.iter().filter(|query| query.mapped.is_none()) {
						let _ = udp.send_raw(query.server, &query.request).await;
					}
				},
				packet = rx.recv_async() => {
					let Ok(packet) = packet else { break };
					let Some((txn, mapped)) = stun::parse(&packet.data) else { continue };
					let from = unmap(packet.from);
					if let Some(query) = queries.iter_mut().find(|query| {
						query.mapped.is_none() && query.txn == txn && unmap(query.server) == from
					}) {
						query.mapped = Some(unmap(mapped));
						remaining -= 1;
					}
				},
			}
		}
	})
	.await;
	queries
		.into_iter()
		.filter_map(|query| Some((query.server, query.mapped?)))
		.collect()
}

/// Queries the supplied STUN servers, or resolves and queries public servers.
/// An explicitly empty list disables discovery without doing any I/O.
pub async fn reflect_default(
	udp: &UdpHandle,
	custom_servers: Option<&[SocketAddr]>,
	timeout: Duration,
) -> Vec<(SocketAddr, SocketAddr)> {
	if let Some(servers) = custom_servers {
		return stun_reflect(udp, servers, timeout).await;
	}

	let mut lookups = JoinSet::new();
	for (host, port) in STUN_SERVERS {
		lookups.spawn(async move {
			tokio::time::timeout(STUN_TIMEOUT, aiden_os::lookup(host, port))
				.await
				.ok()?
				.ok()
		});
	}
	let mut servers = Vec::new();
	while let Some(result) = lookups.join_next().await {
		if let Ok(Some(addresses)) = result {
			for addr in addresses.into_iter().filter(SocketAddr::is_ipv4) {
				if !servers.contains(&addr) {
					servers.push(addr);
				}
			}
		}
	}
	stun_reflect(udp, &servers, timeout).await
}

/// The first IPv4 mapping and how it varies across the reporting servers.
#[must_use]
pub fn classify_nat(
	local_v4: Option<Ipv4Addr>,
	sightings: &[(SocketAddr, SocketAddr)],
) -> (Option<Ipv4Addr>, Option<SocketAddr>, Nat) {
	let mut mapped_v4 = sightings.iter().filter_map(|&(_, addr)| match unmap(addr) {
		SocketAddr::V4(addr) => Some(addr),
		SocketAddr::V6(_) => None,
	});
	let Some(first) = mapped_v4.next() else {
		return (None, None, Nat::Unknown);
	};
	let public_v4 = Some(*first.ip());
	let nat = if local_v4 == public_v4 {
		Nat::Open
	} else if mapped_v4.all(|addr| addr == first) {
		Nat::Easy
	} else {
		Nat::Hard
	};
	(public_v4, Some(SocketAddr::V4(first)), nat)
}

/// Discovers the host's local addresses, public mapping, and NAT behavior.
pub async fn discover_host(udp: &UdpHandle, config: &PunchConfig) -> HostInfo {
	let mut info = local_host_info();
	let custom = config.stun_servers.as_deref();
	let reflect = match custom {
		Some(servers) => !servers.is_empty(),
		None => !udp.local_addr().ip().to_canonical().is_loopback(),
	};
	if reflect {
		let sightings = reflect_default(udp, custom, STUN_TIMEOUT).await;
		(info.public_v4, info.reflexive_v4, info.nat) = classify_nat(info.local_v4, &sightings);
	}
	if let Some(forced) = config.force_nat {
		info.nat = forced;
	}
	info
}

/// Refreshes the punch socket's NAT mappings with up to two STUN servers.
pub async fn send_keepalive(udp: &UdpHandle, servers: &[SocketAddr]) {
	if servers.is_empty() {
		return;
	}
	let Ok(txn) = stun::random_txn() else { return };
	let request = stun::request(txn, "aiden");
	for &server in servers.iter().take(2) {
		let _ = udp.send_raw(server, &request).await;
	}
}

const fn unmap(addr: SocketAddr) -> SocketAddr {
	if let SocketAddr::V6(v6) = addr
		&& let Some(ip) = v6.ip().to_ipv4_mapped()
	{
		return SocketAddr::new(IpAddr::V4(ip), v6.port());
	}
	addr
}

#[cfg(test)]
mod tests {
	use std::{
		future::{Future as _, poll_fn},
		io::IoSliceMut,
		pin::pin,
		task::{Context, Poll, Waker},
	};

	use noq::{AsyncUdpSocket as _, udp::RecvMeta};
	use tokio::{net::UdpSocket, time::timeout};

	use super::{super::mux::Mux, *};

	#[test]
	fn classifies_only_canonical_v4_mappings() {
		let server = "127.0.0.1:3478".parse().unwrap();
		let v6 = "[2001:db8::1]:4000".parse().unwrap();
		let v4: SocketAddr = "192.0.2.1:4000".parse().unwrap();
		let mapped_v6 = "[::ffff:192.0.2.1]:4000".parse().unwrap();
		let other_port = "192.0.2.1:4001".parse().unwrap();
		let IpAddr::V4(public) = v4.ip() else {
			unreachable!()
		};
		let local = Some(Ipv4Addr::new(192, 168, 1, 2));

		assert_eq!(classify_nat(local, &[]), (None, None, Nat::Unknown));
		assert_eq!(classify_nat(local, &[(server, v6)]), (None, None, Nat::Unknown));
		assert_eq!(
			classify_nat(Some(public), &[(server, mapped_v6), (server, other_port)]),
			(Some(public), Some(v4), Nat::Open),
		);
		assert_eq!(
			classify_nat(local, &[(server, v6), (server, mapped_v6), (server, v4)]),
			(Some(public), Some(v4), Nat::Easy),
		);
		assert_eq!(
			classify_nat(local, &[(server, mapped_v6), (server, other_port)]),
			(Some(public), Some(v4), Nat::Hard),
		);
	}

	fn loopback_mux() -> (Mux, UdpHandle) {
		let socket = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
		socket.set_nonblocking(true).unwrap();
		Mux::new(socket, None, None).unwrap()
	}

	async fn reply(server: &UdpSocket, mapped: SocketAddr, drop_first: bool) {
		let mut buf = [0; 128];
		let (len, from) = server.recv_from(&mut buf).await.unwrap();
		assert!(stun::is_stun(&buf[..len]));
		let txn = buf[8..20].try_into().unwrap();
		if drop_first {
			let (len, retried_from) = server.recv_from(&mut buf).await.unwrap();
			assert_eq!(retried_from, from);
			assert!(stun::is_stun(&buf[..len]));
			assert_eq!(buf[8..20], txn);
		}
		let response = stun::response(txn, mapped);
		server.send_to(&response, from).await.unwrap();
	}

	#[tokio::test]
	async fn reflects_through_mux_and_retries_unanswered_servers() {
		let (mut mux, udp) = loopback_mux();
		let first = "192.0.2.1:4000".parse().unwrap();
		let mut buf = [0; 2048];
		let mut meta = [RecvMeta::default()];
		for (second, expected) in [("192.0.2.1:4000", Nat::Easy), ("192.0.2.1:4001", Nat::Hard)] {
			let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
			let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
			let servers = [a.local_addr().unwrap(), b.local_addr().unwrap()];
			let second = second.parse().unwrap();
			let run = timeout(Duration::from_secs(3), async {
				tokio::join!(
					stun_reflect(&udp, &servers, STUN_TIMEOUT),
					reply(&a, first, false),
					reply(&b, second, true),
				)
			});
			let (sightings, (), ()) = tokio::select! {
				result = run => result.expect("both loopback STUN servers received a request"),
				result = poll_fn(|cx| mux.poll_recv(cx, &mut [IoSliceMut::new(&mut buf)], &mut meta)) => {
					panic!("the mux exposed a STUN packet to QUIC: {result:?}");
				},
			};
			assert_eq!(sightings, [(servers[0], first), (servers[1], second)]);
			assert_eq!(classify_nat(Some(Ipv4Addr::LOCALHOST), &sightings).2, expected);
		}
	}

	#[tokio::test]
	async fn empty_server_override_neither_resolves_nor_waits() {
		let (_mux, udp) = loopback_mux();
		let mut reflection = pin!(reflect_default(&udp, Some(&[]), STUN_TIMEOUT));
		let mut cx = Context::from_waker(Waker::noop());
		assert_eq!(reflection.as_mut().poll(&mut cx), Poll::Ready(Vec::new()));
	}
}
