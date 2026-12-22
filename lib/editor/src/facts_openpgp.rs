//! Metadata-card fact provider and content sniffer for `OpenPGP` files
//! (`.gpg`, `.pgp`, `.asc` when PGP-armored), supporting both ASCII-armored
//! blocks (RFC 4880 §6 / RFC 9580 §6) and binary packet streams (RFC 4880 §4 /
//! RFC 9580 §4).
//!
//! All parsers operate strictly on untrusted byte slices with explicit bounds
//! and packet caps, never panic on truncated or malformed inputs, and never
//! expose private key material from secret-key packets.

use std::{borrow::Cow, fmt::Write as _, path::Path};

use aiden_encoding::base64;

use crate::facts::{FactProvider, FactRow, FactSheet};

/// Metadata-card fact provider registered for `OpenPGP` files.
pub const PROVIDER: FactProvider = FactProvider { name: "openpgp", extract };

/// Maximum number of top-level `OpenPGP` packets parsed from a single input.
const MAX_PACKETS: usize = 512;
/// Maximum number of signature subpackets parsed per subpacket area.
const MAX_SUBPACKETS: usize = 128;
/// Maximum number of partial-body chunks reassembled for one new-format packet.
const MAX_PARTIAL_CHUNKS: usize = 512;
/// Maximum reassembled payload size for a partial-body packet (2 MiB).
const MAX_PARTIAL_PACKET_BYTES: usize = 2 * 1024 * 1024;
/// Maximum decoded ASCII-armor body size (4 MiB).
const MAX_ARMOR_BYTES: usize = 4 * 1024 * 1024;
/// Maximum text preview size rendered on a metadata card (64 KiB).
const MAX_PREVIEW_BYTES: usize = 64 * 1024;
/// Maximum number of User IDs or recipients listed inline in a single row.
const MAX_INLINE_ITEMS: usize = 4;

/// Initial value for the `OpenPGP` CRC-24 checksum (RFC 4880 §6.1).
const CRC24_INIT: u32 = 0x00b7_04ce;
/// Generator polynomial for the `OpenPGP` CRC-24 checksum (RFC 4880 §6.1).
const CRC24_POLY: u32 = 0x0186_4cfb;

/// Privacy note attached to any `FactSheet` containing secret-key material.
const SECRET_KEY_NOTE: &str = "Private key material is not displayed.";

/// Recognized `OpenPGP` ASCII-armor banner prefixes.
const ARMOR_BANNERS: &[(&[u8], ArmorKind)] = &[
	(b"-----BEGIN PGP PUBLIC KEY BLOCK-----", ArmorKind::PublicKey),
	(b"-----BEGIN PGP PRIVATE KEY BLOCK-----", ArmorKind::PrivateKey),
	(b"-----BEGIN PGP MESSAGE-----", ArmorKind::Message),
	(b"-----BEGIN PGP SIGNATURE-----", ArmorKind::Signature),
	(b"-----BEGIN PGP SIGNED MESSAGE-----", ArmorKind::SignedMessage),
	(b"-----BEGIN PGP ARMORED FILE-----", ArmorKind::ArmoredFile),
];

/// Sniffs `OpenPGP` files by ASCII-armor banners (any filename) or a valid
/// binary `OpenPGP` packet header sequence on `.gpg` / `.pgp` paths.
pub fn sniff_magic(path: &Path, head: &[u8]) -> bool {
	if head.is_empty() {
		return false;
	}
	if has_pgp_armor_banner(head) {
		return true;
	}
	let is_pgp_ext = path
		.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|e| e.eq_ignore_ascii_case("gpg") || e.eq_ignore_ascii_case("pgp"));
	is_pgp_ext && looks_like_binary_openpgp(head)
}

/// Extracts a [`FactSheet`] from an ASCII-armored or binary `OpenPGP` file.
pub fn extract(path: &Path, bytes: &[u8]) -> Option<FactSheet> {
	if bytes.is_empty() {
		return None;
	}
	// 1. ASCII-armored clearsigned message (`-----BEGIN PGP SIGNED
	//    MESSAGE-----`).
	if find_subslice(bytes, b"-----BEGIN PGP SIGNED MESSAGE-----").is_some()
		&& let Some(sheet) = extract_clearsigned(bytes)
	{
		return Some(sheet);
	}
	// 2. ASCII-armored OpenPGP block (public/private key, message, signature).
	if find_subslice(bytes, b"-----BEGIN PGP ").is_some()
		&& let Some(sheet) = extract_armored(bytes)
	{
		return Some(sheet);
	}
	// 3. Binary OpenPGP packet stream (on recognized OpenPGP extensions).
	let is_binary_ext = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
		e.eq_ignore_ascii_case("gpg")
			|| e.eq_ignore_ascii_case("pgp")
			|| e.eq_ignore_ascii_case("sig")
			|| e.eq_ignore_ascii_case("key")
			|| e.eq_ignore_ascii_case("pub")
			|| e.eq_ignore_ascii_case("sec")
			|| e.eq_ignore_ascii_case("rev")
	});
	if is_binary_ext {
		return extract_binary(bytes);
	}
	None
}

// ---------------------------------------------------------------------------
// Sniffing Helpers
// ---------------------------------------------------------------------------

/// Returns whether `head` begins (after optional UTF-8 BOM and ASCII
/// whitespace) with a standard `OpenPGP` ASCII-armor `-----BEGIN PGP ...-----`
/// header line.
fn has_pgp_armor_banner(head: &[u8]) -> bool {
	let trimmed = head
		.strip_prefix(b"\xef\xbb\xbf")
		.unwrap_or(head)
		.trim_ascii_start();
	ARMOR_BANNERS.iter().any(|(banner, _)| {
		let Some(rest) = trimmed.strip_prefix(*banner) else {
			return false;
		};
		rest.is_empty() || matches!(rest[0], b'\r' | b'\n' | b' ' | b'\t')
	})
}

/// Validates that `head` starts with a plausible binary `OpenPGP` packet
/// sequence (valid header framing, recognized tag, sane version/format byte,
/// and valid subsequent packet tag when a second packet starts inside `head`).
fn looks_like_binary_openpgp(head: &[u8]) -> bool {
	let Some(header) = peek_packet_header(head, 0) else {
		return false;
	};
	if !is_top_level_tag(header.tag) {
		return false;
	}
	let body_end = head
		.len()
		.min(header.body_offset.saturating_add(header.first_chunk_len));
	let body_avail = &head[header.body_offset..body_end];
	if !is_plausible_packet_body(header.tag, body_avail) {
		return false;
	}
	// If this packet is non-partial and finishes strictly before the end of
	// `head`, require the next byte to also start a valid OpenPGP packet header.
	if !header.is_partial
		&& !header.is_indeterminate
		&& let Some(next_off) = header.body_offset.checked_add(header.first_chunk_len)
		&& next_off < head.len()
	{
		let Some(next_hdr) = peek_packet_header(head, next_off) else {
			return false;
		};
		if !is_known_packet_tag(next_hdr.tag) {
			return false;
		}
	}
	true
}

/// Decoded header metadata for lightweight sniffing without copying body bytes.
struct PeekHeader {
	tag:              u8,
	body_offset:      usize,
	first_chunk_len:  usize,
	is_partial:       bool,
	is_indeterminate: bool,
}

/// Peeks one `OpenPGP` packet header at `offset` in `bytes` without requiring
/// the full packet body to fit in `bytes`.
fn peek_packet_header(bytes: &[u8], offset: usize) -> Option<PeekHeader> {
	let ctb = *bytes.get(offset)?;
	if ctb & 0x80 == 0 {
		return None;
	}
	if ctb & 0x40 == 0 {
		// Old-format packet header (RFC 4880 §4.2.1).
		let tag = (ctb >> 2) & 0x0f;
		if tag == 0 {
			return None;
		}
		let len_type = ctb & 0x03;
		let (body_offset, first_chunk_len, is_indeterminate) = match len_type {
			0 => (offset.checked_add(2)?, usize::from(*bytes.get(offset + 1)?), false),
			1 => {
				let b0 = *bytes.get(offset + 1)?;
				let b1 = *bytes.get(offset + 2)?;
				(offset.checked_add(3)?, usize::from(u16::from_be_bytes([b0, b1])), false)
			},
			2 => {
				let slice = bytes.get(offset + 1..offset + 5)?;
				let len = u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize;
				(offset.checked_add(5)?, len, false)
			},
			_ => (offset.checked_add(1)?, bytes.len().saturating_sub(offset + 1), true),
		};
		Some(PeekHeader { tag, body_offset, first_chunk_len, is_partial: false, is_indeterminate })
	} else {
		// New-format packet header (RFC 4880 §4.2.2).
		let tag = ctb & 0x3f;
		if tag == 0 {
			return None;
		}
		let first = *bytes.get(offset + 1)?;
		match first {
			0..=191 => Some(PeekHeader {
				tag,
				body_offset: offset.checked_add(2)?,
				first_chunk_len: usize::from(first),
				is_partial: false,
				is_indeterminate: false,
			}),
			192..=223 => {
				let second = *bytes.get(offset + 2)?;
				let len = ((usize::from(first) - 192) << 8) + usize::from(second) + 192;
				Some(PeekHeader {
					tag,
					body_offset: offset.checked_add(3)?,
					first_chunk_len: len,
					is_partial: false,
					is_indeterminate: false,
				})
			},
			224..=254 => {
				let shift = u32::from(first & 0x1f);
				let len = 1usize.checked_shl(shift)?;
				Some(PeekHeader {
					tag,
					body_offset: offset.checked_add(2)?,
					first_chunk_len: len,
					is_partial: true,
					is_indeterminate: false,
				})
			},
			255 => {
				let slice = bytes.get(offset + 2..offset + 6)?;
				let len = u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize;
				Some(PeekHeader {
					tag,
					body_offset: offset.checked_add(6)?,
					first_chunk_len: len,
					is_partial: false,
					is_indeterminate: false,
				})
			},
		}
	}
}

/// Returns whether `tag` is a known `OpenPGP` packet tag (RFC 4880 / RFC 9580).
const fn is_known_packet_tag(tag: u8) -> bool {
	matches!(tag, 1..=14 | 17..=21)
}

/// Returns whether `tag` can legitimately start a top-level `OpenPGP` file.
const fn is_top_level_tag(tag: u8) -> bool {
	matches!(tag, 1..=6 | 8..=11 | 18 | 20 | 21)
}

/// Sanity-checks the leading bytes of a packet body for sniffing.
fn is_plausible_packet_body(tag: u8, body: &[u8]) -> bool {
	let Some(&first) = body.first() else {
		return false;
	};
	match tag {
		1 => matches!(first, 3 | 6),
		2 => matches!(first, 3..=6),
		3 => matches!(first, 4..=6),
		4 => matches!(first, 3 | 6),
		5 | 6 | 7 | 14 => {
			if !matches!(first, 3..=6) {
				return false;
			}
			// Check algorithm byte when enough bytes are present.
			let algo_off = if first == 3 { 7 } else { 5 };
			body.get(algo_off).is_none_or(|&a| is_plausible_pub_algo(a))
		},
		8 => first <= 3,
		9 => body.len() >= 10,
		10 => body.starts_with(b"PGP"),
		11 => matches!(first, b'b' | b't' | b'u' | b'l' | b'm' | b'1'),
		18 => matches!(first, 1 | 2),
		20 => first == 1,
		21 => true,
		_ => false,
	}
}

/// Returns whether `algo` is a known or private-use `OpenPGP` public-key
/// algorithm identifier.
const fn is_plausible_pub_algo(algo: u8) -> bool {
	matches!(algo, 1..=3 | 16..=20 | 22 | 25..=28 | 100..=110)
}

// ---------------------------------------------------------------------------
// ASCII Armor & CRC-24 (RFC 4880 §6 / RFC 9580 §6)
// ---------------------------------------------------------------------------

/// `OpenPGP` ASCII-armor block kind identified by its `-----BEGIN ...-----`
/// header line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArmorKind {
	PublicKey,
	PrivateKey,
	Message,
	Signature,
	SignedMessage,
	ArmoredFile,
}

impl ArmorKind {
	/// Returns the exact closing `-----END ...-----` banner for this kind.
	const fn end_banner(self) -> &'static [u8] {
		match self {
			Self::PublicKey => b"-----END PGP PUBLIC KEY BLOCK-----",
			Self::PrivateKey => b"-----END PGP PRIVATE KEY BLOCK-----",
			Self::Message => b"-----END PGP MESSAGE-----",
			Self::Signature => b"-----END PGP SIGNATURE-----",
			Self::SignedMessage => b"-----END PGP SIGNATURE-----",
			Self::ArmoredFile => b"-----END PGP ARMORED FILE-----",
		}
	}
}

/// Verification result for an ASCII-armor CRC-24 checksum line (`=XXXX`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crc24Status {
	/// No CRC-24 checksum line was present (valid in RFC 9580).
	Absent,
	/// CRC-24 checksum line matched the decoded binary data.
	Valid,
	/// CRC-24 checksum line did not match the decoded binary data.
	Mismatch { expected: u32, actual: u32 },
}

/// Metadata preserved from an ASCII-armored wrapper.
struct ArmorMeta {
	kind:    ArmorKind,
	headers: Vec<(String, String)>,
	crc:     Crc24Status,
}

/// Decoded ASCII-armor block.
struct ArmorBlock {
	meta: ArmorMeta,
	data: Vec<u8>,
}

/// Computes the 24-bit `OpenPGP` CRC-24 checksum (RFC 4880 §6.1).
const fn crc24_openpgp(data: &[u8]) -> u32 {
	let mut crc = CRC24_INIT;
	let mut i = 0;
	while i < data.len() {
		crc ^= (data[i] as u32) << 16;
		let mut bit = 0;
		while bit < 8 {
			crc <<= 1;
			if crc & 0x0100_0000 != 0 {
				crc ^= CRC24_POLY;
			}
			bit += 1;
		}
		i += 1;
	}
	crc & 0x00ff_ffff
}

