//! `SubRip` (`.srt`) and `WebVTT` (`.vtt`) subtitle files as read-only SQLite
//! virtual tables ([`crate::format::SUBTITLE`], module `subtitle`).
//!
//! `CREATE VIRTUAL TABLE subs USING subtitle('movie.srt')` parses `SubRip` and
//! `WebVTT` cues into five queryable columns (`cue`, `start`, `end`,
//! `duration_ms`, `text`), handling UTF-8 BOMs, `\r\n`/`\n`/`\r` line endings,
//! multi-line cue bodies, optional `SubRip` cue numbers, `WebVTT` cue settings,
//! and `WebVTT` `NOTE`/`STYLE`/`REGION` blocks.

use std::{
	fmt,
	fs::File,
	io::Read as _,
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{Array as _, ArrayRef, Int64Array, StringArray, UInt64Array};
use arrow_schema::{DataType, Field, Fields};

use crate::table::{Batches, Error, Statistics, Table};

/// Maximum subtitle file size read into memory (64 MiB).
const MAX_FILE_BYTES: u64 = 64 << 20;

/// Maximum upfront buffer capacity allocated from file metadata (16 MiB).
const MAX_PREALLOC_BYTES: usize = 16 << 20;

/// Maximum subtitle cues accepted in a single file.
const MAX_CUES: usize = 1_000_000;

/// Rows per chunk for statistics and pruning.
const CHUNK_ROWS: usize = 4096;

/// Format-specific error wrapped inside [`Error::Format`].
#[derive(Debug)]
struct SubtitleError(String);

impl SubtitleError {
	fn new(msg: impl Into<String>) -> Self {
		Self(msg.into())
	}
}

impl fmt::Display for SubtitleError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for SubtitleError {}

fn format_err(path: &Path, err: SubtitleError) -> Error {
	Error::Format { path: path.to_owned(), format: "Subtitle", source: Box::new(err) }
}

/// Opens a `.srt` or `.vtt` subtitle file at `path` as a [`Table`].
///
/// Takes no options.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	if let Some((name, _)) = options.first() {
		return Err(Error::Usage(format!("subtitle takes no option '{name}'")));
	}
	let _span = tracing::debug_span!("subtitle_open", path = %path.display()).entered();
	let bytes = read_file_bytes(path)?;
	let cues = parse_subtitles(&bytes).map_err(|e| format_err(path, e))?;
	Ok(Arc::new(SubtitleTable::from_cues(path, cues)))
}

fn read_file_bytes(path: &Path) -> Result<Vec<u8>, Error> {
	let io = |source| Error::Io { path: path.to_owned(), source };
	let file = File::open(path).map_err(io)?;
	let meta_len = file.metadata().map_err(io)?.len();
	if meta_len > MAX_FILE_BYTES {
		return Err(format_err(
			path,
			SubtitleError::new(format!(
				"file exceeds maximum supported size ({MAX_FILE_BYTES} bytes)"
			)),
		));
	}
	let cap = usize::try_from(meta_len)
		.unwrap_or(MAX_PREALLOC_BYTES)
		.min(MAX_PREALLOC_BYTES);
	let mut bytes = Vec::with_capacity(cap);
	file
		.take(MAX_FILE_BYTES + 1)
		.read_to_end(&mut bytes)
		.map_err(io)?;
	if bytes.len() as u64 > MAX_FILE_BYTES {
		return Err(format_err(
			path,
			SubtitleError::new(format!(
				"file exceeds maximum supported size ({MAX_FILE_BYTES} bytes)"
			)),
		));
	}
	Ok(bytes)
}

// ------------------------------------------------------------------ Table impl

struct CueRow {
	cue:         i64,
	start:       String,
	end:         String,
	duration_ms: i64,
	text:        String,
}

#[derive(Debug)]
struct SubtitleTable {
	path:    PathBuf,
	fields:  Fields,
	columns: Vec<ArrayRef>,
	chunks:  Vec<Range<u64>>,
	stats:   Vec<(ArrayRef, ArrayRef, UInt64Array)>,
	sizes:   Vec<u64>,
}

