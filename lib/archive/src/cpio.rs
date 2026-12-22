//! CPIO archive reader supporting SVR4 newc (`070701`), CRC (`070702`),
//! portable ASCII odc (`070707`), and old binary (little- and big-endian)
//! formats under resource [`Limits`].

use std::{borrow::Cow, collections::BTreeMap};

use crate::{
	Entry, EntryKind, Error, Limits, Method, normalize_path,
	util::{check_entry_count, check_entry_size, check_total_size, u16_be, u16_le},
};

const NEWC_HEADER_SIZE: usize = 110;
const ODC_HEADER_SIZE: usize = 76;
const BINARY_HEADER_SIZE: usize = 26;
const TRAILER_NAME: &str = "TRAILER!!!";

const FILE_TYPE_MASK: u32 = 0o170_000;
const FILE_TYPE_REGULAR: u32 = 0o100_000;
const FILE_TYPE_DIR: u32 = 0o040_000;
const FILE_TYPE_SYMLINK: u32 = 0o120_000;

/// Parsed raw CPIO header.
struct ParsedHeader {
	header_size: usize,
	alignment:   usize,
	inode:       u32,
	mode:        u32,
	nlink:       u32,
	mtime:       i64,
	file_size:   u64,
	dev_major:   u32,
	dev_minor:   u32,
	name_size:   usize,
	checksum:    Option<u32>,
}

/// Extracted metadata for one CPIO record.
#[derive(Clone, Debug)]
struct CpioRecord {
	path:     String,
	kind:     EntryKind,
	offset:   usize,
	size:     u64,
	checksum: Option<u32>,
}

/// Opened CPIO archive (used directly and by [`crate::rpm`]).
pub struct CpioArchive<'a> {
	data:    Cow<'a, [u8]>,
	records: Vec<CpioRecord>,
}

/// Returns whether `bytes` starts with a valid CPIO header (`070701`, `070702`,
/// `070707`, or old binary `\xc7\x71` / `\x71\xc7`).
pub fn sniff(bytes: &[u8]) -> bool {
	let Ok(header) = parse_header(bytes, 0) else {
		return false;
	};
	if header.mode > 0xffff || header.name_size < 1 {
		return false;
	}
	let Some(name_end) = header.header_size.checked_add(header.name_size) else {
		return false;
	};
	name_end <= bytes.len() && bytes[name_end - 1] == 0
}

