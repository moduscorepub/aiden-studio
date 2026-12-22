//! STUN Binding messages (RFC 8489) for discovering our public UDP address.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

/// The STUN magic cookie, in host byte order.
pub const MAGIC: u32 = 0x2112_a442;

const MAGIC_HI: u16 = (MAGIC >> 16) as u16;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const MAPPED_ADDRESS: u16 = 0x0001;
const XOR_MAPPED_ADDRESS: u16 = 0x0020;
const SOFTWARE: u16 = 0x8022;
const FINGERPRINT: u16 = 0x8028;
const FINGERPRINT_XOR: u32 = 0x5354_554e;

/// Identifies potential STUN datagrams by the first two bits and magic cookie.
#[must_use]
pub fn is_stun(packet: &[u8]) -> bool {
	packet.len() >= 20 && (packet[0] & 0xc0) == 0 && packet[4..8] == MAGIC.to_be_bytes()
}

/// Generates the random transaction ID for a Binding request.
pub fn random_txn() -> Result<[u8; 12], getrandom::Error> {
	let mut txn = [0; 12];
	getrandom::fill(&mut txn)?;
	Ok(txn)
}

/// Encodes a Binding request with SOFTWARE and an IEEE CRC-32 FINGERPRINT.
///
/// # Panics
/// Panics if the software name and attributes do not fit a STUN message.
#[must_use]
pub fn request(txn: [u8; 12], software: &str) -> Vec<u8> {
	let software = software.as_bytes();
	let sw_len = u16::try_from(software.len()).expect("software name fits a STUN attribute");
	let padded = software.len().next_multiple_of(4);
	// The header length includes FINGERPRINT even though the CRC excludes it.
	let body_len = u16::try_from(4 + padded + 8).expect("attributes fit a STUN message");
	let mut packet = message(BINDING_REQUEST, body_len, txn);
	packet.extend_from_slice(&SOFTWARE.to_be_bytes());
	packet.extend_from_slice(&sw_len.to_be_bytes());
	packet.extend_from_slice(software);
	packet.resize(20 + 4 + padded, 0);
	let fingerprint = crc32(&packet) ^ FINGERPRINT_XOR;
	packet.extend_from_slice(&FINGERPRINT.to_be_bytes());
	packet.extend_from_slice(&4u16.to_be_bytes());
	packet.extend_from_slice(&fingerprint.to_be_bytes());
	packet
}

/// Parses a Binding success response, preferring XOR-MAPPED-ADDRESS over
/// MAPPED-ADDRESS and checking FINGERPRINT if present.
#[must_use]
pub fn parse(packet: &[u8]) -> Option<([u8; 12], SocketAddr)> {
	let (header, mut attrs) = packet.split_first_chunk::<20>()?;
	let (head, txn) = header.split_last_chunk::<12>()?;
	if head[..2] != BINDING_SUCCESS.to_be_bytes()
		|| head[4..] != MAGIC.to_be_bytes()
		|| usize::from(u16::from_be_bytes([head[2], head[3]])) != attrs.len()
	{
		return None;
	}

	let mut plain = None;
	let mut xored = None;
	while !attrs.is_empty() {
		let (&[t0, t1, l0, l1], rest) = attrs.split_first_chunk::<4>()?;
		let len = usize::from(u16::from_be_bytes([l0, l1]));
		let value = rest.get(..len)?;
		let tail = rest.get(len.next_multiple_of(4)..)?;
		match u16::from_be_bytes([t0, t1]) {
			MAPPED_ADDRESS if plain.is_none() => plain = decode(value, None),
			XOR_MAPPED_ADDRESS if xored.is_none() => xored = decode(value, Some(txn)),
			FINGERPRINT => {
				let expected = u32::from_be_bytes(value.try_into().ok()?);
				if !tail.is_empty()
					|| (crc32(&packet[..packet.len() - attrs.len()]) ^ FINGERPRINT_XOR) != expected
				{
					return None;
				}
			},
			_ => {},
		}
		attrs = tail;
	}
	Some((*txn, xored.or(plain)?))
}

