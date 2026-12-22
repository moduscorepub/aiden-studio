//! Single-stream decompression codecs with zip-bomb resource [`Limits`].
//!
//! Covers gzip, bzip2, XZ, Zstandard, LZMA-alone, and Unix compress (`.Z`, LZW
//! 9–16 bit). Every decoder enforces `max_entry_size`, `max_total_size`, and
//! `max_ratio` incrementally while producing output so decompression bombs are
//! rejected before allocating unbounded memory.

use std::io::Read;

use bzip2_rs::decoder::{Decoder as Bzip2Decoder, ReadState, WriteState};
use lzma_rust2::{LzmaReader, XzReader};
use ruzstd::decoding::StreamingDecoder;

use crate::{
	Error, Limits, gzip,
	util::{max_output_for, read_bounded, u32_le},
};

/// Maximum decoder dictionary/model memory in KiB for untrusted XZ/LZMA streams
/// (256 MiB). Actual output is additionally bounded by [`Limits`].
const LZMA_MEM_LIMIT_KB: u32 = 256 * 1024;

/// Magic header for XZ streams.
const XZ_MAGIC: [u8; 6] = [0xfd, b'7', b'z', b'X', b'Z', 0x00];
/// Magic header for Zstandard frames.
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
/// Magic header for Unix `compress` (`.Z`) streams.
const COMPRESS_Z_MAGIC: [u8; 2] = [0x1f, 0x9d];

/// Returns whether `bytes` starts with the gzip magic (`1F 8B`).
pub(crate) fn is_gzip(bytes: &[u8]) -> bool {
	bytes.starts_with(&gzip::MAGIC)
}

/// Returns whether `bytes` starts with a bzip2 stream header (`BZh1`..`BZh9`).
pub(crate) fn is_bzip2(bytes: &[u8]) -> bool {
	bytes.len() >= 4 && &bytes[..3] == b"BZh" && (b'1'..=b'9').contains(&bytes[3])
}

/// Returns whether `bytes` starts with the XZ stream magic (`FD 37 7A 58 5A
/// 00`).
pub(crate) fn is_xz(bytes: &[u8]) -> bool {
	bytes.starts_with(&XZ_MAGIC)
}

/// Returns whether `bytes` starts with a Zstandard frame magic (`28 B5 2F FD`).
pub(crate) fn is_zstd(bytes: &[u8]) -> bool {
	bytes.starts_with(&ZSTD_MAGIC)
}

/// Returns whether `bytes` starts with a valid Unix `compress` (`.Z`) header.
pub(crate) fn is_compress_z(bytes: &[u8]) -> bool {
	if bytes.len() < 3 || !bytes.starts_with(&COMPRESS_Z_MAGIC) {
		return false;
	}
	let flags = bytes[2];
	let max_bits = flags & 0x1f;
	flags & 0x60 == 0 && (9..=16).contains(&max_bits)
}

/// Heuristically detects an LZMA-alone (`.lzma`) header (used by RPM payload
/// auto-detection when no compressor header tag is present).
pub(crate) fn sniff_lzma_alone(bytes: &[u8]) -> bool {
	if bytes.len() < 13 || bytes[0] > 224 {
		return false;
	}
	let Some(dict) = u32_le(bytes, 1) else {
		return false;
	};
	if dict < 4096 {
		return false;
	}
	let pow2 = dict.next_power_of_two();
	dict == pow2 || dict == pow2 - (pow2 >> 2)
}

/// Decompresses a gzip stream under `limits`.
pub fn decompress_gzip(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	if !is_gzip(bytes) {
		return Err(Error::Gzip("the gzip data is corrupt"));
	}
	gzip::inflate_with_limits(bytes, limits).map(std::borrow::Cow::into_owned)
}

/// Decompresses a zlib (RFC 1950) stream under `limits`.
pub fn decompress_zlib(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let cap = max_output_for(bytes.len() as u64, limits);
	let limit = usize::try_from(cap).unwrap_or(usize::MAX);
	match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, limit) {
		Ok(out) => Ok(out),
		Err(err) if err.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput => {
			if cap >= size_cap {
				Err(Error::TooLarge(aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned()))
			} else {
				Err(Error::TooLarge(aiden_i18n::tr!(
					"error.entry_exceeds_ratio_limit",
					name = "zlib"
				)))
			}
		},
		Err(err) => Err(Error::Malformed(format!("zlib: {err:?}"))),
	}
}

