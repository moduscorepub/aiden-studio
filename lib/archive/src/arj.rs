//! ARJ archive reader supporting CRC-32 framed main, file, and extended
//! headers, stored entries (method 0), static-Huffman LZSS (methods 1–3),
//! fast-LZSS (method 4), and no-data entries (methods 8–9) under resource
//! [`Limits`].

use std::borrow::Cow;

use crate::{
	Entry, EntryKind, Error, Limits, Method,
	gzip::crc32,
	lzh::{MsbBitReader, decompress_lh_static},
	normalize_path,
	util::{
		check_entry_count, check_ratio_and_size, check_total_size, decode_latin1, dos_datetime_u32,
		u16_le, u32_le,
	},
};

const SIG_0: u8 = 0x60;
const SIG_1: u8 = 0xea;
const MAX_BASIC_HEADER: usize = 2600;

/// Returns whether `bytes` begins with a valid CRC-framed ARJ main header.
pub fn sniff(bytes: &[u8]) -> bool {
	if bytes.len() < 34 || bytes[0] != SIG_0 || bytes[1] != SIG_1 {
		return false;
	}
	let size = usize::from(u16_le(bytes, 2).unwrap_or(0));
	if !(30..=MAX_BASIC_HEADER).contains(&size) || bytes.len() < size + 8 {
		return false;
	}
	let body = &bytes[4..4 + size];
	let first_hdr = usize::from(body[0]);
	first_hdr >= 30
		&& first_hdr <= size
		&& body[6] == 2
		&& u32_le(bytes, 4 + size) == Some(crc32(body))
}

#[derive(Clone)]
struct ArjRecord {
	path:        String,
	kind:        EntryKind,
	data_start:  usize,
	packed_size: usize,
	size:        u64,
	method:      u8,
	crc:         u32,
}

/// Opened ARJ archive.
pub struct ArjArchive<'a> {
	bytes:   &'a [u8],
	records: Vec<ArjRecord>,
}

impl<'a> ArjArchive<'a> {
	/// Opens an ARJ archive from `bytes`, enforcing `limits`.
	pub(crate) fn open(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		if !sniff(bytes) {
			return Err(Error::Malformed("invalid ARJ archive header".into()));
		}
		let main = parse_arj_block(bytes, 0)?;
		if main.is_end {
			return Err(Error::Malformed("ARJ archive missing main header".into()));
		}
		let main_first = usize::from(bytes[main.body_start]);
		if main_first < 30 || main_first > main.body_size || bytes[main.body_start + 6] != 2 {
			return Err(Error::Malformed("invalid ARJ main header".into()));
		}
		let main_flags = bytes[main.body_start + 4];
		if main_flags & 0x01 != 0 {
			return Err(Error::Unsupported("encrypted ARJ archive".into()));
		}
		if main_flags & 0x04 != 0 {
			return Err(Error::Unsupported("multi-volume ARJ archive".into()));
		}

		let mut records = Vec::new();
		let mut entries = Vec::new();
		let mut offset = main.next_offset;
		let mut total_size = 0u64;
		let mut parsed_count = 0usize;

		loop {
			let block = parse_arj_block(bytes, offset)?;
			if block.is_end {
				break;
			}
			parsed_count += 1;
			check_entry_count(parsed_count, limits)?;

			let first_hdr = usize::from(bytes[block.body_start]);
			if first_hdr < 30 || first_hdr > block.body_size {
				return Err(Error::Malformed("invalid ARJ local header".into()));
			}
			let host_os = bytes[block.body_start + 3];
			let flags = bytes[block.body_start + 4];
			let method_code = bytes[block.body_start + 5];
			let file_type = bytes[block.body_start + 6];
			if flags & 0x01 != 0 {
				return Err(Error::Unsupported("encrypted ARJ member".into()));
			}
			if flags & 0x0c != 0 {
				return Err(Error::Unsupported("multi-volume ARJ member".into()));
			}
			let raw_mtime = u32_le(bytes, block.body_start + 8).unwrap_or(0);
			let packed_size = u32_le(bytes, block.body_start + 12).unwrap_or(0) as usize;
			let size = u64::from(u32_le(bytes, block.body_start + 16).unwrap_or(0));
			let file_crc = u32_le(bytes, block.body_start + 20).unwrap_or(0);

			let (name_raw, after_name) =
				read_cstr(bytes, block.body_start + first_hdr, block.body_start + block.body_size)?;
			let _comment = read_cstr(bytes, after_name, block.body_start + block.body_size)?;

			let data_start = block.next_offset;
			let next_offset = data_start
				.checked_add(packed_size)
				.ok_or_else(|| Error::Malformed("ARJ member offset overflow".into()))?;
			if next_offset > bytes.len() {
				return Err(Error::Malformed("truncated ARJ member data".into()));
			}
			offset = next_offset;

			let normalized_host = normalize_host_path(&name_raw, host_os);
			let path = normalize_path(&normalized_host);
			if path.is_empty() {
				continue;
			}
			let is_dir = file_type == 3;
			let kind = if is_dir {
				EntryKind::Directory
			} else {
				EntryKind::File
			};
			let entry_size = if is_dir { 0 } else { size };
			total_size = total_size.saturating_add(entry_size);
			check_total_size(total_size, limits)?;

			let modified = if host_os == 2 || host_os == 8 {
				(raw_mtime != 0).then_some(i64::from(raw_mtime))
			} else {
				dos_datetime_u32(raw_mtime)
			};
			let method = match method_code {
				0 | 8 | 9 => Method::Stored,
				1..=4 => Method::Lzss,
				other => Method::Other(u16::from(other)),
			};

			let index = records.len();
			records.push(ArjRecord {
				path: path.clone(),
				kind,
				data_start,
				packed_size,
				size: entry_size,
				method: method_code,
				crc: file_crc,
			});
			entries.push(Entry::new(
				path,
				kind,
				entry_size,
				(!is_dir).then_some(packed_size as u64),
				method,
				false,
				modified,
				None,
				index,
			));
		}

		if parsed_count == 0 {
			return Err(Error::Malformed("ARJ archive has no members".into()));
		}
		Ok((Self { bytes, records }, entries))
	}