/// Encodes a Binding success response for a loopback STUN server.
#[must_use]
pub fn response(txn: [u8; 12], mapped: SocketAddr) -> Vec<u8> {
	let (family, len) = if mapped.is_ipv4() { (1, 8u16) } else { (2, 20) };
	let mut packet = message(BINDING_SUCCESS, 4 + len, txn);
	packet.extend_from_slice(&XOR_MAPPED_ADDRESS.to_be_bytes());
	packet.extend_from_slice(&len.to_be_bytes());
	packet.extend_from_slice(&[0, family]);
	packet.extend_from_slice(&(mapped.port() ^ MAGIC_HI).to_be_bytes());
	match mapped {
		SocketAddr::V4(addr) => {
			packet.extend_from_slice(&(u32::from(*addr.ip()) ^ MAGIC).to_be_bytes());
		},
		SocketAddr::V6(addr) => {
			let mut ip = addr.ip().octets();
			xor_ipv6(&mut ip, &txn);
			packet.extend_from_slice(&ip);
		},
	}
	packet
}

fn message(kind: u16, body_len: u16, txn: [u8; 12]) -> Vec<u8> {
	let mut packet = Vec::with_capacity(20 + usize::from(body_len));
	packet.extend_from_slice(&kind.to_be_bytes());
	packet.extend_from_slice(&body_len.to_be_bytes());
	packet.extend_from_slice(&MAGIC.to_be_bytes());
	packet.extend_from_slice(&txn);
	packet
}

fn decode(value: &[u8], txn: Option<&[u8; 12]>) -> Option<SocketAddr> {
	let (&[_, family, p0, p1], ip) = value.split_first_chunk::<4>()?;
	let mut port = u16::from_be_bytes([p0, p1]);
	if txn.is_some() {
		port ^= MAGIC_HI;
	}
	match family {
		0x01 => {
			let mut ip = u32::from_be_bytes(ip.try_into().ok()?);
			if txn.is_some() {
				ip ^= MAGIC;
			}
			Some(SocketAddr::new(Ipv4Addr::from(ip).into(), port))
		},
		0x02 => {
			let mut ip = ip.try_into().ok()?;
			if let Some(txn) = txn {
				xor_ipv6(&mut ip, txn);
			}
			Some(SocketAddr::new(Ipv6Addr::from(ip).into(), port))
		},
		_ => None,
	}
}

fn xor_ipv6(ip: &mut [u8; 16], txn: &[u8; 12]) {
	for (byte, mask) in ip
		.iter_mut()
		.zip(MAGIC.to_be_bytes().into_iter().chain(*txn))
	{
		*byte ^= mask;
	}
}

// Bitwise IEEE CRC-32 is sufficient for the small Binding messages.
fn crc32(data: &[u8]) -> u32 {
	let mut crc = !0u32;
	for &byte in data {
		crc ^= u32::from(byte);
		for _ in 0..8 {
			crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
		}
	}
	!crc
}

#[cfg(test)]
mod tests {
	use super::*;