/// Decompresses a bzip2 stream under `limits`.
pub fn decompress_bzip2(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	if !is_bzip2(bytes) {
		return Err(Error::Malformed("invalid bzip2 header".into()));
	}
	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let cap = max_output_for(bytes.len() as u64, limits);
	let mut decoder = Bzip2Decoder::new();
	let mut rest = bytes;
	let mut empty_writes = 0u8;
	let mut out = Vec::new();
	let mut buf = [0u8; 16 * 1024];

	loop {
		match decoder
			.read(&mut buf)
			.map_err(|err| Error::Malformed(format!("bzip2: {err}")))?
		{
			ReadState::NeedsWrite(_) => {
				if rest.is_empty() {
					if empty_writes >= 4 {
						return Err(Error::Malformed("truncated bzip2 stream".into()));
					}
					empty_writes += 1;
					decoder
						.write(&[])
						.map_err(|err| Error::Malformed(format!("bzip2: {err}")))?;
				} else {
					empty_writes = 0;
					match decoder
						.write(rest)
						.map_err(|err| Error::Malformed(format!("bzip2: {err}")))?
					{
						WriteState::Written(n) => {
							rest = &rest[n..];
						},
						WriteState::NeedsRead => {},
					}
				}
			},
			ReadState::Read(n) => {
				empty_writes = 0;
				let next_len = (out.len() as u64).saturating_add(n as u64);
				if next_len > cap {
					if next_len > size_cap {
						return Err(Error::TooLarge(
							aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned(),
						));
					}
					return Err(Error::TooLarge(aiden_i18n::tr!(
						"error.entry_exceeds_ratio_limit",
						name = "bzip2"
					)));
				}
				out.extend_from_slice(&buf[..n]);
			},
			ReadState::Eof => break,
		}
	}
	Ok(out)
}

/// Decompresses an XZ stream (including concatenated streams) under `limits`.
pub fn decompress_xz(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	if !is_xz(bytes) {
		return Err(Error::Malformed("invalid XZ header".into()));
	}
	let reader = XzReader::new_mem_limit(bytes, true, LZMA_MEM_LIMIT_KB);
	read_bounded(reader, bytes.len() as u64, limits, "", "XZ")
}

/// Decompresses a Zstandard stream (including concatenated and skippable
/// frames) under `limits`.
pub fn decompress_zstd(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	if bytes.len() < 4 {
		return Err(Error::Malformed("truncated Zstd stream".into()));
	}
	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let cap = max_output_for(bytes.len() as u64, limits);
	let mut out = Vec::new();
	let mut rest = bytes;
	let mut decoded_any = false;
	let mut buf = [0u8; 16 * 1024];

	while !rest.is_empty() {
		let Some(magic) = u32_le(rest, 0) else {
			return Err(Error::Malformed("truncated Zstd frame header".into()));
		};
		// Skippable frame: 0x184D2A50..=0x184D2A5F
		if (0x184d_2a50..=0x184d_2a5f).contains(&magic) {
			let Some(skip_len) = u32_le(rest, 4) else {
				return Err(Error::Malformed("truncated Zstd skippable frame".into()));
			};
			let total_skip = 8usize
				.checked_add(skip_len as usize)
				.ok_or_else(|| Error::Malformed("invalid Zstd skippable frame length".into()))?;
			if total_skip > rest.len() {
				return Err(Error::Malformed("truncated Zstd skippable frame".into()));
			}
			rest = &rest[total_skip..];
			continue;
		}
		if magic != 0xfd2f_b528 {
			return Err(Error::Malformed("invalid Zstd frame magic".into()));
		}
		let mut decoder =
			StreamingDecoder::new(rest).map_err(|err| Error::Malformed(format!("Zstd: {err}")))?;
		loop {
			let n = decoder
				.read(&mut buf)
				.map_err(|err| Error::Malformed(format!("Zstd: {err}")))?;
			if n == 0 {
				break;
			}
			let next_len = (out.len() as u64).saturating_add(n as u64);
			if next_len > cap {
				if next_len > size_cap {
					return Err(Error::TooLarge(
						aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned(),
					));
				}
				return Err(Error::TooLarge(aiden_i18n::tr!(
					"error.entry_exceeds_ratio_limit",
					name = "zstd"
				)));
			}
			out.extend_from_slice(&buf[..n]);
		}
		rest = decoder.into_inner();
		decoded_any = true;
	}

	if !decoded_any {
		return Err(Error::Malformed("empty Zstd stream".into()));
	}
	Ok(out)
}

/// Decompresses an LZMA-alone (`.lzma`) stream under `limits`.
pub fn decompress_lzma(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	if bytes.len() < 13 {
		return Err(Error::Malformed("truncated LZMA header".into()));
	}
	let reader = LzmaReader::new_mem_limit(bytes, LZMA_MEM_LIMIT_KB, None)
		.map_err(|err| Error::Malformed(format!("LZMA: {err}")))?;
	read_bounded(reader, bytes.len() as u64, limits, "", "LZMA")
}

