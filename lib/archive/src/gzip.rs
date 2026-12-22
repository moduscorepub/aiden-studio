//! RFC 1952 gzip decompression and IEEE CRC-32.
//!
//! [`inflate`] unwraps gzip-compressed files (concatenated members supported),
//! passing non-gzip bytes through borrowed. [`inflate_with_limits`] enforces
//! [`Limits`] before allocating past the configured bounds.

use std::borrow::Cow;

use miniz_oxide::inflate::{
	TINFLStatus,
	core::{DecompressorOxide, decompress, inflate_flags},
};

use crate::{Error, Limits, normalize_path};

/// Most bytes [`inflate`] produces: a stream inflating past it is refused (a
/// decompression bomb would exhaust memory long before it parsed).
pub const MAX_INFLATED: usize = 1 << 30;

/// The gzip signature (ID1, ID2).
pub(crate) const MAGIC: [u8; 2] = [0x1f, 0x8b];
/// Header flag: two bytes of header CRC follow the optional fields.
const FHCRC: u8 = 2;
/// Header flag: a length-prefixed extra field follows.
const FEXTRA: u8 = 4;
/// Header flag: a NUL-terminated original file name follows.
const FNAME: u8 = 8;
/// Header flag: a NUL-terminated comment follows.
const FCOMMENT: u8 = 16;
/// Header flags RFC 1952 reserves: set, the member is not one we can read.
const RESERVED: u8 = 0xe0;

/// Why gzip data cannot be read: it is damaged.
const CORRUPT: &str = "the gzip data is corrupt";
/// Why gzip data cannot be read: it stops mid-member.
const EARLY: &str = "the gzip data ends early";
/// Why gzip data is not read: it inflates too far.
const TOO_BIG: &str = "it inflates past 1 GiB";

/// Metadata extracted from a gzip member's header and trailer without
/// decompressing its payload.
pub(crate) struct HeaderInfo {
	/// Normalized original file name from `FNAME`, when present and non-empty.
	pub name:     Option<String>,
	/// Modification time from the header (`MTIME`) as Unix seconds, when
	/// non-zero.
	pub modified: Option<i64>,
	/// Uncompressed size modulo `2^32` from the trailing `ISIZE` field.
	pub size:     u64,
}

/// Translates gzip diagnostics without changing public error payloads.
pub fn detail(why: &str) -> Cow<'_, str> {
	match why {
		CORRUPT => aiden_i18n::tr!("error.the_gzip_data_is_corrupt"),
		EARLY => aiden_i18n::tr!("error.the_gzip_data_ends_early"),
		TOO_BIG => aiden_i18n::tr!("error.it_inflates_past_1_gib"),
		_ => Cow::Borrowed(why),
	}
}

/// The bytes of a gzip file decompressed (every member, concatenated), or
/// `bytes` borrowed as they are when they do not start with the gzip
/// signature.
///
/// Errors with [`Error::Gzip`] when the gzip data is corrupt, ends early,
/// fails its checksum, or inflates past [`MAX_INFLATED`]. Bytes after the
/// last member that do not start another one are ignored (padding).
pub fn inflate(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
	inflate_within(bytes, MAX_INFLATED)
}

/// [`inflate`] producing at most `limit` bytes.
pub fn inflate_within(bytes: &[u8], limit: usize) -> Result<Cow<'_, [u8]>, Error> {
	if !bytes.starts_with(&MAGIC) {
		return Ok(Cow::Borrowed(bytes));
	}
	let _span = tracing::debug_span!("archive_gzip_inflate", bytes = bytes.len()).entered();
	let mut out = Vec::new();
	let mut rest = bytes;
	loop {
		let body = header(rest)?;
		let start = out.len();
		let used = member(body, &mut out, limit)?;
		let trailer = body.get(used..used + 8).ok_or(Error::Gzip(EARLY))?;
		let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
		let size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
		let inflated = &out[start..];
		// ISIZE is the length modulo 2^32.
		if crc32(inflated) != crc || inflated.len() as u32 != size {
			return Err(Error::Gzip(CORRUPT));
		}
		rest = &body[used + 8..];
		if !rest.starts_with(&MAGIC) {
			break;
		}
	}
	tracing::debug!(bytes = bytes.len(), inflated = out.len(), "gzip stream inflated");
	Ok(Cow::Owned(out))
}

