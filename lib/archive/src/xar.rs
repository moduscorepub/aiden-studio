//! XAR (Extensible Archive, `.xar` / macOS `.pkg`) reader.
//!
//! Validates the 28-byte big-endian XAR header, inflates the `zlib`-compressed
//! XML Table of Contents (`<xar><toc>...</toc></xar>`) under resource
//! [`Limits`], indexes nested `<file>` entries, and decompresses heap payloads
//! (stored, `gzip`/`zlib`, `bzip2`, `LZMA`, and `XZ`).

use std::borrow::Cow;

use aiden_xml::{Document, Node, ParsingOptions};

use crate::{
	Entry, EntryKind, Error, Limits, Method, codecs, normalize_path,
	util::{
		check_entry_count, check_ratio_and_size, check_total_size, civil_to_unix, u16_be, u64_be,
	},
};

/// 4-byte XAR magic signature (`xar!`).
const MAGIC: &[u8; 4] = b"xar!";
/// Minimum XAR header size in bytes.
const HEADER_SIZE: usize = 28;
/// Maximum XML `<file>` nesting depth to protect against hostile TOCs.
const MAX_TOC_DEPTH: usize = 128;

/// Returns whether `bytes` begins with a structurally valid XAR header.
pub fn sniff(bytes: &[u8]) -> bool {
	if bytes.len() < HEADER_SIZE || !bytes.starts_with(MAGIC) {
		return false;
	}
	let header_size = u16_be(bytes, 4).unwrap_or(0);
	let version = u16_be(bytes, 6).unwrap_or(0);
	usize::from(header_size) >= HEADER_SIZE && version == 1
}

/// Compression encoding declared in a XAR `<data><encoding style="..."/>`
/// element.
#[derive(Clone, Debug)]
enum XarEncoding {
	Stored,
	Gzip,
	Bzip2,
	Lzma,
	Xz,
	Unsupported(String),
}

/// Indexed metadata for a single XAR entry.
#[derive(Clone, Debug)]
struct XarRecord {
	path:       String,
	kind:       EntryKind,
	offset:     usize,
	compressed: u64,
	size:       u64,
	encoding:   XarEncoding,
}

/// Opened XAR (`.xar` / `.pkg`) archive.
pub struct XarArchive<'a> {
	bytes:   &'a [u8],
	records: Vec<XarRecord>,
}

/// Accumulator passed while walking the XAR XML TOC.
struct TocWalker {
	heap_offset: u64,
	archive_len: u64,
	limits:      Limits,
	total_size:  u64,
	records:     Vec<XarRecord>,
	entries:     Vec<Entry>,
}

impl<'a> XarArchive<'a> {
	/// Parses a XAR archive from `bytes`, enforcing `limits`.
	pub fn open(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		if bytes.len() < HEADER_SIZE || !bytes.starts_with(MAGIC) {
			return Err(Error::Malformed("truncated or invalid XAR header".into()));
		}
		let header_size = usize::from(u16_be(bytes, 4).unwrap_or(0));
		let version = u16_be(bytes, 6).unwrap_or(0);
		if header_size < HEADER_SIZE {
			return Err(Error::Malformed("XAR header size smaller than 28 bytes".into()));
		}
		if version != 1 {
			return Err(Error::Unsupported(format!("XAR version {version}")));
		}
		let toc_compressed = u64_be(bytes, 8).unwrap_or(0);
		let toc_uncompressed = u64_be(bytes, 16).unwrap_or(0);
		let toc_comp_len = usize::try_from(toc_compressed)
			.map_err(|_| Error::Malformed("XAR TOC length overflow".into()))?;
		let toc_end = header_size
			.checked_add(toc_comp_len)
			.ok_or_else(|| Error::Malformed("XAR TOC offset overflow".into()))?;
		if toc_end > bytes.len() {
			return Err(Error::Malformed("truncated XAR TOC".into()));
		}

		let toc_limits = Limits { max_entry_size: limits.max_total_size, ..limits };
		check_ratio_and_size(toc_compressed, toc_uncompressed, toc_limits, "TOC")?;
		let toc_raw = codecs::decompress_zlib(&bytes[header_size..toc_end], toc_limits)?;
		if toc_raw.len() as u64 != toc_uncompressed {
			return Err(Error::Malformed("XAR TOC uncompressed size mismatch".into()));
		}
		let toc_xml = std::str::from_utf8(&toc_raw)
			.map_err(|_| Error::Malformed("XAR TOC is not valid UTF-8".into()))?;

		let nodes_limit = limits
			.max_entries
			.saturating_mul(32)
			.clamp(4_096, 1_000_000) as u32;
		let options = ParsingOptions { allow_dtd: false, allow_unbound_prefixes: true, nodes_limit };
		let doc = Document::parse_with_options(toc_xml, options)
			.map_err(|err| Error::Malformed(format!("invalid XAR TOC XML: {err}")))?;

		let root = doc.root_element();
		if !root.has_tag_name("xar") {
			return Err(Error::Malformed("XAR TOC root element is not <xar>".into()));
		}
		let toc = root
			.children()
			.find(|node| node.has_tag_name("toc"))
			.ok_or_else(|| Error::Malformed("XAR TOC missing <toc> element".into()))?;

		let mut walker = TocWalker {
			heap_offset: toc_end as u64,
			archive_len: bytes.len() as u64,
			limits,
			total_size: 0,
			records: Vec::new(),
			entries: Vec::new(),
		};
		for child in toc.children().filter(|node| node.has_tag_name("file")) {
			walker.visit_file(child, "", 0)?;
		}

		Ok((Self { bytes, records: walker.records }, walker.entries))
	}