/// Parses the first non-clearsigned `OpenPGP` ASCII-armored block in `bytes`.
fn parse_armor_block(bytes: &[u8]) -> Option<ArmorBlock> {
	let mut lines = bytes.split(|&b| b == b'\n');
	let mut found_kind = None;
	for raw_line in lines.by_ref() {
		let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
		let trimmed = line
			.strip_prefix(b"\xef\xbb\xbf")
			.unwrap_or(line)
			.trim_ascii();
		for &(banner, kind) in ARMOR_BANNERS {
			if kind != ArmorKind::SignedMessage && trimmed == banner {
				found_kind = Some(kind);
				break;
			}
		}
		if found_kind.is_some() {
			break;
		}
	}
	let kind = found_kind?;
	let end_banner = kind.end_banner();

	let mut headers = Vec::new();
	let mut b64_buf = Vec::new();
	let mut in_headers = true;
	let mut expected_crc: Option<u32> = None;
	let mut closed = false;

	for raw_line in lines {
		let line = raw_line
			.strip_suffix(b"\r")
			.unwrap_or(raw_line)
			.trim_ascii();
		if line == end_banner {
			closed = true;
			break;
		}
		if in_headers {
			if line.is_empty() {
				in_headers = false;
				continue;
			}
			// Armor header lines have the form `Key: Value` (e.g. `Version:`,
			// `Comment:`, `Charset:`, `MessageID:`, `Hash:`).
			if let Some(colon) = memchr::memchr(b':', line) {
				let key = &line[..colon];
				if !key.is_empty() && key.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'-') {
					let key_str = String::from_utf8_lossy(key).into_owned();
					let val_raw = line[colon + 1..].trim_ascii();
					let val_str = String::from_utf8_lossy(val_raw).into_owned();
					if headers.len() < 16 {
						headers.push((key_str, val_str));
					}
					continue;
				}
			}
			// No blank separator before body — treat this line as body data.
			in_headers = false;
		}
		if line.is_empty() {
			continue;
		}
		// CRC-24 checksum line begins with `=` followed by 4 base64 characters.
		if let Some(crc_b64) = line.strip_prefix(b"=") {
			if expected_crc.is_none()
				&& let Ok(crc_bytes) = base64::decode_forgiving(crc_b64)
				&& crc_bytes.len() == 3
			{
				expected_crc = Some(
					(u32::from(crc_bytes[0]) << 16)
						| (u32::from(crc_bytes[1]) << 8)
						| u32::from(crc_bytes[2]),
				);
			}
			continue;
		}
		// Stop collecting body bytes once the CRC-24 line has been seen.
		if expected_crc.is_some() {
			continue;
		}
		if b64_buf.len().saturating_add(line.len()) > MAX_ARMOR_BYTES.saturating_mul(2) {
			return None;
		}
		b64_buf.extend_from_slice(line);
	}

	if !closed || b64_buf.is_empty() {
		return None;
	}
	let data = base64::decode_forgiving(&b64_buf).ok()?;
	if data.is_empty() || data.len() > MAX_ARMOR_BYTES {
		return None;
	}
	let crc = match expected_crc {
		None => Crc24Status::Absent,
		Some(expected) => {
			let actual = crc24_openpgp(&data);
			if actual == expected {
				Crc24Status::Valid
			} else {
				Crc24Status::Mismatch { expected, actual }
			}
		},
	};
	Some(ArmorBlock { meta: ArmorMeta { kind, headers, crc }, data })
}

/// Extracts a [`FactSheet`] from an ASCII-armored `OpenPGP` clearsigned
/// message (`-----BEGIN PGP SIGNED MESSAGE-----` + trailing signature block).
fn extract_clearsigned(bytes: &[u8]) -> Option<FactSheet> {
	let banner_pos = find_subslice(bytes, b"-----BEGIN PGP SIGNED MESSAGE-----")?;
	let after_banner = &bytes[banner_pos..];
	let sig_rel = find_subslice(after_banner, b"-----BEGIN PGP SIGNATURE-----")?;
	let cleartext_raw = &after_banner[..sig_rel];
	let cleartext_section = cleartext_raw.strip_suffix(b"\n").unwrap_or(cleartext_raw);
	let cleartext_section = cleartext_section
		.strip_suffix(b"\r")
		.unwrap_or(cleartext_section);
	let sig_section = &after_banner[sig_rel..];

	let sig_block = parse_armor_block(sig_section)?;
	if sig_block.meta.kind != ArmorKind::Signature {
		return None;
	}

	// Parse armor headers and un-dash-escaped cleartext lines.
	let mut lines = cleartext_section.split(|&b| b == b'\n');
	// Skip the `-----BEGIN PGP SIGNED MESSAGE-----` line itself.
	let _ = lines.next();
	let mut hash_headers = Vec::new();
	let mut in_headers = true;
	let mut cleartext_buf = String::new();
	let mut line_count = 0usize;
	let mut truncated = false;

	for raw_line in lines {
		let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
		if in_headers {
			let trimmed = line.trim_ascii();
			if trimmed.is_empty() {
				in_headers = false;
				continue;
			}
			if let Some(colon) = memchr::memchr(b':', trimmed) {
				let key = &trimmed[..colon];
				if key.eq_ignore_ascii_case(b"Hash") {
					let val_raw = trimmed[colon + 1..].trim_ascii();
					let val = String::from_utf8_lossy(val_raw).into_owned();
					if !val.is_empty() && hash_headers.len() < 8 {
						hash_headers.push(val);
					}
				}
				continue;
			}
			in_headers = false;
		}
		// RFC 4880 §7.1 dash-escaping: remove leading `"- "`.
		let unescaped = line.strip_prefix(b"- ").unwrap_or(line);
		line_count += 1;
		if !truncated {
			let text = String::from_utf8_lossy(unescaped);
			if line_count > 1 {
				if cleartext_buf.len() < MAX_PREVIEW_BYTES {
					cleartext_buf.push('\n');
				} else {
					truncated = true;
				}
			}
			if !truncated {
				if cleartext_buf.len().saturating_add(text.len()) <= MAX_PREVIEW_BYTES {
					cleartext_buf.push_str(&text);
				} else {
					let avail = MAX_PREVIEW_BYTES.saturating_sub(cleartext_buf.len());
					let end = floor_char_boundary(&text, avail);
					cleartext_buf.push_str(&text[..end]);
					truncated = true;
				}
			}
		}
	}
	if truncated {
		cleartext_buf.push_str("\n… (truncated)");
	}

	let packets = parse_packets(&sig_block.data, false).unwrap_or_default();
	let sigs: Vec<SignaturePacket> = packets
		.iter()
		.filter(|p| p.tag == 2)
		.filter_map(|p| parse_signature_packet(&p.body))
		.collect();

	let mut rows = Vec::new();
	if let Some(sig) = sigs.first() {
		append_signature_rows(&mut rows, sig);
		if sigs.len() > 1 {
			push_row(&mut rows, "Signatures", format!("{} signatures", sigs.len()));
		}
	} else if !hash_headers.is_empty() {
		push_row(&mut rows, "Hash Algorithm", hash_headers.join(", "));
	}
	if line_count > 0 {
		let suffix = if line_count == 1 { "line" } else { "lines" };
		push_row(&mut rows, "Cleartext", format!("{line_count} {suffix}"));
	}
	push_row(&mut rows, "Encoding", "ASCII-armored (Clearsigned)");
	append_crc_row(&mut rows, sig_block.meta.crc);

	let text_preview = (!cleartext_buf.is_empty()).then_some(cleartext_buf);
	Some(FactSheet {
		kind: Some(String::from("OpenPGP Clearsigned Message")),
		note: None,
		rows,
		cover: None,
		text_preview,
		executable: false,
	})
}

/// Extracts a [`FactSheet`] from a standard ASCII-armored `OpenPGP` block.
fn extract_armored(bytes: &[u8]) -> Option<FactSheet> {
	let block = parse_armor_block(bytes)?;
	let packets = parse_packets(&block.data, false)?;
	build_sheet_from_packets(&packets, Some(&block.meta))
}

/// Extracts a [`FactSheet`] from a binary `OpenPGP` packet stream.
fn extract_binary(bytes: &[u8]) -> Option<FactSheet> {
	let packets = parse_packets(bytes, true)?;
	build_sheet_from_packets(&packets, None)
}

// ---------------------------------------------------------------------------
// Binary OpenPGP Packet Framing (RFC 4880 §4.2 / RFC 9580 §4.2)
// ---------------------------------------------------------------------------

/// One parsed `OpenPGP` packet.
struct Packet<'a> {
	tag:       u8,
	body:      Cow<'a, [u8]>,
	truncated: bool,
}

/// Parses a sequence of `OpenPGP` packets from `bytes`, capped at
/// [`MAX_PACKETS`].
///
/// When `strict_eof` is true (binary stream), rejects trailing invalid headers
/// unless the stream ended at a legitimately truncated payload packet or hit
/// [`MAX_PACKETS`].
fn parse_packets(bytes: &[u8], strict_eof: bool) -> Option<Vec<Packet<'_>>> {
	let mut packets = Vec::new();
	let mut offset = 0usize;
	while offset < bytes.len() && packets.len() < MAX_PACKETS {
		let Some(packet) = parse_next_packet(bytes, &mut offset) else {
			if strict_eof {
				return None;
			}
			break;
		};
		let was_truncated = packet.truncated;
		packets.push(packet);
		if was_truncated {
			break;
		}
	}
	(!packets.is_empty()).then_some(packets)
}

/// Parses a single `OpenPGP` packet starting at `*offset`, advancing `*offset`
/// past the consumed bytes.
fn parse_next_packet<'a>(bytes: &'a [u8], offset: &mut usize) -> Option<Packet<'a>> {
	let ctb = *bytes.get(*offset)?;
	if ctb & 0x80 == 0 {
		return None;
	}
	if ctb & 0x40 == 0 {
		// Old-format packet header (RFC 4880 §4.2.1).
		let tag = (ctb >> 2) & 0x0f;
		if tag == 0 {
			return None;
		}
		let len_type = ctb & 0x03;
		*offset = offset.checked_add(1)?;
		let body_len = match len_type {
			0 => {
				let b = *bytes.get(*offset)?;
				*offset = offset.checked_add(1)?;
				usize::from(b)
			},
			1 => {
				let slice = bytes.get(*offset..offset.checked_add(2)?)?;
				*offset = offset.checked_add(2)?;
				usize::from(u16::from_be_bytes([slice[0], slice[1]]))
			},
			2 => {
				let slice = bytes.get(*offset..offset.checked_add(4)?)?;
				*offset = offset.checked_add(4)?;
				u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize
			},
			_ => bytes.len().saturating_sub(*offset),
		};
		slice_definite_body(bytes, offset, tag, body_len)
	} else {
		// New-format packet header (RFC 4880 §4.2.2).
		let tag = ctb & 0x3f;
		if tag == 0 {
			return None;
		}
		*offset = offset.checked_add(1)?;
		let first = *bytes.get(*offset)?;
		if (224..255).contains(&first) {
			parse_partial_body_packet(bytes, offset, tag)
		} else {
			let body_len = read_new_definite_len(bytes, offset)?;
			slice_definite_body(bytes, offset, tag, body_len)
		}
	}
}

/// Reads a non-partial new-format packet length (1-, 2-, or 5-byte).
fn read_new_definite_len(bytes: &[u8], offset: &mut usize) -> Option<usize> {
	let first = *bytes.get(*offset)?;
	match first {
		0..=191 => {
			*offset = offset.checked_add(1)?;
			Some(usize::from(first))
		},
		192..=223 => {
			let second = *bytes.get(offset.checked_add(1)?)?;
			*offset = offset.checked_add(2)?;
			Some(((usize::from(first) - 192) << 8) + usize::from(second) + 192)
		},
		255 => {
			let start = offset.checked_add(1)?;
			let end = start.checked_add(4)?;
			let slice = bytes.get(start..end)?;
			*offset = end;
			Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize)
		},
		224..=254 => None,
	}
}

/// Slices a definite-length packet body, tolerating truncation only for
/// streaming/payload packets (Tags 8, 9, 11, 18, 20) that may be sampled.
fn slice_definite_body<'a>(
	bytes: &'a [u8],
	offset: &mut usize,
	tag: u8,
	body_len: usize,
) -> Option<Packet<'a>> {
	let remaining = bytes.len().saturating_sub(*offset);
	if body_len <= remaining {
		let end = offset.checked_add(body_len)?;
		let body = &bytes[*offset..end];
		*offset = end;
		Some(Packet { tag, body: Cow::Borrowed(body), truncated: false })
	} else if is_streamable_payload_tag(tag) && remaining > 0 {
		let body = &bytes[*offset..];
		*offset = bytes.len();
		Some(Packet { tag, body: Cow::Borrowed(body), truncated: true })
	} else {
		None
	}
}

/// Reassembles a new-format partial-body-length packet (RFC 4880 §4.2.2.4),
/// capped at [`MAX_PARTIAL_CHUNKS`] and [`MAX_PARTIAL_PACKET_BYTES`].
fn parse_partial_body_packet<'a>(
	bytes: &'a [u8],
	offset: &mut usize,
	tag: u8,
) -> Option<Packet<'a>> {
	let mut buf = Vec::new();
	let mut finished = false;
	let mut chunks = 0usize;

	while chunks < MAX_PARTIAL_CHUNKS {
		let Some(&len_byte) = bytes.get(*offset) else {
			break;
		};
		chunks += 1;
		let (chunk_len, is_final) = if (224..255).contains(&len_byte) {
			let shift = u32::from(len_byte & 0x1f);
			let len = 1usize.checked_shl(shift)?;
			*offset = offset.checked_add(1)?;
			(len, false)
		} else {
			let len = read_new_definite_len(bytes, offset)?;
			(len, true)
		};

		let remaining = bytes.len().saturating_sub(*offset);
		let avail = chunk_len.min(remaining);
		let end = offset.checked_add(avail)?;
		let room = MAX_PARTIAL_PACKET_BYTES.saturating_sub(buf.len());
		let take = avail.min(room);
		buf.extend_from_slice(&bytes[*offset..*offset + take]);
		*offset = end;

		if chunk_len > remaining {
			break;
		}
		if is_final {
			finished = true;
			break;
		}
	}

	let truncated = !finished;
	if truncated && !is_streamable_payload_tag(tag) {
		return None;
	}
	if buf.is_empty() && truncated {
		return None;
	}
	Some(Packet { tag, body: Cow::Owned(buf), truncated })
}

/// Returns whether `tag` is a bulk payload packet that may legitimately extend
/// past a sampled file prefix.
const fn is_streamable_payload_tag(tag: u8) -> bool {
	matches!(tag, 8 | 9 | 11 | 18 | 20)
}

// ---------------------------------------------------------------------------
// Packet Decoders (Keys, Signatures, Encrypted Messages, Literal Data)
// ---------------------------------------------------------------------------

/// Parsed public portion of a Public/Secret Key or Subkey packet (Tags 5, 6,
/// 7, 14). Secret material is never stored.
struct KeyPacket {
	version:       u8,
	created:       u32,
	algo:          u8,
	key_bits:      Option<u16>,
	curve:         Option<&'static str>,
	fingerprint:   Vec<u8>,
	key_id:        Option<[u8; 8]>,
	v3_valid_days: Option<u16>,
}

impl KeyPacket {
	/// Formats the algorithm name with bit length or elliptic curve name.
	fn algorithm_display(&self) -> String {
		let base = pub_key_algo_name(self.algo);
		if let Some(curve) = self.curve {
			format!("{base} ({curve})")
		} else if let Some(bits) = self.key_bits {
			format!("{base} ({bits} bits)")
		} else {
			base.into_owned()
		}
	}
}