	const TXN: [u8; 12] = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];

	#[test]
	fn binding_round_trip() {
		let request = request(TXN, "client");
		assert_eq!(&request[..8], b"\x00\x01\x00\x14\x21\x12\xa4\x42");
		assert_eq!(&request[20..32], b"\x80\x22\x00\x06client\0\0");
		assert_eq!(&request[32..36], b"\x80\x28\x00\x04");
		assert_eq!(request[36..], (crc32(&request[..32]) ^ FINGERPRINT_XOR).to_be_bytes());
		assert_eq!(parse(&request), None);

		let server_txn = request[8..20].try_into().unwrap();
		for addr in ["192.0.2.9:32853", "[2001:db8:1234:5678:11:2233:4455:6677]:32853"] {
			let addr = addr.parse().unwrap();
			assert_eq!(parse(&response(server_txn, addr)), Some((TXN, addr)));
		}
	}

	#[test]
	fn demux() {
		let mut packet = request(TXN, "client");
		assert!(is_stun(&packet));
		assert!(!is_stun(&packet[..19]));
		for first in [0x40, 0x80, 0xc0] {
			packet[0] = first;
			assert!(!is_stun(&packet));
		}
		packet[..6].copy_from_slice(b"\0punch");
		assert!(!is_stun(&packet));
	}

	#[test]
	fn mapped_address_fallback_and_xor_preference() {
		let plain_v4 = b"\x00\x01\x00\x08\x00\x01\x00\x50\xc0\x00\x02\x01";
		let plain_v6 = b"\x00\x01\x00\x14\x00\x02\x00\x50\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01";
		for (attr, addr) in [(&plain_v4[..], "192.0.2.1:80"), (&plain_v6[..], "[2001:db8::1]:80")] {
			let mut packet = message(BINDING_SUCCESS, attr.len() as u16, TXN);
			packet.extend_from_slice(attr);
			assert_eq!(parse(&packet), Some((TXN, addr.parse().unwrap())));

			let xored = "192.0.2.2:53".parse().unwrap();
			let reply = response(TXN, xored);
			packet[2..4].copy_from_slice(&(attr.len() as u16 + 12).to_be_bytes());
			packet.extend_from_slice(&reply[20..]);
			assert_eq!(parse(&packet), Some((TXN, xored)));
		}
	}

	#[test]
	fn rejects_truncated_and_malformed_packets() {
		let mut packet = response(TXN, "192.0.2.1:32853".parse().unwrap());
		for i in 0..packet.len() {
			assert_eq!(parse(&packet[..i]), None);
		}
		packet[4] ^= 1;
		assert_eq!(parse(&packet), None);
		packet[4] ^= 1;
		packet[25] = 2; // The declared IPv6 family does not fit the attribute length.
		assert_eq!(parse(&packet), None);
		packet[25] = 1;
		packet[23] = 9; // The attribute overruns the datagram.
		assert_eq!(parse(&packet), None);
		packet[23] = 8;
		packet[3] += 5;
		packet.extend_from_slice(b"\x80\x22\x00\x01a"); // Missing attribute padding.
		assert_eq!(parse(&packet), None);
	}

	#[test]
	fn rfc5769_response_fingerprints() {
		// RFC 5769 sections 2.2 and 2.3 include nonzero SOFTWARE padding.
		let v4 = b"\x01\x01\x00\x3c\x21\x12\xa4\x42\xb7\xe7\xa7\x01\xbc\x34\xd6\x86\xfa\x87\xdf\xae\
			\x80\x22\x00\x0btest vector \x00\x20\x00\x08\x00\x01\xa1\x47\xe1\x12\xa6\x43\
			\x00\x08\x00\x14\x2b\x91\xf5\x99\xfd\x9e\x90\xc3\x8c\x74\x89\xf9\x2a\xf9\xba\x53\xf0\x6b\xe7\xd7\
			\x80\x28\x00\x04\xc0\x7d\x4c\x96";
		let v6 = b"\x01\x01\x00\x48\x21\x12\xa4\x42\xb7\xe7\xa7\x01\xbc\x34\xd6\x86\xfa\x87\xdf\xae\
			\x80\x22\x00\x0btest vector \x00\x20\x00\x14\x00\x02\xa1\x47\x01\x13\xa9\xfa\
			\xa5\xd3\xf1\x79\xbc\x25\xf4\xb5\xbe\xd2\xb9\xd9\
			\x00\x08\x00\x14\xa3\x82\x95\x4e\x4b\xe6\x7b\xf1\x17\x84\xc9\x7c\x82\x92\xc2\x75\xbf\xe3\xed\x41\
			\x80\x28\x00\x04\xc8\xfb\x0b\x4c";
		for (packet, addr) in
			[(&v4[..], "192.0.2.1:32853"), (&v6[..], "[2001:db8:1234:5678:11:2233:4455:6677]:32853")]
		{
			assert_eq!(parse(packet), Some((TXN, addr.parse().unwrap())));
			let mut tampered = packet.to_vec();
			tampered[24] ^= 1; // Even an attribute ignored by parse is covered.
			assert_eq!(parse(&tampered), None);
		}
	}
}