	/// Reads and decompresses the entry at `index` under `limits`.
	pub fn read_entry(&self, index: usize, limits: Limits) -> Result<Cow<'a, [u8]>, Error> {
		let rec = self
			.records
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid XAR entry index".into()))?;
		if rec.kind != EntryKind::File {
			return Ok(Cow::Borrowed(&[]));
		}
		check_ratio_and_size(rec.compressed, rec.size, limits, &rec.path)?;
		if rec.compressed == 0 && rec.size == 0 {
			return Ok(Cow::Borrowed(&[]));
		}
		let comp_len = usize::try_from(rec.compressed).map_err(|_| {
			Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_size_limit",
				name = rec.path.as_str()
			))
		})?;
		let end = rec
			.offset
			.checked_add(comp_len)
			.ok_or_else(|| Error::Malformed("XAR heap offset overflow".into()))?;
		let raw = self
			.bytes
			.get(rec.offset..end)
			.ok_or_else(|| Error::Malformed(format!("truncated XAR entry '{}'", rec.path)))?;

		match &rec.encoding {
			XarEncoding::Stored => Ok(Cow::Borrowed(raw)),
			XarEncoding::Gzip => {
				// Real XAR / macOS `.pkg` archives commonly label RFC 1950 zlib
				// streams as `application/x-gzip`, while other tools emit
				// RFC 1952 gzip streams.
				let out = if codecs::is_gzip(raw) {
					codecs::decompress_gzip(raw, limits)?
				} else {
					codecs::decompress_zlib(raw, limits)?
				};
				check_ratio_and_size(rec.compressed, out.len() as u64, limits, &rec.path)?;
				Ok(Cow::Owned(out))
			},
			XarEncoding::Bzip2 => {
				let out = codecs::decompress_bzip2(raw, limits)?;
				check_ratio_and_size(rec.compressed, out.len() as u64, limits, &rec.path)?;
				Ok(Cow::Owned(out))
			},
			XarEncoding::Xz => {
				let out = codecs::decompress_xz(raw, limits)?;
				check_ratio_and_size(rec.compressed, out.len() as u64, limits, &rec.path)?;
				Ok(Cow::Owned(out))
			},
			XarEncoding::Lzma => {
				let out = if codecs::is_xz(raw) {
					codecs::decompress_xz(raw, limits)?
				} else {
					codecs::decompress_lzma(raw, limits)?
				};
				check_ratio_and_size(rec.compressed, out.len() as u64, limits, &rec.path)?;
				Ok(Cow::Owned(out))
			},
			XarEncoding::Unsupported(style) => {
				Err(Error::Unsupported(format!("XAR encoding '{style}'")))
			},
		}
	}
}

