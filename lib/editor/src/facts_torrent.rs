//! Metadata-card fact provider and content sniffer for `BitTorrent` metainfo
//! (`.torrent`, BEP 3 / BEP 12 / BEP 27) files.
//!
//! Includes a zero-dependency bencode parser with strict bounds and recursion
//! caps and a pure-Rust FIPS 180-4 `SHA-1` implementation to compute the exact
//! `Infohash` from the raw `info` dictionary byte slice.

use std::{fmt::Write as _, path::Path};

use aiden_hash::HashSet;
use aiden_textbuf::encoding::WINDOWS_1252;

use crate::facts::{FactProvider, FactRow, FactSheet};

/// Metadata-card fact provider for `BitTorrent` (`.torrent`) files.
pub const PROVIDER: FactProvider = FactProvider { name: "torrent", extract };

/// Maximum bencode container nesting depth.
const MAX_DEPTH: usize = 32;
/// Maximum total bencode values parsed from one file.
const MAX_NODES: usize = 200_000;
/// Maximum files listed in `text_preview` for multi-file torrents.
const MAX_PREVIEW_FILES: usize = 60;
/// Maximum characters kept in a `Comment` row.
const MAX_COMMENT_CHARS: usize = 500;

/// Returns whether `path` / `head` looks like a `BitTorrent` `.torrent` file.
pub fn sniff_magic(path: &Path, head: &[u8]) -> bool {
	if head.len() < 4 || head[0] != b'd' {
		return false;
	}
	if head.starts_with(b"d8:announce")
		|| head.starts_with(b"d13:announce-list")
		|| head.starts_with(b"d4:infod")
	{
		return true;
	}
	let is_torrent_ext = path
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
	is_torrent_ext && is_bencode_dict_head(head)
}