impl SubtitleTable {
	fn from_cues(path: &Path, cues: Vec<CueRow>) -> Self {
		let fields = Fields::from(vec![
			Arc::new(Field::new("cue", DataType::Int64, false)),
			Arc::new(Field::new("start", DataType::Utf8, false)),
			Arc::new(Field::new("end", DataType::Utf8, false)),
			Arc::new(Field::new("duration_ms", DataType::Int64, false)),
			Arc::new(Field::new("text", DataType::Utf8, false)),
		]);

		let num_rows = cues.len();
		let mut chunks = Vec::new();
		let mut start = 0_usize;
		while start < num_rows {
			let end = (start + CHUNK_ROWS).min(num_rows);
			chunks.push(start as u64..end as u64);
			start = end;
		}

		let mut cue_nums = Vec::with_capacity(num_rows);
		let mut starts = Vec::with_capacity(num_rows);
		let mut ends = Vec::with_capacity(num_rows);
		let mut durations = Vec::with_capacity(num_rows);
		let mut texts = Vec::with_capacity(num_rows);

		for row in cues {
			cue_nums.push(row.cue);
			starts.push(row.start);
			ends.push(row.end);
			durations.push(row.duration_ms);
			texts.push(row.text);
		}

		let cue_arr = Int64Array::from(cue_nums);
		let start_arr = StringArray::from(starts);
		let end_arr = StringArray::from(ends);
		let dur_arr = Int64Array::from(durations);
		let text_arr = StringArray::from(texts);

		let stats = vec![
			int_stats(&cue_arr, &chunks),
			string_stats(&start_arr, &chunks),
			string_stats(&end_arr, &chunks),
			int_stats(&dur_arr, &chunks),
			string_stats(&text_arr, &chunks),
		];

		let columns: Vec<ArrayRef> = vec![
			Arc::new(cue_arr),
			Arc::new(start_arr),
			Arc::new(end_arr),
			Arc::new(dur_arr),
			Arc::new(text_arr),
		];
		let sizes = columns
			.iter()
			.map(|c| c.get_array_memory_size() as u64)
			.collect();

		Self { path: path.to_owned(), fields, columns, chunks, stats, sizes }
	}
}

impl Table for SubtitleTable {
	fn path(&self) -> &Path {
		&self.path
	}

	fn fields(&self) -> &Fields {
		&self.fields
	}

	fn chunks(&self) -> &[Range<u64>] {
		&self.chunks
	}

	fn statistics(&self, column: usize) -> Option<Statistics> {
		if self.chunks.is_empty() {
			return None;
		}
		let (mins, maxes, nulls) = self.stats.get(column)?;
		Some(Statistics {
			mins:  Arc::clone(mins),
			maxes: Arc::clone(maxes),
			nulls: Some(nulls.clone()),
		})
	}

	fn size(&self, column: usize) -> u64 {
		self.sizes.get(column).copied().unwrap_or(0)
	}

	fn read(&self, column: usize, rows: &[Range<u64>], batch: usize) -> Result<Batches, Error> {
		let Some(array) = self.columns.get(column).cloned() else {
			return Err(Error::Changed(self.path.clone()));
		};
		let batch = batch.max(1);
		let mut slices = Vec::new();
		for range in rows {
			let mut start = usize::try_from(range.start).unwrap_or_else(|_| array.len());
			let end = usize::try_from(range.end)
				.unwrap_or_else(|_| array.len())
				.min(array.len());
			while start < end {
				let len = (end - start).min(batch);
				slices.push(Ok(array.slice(start, len)));
				start += len;
			}
		}
		Ok(Box::new(slices.into_iter()))
	}
}

fn int_stats(array: &Int64Array, chunks: &[Range<u64>]) -> (ArrayRef, ArrayRef, UInt64Array) {
	let mut mins = Vec::with_capacity(chunks.len());
	let mut maxes = Vec::with_capacity(chunks.len());
	let mut nulls = Vec::with_capacity(chunks.len());
	for chunk in chunks {
		let mut min: Option<i64> = None;
		let mut max: Option<i64> = None;
		let mut n = 0_u64;
		for row in chunk.start as usize..chunk.end as usize {
			if array.is_null(row) {
				n += 1;
			} else {
				let v = array.value(row);
				min = Some(min.map_or(v, |m| m.min(v)));
				max = Some(max.map_or(v, |m| m.max(v)));
			}
		}
		mins.push(min);
		maxes.push(max);
		nulls.push(n);
	}
	(Arc::new(Int64Array::from(mins)), Arc::new(Int64Array::from(maxes)), UInt64Array::from(nulls))
}