impl TocWalker {
	fn visit_file(&mut self, node: Node<'_, '_>, parent: &str, depth: usize) -> Result<(), Error> {
		if depth > MAX_TOC_DEPTH {
			return Err(Error::Malformed("XAR TOC exceeds nesting depth limit".into()));
		}

		let mut name: Option<String> = None;
		let mut kind_str: Option<String> = None;
		let mut modified: Option<i64> = None;
		let mut link_target: Option<String> = None;
		let mut data_node: Option<Node<'_, '_>> = None;
		let mut child_files: Vec<Node<'_, '_>> = Vec::new();

		for child in node.children().filter(Node::is_element) {
			match child.tag_name().name() {
				"name" => {
					let text = child.child_text();
					let trimmed = text.trim();
					if !trimmed.is_empty() {
						name = Some(trimmed.to_owned());
					}
				},
				"type" => {
					let text = child.child_text();
					let trimmed = text.trim();
					if !trimmed.is_empty() {
						kind_str = Some(trimmed.to_ascii_lowercase());
					}
				},
				"mtime" => {
					let text = child.child_text();
					modified = parse_iso8601_timestamp(text.trim());
				},
				"link" => {
					let text = child.child_text();
					let trimmed = text.trim();
					if !trimmed.is_empty() {
						link_target = Some(trimmed.to_owned());
					}
				},
				"data" => data_node = Some(child),
				"file" => child_files.push(child),
				_ => {},
			}
		}

		let Some(raw_name) = name else {
			return Err(Error::Malformed("XAR <file> entry missing <name>".into()));
		};
		if raw_name == "." || raw_name == ".." || raw_name.contains(['/', '\\', '\0']) {
			return Err(Error::Malformed(format!("invalid XAR entry name '{raw_name}'")));
		}
		let joined = if parent.is_empty() {
			raw_name
		} else {
			format!("{parent}/{raw_name}")
		};
		let path = normalize_path(&joined);
		if path.is_empty() {
			return Ok(());
		}

		let kind = match kind_str.as_deref() {
			Some("directory") => EntryKind::Directory,
			Some("symlink") => EntryKind::Symlink,
			Some("file") => EntryKind::File,
			None if data_node.is_none() && !child_files.is_empty() => EntryKind::Directory,
			_ => EntryKind::File,
		};

		match kind {
			EntryKind::Directory => {
				check_entry_count(self.entries.len() + 1, self.limits)?;
				let index = self.records.len();
				self.records.push(XarRecord {
					path:       path.clone(),
					kind:       EntryKind::Directory,
					offset:     0,
					compressed: 0,
					size:       0,
					encoding:   XarEncoding::Stored,
				});
				self.entries.push(Entry::new(
					path.clone(),
					EntryKind::Directory,
					0,
					None,
					Method::Stored,
					false,
					modified,
					None,
					index,
				));
				for sub in child_files {
					self.visit_file(sub, &path, depth + 1)?;
				}
			},
			EntryKind::Symlink => {
				check_entry_count(self.entries.len() + 1, self.limits)?;
				let index = self.records.len();
				self.records.push(XarRecord {
					path:       path.clone(),
					kind:       EntryKind::Symlink,
					offset:     0,
					compressed: 0,
					size:       0,
					encoding:   XarEncoding::Stored,
				});
				self.entries.push(Entry::new(
					path,
					EntryKind::Symlink,
					0,
					None,
					Method::Stored,
					false,
					modified,
					link_target,
					index,
				));
			},
			EntryKind::File => {
				let (rel_offset, compressed, uncompressed, encoding, method) =
					if let Some(dnode) = data_node {
						parse_data_element(dnode, &path)?
					} else {
						(0, 0, 0, XarEncoding::Stored, Method::Stored)
					};

				let abs_offset = self
					.heap_offset
					.checked_add(rel_offset)
					.ok_or_else(|| Error::Malformed("XAR heap offset overflow".into()))?;
				let abs_end = abs_offset
					.checked_add(compressed)
					.ok_or_else(|| Error::Malformed("XAR heap length overflow".into()))?;
				if abs_end > self.archive_len {
					return Err(Error::Malformed(format!("XAR file '{path}' extends beyond archive")));
				}
				let offset = usize::try_from(abs_offset)
					.map_err(|_| Error::Malformed("XAR heap offset out of range".into()))?;

				check_entry_count(self.entries.len() + 1, self.limits)?;
				self.total_size = self.total_size.saturating_add(uncompressed);
				check_total_size(self.total_size, self.limits)?;

				let index = self.records.len();
				self.records.push(XarRecord {
					path: path.clone(),
					kind: EntryKind::File,
					offset,
					compressed,
					size: uncompressed,
					encoding,
				});
				self.entries.push(Entry::new(
					path,
					EntryKind::File,
					uncompressed,
					Some(compressed),
					method,
					false,
					modified,
					None,
					index,
				));
			},
		}
		Ok(())
	}
}

