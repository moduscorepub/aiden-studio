//! NAT-PMP v0: public-address and UDP mapping requests (RFC 6886).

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
pub(super) const NAME: &str = "NAT-PMP";

/// Fetches the external IPv4 address and creates one finite UDP mapping.
pub(super) async fn map(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
) -> Result<Mapping, PortmapError> {
	let socket = control_socket(gateway, lan).await?;
	let address = exchange::<12>(&socket, &[0, 0], |bytes| response(bytes, 128, 12)).await?;
	let ip = external_ipv4(NAME, Ipv4Addr::new(address[8], address[9], address[10], address[11]))?;
	let mapping = Mapping {
		protocol: Protocol::NatPmp,
		external: SocketAddrV4::new(ip, port),
		lifetime: Duration::ZERO,
		lease:    Some(Lease::NatPmp { gateway, lan, port }),
	};
	let grant = update(&socket, port, port)
		.await
		.map(|(assigned, lifetime)| (SocketAddrV4::new(ip, assigned), lifetime));
	mapping.finish(grant).await
}

/// Renews a UDP mapping, suggesting the already assigned external port.
pub(super) async fn renew(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
	external: u16,
) -> Result<(u16, Duration), PortmapError> {
	let socket = control_socket(gateway, lan).await?;
	update(&socket, port, external).await
}

async fn update(
	socket: &UdpSocket,
	port: u16,
	external: u16,
) -> Result<(u16, Duration), PortmapError> {
	let reply = map_request(socket, port, external, LIFETIME).await?;
	grant(&reply)
}

/// Deletes only the UDP mapping for the given internal port.
pub(super) async fn delete(
	gateway: Ipv4Addr,
	lan: Ipv4Addr,
	port: u16,
) -> Result<(), PortmapError> {
	let socket = control_socket(gateway, lan).await?;
	// A nonzero internal port and zero suggested external port delete only this
	// mapping.
	map_request(&socket, port, 0, 0).await?;
	Ok(())
}

async fn map_request(
	socket: &UdpSocket,
	port: u16,
	external: u16,
	lifetime: u32,
) -> Result<[u8; 16], PortmapError> {
	exchange(socket, &request(port, external, lifetime), |bytes| {
		Ok(response(bytes, 129, 16)? && read_u16(bytes, 8) == port)
	})
	.await
}

fn request(internal: u16, external: u16, lifetime: u32) -> [u8; 12] {
	let mut bytes = [0; 12];
	bytes[1] = 1;
	bytes[4..6].copy_from_slice(&internal.to_be_bytes());
	bytes[6..8].copy_from_slice(&external.to_be_bytes());
	bytes[8..12].copy_from_slice(&lifetime.to_be_bytes());
	bytes
}

fn response(bytes: &[u8], opcode: u8, minimum: usize) -> Result<bool, PortmapError> {
	if !bytes.starts_with(&[0, opcode]) {
		return Ok(false);
	}
	let truncated = || protocol_error(NAME, format!("truncated response ({} bytes)", bytes.len()));
	if bytes.len() < 4 {
		return Err(truncated());
	}
	let code = read_u16(bytes, 2);
	if code != 0 {
		let reason = match code {
			1 => "unsupported version",
			2 => "not authorized/refused",
			3 => "network failure",
			4 => "out of resources",
			5 => "unsupported opcode",
			_ => "unknown result",
		};
		return Err(protocol_error(NAME, format!("{reason} (result {code})")));
	}
	if bytes.len() < minimum {
		return Err(truncated());
	}
	Ok(true)
}

fn grant(bytes: &[u8; 16]) -> Result<(u16, Duration), PortmapError> {
	let assigned = read_u16(bytes, 10);
	let lifetime = read_u32(bytes, 12);
	if assigned == 0 || lifetime == 0 {
		return Err(protocol_error(NAME, "empty mapping"));
	}
	Ok((assigned, Duration::from_secs(u64::from(lifetime))))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn request_encodes_udp_ports_and_lifetime() {
		assert_eq!(request(0x1234, 0xabcd, 600), [0, 1, 0, 0, 0x12, 0x34, 0xab, 0xcd, 0, 0, 2, 88]);
		assert_eq!(request(0x1234, 0, 0), [0, 1, 0, 0, 0x12, 0x34, 0, 0, 0, 0, 0, 0]);
	}

	#[test]
	fn response_reports_assigned_port_and_lifetime() {
		let bytes = [0, 129, 0, 0, 0, 0, 0, 1, 0x12, 0x34, 0xab, 0xcd, 0, 0, 1, 44];
		assert!(response(&bytes, 129, 16).unwrap());
		assert_eq!(grant(&bytes).unwrap(), (0xabcd, Duration::from_secs(300)));
		assert!(!response(&bytes, 128, 12).unwrap());
	}

	#[test]
	fn response_rejects_errors_and_truncation() {
		let error = response(&[0, 129, 0, 4], 129, 16).unwrap_err();
		assert!(
			matches!(error, PortmapError::Protocol { protocol: "NAT-PMP", detail } if detail.contains("out of resources (result 4)"))
		);
		let error = response(&[0, 128, 0, 0, 0, 0, 0, 0, 203, 0, 113], 128, 12).unwrap_err();
		assert!(
			matches!(error, PortmapError::Protocol { protocol: "NAT-PMP", detail } if detail.contains("truncated"))
		);
	}
}