/// Extracts a [`FactSheet`] from `BitTorrent` `.torrent` `bytes`.
pub fn extract(_path: &Path, bytes: &[u8]) -> Option<FactSheet> {
	if bytes.len() < 4 || bytes[0] != b'd' {
		return None;
	}

	let mut parser = Parser::new(bytes);
	let root = parser.parse_value(0)?;
	// Reject trailing binary garbage after the root dictionary.
	if !bytes[parser.pos..].iter().all(u8::is_ascii_whitespace) {
		return None;
	}
	let root_dict = root.as_dict()?;
	let info_val = dict_get(root_dict, b"info")?;
	let info_dict = info_val.as_dict()?;
	let info_raw = parser.info_raw?;

	// Require core metainfo fields so arbitrary bencode files don't match.
	let piece_len = dict_get(info_dict, b"piece length")
		.and_then(Bencode::as_int)
		.and_then(|v| u64::try_from(v).ok())
		.filter(|&v| v > 0)?;
	let pieces_bytes = dict_get(info_dict, b"pieces").and_then(Bencode::as_bytes);
	let name = dict_get_str(info_dict, b"name.utf-8").or_else(|| dict_get_str(info_dict, b"name"));
	if pieces_bytes.is_none() && name.is_none() {
		return None;
	}

	let infohash = format_hex_lower(&sha1(info_raw));

	// Single-file vs multi-file size & file list.
	let mut total_size: Option<u64> = None;
	let mut file_count: Option<usize> = None;
	let mut multi_files: Vec<(String, u64)> = Vec::new();

	if let Some(files_list) = dict_get(info_dict, b"files").and_then(Bencode::as_list) {
		let mut sum = 0u64;
		for entry in files_list {
			let Some(fdict) = entry.as_dict() else {
				continue;
			};
			let len = dict_get(fdict, b"length")
				.and_then(Bencode::as_int)
				.and_then(|v| u64::try_from(v).ok())
				.unwrap_or(0);
			sum = sum.saturating_add(len);
			let path_list = dict_get(fdict, b"path.utf-8")
				.or_else(|| dict_get(fdict, b"path"))
				.and_then(Bencode::as_list);
			let rel_path = path_list.map_or_else(String::new, |parts| {
				parts
					.iter()
					.filter_map(Bencode::as_bytes)
					.map(decode_text)
					.collect::<Vec<_>>()
					.join("/")
			});
			multi_files.push((rel_path, len));
		}
		total_size = Some(sum);
		file_count = Some(multi_files.len());
	} else if let Some(len) = dict_get(info_dict, b"length")
		.and_then(Bencode::as_int)
		.and_then(|v| u64::try_from(v).ok())
	{
		total_size = Some(len);
		file_count = Some(1);
	}

	let pieces_count = pieces_bytes.filter(|b| b.len() >= 20).map(|b| b.len() / 20);
	let private = dict_get(info_dict, b"private").and_then(Bencode::as_int);

	// Trackers: primary announce + unique announce-list URLs.
	let announce = dict_get_str(root_dict, b"announce").filter(|s| !s.trim().is_empty());
	let mut unique_trackers: HashSet<String> = HashSet::default();
	let mut first_list_tracker: Option<String> = None;
	if let Some(url) = announce.as_deref() {
		unique_trackers.insert(url.trim().to_owned());
	}
	if let Some(tiers) = dict_get(root_dict, b"announce-list").and_then(Bencode::as_list) {
		for tier in tiers {
			let Some(urls) = tier.as_list() else {
				continue;
			};
			for url_val in urls {
				let Some(raw) = url_val.as_bytes() else {
					continue;
				};
				let url = decode_text(raw);
				let trimmed = url.trim();
				if !trimmed.is_empty() {
					if first_list_tracker.is_none() {
						first_list_tracker = Some(trimmed.to_owned());
					}
					unique_trackers.insert(trimmed.to_owned());
				}
			}
		}
	}
	let primary_tracker = announce
		.as_deref()
		.map(str::trim)
		.or(first_list_tracker.as_deref());

	let created_by = dict_get_str(root_dict, b"created by");
	let creation_date = dict_get(root_dict, b"creation date")
		.and_then(Bencode::as_int)
		.and_then(format_unix_utc);
	let comment = dict_get_str(root_dict, b"comment");

	let mut rows = Vec::new();
	if let Some(n) = non_empty(name.as_deref()) {
		push_row(&mut rows, "Name", n);
	}
	push_row(&mut rows, "Infohash", infohash);
	if let Some(size) = total_size {
		push_row(&mut rows, "Total Size", crate::human_size(size));
	}
	if let Some(count) = file_count {
		push_row(&mut rows, "Files", count.to_string());
	}
	push_row(&mut rows, "Piece Size", format_piece_size(piece_len));
	if let Some(pieces) = pieces_count {
		push_row(&mut rows, "Pieces", pieces.to_string());
	}
	if let Some(flag) = private {
		if flag == 1 {
			push_row(&mut rows, "Private", "Yes");
		} else if flag == 0 {
			push_row(&mut rows, "Private", "No");
		}
	}
	if let Some(tracker) = primary_tracker {
		let extra = unique_trackers.len().saturating_sub(1);
		let value = if extra > 0 {
			format!("{tracker} (+{extra} more)")
		} else {
			tracker.to_owned()
		};
		push_row(&mut rows, "Tracker", value);
	}
	if let Some(by) = non_empty(created_by.as_deref()) {
		push_row(&mut rows, "Created By", by);
	}
	if let Some(date) = creation_date {
		push_row(&mut rows, "Creation Date", date);
	}
	if let Some(c) = non_empty(comment.as_deref()) {
		push_row(&mut rows, "Comment", truncate_chars(c, MAX_COMMENT_CHARS));
	}

	let text_preview = build_file_preview(&multi_files);

	Some(FactSheet {
		kind: Some(String::from("BitTorrent Metainfo")),
		rows,
		text_preview,
		..FactSheet::default()
	})
}

