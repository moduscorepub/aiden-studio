//! CSV and TSV files as tables ([`crate::format::CSV`], module `csv`).
//!
//! `CREATE VIRTUAL TABLE t USING csv('data.csv')` reads the file in place;
//! `separator=';'` (one ASCII character, or `tab`) and `header=no` override
//! what opening finds out. Rows and fields split as Import CSV splits them
//! ([`super::parse`], `"` quotes, nothing trimmed). Blank lines are skipped,
//! rows shorter than the first are padded with `NULL` and longer ones lose
//! their extra fields; empty fields are `NULL`.
//!
//! Opening reads the whole file once:
//!
//! 1. the separator: tab for `.tsv` and `.tab`, else whichever of `,`, tab, `;`
//!    and `|` splits the first lines into the most fields, alike;
//! 2. chunks: the first line end outside quotes after every [`CHUNK`] bytes,
//!    found with `memchr` over quotes and line ends;
//! 3. every chunk parsed in parallel, each field classified as an integer, a
//!    real (the literal grammar SQLite reads,
//!    [`crate::table::compare::literal`]; `007` stays text) or text, with each
//!    chunk's minimum, maximum and `NULL` count per class;
//! 4. the column types: `INTEGER` when every value is an integer, `REAL` when
//!    every value is a number, else `TEXT`. The first row names the columns
//!    unless it holds numbers where they do, or (all columns text) has an empty
//!    or repeated field.
//!
//! The statistics let filters skip chunks as they skip Parquet row groups.
//! Reading parses chunks again, as many in parallel as the pool has threads
//! ahead of where SQLite reads; the last [`CACHED`] stay decoded.
//!
//! A database block opens a large file in two steps ([`head`]): the rows in
//! about its first bytes at once, as a table of their own, then the whole
//! file on a thread of its own ([`crate::table::load`]).

use std::{
	collections::{HashSet, VecDeque},
	fmt,
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{
	ArrayRef, Float64Array, Int64Array, StringArray, UInt64Array,
	builder::{Float64Builder, Int64Builder, StringViewBuilder},
};
use arrow_schema::{DataType, Field, Fields};
use parking_lot::Mutex;
use rayon::prelude::*;
use aiden_filetype::FileType;
use aiden_thread::Qos;

use super::{ParseOptions, Row, parse};
use crate::table::{
	self, Batches, Error, Statistics, Table, compare,
	input::Input,
	load::{Head, Reading, Rest},
};

/// About how many bytes a chunk holds.
const CHUNK: u64 = 1 << 20;

/// How many decoded chunks a table keeps: enough for a reader's read-ahead
/// and the other columns' readers that follow it.
const CACHED: usize = 32;

/// How much of the start the separator and first row are read from.
const HEAD: usize = 1 << 20;

/// How many rows the separator is judged on.
const SNIFFED: usize = 50;

/// How much the chunk scan reads at a time.
const BLOCK: usize = 4 << 20;

/// The separators tried, in order of preference.
const SEPARATORS: [u8; 4] = *b",\t;|";

/// Opens the CSV file at `path`; `options` may set `separator` and
/// `header`.
///
/// # Errors
///
/// An unknown or malformed option, or the file can't be read, is UTF-16 or
/// holds no row.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	let mut separator = None;
	let mut header = None;
	for (name, value) in options {
		match name.as_str() {
			"separator" => separator = Some(separator_option(value)?),
			"header" => {
				let yes = rusqlite::vtab::parse_boolean(value).ok_or_else(|| {
					Error::Usage(aiden_i18n::tr!("csv.invalid_header", value = value))
				})?;
				header = Some(yes);
			},
			_ => {
				return Err(Error::Usage(aiden_i18n::tr!("csv.invalid_option", name = name)));
			},
		}
	}
	Ok(Arc::new(File::open(path, separator, header, u64::MAX, &Reading::default())?))
}