/// Decompresses gzip `bytes` while enforcing `limits` (`max_entry_size`,
/// `max_total_size`, and `max_ratio`).
///
/// Passes non-gzip `bytes` through borrowed (still checking `max_entry_size`
/// and `max_total_size`). Errors with [`Error::TooLarge`] when any size or
/// ratio bound is exceeded, and [`Error::Gzip`] when the stream is corrupt or
/// truncated.
pub fn inflate_with_limits(bytes: &[u8], limits: Limits) -> Result<Cow<'_, [u8]>, Error> {
	let max_size = limits.max_entry_size.min(limits.max_total_size);
	if !bytes.starts_with(&MAGIC) {
		if bytes.len() as u64 > max_size {
			return Err(Error::TooLarge(
				aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned(),
			));
		}
		return Ok(Cow::Borrowed(bytes));
	}
	let ratio_cap = if limits.max_ratio != 0 && limits.max_ratio != u64::MAX {
		(bytes.len() as u64)
			.saturating_mul(limits.max_ratio)
			.saturating_add(64)
	} else {
		u64::MAX
	};
	let limit_u64 = max_size.min(ratio_cap);
	let limit = usize::try_from(limit_u64).unwrap_or(usize::MAX);
	inflate_within(bytes, limit).map_err(|err| match err {
		Error::Gzip(TOO_BIG) => {
			Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned())
		},
		other => other,
	})
}

/// Validates the gzip header at the start of `bytes` and reads its metadata
/// (optional original filename, modification time, and trailing `ISIZE`).
pub(crate) fn header_info(bytes: &[u8]) -> Result<HeaderInfo, Error> {
	if !bytes.starts_with(&MAGIC) {
		return Err(Error::Gzip(CORRUPT));
	}
	let fixed = bytes.get(..10).ok_or(Error::Gzip(EARLY))?;
	if fixed[2] != 8 || fixed[3] & RESERVED != 0 {
		return Err(Error::Gzip(CORRUPT));
	}
	let mtime = u32::from_le_bytes([fixed[4], fixed[5], fixed[6], fixed[7]]);
	let modified = (mtime != 0).then_some(i64::from(mtime));
	let flags = fixed[3];
	let mut at = 10;
	if flags & FEXTRA != 0 {
		let len = bytes
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.ok_or(Error::Gzip(EARLY))?;
		at += 2 + usize::from(u16::from_le_bytes(*len));
	}
	let mut name = None;
	if flags & FNAME != 0 {
		let text = bytes.get(at..).ok_or(Error::Gzip(EARLY))?;
		let nul = text
			.iter()
			.position(|&b| b == 0)
			.ok_or(Error::Gzip(EARLY))?;
		let raw = &text[..nul];
		let decoded = match std::str::from_utf8(raw) {
			Ok(s) => Cow::Borrowed(s),
			// RFC 1952 specifies ISO 8859-1 for FNAME.
			Err(_) => Cow::Owned(raw.iter().map(|&b| char::from(b)).collect()),
		};
		let normalized = normalize_path(&decoded);
		if !normalized.is_empty() {
			name = Some(normalized);
		}
		at += nul + 1;
	}
	if flags & FCOMMENT != 0 {
		let text = bytes.get(at..).ok_or(Error::Gzip(EARLY))?;
		let nul = text
			.iter()
			.position(|&b| b == 0)
			.ok_or(Error::Gzip(EARLY))?;
		at += nul + 1;
	}
	if flags & FHCRC != 0 {
		at += 2;
	}
	// At least the 8-byte trailer must remain after the header.
	if at.checked_add(8).is_none_or(|end| end > bytes.len()) {
		return Err(Error::Gzip(EARLY));
	}
	let tail = &bytes[bytes.len() - 4..];
	let size = u64::from(u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]));
	Ok(HeaderInfo { name, modified, size })
}

