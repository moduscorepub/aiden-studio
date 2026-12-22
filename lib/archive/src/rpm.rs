//! RPM package reader: parses the 96-byte lead, signature header, and main
//! header, decompresses the payload (gzip, bzip2, XZ, Zstd, LZMA, or plain),
//! and exposes the contained CPIO entries under resource [`Limits`].

use std::borrow::Cow;

use crate::{
	Entry, Error, Limits, codecs,
	cpio::{self, CpioArchive},
	util::{check_entry_count, u16_be, u32_be},
};

const LEAD_SIZE: usize = 96;
const HEADER_INTRO_SIZE: usize = 16;
const INDEX_ENTRY_SIZE: usize = 16;
const HEADER_MAGIC: u32 = 0x8ead_e801;
const SIGNATURE_TYPE_HEADER: u16 = 5;

const TAG_PAYLOAD_FORMAT: u32 = 1124;
const TAG_PAYLOAD_COMPRESSOR: u32 = 1125;
const TYPE_STRING: u32 = 6;

/// Returns whether `bytes` begins with the 4-byte RPM lead magic (`ED AB EE
/// DB`).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(&[0xed, 0xab, 0xee, 0xdb])
}

/// Opens an RPM package, decompresses its payload under `limits`, and returns
/// the inner [`CpioArchive`] and its entries.
pub fn open(bytes: &[u8], limits: Limits) -> Result<(CpioArchive<'static>, Vec<Entry>), Error> {
	if !sniff(bytes) || bytes.len() < LEAD_SIZE + HEADER_INTRO_SIZE {
		return Err(Error::Malformed("truncated or invalid RPM lead".into()));
	}
	let major = bytes[4];
	let pkg_type = u16_be(bytes, 6).unwrap_or(0);
	if major < 3 || pkg_type > 1 {
		return Err(Error::Unsupported("unsupported RPM lead version or type".into()));
	}
	let sig_type = u16_be(bytes, 78).unwrap_or(0);
	if sig_type != SIGNATURE_TYPE_HEADER {
		return Err(Error::Unsupported(format!("RPM signature type {sig_type}")));
	}

	let sig_intro = parse_header_intro(bytes, LEAD_SIZE, limits)?;
	let sig_end = LEAD_SIZE
		.checked_add(sig_intro.total_size)
		.ok_or_else(truncated)?;
	let main_offset = align8(sig_end)?;
	if main_offset + HEADER_INTRO_SIZE > bytes.len() {
		return Err(truncated());
	}

	let main_intro = parse_header_intro(bytes, main_offset, limits)?;
	let main_body_start = main_offset + HEADER_INTRO_SIZE;
	let payload_offset = main_offset
		.checked_add(main_intro.total_size)
		.ok_or_else(truncated)?;
	if payload_offset > bytes.len() {
		return Err(truncated());
	}

	let main_body = &bytes[main_body_start..payload_offset];
	let (payload_format, payload_compressor) = parse_main_tags(main_body, &main_intro)?;
	if let Some(fmt) = payload_format.as_deref()
		&& !fmt.eq_ignore_ascii_case("cpio")
	{
		return Err(Error::Unsupported(format!("RPM payload format '{fmt}'")));
	}

	let payload = &bytes[payload_offset..];
	let decompressed = decompress_payload(payload, payload_compressor.as_deref(), limits)?;
	CpioArchive::open(Cow::Owned(decompressed), limits)
}

struct HeaderIntro {
	index_count: usize,
	data_size:   usize,
	total_size:  usize,
}

fn parse_header_intro(bytes: &[u8], offset: usize, limits: Limits) -> Result<HeaderIntro, Error> {
	if offset + HEADER_INTRO_SIZE > bytes.len() {
		return Err(truncated());
	}
	if u32_be(bytes, offset) != Some(HEADER_MAGIC) {
		return Err(Error::Malformed("corrupt RPM header magic".into()));
	}
	if bytes[offset + 4..offset + 8] != [0, 0, 0, 0] {
		return Err(Error::Malformed("corrupt RPM header reserved bytes".into()));
	}
	let index_count = u32_be(bytes, offset + 8).unwrap_or(0) as usize;
	let data_size = u32_be(bytes, offset + 12).unwrap_or(0) as usize;
	check_entry_count(index_count, limits)?;
	let index_size = index_count
		.checked_mul(INDEX_ENTRY_SIZE)
		.ok_or_else(truncated)?;
	let total_size = HEADER_INTRO_SIZE
		.checked_add(index_size)
		.and_then(|v| v.checked_add(data_size))
		.ok_or_else(truncated)?;
	if offset
		.checked_add(total_size)
		.is_none_or(|end| end > bytes.len())
	{
		return Err(truncated());
	}
	Ok(HeaderIntro { index_count, data_size, total_size })
}