/// Opens the CSV file at `path` on the rows in about its first `bytes`,
/// with what reads it whole; whole when it is no longer.
///
/// # Errors
///
/// As [`open`].
pub fn head(path: &Path, bytes: u64) -> Result<Head, Error> {
	let file = File::open(path, None, None, bytes, &Reading::default())?;
	let whole = file.0.starts.last() == Some(&file.0.input.len);
	let rest = (!whole).then(|| {
		let path = path.to_owned();
		Box::new(move |reading: &Reading| {
			Ok(Arc::new(File::open(&path, None, None, u64::MAX, reading)?) as Arc<dyn Table>)
		}) as Rest
	});
	Ok(Head { table: Arc::new(file), rest })
}

/// The separator `value` names.
fn separator_option(value: &str) -> Result<u8, Error> {
	match value {
		"tab" | "\\t" => Ok(b'\t'),
		_ => match value.as_bytes() {
			[b] if b.is_ascii() && !matches!(b, b'"' | b'\n' | b'\r') => Ok(*b),
			_ => Err(Error::Usage(aiden_i18n::tr!("csv.invalid_separator", value = value))),
		},
	}
}

/// An open CSV file.
pub struct File(Arc<Inner>);

struct Inner {
	path:    PathBuf,
	input:   Input,
	options: ParseOptions,
	/// Whether the first row names the columns (and isn't data).
	header:  bool,
	types:   Vec<Class>,
	fields:  Fields,
	/// Chunk `i` is bytes `starts[i]..starts[i + 1]`.
	starts:  Vec<u64>,
	/// Each chunk's rows.
	rows:    Vec<Range<u64>>,
	/// Per column: its chunks' statistics.
	stats:   Vec<(ArrayRef, ArrayRef, UInt64Array)>,
	/// Per column: about how many bytes it decodes to.
	sizes:   Vec<u64>,
	/// The chunks decoded last, newest last.
	cache:   Mutex<VecDeque<(usize, Decoded)>>,
}

impl fmt::Debug for File {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("csv::File")
			.field("path", &self.0.path)
			.field("separator", &self.0.options.separator)
			.field("header", &self.0.header)
			.field("types", &self.0.types)
			.field("chunks", &self.0.rows.len())
			.finish_non_exhaustive()
	}
}

impl File {
	/// Reads the file at `path` as [the module](self) describes, up to the
	/// first row starting at or past byte `limit`; `separator` and
	/// `header` override what it would find. Reports to `reading` the
	/// bytes each of its two passes read (the chunk scan, then the tallies)
	/// and stops with [`Error::Interrupted`] once it says so.
	fn open(
		path: &Path,
		separator: Option<u8>,
		header: Option<bool>,
		limit: u64,
		reading: &Reading,
	) -> Result<Self, Error> {
		let _span = tracing::debug_span!("csv_open", path = %path.display()).entered();
		let io = |source| Error::Io { path: path.to_owned(), source };
		let unreadable = |reason: &str| Error::Format {
			path:   path.to_owned(),
			format: "CSV",
			source: reason.into(),
		};
		let input = Input::open(path).map_err(io)?;
		let head = input
			.bytes(0, input.len.min(HEAD as u64) as usize)
			.map_err(io)?;
		if head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) {
			return Err(unreadable(&aiden_i18n::tr!("csv.utf16")));
		}
		let start = if head.starts_with(b"\xEF\xBB\xBF") {
			3
		} else {
			0
		};
		let cut = input.len > head.len() as u64;
		let separator =
			separator.or_else(|| (FileType::from_path(path) == Some(FileType::Tsv)).then_some(b'\t'));
		let (separator, first) = sniff(&head[start..], separator, cut);
		let first = first.ok_or_else(|| unreadable(&aiden_i18n::tr!("csv.empty")))?;
		let options = ParseOptions {
			separator: Some(char::from(separator)),
			quote:     Some('"'),
			trim:      false,
		};