fn string_stats(array: &StringArray, chunks: &[Range<u64>]) -> (ArrayRef, ArrayRef, UInt64Array) {
	let mut mins: Vec<Option<&str>> = Vec::with_capacity(chunks.len());
	let mut maxes: Vec<Option<&str>> = Vec::with_capacity(chunks.len());
	let mut nulls = Vec::with_capacity(chunks.len());
	for chunk in chunks {
		let mut min: Option<&str> = None;
		let mut max: Option<&str> = None;
		let mut n = 0_u64;
		for row in chunk.start as usize..chunk.end as usize {
			if array.is_null(row) {
				n += 1;
			} else {
				let v = array.value(row);
				min = Some(min.map_or(v, |m| m.min(v)));
				max = Some(max.map_or(v, |m| m.max(v)));
			}
		}
		mins.push(min);
		maxes.push(max);
		nulls.push(n);
	}
	(Arc::new(StringArray::from(mins)), Arc::new(StringArray::from(maxes)), UInt64Array::from(nulls))
}

// ---------------------------------------------------------------------- Parser

fn parse_subtitles(bytes: &[u8]) -> Result<Vec<CueRow>, SubtitleError> {
	let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
	let text = std::str::from_utf8(bytes)
		.map_err(|_| SubtitleError::new("subtitle file is not valid UTF-8"))?;

	if text.trim().is_empty() {
		return Ok(Vec::new());
	}

	let lines = split_lines(text);
	let mut idx = 0_usize;

	// Skip leading blank lines to inspect the header.
	while idx < lines.len() && lines[idx].trim().is_empty() {
		idx += 1;
	}
	let is_vtt = lines.get(idx).is_some_and(|first| is_vtt_header(first));
	if is_vtt {
		// Advance past the `WEBVTT` header block (header + optional metadata
		// lines) up to the first blank line.
		while idx < lines.len() && !lines[idx].trim().is_empty() {
			idx += 1;
		}
	}

	let mut cues = Vec::new();
	let mut next_cue = 1_i64;

	while idx < lines.len() {
		while idx < lines.len() && lines[idx].trim().is_empty() {
			idx += 1;
		}
		if idx >= lines.len() {
			break;
		}
		let block_start = idx;
		while idx < lines.len() && !lines[idx].trim().is_empty() {
			idx += 1;
		}
		let block = &lines[block_start..idx];

		if is_vtt && is_vtt_non_cue_block(block[0]) {
			continue;
		}

		let parsed = if let Some((start_ms, end_ms)) = parse_timing_line(block[0]) {
			let cue_num = next_cue;
			next_cue = next_cue.saturating_add(1);
			Some((cue_num, start_ms, end_ms, &block[1..]))
		} else if block.len() >= 2
			&& let Some((start_ms, end_ms)) = parse_timing_line(block[1])
		{
			let cue_num = if !is_vtt
				&& let Ok(n) = block[0].trim().parse::<i64>()
				&& n >= 0
			{
				next_cue = n.saturating_add(1);
				n
			} else {
				let n = next_cue;
				next_cue = next_cue.saturating_add(1);
				n
			};
			Some((cue_num, start_ms, end_ms, &block[2..]))
		} else {
			None
		};

		if let Some((cue, start_ms, end_ms, body)) = parsed {
			if cues.len() >= MAX_CUES {
				return Err(SubtitleError::new("subtitle file exceeds maximum cue count"));
			}
			cues.push(CueRow {
				cue,
				start: format_timestamp_ms(start_ms),
				end: format_timestamp_ms(end_ms),
				duration_ms: end_ms.saturating_sub(start_ms) as i64,
				text: body.join("\n"),
			});
		}
	}

	if !is_vtt && cues.is_empty() {
		return Err(SubtitleError::new("no valid subtitle cues found"));
	}

	Ok(cues)
}

