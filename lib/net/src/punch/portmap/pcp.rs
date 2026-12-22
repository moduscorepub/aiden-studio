//! PCP v2 MAP: 24-byte common header and 36-byte UDP mapping body (RFC 6887).

use std::{
	net::{Ipv4Addr, SocketAddrV4},
	time::Duration,
};

use tokio::net::UdpSocket;

use super::{
	LIFETIME, Lease, Mapping, PortmapError, Protocol, control_socket, exchange, external_ipv4,
	protocol_error, read_u16, read_u32,
};

/// Protocol name used in display and errors.
pub(super) const NAME: &str = "PCP";
const NO_SUGGESTION: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);

/// Creates a finite UDP mapping identified by a fresh 96-bit nonce.
pub(super) async fn map(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
) -> Result<Mapping, PortmapError> {
	let mut nonce = [0; 12];
	getrandom::fill(&mut nonce).map_err(PortmapError::Random)?;
	let socket = control_socket(gateway, lan).await?;
	let mapping = Mapping {
		protocol: Protocol::Pcp,
		external: NO_SUGGESTION,
		lifetime: Duration::ZERO,
		lease:    Some(Lease::Pcp { gateway, lan, port, nonce }),
	};
	let grant = update(&socket, lan, port, nonce, NO_SUGGESTION).await;
	mapping.finish(grant).await
}

/// Renews a UDP mapping using its original nonce and last external endpoint.
pub(super) async fn renew(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
	nonce: [u8; 12],
	external: SocketAddrV4,
) -> Result<(SocketAddrV4, Duration), PortmapError> {
	let socket = control_socket(gateway, lan).await?;
	update(&socket, lan, port, nonce, external).await
}

async fn update(
	socket: &UdpSocket,
	lan: Ipv4Addr,
	port: u16,
	nonce: [u8; 12],
	external: SocketAddrV4,
) -> Result<(SocketAddrV4, Duration), PortmapError> {
	let answer = map_request(socket, lan, port, nonce, external, LIFETIME).await?;
	grant(&answer)
}

/// Deletes the mapping using its original client address, port and nonce.
pub(super) async fn delete(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
	nonce: [u8; 12],
) -> Result<(), PortmapError> {
	let socket = control_socket(gateway, lan).await?;
	map_request(&socket, lan, port, nonce, NO_SUGGESTION, 0).await?;
	Ok(())
}

async fn map_request(
	socket: &UdpSocket,
	lan: Ipv4Addr,
	port: u16,
	nonce: [u8; 12],
	external: SocketAddrV4,
	lifetime: u32,
) -> Result<[u8; 60], PortmapError> {
	exchange(socket, &request(lan, port, nonce, external, lifetime), |bytes| {
		response(bytes, port, &nonce)
	})
	.await
}

fn request(
	lan: Ipv4Addr,
	port: u16,
	nonce: [u8; 12],
	external: SocketAddrV4,
	lifetime: u32,
) -> [u8; 60] {
	let mut bytes = [0; 60];
	bytes[0] = 2;
	bytes[1] = 1;
	bytes[4..8].copy_from_slice(&lifetime.to_be_bytes());
	bytes[8..24].copy_from_slice(&lan.to_ipv6_mapped().octets());
	bytes[24..36].copy_from_slice(&nonce);
	bytes[36] = 17;
	bytes[40..42].copy_from_slice(&port.to_be_bytes());
	bytes[42..44].copy_from_slice(&external.port().to_be_bytes());
	bytes[44..60].copy_from_slice(&external.ip().to_ipv6_mapped().octets());
	bytes
}

