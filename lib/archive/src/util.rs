//! Shared internal helpers for archive parsers: bounds checks, bounded
//! streaming reads, checksums, timestamps, byte decoders, and PBKDF2.

use std::io::Read;

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

use crate::{Error, Limits};

/// CRC-16/ARC (reflected, polynomial `0xA001`) lookup table used by LZH and
/// ARJ.
const CRC16_TABLE: [u16; 256] = {
	let mut table = [0u16; 256];
	let mut i = 0usize;
	while i < 256 {
		let mut value = i as u16;
		let mut bit = 0;
		while bit < 8 {
			value = if value & 1 != 0 {
				(value >> 1) ^ 0xa001
			} else {
				value >> 1
			};
			bit += 1;
		}
		table[i] = value;
		i += 1;
	}
	table
};

/// Computes CRC-16/ARC over `bytes`, chaining from `seed` (typically `0`).
pub fn crc16_arc(bytes: &[u8], seed: u16) -> u16 {
	let mut value = seed;
	for &byte in bytes {
		value = (value >> 8) ^ CRC16_TABLE[((value ^ u16::from(byte)) & 0xff) as usize];
	}
	value
}

/// Returns [`Error::TooLarge`] if `count` exceeds `limits.max_entries`.
pub fn check_entry_count(count: usize, limits: Limits) -> Result<(), Error> {
	if count > limits.max_entries {
		return Err(Error::TooLarge(aiden_i18n::tr!(
			"error.too_many_entries",
			limit = limits.max_entries.to_string()
		)));
	}
	Ok(())
}

/// Returns [`Error::TooLarge`] if `total` exceeds `limits.max_total_size`.
pub fn check_total_size(total: u64, limits: Limits) -> Result<(), Error> {
	if total > limits.max_total_size {
		return Err(Error::TooLarge(
			aiden_i18n::tr!("error.total_size_exceeds_limit").into_owned(),
		));
	}
	Ok(())
}

/// Returns [`Error::TooLarge`] if `size` exceeds the per-entry or total size
/// limit.
pub fn check_entry_size(size: u64, limits: Limits, name: &str) -> Result<(), Error> {
	let cap = limits.max_entry_size.min(limits.max_total_size);
	if size > cap {
		return Err(if name.is_empty() {
			Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned())
		} else {
			Error::TooLarge(aiden_i18n::tr!("error.entry_exceeds_size_limit", name = name))
		});
	}
	Ok(())
}

/// Computes the maximum allowed uncompressed bytes for `compressed` input bytes
/// under `limits` (`max_entry_size`, `max_total_size`, and `max_ratio`).
pub fn max_output_for(compressed: u64, limits: Limits) -> u64 {
	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let ratio_cap = if limits.max_ratio != 0 && limits.max_ratio != u64::MAX {
		compressed
			.saturating_mul(limits.max_ratio)
			.saturating_add(64)
	} else {
		u64::MAX
	};
	size_cap.min(ratio_cap)
}

/// Returns [`Error::TooLarge`] if `uncompressed` exceeds `limits.max_ratio`
/// relative to `compressed`, or exceeds the entry/total size limits.
pub fn check_ratio_and_size(
	compressed: u64,
	uncompressed: u64,
	limits: Limits,
	name: &str,
) -> Result<(), Error> {
	check_entry_size(uncompressed, limits, name)?;
	if limits.max_ratio != 0 && limits.max_ratio != u64::MAX {
		let ratio_cap = compressed
			.saturating_mul(limits.max_ratio)
			.saturating_add(64);
		if uncompressed > ratio_cap {
			return Err(if name.is_empty() {
				Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned())
			} else {
				Error::TooLarge(aiden_i18n::tr!("error.entry_exceeds_ratio_limit", name = name))
			});
		}
	}
	Ok(())
}

/// Reads all bytes from `reader` into a `Vec<u8>` while strictly enforcing
/// `limits` (`max_entry_size`, `max_total_size`, and `max_ratio` against
/// `compressed_len`) before growing past the cap.
pub fn read_bounded<R: Read>(
	mut reader: R,
	compressed_len: u64,
	limits: Limits,
	name: &str,
	codec_label: &str,
) -> Result<Vec<u8>, Error> {
	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let ratio_cap = if limits.max_ratio != 0 && limits.max_ratio != u64::MAX {
		compressed_len
			.saturating_mul(limits.max_ratio)
			.saturating_add(64)
	} else {
		u64::MAX
	};
	let cap = size_cap.min(ratio_cap);
	let mut out = Vec::new();
	let mut buf = [0u8; 16 * 1024];
	loop {
		let n = reader
			.read(&mut buf)
			.map_err(|err| Error::Malformed(format!("{codec_label}: {err}")))?;
		if n == 0 {
			break;
		}
		let next_len = (out.len() as u64).saturating_add(n as u64);
		if next_len > cap {
			if next_len > size_cap {
				return Err(if name.is_empty() {
					Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned())
				} else {
					Error::TooLarge(aiden_i18n::tr!("error.entry_exceeds_size_limit", name = name))
				});
			}
			return Err(if name.is_empty() {
				Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned())
			} else {
				Error::TooLarge(aiden_i18n::tr!("error.entry_exceeds_ratio_limit", name = name))
			});
		}
		out.extend_from_slice(&buf[..n]);
	}
	Ok(out)
}