/// Reads one `OpenPGP` multi-precision integer (MPI, RFC 4880 §3.2) starting
/// at `*offset`, returning `(bit_count, magnitude_bytes)`.
fn read_mpi<'a>(buf: &'a [u8], offset: &mut usize) -> Option<(u16, &'a [u8])> {
	let hdr = buf.get(*offset..offset.checked_add(2)?)?;
	let bit_count = u16::from_be_bytes([hdr[0], hdr[1]]);
	let byte_len = usize::from(bit_count).div_ceil(8);
	let data_start = offset.checked_add(2)?;
	let data_end = data_start.checked_add(byte_len)?;
	let data = buf.get(data_start..data_end)?;
	*offset = data_end;
	Some((bit_count, data))
}

/// Reads a 1-byte length-prefixed OID field used by ECDH, ECDSA and `EdDSA`
/// Legacy public keys (RFC 6637 / RFC 9580 §9.2).
fn read_oid<'a>(buf: &'a [u8], offset: &mut usize) -> Option<&'a [u8]> {
	let len = usize::from(*buf.get(*offset)?);
	// RFC 6637 §9: lengths 0 and 255 are reserved.
	if len == 0 || len == 255 {
		return None;
	}
	let start = offset.checked_add(1)?;
	let end = start.checked_add(len)?;
	let oid = buf.get(start..end)?;
	*offset = end;
	Some(oid)
}

/// Outcome of parsing algorithm-specific public-key material.
enum KeyMaterialResult {
	/// Known algorithm whose public material decoded cleanly.
	Parsed { bits: Option<u16>, curve: Option<&'static str>, v3_id: Option<[u8; 8]> },
	/// Unrecognized algorithm ID (cannot locate end of public portion inside a
	/// secret key, but a public-key packet body can still be fingerprinted).
	UnknownAlgo,
	/// Known algorithm whose public material was truncated or malformed.
	Malformed,
}

/// Parses algorithm-specific public-key material starting at `*offset`,
/// advancing `*offset` to the exact end of the public material (stopping
/// before any secret key material in Tag 5 / Tag 7 packets).
fn parse_public_key_material(algo: u8, buf: &[u8], offset: &mut usize) -> KeyMaterialResult {
	match algo {
		// RSA (Encrypt or Sign, Encrypt-Only, Sign-Only): MPI n, MPI e.
		1..=3 => {
			let Some((n_bits, n_bytes)) = read_mpi(buf, offset) else {
				return KeyMaterialResult::Malformed;
			};
			if read_mpi(buf, offset).is_none() {
				return KeyMaterialResult::Malformed;
			}
			let v3_id = n_bytes.last_chunk::<8>().copied();
			KeyMaterialResult::Parsed { bits: Some(n_bits), curve: None, v3_id }
		},
		// ElGamal (Encrypt-Only, Encrypt or Sign): MPI p, MPI g, MPI y.
		16 | 20 => {
			let Some((p_bits, _)) = read_mpi(buf, offset) else {
				return KeyMaterialResult::Malformed;
			};
			if read_mpi(buf, offset).is_none() || read_mpi(buf, offset).is_none() {
				return KeyMaterialResult::Malformed;
			}
			KeyMaterialResult::Parsed { bits: Some(p_bits), curve: None, v3_id: None }
		},
		// DSA: MPI p, MPI q, MPI g, MPI y.
		17 => {
			let Some((p_bits, _)) = read_mpi(buf, offset) else {
				return KeyMaterialResult::Malformed;
			};
			if read_mpi(buf, offset).is_none()
				|| read_mpi(buf, offset).is_none()
				|| read_mpi(buf, offset).is_none()
			{
				return KeyMaterialResult::Malformed;
			}
			KeyMaterialResult::Parsed { bits: Some(p_bits), curve: None, v3_id: None }
		},
		// ECDH: OID, MPI Q, KDF parameters.
		18 => {
			let Some(oid) = read_oid(buf, offset) else {
				return KeyMaterialResult::Malformed;
			};
			if read_mpi(buf, offset).is_none() {
				return KeyMaterialResult::Malformed;
			}
			let Some(&kdf_len_byte) = buf.get(*offset) else {
				return KeyMaterialResult::Malformed;
			};
			let kdf_len = usize::from(kdf_len_byte);
			if kdf_len == 0 || kdf_len == 255 {
				return KeyMaterialResult::Malformed;
			}
			let Some(kdf_end) = offset.checked_add(1).and_then(|o| o.checked_add(kdf_len)) else {
				return KeyMaterialResult::Malformed;
			};
			if kdf_end > buf.len() {
				return KeyMaterialResult::Malformed;
			}
			*offset = kdf_end;
			KeyMaterialResult::Parsed { bits: None, curve: curve_oid_name(oid), v3_id: None }
		},
		// ECDSA / EdDSA Legacy: OID, MPI Q.
		19 | 22 => {
			let Some(oid) = read_oid(buf, offset) else {
				return KeyMaterialResult::Malformed;
			};
			if read_mpi(buf, offset).is_none() {
				return KeyMaterialResult::Malformed;
			}
			KeyMaterialResult::Parsed { bits: None, curve: curve_oid_name(oid), v3_id: None }
		},
		// RFC 9580 fixed-length modern public keys.
		25 | 27 => {
			let Some(end) = offset.checked_add(32) else {
				return KeyMaterialResult::Malformed;
			};
			if end > buf.len() {
				return KeyMaterialResult::Malformed;
			}
			*offset = end;
			KeyMaterialResult::Parsed { bits: None, curve: None, v3_id: None }
		},
		26 => {
			let Some(end) = offset.checked_add(56) else {
				return KeyMaterialResult::Malformed;
			};
			if end > buf.len() {
				return KeyMaterialResult::Malformed;
			}
			*offset = end;
			KeyMaterialResult::Parsed { bits: None, curve: None, v3_id: None }
		},
		28 => {
			let Some(end) = offset.checked_add(57) else {
				return KeyMaterialResult::Malformed;
			};
			if end > buf.len() {
				return KeyMaterialResult::Malformed;
			}
			*offset = end;
			KeyMaterialResult::Parsed { bits: None, curve: None, v3_id: None }
		},
		_ => KeyMaterialResult::UnknownAlgo,
	}
}

/// Parses the public portion of a Public/Secret Key or Subkey packet (Tags 5,
/// 6, 7, 14) and computes its RFC 4880 (v4) or RFC 9580 (v6) fingerprint.
fn parse_key_packet(body: &[u8], is_secret: bool) -> Option<KeyPacket> {
	let version = *body.first()?;
	match version {
		3 => {
			if body.len() < 8 {
				return None;
			}
			let created = u32::from_be_bytes([body[1], body[2], body[3], body[4]]);
			let valid_days = u16::from_be_bytes([body[5], body[6]]);
			let algo = body[7];
			let mut offset = 8usize;
			let KeyMaterialResult::Parsed { bits: key_bits, curve, v3_id } =
				parse_public_key_material(algo, body, &mut offset)
			else {
				return None;
			};
			Some(KeyPacket {
				version,
				created,
				algo,
				key_bits,
				curve,
				fingerprint: Vec::new(),
				key_id: v3_id,
				v3_valid_days: (valid_days > 0).then_some(valid_days),
			})
		},
		4 => {
			if body.len() < 6 {
				return None;
			}
			let created = u32::from_be_bytes([body[1], body[2], body[3], body[4]]);
			let algo = body[5];
			let mut offset = 6usize;
			let (key_bits, curve) = match parse_public_key_material(algo, body, &mut offset) {
				KeyMaterialResult::Parsed { bits, curve, .. } => (bits, curve),
				KeyMaterialResult::UnknownAlgo if !is_secret => {
					offset = body.len();
					(None, None)
				},
				KeyMaterialResult::UnknownAlgo | KeyMaterialResult::Malformed => return None,
			};
			let pub_body = if is_secret { &body[..offset] } else { body };
			let (fingerprint, key_id) = if let Ok(len16) = u16::try_from(pub_body.len()) {
				let mut hasher = Sha1::new();
				hasher.update(&[0x99]);
				hasher.update(&len16.to_be_bytes());
				hasher.update(pub_body);
				let digest = hasher.finalize();
				let mut kid = [0u8; 8];
				kid.copy_from_slice(&digest[12..20]);
				(digest.to_vec(), Some(kid))
			} else {
				(Vec::new(), None)
			};
			Some(KeyPacket {
				version,
				created,
				algo,
				key_bits,
				curve,
				fingerprint,
				key_id,
				v3_valid_days: None,
			})
		},
		6 => {
			// RFC 9580 §5.5.2: version(1) + created(4) + algo(1) + mat_len(4) +
			// material.
			if body.len() < 10 {
				return None;
			}
			let created = u32::from_be_bytes([body[1], body[2], body[3], body[4]]);
			let algo = body[5];
			let mat_len = u32::from_be_bytes([body[6], body[7], body[8], body[9]]) as usize;
			let pub_end = 10usize.checked_add(mat_len)?;
			if pub_end > body.len() {
				return None;
			}
			let pub_body = &body[..pub_end];
			let mut mat_off = 10usize;
			let (key_bits, curve) = match parse_public_key_material(algo, pub_body, &mut mat_off) {
				KeyMaterialResult::Parsed { bits, curve, .. } => (bits, curve),
				KeyMaterialResult::UnknownAlgo => (None, None),
				KeyMaterialResult::Malformed => return None,
			};

			let len32 = u32::try_from(pub_body.len()).ok()?;
			let mut hasher = Sha256::new();
			hasher.update(&[0x9b]);
			hasher.update(&len32.to_be_bytes());
			hasher.update(pub_body);
			let digest = hasher.finalize();
			// RFC 9580 §5.5.4: v6 Key ID is the high-order (first) 8 bytes.
			let mut kid = [0u8; 8];
			kid.copy_from_slice(&digest[..8]);
			Some(KeyPacket {
				version,
				created,
				algo,
				key_bits,
				curve,
				fingerprint: digest.to_vec(),
				key_id: Some(kid),
				v3_valid_days: None,
			})
		},
		_ => None,
	}
}

/// Parsed metadata from an `OpenPGP` Signature packet (Tag 2).
struct SignaturePacket {
	version:            u8,
	sig_type:           u8,
	pub_algo:           u8,
	hash_algo:          u8,
	created:            Option<u32>,
	sig_expiration:     Option<u32>,
	key_expiration:     Option<u32>,
	issuer_key_id:      Option<[u8; 8]>,
	issuer_fingerprint: Option<(u8, Vec<u8>)>,
	key_flags:          Option<u8>,
}

/// Parses an `OpenPGP` Signature packet (Tag 2, versions 3, 4 and 6).
fn parse_signature_packet(body: &[u8]) -> Option<SignaturePacket> {
	let version = *body.first()?;
	match version {
		3 => {
			if body.len() < 19 || body[1] != 5 {
				return None;
			}
			let sig_type = body[2];
			let created = u32::from_be_bytes([body[3], body[4], body[5], body[6]]);
			let mut issuer_key_id = [0u8; 8];
			issuer_key_id.copy_from_slice(&body[7..15]);
			let pub_algo = body[15];
			let hash_algo = body[16];
			Some(SignaturePacket {
				version,
				sig_type,
				pub_algo,
				hash_algo,
				created: Some(created),
				sig_expiration: None,
				key_expiration: None,
				issuer_key_id: Some(issuer_key_id),
				issuer_fingerprint: None,
				key_flags: None,
			})
		},
		4 | 6 => {
			if body.len() < 6 {
				return None;
			}
			let sig_type = body[1];
			let pub_algo = body[2];
			let hash_algo = body[3];
			let mut offset = 4usize;
			let hashed_len = read_subpacket_area_len(version, body, &mut offset)?;
			let hashed_end = offset.checked_add(hashed_len)?;
			let hashed = body.get(offset..hashed_end)?;
			offset = hashed_end;

			let mut sig = SignaturePacket {
				version,
				sig_type,
				pub_algo,
				hash_algo,
				created: None,
				sig_expiration: None,
				key_expiration: None,
				issuer_key_id: None,
				issuer_fingerprint: None,
				key_flags: None,
			};
			parse_sig_subpackets(hashed, true, &mut sig);

			if let Some(unhashed_len) = read_subpacket_area_len(version, body, &mut offset)
				&& let Some(unhashed_end) = offset.checked_add(unhashed_len)
				&& let Some(unhashed) = body.get(offset..unhashed_end)
			{
				parse_sig_subpackets(unhashed, false, &mut sig);
			}

			// Derive Issuer Key ID from Issuer Fingerprint when subpacket 16 is
			// absent.
			if sig.issuer_key_id.is_none()
				&& let Some((fp_ver, ref fp)) = sig.issuer_fingerprint
			{
				sig.issuer_key_id = key_id_from_fingerprint(fp_ver, fp);
			}
			Some(sig)
		},
		_ => None,
	}
}

/// Reads the hashed/unhashed subpacket area length (2 bytes in v4, 4 bytes in
/// v6).
fn read_subpacket_area_len(version: u8, body: &[u8], offset: &mut usize) -> Option<usize> {
	if version == 6 {
		let slice = body.get(*offset..offset.checked_add(4)?)?;
		*offset = offset.checked_add(4)?;
		Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize)
	} else {
		let slice = body.get(*offset..offset.checked_add(2)?)?;
		*offset = offset.checked_add(2)?;
		Some(usize::from(u16::from_be_bytes([slice[0], slice[1]])))
	}
}

/// Walks a signature subpacket area, extracting security-relevant subpackets
/// (creation time, key/signature expiration, key flags) only when `is_hashed`
/// is true.
fn parse_sig_subpackets(data: &[u8], is_hashed: bool, out: &mut SignaturePacket) {
	let mut offset = 0usize;
	let mut count = 0usize;
	while offset < data.len() && count < MAX_SUBPACKETS {
		let Some(&b0) = data.get(offset) else {
			break;
		};
		let (sub_len, len_bytes) = match b0 {
			0..=191 => (usize::from(b0), 1usize),
			192..=254 => {
				let Some(&b1) = data.get(offset + 1) else {
					break;
				};
				(((usize::from(b0) - 192) << 8) + usize::from(b1) + 192, 2usize)
			},
			255 => {
				let Some(slice) = data.get(offset + 1..offset + 5) else {
					break;
				};
				(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize, 5usize)
			},
		};
		let Some(sub_start) = offset.checked_add(len_bytes) else {
			break;
		};
		if sub_len == 0 {
			break;
		}
		let Some(sub_end) = sub_start.checked_add(sub_len) else {
			break;
		};
		let Some(sub) = data.get(sub_start..sub_end) else {
			break;
		};
		offset = sub_end;
		count += 1;

		let sub_type = sub[0] & 0x7f;
		let payload = &sub[1..];
		match sub_type {
			// 2: Signature Creation Time.
			2 if is_hashed && payload.len() == 4 && out.created.is_none() => {
				out.created =
					Some(u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]));
			},
			// 3: Signature Expiration Time (seconds after creation).
			3 if is_hashed && payload.len() == 4 && out.sig_expiration.is_none() => {
				out.sig_expiration =
					Some(u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]));
			},
			// 9: Key Expiration Time (seconds after key creation).
			9 if is_hashed && payload.len() == 4 && out.key_expiration.is_none() => {
				out.key_expiration =
					Some(u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]));
			},
			// 16: Issuer Key ID.
			16 if payload.len() == 8 && out.issuer_key_id.is_none() => {
				let mut kid = [0u8; 8];
				kid.copy_from_slice(payload);
				out.issuer_key_id = Some(kid);
			},
			// 27: Key Flags.
			27 if is_hashed && !payload.is_empty() && out.key_flags.is_none() => {
				out.key_flags = Some(payload[0]);
			},
			// 33: Issuer Fingerprint (1-byte key version + fingerprint bytes).
			33 if payload.len() >= 2 && out.issuer_fingerprint.is_none() => {
				let fp_ver = payload[0];
				let fp = &payload[1..];
				let valid_len = (fp_ver == 4 && fp.len() == 20) || (fp_ver == 6 && fp.len() == 32);
				if valid_len {
					out.issuer_fingerprint = Some((fp_ver, fp.to_vec()));
				}
			},
			_ => {},
		}
	}
}