/// Checks whether `head` begins with `d<len>:<key>` for a plausible bencode
/// dictionary.
fn is_bencode_dict_head(head: &[u8]) -> bool {
	if head.len() < 4 || head[0] != b'd' {
		return false;
	}
	let rest = &head[1..head.len().min(10)];
	let Some(colon) = rest.iter().position(|&b| b == b':') else {
		return false;
	};
	if colon == 0 || (colon > 1 && rest[0] == b'0') {
		return false;
	}
	if !rest[..colon].iter().all(u8::is_ascii_digit) {
		return false;
	}
	rest
		.get(colon + 1)
		.is_some_and(|&b| b.is_ascii_graphic() || b == b' ')
}

/// Builds the monospace file listing preview for multi-file torrents (up to
/// [`MAX_PREVIEW_FILES`] entries).
fn build_file_preview(files: &[(String, u64)]) -> Option<String> {
	if files.is_empty() {
		return None;
	}
	let mut out = String::new();
	for (path, size) in files.iter().take(MAX_PREVIEW_FILES) {
		let name = if path.is_empty() {
			"<unnamed>"
		} else {
			path.as_str()
		};
		let _ = writeln!(out, "{name} ({})", crate::human_size(*size));
	}
	if files.len() > MAX_PREVIEW_FILES {
		let remaining = files.len() - MAX_PREVIEW_FILES;
		let _ = writeln!(out, "… and {remaining} more");
	}
	while out.ends_with('\n') {
		out.pop();
	}
	Some(out)
}

// ---------------------------------------------------------------------------
// Bencode parser
// ---------------------------------------------------------------------------

/// A decoded bencode value borrowing byte slices directly from the input.
enum Bencode<'a> {
	/// Signed 64-bit integer (`i<n>e`).
	Int(i64),
	/// Raw byte string (`<len>:<bytes>`).
	Bytes(&'a [u8]),
	/// Ordered list (`l...e`).
	List(Vec<Self>),
	/// Key/value dictionary (`d...e`).
	Dict(Vec<(&'a [u8], Self)>),
}

impl<'a> Bencode<'a> {
	const fn as_int(&self) -> Option<i64> {
		match *self {
			Self::Int(n) => Some(n),
			_ => None,
		}
	}

	const fn as_bytes(&self) -> Option<&'a [u8]> {
		match *self {
			Self::Bytes(b) => Some(b),
			_ => None,
		}
	}

	fn as_list(&self) -> Option<&[Self]> {
		match self {
			Self::List(items) => Some(items),
			_ => None,
		}
	}

	fn as_dict(&self) -> Option<&[(&'a [u8], Self)]> {
		match self {
			Self::Dict(entries) => Some(entries),
			_ => None,
		}
	}
}

/// Stateful bounds-checked bencode parser that records the exact raw byte slice
/// of the top-level `"info"` dictionary value.
struct Parser<'a> {
	/// Input buffer.
	input:    &'a [u8],
	/// Current byte cursor.
	pos:      usize,
	/// Total values parsed so far (capped at [`MAX_NODES`]).
	nodes:    usize,
	/// Exact raw byte slice of the root `"info"` value.
	info_raw: Option<&'a [u8]>,
}

impl<'a> Parser<'a> {
	const fn new(input: &'a [u8]) -> Self {
		Self { input, pos: 0, nodes: 0, info_raw: None }
	}

	fn parse_value(&mut self, depth: usize) -> Option<Bencode<'a>> {
		if depth >= MAX_DEPTH || self.nodes >= MAX_NODES {
			return None;
		}
		self.nodes += 1;
		let tag = *self.input.get(self.pos)?;
		match tag {
			b'i' => self.parse_int().map(Bencode::Int),
			b'l' => self.parse_list(depth + 1).map(Bencode::List),
			b'd' => self.parse_dict(depth).map(Bencode::Dict),
			b'0'..=b'9' => self.parse_bytes().map(Bencode::Bytes),
			_ => None,
		}
	}

	fn parse_int(&mut self) -> Option<i64> {
		let start = self.pos.checked_add(1)?;
		let window_end = start.saturating_add(24).min(self.input.len());
		let rel_end = self
			.input
			.get(start..window_end)?
			.iter()
			.position(|&b| b == b'e')?;
		let num_bytes = &self.input[start..start + rel_end];
		if num_bytes.is_empty() {
			return None;
		}
		if num_bytes[0] == b'-' {
			let digits = &num_bytes[1..];
			if digits.is_empty() || digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit) {
				return None;
			}
		} else if (num_bytes.len() > 1 && num_bytes[0] == b'0')
			|| !num_bytes.iter().all(u8::is_ascii_digit)
		{
			return None;
		}
		let val = std::str::from_utf8(num_bytes).ok()?.parse::<i64>().ok()?;
		self.pos = start + rel_end + 1;
		Some(val)
	}

	fn parse_bytes(&mut self) -> Option<&'a [u8]> {
		let window_end = self.pos.saturating_add(16).min(self.input.len());
		let rel_colon = self
			.input
			.get(self.pos..window_end)?
			.iter()
			.position(|&b| b == b':')?;
		let len_bytes = &self.input[self.pos..self.pos + rel_colon];
		if len_bytes.is_empty()
			|| (len_bytes.len() > 1 && len_bytes[0] == b'0')
			|| !len_bytes.iter().all(u8::is_ascii_digit)
		{
			return None;
		}
		let len = std::str::from_utf8(len_bytes).ok()?.parse::<usize>().ok()?;
		let data_start = self.pos.checked_add(rel_colon)?.checked_add(1)?;
		let data_end = data_start.checked_add(len)?;
		let slice = self.input.get(data_start..data_end)?;
		self.pos = data_end;
		Some(slice)
	}

	fn parse_list(&mut self, next_depth: usize) -> Option<Vec<Bencode<'a>>> {
		self.pos = self.pos.checked_add(1)?;
		let mut items = Vec::new();
		loop {
			let b = *self.input.get(self.pos)?;
			if b == b'e' {
				self.pos += 1;
				return Some(items);
			}
			items.push(self.parse_value(next_depth)?);
		}
	}

	fn parse_dict(&mut self, depth: usize) -> Option<Vec<(&'a [u8], Bencode<'a>)>> {
		self.pos = self.pos.checked_add(1)?;
		let mut entries = Vec::new();
		loop {
			let b = *self.input.get(self.pos)?;
			if b == b'e' {
				self.pos += 1;
				return Some(entries);
			}
			if !b.is_ascii_digit() {
				return None;
			}
			let key = self.parse_bytes()?;
			let val_start = self.pos;
			let val = self.parse_value(depth + 1)?;
			let val_end = self.pos;
			if depth == 0 && key == b"info" && self.info_raw.is_none() {
				self.info_raw = Some(&self.input[val_start..val_end]);
			}
			entries.push((key, val));
		}
	}
}