/// The deflate data after the member header at the start of `bytes`.
fn header(bytes: &[u8]) -> Result<&[u8], Error> {
	let fixed = bytes.get(..10).ok_or(Error::Gzip(EARLY))?;
	// CM 8 (deflate) is the only method RFC 1952 defines.
	if fixed[2] != 8 || fixed[3] & RESERVED != 0 {
		return Err(Error::Gzip(CORRUPT));
	}
	let flags = fixed[3];
	let mut at = 10;
	if flags & FEXTRA != 0 {
		let len = bytes
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.ok_or(Error::Gzip(EARLY))?;
		at += 2 + usize::from(u16::from_le_bytes(*len));
	}
	for field in [FNAME, FCOMMENT] {
		if flags & field != 0 {
			let text = bytes.get(at..).ok_or(Error::Gzip(EARLY))?;
			let nul = text
				.iter()
				.position(|&b| b == 0)
				.ok_or(Error::Gzip(EARLY))?;
			at += nul + 1;
		}
	}
	if flags & FHCRC != 0 {
		at += 2;
	}
	bytes.get(at..).ok_or(Error::Gzip(EARLY))
}

/// Inflates the raw deflate stream at the start of `input`, appending to
/// `out` without letting it grow past `limit` bytes; returns how many input
/// bytes the stream took.
fn member(input: &[u8], out: &mut Vec<u8>, limit: usize) -> Result<usize, Error> {
	let mut state = Box::<DecompressorOxide>::default();
	let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
	let mut pos = out.len();
	let first = pos
		.saturating_add(input.len().saturating_mul(4).max(4096))
		.min(limit);
	if first <= pos {
		return Err(Error::Gzip(TOO_BIG));
	}
	out.resize(first, 0);
	let mut used = 0;
	loop {
		let (status, read, wrote) = decompress(&mut state, &input[used..], out, pos, flags);
		used += read;
		pos += wrote;
		match status {
			TINFLStatus::Done => {
				out.truncate(pos);
				return Ok(used);
			},
			TINFLStatus::HasMoreOutput => {
				if out.len() >= limit {
					return Err(Error::Gzip(TOO_BIG));
				}
				let len = out.len().saturating_mul(2).min(limit);
				out.resize(len, 0);
			},
			TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress => {
				return Err(Error::Gzip(EARLY));
			},
			_ => return Err(Error::Gzip(CORRUPT)),
		}
	}
}

/// The CRC-32 (IEEE, reflected) lookup table gzip's checksum uses.
const CRC_TABLE: [u32; 256] = {
	let mut table = [0; 256];
	let mut n = 0;
	while n < 256 {
		let mut c = n as u32;
		let mut k = 0;
		while k < 8 {
			c = if c & 1 == 0 {
				c >> 1
			} else {
				0xedb8_8320 ^ (c >> 1)
			};
			k += 1;
		}
		table[n] = c;
		n += 1;
	}
	table
};

/// The CRC-32 of `bytes`, as a gzip trailer (and a ZIP entry) stores it.
pub fn crc32(bytes: &[u8]) -> u32 {
	!bytes
		.iter()
		.fold(!0, |c: u32, &b| CRC_TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8))
}