/// Parses a XAR `<data>` element into `(offset, length, size, encoding,
/// method)`.
fn parse_data_element(
	node: Node<'_, '_>,
	path: &str,
) -> Result<(u64, u64, u64, XarEncoding, Method), Error> {
	let mut offset: Option<u64> = None;
	let mut length: Option<u64> = None;
	let mut size: Option<u64> = None;
	let mut encoding_style: Option<String> = None;

	for child in node.children().filter(Node::is_element) {
		match child.tag_name().name() {
			"offset" => {
				let raw = child.child_text();
				offset = Some(
					raw.trim()
						.parse::<u64>()
						.map_err(|_| Error::Malformed(format!("invalid XAR offset for '{path}'")))?,
				);
			},
			"length" => {
				let raw = child.child_text();
				length = Some(
					raw.trim()
						.parse::<u64>()
						.map_err(|_| Error::Malformed(format!("invalid XAR length for '{path}'")))?,
				);
			},
			"size" => {
				let raw = child.child_text();
				size = Some(
					raw.trim()
						.parse::<u64>()
						.map_err(|_| Error::Malformed(format!("invalid XAR size for '{path}'")))?,
				);
			},
			"encoding" => {
				if let Some(style) = child.attribute("style") {
					encoding_style = Some(style.trim().to_ascii_lowercase());
				}
			},
			_ => {},
		}
	}

	let length = length.unwrap_or(0);
	let offset = offset.unwrap_or(0);
	let size = size.unwrap_or(length);
	let (encoding, method) = match encoding_style.as_deref() {
		None | Some("" | aiden_filetype::mime::APPLICATION_OCTET_STREAM | "none") => {
			(XarEncoding::Stored, Method::Stored)
		},
		Some(aiden_filetype::mime::APPLICATION_X_GZIP) => (XarEncoding::Gzip, Method::Gzip),
		Some(aiden_filetype::mime::APPLICATION_X_BZIP2) => (XarEncoding::Bzip2, Method::Bzip2),
		Some(aiden_filetype::mime::APPLICATION_X_XZ) => (XarEncoding::Xz, Method::Xz),
		Some(aiden_filetype::mime::APPLICATION_X_LZMA) => (XarEncoding::Lzma, Method::Lzma),
		Some(other) => (XarEncoding::Unsupported(other.to_owned()), Method::Other(0)),
	};
	Ok((offset, length, size, encoding, method))
}

/// Parses an ISO-8601 UTC or offset timestamp (`YYYY-MM-DDTHH:MM:SS[Z|±HH:MM]`)
/// into Unix seconds.
fn parse_iso8601_timestamp(s: &str) -> Option<i64> {
	let b = s.as_bytes();
	if b.len() < 19 || !s.is_ascii() {
		return None;
	}
	if b[4] != b'-'
		|| b[7] != b'-'
		|| !matches!(b[10], b'T' | b't' | b' ')
		|| b[13] != b':'
		|| b[16] != b':'
	{
		return None;
	}
	let year = s[0..4].parse::<i64>().ok()?;
	let month = s[5..7].parse::<i64>().ok()?;
	let day = s[8..10].parse::<i64>().ok()?;
	let hour = s[11..13].parse::<i64>().ok()?;
	let minute = s[14..16].parse::<i64>().ok()?;
	let second = s[17..19].parse::<i64>().ok()?;
	let mut unix = civil_to_unix(year, month, day, hour, minute, second)?;

	let mut rest = &s[19..];
	if let Some(after_dot) = rest.strip_prefix('.') {
		let digits = after_dot.bytes().take_while(u8::is_ascii_digit).count();
		rest = &after_dot[digits..];
	}
	if let Some(sign) = rest.as_bytes().first().copied()
		&& (sign == b'+' || sign == b'-')
	{
		let tz = &rest[1..];
		let (tz_h, tz_m) = if tz.len() >= 5 && tz.as_bytes()[2] == b':' {
			(tz[0..2].parse::<i64>().ok()?, tz[3..5].parse::<i64>().ok()?)
		} else if tz.len() >= 4 {
			(tz[0..2].parse::<i64>().ok()?, tz[2..4].parse::<i64>().ok()?)
		} else {
			return Some(unix);
		};
		let delta = tz_h.checked_mul(3600)?.checked_add(tz_m.checked_mul(60)?)?;
		unix = if sign == b'+' {
			unix.checked_sub(delta)?
		} else {
			unix.checked_add(delta)?
		};
	}
	Some(unix)
}