fn parse_main_tags(
	body: &[u8],
	intro: &HeaderIntro,
) -> Result<(Option<String>, Option<String>), Error> {
	let index_size = intro.index_count * INDEX_ENTRY_SIZE;
	let data_section = &body[index_size..index_size + intro.data_size];
	let mut payload_format = None;
	let mut payload_compressor = None;

	for i in 0..intro.index_count {
		let base = i * INDEX_ENTRY_SIZE;
		let tag = u32_be(body, base).unwrap_or(0);
		let kind = u32_be(body, base + 4).unwrap_or(0);
		let off = u32_be(body, base + 8).unwrap_or(0) as usize;
		let count = u32_be(body, base + 12).unwrap_or(0);
		if tag != TAG_PAYLOAD_FORMAT && tag != TAG_PAYLOAD_COMPRESSOR {
			continue;
		}
		if kind != TYPE_STRING || count != 1 || off >= data_section.len() {
			return Err(Error::Malformed("corrupt RPM header tag".into()));
		}
		let slice = &data_section[off..];
		let nul = slice
			.iter()
			.position(|&b| b == 0)
			.ok_or_else(|| Error::Malformed("unterminated RPM header string".into()))?;
		let val = std::str::from_utf8(&slice[..nul])
			.map_err(|_| Error::Malformed("non-UTF-8 RPM header string".into()))?
			.to_owned();
		if tag == TAG_PAYLOAD_FORMAT {
			payload_format = Some(val);
		} else {
			payload_compressor = Some(val);
		}
	}
	Ok((payload_format, payload_compressor))
}

fn decompress_payload(
	payload: &[u8],
	compressor: Option<&str>,
	limits: Limits,
) -> Result<Vec<u8>, Error> {
	let detected = compressor.map(|s| s.trim().to_ascii_lowercase());
	let method = match detected.as_deref() {
		Some("gzip" | "gz") => "gzip",
		Some("bzip2" | "bzip") => "bzip2",
		Some("xz") => "xz",
		Some("zstd" | "zstdio") => "zstd",
		Some("lzma") => "lzma",
		Some("none") => "none",
		_ => {
			if codecs::is_gzip(payload) {
				"gzip"
			} else if codecs::is_bzip2(payload) {
				"bzip2"
			} else if codecs::is_xz(payload) {
				"xz"
			} else if codecs::is_zstd(payload) {
				"zstd"
			} else if codecs::sniff_lzma_alone(payload) {
				"lzma"
			} else if cpio::sniff(payload) {
				"none"
			} else {
				return Err(Error::Unsupported(format!(
					"RPM payload compressor '{}'",
					compressor.unwrap_or("unknown")
				)));
			}
		},
	};

	match method {
		"gzip" => codecs::decompress_gzip(payload, limits),
		"bzip2" => codecs::decompress_bzip2(payload, limits),
		"xz" => codecs::decompress_xz(payload, limits),
		"zstd" => codecs::decompress_zstd(payload, limits),
		"lzma" => codecs::decompress_lzma(payload, limits),
		"none" => {
			if payload.len() as u64 > limits.max_total_size {
				return Err(Error::TooLarge(
					aiden_i18n::tr!("error.total_size_exceeds_limit").into_owned(),
				));
			}
			Ok(payload.to_vec())
		},
		_ => Err(Error::Unsupported(format!("RPM payload compressor '{method}'"))),
	}
}

fn align8(value: usize) -> Result<usize, Error> {
	let rem = value & 7;
	if rem == 0 {
		Ok(value)
	} else {
		value.checked_add(8 - rem).ok_or_else(truncated)
	}
}

fn truncated() -> Error {
	Error::Malformed("truncated RPM package".into())
}