/// Updates an un-inverted CRC-32 state with a single byte (used by
/// `ZipCrypto`).
pub(crate) const fn crc32_byte(crc: u32, byte: u8) -> u32 {
	CRC_TABLE[((crc ^ byte as u32) & 0xff) as usize] ^ (crc >> 8)
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	/// `data` as a gzip member: header with optional `name`, deflate stream,
	/// and trailer.
	pub fn pack(data: &[u8], name: Option<&[u8]>) -> Vec<u8> {
		let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
		if let Some(name) = name {
			out[3] |= FNAME;
			out.extend_from_slice(name);
			out.push(0);
		}
		out.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
		out.extend(crc32(data).to_le_bytes());
		out.extend((data.len() as u32).to_le_bytes());
		out
	}

	#[test]
	fn a_member_with_a_file_name_inflates_to_its_data() {
		let wrl = b"#VRML V2.0 utf8\nShape { geometry Box {} }\n".repeat(50);
		let packed = pack(&wrl, Some(b"scene.wrl"));
		assert!(packed.len() < wrl.len());
		let out = inflate(&packed).expect("inflates");
		assert!(matches!(out, Cow::Owned(_)));
		assert_eq!(&*out, &wrl[..]);
	}

	#[test]
	fn concatenated_members_join_and_padding_after_them_is_ignored() {
		let mut packed = pack(b"ply\nformat ascii 1.0\n", None);
		packed.extend(pack(b"end_header\n", Some(b"b")));
		packed.extend([0; 16]);
		assert_eq!(&*inflate(&packed).expect("inflates"), b"ply\nformat ascii 1.0\nend_header\n");
	}

	#[test]
	fn other_bytes_pass_through_borrowed() {
		let obj = b"v 0 0 0\n";
		assert!(matches!(inflate(obj), Ok(Cow::Borrowed(b)) if b == obj));
		assert!(matches!(inflate(b""), Ok(Cow::Borrowed(b)) if b.is_empty()));
		assert!(matches!(inflate(b"\x1f"), Ok(Cow::Borrowed(_))));
	}

	#[test]
	fn corrupt_and_truncated_members_are_errors() {
		let data = b"#VRML V2.0 utf8\nGroup {}\n".repeat(20);
		let packed = pack(&data, Some(b"x.wrl"));
		let gzip_err = |bytes: &[u8]| match inflate(bytes) {
			Err(Error::Gzip(why)) => why,
			other => panic!("expected a gzip error, got {other:?}"),
		};
		assert_eq!(gzip_err(&packed[..packed.len() - 3]), EARLY, "trailer cut");
		assert_eq!(gzip_err(&packed[..30]), EARLY, "deflate cut");
		assert_eq!(gzip_err(&packed[..14]), EARLY, "name unterminated");
		let mut flipped = packed.clone();
		let last = flipped.len() - 5;
		flipped[last] ^= 0xff;
		assert_eq!(gzip_err(&flipped), CORRUPT, "checksum");
		let mut method = packed.clone();
		method[2] = 7;
		assert_eq!(gzip_err(&method), CORRUPT, "not deflate");
		let mut garbage = packed[..20].to_vec();
		garbage.extend([0xff; 40]);
		assert!(inflate(&garbage).is_err());
	}

	#[test]
	fn output_past_the_limit_is_refused() {
		let zeros = vec![0; 1 << 20];
		let packed = pack(&zeros, None);
		assert!(packed.len() < 4096, "a bomb: {} bytes", packed.len());
		assert!(matches!(inflate_within(&packed, 1 << 16), Err(Error::Gzip(TOO_BIG))));
		assert_eq!(
			inflate_within(&packed, 1 << 20)
				.expect("fits exactly")
				.len(),
			1 << 20
		);
	}

	#[test]
	fn limits_enforce_entry_size_and_ratio() {
		let zeros = vec![0; 1 << 18];
		let packed = pack(&zeros, Some(b"zeros.bin"));
		let size_limited = Limits { max_entry_size: 1 << 16, ..Limits::DEFAULT };
		assert!(matches!(inflate_with_limits(&packed, size_limited), Err(Error::TooLarge(_))));
		let ratio_limited = Limits { max_ratio: 10, ..Limits::DEFAULT };
		assert!(matches!(inflate_with_limits(&packed, ratio_limited), Err(Error::TooLarge(_))));
		let ok = inflate_with_limits(&packed, Limits::DEFAULT).expect("within default limits");
		assert_eq!(ok.len(), zeros.len());
	}
}