	/// Extracts the entry at `index` under `limits`.
	pub(crate) fn read_entry(&self, index: usize, limits: Limits) -> Result<Cow<'a, [u8]>, Error> {
		let rec = self
			.records
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid ARJ entry index".into()))?;
		if rec.kind == EntryKind::Directory {
			return Ok(Cow::Borrowed(&[]));
		}
		check_ratio_and_size(rec.packed_size as u64, rec.size, limits, &rec.path)?;
		let out_size = usize::try_from(rec.size).map_err(|_| {
			Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_size_limit",
				name = rec.path.as_str()
			))
		})?;
		let packed = self
			.bytes
			.get(rec.data_start..rec.data_start + rec.packed_size)
			.ok_or_else(|| Error::Malformed("truncated ARJ member data".into()))?;

		let output = match rec.method {
			0 => {
				if packed.len() != out_size {
					return Err(Error::Malformed(format!(
						"ARJ member '{}' stored size mismatch",
						rec.path
					)));
				}
				if crc32(packed) != rec.crc {
					return Err(Error::Malformed(format!(
						"ARJ member '{}' failed CRC-32 check",
						rec.path
					)));
				}
				return Ok(Cow::Borrowed(packed));
			},
			1..=3 => decompress_lh_static(packed, out_size, 26_624, 5, 17, "ARJ method 1-3")?,
			4 => decompress_arj_method4(packed, out_size)?,
			8 | 9 => {
				if out_size != 0 || !packed.is_empty() {
					return Err(Error::Malformed("invalid ARJ no-data member".into()));
				}
				Vec::new()
			},
			other => {
				return Err(Error::Unsupported(format!("ARJ compression method {other}")));
			},
		};
		if rec.method != 8 && crc32(&output) != rec.crc {
			return Err(Error::Malformed(format!("ARJ member '{}' failed CRC-32 check", rec.path)));
		}
		Ok(Cow::Owned(output))
	}
}

struct ArjBlock {
	body_start:  usize,
	body_size:   usize,
	next_offset: usize,
	is_end:      bool,
}