/// Converts a civil UTC date/time to Unix seconds using Howard Hinnant's
/// algorithm. Returns `None` if any field is out of range.
pub const fn civil_to_unix(
	year: i64,
	month: i64,
	day: i64,
	hour: i64,
	minute: i64,
	second: i64,
) -> Option<i64> {
	if hour < 0
		|| hour > 23
		|| minute < 0
		|| minute > 59
		|| second < 0
		|| second > 60
		|| month < 1
		|| month > 12
		|| day < 1
		|| day > 31
	{
		return None;
	}
	let sec = if second == 60 { 59 } else { second };
	let y = year - (month <= 2) as i64;
	let era = y.div_euclid(400);
	let yoe = y - era * 400;
	let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146_097 + doe - 719_468;
	Some(days * 86_400 + hour * 3600 + minute * 60 + sec)
}

/// Converts a DOS time/date pair into Unix seconds (UTC).
pub const fn dos_timestamp(time: u16, date: u16) -> Option<i64> {
	if date == 0 {
		return None;
	}
	let second = ((time & 0x1f) as i64) * 2;
	let minute = ((time >> 5) & 0x3f) as i64;
	let hour = ((time >> 11) & 0x1f) as i64;
	let day = (date & 0x1f) as i64;
	let month = ((date >> 5) & 0x0f) as i64;
	let year = ((date >> 9) & 0x7f) as i64 + 1980;
	civil_to_unix(year, month, day, hour, minute, second)
}

/// Converts a packed 32-bit DOS date/time (`(date << 16) | time`) into Unix
/// seconds.
pub const fn dos_datetime_u32(value: u32) -> Option<i64> {
	if value == 0 {
		return None;
	}
	dos_timestamp((value & 0xffff) as u16, (value >> 16) as u16)
}

/// Converts Windows `FILETIME` (100-nanosecond ticks since 1601-01-01) to Unix
/// seconds.
pub const fn windows_filetime_to_unix(ticks: u64) -> Option<i64> {
	const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
	if ticks == 0 {
		return None;
	}
	let secs = ticks / 10_000_000;
	if secs < EPOCH_DIFF_SECS {
		let diff = EPOCH_DIFF_SECS - secs;
		if diff > i64::MAX as u64 {
			return None;
		}
		Some(-(diff as i64))
	} else {
		let diff = secs - EPOCH_DIFF_SECS;
		if diff > i64::MAX as u64 {
			return None;
		}
		Some(diff as i64)
	}
}

/// Derives key material with PBKDF2-HMAC-SHA1 (RFC 2898) into `out`.
pub fn pbkdf2_hmac_sha1(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
	type HmacSha1 = Hmac<Sha1>;
	for (block_index, chunk) in (1u32..).zip(out.chunks_mut(20)) {
		let mut mac = HmacSha1::new_from_slice(password).expect("HMAC accepts any key length");
		mac.update(salt);
		mac.update(&block_index.to_be_bytes());
		let mut u = [0u8; 20];
		u.copy_from_slice(&mac.finalize().into_bytes());
		let mut t = u;
		for _ in 1..iterations {
			let mut mac = HmacSha1::new_from_slice(password).expect("HMAC accepts any key length");
			mac.update(&u);
			u.copy_from_slice(&mac.finalize().into_bytes());
			for (acc, byte) in t.iter_mut().zip(u.iter()) {
				*acc ^= *byte;
			}
		}
		chunk.copy_from_slice(&t[..chunk.len()]);
	}
}

/// Constant-time byte-slice equality check (for MAC / verification tags).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
	if a.len() != b.len() {
		return false;
	}
	let mut diff = 0u8;
	for (&x, &y) in a.iter().zip(b.iter()) {
		diff |= x ^ y;
	}
	diff == 0
}

/// Decodes Latin-1 / ISO-8859-1 bytes to a `String`.
pub fn decode_latin1(bytes: &[u8]) -> String {
	bytes.iter().map(|&b| char::from(b)).collect()
}

/// Decodes UTF-16LE bytes (stripping trailing NUL code units).
pub fn decode_utf16le(bytes: &[u8]) -> Result<String, Error> {
	if !bytes.len().is_multiple_of(2) {
		return Err(Error::Malformed("odd UTF-16LE byte length".into()));
	}
	let mut units: Vec<u16> = bytes
		.as_chunks::<2>()
		.0
		.iter()
		.copied()
		.map(u16::from_le_bytes)
		.collect();
	while units.last() == Some(&0) {
		units.pop();
	}
	Ok(String::from_utf16_lossy(&units))
}

/// Decodes UTF-16BE bytes.
pub fn decode_utf16be(bytes: &[u8]) -> Result<String, Error> {
	if !bytes.len().is_multiple_of(2) {
		return Err(Error::Malformed("odd UTF-16BE byte length".into()));
	}
	let units: Vec<u16> = bytes
		.as_chunks::<2>()
		.0
		.iter()
		.copied()
		.map(u16::from_be_bytes)
		.collect();
	Ok(String::from_utf16_lossy(&units))
}

/// Reads a little-endian `u16` at `at`.
pub fn u16_le(bytes: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Reads a little-endian `u32` at `at`.
pub fn u32_le(bytes: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Reads a little-endian `u64` at `at`.
pub fn u64_le(bytes: &[u8], at: usize) -> Option<u64> {
	Some(u64::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Reads a big-endian `u16` at `at`.
pub fn u16_be(bytes: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Reads a big-endian `u32` at `at`.
pub fn u32_be(bytes: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Reads a big-endian `u64` at `at`.
pub fn u64_be(bytes: &[u8], at: usize) -> Option<u64> {
	Some(u64::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}