/// Looks up `key` in a parsed bencode dictionary slice.
fn dict_get<'a, 'b>(entries: &'b [(&'a [u8], Bencode<'a>)], key: &[u8]) -> Option<&'b Bencode<'a>> {
	entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// Looks up a byte-string key in a bencode dictionary and decodes it as text.
fn dict_get_str(entries: &[(&[u8], Bencode<'_>)], key: &[u8]) -> Option<String> {
	dict_get(entries, key)
		.and_then(Bencode::as_bytes)
		.map(decode_text)
}

// ---------------------------------------------------------------------------
// FIPS 180-4 SHA-1
// ---------------------------------------------------------------------------

/// Computes the 20-byte FIPS 180-4 `SHA-1` digest of `data`.
fn sha1(data: &[u8]) -> [u8; 20] {
	let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];

	let (blocks, rem) = data.as_chunks::<64>();
	for chunk in blocks {
		sha1_compress(&mut h, chunk);
	}

	let mut block = [0u8; 64];
	block[..rem.len()].copy_from_slice(rem);
	block[rem.len()] = 0x80;
	if rem.len() >= 56 {
		sha1_compress(&mut h, &block);
		block.fill(0);
	}
	let bit_len = (data.len() as u64).wrapping_mul(8);
	block[56..64].copy_from_slice(&bit_len.to_be_bytes());
	sha1_compress(&mut h, &block);

	let mut out = [0u8; 20];
	for (i, word) in h.into_iter().enumerate() {
		out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
	}
	out
}

/// Compresses one 64-byte `SHA-1` message block into `h`.
fn sha1_compress(h: &mut [u32; 5], block: &[u8]) {
	let mut w = [0u32; 80];
	for (slot, &chunk) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
		*slot = u32::from_be_bytes(chunk);
	}
	for i in 16..80 {
		w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
	}

	let [mut a, mut b, mut c, mut d, mut e] = *h;
	for (i, &wi) in w.iter().enumerate() {
		let (f, k) = match i {
			0..20 => ((b & c) | ((!b) & d), 0x5a82_7999_u32),
			20..40 => (b ^ c ^ d, 0x6ed9_eba1_u32),
			40..60 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc_u32),
			_ => (b ^ c ^ d, 0xca62_c1d6_u32),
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

	h[0] = h[0].wrapping_add(a);
	h[1] = h[1].wrapping_add(b);
	h[2] = h[2].wrapping_add(c);
	h[3] = h[3].wrapping_add(d);
	h[4] = h[4].wrapping_add(e);
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// Encodes `bytes` as lowercase hexadecimal.
fn format_hex_lower(bytes: &[u8]) -> String {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	let mut out = String::with_capacity(bytes.len() * 2);
	for &b in bytes {
		out.push(char::from(HEX[usize::from(b >> 4)]));
		out.push(char::from(HEX[usize::from(b & 0x0f)]));
	}
	out
}

/// Formats a torrent piece length using binary units (`KiB` / `MiB` / `GiB`)
/// when aligned to 1024 bytes, otherwise decimal [`crate::human_size`].
fn format_piece_size(bytes: u64) -> String {
	const KIB: u64 = 1024;
	const MIB: u64 = 1024 * 1024;
	const GIB: u64 = 1024 * 1024 * 1024;
	if bytes >= GIB && bytes.is_multiple_of(GIB) {
		format!("{} GiB", bytes / GIB)
	} else if bytes >= MIB && bytes.is_multiple_of(MIB) {
		format!("{} MiB", bytes / MIB)
	} else if bytes >= KIB && bytes.is_multiple_of(KIB) {
		format!("{} KiB", bytes / KIB)
	} else {
		crate::human_size(bytes)
	}
}

/// Formats a Unix timestamp in seconds as `YYYY-MM-DD HH:MM:SS UTC`.
fn format_unix_utc(ts: i64) -> Option<String> {
	if !(-62_167_219_200..=253_402_300_799).contains(&ts) || ts == 0 {
		return None;
	}
	let days = ts.div_euclid(86_400);
	let rem = ts.rem_euclid(86_400);
	let (year, month, day) = civil_from_days(days);
	let hour = rem / 3_600;
	let min = (rem % 3_600) / 60;
	let sec = rem % 60;
	Some(format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02} UTC"))
}

/// Converts days since `1970-01-01` to proleptic Gregorian `(year, month,
/// day)`.
const fn civil_from_days(z: i64) -> (i64, u32, u32) {
	let z = z + 719_468;
	let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
	let doe = (z - era * 146_097) as u64;
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe as i64 + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let year = if m <= 2 { y + 1 } else { y };
	(year, m as u32, d as u32)
}

/// Decodes bencode string bytes as UTF-8, falling back to Windows-1252.
fn decode_text(bytes: &[u8]) -> String {
	match std::str::from_utf8(bytes) {
		Ok(s) => s.to_owned(),
		Err(_) => WINDOWS_1252
			.decode_without_bom_handling(bytes)
			.0
			.into_owned(),
	}
}

/// Appends one [`FactRow`] to `rows`.
fn push_row(rows: &mut Vec<FactRow>, label: &str, value: impl Into<String>) {
	rows.push(FactRow { label: label.to_owned(), value: value.into() });
}

/// Returns `Some(s)` if `s` is non-empty after trimming whitespace.
fn non_empty(s: Option<&str>) -> Option<&str> {
	s.map(str::trim).filter(|t| !t.is_empty())
}

/// Truncates `s` to at most `max_chars` Unicode scalar values, appending `…`
/// when shortened.
fn truncate_chars(s: &str, max_chars: usize) -> String {
	let mut chars = s.chars();
	let prefix: String = chars.by_ref().take(max_chars).collect();
	if chars.next().is_some() {
		format!("{prefix}…")
	} else {
		prefix
	}
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::*;

	fn row<'a>(sheet: &'a FactSheet, label: &str) -> Option<&'a str> {
		sheet
			.rows
			.iter()
			.find(|r| r.label == label)
			.map(|r| r.value.as_str())
	}

	fn bstr(s: &[u8]) -> Vec<u8> {
		let mut out = format!("{}:", s.len()).into_bytes();
		out.extend_from_slice(s);
		out
	}

	#[test]
	fn sha1_matches_fips_180_4_test_vectors() {
		assert_eq!(format_hex_lower(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709",);
		assert_eq!(format_hex_lower(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d",);
		// 56-byte input exercises the 2-block padding boundary.
		assert_eq!(
			format_hex_lower(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
			"84983e441c3bd26ebaae4aa1f95129e5e54670f1",
		);
	}

	#[test]
	fn parses_multi_file_torrent_with_verified_infohash_and_preview() {
		let mut info = Vec::new();
		info.extend_from_slice(
			b"d5:filesld6:lengthi1024e4:pathl4:docs10:readme.txteed6:lengthi2048e4:pathl3:bin3:appeee4:name11:release-pkg12:piece lengthi262144e6:pieces40:",
		);
		info.extend_from_slice(&[0xaa; 20]);
		info.extend_from_slice(&[0xbb; 20]);
		info.extend_from_slice(b"7:privatei1ee");

		let mut torrent = Vec::new();
		torrent.push(b'd');
		torrent.extend_from_slice(b"8:announce");
		torrent.extend_from_slice(&bstr(b"https://tracker.example.org/announce"));
		torrent.extend_from_slice(b"13:announce-listll");
		torrent.extend_from_slice(&bstr(b"https://tracker.example.org/announce"));
		torrent.extend_from_slice(&bstr(b"https://backup1.example.org/announce"));
		torrent.extend_from_slice(b"el");
		torrent.extend_from_slice(&bstr(b"udp://backup2.example.org:6969"));
		torrent.extend_from_slice(b"ee");
		torrent.extend_from_slice(b"7:comment");
		torrent.extend_from_slice(&bstr(b"Official release archive"));
		torrent.extend_from_slice(b"10:created by");
		torrent.extend_from_slice(&bstr(b"mktorrent 1.1"));
		torrent.extend_from_slice(b"13:creation datei1704067200e"); // 2024-01-01 00:00:00 UTC
		torrent.extend_from_slice(b"4:info");
		torrent.extend_from_slice(&info);
		torrent.push(b'e');

		assert!(sniff_magic(Path::new("release.torrent"), &torrent));
		assert!(sniff_magic(Path::new("no_extension"), &torrent));

		let sheet = extract(Path::new("release.torrent"), &torrent).expect("multi-file torrent");
		assert_eq!(sheet.kind.as_deref(), Some("BitTorrent Metainfo"));
		assert_eq!(row(&sheet, "Name"), Some("release-pkg"));
		assert_eq!(row(&sheet, "Infohash"), Some("c596759f8b29769ac5ba3fc2713da9c048643db1"));
		assert_eq!(row(&sheet, "Total Size"), Some("3.1 KB"));
		assert_eq!(row(&sheet, "Files"), Some("2"));
		assert_eq!(row(&sheet, "Piece Size"), Some("256 KiB"));
		assert_eq!(row(&sheet, "Pieces"), Some("2"));
		assert_eq!(row(&sheet, "Private"), Some("Yes"));
		assert_eq!(row(&sheet, "Tracker"), Some("https://tracker.example.org/announce (+2 more)"),);
		assert_eq!(row(&sheet, "Created By"), Some("mktorrent 1.1"));
		assert_eq!(row(&sheet, "Creation Date"), Some("2024-01-01 00:00:00 UTC"));
		assert_eq!(row(&sheet, "Comment"), Some("Official release archive"));

		let preview = sheet.text_preview.as_deref().expect("multi-file preview");
		assert_eq!(preview, "docs/readme.txt (1.0 KB)\nbin/app (2.0 KB)");
	}

	#[test]
	fn parses_single_file_torrent_and_caps_preview_at_60_files() {
		// Single-file torrent
		let mut info = Vec::new();
		info.extend_from_slice(
			b"d6:lengthi1048576e4:name10:ubuntu.iso12:piece lengthi262144e6:pieces80:",
		);
		info.extend_from_slice(&[0x11; 20]);
		info.extend_from_slice(&[0x22; 20]);
		info.extend_from_slice(&[0x33; 20]);
		info.extend_from_slice(&[0x44; 20]);
		info.push(b'e');

		let mut single = Vec::new();
		single.extend_from_slice(b"d4:info");
		single.extend_from_slice(&info);
		single.push(b'e');

		assert!(sniff_magic(Path::new("ubuntu.torrent"), &single));
		let sheet = extract(Path::new("ubuntu.torrent"), &single).expect("single-file torrent");
		assert_eq!(row(&sheet, "Name"), Some("ubuntu.iso"));
		assert_eq!(row(&sheet, "Infohash"), Some("186c5a758828da5a811fa199386d31f4ae0fffda"));
		assert_eq!(row(&sheet, "Total Size"), Some("1.0 MB"));
		assert_eq!(row(&sheet, "Files"), Some("1"));
		assert_eq!(row(&sheet, "Piece Size"), Some("256 KiB"));
		assert_eq!(row(&sheet, "Pieces"), Some("4"));
		assert_eq!(sheet.text_preview, None);

		// Multi-file torrent with 65 files truncates preview to 60 + summary
		// line.
		let mut many = Vec::new();
		many.extend_from_slice(b"d4:infod5:filesl");
		for i in 0..65 {
			let fname = format!("file_{i:02}.dat");
			many.extend_from_slice(b"d6:lengthi100e4:pathl");
			many.extend_from_slice(&bstr(fname.as_bytes()));
			many.extend_from_slice(b"ee");
		}
		many.extend_from_slice(b"e4:name4:many12:piece lengthi16384e6:pieces20:");
		many.extend_from_slice(&[0x55; 20]);
		many.extend_from_slice(b"ee");

		let sheet = extract(Path::new("many.torrent"), &many).expect("65-file torrent");
		assert_eq!(row(&sheet, "Files"), Some("65"));
		let preview = sheet.text_preview.as_deref().expect("many-file preview");
		assert_eq!(preview.lines().count(), 61);
		assert!(preview.ends_with("… and 5 more"));
	}

	#[test]
	fn rejects_corrupt_truncated_and_overly_deep_bencode() {
		assert!(!sniff_magic(Path::new("a.txt"), b"hello world"));
		assert!(!sniff_magic(Path::new("a.torrent"), b"not bencode"));
		assert_eq!(extract(Path::new("empty.torrent"), b""), None);
		assert_eq!(extract(Path::new("trunc.torrent"), b"d8:announce10:http://"), None);
		assert_eq!(extract(Path::new("badint.torrent"), b"d4:infod6:lengthi01eee"), None);
		assert_eq!(extract(Path::new("negzero.torrent"), b"d4:infod6:lengthi-0eee"), None);
		// Dict without info key does not match as a torrent.
		assert_eq!(extract(Path::new("plain.bencode"), b"d3:foo3:bare"), None);

		// Nesting deeper than MAX_DEPTH (32) fails cleanly without stack
		// overflow.
		let mut deep = b"d1:x".to_vec();
		deep.extend(std::iter::repeat_n(b'l', 40));
		deep.extend(std::iter::repeat_n(b'e', 40));
		deep.push(b'e');
		assert_eq!(extract(Path::new("deep.torrent"), &deep), None);
	}
}