/// Decompresses a Unix `compress` (`.Z`, LZW 9–16 bit) stream under `limits`.
pub fn decompress_compress_z(bytes: &[u8], limits: Limits) -> Result<Vec<u8>, Error> {
	const CLEAR_CODE: usize = 256;
	const FIRST_BLOCK_CODE: usize = 257;
	const MIN_BITS: usize = 9;
	const MAX_BITS: usize = 16;

	if bytes.len() < 3 {
		return Err(Error::Malformed("truncated compress (.Z) header".into()));
	}
	if !bytes.starts_with(&COMPRESS_Z_MAGIC) {
		return Err(Error::Malformed("invalid compress (.Z) header".into()));
	}
	let flags = bytes[2];
	if flags & 0x60 != 0 {
		return Err(Error::Malformed("unsupported compress (.Z) flags".into()));
	}
	let max_bits = usize::from(flags & 0x1f);
	if !(MIN_BITS..=MAX_BITS).contains(&max_bits) {
		return Err(Error::Malformed(format!("invalid compress (.Z) max code width {max_bits}")));
	}
	let block_mode = flags & 0x80 != 0;
	let dict_limit = 1usize << max_bits;
	let mut parents = vec![0u16; dict_limit];
	let mut suffixes = vec![0u8; dict_limit];
	let mut stack = vec![0u8; dict_limit];

	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let cap = max_output_for(bytes.len() as u64, limits);
	let mut out = Vec::new();
	let mut reader = LsbCodeReader::new(&bytes[3..]);

	let mut width = MIN_BITS;
	let mut dict_head = if block_mode { FIRST_BLOCK_CODE } else { 256 };
	let mut needs_prev_suffix = false;

	loop {
		let Some(code) = reader.read(width) else {
			reader.assert_final_padding()?;
			return Ok(out);
		};
		if code >= dict_head {
			return Err(Error::Malformed(format!("corrupt compress (.Z) dictionary code {code}")));
		}
		if block_mode && code == CLEAR_CODE {
			reader.align_code_group(width)?;
			width = MIN_BITS;
			dict_head = FIRST_BLOCK_CODE;
			needs_prev_suffix = false;
			continue;
		}

		let mut current = code;
		let mut stack_len = 0usize;
		while current >= 256 {
			if current >= dict_head || stack_len >= stack.len() - 1 {
				return Err(Error::Malformed("corrupt compress (.Z) dictionary chain".into()));
			}
			stack[stack_len] = suffixes[current];
			stack_len += 1;
			current = usize::from(parents[current]);
		}
		stack[stack_len] = current as u8;
		stack_len += 1;

		if needs_prev_suffix {
			suffixes[dict_head - 1] = current as u8;
			if code == dict_head - 1 {
				stack[0] = current as u8;
			}
		}

		let next_len = (out.len() as u64).saturating_add(stack_len as u64);
		if next_len > cap {
			if next_len > size_cap {
				return Err(Error::TooLarge(
					aiden_i18n::tr!("error.it_exceeds_the_size_limit").into_owned(),
				));
			}
			return Err(Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_ratio_limit",
				name = "compress (.Z)"
			)));
		}
		for i in (0..stack_len).rev() {
			out.push(stack[i]);
		}

		if dict_head < dict_limit {
			needs_prev_suffix = true;
			parents[dict_head] = code as u16;
			dict_head += 1;
			if dict_head > (1usize << width) && width < max_bits {
				reader.align_code_group(width)?;
				width += 1;
			}
		} else {
			needs_prev_suffix = false;
		}
	}
}

/// LSB-first variable-width code reader for Unix `compress` (`.Z`).
struct LsbCodeReader<'a> {
	bytes:       &'a [u8],
	bit_pos:     usize,
	group_start: usize,
}

impl<'a> LsbCodeReader<'a> {
	const fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, bit_pos: 0, group_start: 0 }
	}

	const fn total_bits(&self) -> usize {
		self.bytes.len().saturating_mul(8)
	}

	fn read(&mut self, width: usize) -> Option<usize> {
		if self.total_bits().saturating_sub(self.bit_pos) < width {
			return None;
		}
		let mut value = 0usize;
		for bit in 0..width {
			let pos = self.bit_pos + bit;
			let b = usize::from((self.bytes[pos >> 3] >> (pos & 7)) & 1);
			value |= b << bit;
		}
		self.bit_pos += width;
		Some(value)
	}

	fn align_code_group(&mut self, width: usize) -> Result<(), Error> {
		let group_bits = width * 8;
		let delta = self.bit_pos - self.group_start;
		let aligned = self.group_start + delta.div_ceil(group_bits) * group_bits;
		if aligned > self.total_bits() {
			return Err(Error::Malformed("truncated compress (.Z) code group".into()));
		}
		self.bit_pos = aligned;
		self.group_start = aligned;
		Ok(())
	}

	fn assert_final_padding(&self) -> Result<(), Error> {
		let end = self.total_bits();
		for pos in self.bit_pos..end {
			if (self.bytes[pos >> 3] >> (pos & 7)) & 1 != 0 {
				return Err(Error::Malformed("non-zero compress (.Z) padding".into()));
			}
		}
		Ok(())
	}
}