/// Derives an 8-byte Key ID from a versioned fingerprint (last 8 bytes for v4,
/// first 8 bytes for v6).
fn key_id_from_fingerprint(version: u8, fp: &[u8]) -> Option<[u8; 8]> {
	let slice = match version {
		4 if fp.len() == 20 => &fp[12..20],
		6 if fp.len() == 32 => &fp[..8],
		_ => return None,
	};
	let mut kid = [0u8; 8];
	kid.copy_from_slice(slice);
	Some(kid)
}

/// Parsed Public-Key Encrypted Session Key packet (Tag 1).
struct PkeskPacket {
	key_id:   Option<[u8; 8]>,
	pub_algo: u8,
}

/// Parses a PKESK packet (Tag 1, versions 3 and 6).
fn parse_pkesk(body: &[u8]) -> Option<PkeskPacket> {
	let version = *body.first()?;
	match version {
		3 => {
			if body.len() < 10 {
				return None;
			}
			let mut kid = [0u8; 8];
			kid.copy_from_slice(&body[1..9]);
			let key_id = (kid != [0u8; 8]).then_some(kid);
			Some(PkeskPacket { key_id, pub_algo: body[9] })
		},
		6 => {
			let info_len = usize::from(*body.get(1)?);
			let algo_off = 2usize.checked_add(info_len)?;
			let pub_algo = *body.get(algo_off)?;
			let key_id = if info_len >= 2 {
				let key_ver = body[2];
				let fp = &body[3..algo_off];
				key_id_from_fingerprint(key_ver, fp)
			} else {
				None
			};
			Some(PkeskPacket { key_id, pub_algo })
		},
		_ => None,
	}
}

/// Parsed Symmetric-Key Encrypted Session Key packet (Tag 3).
struct SkeskPacket {
	version:  u8,
	cipher:   u8,
	aead:     Option<u8>,
	s2k_type: Option<u8>,
}

/// Parses a SKESK packet (Tag 3, versions 4 and 6).
fn parse_skesk(body: &[u8]) -> Option<SkeskPacket> {
	let version = *body.first()?;
	match version {
		4 => {
			let cipher = *body.get(1)?;
			let s2k_type = body.get(2).copied();
			Some(SkeskPacket { version, cipher, aead: None, s2k_type })
		},
		6 => {
			// RFC 9580 §5.3: version(1) + count(1) + cipher(1) + aead(1)
			// + s2k_len(1) + s2k_type(1).
			let cipher = *body.get(2)?;
			let aead = body.get(3).copied();
			let s2k_type = body.get(5).copied();
			Some(SkeskPacket { version, cipher, aead, s2k_type })
		},
		_ => None,
	}
}

/// Parsed Symmetrically Encrypted and Integrity Protected Data packet (Tag 18).
struct SeipdPacket {
	version:    u8,
	cipher:     Option<u8>,
	aead:       Option<u8>,
	chunk_size: Option<u32>,
}

/// Parses a SEIPD packet (Tag 18, versions 1 and 2).
fn parse_seipd(body: &[u8]) -> Option<SeipdPacket> {
	let version = *body.first()?;
	match version {
		1 if body.len() >= 2 => {
			Some(SeipdPacket { version, cipher: None, aead: None, chunk_size: None })
		},
		2 if body.len() >= 4 => {
			let cipher = Some(body[1]);
			let aead = Some(body[2]);
			let chunk_exp = u32::from(body[3]).saturating_add(6);
			let chunk_size = (chunk_exp < 32).then(|| 1u32 << chunk_exp);
			Some(SeipdPacket { version, cipher, aead, chunk_size })
		},
		_ => None,
	}
}

/// Parsed Literal Data packet (Tag 11).
struct LiteralPacket {
	format:   u8,
	filename: String,
	date:     u32,
}

/// Parses a Literal Data packet (Tag 11, RFC 4880 §5.9).
fn parse_literal(body: &[u8]) -> Option<LiteralPacket> {
	let format = *body.first()?;
	if !matches!(format, b'b' | b't' | b'u' | b'l' | b'm' | b'1') {
		return None;
	}
	let name_len = usize::from(*body.get(1)?);
	let name_end = 2usize.checked_add(name_len)?;
	let date_end = name_end.checked_add(4)?;
	if date_end > body.len() {
		return None;
	}
	let filename = String::from_utf8_lossy(&body[2..name_end]).into_owned();
	let date = u32::from_be_bytes([
		body[name_end],
		body[name_end + 1],
		body[name_end + 2],
		body[name_end + 3],
	]);
	Some(LiteralPacket { format, filename, date })
}

// ---------------------------------------------------------------------------
// FactSheet Builders
// ---------------------------------------------------------------------------