fn response(bytes: &[u8], port: u16, nonce: &[u8; 12]) -> Result<bool, PortmapError> {
	if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] & 128 != 0 {
		return Err(protocol_error(NAME, "unsupported version: gateway answered NAT-PMP version 0"));
	}
	if !bytes.starts_with(&[2, 129]) {
		return Ok(false);
	}
	let truncated =
		|| protocol_error(NAME, format!("truncated MAP response ({} bytes)", bytes.len()));
	let code = *bytes.get(3).ok_or_else(truncated)?;
	if code != 0 {
		let reason = match code {
			1 => "unsupported version",
			2 => "not authorized",
			3 => "malformed request",
			4 => "unsupported opcode",
			5 => "unsupported option",
			6 => "malformed option",
			7 => "network failure",
			8 => "out of resources",
			9 => "unsupported protocol",
			10 => "user exceeded quota",
			11 => "cannot provide external address/port",
			12 => "address mismatch (client IP differs from packet source)",
			13 => "excessive remote peers",
			_ => "unknown result",
		};
		return Err(protocol_error(NAME, format!("{reason} (result {code})")));
	}
	if bytes.len() < 60 {
		return Err(truncated());
	}
	Ok(bytes[24..36] == nonce[..] && bytes[36] == 17 && read_u16(bytes, 40) == port)
}

fn grant(bytes: &[u8; 60]) -> Result<(SocketAddrV4, Duration), PortmapError> {
	if bytes[44..56] != Ipv4Addr::UNSPECIFIED.to_ipv6_mapped().octets()[..12] {
		return Err(protocol_error(NAME, "non-IPv4 external address"));
	}
	let ip = external_ipv4(NAME, Ipv4Addr::new(bytes[56], bytes[57], bytes[58], bytes[59]))?;
	let external_port = read_u16(bytes, 42);
	let lifetime = read_u32(bytes, 4);
	if external_port == 0 || lifetime == 0 {
		return Err(protocol_error(NAME, "empty mapping"));
	}
	Ok((SocketAddrV4::new(ip, external_port), Duration::from_secs(u64::from(lifetime))))
}

#[cfg(test)]
mod tests {
	use super::*;

	const NONCE: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
	const LAN: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 2);
	const WAN: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 9), 0xabcd);
	const PORT: u16 = 0x1234;

	#[test]
	fn request_encodes_udp_endpoints_nonce_and_lifetime() {
		assert_eq!(request(LAN, PORT, NONCE, WAN, 600), [
			2, 1, 0, 0, 0, 0, 2, 88, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 192, 168, 1, 2, 1, 2, 3,
			4, 5, 6, 7, 8, 9, 10, 11, 12, 17, 0, 0, 0, 0x12, 0x34, 0xab, 0xcd, 0, 0, 0, 0, 0, 0, 0, 0,
			0, 0, 255, 255, 203, 0, 113, 9,
		]);
	}

	#[test]
	fn response_checks_mapping_identity_and_reports_assigned_endpoint() {
		let mut bytes = [0; 60];
		bytes[..8].copy_from_slice(&[2, 129, 0, 0, 0, 0, 1, 44]);
		bytes[24..36].copy_from_slice(&NONCE);
		bytes[36..44].copy_from_slice(&[17, 0, 0, 0, 0x12, 0x34, 0xab, 0xcd]);
		bytes[44..60].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 203, 0, 113, 9]);
		assert!(response(&bytes, PORT, &NONCE).unwrap());
		assert_eq!(grant(&bytes).unwrap(), (WAN, Duration::from_secs(300)));
		assert!(!response(&bytes, PORT, &[0; 12]).unwrap());
		assert!(!response(&bytes, PORT + 1, &NONCE).unwrap());
		assert!(matches!(response(&bytes[..59], PORT, &NONCE), Err(PortmapError::Protocol { .. })));
	}

	#[test]
	fn response_reports_nat_pmp_fallback_and_pcp_errors() {
		let error = response(&[0, 128, 0, 1], PORT, &NONCE).unwrap_err();
		assert!(
			matches!(error, PortmapError::Protocol { protocol: "PCP", detail } if detail.contains("NAT-PMP version 0"))
		);
		let error = response(&[2, 129, 0, 11], PORT, &NONCE).unwrap_err();
		assert!(
			matches!(error, PortmapError::Protocol { protocol: "PCP", detail } if detail.contains("cannot provide external address/port (result 11)"))
		);
	}
}