impl<'a> CpioArchive<'a> {
	/// Parses a CPIO archive from `data`, enforcing `limits`.
	pub(crate) fn open(data: Cow<'a, [u8]>, limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		let bytes = data.as_ref();
		let mut offset = 0usize;
		let mut found_trailer = false;

		struct RawItem {
			path:      String,
			mode:      u32,
			mtime:     Option<i64>,
			nlink:     u32,
			inode:     u32,
			dev_major: u32,
			dev_minor: u32,
			size:      u64,
			offset:    usize,
			checksum:  Option<u32>,
		}

		let mut raw_items: Vec<RawItem> = Vec::new();
		while offset < bytes.len() {
			let header = parse_header(bytes, offset)?;
			if header.mode > 0xffff {
				return Err(Error::Malformed("CPIO mode exceeds 16 bits".into()));
			}
			if header.name_size < 1 {
				return Err(Error::Malformed("CPIO name size missing NUL terminator".into()));
			}
			let name_start = offset
				.checked_add(header.header_size)
				.ok_or_else(truncated)?;
			let name_end = name_start
				.checked_add(header.name_size)
				.ok_or_else(truncated)?;
			let data_offset = align_up(name_end, header.alignment)?;
			let file_len = usize::try_from(header.file_size)
				.map_err(|_| Error::Malformed("CPIO entry size overflow".into()))?;
			let data_end = data_offset.checked_add(file_len).ok_or_else(truncated)?;
			let next_offset = align_up(data_end, header.alignment)?;

			if next_offset > bytes.len() {
				return Err(truncated());
			}
			if bytes[name_end - 1] != 0 {
				return Err(Error::Malformed("CPIO entry name not NUL-terminated".into()));
			}
			let raw_name = String::from_utf8_lossy(&bytes[name_start..name_end - 1]);
			if raw_name == TRAILER_NAME {
				found_trailer = true;
				break;
			}
			check_entry_count(raw_items.len() + 1, limits)?;
			let path = normalize_path(&raw_name);
			if !path.is_empty() {
				raw_items.push(RawItem {
					path,
					mode: header.mode,
					mtime: (header.mtime != 0).then_some(header.mtime),
					nlink: header.nlink,
					inode: header.inode,
					dev_major: header.dev_major,
					dev_minor: header.dev_minor,
					size: header.file_size,
					offset: data_offset,
					checksum: header.checksum,
				});
			}
			offset = next_offset;
		}

		if !found_trailer {
			return Err(Error::Malformed("CPIO archive missing TRAILER!!!".into()));
		}

		// Resolve SVR4 CPIO hard links: multiple regular entries sharing
		// (dev_major, dev_minor, inode) with nlink > 1 store payload on the last
		// one.
		type HardlinkKey = (u32, u32, u32);
		type HardlinkPayload = (usize, u64, Option<u32>);
		let mut hardlink_payload: BTreeMap<HardlinkKey, HardlinkPayload> = BTreeMap::new();
		for item in &raw_items {
			if (item.mode & FILE_TYPE_MASK) == FILE_TYPE_REGULAR && item.nlink > 1 && item.size > 0 {
				hardlink_payload.insert(
					(item.dev_major, item.dev_minor, item.inode),
					(item.offset, item.size, item.checksum),
				);
			}
		}

		let mut records = Vec::with_capacity(raw_items.len());
		let mut entries = Vec::with_capacity(raw_items.len());
		let mut total_size = 0u64;

		for item in raw_items {
			let ftype = item.mode & FILE_TYPE_MASK;
			let (kind, entry_offset, entry_size, checksum, link_target) = match ftype {
				FILE_TYPE_DIR => (EntryKind::Directory, item.offset, 0u64, None, None),
				FILE_TYPE_SYMLINK => {
					let len = usize::try_from(item.size).unwrap_or(0);
					let target_bytes = bytes
						.get(item.offset..item.offset.saturating_add(len))
						.ok_or_else(truncated)?;
					if let Some(expected) = item.checksum
						&& cpio_sum(target_bytes) != expected
					{
						return Err(Error::Malformed(format!(
							"CPIO symlink '{}' failed CRC check",
							item.path
						)));
					}
					let target = String::from_utf8_lossy(target_bytes).into_owned();
					(EntryKind::Symlink, item.offset, 0u64, None, Some(target))
				},
				FILE_TYPE_REGULAR => {
					let (off, sz, csum) = if item.nlink > 1 && item.size == 0 {
						hardlink_payload
							.get(&(item.dev_major, item.dev_minor, item.inode))
							.copied()
							.unwrap_or((item.offset, item.size, item.checksum))
					} else {
						(item.offset, item.size, item.checksum)
					};
					(EntryKind::File, off, sz, csum, None)
				},
				_ => continue,
			};

			check_entry_count(entries.len() + 1, limits)?;
			total_size = total_size.saturating_add(entry_size);
			check_total_size(total_size, limits)?;

			let index = records.len();
			records.push(CpioRecord {
				path: item.path.clone(),
				kind,
				offset: entry_offset,
				size: entry_size,
				checksum,
			});
			entries.push(Entry::new(
				item.path,
				kind,
				entry_size,
				Some(entry_size),
				Method::Stored,
				false,
				item.mtime,
				link_target,
				index,
			));
		}

		Ok((Self { data, records }, entries))
	}

	/// Reads the entry at `index` under `limits`.
	pub(crate) fn read_entry(&self, index: usize, limits: Limits) -> Result<Cow<'a, [u8]>, Error> {
		let rec = self
			.records
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid CPIO entry index".into()))?;
		if rec.kind == EntryKind::Directory {
			return Ok(Cow::Borrowed(&[]));
		}
		check_entry_size(rec.size, limits, &rec.path)?;
		let len = usize::try_from(rec.size).map_err(|_| {
			Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_size_limit",
				name = rec.path.as_str()
			))
		})?;
		let end = rec.offset.checked_add(len).ok_or_else(truncated)?;
		let slice = self
			.data
			.as_ref()
			.get(rec.offset..end)
			.ok_or_else(truncated)?;
		if let Some(expected) = rec.checksum
			&& cpio_sum(slice) != expected
		{
			return Err(Error::Malformed(format!("CPIO entry '{}' failed CRC check", rec.path)));
		}
		match &self.data {
			Cow::Borrowed(all) => Ok(Cow::Borrowed(&all[rec.offset..end])),
			Cow::Owned(_) => Ok(Cow::Owned(slice.to_vec())),
		}
	}
}