/// Dispatches parsed `OpenPGP` packets to the appropriate [`FactSheet`]
/// builder.
fn build_sheet_from_packets(
	packets: &[Packet<'_>],
	armor: Option<&ArmorMeta>,
) -> Option<FactSheet> {
	let has_primary_key = packets.iter().any(|p| matches!(p.tag, 5 | 6));
	if has_primary_key {
		return build_key_sheet(packets, armor);
	}
	let has_encrypted = packets.iter().any(|p| matches!(p.tag, 1 | 3 | 9 | 18 | 20));
	if has_encrypted {
		return build_encrypted_sheet(packets, armor);
	}
	let has_literal = packets.iter().any(|p| p.tag == 11);
	if has_literal {
		return build_literal_sheet(packets, armor);
	}
	let has_signature = packets.iter().any(|p| p.tag == 2);
	if has_signature {
		return build_signature_sheet(packets, armor);
	}
	let has_compressed = packets.iter().any(|p| p.tag == 8);
	if has_compressed {
		return build_compressed_sheet(packets, armor);
	}
	None
}

/// One parsed subkey with optional expiration and key flags from its binding
/// signature.
struct SubkeyEntry {
	key:            KeyPacket,
	expiration_sec: Option<u32>,
	sig_created:    u32,
	key_flags:      Option<u8>,
	revoked:        bool,
}

/// One transferable primary key together with its User IDs, self-signature
/// expiration, and subkeys.
struct TransferableKey {
	primary:        KeyPacket,
	user_ids:       Vec<String>,
	expiration_sec: Option<u32>,
	sig_created:    u32,
	key_flags:      Option<u8>,
	revoked:        bool,
	subkeys:        Vec<SubkeyEntry>,
}

/// Context tracking which component of a transferable key subsequent Tag 2
/// signatures bind to.
#[derive(Clone, Copy)]
enum KeyWalkContext {
	Primary,
	UserId,
	Subkey(usize),
}

/// Builds a [`FactSheet`] for one or more `OpenPGP` Public or Secret Keys.
fn build_key_sheet(packets: &[Packet<'_>], armor: Option<&ArmorMeta>) -> Option<FactSheet> {
	let mut keys: Vec<TransferableKey> = Vec::new();
	let mut ctx = KeyWalkContext::Primary;
	let mut any_secret = false;

	for packet in packets {
		match packet.tag {
			5 | 6 => {
				let is_secret = packet.tag == 5;
				if is_secret {
					any_secret = true;
				}
				if let Some(key) = parse_key_packet(&packet.body, is_secret) {
					keys.push(TransferableKey {
						primary:        key,
						user_ids:       Vec::new(),
						expiration_sec: None,
						sig_created:    0,
						key_flags:      None,
						revoked:        false,
						subkeys:        Vec::new(),
					});
					ctx = KeyWalkContext::Primary;
				}
			},
			13 => {
				if let Some(cur) = keys.last_mut() {
					let uid = String::from_utf8_lossy(&packet.body).trim().to_owned();
					if !uid.is_empty() && !cur.user_ids.contains(&uid) {
						cur.user_ids.push(uid);
					}
					ctx = KeyWalkContext::UserId;
				}
			},
			7 | 14 => {
				let is_secret = packet.tag == 7;
				if is_secret {
					any_secret = true;
				}
				if let Some(cur) = keys.last_mut()
					&& let Some(sub) = parse_key_packet(&packet.body, is_secret)
				{
					let idx = cur.subkeys.len();
					cur.subkeys.push(SubkeyEntry {
						key:            sub,
						expiration_sec: None,
						sig_created:    0,
						key_flags:      None,
						revoked:        false,
					});
					ctx = KeyWalkContext::Subkey(idx);
				}
			},
			2 => {
				if let Some(cur) = keys.last_mut()
					&& let Some(sig) = parse_signature_packet(&packet.body)
				{
					apply_key_signature(cur, ctx, &sig);
				}
			},
			_ => {},
		}
	}

	let first = keys.first()?;
	let mut rows = Vec::new();
	push_row(&mut rows, "Version", format!("v{}", first.primary.version));
	push_row(&mut rows, "Algorithm", first.primary.algorithm_display());
	if !first.primary.fingerprint.is_empty() {
		push_row(&mut rows, "Fingerprint", format_fingerprint(&first.primary.fingerprint));
	}
	if let Some(kid) = first.primary.key_id {
		push_row(&mut rows, "Key ID", format_hex_upper(&kid));
	}
	push_row(&mut rows, "Created", format_unix_utc(u64::from(first.primary.created)));
	if let Some(expires) = format_key_expiration(&first.primary, first.expiration_sec) {
		push_row(&mut rows, "Expires", expires);
	}
	if let Some(flags) = first.key_flags {
		let usage = format_key_flags(flags);
		if !usage.is_empty() {
			push_row(&mut rows, "Usage", usage);
		}
	}
	if first.revoked {
		push_row(&mut rows, "Status", "Revoked");
	}
	if !first.user_ids.is_empty() {
		let label = if first.user_ids.len() == 1 {
			"User ID"
		} else {
			"User IDs"
		};
		push_row(&mut rows, label, format_inline_list(&first.user_ids, "; "));
	}
	if !first.subkeys.is_empty() {
		let count = first.subkeys.len();
		let suffix = if count == 1 { "subkey" } else { "subkeys" };
		push_row(&mut rows, "Subkeys", format!("{count} {suffix}"));
	}
	if keys.len() > 1 {
		push_row(&mut rows, "Keys", format!("{} primary keys", keys.len()));
	}
	append_encoding_rows(&mut rows, armor);

	let text_preview = build_key_text_preview(&keys);
	let kind = match (any_secret, keys.len() > 1) {
		(true, true) => "OpenPGP Secret Keyring",
		(true, false) => "OpenPGP Secret Key",
		(false, true) => "OpenPGP Public Keyring",
		(false, false) => "OpenPGP Public Key",
	};
	let note = any_secret.then(|| String::from(SECRET_KEY_NOTE));

	Some(FactSheet {
		kind: Some(String::from(kind)),
		note,
		rows,
		cover: None,
		text_preview,
		executable: false,
	})
}

/// Applies a Tag 2 signature to the active transferable key component
/// (recording key expiration, key flags, and revocation state).
fn apply_key_signature(key: &mut TransferableKey, ctx: KeyWalkContext, sig: &SignaturePacket) {
	let is_self_sig = match (&sig.issuer_fingerprint, sig.issuer_key_id) {
		(Some((_, fp)), _) if !key.primary.fingerprint.is_empty() => {
			fp.as_slice() == key.primary.fingerprint.as_slice()
		},
		(_, Some(kid)) if key.primary.key_id.is_some() => Some(kid) == key.primary.key_id,
		_ => true,
	};
	if !is_self_sig {
		return;
	}
	let sig_time = sig.created.unwrap_or(0);
	match (ctx, sig.sig_type) {
		(KeyWalkContext::Primary | KeyWalkContext::UserId, 0x10..=0x13 | 0x1f) => {
			if sig_time >= key.sig_created {
				key.sig_created = sig_time;
				if let Some(exp) = sig.key_expiration {
					key.expiration_sec = Some(exp);
				}
				if let Some(flags) = sig.key_flags {
					key.key_flags = Some(flags);
				}
			}
		},
		(KeyWalkContext::Primary, 0x20) => {
			key.revoked = true;
		},
		(KeyWalkContext::Subkey(idx), 0x18) => {
			if let Some(sub) = key.subkeys.get_mut(idx)
				&& sig_time >= sub.sig_created
			{
				sub.sig_created = sig_time;
				if let Some(exp) = sig.key_expiration {
					sub.expiration_sec = Some(exp);
				}
				if let Some(flags) = sig.key_flags {
					sub.key_flags = Some(flags);
				}
			}
		},
		(KeyWalkContext::Subkey(idx), 0x28) => {
			if let Some(sub) = key.subkeys.get_mut(idx) {
				sub.revoked = true;
			}
		},
		_ => {},
	}
}

/// Formats a key's expiration date from a self-signature's subpacket 9 (or a
/// v3 key's `valid_days` field).
fn format_key_expiration(key: &KeyPacket, sig_expiration_sec: Option<u32>) -> Option<String> {
	if let Some(exp) = sig_expiration_sec {
		return Some(if exp == 0 {
			String::from("Never")
		} else {
			format_unix_utc(u64::from(key.created).saturating_add(u64::from(exp)))
		});
	}
	if let Some(days) = key.v3_valid_days {
		let secs = u64::from(days).saturating_mul(86_400);
		return Some(format_unix_utc(u64::from(key.created).saturating_add(secs)));
	}
	None
}

/// Builds a monospace summary of subkeys (and any extra keys/User IDs in a
/// keyring) for `FactSheet::text_preview`. Never includes secret key material.
fn build_key_text_preview(keys: &[TransferableKey]) -> Option<String> {
	let first = keys.first()?;
	let needs_preview =
		!first.subkeys.is_empty() || keys.len() > 1 || first.user_ids.len() > MAX_INLINE_ITEMS;
	if !needs_preview {
		return None;
	}
	let mut out = String::new();
	if !first.subkeys.is_empty() {
		let _ = writeln!(out, "Subkeys ({}):", first.subkeys.len());
		for (i, sub) in first.subkeys.iter().enumerate() {
			if out.len() >= MAX_PREVIEW_BYTES {
				out.push_str("… (truncated)\n");
				break;
			}
			let _ = write!(out, "  {}. v{} {}", i + 1, sub.key.version, sub.key.algorithm_display());
			if let Some(kid) = sub.key.key_id {
				let _ = write!(out, "  Key ID: {}", format_hex_upper(&kid));
			}
			let _ = write!(out, "  Created: {}", format_unix_utc(u64::from(sub.key.created)));
			if let Some(exp) = format_key_expiration(&sub.key, sub.expiration_sec) {
				let _ = write!(out, "  Expires: {exp}");
			}
			if let Some(flags) = sub.key_flags {
				let usage = format_key_flags(flags);
				if !usage.is_empty() {
					let _ = write!(out, "  [{usage}]");
				}
			}
			if sub.revoked {
				out.push_str("  [Revoked]");
			}
			out.push('\n');
			if !sub.key.fingerprint.is_empty() {
				let fp = format_fingerprint(&sub.key.fingerprint);
				let _ = writeln!(out, "     Fingerprint: {fp}");
			}
		}
	}
	if first.user_ids.len() > MAX_INLINE_ITEMS && out.len() < MAX_PREVIEW_BYTES {
		if !out.is_empty() {
			out.push('\n');
		}
		let _ = writeln!(out, "User IDs ({}):", first.user_ids.len());
		for uid in &first.user_ids {
			if out.len() >= MAX_PREVIEW_BYTES {
				out.push_str("… (truncated)\n");
				break;
			}
			let _ = writeln!(out, "  - {uid}");
		}
	}
	if keys.len() > 1 && out.len() < MAX_PREVIEW_BYTES {
		if !out.is_empty() {
			out.push('\n');
		}
		let _ = writeln!(out, "Additional Primary Keys ({}):", keys.len() - 1);
		for (i, extra) in keys.iter().skip(1).enumerate() {
			if out.len() >= MAX_PREVIEW_BYTES {
				out.push_str("… (truncated)\n");
				break;
			}
			let _ = write!(
				out,
				"  {}. v{} {}",
				i + 2,
				extra.primary.version,
				extra.primary.algorithm_display()
			);
			if let Some(kid) = extra.primary.key_id {
				let _ = write!(out, "  Key ID: {}", format_hex_upper(&kid));
			}
			if let Some(uid) = extra.user_ids.first() {
				let _ = write!(out, "  ({uid})");
			}
			out.push('\n');
		}
	}
	let trimmed = out.trim_end().to_owned();
	(!trimmed.is_empty()).then_some(trimmed)
}

/// Builds a [`FactSheet`] for an `OpenPGP` Encrypted Message (Tags 1, 3, 9,
/// 18, 20).
fn build_encrypted_sheet(packets: &[Packet<'_>], armor: Option<&ArmorMeta>) -> Option<FactSheet> {
	let mut recipients: Vec<String> = Vec::new();
	let mut pub_algos: Vec<String> = Vec::new();
	let mut ciphers: Vec<String> = Vec::new();
	let mut skesk_summaries: Vec<String> = Vec::new();
	let mut seipd_info: Option<SeipdPacket> = None;
	let mut has_sed = false;
	let mut has_aead_tag20 = false;

	for packet in packets {
		match packet.tag {
			1 => {
				if let Some(pkesk) = parse_pkesk(&packet.body) {
					let rec = pkesk
						.key_id
						.map_or_else(|| String::from("Anonymous (wildcard)"), |k| format_hex_upper(&k));
					recipients.push(rec);
					let alg = pub_key_algo_name(pkesk.pub_algo).into_owned();
					if !pub_algos.contains(&alg) {
						pub_algos.push(alg);
					}
				}
			},
			3 => {
				if let Some(skesk) = parse_skesk(&packet.body) {
					let cipher = sym_algo_name(skesk.cipher).into_owned();
					if !ciphers.contains(&cipher) {
						ciphers.push(cipher.clone());
					}
					let mut desc = format!("SKESK v{} ({cipher}", skesk.version);
					if let Some(aead) = skesk.aead {
						let _ = write!(desc, " / {}", aead_algo_name(aead));
					}
					if let Some(s2k) = skesk.s2k_type {
						let _ = write!(desc, ", {}", s2k_type_name(s2k));
					}
					desc.push(')');
					skesk_summaries.push(desc);
				}
			},
			9 => has_sed = true,
			18 => {
				if let Some(seipd) = parse_seipd(&packet.body) {
					if let Some(c) = seipd.cipher {
						let cipher = sym_algo_name(c).into_owned();
						if !ciphers.contains(&cipher) {
							ciphers.push(cipher);
						}
					}
					seipd_info = Some(seipd);
				}
			},
			20 => {
				has_aead_tag20 = true;
				if let Some(&c) = packet.body.get(1) {
					let cipher = sym_algo_name(c).into_owned();
					if !ciphers.contains(&cipher) {
						ciphers.push(cipher);
					}
				}
			},
			_ => {},
		}
	}

	if recipients.is_empty()
		&& skesk_summaries.is_empty()
		&& seipd_info.is_none()
		&& !has_sed
		&& !has_aead_tag20
	{
		return None;
	}

	let mut rows = Vec::new();
	if !recipients.is_empty() {
		let label = if recipients.len() == 1 {
			"Recipient"
		} else {
			"Recipients"
		};
		push_row(&mut rows, label, format_inline_list(&recipients, ", "));
	}
	if !pub_algos.is_empty() {
		push_row(&mut rows, "Public-Key Algorithm", pub_algos.join(", "));
	}
	if !skesk_summaries.is_empty() {
		push_row(&mut rows, "Symmetric Key", format_inline_list(&skesk_summaries, "; "));
	}
	if !ciphers.is_empty() {
		push_row(&mut rows, "Cipher", ciphers.join(", "));
	}
	if let Some(ref seipd) = seipd_info {
		let container = match (seipd.version, seipd.cipher, seipd.aead) {
			(2, Some(c), Some(a)) => {
				let mut s = format!("SEIPD v2 ({} / {})", sym_algo_name(c), aead_algo_name(a));
				if let Some(chunk) = seipd.chunk_size {
					let _ = write!(s, ", {chunk}-byte chunks");
				}
				s
			},
			(2, ..) => String::from("SEIPD v2 (AEAD)"),
			_ => String::from("SEIPD v1 (CFB + MDC)"),
		};
		push_row(&mut rows, "Protection", container);
	} else if has_aead_tag20 {
		push_row(&mut rows, "Protection", "AEAD Encrypted Data");
	} else if has_sed {
		push_row(&mut rows, "Protection", "Symmetrically Encrypted Data (legacy, no MDC)");
	}
	append_encoding_rows(&mut rows, armor);

	let text_preview = (recipients.len() > MAX_INLINE_ITEMS).then(|| {
		let mut out = format!("Recipients ({}):\n", recipients.len());
		for rec in &recipients {
			if out.len() >= MAX_PREVIEW_BYTES {
				out.push_str("… (truncated)\n");
				break;
			}
			let _ = writeln!(out, "  - {rec}");
		}
		out.trim_end().to_owned()
	});

	Some(FactSheet {
		kind: Some(String::from("OpenPGP Encrypted Message")),
		note: None,
		rows,
		cover: None,
		text_preview,
		executable: false,
	})
}

/// Builds a [`FactSheet`] for an `OpenPGP` Signature file (Tag 2).
fn build_signature_sheet(packets: &[Packet<'_>], armor: Option<&ArmorMeta>) -> Option<FactSheet> {
	let sigs: Vec<SignaturePacket> = packets
		.iter()
		.filter(|p| p.tag == 2)
		.filter_map(|p| parse_signature_packet(&p.body))
		.collect();
	let first = sigs.first()?;

	let mut rows = Vec::new();
	append_signature_rows(&mut rows, first);
	if sigs.len() > 1 {
		push_row(&mut rows, "Signatures", format!("{} signatures", sigs.len()));
	}
	append_encoding_rows(&mut rows, armor);

	Some(FactSheet {
		kind: Some(String::from("OpenPGP Signature")),
		note: None,
		rows,
		cover: None,
		text_preview: None,
		executable: false,
	})
}

/// Builds a [`FactSheet`] for an `OpenPGP` Literal Data packet (Tag 11),
/// optionally accompanied by signature packets.
fn build_literal_sheet(packets: &[Packet<'_>], armor: Option<&ArmorMeta>) -> Option<FactSheet> {
	let lit = packets
		.iter()
		.filter(|p| p.tag == 11)
		.find_map(|p| parse_literal(&p.body))?;

	let mut rows = Vec::new();
	push_row(&mut rows, "Data Format", format_literal_mode(lit.format));
	if !lit.filename.is_empty() {
		push_row(&mut rows, "Filename", lit.filename);
	}
	if lit.date > 0 {
		push_row(&mut rows, "Date", format_unix_utc(u64::from(lit.date)));
	}

	let sig = packets
		.iter()
		.filter(|p| p.tag == 2)
		.find_map(|p| parse_signature_packet(&p.body));
	if let Some(ref sig) = sig {
		append_signature_rows(&mut rows, sig);
	}
	append_encoding_rows(&mut rows, armor);

	let kind = if sig.is_some() {
		"OpenPGP Signed Message"
	} else {
		"OpenPGP Literal Data"
	};
	Some(FactSheet {
		kind: Some(String::from(kind)),
		note: None,
		rows,
		cover: None,
		text_preview: None,
		executable: false,
	})
}

/// Builds a [`FactSheet`] for a standalone `OpenPGP` Compressed Data packet
/// (Tag 8).
fn build_compressed_sheet(packets: &[Packet<'_>], armor: Option<&ArmorMeta>) -> Option<FactSheet> {
	let comp = packets.iter().find(|p| p.tag == 8)?;
	let algo = *comp.body.first()?;
	if algo > 3 {
		return None;
	}
	let mut rows = Vec::new();
	push_row(&mut rows, "Compression", compression_algo_name(algo));
	append_encoding_rows(&mut rows, armor);
	Some(FactSheet {
		kind: Some(String::from("OpenPGP Compressed Message")),
		note: None,
		rows,
		cover: None,
		text_preview: None,
		executable: false,
	})
}

/// Appends standard signature metadata rows for `sig`.
fn append_signature_rows(rows: &mut Vec<FactRow>, sig: &SignaturePacket) {
	push_row(rows, "Version", format!("v{}", sig.version));
	push_row(rows, "Signature Type", sig_type_name(sig.sig_type));
	push_row(rows, "Public-Key Algorithm", pub_key_algo_name(sig.pub_algo));
	push_row(rows, "Hash Algorithm", hash_algo_name(sig.hash_algo));
	if let Some(created) = sig.created {
		push_row(rows, "Created", format_unix_utc(u64::from(created)));
		if let Some(exp) = sig.sig_expiration
			&& exp > 0
		{
			push_row(
				rows,
				"Expires",
				format_unix_utc(u64::from(created).saturating_add(u64::from(exp))),
			);
		}
	}
	if let Some(kid) = sig.issuer_key_id {
		push_row(rows, "Issuer Key ID", format_hex_upper(&kid));
	}
	if let Some((_, ref fp)) = sig.issuer_fingerprint {
		push_row(rows, "Issuer Fingerprint", format_fingerprint(fp));
	}
}

/// Appends encoding (`ASCII-armored` vs `Binary`), optional CRC-24 checksum
/// status, and any `Comment:` armor header.
fn append_encoding_rows(rows: &mut Vec<FactRow>, armor: Option<&ArmorMeta>) {
	if let Some(meta) = armor {
		push_row(rows, "Encoding", "ASCII-armored");
		append_crc_row(rows, meta.crc);
		if let Some((_, comment)) = meta
			.headers
			.iter()
			.find(|(k, v)| k.eq_ignore_ascii_case("Comment") && !v.is_empty())
		{
			push_row(rows, "Comment", comment.as_str());
		}
	} else {
		push_row(rows, "Encoding", "Binary");
	}
}

/// Appends a `CRC-24` status row when an ASCII-armor checksum line was present.
fn append_crc_row(rows: &mut Vec<FactRow>, crc: Crc24Status) {
	match crc {
		Crc24Status::Absent => {},
		Crc24Status::Valid => push_row(rows, "CRC-24", "Valid"),
		Crc24Status::Mismatch { expected, actual } => {
			push_row(rows, "CRC-24", format!("Mismatch (expected {expected:06X}, got {actual:06X})"));
		},
	}
}

// ---------------------------------------------------------------------------
// Algorithm & Registry Lookup Tables (RFC 4880 / RFC 6637 / RFC 9580)
// ---------------------------------------------------------------------------

/// Returns the human-readable `OpenPGP` public-key algorithm name.
fn pub_key_algo_name(id: u8) -> Cow<'static, str> {
	match id {
		1 => Cow::Borrowed("RSA"),
		2 => Cow::Borrowed("RSA (Encrypt-Only)"),
		3 => Cow::Borrowed("RSA (Sign-Only)"),
		16 => Cow::Borrowed("ElGamal (Encrypt-Only)"),
		17 => Cow::Borrowed("DSA"),
		18 => Cow::Borrowed("ECDH"),
		19 => Cow::Borrowed("ECDSA"),
		20 => Cow::Borrowed("ElGamal"),
		22 => Cow::Borrowed("EdDSA Legacy"),
		25 => Cow::Borrowed("X25519"),
		26 => Cow::Borrowed("X448"),
		27 => Cow::Borrowed("Ed25519"),
		28 => Cow::Borrowed("Ed448"),
		_ => Cow::Owned(format!("Unknown ({id})")),
	}
}

/// Returns the human-readable `OpenPGP` symmetric cipher algorithm name.
fn sym_algo_name(id: u8) -> Cow<'static, str> {
	match id {
		0 => Cow::Borrowed("Plaintext"),
		1 => Cow::Borrowed("IDEA"),
		2 => Cow::Borrowed("3DES"),
		3 => Cow::Borrowed("CAST5"),
		4 => Cow::Borrowed("Blowfish"),
		7 => Cow::Borrowed("AES-128"),
		8 => Cow::Borrowed("AES-192"),
		9 => Cow::Borrowed("AES-256"),
		10 => Cow::Borrowed("Twofish"),
		11 => Cow::Borrowed("Camellia-128"),
		12 => Cow::Borrowed("Camellia-192"),
		13 => Cow::Borrowed("Camellia-256"),
		_ => Cow::Owned(format!("Unknown ({id})")),
	}
}

/// Returns the human-readable `OpenPGP` hash algorithm name.
fn hash_algo_name(id: u8) -> Cow<'static, str> {
	match id {
		1 => Cow::Borrowed("MD5"),
		2 => Cow::Borrowed("SHA-1"),
		3 => Cow::Borrowed("RIPEMD-160"),
		8 => Cow::Borrowed("SHA-256"),
		9 => Cow::Borrowed("SHA-384"),
		10 => Cow::Borrowed("SHA-512"),
		11 => Cow::Borrowed("SHA-224"),
		12 => Cow::Borrowed("SHA3-256"),
		14 => Cow::Borrowed("SHA3-512"),
		_ => Cow::Owned(format!("Unknown ({id})")),
	}
}

/// Returns the human-readable `OpenPGP` AEAD algorithm name (RFC 9580 §9.6).
fn aead_algo_name(id: u8) -> Cow<'static, str> {
	match id {
		1 => Cow::Borrowed("EAX"),
		2 => Cow::Borrowed("OCB"),
		3 => Cow::Borrowed("GCM"),
		_ => Cow::Owned(format!("Unknown ({id})")),
	}
}

/// Returns the human-readable `OpenPGP` S2K specifier name.
fn s2k_type_name(id: u8) -> Cow<'static, str> {
	match id {
		0 => Cow::Borrowed("Simple S2K"),
		1 => Cow::Borrowed("Salted S2K"),
		3 => Cow::Borrowed("Iterated & Salted S2K"),
		4 => Cow::Borrowed("Argon2"),
		_ => Cow::Owned(format!("S2K ({id})")),
	}
}

/// Returns the human-readable `OpenPGP` compression algorithm name.
const fn compression_algo_name(id: u8) -> &'static str {
	match id {
		0 => "Uncompressed",
		1 => "ZIP",
		2 => "ZLIB",
		3 => "BZip2",
		_ => "Unknown",
	}
}