/// Splits `text` into lines across `\r\n`, `\n`, and `\r` endings.
fn split_lines(text: &str) -> Vec<&str> {
	let bytes = text.as_bytes();
	let mut lines = Vec::new();
	let mut start = 0_usize;
	let mut i = 0_usize;
	while i < bytes.len() {
		match bytes[i] {
			b'\n' => {
				lines.push(&text[start..i]);
				i += 1;
				start = i;
			},
			b'\r' => {
				lines.push(&text[start..i]);
				i += 1;
				if bytes.get(i) == Some(&b'\n') {
					i += 1;
				}
				start = i;
			},
			_ => i += 1,
		}
	}
	if start < bytes.len() {
		lines.push(&text[start..]);
	}
	lines
}

fn is_vtt_header(line: &str) -> bool {
	let line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
	line == "WEBVTT" || line.starts_with("WEBVTT ") || line.starts_with("WEBVTT\t")
}

fn is_vtt_non_cue_block(first_line: &str) -> bool {
	let trimmed = first_line.trim_start();
	matches_keyword(trimmed, "NOTE")
		|| matches_keyword(trimmed, "STYLE")
		|| matches_keyword(trimmed, "REGION")
}

fn matches_keyword(line: &str, keyword: &str) -> bool {
	line == keyword
		|| line
			.strip_prefix(keyword)
			.is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('\t'))
}

fn parse_timing_line(line: &str) -> Option<(u64, u64)> {
	let (left, right) = line.split_once("-->")?;
	let start_token = left.trim();
	let end_token = right
		.trim_start()
		.split(|c: char| c.is_ascii_whitespace())
		.next()?;
	let start_ms = parse_timestamp_ms(start_token)?;
	let end_ms = parse_timestamp_ms(end_token)?;
	Some((start_ms, end_ms))
}

fn parse_timestamp_ms(token: &str) -> Option<u64> {
	if token.is_empty() || !token.is_ascii() {
		return None;
	}
	let mut parts = token.split(':');
	let p0 = parts.next()?;
	let p1 = parts.next()?;
	let (hours, mins, sec_part) = if let Some(p2) = parts.next() {
		if parts.next().is_some() {
			return None;
		}
		let h = p0.parse::<u64>().ok()?;
		let m = p1.parse::<u64>().ok()?;
		if m >= 60 {
			return None;
		}
		(h, m, p2)
	} else {
		let m = p0.parse::<u64>().ok()?;
		(0_u64, m, p1)
	};

	let (secs_str, frac_opt) = match sec_part.split_once(['.', ',']) {
		Some((s, f)) => (s, Some(f)),
		None => (sec_part, None),
	};
	let secs = secs_str.parse::<u64>().ok()?;
	if secs >= 60 {
		return None;
	}
	let ms = match frac_opt {
		Some(frac) => {
			if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
				return None;
			}
			let b = frac.as_bytes();
			match b.len() {
				1 => u64::from(b[0] - b'0') * 100,
				2 => u64::from(b[0] - b'0') * 100 + u64::from(b[1] - b'0') * 10,
				_ => {
					u64::from(b[0] - b'0') * 100 + u64::from(b[1] - b'0') * 10 + u64::from(b[2] - b'0')
				},
			}
		},
		None => 0,
	};

	hours
		.checked_mul(3_600_000)?
		.checked_add(mins.checked_mul(60_000)?)?
		.checked_add(secs.checked_mul(1_000)?)?
		.checked_add(ms)
}

fn format_timestamp_ms(total_ms: u64) -> String {
	let ms = total_ms % 1_000;
	let total_secs = total_ms / 1_000;
	let secs = total_secs % 60;
	let mins = (total_secs / 60) % 60;
	let hours = total_secs / 3_600;
	format!("{hours:02}:{mins:02}:{secs:02}.{ms:03}")
}

// ---------------------------------------------------------------------- Tests

#[cfg(test)]
mod tests {
	use super::*;
	use crate::table::testing::{column, open as oracle_open, same_filters, same_sorts};