/// Parses a CPIO header at `offset`.
fn parse_header(bytes: &[u8], offset: usize) -> Result<ParsedHeader, Error> {
	let head = bytes.get(offset..offset + 2).ok_or_else(truncated)?;
	if (head[0] == 0xc7 && head[1] == 0x71) || (head[0] == 0x71 && head[1] == 0xc7) {
		if offset + BINARY_HEADER_SIZE > bytes.len() {
			return Err(truncated());
		}
		let le = head[0] == 0xc7;
		let r16 = |off: usize| -> u16 {
			if le {
				u16_le(bytes, offset + off).unwrap_or(0)
			} else {
				u16_be(bytes, offset + off).unwrap_or(0)
			}
		};
		let r32_words = |off: usize| -> u32 { (u32::from(r16(off)) << 16) | u32::from(r16(off + 2)) };
		return Ok(ParsedHeader {
			header_size: BINARY_HEADER_SIZE,
			alignment:   2,
			dev_major:   0,
			dev_minor:   u32::from(r16(2)),
			inode:       u32::from(r16(4)),
			mode:        u32::from(r16(6)),
			nlink:       u32::from(r16(12)),
			mtime:       i64::from(r32_words(16)),
			name_size:   usize::from(r16(20)),
			file_size:   u64::from(r32_words(22)),
			checksum:    None,
		});
	}

	let magic = bytes.get(offset..offset + 6).ok_or_else(truncated)?;
	if magic == b"070701" || magic == b"070702" {
		if offset + NEWC_HEADER_SIZE > bytes.len() {
			return Err(truncated());
		}
		let field = |idx: usize| -> Result<u32, Error> {
			let start = offset + 6 + idx * 8;
			parse_radix(&bytes[start..start + 8], 16)
				.and_then(|v| u32::try_from(v).ok())
				.ok_or_else(|| Error::Malformed("invalid CPIO newc hex field".into()))
		};
		let checksum = field(12)?;
		return Ok(ParsedHeader {
			header_size: NEWC_HEADER_SIZE,
			alignment:   4,
			inode:       field(0)?,
			mode:        field(1)?,
			nlink:       field(4)?,
			mtime:       i64::from(field(5)?),
			file_size:   u64::from(field(6)?),
			dev_major:   field(7)?,
			dev_minor:   field(8)?,
			name_size:   field(11)? as usize,
			checksum:    (magic == b"070702").then_some(checksum),
		});
	}

	if magic == b"070707" {
		if offset + ODC_HEADER_SIZE > bytes.len() {
			return Err(truncated());
		}
		let f6 = |off: usize| -> Result<u32, Error> {
			parse_radix(&bytes[offset + off..offset + off + 6], 8)
				.and_then(|v| u32::try_from(v).ok())
				.ok_or_else(|| Error::Malformed("invalid CPIO odc octal field".into()))
		};
		let f11 = |off: usize| -> Result<u64, Error> {
			parse_radix(&bytes[offset + off..offset + off + 11], 8)
				.ok_or_else(|| Error::Malformed("invalid CPIO odc octal field".into()))
		};
		return Ok(ParsedHeader {
			header_size: ODC_HEADER_SIZE,
			alignment:   1,
			dev_major:   0,
			dev_minor:   f6(6)?,
			inode:       f6(12)?,
			mode:        f6(18)?,
			nlink:       f6(36)?,
			mtime:       f11(48)? as i64,
			name_size:   f6(59)? as usize,
			file_size:   f11(65)?,
			checksum:    None,
		});
	}

	Err(Error::Malformed("unrecognized CPIO magic".into()))
}

/// Parses an ASCII base-8 or base-16 integer.
fn parse_radix(slice: &[u8], radix: u64) -> Option<u64> {
	let mut value = 0u64;
	for &b in slice {
		let digit = match b {
			b'0'..=b'9' => u64::from(b - b'0'),
			b'a'..=b'f' if radix == 16 => u64::from(b - b'a' + 10),
			b'A'..=b'F' if radix == 16 => u64::from(b - b'A' + 10),
			_ => return None,
		};
		if digit >= radix {
			return None;
		}
		value = value.checked_mul(radix)?.checked_add(digit)?;
	}
	Some(value)
}

/// Computes the 32-bit byte-sum checksum used by CPIO `070702`.
fn cpio_sum(bytes: &[u8]) -> u32 {
	bytes
		.iter()
		.fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)))
}

/// Rounds `value` up to a multiple of `alignment`.
fn align_up(value: usize, alignment: usize) -> Result<usize, Error> {
	if alignment <= 1 {
		return Ok(value);
	}
	let rem = value % alignment;
	if rem == 0 {
		Ok(value)
	} else {
		value.checked_add(alignment - rem).ok_or_else(truncated)
	}
}

fn truncated() -> Error {
	Error::Malformed("truncated CPIO archive".into())
}