/// Returns the human-readable `OpenPGP` signature type name.
fn sig_type_name(sig_type: u8) -> Cow<'static, str> {
	match sig_type {
		0x00 => Cow::Borrowed("Binary Document"),
		0x01 => Cow::Borrowed("Canonical Text Document"),
		0x02 => Cow::Borrowed("Standalone"),
		0x10 => Cow::Borrowed("Generic Certification"),
		0x11 => Cow::Borrowed("Persona Certification"),
		0x12 => Cow::Borrowed("Casual Certification"),
		0x13 => Cow::Borrowed("Positive Certification"),
		0x18 => Cow::Borrowed("Subkey Binding"),
		0x19 => Cow::Borrowed("Primary Key Binding"),
		0x1f => Cow::Borrowed("Direct Key"),
		0x20 => Cow::Borrowed("Key Revocation"),
		0x28 => Cow::Borrowed("Subkey Revocation"),
		0x30 => Cow::Borrowed("Certification Revocation"),
		0x40 => Cow::Borrowed("Timestamp"),
		0x50 => Cow::Borrowed("Third-Party Confirmation"),
		_ => Cow::Owned(format!("Unknown (0x{sig_type:02x})")),
	}
}

/// Maps a DER-encoded elliptic curve OID body (without tag/length) to its
/// canonical curve name (RFC 6637 / RFC 9580 §9.2).
const fn curve_oid_name(oid: &[u8]) -> Option<&'static str> {
	match oid {
		[0x2b, 0x06, 0x01, 0x04, 0x01, 0xda, 0x47, 0x0f, 0x01] | [0x2b, 0x65, 0x70] => {
			Some("Ed25519")
		},
		[0x2b, 0x06, 0x01, 0x04, 0x01, 0x97, 0x55, 0x01, 0x05, 0x01] => Some("Curve25519"),
		[0x2b, 0x65, 0x6e] => Some("X25519"),
		[0x2b, 0x65, 0x6f] => Some("X448"),
		[0x2b, 0x65, 0x71] => Some("Ed448"),
		[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07] => Some("NIST P-256"),
		[0x2b, 0x81, 0x04, 0x00, 0x22] => Some("NIST P-384"),
		[0x2b, 0x81, 0x04, 0x00, 0x23] => Some("NIST P-521"),
		[0x2b, 0x81, 0x04, 0x00, 0x0a] => Some("secp256k1"),
		[0x2b, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x07] => Some("Brainpool P-256r1"),
		[0x2b, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0b] => Some("Brainpool P-384r1"),
		[0x2b, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0d] => Some("Brainpool P-512r1"),
		_ => None,
	}
}

/// Formats a Tag 11 Literal Data mode byte.
const fn format_literal_mode(mode: u8) -> &'static str {
	match mode {
		b'b' => "Binary (b)",
		b't' => "Text (t)",
		b'u' => "UTF-8 Text (u)",
		b'l' | b'1' => "Local (l)",
		b'm' => "MIME (m)",
		_ => "Unknown",
	}
}

/// Formats `OpenPGP` Key Flags (subpacket 27) into a comma-separated label.
fn format_key_flags(flags: u8) -> String {
	let mut parts = Vec::new();
	if flags & 0x01 != 0 {
		parts.push("Certify");
	}
	if flags & 0x02 != 0 {
		parts.push("Sign");
	}
	if flags & 0x0c != 0 {
		parts.push("Encrypt");
	}
	if flags & 0x20 != 0 {
		parts.push("Auth");
	}
	parts.join(", ")
}

// ---------------------------------------------------------------------------
// General Formatting & Byte Helpers
// ---------------------------------------------------------------------------

/// Appends a non-empty [`FactRow`] to `rows`.
fn push_row(rows: &mut Vec<FactRow>, label: &str, value: impl Into<String>) {
	let value = value.into();
	if !value.is_empty() {
		rows.push(FactRow { label: label.to_owned(), value });
	}
}

/// Formats up to [`MAX_INLINE_ITEMS`] entries separated by `sep`, appending
/// `(+N more)` if truncated.
fn format_inline_list(items: &[String], sep: &str) -> String {
	let shown: Vec<&str> = items
		.iter()
		.take(MAX_INLINE_ITEMS)
		.map(String::as_str)
		.collect();
	let mut out = shown.join(sep);
	if items.len() > MAX_INLINE_ITEMS {
		let extra = items.len() - MAX_INLINE_ITEMS;
		let _ = write!(out, " (+{extra} more)");
	}
	out
}

/// Formats a fingerprint byte slice as uppercase hex grouped into 4-char
/// blocks (`AAAA BBBB CCCC …`).
fn format_fingerprint(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(bytes.len().saturating_mul(2) + bytes.len() / 2);
	for (i, &b) in bytes.iter().enumerate() {
		if i > 0 && i.is_multiple_of(2) {
			out.push(' ');
		}
		let _ = write!(out, "{b:02X}");
	}
	out
}

/// Formats `bytes` as contiguous uppercase hex.
fn format_hex_upper(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(bytes.len().saturating_mul(2));
	for &b in bytes {
		let _ = write!(out, "{b:02X}");
	}
	out
}

/// Formats a Unix timestamp in seconds as `YYYY-MM-DD HH:MM:SS UTC` using
/// Howard Hinnant's civil-from-days algorithm (pure Rust, `wasm32`-clean).
fn format_unix_utc(secs: u64) -> String {
	let days = secs / 86_400;
	let rem = secs % 86_400;
	let hour = rem / 3_600;
	let minute = (rem % 3_600) / 60;
	let second = rem % 60;

	let z = (days as i64).saturating_add(719_468);
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097) as u64;
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = (yoe as i64) + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = doy - (153 * mp + 2) / 5 + 1;
	let month = if mp < 10 { mp + 3 } else { mp - 9 };
	let year = if month <= 2 { y + 1 } else { y };

	format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// Finds the largest UTF-8 character boundary at or below `index` in `s`.
fn floor_char_boundary(s: &str, index: usize) -> usize {
	let mut end = index.min(s.len());
	while end > 0 && !s.is_char_boundary(end) {
		end -= 1;
	}
	end
}

/// Finds the first occurrence of `needle` inside `haystack`.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
	if needle.is_empty() || needle.len() > haystack.len() {
		return None;
	}
	let first = needle[0];
	let mut offset = 0;
	let limit = haystack.len() - needle.len();
	while offset <= limit {
		let rel = memchr::memchr(first, &haystack[offset..=limit])?;
		let pos = offset + rel;
		if haystack[pos..].starts_with(needle) {
			return Some(pos);
		}
		offset = pos + 1;
	}
	None
}

// ---------------------------------------------------------------------------
// Pure-Rust SHA-1 & SHA-256 (FIPS 180-4)
// ---------------------------------------------------------------------------

/// Streaming pure-Rust SHA-1 hasher (FIPS 180-4) for RFC 4880 v4 fingerprints.
struct Sha1 {
	state:   [u32; 5],
	buf:     [u8; 64],
	buf_len: usize,
	total:   u64,
}

impl Sha1 {
	/// Creates a new SHA-1 hasher.
	const fn new() -> Self {
		Self {
			state:   [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0],
			buf:     [0u8; 64],
			buf_len: 0,
			total:   0,
		}
	}

	/// Feeds `data` into the SHA-1 hasher.
	fn update(&mut self, mut data: &[u8]) {
		self.total = self.total.wrapping_add(data.len() as u64);
		if self.buf_len > 0 {
			let need = 64 - self.buf_len;
			if data.len() < need {
				self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
				self.buf_len += data.len();
				return;
			}
			self.buf[self.buf_len..64].copy_from_slice(&data[..need]);
			let block = self.buf;
			Self::compress(&mut self.state, &block);
			self.buf_len = 0;
			data = &data[need..];
		}
		let (chunks, rem) = data.as_chunks::<64>();
		for block in chunks {
			Self::compress(&mut self.state, block);
		}
		if !rem.is_empty() {
			self.buf[..rem.len()].copy_from_slice(rem);
			self.buf_len = rem.len();
		}
	}

	/// Finalizes and returns the 20-byte SHA-1 digest.
	fn finalize(mut self) -> [u8; 20] {
		let mut tail = [0u8; 128];
		tail[..self.buf_len].copy_from_slice(&self.buf[..self.buf_len]);
		tail[self.buf_len] = 0x80;
		let total_len = if self.buf_len < 56 { 64 } else { 128 };
		let bit_len = self.total.wrapping_mul(8);
		tail[total_len - 8..total_len].copy_from_slice(&bit_len.to_be_bytes());
		Self::compress(&mut self.state, &tail[..64]);
		if total_len == 128 {
			Self::compress(&mut self.state, &tail[64..128]);
		}
		let mut out = [0u8; 20];
		for (word, slot) in self.state.iter().zip(out.as_chunks_mut::<4>().0) {
			*slot = word.to_be_bytes();
		}
		out
	}

	/// Compresses one 64-byte SHA-1 block into `state`.
	fn compress(state: &mut [u32; 5], block: &[u8]) {
		let mut w = [0u32; 80];
		for (dst, &src) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
			*dst = u32::from_be_bytes(src);
		}
		for i in 16..80 {
			w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
		}
		let [mut a, mut b, mut c, mut d, mut e] = *state;
		for (i, &wi) in w.iter().enumerate() {
			let (f, k) = match i {
				0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
				20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
				40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
				_ => (b ^ c ^ d, 0xca62_c1d6u32),
			};
			let temp = a
				.rotate_left(5)
				.wrapping_add(f)
				.wrapping_add(e)
				.wrapping_add(k)
				.wrapping_add(wi);
			e = d;
			d = c;
			c = b.rotate_left(30);
			b = a;
			a = temp;
		}
		state[0] = state[0].wrapping_add(a);
		state[1] = state[1].wrapping_add(b);
		state[2] = state[2].wrapping_add(c);
		state[3] = state[3].wrapping_add(d);
		state[4] = state[4].wrapping_add(e);
	}
}

/// Streaming pure-Rust SHA-256 hasher (FIPS 180-4) for RFC 9580 v6
/// fingerprints.
struct Sha256 {
	state:   [u32; 8],
	buf:     [u8; 64],
	buf_len: usize,
	total:   u64,
}

impl Sha256 {
	/// Creates a new SHA-256 hasher.
	const fn new() -> Self {
		Self {
			state:   [
				0x6a09_e667,
				0xbb67_ae85,
				0x3c6e_f372,
				0xa54f_f53a,
				0x510e_527f,
				0x9b05_688c,
				0x1f83_d9ab,
				0x5be0_cd19,
			],
			buf:     [0u8; 64],
			buf_len: 0,
			total:   0,
		}
	}

	/// Feeds `data` into the SHA-256 hasher.
	fn update(&mut self, mut data: &[u8]) {
		self.total = self.total.wrapping_add(data.len() as u64);
		if self.buf_len > 0 {
			let need = 64 - self.buf_len;
			if data.len() < need {
				self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
				self.buf_len += data.len();
				return;
			}
			self.buf[self.buf_len..64].copy_from_slice(&data[..need]);
			let block = self.buf;
			Self::compress(&mut self.state, &block);
			self.buf_len = 0;
			data = &data[need..];
		}
		let (chunks, rem) = data.as_chunks::<64>();
		for block in chunks {
			Self::compress(&mut self.state, block);
		}
		if !rem.is_empty() {
			self.buf[..rem.len()].copy_from_slice(rem);
			self.buf_len = rem.len();
		}
	}

	/// Finalizes and returns the 32-byte SHA-256 digest.
	fn finalize(mut self) -> [u8; 32] {
		let mut tail = [0u8; 128];
		tail[..self.buf_len].copy_from_slice(&self.buf[..self.buf_len]);
		tail[self.buf_len] = 0x80;
		let total_len = if self.buf_len < 56 { 64 } else { 128 };
		let bit_len = self.total.wrapping_mul(8);
		tail[total_len - 8..total_len].copy_from_slice(&bit_len.to_be_bytes());
		Self::compress(&mut self.state, &tail[..64]);
		if total_len == 128 {
			Self::compress(&mut self.state, &tail[64..128]);
		}
		let mut out = [0u8; 32];
		for (word, slot) in self.state.iter().zip(out.as_chunks_mut::<4>().0) {
			*slot = word.to_be_bytes();
		}
		out
	}