	#[test]
	fn parses_srt_with_bom_crlf_multiline_and_optional_numbers() {
		let srt = "\u{FEFF}1\r\n00:00:01,500 --> 00:00:04,250\r\nHello world!\r\nSecond \
		           line.\r\n\r\n00:01:02,500 --> 00:01:05,000 X1:0 X2:100\r\nNo cue number \
		           here\r\n\r\n10\r\n00:02:00,000 --> 00:02:01,125\r\nJump to ten\r\n";

		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("dialog.srt");
		std::fs::write(&path, srt.as_bytes()).unwrap();

		let db = oracle_open("subtitle", &path);
		assert_eq!(column::<i64>(&db, "SELECT cue FROM t"), vec![1, 2, 10]);
		assert_eq!(column::<String>(&db, "SELECT start FROM t"), vec![
			"00:00:01.500",
			"00:01:02.500",
			"00:02:00.000"
		]);
		assert_eq!(column::<String>(&db, "SELECT end FROM t"), vec![
			"00:00:04.250",
			"00:01:05.000",
			"00:02:01.125"
		]);
		assert_eq!(column::<i64>(&db, "SELECT duration_ms FROM t"), vec![2750, 2500, 1125]);
		assert_eq!(column::<String>(&db, "SELECT text FROM t"), vec![
			"Hello world!\nSecond line.",
			"No cue number here",
			"Jump to ten"
		]);

		same_filters(&db, &["duration_ms >= 2500", "cue = 10", "start >= '00:01:00.000'"]);
		same_sorts(&db, &["duration_ms DESC", "cue DESC"], &[(0, 3)]);
	}

	#[test]
	fn parses_webvtt_with_metadata_note_style_region_and_cue_settings() {
		let vtt = "WEBVTT - Sample Captions\nKind: captions\nLanguage: en\n\nSTYLE\n::cue { color: \
		           white; }\n\nREGION\nid:top\nwidth:40%\n\nNOTE This is a comment\nspanning two \
		           lines\n\nintro\n00:01.500 --> 00:03.750 align:start \
		           position:10%\nWelcome!\n\n01:02:03.5 --> 01:02:05.000 line:90%\nLine one\nLine \
		           two\n";

		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("captions.vtt");
		std::fs::write(&path, vtt.as_bytes()).unwrap();

		let db = oracle_open("subtitle", &path);
		assert_eq!(column::<i64>(&db, "SELECT cue FROM t"), vec![1, 2]);
		assert_eq!(column::<String>(&db, "SELECT start FROM t"), vec![
			"00:00:01.500",
			"01:02:03.500"
		]);
		assert_eq!(column::<String>(&db, "SELECT end FROM t"), vec!["00:00:03.750", "01:02:05.000"]);
		assert_eq!(column::<i64>(&db, "SELECT duration_ms FROM t"), vec![2250, 1500]);
		assert_eq!(column::<String>(&db, "SELECT text FROM t"), vec![
			"Welcome!",
			"Line one\nLine two"
		]);
	}

	#[test]
	fn empty_vtt_and_corrupt_subtitles_behave_safely() {
		let dir = tempfile::tempdir().unwrap();
		let write = |name: &str, bytes: &[u8]| {
			let p = dir.path().join(name);
			std::fs::write(&p, bytes).unwrap();
			p
		};

		// Empty VTT header produces a valid 0-row table with all 5 columns.
		let empty_vtt = write("empty.vtt", b"WEBVTT\n\nNOTE nothing here\n");
		let db = oracle_open("subtitle", &empty_vtt);
		assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), vec![0]);

		// Empty file also produces 0 rows.
		let empty = write("empty.srt", b"   \n");
		assert!(open(&empty, &[]).is_ok());

		// Non-UTF-8 and plain garbage text return errors without panicking.
		assert!(open(&write("bad_utf8.srt", &[0xff, 0xfe, 0x00]), &[]).is_err());
		assert!(open(&write("garbage.srt", b"just some random text\nno timestamps\n"), &[]).is_err());

		// Unknown virtual table option rejected.
		assert!(open(&empty_vtt, &[(String::from("foo"), String::from("1"))]).is_err());
	}
}