		reading.total(2 * (input.len.min(limit) - start as u64));
		let starts = boundaries(&input, start as u64, b'"', limit, reading).map_err(|e| match e {
			Some(e) => io(e),
			None => Error::Interrupted,
		})?;
		let width = first.len();
		let mut chunks = aiden_thread::pool(Qos::User).install(|| {
			starts
				.par_windows(2)
				.enumerate()
				.map(|(i, w)| {
					if reading.stopped() {
						return Err(Error::Interrupted);
					}
					let chunk = tally(path, &input, w[0]..w[1], &options, width, i == 0);
					reading.advance(w[1] - w[0]);
					chunk
				})
				.collect::<Result<Vec<_>, Error>>()
		})?;
		let header = header.unwrap_or_else(|| is_header(&first, &classes(&chunks, width)));
		if !header && let Some(chunk) = chunks.first_mut() {
			chunk.rows += 1;
			for (tally, field) in chunk.tallies.iter_mut().zip(&first) {
				tally.add(field);
			}
		}
		let types = classes(&chunks, width)
			.into_iter()
			.map(|class| {
				if class == Class::Null {
					Class::Text
				} else {
					class
				}
			})
			.collect::<Vec<_>>();
		let fields = types
			.iter()
			.enumerate()
			.map(|(i, class)| {
				let name = if header { first[i].as_str() } else { "" };
				Field::new(name, class.data_type(), true)
			})
			.collect::<Fields>();
		let mut rows = Vec::with_capacity(chunks.len());
		let mut row = 0;
		for chunk in &chunks {
			rows.push(row..row + chunk.rows);
			row += chunk.rows;
		}
		let stats = (0..width)
			.map(|c| statistics(&chunks, c, types[c]))
			.collect();
		let sizes = types
			.iter()
			.enumerate()
			.map(|(c, class)| match class {
				Class::Text => chunks.iter().map(|k| k.tallies[c].bytes).sum::<u64>() + row * 16,
				_ => row * 8,
			})
			.collect();
		tracing::debug!(rows = row, columns = width, chunks = rows.len(), header, "csv opened");
		Ok(Self(Arc::new(Inner {
			path: path.to_owned(),
			input,
			options,
			header,
			types,
			fields,
			starts,
			rows,
			stats,
			sizes,
			cache: Mutex::new(VecDeque::new()),
		})))
	}
}

impl Inner {
	/// Every column of chunk `chunk`, decoded.
	fn decode(&self, chunk: usize) -> Result<Decoded, Error> {
		if let Some((_, arrays)) = self.cache.lock().iter().find(|(c, _)| *c == chunk) {
			return Ok(Arc::clone(arrays));
		}
		let span = self.starts[chunk]..self.starts[chunk + 1];
		let bytes = self
			.input
			.bytes(span.start, (span.end - span.start) as usize)
			.map_err(|source| Error::Io { path: self.path.clone(), source })?;
		let rows = self.rows[chunk].end - self.rows[chunk].start;
		let mut columns = self
			.types
			.iter()
			.map(|class| Builder::new(*class, rows as usize))
			.collect::<Vec<_>>();
		let mut skip = chunk == 0 && self.header;
		let mut seen = 0_u64;
		each_row(&bytes, &self.options, |row| {
			if std::mem::take(&mut skip) {
				return;
			}
			seen += 1;
			for (c, column) in columns.iter_mut().enumerate() {
				column.push(row.get(c).unwrap_or_default());
			}
		})
		.map_err(|source| Error::Io { path: self.path.clone(), source })?;
		if seen != rows {
			return Err(Error::Changed(self.path.clone()));
		}
		let arrays = columns
			.into_iter()
			.map(Builder::finish)
			.collect::<Decoded>();
		let mut cache = self.cache.lock();
		cache.push_back((chunk, Arc::clone(&arrays)));
		if cache.len() > CACHED {
			cache.pop_front();
		}
		Ok(arrays)
	}
}

impl Table for File {
	fn path(&self) -> &Path {
		&self.0.path
	}

	fn fields(&self) -> &Fields {
		&self.0.fields
	}

	fn chunks(&self) -> &[Range<u64>] {
		&self.0.rows
	}