	/// Compresses one 64-byte SHA-256 block into `state`.
	fn compress(state: &mut [u32; 8], block: &[u8]) {
		const K: [u32; 64] = [
			0x428a_2f98,
			0x7137_4491,
			0xb5c0_fbcf,
			0xe9b5_dba5,
			0x3956_c25b,
			0x59f1_11f1,
			0x923f_82a4,
			0xab1c_5ed5,
			0xd807_aa98,
			0x1283_5b01,
			0x2431_85be,
			0x550c_7dc3,
			0x72be_5d74,
			0x80de_b1fe,
			0x9bdc_06a7,
			0xc19b_f174,
			0xe49b_69c1,
			0xefbe_4786,
			0x0fc1_9dc6,
			0x240c_a1cc,
			0x2de9_2c6f,
			0x4a74_84aa,
			0x5cb0_a9dc,
			0x76f9_88da,
			0x983e_5152,
			0xa831_c66d,
			0xb003_27c8,
			0xbf59_7fc7,
			0xc6e0_0bf3,
			0xd5a7_9147,
			0x06ca_6351,
			0x1429_2967,
			0x27b7_0a85,
			0x2e1b_2138,
			0x4d2c_6dfc,
			0x5338_0d13,
			0x650a_7354,
			0x766a_0abb,
			0x81c2_c92e,
			0x9272_2c85,
			0xa2bf_e8a1,
			0xa81a_664b,
			0xc24b_8b70,
			0xc76c_51a3,
			0xd192_e819,
			0xd699_0624,
			0xf40e_3585,
			0x106a_a070,
			0x19a4_c116,
			0x1e37_6c08,
			0x2748_774c,
			0x34b0_bcb5,
			0x391c_0cb3,
			0x4ed8_aa4a,
			0x5b9c_ca4f,
			0x682e_6ff3,
			0x748f_82ee,
			0x78a5_636f,
			0x84c8_7814,
			0x8cc7_0208,
			0x90be_fffa,
			0xa450_6ceb,
			0xbef9_a3f7,
			0xc671_78f2,
		];
		let mut w = [0u32; 64];
		for (dst, &src) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
			*dst = u32::from_be_bytes(src);
		}
		for i in 16..64 {
			let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
			let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
			w[i] = w[i - 16]
				.wrapping_add(s0)
				.wrapping_add(w[i - 7])
				.wrapping_add(s1);
		}
		let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
		for (&k, &wi) in K.iter().zip(&w) {
			let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
			let ch = (e & f) ^ ((!e) & g);
			let t1 = h
				.wrapping_add(s1)
				.wrapping_add(ch)
				.wrapping_add(k)
				.wrapping_add(wi);
			let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
			let maj = (a & b) ^ (a & c) ^ (b & c);
			let t2 = s0.wrapping_add(maj);
			h = g;
			g = f;
			f = e;
			e = d.wrapping_add(t1);
			d = c;
			c = b;
			b = a;
			a = t1.wrapping_add(t2);
		}
		state[0] = state[0].wrapping_add(a);
		state[1] = state[1].wrapping_add(b);
		state[2] = state[2].wrapping_add(c);
		state[3] = state[3].wrapping_add(d);
		state[4] = state[4].wrapping_add(e);
		state[5] = state[5].wrapping_add(f);
		state[6] = state[6].wrapping_add(g);
		state[7] = state[7].wrapping_add(h);
	}
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use aiden_encoding::base64::{Engine as _, STANDARD};

	use super::*;

	/// Looks up a row value by label in a [`FactSheet`].
	fn row<'a>(sheet: &'a FactSheet, label: &str) -> Option<&'a str> {
		sheet
			.rows
			.iter()
			.find(|r| r.label == label)
			.map(|r| r.value.as_str())
	}

	/// Wraps `body` in an old-format `OpenPGP` packet header (tags 1..=15).
	fn old_packet(tag: u8, body: &[u8]) -> Vec<u8> {
		let mut out = Vec::new();
		if let Ok(len8) = u8::try_from(body.len()) {
			out.push(0x80 | (tag << 2));
			out.push(len8);
		} else if let Ok(len16) = u16::try_from(body.len()) {
			out.push(0x80 | (tag << 2) | 1);
			out.extend_from_slice(&len16.to_be_bytes());
		} else {
			out.push(0x80 | (tag << 2) | 2);
			out.extend_from_slice(&(body.len() as u32).to_be_bytes());
		}
		out.extend_from_slice(body);
		out
	}

	/// Wraps `body` in a new-format `OpenPGP` packet header (tags 1..=63).
	fn new_packet(tag: u8, body: &[u8]) -> Vec<u8> {
		let mut out = Vec::new();
		out.push(0xc0 | (tag & 0x3f));
		if body.len() < 192 {
			out.push(body.len() as u8);
		} else if body.len() <= 8383 {
			let adj = body.len() - 192;
			out.push(((adj >> 8) + 192) as u8);
			out.push((adj & 0xff) as u8);
		} else {
			out.push(255);
			out.extend_from_slice(&(body.len() as u32).to_be_bytes());
		}
		out.extend_from_slice(body);
		out
	}

	/// Encodes a single `OpenPGP` ASCII-armored block with optional headers and
	/// CRC-24 line.
	fn armor(label: &str, headers: &[(&str, &str)], data: &[u8], with_crc: bool) -> Vec<u8> {
		let mut text = format!("-----BEGIN {label}-----\n");
		for (k, v) in headers {
			let _ = writeln!(text, "{k}: {v}");
		}
		text.push('\n');
		let b64 = STANDARD.encode(data);
		for chunk in b64.as_bytes().chunks(64) {
			text.push_str(std::str::from_utf8(chunk).unwrap_or(""));
			text.push('\n');
		}
		if with_crc {
			let crc = crc24_openpgp(data);
			let crc_bytes = [(crc >> 16) as u8, ((crc >> 8) & 0xff) as u8, (crc & 0xff) as u8];
			let _ = writeln!(text, "={}", STANDARD.encode(crc_bytes));
		}
		let _ = writeln!(text, "-----END {label}-----");
		text.into_bytes()
	}

	/// Appends an MPI to `out`.
	fn push_mpi(out: &mut Vec<u8>, bits: u16, bytes: &[u8]) {
		out.extend_from_slice(&bits.to_be_bytes());
		out.extend_from_slice(bytes);
	}

	/// Builds a synthetic v4 RSA-2048 public-key body.
	fn build_v4_rsa_2048_body(created: u32) -> Vec<u8> {
		let mut body = Vec::new();
		body.push(4); // v4
		body.extend_from_slice(&created.to_be_bytes());
		body.push(1); // RSA
		let mut modulus = vec![0xab; 256];
		modulus[0] = 0xc3; // high bit set -> exact 2048-bit MPI
		push_mpi(&mut body, 2048, &modulus);
		push_mpi(&mut body, 17, &[0x01, 0x00, 0x01]); // e = 65537
		body
	}

	/// Builds a synthetic v4 `EdDSA` Legacy (`Ed25519`) public-key body.
	fn build_v4_ed25519_body(created: u32) -> Vec<u8> {
		let mut body = Vec::new();
		body.push(4); // v4
		body.extend_from_slice(&created.to_be_bytes());
		body.push(22); // EdDSA Legacy
		let oid = [0x2b, 0x06, 0x01, 0x04, 0x01, 0xda, 0x47, 0x0f, 0x01];
		body.push(oid.len() as u8);
		body.extend_from_slice(&oid);
		let mut point = vec![0x40];
		point.extend_from_slice(&[0x55; 32]);
		push_mpi(&mut body, 263, &point);
		body
	}

	/// Builds a synthetic v4 ECDH (`Curve25519`) subkey body.
	fn build_v4_cv25519_body(created: u32) -> Vec<u8> {
		let mut body = Vec::new();
		body.push(4); // v4
		body.extend_from_slice(&created.to_be_bytes());
		body.push(18); // ECDH
		let oid = [0x2b, 0x06, 0x01, 0x04, 0x01, 0x97, 0x55, 0x01, 0x05, 0x01];
		body.push(oid.len() as u8);
		body.extend_from_slice(&oid);
		let mut point = vec![0x40];
		point.extend_from_slice(&[0x33; 32]);
		push_mpi(&mut body, 263, &point);
		body.extend_from_slice(&[3, 1, 8, 7]); // KDF params: SHA-256, AES-128
		body
	}

	/// Encodes a single signature subpacket (short length < 192).
	fn push_subpacket(out: &mut Vec<u8>, sub_type: u8, payload: &[u8]) {
		out.push((payload.len() + 1) as u8);
		out.push(sub_type);
		out.extend_from_slice(payload);
	}

	/// Builds a v4 Signature packet body.
	fn build_v4_sig_body(
		sig_type: u8,
		pub_algo: u8,
		hash_algo: u8,
		hashed: &[u8],
		unhashed: &[u8],
	) -> Vec<u8> {
		let mut body = vec![4, sig_type, pub_algo, hash_algo];
		body.extend_from_slice(&(hashed.len() as u16).to_be_bytes());
		body.extend_from_slice(hashed);
		body.extend_from_slice(&(unhashed.len() as u16).to_be_bytes());
		body.extend_from_slice(unhashed);
		body.extend_from_slice(&[0x12, 0x34]); // left 16 bits of hash
		push_mpi(&mut body, 256, &[0x99; 32]); // dummy signature MPI
		body
	}

	/// Computes expected RFC 4880 v4 SHA-1 fingerprint directly for assertions.
	fn expected_v4_fp(pub_body: &[u8]) -> [u8; 20] {
		let mut h = Sha1::new();
		h.update(&[0x99]);
		h.update(&(pub_body.len() as u16).to_be_bytes());
		h.update(pub_body);
		h.finalize()
	}

	/// Computes expected RFC 9580 v6 SHA-256 fingerprint directly for
	/// assertions.
	fn expected_v6_fp(pub_body: &[u8]) -> [u8; 32] {
		let mut h = Sha256::new();
		h.update(&[0x9b]);
		h.update(&(pub_body.len() as u32).to_be_bytes());
		h.update(pub_body);
		h.finalize()
	}

	#[test]
	fn sha1_and_sha256_match_fips_vectors() {
		let sha1 = |m: &[u8]| {
			let mut h = Sha1::new();
			h.update(m);
			format_hex_upper(&h.finalize())
		};
		assert_eq!(sha1(b""), "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709");
		assert_eq!(sha1(b"abc"), "A9993E364706816ABA3E25717850C26C9CD0D89D");
		assert_eq!(
			sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
			"84983E441C3BD26EBAAE4AA1F95129E5E54670F1"
		);

		// Multi-chunk streaming SHA-1 matches single-shot.
		let mut streaming = Sha1::new();
		for chunk in b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq".chunks(7) {
			streaming.update(chunk);
		}
		assert_eq!(
			format_hex_upper(&streaming.finalize()),
			"84983E441C3BD26EBAAE4AA1F95129E5E54670F1"
		);

		let sha256 = |m: &[u8]| {
			let mut h = Sha256::new();
			h.update(m);
			format_hex_upper(&h.finalize())
		};
		assert_eq!(sha256(b""), "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855");
		assert_eq!(
			sha256(b"abc"),
			"BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
		);
	}

	#[test]
	fn crc24_matches_openpgp_standard_vectors() {
		assert_eq!(crc24_openpgp(b""), 0x00b7_04ce);
		assert_eq!(crc24_openpgp(b"123456789"), 0x0021_cf02);
	}

	#[test]
	fn unix_utc_formats_epoch_and_leap_day() {
		assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00 UTC");
		assert_eq!(format_unix_utc(1_700_000_000), "2023-11-14 22:13:20 UTC");
		assert_eq!(format_unix_utc(1_709_164_800), "2024-02-29 00:00:00 UTC");
	}

	#[test]
	fn v4_rsa_public_key_with_uid_expiration_and_subkey() {
		let created = 1_700_000_000u32; // 2023-11-14 22:13:20 UTC
		let pub_body = build_v4_rsa_2048_body(created);
		let fp = expected_v4_fp(&pub_body);

		// Self-signature with creation time, 365-day expiration, and key flags.
		let mut hashed = Vec::new();
		push_subpacket(&mut hashed, 2, &created.to_be_bytes());
		push_subpacket(&mut hashed, 9, &(365 * 86_400u32).to_be_bytes());
		push_subpacket(&mut hashed, 27, &[0x03]); // Certify + Sign
		let mut unhashed = Vec::new();
		push_subpacket(&mut unhashed, 16, &fp[12..20]);
		let self_sig = build_v4_sig_body(0x13, 1, 8, &hashed, &unhashed);

		// ECDH Curve25519 subkey + binding signature.
		let sub_body = build_v4_cv25519_body(created);
		let mut sub_hashed = Vec::new();
		push_subpacket(&mut sub_hashed, 2, &created.to_be_bytes());
		push_subpacket(&mut sub_hashed, 27, &[0x0c]); // Encrypt
		let sub_sig = build_v4_sig_body(0x18, 1, 8, &sub_hashed, &unhashed);

		let mut stream = Vec::new();
		stream.extend_from_slice(&old_packet(6, &pub_body));
		stream.extend_from_slice(&old_packet(13, b"Alice Example <alice@example.com>"));
		stream.extend_from_slice(&old_packet(2, &self_sig));
		stream.extend_from_slice(&old_packet(14, &sub_body));
		stream.extend_from_slice(&old_packet(2, &sub_sig));

		let sheet = extract(Path::new("alice.pgp"), &stream).expect("valid binary RSA key");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Public Key"));
		assert_eq!(sheet.note, None);
		assert!(!sheet.executable);
		assert_eq!(row(&sheet, "Version"), Some("v4"));
		assert_eq!(row(&sheet, "Algorithm"), Some("RSA (2048 bits)"));
		assert_eq!(row(&sheet, "Fingerprint"), Some(format_fingerprint(&fp).as_str()));
		assert_eq!(row(&sheet, "Key ID"), Some(format_hex_upper(&fp[12..20]).as_str()));
		assert_eq!(row(&sheet, "Created"), Some("2023-11-14 22:13:20 UTC"));
		assert_eq!(row(&sheet, "Expires"), Some("2024-11-13 22:13:20 UTC"));
		assert_eq!(row(&sheet, "Usage"), Some("Certify, Sign"));
		assert_eq!(row(&sheet, "User ID"), Some("Alice Example <alice@example.com>"));
		assert_eq!(row(&sheet, "Subkeys"), Some("1 subkey"));
		assert_eq!(row(&sheet, "Encoding"), Some("Binary"));

		let preview = sheet
			.text_preview
			.as_deref()
			.expect("subkey preview present");
		assert!(preview.contains("Subkeys (1):"));
		assert!(preview.contains("ECDH (Curve25519)"));
		assert!(preview.contains("[Encrypt]"));
	}

	#[test]
	fn v4_ed25519_armored_public_key_and_crc24_verification() {
		let created = 1_709_164_800u32; // 2024-02-29 00:00:00 UTC
		let pub_body = build_v4_ed25519_body(created);
		let fp = expected_v4_fp(&pub_body);

		let mut stream = Vec::new();
		stream.extend_from_slice(&new_packet(6, &pub_body));
		stream.extend_from_slice(&new_packet(13, b"Bob <bob@example.org>"));

		let armored = armor(
			"PGP PUBLIC KEY BLOCK",
			&[("Version", "GnuPG v2"), ("Comment", "Release signing key")],
			&stream,
			true,
		);
		let sheet = extract(Path::new("bob.asc"), &armored).expect("valid armored Ed25519 key");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Public Key"));
		assert_eq!(row(&sheet, "Version"), Some("v4"));
		assert_eq!(row(&sheet, "Algorithm"), Some("EdDSA Legacy (Ed25519)"));
		assert_eq!(row(&sheet, "Fingerprint"), Some(format_fingerprint(&fp).as_str()));
		assert_eq!(row(&sheet, "Key ID"), Some(format_hex_upper(&fp[12..20]).as_str()));
		assert_eq!(row(&sheet, "Created"), Some("2024-02-29 00:00:00 UTC"));
		assert_eq!(row(&sheet, "User ID"), Some("Bob <bob@example.org>"));
		assert_eq!(row(&sheet, "Encoding"), Some("ASCII-armored"));
		assert_eq!(row(&sheet, "CRC-24"), Some("Valid"));
		assert_eq!(row(&sheet, "Comment"), Some("Release signing key"));

		// Corrupt the CRC-24 checksum line and verify clean parsing + mismatch
		// report.
		let mut corrupted = String::from_utf8(armored).expect("ascii armor");
		let crc_pos = corrupted.rfind("\n=").expect("crc line");
		let replacement = if corrupted.as_bytes()[crc_pos + 2] == b'A' {
			"B"
		} else {
			"A"
		};
		corrupted.replace_range(crc_pos + 2..crc_pos + 3, replacement);
		let bad_sheet =
			extract(Path::new("bob.asc"), corrupted.as_bytes()).expect("still parses packets");
		assert_eq!(row(&bad_sheet, "Fingerprint"), Some(format_fingerprint(&fp).as_str()));
		assert!(
			row(&bad_sheet, "CRC-24").is_some_and(|v| v.starts_with("Mismatch")),
			"expected CRC-24 mismatch row"
		);
	}

	#[test]
	fn v6_ed25519_public_key_computes_sha256_fingerprint_and_high_key_id() {
		let created = 1_709_164_800u32;
		let mut body = Vec::new();
		body.push(6); // v6
		body.extend_from_slice(&created.to_be_bytes());
		body.push(27); // Ed25519 (RFC 9580)
		body.extend_from_slice(&32u32.to_be_bytes());
		body.extend_from_slice(&[0x7a; 32]);
		let fp = expected_v6_fp(&body);

		let stream = new_packet(6, &body);
		let sheet = extract(Path::new("v6.gpg"), &stream).expect("valid v6 Ed25519 key");
		assert_eq!(row(&sheet, "Version"), Some("v6"));
		assert_eq!(row(&sheet, "Algorithm"), Some("Ed25519"));
		assert_eq!(row(&sheet, "Fingerprint"), Some(format_fingerprint(&fp).as_str()));
		assert_eq!(row(&sheet, "Key ID"), Some(format_hex_upper(&fp[..8]).as_str()));
	}

	#[test]
	fn secret_key_sets_privacy_note_and_never_leaks_secret_material() {
		let created = 1_700_000_000u32;
		let pub_body = build_v4_ed25519_body(created);
		let fp = expected_v4_fp(&pub_body);

		// Append unencrypted secret key bytes containing distinctive markers.
		let secret_marker_ascii = "SECRET_PRIVATE_SCALAR_DO_NOT_LEAK";
		let secret_marker_hex = "DEADBEEFCAFEBABE";
		let mut sec_body = pub_body;
		sec_body.push(0); // s2k usage = unencrypted
		sec_body.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0xba, 0xbe]);
		sec_body.extend_from_slice(secret_marker_ascii.as_bytes());

		let mut stream = Vec::new();
		stream.extend_from_slice(&old_packet(5, &sec_body));
		stream.extend_from_slice(&old_packet(13, b"Secret Owner <sec@example.com>"));

		let armored = armor("PGP PRIVATE KEY BLOCK", &[], &stream, true);
		let sheet = extract(Path::new("secret.asc"), &armored).expect("valid secret key");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Secret Key"));
		assert_eq!(sheet.note.as_deref(), Some(SECRET_KEY_NOTE));
		assert_eq!(row(&sheet, "Fingerprint"), Some(format_fingerprint(&fp).as_str()));
		assert_eq!(row(&sheet, "Key ID"), Some(format_hex_upper(&fp[12..20]).as_str()));

		// Ensure no secret bytes or marker appear anywhere in the FactSheet.
		let mut dumped = String::new();
		if let Some(k) = &sheet.kind {
			dumped.push_str(k);
		}
		if let Some(n) = &sheet.note {
			dumped.push_str(n);
		}
		for r in &sheet.rows {
			dumped.push_str(&r.label);
			dumped.push_str(&r.value);
		}
		if let Some(p) = &sheet.text_preview {
			dumped.push_str(p);
		}
		assert!(!dumped.contains(secret_marker_ascii));
		assert!(!dumped.to_ascii_uppercase().contains(secret_marker_hex));
	}

	#[test]
	fn detached_signature_packet_extracts_metadata() {
		let created = 1_700_000_000u32;
		let issuer_fp = [0x42u8; 20];
		let issuer_kid = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

		let mut hashed = Vec::new();
		push_subpacket(&mut hashed, 2, &created.to_be_bytes());
		let mut fp_payload = vec![4u8];
		fp_payload.extend_from_slice(&issuer_fp);
		push_subpacket(&mut hashed, 33, &fp_payload);

		let mut unhashed = Vec::new();
		push_subpacket(&mut unhashed, 16, &issuer_kid);

		let sig_body = build_v4_sig_body(0x00, 22, 8, &hashed, &unhashed);
		let armored = armor("PGP SIGNATURE", &[], &new_packet(2, &sig_body), true);

		let sheet = extract(Path::new("release.tar.gz.asc"), &armored).expect("valid signature");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Signature"));
		assert_eq!(row(&sheet, "Version"), Some("v4"));
		assert_eq!(row(&sheet, "Signature Type"), Some("Binary Document"));
		assert_eq!(row(&sheet, "Public-Key Algorithm"), Some("EdDSA Legacy"));
		assert_eq!(row(&sheet, "Hash Algorithm"), Some("SHA-256"));
		assert_eq!(row(&sheet, "Created"), Some("2023-11-14 22:13:20 UTC"));
		assert_eq!(row(&sheet, "Issuer Key ID"), Some("1122334455667788"));
		assert_eq!(row(&sheet, "Issuer Fingerprint"), Some(format_fingerprint(&issuer_fp).as_str()));
		assert_eq!(row(&sheet, "CRC-24"), Some("Valid"));
	}

	#[test]
	fn clearsigned_message_extracts_cleartext_and_signature() {
		let created = 1_709_164_800u32;
		let mut hashed = Vec::new();
		push_subpacket(&mut hashed, 2, &created.to_be_bytes());
		let mut unhashed = Vec::new();
		push_subpacket(&mut unhashed, 16, &[0xaa, 0xbb, 0xcc, 0xdd, 0x01, 0x02, 0x03, 0x04]);
		let sig_body = build_v4_sig_body(0x01, 1, 8, &hashed, &unhashed);
		let sig_armor =
			String::from_utf8(armor("PGP SIGNATURE", &[], &old_packet(2, &sig_body), true))
				.expect("ascii");

		let msg = format!(
			"-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nSHA256SUMS:\n- -dash-escaped \
			 line\n{sig_armor}"
		);

		assert!(sniff_magic(Path::new("InRelease"), msg.as_bytes()));
		let sheet = extract(Path::new("InRelease"), msg.as_bytes()).expect("valid clearsigned");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Clearsigned Message"));
		assert_eq!(row(&sheet, "Signature Type"), Some("Canonical Text Document"));
		assert_eq!(row(&sheet, "Public-Key Algorithm"), Some("RSA"));
		assert_eq!(row(&sheet, "Hash Algorithm"), Some("SHA-256"));
		assert_eq!(row(&sheet, "Issuer Key ID"), Some("AABBCCDD01020304"));
		assert_eq!(row(&sheet, "CRC-24"), Some("Valid"));
		assert_eq!(sheet.text_preview.as_deref(), Some("SHA256SUMS:\n-dash-escaped line"));
	}

	#[test]
	fn encrypted_message_pkesk_and_seipd_v1_with_partial_body() {
		// PKESK v3 (RSA, Key ID 0123456789ABCDEF) + anonymous wildcard PKESK +
		// SEIPD v1 using new-format partial-body length encoding (2-byte chunk +
		// 10-byte final).
		let mut pkesk1 = vec![3];
		pkesk1.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
		pkesk1.push(1); // RSA
		pkesk1.extend_from_slice(&[0x00, 0x08, 0xaa]);

		let mut pkesk2 = vec![3];
		pkesk2.extend_from_slice(&[0u8; 8]); // anonymous
		pkesk2.push(18); // ECDH
		pkesk2.extend_from_slice(&[0x00, 0x08, 0xbb]);

		// Partial-body SEIPD v1 packet: tag 18 -> 0xc0 | 18 = 0xd2.
		// First chunk len = 225 -> 1 << 1 = 2 bytes (`[1, 0xaa]`).
		// Final chunk len = 4 bytes (`[0xbb; 4]`).
		let seipd_partial = [0xd2, 225, 1, 0xaa, 4, 0xbb, 0xbb, 0xbb, 0xbb];

		let mut stream = Vec::new();
		stream.extend_from_slice(&old_packet(1, &pkesk1));
		stream.extend_from_slice(&new_packet(1, &pkesk2));
		stream.extend_from_slice(&seipd_partial);

		let sheet = extract(Path::new("secret.gpg"), &stream).expect("valid encrypted msg");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Encrypted Message"));
		assert_eq!(row(&sheet, "Recipients"), Some("0123456789ABCDEF, Anonymous (wildcard)"));
		assert_eq!(row(&sheet, "Public-Key Algorithm"), Some("RSA, ECDH"));
		assert_eq!(row(&sheet, "Protection"), Some("SEIPD v1 (CFB + MDC)"));
		assert_eq!(row(&sheet, "Encoding"), Some("Binary"));
	}

	#[test]
	fn encrypted_message_skesk_and_seipd_v2_aead() {
		// SKESK v4 (AES-256, Iterated & Salted S2K) + SEIPD v2 (AES-256 / OCB,
		// chunk exp 6 -> 4096 B).
		let skesk_body = [4, 9, 3, 8, 1, 2, 3, 4, 5, 6, 7, 8, 96];
		let mut seipd_v2 = vec![2, 9, 2, 6]; // v2, AES-256, OCB, 2^(6+6)=4096
		seipd_v2.extend_from_slice(&[0xee; 32]); // salt
		seipd_v2.extend_from_slice(&[0xcc; 24]); // ciphertext + tag

		let mut stream = Vec::new();
		stream.extend_from_slice(&new_packet(3, &skesk_body));
		stream.extend_from_slice(&new_packet(18, &seipd_v2));

		let armored = armor("PGP MESSAGE", &[], &stream, false);
		let sheet = extract(Path::new("vault.asc"), &armored).expect("valid SEIPD v2 msg");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Encrypted Message"));
		assert_eq!(row(&sheet, "Cipher"), Some("AES-256"));
		assert_eq!(row(&sheet, "Protection"), Some("SEIPD v2 (AES-256 / OCB), 4096-byte chunks"));
		assert!(row(&sheet, "Symmetric Key").is_some_and(|v| v.contains("SKESK v4")));
		assert_eq!(row(&sheet, "CRC-24"), None);
	}

	#[test]
	fn literal_data_packet_extracts_format_filename_and_date() {
		let mut lit = vec![b'u', 9];
		lit.extend_from_slice(b"notes.txt");
		lit.extend_from_slice(&1_700_000_000u32.to_be_bytes());
		lit.extend_from_slice(b"Hello OpenPGP");

		let stream = new_packet(11, &lit);
		let sheet = extract(Path::new("notes.pgp"), &stream).expect("valid literal packet");
		assert_eq!(sheet.kind.as_deref(), Some("OpenPGP Literal Data"));
		assert_eq!(row(&sheet, "Data Format"), Some("UTF-8 Text (u)"));
		assert_eq!(row(&sheet, "Filename"), Some("notes.txt"));
		assert_eq!(row(&sheet, "Date"), Some("2023-11-14 22:13:20 UTC"));
	}

	#[test]
	fn sniff_magic_matches_armor_and_valid_binary_without_false_positives() {
		let armored =
			b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nAA==\n-----END PGP PUBLIC KEY BLOCK-----\n";
		assert!(sniff_magic(Path::new("key.asc"), armored));
		assert!(sniff_magic(Path::new("README.txt"), armored));
		assert!(!sniff_magic(Path::new("notes.asc"), b"Just plain ASCII text\n"));

		let pub_bin = old_packet(6, &build_v4_ed25519_body(1_700_000_000));
		assert!(sniff_magic(Path::new("key.gpg"), &pub_bin));
		assert!(sniff_magic(Path::new("KEY.PGP"), &pub_bin));
		assert!(!sniff_magic(Path::new("key.bin"), &pub_bin));

		// Random/invalid bytes with `.gpg` extension must not match.
		assert!(!sniff_magic(Path::new("bad.gpg"), b"plain text file"));
		assert!(!sniff_magic(Path::new("bad.gpg"), &[0x80, 0x05, 0x01, 0x02])); // tag 0
		assert!(!sniff_magic(Path::new("bad.gpg"), &[0x98, 0x04, 0x99, 0x00, 0x00, 0x00])); // bad key version
	}

	#[test]
	fn truncated_and_malformed_packets_never_panic() {
		let malformed_cases: &[&[u8]] = &[
			b"",
			&[0x00],
			&[0x80],
			&[0xc0],
			&[0x99, 0x00],
			&[0x99, 0x00, 0x20, 0x04, 0x00],
			&[0xc6, 255, 0xff, 0xff, 0xff, 0xff, 0x04],
			&[0xc6, 254, 0x04],
			&[0xd2, 254, 0x01],
			&[0x98, 0x08, 0x04, 0, 0, 0, 0, 1, 0x08, 0x00],
			&[0x98, 0x07, 0x04, 0, 0, 0, 0, 22, 0xff],
			&[0x88, 0x06, 0x04, 0x00, 0x01, 0x08, 0xff, 0xff],
			b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n!!!\n-----END PGP PUBLIC KEY BLOCK-----\n",
			b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nAAAA\n",
		];
		for case in malformed_cases {
			assert_eq!(extract(Path::new("bad.gpg"), case), None);
			let _ = sniff_magic(Path::new("bad.gpg"), case);
		}

		// Exceeding MAX_PACKETS is capped cleanly without panicking.
		let mut many = Vec::new();
		let uid_pkt = old_packet(13, b"u");
		many.extend_from_slice(&old_packet(6, &build_v4_ed25519_body(1_700_000_000)));
		for _ in 0..(MAX_PACKETS + 64) {
			many.extend_from_slice(&uid_pkt);
		}
		let parsed = parse_packets(&many, true).expect("capped parse succeeds");
		assert_eq!(parsed.len(), MAX_PACKETS);
	}
}