fn parse_arj_block(bytes: &[u8], offset: usize) -> Result<ArjBlock, Error> {
	if offset + 4 > bytes.len() {
		return Err(Error::Malformed("truncated ARJ header signature".into()));
	}
	if bytes[offset] != SIG_0 || bytes[offset + 1] != SIG_1 {
		return Err(Error::Malformed("invalid ARJ header signature".into()));
	}
	let body_size = usize::from(u16_le(bytes, offset + 2).unwrap_or(0));
	if body_size == 0 {
		return Ok(ArjBlock {
			body_start:  offset + 4,
			body_size:   0,
			next_offset: offset + 4,
			is_end:      true,
		});
	}
	if !(30..=MAX_BASIC_HEADER).contains(&body_size) {
		return Err(Error::Malformed("invalid ARJ basic header size".into()));
	}
	let body_start = offset + 4;
	let body_end = body_start + body_size;
	if body_end + 4 > bytes.len() {
		return Err(Error::Malformed("truncated ARJ basic header".into()));
	}
	if u32_le(bytes, body_end) != Some(crc32(&bytes[body_start..body_end])) {
		return Err(Error::Malformed("invalid ARJ basic header CRC-32".into()));
	}
	let mut cursor = body_end + 4;
	let mut ext_count = 0usize;
	loop {
		if cursor + 2 > bytes.len() {
			return Err(Error::Malformed("truncated ARJ extended header size".into()));
		}
		let ext_size = usize::from(u16_le(bytes, cursor).unwrap_or(0));
		cursor += 2;
		if ext_size == 0 {
			break;
		}
		ext_count += 1;
		if ext_count > 65_535 {
			return Err(Error::Malformed("too many ARJ extended headers".into()));
		}
		if cursor + ext_size + 4 > bytes.len() {
			return Err(Error::Malformed("truncated ARJ extended header".into()));
		}
		if u32_le(bytes, cursor + ext_size) != Some(crc32(&bytes[cursor..cursor + ext_size])) {
			return Err(Error::Malformed("invalid ARJ extended header CRC-32".into()));
		}
		cursor += ext_size + 4;
	}
	Ok(ArjBlock { body_start, body_size, next_offset: cursor, is_end: false })
}

/// Decodes ARJ method 4 (fast LZSS).
fn decompress_arj_method4(packed: &[u8], out_size: usize) -> Result<Vec<u8>, Error> {
	let mut reader = MsbBitReader::new(packed, "ARJ method-4");
	let mut out = vec![0u8; out_size];
	let mut out_pos = 0usize;
	while out_pos < out_size {
		let mut len_code = 0usize;
		let mut len_width = 0usize;
		while len_width < 7 {
			if reader.read(1)? == 0 {
				break;
			}
			len_code += 1usize << len_width;
			len_width += 1;
		}
		if len_width != 0 {
			len_code += reader.read(len_width)? as usize;
		}
		if len_code == 0 {
			out[out_pos] = reader.read(8)? as u8;
			out_pos += 1;
			continue;
		}
		let length = len_code + 2;
		if length > out_size - out_pos {
			return Err(Error::Malformed("ARJ method-4: match exceeds declared size".into()));
		}
		let mut pos_code = 0usize;
		let mut pos_width = 9usize;
		while pos_width < 13 {
			if reader.read(1)? == 0 {
				break;
			}
			pos_code += 1usize << pos_width;
			pos_width += 1;
		}
		pos_code += reader.read(pos_width)? as usize;
		if pos_code >= 26_624 || pos_code >= out_pos {
			return Err(Error::Malformed("ARJ method-4: history distance out of range".into()));
		}
		for src in (out_pos - pos_code - 1..).take(length) {
			out[out_pos] = out[src];
			out_pos += 1;
		}
	}
	reader.assert_zero_padding()?;
	Ok(out)
}

fn read_cstr(bytes: &[u8], start: usize, end: usize) -> Result<(String, usize), Error> {
	let slice = bytes
		.get(start..end)
		.ok_or_else(|| Error::Malformed("truncated ARJ string".into()))?;
	let nul = slice
		.iter()
		.position(|&b| b == 0)
		.ok_or_else(|| Error::Malformed("unterminated ARJ string".into()))?;
	let raw = &slice[..nul];
	let text = std::str::from_utf8(raw).map_or_else(|_| decode_latin1(raw), str::to_owned);
	Ok((text, start + nul + 1))
}

fn normalize_host_path(raw: &str, host_os: u8) -> String {
	let mut s = raw.replace('\\', "/");
	if host_os == 1 {
		s = s.replace('>', "/");
	} else if host_os == 4 {
		s = s.replace(':', "/");
	}
	s
}