	fn statistics(&self, column: usize) -> Option<Statistics> {
		let (mins, maxes, nulls) = self.0.stats.get(column)?;
		Some(Statistics {
			mins:  Arc::clone(mins),
			maxes: Arc::clone(maxes),
			nulls: Some(nulls.clone()),
		})
	}

	fn size(&self, column: usize) -> u64 {
		self.0.sizes.get(column).copied().unwrap_or(0)
	}

	fn read(&self, column: usize, rows: &[Range<u64>], _batch: usize) -> Result<Batches, Error> {
		let pieces = self.0.pieces(rows)?;
		Ok(Box::new(Reader { inner: Arc::clone(&self.0), column, pieces, ready: VecDeque::new() }))
	}

	/// Decodes each chunk once for all `columns`, and copies the rows out a
	/// batch of chunks at a time, so a scattered gather never holds every
	/// chunk decoded.
	fn read_columns(&self, columns: &[usize], rows: &[Range<u64>]) -> Result<Vec<ArrayRef>, Error> {
		let mut pieces = self.0.pieces(rows)?;
		let mut parts = vec![Vec::new(); columns.len()];
		while !pieces.is_empty() {
			let batch = self.0.next_batch(&mut pieces)?;
			for (&column, parts) in columns.iter().zip(&mut parts) {
				let slices = batch
					.iter()
					.map(|(piece, decoded)| decoded[column].slice(piece.offset, piece.len))
					.collect::<Vec<_>>();
				parts.push(table::compact(table::concat(self, column, &slices)?));
			}
		}
		columns
			.iter()
			.zip(parts)
			.map(|(&column, parts)| table::concat(self, column, &parts))
			.collect()
	}
}

/// Every column of one chunk, decoded.
type Decoded = Arc<[ArrayRef]>;

/// Rows `offset..offset + len` of chunk `chunk`.
#[derive(Clone, Copy)]
struct Piece {
	chunk:  usize,
	offset: usize,
	len:    usize,
}

impl Inner {
	/// `rows` (sorted, disjoint) as pieces of chunks, in order.
	fn pieces(&self, rows: &[Range<u64>]) -> Result<VecDeque<Piece>, Error> {
		let mut pieces = VecDeque::new();
		for range in rows {
			let mut start = range.start;
			while start < range.end {
				let chunk = self.rows.partition_point(|r| r.end <= start);
				let span = self
					.rows
					.get(chunk)
					.ok_or_else(|| Error::Changed(self.path.clone()))?;
				let end = range.end.min(span.end);
				let offset = (start - span.start) as usize;
				pieces.push_back(Piece { chunk, offset, len: (end - start) as usize });
				start = end;
			}
		}
		Ok(pieces)
	}

	/// Takes the next pieces, as many as the chunks behind them fit one per
	/// pool thread, with those chunks decoded in parallel.
	fn next_batch(&self, pieces: &mut VecDeque<Piece>) -> Result<Vec<(Piece, Decoded)>, Error> {
		let pool = aiden_thread::pool(Qos::User);
		let mut chunks = Vec::new();
		let mut batch = Vec::new();
		while let Some(&piece) = pieces.front() {
			if !chunks.contains(&piece.chunk) {
				if chunks.len() == pool.current_num_threads().max(1) {
					break;
				}
				chunks.push(piece.chunk);
			}
			batch.push(piece);
			pieces.pop_front();
		}
		let decoded = pool.install(|| {
			chunks
				.par_iter()
				.map(|&chunk| self.decode(chunk).map(|columns| (chunk, columns)))
				.collect::<Result<Vec<_>, Error>>()
		})?;
		Ok(batch
			.into_iter()
			.filter_map(|piece| {
				let (_, columns) = decoded.iter().find(|(chunk, _)| *chunk == piece.chunk)?;
				Some((piece, Arc::clone(columns)))
			})
			.collect())
	}
}

/// One column's values over some pieces, the chunks behind the next ones
/// decoded in parallel ([`Inner::next_batch`]).
struct Reader {
	inner:  Arc<Inner>,
	column: usize,
	pieces: VecDeque<Piece>,
	ready:  VecDeque<Result<ArrayRef, Error>>,
}

impl Iterator for Reader {
	type Item = Result<ArrayRef, Error>;

	fn next(&mut self) -> Option<Self::Item> {
		if self.ready.is_empty() && !self.pieces.is_empty() {
			match self.inner.next_batch(&mut self.pieces) {
				Ok(batch) => self.ready.extend(
					batch
						.into_iter()
						.map(|(piece, columns)| Ok(columns[self.column].slice(piece.offset, piece.len))),
				),
				// Report the failure once; nothing after it reads.
				Err(error) => {
					self.pieces.clear();
					self.ready.push_back(Err(error));
				},
			}
		}
		self.ready.pop_front()
	}
}

/// Calls `on_row` with each non-blank row of `bytes`.
fn each_row(
	bytes: &[u8],
	options: &ParseOptions,
	mut on_row: impl FnMut(&Row<'_>),
) -> std::io::Result<()> {
	parse(bytes, options, None, &mut |_| true, |_, row| {
		if !row.is_blank() {
			on_row(row);
		}
		true
	})?;
	Ok(())
}

/// The separator (`given`, else the best of [`SEPARATORS`] on the first
/// rows of `head`) and the first row's fields under it. `cut`: `head` ends
/// before the file does, so its last row may be partial.
fn sniff(head: &[u8], given: Option<u8>, cut: bool) -> (u8, Option<Vec<String>>) {
	let rows = |separator: u8| {
		let options = ParseOptions {
			separator: Some(char::from(separator)),
			quote:     Some('"'),
			trim:      false,
		};
		let mut rows: Vec<Vec<String>> = Vec::new();
		let _ = parse(head, &options, Some(SNIFFED + 1), &mut |_| true, |_, row| {
			if !row.is_blank() {
				rows.push(row.to_vec());
			}
			true
		});
		if cut && rows.len() > 1 {
			rows.pop();
		}
		rows
	};
	let separator = given.unwrap_or_else(|| {
		// The most rows split alike, then the most fields.
		let score = |rows: &[Vec<String>]| {
			let mut counts = std::collections::HashMap::new();
			for row in rows {
				*counts.entry(row.len()).or_insert(0_usize) += 1;
			}
			counts
				.into_iter()
				.filter(|&(fields, _)| fields > 1)
				.map(|(fields, alike)| (alike, fields))
				.max()
		};
		SEPARATORS
			.into_iter()
			.filter_map(|s| score(&rows(s)).map(|score| (score, s)))
			// Earlier separators win ties.
			.rev()
			.max_by_key(|&(score, _)| score)
			.map_or(b',', |(_, s)| s)
	});
	(separator, rows(separator).into_iter().next())
}

/// Where chunks start: `start`, then the first row after every [`CHUNK`]
/// bytes; then where they end: the file's end, or the first row starting
/// at or past `limit` (a chunk ends there however short). Reports each
/// block read to `reading`; `Err(None)` once it says to stop.
fn boundaries(
	input: &Input,
	start: u64,
	quote: u8,
	limit: u64,
	reading: &Reading,
) -> Result<Vec<u64>, Option<std::io::Error>> {
	let mut starts = vec![start];
	let mut target = (start + CHUNK).min(limit);
	let mut quoted = false;
	let mut buf = vec![0; BLOCK];
	let mut pos = start;
	while pos < input.len {
		if reading.stopped() {
			return Err(None);
		}
		let n = (input.len - pos).min(BLOCK as u64) as usize;
		let block = &mut buf[..n];
		input.read_exact_at(block, pos)?;
		reading.advance(n as u64);
		let mut i = 0;
		while i < n {
			// `i..q` holds no quote, so it is all inside quotes or all out.
			let q = memchr::memchr(quote, &block[i..n]).map_or(n, |q| i + q);
			if !quoted {
				loop {
					let from = (target.saturating_sub(pos) as usize).max(i);
					let Some(end) = (from < q).then(|| line_end(&block[from..q])).flatten() else {
						break;
					};
					let next = pos + (from + end) as u64 + 1;
					starts.push(next);
					if next >= limit {
						return Ok(starts);
					}
					target = (next + CHUNK).min(limit);
				}
			}
			quoted ^= q < n;
			i = q + 1;
		}
		pos += n as u64;
	}
	if starts.len() > 1 && starts.last() == Some(&input.len) {
		starts.pop();
	}
	starts.push(input.len);
	Ok(starts)
}

/// Where the first row of `bytes` ends: at a `\n`, or a `\r` that a byte
/// other than `\n` follows.
fn line_end(bytes: &[u8]) -> Option<usize> {
	let mut from = 0;
	while let Some(at) = memchr::memchr2(b'\n', b'\r', &bytes[from..]).map(|a| from + a) {
		if bytes[at] == b'\n' || bytes.get(at + 1).is_some_and(|&b| b != b'\n') {
			return Some(at);
		}
		from = at + 1;
	}
	None
}

/// What a field reads as, ordered so a column is the greatest of its
/// fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
	/// Empty.
	#[default]
	Null,
	Integer,
	Real,
	Text,
}

impl Class {
	fn of(field: &str) -> Self {
		if field.is_empty() {
			return Self::Null;
		}
		match compare::literal(field.as_bytes()) {
			Some(l) if l.leading_zero => Self::Text,
			Some(l) if l.integer && field.trim_ascii().parse::<i64>().is_ok() => Self::Integer,
			Some(_) => Self::Real,
			None => Self::Text,
		}
	}

	const fn data_type(self) -> DataType {
		match self {
			Self::Integer => DataType::Int64,
			Self::Real => DataType::Float64,
			Self::Null | Self::Text => DataType::Utf8View,
		}
	}
}

/// What one chunk holds of one column.
#[derive(Clone, Default)]
struct Tally {
	class: Class,
	nulls: u64,
	/// The least and greatest integer fields.
	ints:  Option<(i64, i64)>,
	/// The least and greatest real (not integer) fields.
	reals: Option<(f64, f64)>,
	/// The least and greatest non-empty fields as text.
	texts: Option<(String, String)>,
	/// Bytes of non-empty fields.
	bytes: u64,
}

impl Tally {
	fn add(&mut self, field: &str) {
		let class = Class::of(field);
		self.class = self.class.max(class);
		match class {
			Class::Null => {
				self.nulls += 1;
				return;
			},
			Class::Integer => {
				if let Ok(v) = field.trim_ascii().parse::<i64>() {
					self.ints = Some(self.ints.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
				}
			},
			Class::Real => {
				if let Ok(v) = field.trim_ascii().parse::<f64>() {
					self.reals = Some(self.reals.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
				}
			},
			Class::Text => {},
		}
		self.bytes += field.len() as u64;
		match &mut self.texts {
			None => self.texts = Some((field.to_owned(), field.to_owned())),
			Some((lo, hi)) => {
				if field < lo.as_str() {
					lo.clear();
					lo.push_str(field);
				} else if field > hi.as_str() {
					hi.clear();
					hi.push_str(field);
				}
			},
		}
	}
}

/// One chunk read at open.
struct Chunk {
	rows:    u64,
	tallies: Vec<Tally>,
}

/// Parses the chunk at `span` into a [`Tally`] per column, leaving out the
/// first row when `first` (the header candidate, which
/// [`File::open`] adds back unless it is the header).
fn tally(
	path: &Path,
	input: &Input,
	span: Range<u64>,
	options: &ParseOptions,
	width: usize,
	mut first: bool,
) -> Result<Chunk, Error> {
	let io = |source| Error::Io { path: path.to_owned(), source };
	let bytes = input
		.bytes(span.start, (span.end - span.start) as usize)
		.map_err(io)?;
	let mut chunk = Chunk { rows: 0, tallies: vec![Tally::default(); width] };
	each_row(&bytes, options, |row| {
		if std::mem::take(&mut first) {
			return;
		}
		chunk.rows += 1;
		for (c, tally) in chunk.tallies.iter_mut().enumerate() {
			tally.add(row.get(c).unwrap_or_default());
		}
	})
	.map_err(io)?;
	Ok(chunk)
}

/// Each column's class over every chunk.
fn classes(chunks: &[Chunk], width: usize) -> Vec<Class> {
	(0..width)
		.map(|c| {
			chunks
				.iter()
				.map(|k| k.tallies[c].class)
				.max()
				.unwrap_or_default()
		})
		.collect()
}

/// Whether `first` names the columns of `classes`: it holds a word where
/// its column holds numbers, or, every column being text, all its fields
/// are there and distinct.
fn is_header(first: &[String], classes: &[Class]) -> bool {
	let numeric = |c: usize| matches!(classes[c], Class::Integer | Class::Real);
	if (0..first.len()).any(numeric) {
		first
			.iter()
			.enumerate()
			.any(|(c, field)| numeric(c) && Class::of(field) == Class::Text)
	} else {
		let mut seen = HashSet::new();
		first
			.iter()
			.all(|field| !field.is_empty() && seen.insert(field.as_str()))
	}
}

/// Column `column`'s statistics per chunk as `class` values.
fn statistics(chunks: &[Chunk], column: usize, class: Class) -> (ArrayRef, ArrayRef, UInt64Array) {
	let tallies = chunks.iter().map(|k| &k.tallies[column]);
	let nulls = tallies
		.clone()
		.map(|t| Some(t.nulls))
		.collect::<UInt64Array>();
	let (mins, maxes): (ArrayRef, ArrayRef) = match class {
		Class::Integer => (
			Arc::new(
				tallies
					.clone()
					.map(|t| t.ints.map(|b| b.0))
					.collect::<Int64Array>(),
			),
			Arc::new(tallies.map(|t| t.ints.map(|b| b.1)).collect::<Int64Array>()),
		),
		Class::Real => {
			// Integer fields read as reals too, and converting keeps order.
			let bounds = |t: &Tally| match (t.ints.map(|(lo, hi)| (lo as f64, hi as f64)), t.reals) {
				(Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
				(a, b) => a.or(b),
			};
			(
				Arc::new(
					tallies
						.clone()
						.map(|t| bounds(t).map(|b| b.0))
						.collect::<Float64Array>(),
				),
				Arc::new(
					tallies
						.map(|t| bounds(t).map(|b| b.1))
						.collect::<Float64Array>(),
				),
			)
		},
		Class::Null | Class::Text => (
			Arc::new(
				tallies
					.clone()
					.map(|t| t.texts.as_ref().map(|b| b.0.as_str()))
					.collect::<StringArray>(),
			),
			Arc::new(
				tallies
					.map(|t| t.texts.as_ref().map(|b| b.1.as_str()))
					.collect::<StringArray>(),
			),
		),
	};
	(mins, maxes, nulls)
}

/// One column of a chunk being decoded.
enum Builder {
	Integer(Int64Builder),
	Real(Float64Builder),
	Text(StringViewBuilder),
}

impl Builder {
	fn new(class: Class, rows: usize) -> Self {
		match class {
			Class::Integer => Self::Integer(Int64Builder::with_capacity(rows)),
			Class::Real => Self::Real(Float64Builder::with_capacity(rows)),
			Class::Null | Class::Text => Self::Text(StringViewBuilder::with_capacity(rows)),
		}
	}

	fn push(&mut self, field: &str) {
		let number = || (!field.is_empty()).then(|| field.trim_ascii());
		match self {
			Self::Integer(b) => b.append_option(number().and_then(|f| f.parse().ok())),
			Self::Real(b) => b.append_option(number().and_then(|f| f.parse().ok())),
			Self::Text(b) if field.is_empty() => b.append_null(),
			Self::Text(b) => b.append_value(field),
		}
	}

	fn finish(self) -> ArrayRef {
		match self {
			Self::Integer(mut b) => Arc::new(b.finish()),
			Self::Real(mut b) => Arc::new(b.finish()),
			Self::Text(mut b) => Arc::new(b.finish()),
		}
	}
}

#[cfg(test)]
mod tests;
