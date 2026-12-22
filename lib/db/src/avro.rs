//! Apache Avro Object Container Files (`.avro`) as tables
//! ([`crate::format::AVRO`], module `avro`).
//!
//! `CREATE VIRTUAL TABLE t USING avro('events.avro')` reads the container file
//! header (`Obj\x01`, metadata map with `avro.schema` and `avro.codec`, 16-byte
//! sync marker) and its data blocks (`null`, `deflate`, `snappy` with trailing
//! big-endian IEEE CRC-32 verification, and `zstandard`/`zstd`), decoding
//! top-level record fields into Arrow columns served through [`crate::table`].
//! Nested records, arrays, maps and multi-type unions render as JSON text.

use std::{
	borrow::Cow,
	collections::HashMap,
	fmt::{self, Write as _},
	fs::File as OsFile,
	io::{BufRead, BufReader, ErrorKind, Read},
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{
	ArrayRef, NullArray, RecordBatch,
	builder::{
		BinaryBuilder, BooleanBuilder, FixedSizeBinaryBuilder, Float32Builder, Float64Builder,
		Int32Builder, Int64Builder, PrimitiveBuilder, StringBuilder,
	},
	types::{
		Date32Type, Decimal128Type, Time32MillisecondType, Time64MicrosecondType,
		TimestampMicrosecondType, TimestampMillisecondType,
	},
};
use arrow_schema::{DataType, Field, Fields, Schema, TimeUnit};
use flate2::read::DeflateDecoder;
use ruzstd::decoding::StreamingDecoder;
use serde_json::Value as JsonValue;

use crate::table::{Batches, Error, Statistics, Table, text};

/// Avro Object Container File magic header (`Obj` + version 1).
const MAGIC: &[u8; 4] = b"Obj\x01";

/// Length of the per-file synchronization marker in bytes.
const SYNC_LEN: usize = 16;

/// Maximum metadata map entries accepted in an OCF header.
const MAX_HEADER_ENTRIES: usize = 10_000;

/// Maximum size of a single header metadata value (16 MiB).
const MAX_HEADER_VALUE_BYTES: usize = 16 << 20;

/// Maximum compressed size of a single data block (128 MiB).
const MAX_COMPRESSED_BLOCK_BYTES: usize = 128 << 20;

/// Maximum decompressed size of a single data block (256 MiB).
const MAX_DECOMPRESSED_BLOCK_BYTES: usize = 256 << 20;

/// Maximum total decoded Arrow buffer memory per file (512 MiB).
const MAX_MEMORY_BYTES: usize = 512 << 20;

/// Maximum total rows accepted per file.
const MAX_ROWS: u64 = 50_000_000;

/// Maximum rows accepted in a single block.
const MAX_BLOCK_ROWS: u64 = 10_000_000;

/// Maximum columns accepted in a table schema.
const MAX_COLUMNS: usize = 10_000;

/// Maximum data blocks accepted in a file.
const MAX_BLOCKS: usize = 1_000_000;

/// Maximum elements accepted in a single Avro array or map value.
const MAX_COLLECTION_ITEMS: usize = 1_000_000;

/// Maximum nesting depth for schema parsing and value decoding.
const MAX_DEPTH: usize = 64;

/// Maximum byte width for a `fixed` type (16 MiB).
const MAX_FIXED_SIZE: usize = 16 << 20;

/// Opens the Avro Object Container File at `path` (it takes no options).
///
/// # Errors
///
/// An option is given, or the file can't be read as Avro.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	if let Some((name, _)) = options.first() {
		return Err(Error::Usage(aiden_i18n::tr!("table.avro_option", name = name)));
	}
	Ok(Arc::new(File::open(path)?))
}

/// An open Avro Object Container File.
#[derive(Debug)]
pub struct File {
	path:    PathBuf,
	fields:  Fields,
	batches: Vec<RecordBatch>,
	chunks:  Vec<Range<u64>>,
	sizes:   Vec<u64>,
}

/// A format-level reason an Avro file could not be read.
#[derive(Debug)]
struct AvroError(String);

impl AvroError {
	fn new(message: impl Into<String>) -> Self {
		Self(message.into())
	}
}

impl fmt::Display for AvroError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for AvroError {}

enum ReadError {
	Io(std::io::Error),
	Format(AvroError),
}

impl ReadError {
	fn into_table_error(self, path: &Path) -> Error {
		match self {
			Self::Io(source) => Error::Io { path: path.to_owned(), source },
			Self::Format(source) => format_err(path, source),
		}
	}
}

impl From<AvroError> for ReadError {
	fn from(err: AvroError) -> Self {
		Self::Format(err)
	}
}

/// Block compression codecs supported in Avro OCF files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
	Null,
	Deflate,
	Snappy,
	Zstandard,
}

impl Codec {
	fn parse(name: &str) -> Result<Self, AvroError> {
		match name {
			"null" => Ok(Self::Null),
			"deflate" => Ok(Self::Deflate),
			"snappy" => Ok(Self::Snappy),
			"zstandard" | "zstd" => Ok(Self::Zstandard),
			other => Err(AvroError::new(format!("unsupported Avro codec `{other}`"))),
		}
	}

	fn decompress(self, raw: &[u8]) -> Result<Cow<'_, [u8]>, AvroError> {
		match self {
			Self::Null => Ok(Cow::Borrowed(raw)),
			Self::Deflate => {
				let mut out = Vec::new();
				let limit = (MAX_DECOMPRESSED_BLOCK_BYTES + 1) as u64;
				DeflateDecoder::new(raw)
					.take(limit)
					.read_to_end(&mut out)
					.map_err(|e| AvroError::new(format!("invalid deflate block: {e}")))?;
				if out.len() > MAX_DECOMPRESSED_BLOCK_BYTES {
					return Err(AvroError::new("decompressed deflate block exceeds size limit"));
				}
				Ok(Cow::Owned(out))
			},
			Self::Snappy => {
				if raw.len() < 4 {
					return Err(AvroError::new("truncated snappy block (missing CRC-32 trailer)"));
				}
				let (payload, trailer) = raw.split_at(raw.len() - 4);
				let expected_crc = u32::from_be_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
				let uncompressed_len = snap::raw::decompress_len(payload)
					.map_err(|e| AvroError::new(format!("invalid snappy block length: {e}")))?;
				if uncompressed_len > MAX_DECOMPRESSED_BLOCK_BYTES {
					return Err(AvroError::new("decompressed snappy block exceeds size limit"));
				}
				let mut out = vec![0_u8; uncompressed_len];
				let written = snap::raw::Decoder::new()
					.decompress(payload, &mut out)
					.map_err(|e| AvroError::new(format!("invalid snappy block: {e}")))?;
				out.truncate(written);
				let actual_crc = crc32(&out);
				if actual_crc != expected_crc {
					return Err(AvroError::new(format!(
						"snappy block CRC-32 mismatch: expected {expected_crc:#010x}, got \
						 {actual_crc:#010x}"
					)));
				}
				Ok(Cow::Owned(out))
			},
			Self::Zstandard => {
				let decoder = StreamingDecoder::new(raw)
					.map_err(|e| AvroError::new(format!("invalid zstandard block header: {e}")))?;
				let mut out = Vec::new();
				let limit = (MAX_DECOMPRESSED_BLOCK_BYTES + 1) as u64;
				decoder
					.take(limit)
					.read_to_end(&mut out)
					.map_err(|e| AvroError::new(format!("invalid zstandard block: {e}")))?;
				if out.len() > MAX_DECOMPRESSED_BLOCK_BYTES {
					return Err(AvroError::new("decompressed zstandard block exceeds size limit"));
				}
				Ok(Cow::Owned(out))
			},
		}
	}
}

impl File {
	/// Reads the Avro Object Container File at `path`.
	///
	/// # Errors
	///
	/// The file can't be opened, isn't a valid Avro container file, uses an
	/// unsupported codec, or exceeds safety limits.
	pub fn open(path: &Path) -> Result<Self, Error> {
		let _span = tracing::debug_span!("avro_open", path = %path.display()).entered();
		let os_file =
			OsFile::open(path).map_err(|source| Error::Io { path: path.to_owned(), source })?;
		let len = os_file
			.metadata()
			.map_err(|source| Error::Io { path: path.to_owned(), source })?
			.len();
		let mut reader = BoundedReader::new(os_file, len);

		// 1. Magic bytes.
		let magic = reader
			.read_exact_array::<4>()
			.map_err(|e| e.into_table_error(path))?;
		if &magic != MAGIC {
			return Err(format_err(path, AvroError::new("missing Avro OCF magic (`Obj\\x01`)")));
		}

		// 2. Header metadata map (`map<bytes>`).
		let meta = read_header_metadata(&mut reader).map_err(|e| e.into_table_error(path))?;

		// 3. 16-byte sync marker.
		let sync_marker = reader
			.read_exact_array::<SYNC_LEN>()
			.map_err(|e| e.into_table_error(path))?;

		let schema_bytes = meta
			.get("avro.schema")
			.ok_or_else(|| format_err(path, AvroError::new("missing `avro.schema` in header")))?;
		let schema_json: JsonValue = serde_json::from_slice(schema_bytes).map_err(|e| {
			format_err(path, AvroError::new(format!("invalid `avro.schema` JSON: {e}")))
		})?;

		let codec = match meta.get("avro.codec") {
			Some(raw) => {
				let name = std::str::from_utf8(raw)
					.map_err(|_| format_err(path, AvroError::new("`avro.codec` is not valid UTF-8")))?;
				Codec::parse(name).map_err(|e| format_err(path, e))?
			},
			None => Codec::Null,
		};

		let (store, root) = parse_schema(&schema_json).map_err(|e| format_err(path, e))?;
		let (arrow_schema, plan) =
			build_table_plan(&store, &root).map_err(|e| format_err(path, e))?;
		let fields = arrow_schema.fields().clone();

		// 4. Data blocks.
		let mut batches = Vec::new();
		let mut chunks = Vec::new();
		let mut sizes = vec![0_u64; fields.len()];
		let mut total_rows = 0_u64;
		let mut total_bytes = 0_usize;
		let mut block_count = 0_usize;
		let mut scratch = String::new();

		while !reader.is_eof().map_err(|e| e.into_table_error(path))? {
			block_count += 1;
			if block_count > MAX_BLOCKS {
				return Err(format_err(path, AvroError::new("Avro block count exceeds limit")));
			}
			let raw_objects = reader.read_long().map_err(|e| e.into_table_error(path))?;
			if raw_objects < 0 {
				return Err(format_err(path, AvroError::new("negative Avro block object count")));
			}
			let object_count = raw_objects as u64;
			if object_count > MAX_BLOCK_ROWS {
				return Err(format_err(path, AvroError::new("Avro block object count exceeds limit")));
			}
			let next_total_rows = total_rows
				.checked_add(object_count)
				.filter(|&r| r <= MAX_ROWS)
				.ok_or_else(|| format_err(path, AvroError::new("Avro row count exceeds limit")))?;

			let raw_size = reader.read_long().map_err(|e| e.into_table_error(path))?;
			if raw_size < 0 {
				return Err(format_err(path, AvroError::new("negative Avro block byte size")));
			}
			let compressed_size = usize::try_from(raw_size)
				.map_err(|_| format_err(path, AvroError::new("Avro block byte size overflow")))?;
			let compressed = reader
				.read_exact_vec(compressed_size, MAX_COMPRESSED_BLOCK_BYTES)
				.map_err(|e| e.into_table_error(path))?;

			let block_sync = reader
				.read_exact_array::<SYNC_LEN>()
				.map_err(|e| e.into_table_error(path))?;
			if block_sync != sync_marker {
				return Err(format_err(path, AvroError::new("Avro block sync marker mismatch")));
			}

			if object_count == 0 {
				continue;
			}

			let decompressed = codec
				.decompress(&compressed)
				.map_err(|e| format_err(path, e))?;
			let batch = decode_block(
				&store,
				&arrow_schema,
				&plan,
				&decompressed,
				object_count as usize,
				&mut scratch,
			)
			.map_err(|e| format_err(path, e))?;

			let batch_bytes = batch
				.columns()
				.iter()
				.map(|c| c.get_array_memory_size())
				.try_fold(0_usize, usize::checked_add)
				.ok_or_else(|| format_err(path, AvroError::new("Avro memory size overflow")))?;
			total_bytes = total_bytes
				.checked_add(batch_bytes)
				.filter(|&b| b <= MAX_MEMORY_BYTES)
				.ok_or_else(|| {
					format_err(path, AvroError::new("Avro decoded size exceeds memory limit"))
				})?;
			for (size, column) in sizes.iter_mut().zip(batch.columns()) {
				*size = size.saturating_add(column.get_array_memory_size() as u64);
			}
			chunks.push(total_rows..next_total_rows);
			batches.push(batch);
			total_rows = next_total_rows;
		}

		tracing::debug!(
			rows = total_rows,
			columns = fields.len(),
			blocks = batches.len(),
			?codec,
			"avro opened"
		);

		Ok(Self { path: path.to_owned(), fields, batches, chunks, sizes })
	}
}

impl Table for File {
	fn path(&self) -> &Path {
		&self.path
	}

	fn fields(&self) -> &Fields {
		&self.fields
	}

	fn chunks(&self) -> &[Range<u64>] {
		&self.chunks
	}

	fn statistics(&self, _column: usize) -> Option<Statistics> {
		None
	}

	fn size(&self, column: usize) -> u64 {
		self.sizes.get(column).copied().unwrap_or(0)
	}

	fn read(&self, column: usize, rows: &[Range<u64>], _batch: usize) -> Result<Batches, Error> {
		if column >= self.fields.len() {
			return Err(Error::Changed(self.path.clone()));
		}
		let mut slices = Vec::new();
		for range in rows {
			let mut start = range.start;
			while start < range.end {
				let chunk = self.chunks.partition_point(|c| c.end <= start);
				let span = self
					.chunks
					.get(chunk)
					.ok_or_else(|| Error::Changed(self.path.clone()))?;
				if start < span.start {
					return Err(Error::Changed(self.path.clone()));
				}
				let end = range.end.min(span.end);
				let offset = (start - span.start) as usize;
				let len = (end - start) as usize;
				slices.push(Ok(self.batches[chunk].column(column).slice(offset, len)));
				start = end;
			}
		}
		Ok(Box::new(slices.into_iter()))
	}
}

fn format_err(path: &Path, source: AvroError) -> Error {
	Error::Format { path: path.to_owned(), format: "Avro", source: Box::new(source) }
}

// ---------------------------------------------------------------------------
// Bounded stream reader (for OCF header and block framing)
// ---------------------------------------------------------------------------

struct BoundedReader {
	inner: BufReader<OsFile>,
	pos:   u64,
	len:   u64,
}

impl BoundedReader {
	fn new(file: OsFile, len: u64) -> Self {
		Self { inner: BufReader::new(file), pos: 0, len }
	}

	const fn remaining(&self) -> u64 {
		self.len.saturating_sub(self.pos)
	}

	fn is_eof(&mut self) -> Result<bool, ReadError> {
		self
			.inner
			.fill_buf()
			.map(|buf| buf.is_empty())
			.map_err(ReadError::Io)
	}

	fn read_u8(&mut self) -> Result<u8, ReadError> {
		let [b] = self.read_exact_array::<1>()?;
		Ok(b)
	}

	fn read_exact_array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
		if self.remaining() < N as u64 {
			return Err(ReadError::Format(AvroError::new("unexpected end of Avro file")));
		}
		let mut buf = [0_u8; N];
		self.inner.read_exact(&mut buf).map_err(|e| {
			if e.kind() == ErrorKind::UnexpectedEof {
				ReadError::Format(AvroError::new("unexpected end of Avro file"))
			} else {
				ReadError::Io(e)
			}
		})?;
		self.pos += N as u64;
		Ok(buf)
	}

	fn read_exact_vec(&mut self, n: usize, max: usize) -> Result<Vec<u8>, ReadError> {
		if n > max {
			return Err(ReadError::Format(AvroError::new("Avro payload exceeds size limit")));
		}
		if (n as u64) > self.remaining() {
			return Err(ReadError::Format(AvroError::new("unexpected end of Avro file")));
		}
		let mut buf = vec![0_u8; n];
		self.inner.read_exact(&mut buf).map_err(|e| {
			if e.kind() == ErrorKind::UnexpectedEof {
				ReadError::Format(AvroError::new("unexpected end of Avro file"))
			} else {
				ReadError::Io(e)
			}
		})?;
		self.pos += n as u64;
		Ok(buf)
	}

	fn read_long(&mut self) -> Result<i64, ReadError> {
		let mut value = 0_u64;
		let mut shift = 0_u32;
		loop {
			let b = self.read_u8()?;
			if shift == 63 && b > 1 {
				return Err(ReadError::Format(AvroError::new("Avro varint overflow")));
			}
			value |= u64::from(b & 0x7f) << shift;
			if b & 0x80 == 0 {
				return Ok(unzigzag(value));
			}
			shift += 7;
			if shift > 63 {
				return Err(ReadError::Format(AvroError::new("Avro varint overflow")));
			}
		}
	}

	fn read_bytes(&mut self, max: usize) -> Result<Vec<u8>, ReadError> {
		let len = self.read_long()?;
		if len < 0 {
			return Err(ReadError::Format(AvroError::new("negative Avro byte length")));
		}
		let len = usize::try_from(len)
			.map_err(|_| ReadError::Format(AvroError::new("Avro byte length overflow")))?;
		self.read_exact_vec(len, max)
	}

	fn read_string(&mut self, max: usize) -> Result<String, ReadError> {
		let bytes = self.read_bytes(max)?;
		String::from_utf8(bytes)
			.map_err(|_| ReadError::Format(AvroError::new("invalid UTF-8 in Avro header string")))
	}
}

/// Reads the Avro OCF header metadata map (`map<bytes>`).
fn read_header_metadata(reader: &mut BoundedReader) -> Result<HashMap<String, Vec<u8>>, ReadError> {
	let mut map = HashMap::new();
	let mut total = 0_usize;
	loop {
		let count = reader.read_long()?;
		if count == 0 {
			break;
		}
		let entries = if count < 0 {
			let byte_size = reader.read_long()?;
			if byte_size < 0 || (byte_size as u64) > reader.remaining() {
				return Err(ReadError::Format(AvroError::new("invalid Avro header map block size")));
			}
			count.unsigned_abs()
		} else {
			count as u64
		};
		let entries = usize::try_from(entries)
			.ok()
			.filter(|&n| total.saturating_add(n) <= MAX_HEADER_ENTRIES)
			.ok_or_else(|| {
				ReadError::Format(AvroError::new("too many Avro header metadata entries"))
			})?;
		for _ in 0..entries {
			let key = reader.read_string(MAX_HEADER_VALUE_BYTES)?;
			let value = reader.read_bytes(MAX_HEADER_VALUE_BYTES)?;
			map.insert(key, value);
			total += 1;
		}
	}
	Ok(map)
}

const fn unzigzag(u: u64) -> i64 {
	((u >> 1) as i64) ^ ((u & 1) as i64).wrapping_neg()
}

// ---------------------------------------------------------------------------
// Slice cursor (for decoding a decompressed data block)
// ---------------------------------------------------------------------------

struct Cursor<'a> {
	bytes: &'a [u8],
	pos:   usize,
}

impl<'a> Cursor<'a> {
	const fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, pos: 0 }
	}

	const fn remaining(&self) -> usize {
		self.bytes.len() - self.pos
	}

	fn read_u8(&mut self) -> Result<u8, AvroError> {
		let byte = *self
			.bytes
			.get(self.pos)
			.ok_or_else(|| AvroError::new("unexpected end of Avro data block"))?;
		self.pos += 1;
		Ok(byte)
	}

	fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], AvroError> {
		let slice = self.read_slice(N)?;
		let mut out = [0_u8; N];
		out.copy_from_slice(slice);
		Ok(out)
	}

	fn read_slice(&mut self, len: usize) -> Result<&'a [u8], AvroError> {
		let end = self
			.pos
			.checked_add(len)
			.filter(|&e| e <= self.bytes.len())
			.ok_or_else(|| AvroError::new("unexpected end of Avro data block"))?;
		let slice = &self.bytes[self.pos..end];
		self.pos = end;
		Ok(slice)
	}

	fn read_bool(&mut self) -> Result<bool, AvroError> {
		match self.read_u8()? {
			0 => Ok(false),
			1 => Ok(true),
			other => Err(AvroError::new(format!("invalid Avro boolean byte {other:#04x}"))),
		}
	}

	fn read_long(&mut self) -> Result<i64, AvroError> {
		let mut value = 0_u64;
		let mut shift = 0_u32;
		loop {
			let b = self.read_u8()?;
			if shift == 63 && b > 1 {
				return Err(AvroError::new("Avro varint overflow"));
			}
			value |= u64::from(b & 0x7f) << shift;
			if b & 0x80 == 0 {
				return Ok(unzigzag(value));
			}
			shift += 7;
			if shift > 63 {
				return Err(AvroError::new("Avro varint overflow"));
			}
		}
	}

	fn read_int(&mut self) -> Result<i32, AvroError> {
		let value = self.read_long()?;
		i32::try_from(value).map_err(|_| AvroError::new("Avro int out of 32-bit range"))
	}

	fn read_float(&mut self) -> Result<f32, AvroError> {
		Ok(f32::from_le_bytes(self.read_exact::<4>()?))
	}

	fn read_double(&mut self) -> Result<f64, AvroError> {
		Ok(f64::from_le_bytes(self.read_exact::<8>()?))
	}

	fn read_bytes(&mut self) -> Result<&'a [u8], AvroError> {
		let len = self.read_long()?;
		if len < 0 {
			return Err(AvroError::new("negative Avro byte length"));
		}
		let len = usize::try_from(len).map_err(|_| AvroError::new("Avro byte length overflow"))?;
		self.read_slice(len)
	}

	fn read_str(&mut self) -> Result<&'a str, AvroError> {
		let bytes = self.read_bytes()?;
		std::str::from_utf8(bytes).map_err(|_| AvroError::new("invalid UTF-8 in Avro string"))
	}

	/// Reads the next block header of an Avro array or map, returning `None`
	/// on the terminating `0` count.
	fn read_block_count(&mut self) -> Result<Option<u64>, AvroError> {
		let count = self.read_long()?;
		if count == 0 {
			return Ok(None);
		}
		if count < 0 {
			let byte_size = self.read_long()?;
			if byte_size < 0 || (byte_size as u64) > self.remaining() as u64 {
				return Err(AvroError::new("invalid Avro collection block byte size"));
			}
			Ok(Some(count.unsigned_abs()))
		} else {
			Ok(Some(count as u64))
		}
	}
}

// ---------------------------------------------------------------------------
// Avro JSON schema parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RecordField {
	name: String,
	ty:   AvroType,
}

#[derive(Clone, Debug)]
enum AvroType {
	Null,
	Boolean,
	Int,
	Date,
	TimeMillis,
	Long,
	TimeMicros,
	TimestampMillis,
	TimestampMicros,
	LocalTimestampMillis,
	LocalTimestampMicros,
	Float,
	Double,
	Bytes,
	String,
	Decimal { precision: u8, scale: i8, fixed_size: Option<usize> },
	Fixed(usize),
	Enum(Vec<String>),
	Array(Box<Self>),
	Map(Box<Self>),
	Union(Vec<Self>),
	Record(Vec<RecordField>),
	NamedRef(usize),
}

#[derive(Default)]
struct SchemaStore {
	types: Vec<AvroType>,
}

impl SchemaStore {
	fn resolve<'a>(&'a self, mut ty: &'a AvroType) -> Result<&'a AvroType, AvroError> {
		for _ in 0..MAX_DEPTH {
			match ty {
				AvroType::NamedRef(id) => {
					ty = self
						.types
						.get(*id)
						.ok_or_else(|| AvroError::new("invalid Avro schema type reference"))?;
				},
				other => return Ok(other),
			}
		}
		Err(AvroError::new("cyclic Avro schema type reference"))
	}
}

struct SchemaParser {
	store: SchemaStore,
	names: HashMap<String, usize>,
}

fn parse_schema(json: &JsonValue) -> Result<(SchemaStore, AvroType), AvroError> {
	let mut parser = SchemaParser { store: SchemaStore::default(), names: HashMap::new() };
	let root = parser.parse_type(json, None, 0)?;
	Ok((parser.store, root))
}

impl SchemaParser {
	fn lookup(&self, name: &str, enclosing_ns: Option<&str>) -> Option<usize> {
		if name.contains('.') {
			return self.names.get(name).copied();
		}
		if let Some(ns) = enclosing_ns
			&& let Some(&id) = self.names.get(&format!("{ns}.{name}"))
		{
			return Some(id);
		}
		self.names.get(name).copied()
	}

	fn register_aliases(
		&mut self,
		obj: &serde_json::Map<String, JsonValue>,
		ns: Option<&str>,
		id: usize,
	) {
		if let Some(aliases) = obj.get("aliases").and_then(JsonValue::as_array) {
			for alias in aliases.iter().filter_map(JsonValue::as_str) {
				let (full, _) = resolve_fullname(alias, None, ns);
				self.names.entry(full).or_insert(id);
			}
		}
	}

	fn parse_type(
		&mut self,
		json: &JsonValue,
		enclosing_ns: Option<&str>,
		depth: usize,
	) -> Result<AvroType, AvroError> {
		if depth > MAX_DEPTH {
			return Err(AvroError::new("Avro schema nesting exceeds depth limit"));
		}
		match json {
			JsonValue::String(name) => self.parse_named_or_primitive(name, enclosing_ns),
			JsonValue::Array(items) => {
				if items.is_empty() {
					return Err(AvroError::new("Avro union schema must not be empty"));
				}
				let mut branches = Vec::with_capacity(items.len());
				for item in items {
					let branch = self.parse_type(item, enclosing_ns, depth + 1)?;
					if matches!(branch, AvroType::Union(_)) {
						return Err(AvroError::new("Avro union may not directly contain another union"));
					}
					branches.push(branch);
				}
				Ok(AvroType::Union(branches))
			},
			JsonValue::Object(obj) => self.parse_object(obj, enclosing_ns, depth),
			_ => Err(AvroError::new("Avro schema must be a string, array, or object")),
		}
	}

	fn parse_named_or_primitive(
		&self,
		name: &str,
		enclosing_ns: Option<&str>,
	) -> Result<AvroType, AvroError> {
		Ok(match name {
			"null" => AvroType::Null,
			"boolean" => AvroType::Boolean,
			"int" => AvroType::Int,
			"long" => AvroType::Long,
			"float" => AvroType::Float,
			"double" => AvroType::Double,
			"bytes" => AvroType::Bytes,
			"string" => AvroType::String,
			other => {
				let id = self
					.lookup(other, enclosing_ns)
					.ok_or_else(|| AvroError::new(format!("unknown Avro type `{other}`")))?;
				AvroType::NamedRef(id)
			},
		})
	}

	fn parse_object(
		&mut self,
		obj: &serde_json::Map<String, JsonValue>,
		enclosing_ns: Option<&str>,
		depth: usize,
	) -> Result<AvroType, AvroError> {
		let type_name = obj
			.get("type")
			.and_then(JsonValue::as_str)
			.ok_or_else(|| AvroError::new("Avro schema object missing string `type`"))?;
		let logical = obj.get("logicalType").and_then(JsonValue::as_str);

		match type_name {
			"null" => Ok(AvroType::Null),
			"boolean" => Ok(AvroType::Boolean),
			"int" => Ok(match logical {
				Some("date") => AvroType::Date,
				Some("time-millis") => AvroType::TimeMillis,
				_ => AvroType::Int,
			}),
			"long" => Ok(match logical {
				Some("time-micros") => AvroType::TimeMicros,
				Some("timestamp-millis") => AvroType::TimestampMillis,
				Some("timestamp-micros") => AvroType::TimestampMicros,
				Some("local-timestamp-millis") => AvroType::LocalTimestampMillis,
				Some("local-timestamp-micros") => AvroType::LocalTimestampMicros,
				_ => AvroType::Long,
			}),
			"float" => Ok(AvroType::Float),
			"double" => Ok(AvroType::Double),
			"string" => Ok(AvroType::String),
			"bytes" => {
				if logical == Some("decimal")
					&& let Some((precision, scale)) = parse_decimal_params(obj)
				{
					return Ok(AvroType::Decimal { precision, scale, fixed_size: None });
				}
				Ok(AvroType::Bytes)
			},
			"fixed" => {
				let name = required_str(obj, "name")?;
				let raw_size = obj
					.get("size")
					.and_then(JsonValue::as_u64)
					.ok_or_else(|| AvroError::new("Avro fixed schema missing non-negative `size`"))?;
				let size = usize::try_from(raw_size)
					.ok()
					.filter(|&s| s <= MAX_FIXED_SIZE)
					.ok_or_else(|| AvroError::new("Avro fixed size exceeds limit"))?;
				let explicit_ns = obj.get("namespace").and_then(JsonValue::as_str);
				let (fullname, child_ns) = resolve_fullname(name, explicit_ns, enclosing_ns);
				let ty = if logical == Some("decimal")
					&& size <= 16
					&& let Some((precision, scale)) = parse_decimal_params(obj)
				{
					AvroType::Decimal { precision, scale, fixed_size: Some(size) }
				} else {
					AvroType::Fixed(size)
				};
				let id = self.store.types.len();
				self.store.types.push(ty);
				self.names.insert(fullname, id);
				self.register_aliases(obj, child_ns.as_deref(), id);
				Ok(AvroType::NamedRef(id))
			},
			"enum" => {
				let name = required_str(obj, "name")?;
				let raw_symbols = obj
					.get("symbols")
					.and_then(JsonValue::as_array)
					.ok_or_else(|| AvroError::new("Avro enum schema missing `symbols` array"))?;
				let mut symbols = Vec::with_capacity(raw_symbols.len());
				for sym in raw_symbols {
					let s = sym
						.as_str()
						.ok_or_else(|| AvroError::new("Avro enum symbol must be a string"))?;
					symbols.push(s.to_owned());
				}
				let explicit_ns = obj.get("namespace").and_then(JsonValue::as_str);
				let (fullname, child_ns) = resolve_fullname(name, explicit_ns, enclosing_ns);
				let id = self.store.types.len();
				self.store.types.push(AvroType::Enum(symbols));
				self.names.insert(fullname, id);
				self.register_aliases(obj, child_ns.as_deref(), id);
				Ok(AvroType::NamedRef(id))
			},
			"array" => {
				let items_json = obj
					.get("items")
					.ok_or_else(|| AvroError::new("Avro array schema missing `items`"))?;
				let items = self.parse_type(items_json, enclosing_ns, depth + 1)?;
				Ok(AvroType::Array(Box::new(items)))
			},
			"map" => {
				let values_json = obj
					.get("values")
					.ok_or_else(|| AvroError::new("Avro map schema missing `values`"))?;
				let values = self.parse_type(values_json, enclosing_ns, depth + 1)?;
				Ok(AvroType::Map(Box::new(values)))
			},
			"record" | "error" => {
				let name = required_str(obj, "name")?;
				let raw_fields = obj
					.get("fields")
					.and_then(JsonValue::as_array)
					.ok_or_else(|| AvroError::new("Avro record schema missing `fields` array"))?;
				if raw_fields.len() > MAX_COLUMNS {
					return Err(AvroError::new("Avro record has too many fields"));
				}
				let explicit_ns = obj.get("namespace").and_then(JsonValue::as_str);
				let (fullname, child_ns) = resolve_fullname(name, explicit_ns, enclosing_ns);
				// Reserve slot before parsing fields so self-recursive records
				// resolve.
				let id = self.store.types.len();
				self.store.types.push(AvroType::Null);
				self.names.insert(fullname, id);
				self.register_aliases(obj, child_ns.as_deref(), id);

				let mut fields = Vec::with_capacity(raw_fields.len());
				for field_val in raw_fields {
					let field_obj = field_val
						.as_object()
						.ok_or_else(|| AvroError::new("Avro record field must be an object"))?;
					let field_name = required_str(field_obj, "name")?;
					let field_type_json = field_obj
						.get("type")
						.ok_or_else(|| AvroError::new("Avro record field missing `type`"))?;
					let field_ty = self.parse_type(field_type_json, child_ns.as_deref(), depth + 1)?;
					fields.push(RecordField { name: field_name.to_owned(), ty: field_ty });
				}
				self.store.types[id] = AvroType::Record(fields);
				Ok(AvroType::NamedRef(id))
			},
			other => self.parse_named_or_primitive(other, enclosing_ns),
		}
	}
}

fn required_str<'a>(
	obj: &'a serde_json::Map<String, JsonValue>,
	key: &str,
) -> Result<&'a str, AvroError> {
	obj.get(key)
		.and_then(JsonValue::as_str)
		.filter(|s| !s.is_empty())
		.ok_or_else(|| AvroError::new(format!("Avro schema missing `{key}`")))
}

fn resolve_fullname(
	name: &str,
	explicit_ns: Option<&str>,
	enclosing_ns: Option<&str>,
) -> (String, Option<String>) {
	if let Some((ns, _)) = name.rsplit_once('.') {
		let child_ns = (!ns.is_empty()).then(|| ns.to_owned());
		return (name.to_owned(), child_ns);
	}
	let ns = match explicit_ns {
		Some("") => None,
		Some(ns) => Some(ns),
		None => enclosing_ns,
	};
	match ns {
		Some(ns) if !ns.is_empty() => (format!("{ns}.{name}"), Some(ns.to_owned())),
		_ => (name.to_owned(), None),
	}
}

fn parse_decimal_params(obj: &serde_json::Map<String, JsonValue>) -> Option<(u8, i8)> {
	let precision = obj.get("precision")?.as_u64()?;
	let scale = obj.get("scale").and_then(JsonValue::as_u64).unwrap_or(0);
	if (1..=38).contains(&precision) && scale <= precision {
		Some((precision as u8, scale as i8))
	} else {
		None
	}
}

// ---------------------------------------------------------------------------
// Table schema planning & block decoding into Arrow columns
// ---------------------------------------------------------------------------

struct TablePlan {
	columns: Vec<ColumnPlan>,
}

struct ColumnPlan {
	decode: ColumnDecode,
	kind:   ColumnKind,
}

enum ColumnDecode {
	Direct(AvroType),
	/// 2-branch nullable union (`["null", T]` or `[T, "null"]`).
	Nullable {
		null_branch: i32,
		inner:       AvroType,
	},
}

#[derive(Clone)]
enum ColumnKind {
	Null,
	Boolean,
	Int32,
	Date32,
	Time32Millisecond,
	Int64,
	Time64Microsecond,
	TimestampMillisecond(Option<Arc<str>>),
	TimestampMicrosecond(Option<Arc<str>>),
	Float32,
	Float64,
	Binary,
	FixedSizeBinary(i32),
	Decimal128(u8, i8),
	Utf8,
}

impl ColumnKind {
	fn data_type(&self) -> DataType {
		match self {
			Self::Null => DataType::Null,
			Self::Boolean => DataType::Boolean,
			Self::Int32 => DataType::Int32,
			Self::Date32 => DataType::Date32,
			Self::Time32Millisecond => DataType::Time32(TimeUnit::Millisecond),
			Self::Int64 => DataType::Int64,
			Self::Time64Microsecond => DataType::Time64(TimeUnit::Microsecond),
			Self::TimestampMillisecond(tz) => DataType::Timestamp(TimeUnit::Millisecond, tz.clone()),
			Self::TimestampMicrosecond(tz) => DataType::Timestamp(TimeUnit::Microsecond, tz.clone()),
			Self::Float32 => DataType::Float32,
			Self::Float64 => DataType::Float64,
			Self::Binary => DataType::Binary,
			Self::FixedSizeBinary(len) => DataType::FixedSizeBinary(*len),
			Self::Decimal128(p, s) => DataType::Decimal128(*p, *s),
			Self::Utf8 => DataType::Utf8,
		}
	}

	fn builder(&self, cap: usize) -> ColumnBuilder {
		let cap = cap.min(4096);
		match self {
			Self::Null => ColumnBuilder::Null(0),
			Self::Boolean => ColumnBuilder::Boolean(BooleanBuilder::with_capacity(cap)),
			Self::Int32 => ColumnBuilder::Int32(Int32Builder::with_capacity(cap)),
			Self::Date32 => ColumnBuilder::Date32(PrimitiveBuilder::<Date32Type>::with_capacity(cap)),
			Self::Time32Millisecond => ColumnBuilder::Time32Millisecond(PrimitiveBuilder::<
				Time32MillisecondType,
			>::with_capacity(cap)),
			Self::Int64 => ColumnBuilder::Int64(Int64Builder::with_capacity(cap)),
			Self::Time64Microsecond => ColumnBuilder::Time64Microsecond(PrimitiveBuilder::<
				Time64MicrosecondType,
			>::with_capacity(cap)),
			Self::TimestampMillisecond(tz) => ColumnBuilder::TimestampMillisecond(
				PrimitiveBuilder::<TimestampMillisecondType>::with_capacity(cap),
				tz.clone(),
			),
			Self::TimestampMicrosecond(tz) => ColumnBuilder::TimestampMicrosecond(
				PrimitiveBuilder::<TimestampMicrosecondType>::with_capacity(cap),
				tz.clone(),
			),
			Self::Float32 => ColumnBuilder::Float32(Float32Builder::with_capacity(cap)),
			Self::Float64 => ColumnBuilder::Float64(Float64Builder::with_capacity(cap)),
			Self::Binary => ColumnBuilder::Binary(BinaryBuilder::with_capacity(cap, cap * 8)),
			Self::FixedSizeBinary(len) => {
				ColumnBuilder::FixedSizeBinary(FixedSizeBinaryBuilder::with_capacity(cap, *len))
			},
			Self::Decimal128(p, s) => ColumnBuilder::Decimal128(
				PrimitiveBuilder::<Decimal128Type>::with_capacity(cap),
				*p,
				*s,
			),
			Self::Utf8 => ColumnBuilder::Utf8(StringBuilder::with_capacity(cap, cap * 16)),
		}
	}
}

fn build_table_plan(
	store: &SchemaStore,
	root: &AvroType,
) -> Result<(Arc<Schema>, TablePlan), AvroError> {
	let resolved = store.resolve(root)?;
	let pairs: Vec<(String, AvroType)> = match resolved {
		AvroType::Record(fields) => {
			if fields.is_empty() {
				return Err(AvroError::new("Avro record schema has no fields"));
			}
			fields
				.iter()
				.map(|f| (f.name.clone(), f.ty.clone()))
				.collect()
		},
		_ => vec![(String::from("value"), root.clone())],
	};

	let mut arrow_fields = Vec::with_capacity(pairs.len());
	let mut columns = Vec::with_capacity(pairs.len());
	for (name, ty) in pairs {
		let (decode, kind, nullable) = plan_column(store, &ty)?;
		arrow_fields.push(Field::new(name, kind.data_type(), nullable));
		columns.push(ColumnPlan { decode, kind });
	}
	Ok((Arc::new(Schema::new(arrow_fields)), TablePlan { columns }))
}

fn plan_column(
	store: &SchemaStore,
	ty: &AvroType,
) -> Result<(ColumnDecode, ColumnKind, bool), AvroError> {
	let resolved = store.resolve(ty)?;
	if let AvroType::Union(branches) = resolved {
		if branches.len() == 2 {
			let b0_null = matches!(store.resolve(&branches[0])?, AvroType::Null);
			let b1_null = matches!(store.resolve(&branches[1])?, AvroType::Null);
			if b0_null && !b1_null {
				let inner = branches[1].clone();
				let kind = column_kind_of(store, &inner)?;
				return Ok((ColumnDecode::Nullable { null_branch: 0, inner }, kind, true));
			}
			if b1_null && !b0_null {
				let inner = branches[0].clone();
				let kind = column_kind_of(store, &inner)?;
				return Ok((ColumnDecode::Nullable { null_branch: 1, inner }, kind, true));
			}
		}
		let has_null = branches
			.iter()
			.any(|b| matches!(store.resolve(b), Ok(AvroType::Null)));
		return Ok((ColumnDecode::Direct(ty.clone()), ColumnKind::Utf8, has_null));
	}
	let kind = column_kind_of(store, resolved)?;
	let nullable = matches!(resolved, AvroType::Null);
	Ok((ColumnDecode::Direct(ty.clone()), kind, nullable))
}

fn column_kind_of(store: &SchemaStore, ty: &AvroType) -> Result<ColumnKind, AvroError> {
	let utc: Arc<str> = Arc::from("UTC");
	Ok(match store.resolve(ty)? {
		AvroType::Null => ColumnKind::Null,
		AvroType::Boolean => ColumnKind::Boolean,
		AvroType::Int => ColumnKind::Int32,
		AvroType::Date => ColumnKind::Date32,
		AvroType::TimeMillis => ColumnKind::Time32Millisecond,
		AvroType::Long => ColumnKind::Int64,
		AvroType::TimeMicros => ColumnKind::Time64Microsecond,
		AvroType::TimestampMillis => ColumnKind::TimestampMillisecond(Some(utc)),
		AvroType::TimestampMicros => ColumnKind::TimestampMicrosecond(Some(utc)),
		AvroType::LocalTimestampMillis => ColumnKind::TimestampMillisecond(None),
		AvroType::LocalTimestampMicros => ColumnKind::TimestampMicrosecond(None),
		AvroType::Float => ColumnKind::Float32,
		AvroType::Double => ColumnKind::Float64,
		AvroType::Bytes => ColumnKind::Binary,
		AvroType::Fixed(size) => {
			i32::try_from(*size).map_or(ColumnKind::Binary, ColumnKind::FixedSizeBinary)
		},
		AvroType::Decimal { precision, scale, .. } => ColumnKind::Decimal128(*precision, *scale),
		AvroType::String
		| AvroType::Enum(_)
		| AvroType::Array(_)
		| AvroType::Map(_)
		| AvroType::Record(_)
		| AvroType::Union(_) => ColumnKind::Utf8,
		AvroType::NamedRef(_) => unreachable!("resolved above"),
	})
}

enum ColumnBuilder {
	Null(usize),
	Boolean(BooleanBuilder),
	Int32(Int32Builder),
	Date32(PrimitiveBuilder<Date32Type>),
	Time32Millisecond(PrimitiveBuilder<Time32MillisecondType>),
	Int64(Int64Builder),
	Time64Microsecond(PrimitiveBuilder<Time64MicrosecondType>),
	TimestampMillisecond(PrimitiveBuilder<TimestampMillisecondType>, Option<Arc<str>>),
	TimestampMicrosecond(PrimitiveBuilder<TimestampMicrosecondType>, Option<Arc<str>>),
	Float32(Float32Builder),
	Float64(Float64Builder),
	Binary(BinaryBuilder),
	FixedSizeBinary(FixedSizeBinaryBuilder),
	Decimal128(PrimitiveBuilder<Decimal128Type>, u8, i8),
	Utf8(StringBuilder),
}

impl ColumnBuilder {
	fn append_null(&mut self) {
		match self {
			Self::Null(n) => *n += 1,
			Self::Boolean(b) => b.append_null(),
			Self::Int32(b) => b.append_null(),
			Self::Date32(b) => b.append_null(),
			Self::Time32Millisecond(b) => b.append_null(),
			Self::Int64(b) => b.append_null(),
			Self::Time64Microsecond(b) => b.append_null(),
			Self::TimestampMillisecond(b, _) => b.append_null(),
			Self::TimestampMicrosecond(b, _) => b.append_null(),
			Self::Float32(b) => b.append_null(),
			Self::Float64(b) => b.append_null(),
			Self::Binary(b) => b.append_null(),
			Self::FixedSizeBinary(b) => b.append_null(),
			Self::Decimal128(b, ..) => b.append_null(),
			Self::Utf8(b) => b.append_null(),
		}
	}

	fn finish(self) -> Result<ArrayRef, AvroError> {
		Ok(match self {
			Self::Null(n) => Arc::new(NullArray::new(n)),
			Self::Boolean(mut b) => Arc::new(b.finish()),
			Self::Int32(mut b) => Arc::new(b.finish()),
			Self::Date32(mut b) => Arc::new(b.finish()),
			Self::Time32Millisecond(mut b) => Arc::new(b.finish()),
			Self::Int64(mut b) => Arc::new(b.finish()),
			Self::Time64Microsecond(mut b) => Arc::new(b.finish()),
			Self::TimestampMillisecond(mut b, tz) => match tz {
				Some(tz) => Arc::new(b.finish().with_timezone(tz)),
				None => Arc::new(b.finish()),
			},
			Self::TimestampMicrosecond(mut b, tz) => match tz {
				Some(tz) => Arc::new(b.finish().with_timezone(tz)),
				None => Arc::new(b.finish()),
			},
			Self::Float32(mut b) => Arc::new(b.finish()),
			Self::Float64(mut b) => Arc::new(b.finish()),
			Self::Binary(mut b) => Arc::new(b.finish()),
			Self::FixedSizeBinary(mut b) => Arc::new(b.finish()),
			Self::Decimal128(mut b, p, s) => Arc::new(
				b.finish()
					.with_precision_and_scale(p, s)
					.map_err(|e| AvroError::new(format!("invalid Avro decimal metadata: {e}")))?,
			),
			Self::Utf8(mut b) => Arc::new(b.finish()),
		})
	}
}

fn decode_block(
	store: &SchemaStore,
	schema: &Arc<Schema>,
	plan: &TablePlan,
	bytes: &[u8],
	object_count: usize,
	scratch: &mut String,
) -> Result<RecordBatch, AvroError> {
	let mut builders = plan
		.columns
		.iter()
		.map(|col| col.kind.builder(object_count))
		.collect::<Vec<_>>();
	let mut cursor = Cursor::new(bytes);

	for _ in 0..object_count {
		for (col, builder) in plan.columns.iter().zip(&mut builders) {
			decode_column(store, &col.decode, &mut cursor, builder, scratch)?;
		}
	}

	let arrays = builders
		.into_iter()
		.map(ColumnBuilder::finish)
		.collect::<Result<Vec<_>, _>>()?;
	RecordBatch::try_new(Arc::clone(schema), arrays)
		.map_err(|e| AvroError::new(format!("failed to assemble Arrow batch from Avro block: {e}")))
}

fn decode_column(
	store: &SchemaStore,
	decode: &ColumnDecode,
	cursor: &mut Cursor<'_>,
	builder: &mut ColumnBuilder,
	scratch: &mut String,
) -> Result<(), AvroError> {
	match decode {
		ColumnDecode::Nullable { null_branch, inner } => {
			let idx = cursor.read_int()?;
			if idx == *null_branch {
				builder.append_null();
				Ok(())
			} else if idx == 1 - *null_branch {
				decode_direct(store, inner, cursor, builder, scratch)
			} else {
				Err(AvroError::new(format!("Avro union branch index {idx} out of range")))
			}
		},
		ColumnDecode::Direct(ty) => {
			if let AvroType::Union(branches) = store.resolve(ty)? {
				let idx = cursor.read_int()?;
				let branch = usize::try_from(idx)
					.ok()
					.and_then(|i| branches.get(i))
					.ok_or_else(|| {
						AvroError::new(format!("Avro union branch index {idx} out of range"))
					})?;
				if matches!(store.resolve(branch)?, AvroType::Null) {
					builder.append_null();
				} else {
					scratch.clear();
					decode_to_json(store, branch, cursor, scratch, 0)?;
					if let ColumnBuilder::Utf8(b) = builder {
						b.append_value(scratch.as_str());
					}
				}
				return Ok(());
			}
			decode_direct(store, ty, cursor, builder, scratch)
		},
	}
}

fn decode_direct(
	store: &SchemaStore,
	ty: &AvroType,
	cursor: &mut Cursor<'_>,
	builder: &mut ColumnBuilder,
	scratch: &mut String,
) -> Result<(), AvroError> {
	match (store.resolve(ty)?, builder) {
		(AvroType::Null, ColumnBuilder::Null(n)) => *n += 1,
		(AvroType::Boolean, ColumnBuilder::Boolean(b)) => b.append_value(cursor.read_bool()?),
		(AvroType::Int, ColumnBuilder::Int32(b)) => b.append_value(cursor.read_int()?),
		(AvroType::Date, ColumnBuilder::Date32(b)) => b.append_value(cursor.read_int()?),
		(AvroType::TimeMillis, ColumnBuilder::Time32Millisecond(b)) => {
			b.append_value(cursor.read_int()?);
		},
		(AvroType::Long, ColumnBuilder::Int64(b)) => b.append_value(cursor.read_long()?),
		(AvroType::TimeMicros, ColumnBuilder::Time64Microsecond(b)) => {
			b.append_value(cursor.read_long()?);
		},
		(
			AvroType::TimestampMillis | AvroType::LocalTimestampMillis,
			ColumnBuilder::TimestampMillisecond(b, _),
		) => {
			b.append_value(cursor.read_long()?);
		},
		(
			AvroType::TimestampMicros | AvroType::LocalTimestampMicros,
			ColumnBuilder::TimestampMicrosecond(b, _),
		) => {
			b.append_value(cursor.read_long()?);
		},
		(AvroType::Float, ColumnBuilder::Float32(b)) => b.append_value(cursor.read_float()?),
		(AvroType::Double, ColumnBuilder::Float64(b)) => b.append_value(cursor.read_double()?),
		(AvroType::Bytes, ColumnBuilder::Binary(b)) => b.append_value(cursor.read_bytes()?),
		(AvroType::Fixed(size), ColumnBuilder::FixedSizeBinary(b)) => {
			b.append_value(cursor.read_slice(*size)?)
				.map_err(|e| AvroError::new(format!("Avro fixed value error: {e}")))?;
		},
		(AvroType::Fixed(size), ColumnBuilder::Binary(b)) => {
			b.append_value(cursor.read_slice(*size)?);
		},
		(AvroType::Decimal { fixed_size, .. }, ColumnBuilder::Decimal128(b, ..)) => {
			let raw = match fixed_size {
				Some(size) => cursor.read_slice(*size)?,
				None => cursor.read_bytes()?,
			};
			b.append_value(decode_decimal_i128(raw)?);
		},
		(AvroType::String, ColumnBuilder::Utf8(b)) => b.append_value(cursor.read_str()?),
		(AvroType::Enum(symbols), ColumnBuilder::Utf8(b)) => {
			let idx = cursor.read_int()?;
			let sym = usize::try_from(idx)
				.ok()
				.and_then(|i| symbols.get(i))
				.ok_or_else(|| AvroError::new(format!("Avro enum index {idx} out of range")))?;
			b.append_value(sym);
		},
		(
			ty @ (AvroType::Array(_) | AvroType::Map(_) | AvroType::Record(_) | AvroType::Union(_)),
			ColumnBuilder::Utf8(b),
		) => {
			scratch.clear();
			decode_to_json(store, ty, cursor, scratch, 0)?;
			b.append_value(scratch.as_str());
		},
		_ => {
			return Err(AvroError::new("internal Avro schema/builder type mismatch"));
		},
	}
	Ok(())
}

/// Decodes a nested Avro value directly into compact JSON text.
fn decode_to_json(
	store: &SchemaStore,
	ty: &AvroType,
	cursor: &mut Cursor<'_>,
	out: &mut String,
	depth: usize,
) -> Result<(), AvroError> {
	if depth > MAX_DEPTH {
		return Err(AvroError::new("Avro value nesting exceeds depth limit"));
	}
	if out.len() > MAX_DECOMPRESSED_BLOCK_BYTES {
		return Err(AvroError::new("Avro JSON value exceeds size limit"));
	}
	match store.resolve(ty)? {
		AvroType::Null => out.push_str("null"),
		AvroType::Boolean => out.push_str(if cursor.read_bool()? { "true" } else { "false" }),
		AvroType::Int => {
			let _ = write!(out, "{}", cursor.read_int()?);
		},
		AvroType::Date => {
			let days = cursor.read_int()?;
			out.push('"');
			text::date(i64::from(days), out);
			out.push('"');
		},
		AvroType::TimeMillis => {
			let ms = cursor.read_int()?;
			out.push('"');
			text::time(i64::from(ms), TimeUnit::Millisecond, out);
			out.push('"');
		},
		AvroType::Long => {
			let _ = write!(out, "{}", cursor.read_long()?);
		},
		AvroType::TimeMicros => {
			let us = cursor.read_long()?;
			out.push('"');
			text::time(us, TimeUnit::Microsecond, out);
			out.push('"');
		},
		AvroType::TimestampMillis => {
			let ms = cursor.read_long()?;
			out.push('"');
			text::timestamp(ms, TimeUnit::Millisecond, true, out);
			out.push('"');
		},
		AvroType::TimestampMicros => {
			let us = cursor.read_long()?;
			out.push('"');
			text::timestamp(us, TimeUnit::Microsecond, true, out);
			out.push('"');
		},
		AvroType::LocalTimestampMillis => {
			let ms = cursor.read_long()?;
			out.push('"');
			text::timestamp(ms, TimeUnit::Millisecond, false, out);
			out.push('"');
		},
		AvroType::LocalTimestampMicros => {
			let us = cursor.read_long()?;
			out.push('"');
			text::timestamp(us, TimeUnit::Microsecond, false, out);
			out.push('"');
		},
		AvroType::Float => write_json_f64(out, f64::from(cursor.read_float()?)),
		AvroType::Double => write_json_f64(out, cursor.read_double()?),
		AvroType::Bytes => write_json_hex(out, cursor.read_bytes()?),
		AvroType::Fixed(size) => write_json_hex(out, cursor.read_slice(*size)?),
		AvroType::Decimal { scale, fixed_size, .. } => {
			let raw = match fixed_size {
				Some(size) => cursor.read_slice(*size)?,
				None => cursor.read_bytes()?,
			};
			let unscaled = decode_decimal_i128(raw)?;
			text::decimal(&unscaled.to_string(), *scale, out);
		},
		AvroType::String => text::string(out, cursor.read_str()?),
		AvroType::Enum(symbols) => {
			let idx = cursor.read_int()?;
			let sym = usize::try_from(idx)
				.ok()
				.and_then(|i| symbols.get(i))
				.ok_or_else(|| AvroError::new(format!("Avro enum index {idx} out of range")))?;
			text::string(out, sym);
		},
		AvroType::Array(item_ty) => {
			out.push('[');
			let mut total = 0_usize;
			while let Some(count) = cursor.read_block_count()? {
				let count = usize::try_from(count)
					.ok()
					.filter(|&n| total.saturating_add(n) <= MAX_COLLECTION_ITEMS)
					.ok_or_else(|| AvroError::new("Avro array exceeds element limit"))?;
				for _ in 0..count {
					if total > 0 {
						out.push(',');
					}
					decode_to_json(store, item_ty, cursor, out, depth + 1)?;
					total += 1;
				}
			}
			out.push(']');
		},
		AvroType::Map(val_ty) => {
			out.push('{');
			let mut total = 0_usize;
			while let Some(count) = cursor.read_block_count()? {
				let count = usize::try_from(count)
					.ok()
					.filter(|&n| total.saturating_add(n) <= MAX_COLLECTION_ITEMS)
					.ok_or_else(|| AvroError::new("Avro map exceeds entry limit"))?;
				for _ in 0..count {
					if total > 0 {
						out.push(',');
					}
					let key = cursor.read_str()?;
					text::string(out, key);
					out.push(':');
					decode_to_json(store, val_ty, cursor, out, depth + 1)?;
					total += 1;
				}
			}
			out.push('}');
		},
		AvroType::Record(fields) => {
			out.push('{');
			for (i, field) in fields.iter().enumerate() {
				if i > 0 {
					out.push(',');
				}
				text::string(out, &field.name);
				out.push(':');
				decode_to_json(store, &field.ty, cursor, out, depth + 1)?;
			}
			out.push('}');
		},
		AvroType::Union(branches) => {
			let idx = cursor.read_int()?;
			let branch = usize::try_from(idx)
				.ok()
				.and_then(|i| branches.get(i))
				.ok_or_else(|| AvroError::new(format!("Avro union branch index {idx} out of range")))?;
			decode_to_json(store, branch, cursor, out, depth + 1)?;
		},
		AvroType::NamedRef(_) => unreachable!("resolved above"),
	}
	Ok(())
}

/// Decodes an Avro big-endian two's-complement decimal byte slice into `i128`.
fn decode_decimal_i128(mut raw: &[u8]) -> Result<i128, AvroError> {
	if raw.is_empty() {
		return Ok(0);
	}
	let negative = raw[0] & 0x80 != 0;
	let pad = if negative { 0xff_u8 } else { 0x00_u8 };
	while raw.len() > 16 && raw[0] == pad && ((raw[1] & 0x80 != 0) == negative) {
		raw = &raw[1..];
	}
	if raw.len() > 16 {
		return Err(AvroError::new("Avro decimal exceeds 128-bit range"));
	}
	let mut buf = [pad; 16];
	buf[16 - raw.len()..].copy_from_slice(raw);
	Ok(i128::from_be_bytes(buf))
}

fn write_json_f64(out: &mut String, value: f64) {
	if value.is_finite() {
		let _ = write!(out, "{value:?}");
	} else {
		out.push_str("null");
	}
}

fn write_json_hex(out: &mut String, bytes: &[u8]) {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	out.push('"');
	for &b in bytes {
		out.push(char::from(HEX[usize::from(b >> 4)]));
		out.push(char::from(HEX[usize::from(b & 0x0f)]));
	}
	out.push('"');
}

/// Standard IEEE 802.3 CRC-32 (used by Avro's Snappy block trailer).
fn crc32(bytes: &[u8]) -> u32 {
	const TABLE: [u32; 256] = {
		let mut table = [0_u32; 256];
		let mut i = 0;
		while i < 256 {
			let mut crc = i as u32;
			let mut j = 0;
			while j < 8 {
				if crc & 1 != 0 {
					crc = (crc >> 1) ^ 0xedb8_8320;
				} else {
					crc >>= 1;
				}
				j += 1;
			}
			table[i] = crc;
			i += 1;
		}
		table
	};
	let mut crc = 0xffff_ffff_u32;
	for &byte in bytes {
		crc = TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
	}
	!crc
}

#[cfg(test)]
mod tests {
	use std::io::Write as _;

	use flate2::{Compression, write::DeflateEncoder};
	use rusqlite::{Connection, types::Value};
	use ruzstd::encoding::{CompressionLevel, compress_to_vec};

	use super::*;
	use crate::{
		format::{AVRO, detect},
		table::{
			create_sql, register,
			testing::{column, open as open_oracle, rows, same_filters, same_pages, same_sorts},
		},
	};

	const TEST_SYNC: [u8; 16] = [
		0x10, 0x21, 0x32, 0x43, 0x54, 0x65, 0x76, 0x87, 0x98, 0xa9, 0xba, 0xcb, 0xdc, 0xed, 0xfe,
		0x0f,
	];

	fn write_varint(out: &mut Vec<u8>, mut value: u64) {
		loop {
			let mut byte = (value & 0x7f) as u8;
			value >>= 7;
			if value != 0 {
				byte |= 0x80;
			}
			out.push(byte);
			if value == 0 {
				break;
			}
		}
	}

	fn write_long(out: &mut Vec<u8>, value: i64) {
		let zz = ((value << 1) ^ (value >> 63)) as u64;
		write_varint(out, zz);
	}

	fn write_int(out: &mut Vec<u8>, value: i32) {
		write_long(out, i64::from(value));
	}

	fn write_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
		write_long(out, bytes.len() as i64);
		out.extend_from_slice(bytes);
	}

	fn write_str(out: &mut Vec<u8>, s: &str) {
		write_bytes(out, s.as_bytes());
	}

	fn compress_block(codec: &str, raw: &[u8]) -> Vec<u8> {
		match codec {
			"null" => raw.to_vec(),
			"deflate" => {
				let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
				enc.write_all(raw).unwrap();
				enc.finish().unwrap()
			},
			"snappy" => {
				let mut out = snap::raw::Encoder::new().compress_vec(raw).unwrap();
				out.extend_from_slice(&crc32(raw).to_be_bytes());
				out
			},
			"zstandard" | "zstd" => compress_to_vec(raw, CompressionLevel::Fastest),
			other => panic!("unexpected test codec {other}"),
		}
	}

	fn build_ocf(schema_json: &str, codec: Option<&str>, blocks: &[(i64, Vec<u8>)]) -> Vec<u8> {
		let mut out = Vec::new();
		out.extend_from_slice(MAGIC);
		// Header metadata map.
		let entry_count = if codec.is_some() { 2 } else { 1 };
		write_long(&mut out, entry_count);
		write_str(&mut out, "avro.schema");
		write_bytes(&mut out, schema_json.as_bytes());
		if let Some(c) = codec {
			write_str(&mut out, "avro.codec");
			write_bytes(&mut out, c.as_bytes());
		}
		write_long(&mut out, 0);
		out.extend_from_slice(&TEST_SYNC);

		let codec_name = codec.unwrap_or("null");
		for (count, raw) in blocks {
			let payload = compress_block(codec_name, raw);
			write_long(&mut out, *count);
			write_long(&mut out, payload.len() as i64);
			out.extend_from_slice(&payload);
			out.extend_from_slice(&TEST_SYNC);
		}
		out
	}

	const FULL_SCHEMA: &str = r#"{
		"type": "record",
		"name": "Event",
		"namespace": "com.example",
		"fields": [
			{"name": "nil", "type": "null"},
			{"name": "flag", "type": "boolean"},
			{"name": "i", "type": "int"},
			{"name": "l", "type": "long"},
			{"name": "f", "type": "float"},
			{"name": "d", "type": "double"},
			{"name": "bin", "type": "bytes"},
			{"name": "s", "type": "string"},
			{"name": "opt_s", "type": ["null", "string"]},
			{"name": "opt_i", "type": ["int", "null"]},
			{"name": "mixed", "type": ["null", "int", "string"]},
			{"name": "color", "type": {"type": "enum", "name": "Color", "symbols": ["RED", "GREEN", "BLUE"]}},
			{"name": "tag4", "type": {"type": "fixed", "name": "Tag4", "size": 4}},
			{"name": "day", "type": {"type": "int", "logicalType": "date"}},
			{"name": "ts_ms", "type": {"type": "long", "logicalType": "timestamp-millis"}},
			{"name": "ts_us", "type": {"type": "long", "logicalType": "timestamp-micros"}},
			{"name": "amount", "type": {"type": "bytes", "logicalType": "decimal", "precision": 10, "scale": 2}},
			{"name": "nested", "type": ["null", {
				"type": "record",
				"name": "Point",
				"fields": [
					{"name": "x", "type": "int"},
					{"name": "note", "type": "string"}
				]
			}]},
			{"name": "nums", "type": {"type": "array", "items": "int"}},
			{"name": "attrs", "type": {"type": "map", "values": "int"}}
		]
	}"#;

	fn encode_sample_blocks() -> Vec<(i64, Vec<u8>)> {
		// Block 1: 2 rows.
		let mut b1 = Vec::new();
		// Row 0
		b1.push(1); // flag = true
		write_int(&mut b1, -42); // i
		write_long(&mut b1, 9_000_000_000_000); // l
		b1.extend_from_slice(&1.5_f32.to_le_bytes()); // f
		b1.extend_from_slice(&(-2.25_f64).to_le_bytes()); // d
		write_bytes(&mut b1, b"\x00\x01\xff"); // bin
		write_str(&mut b1, "hello"); // s
		write_int(&mut b1, 1); // opt_s = Some("world")
		write_str(&mut b1, "world");
		write_int(&mut b1, 0); // opt_i = Some(7)
		write_int(&mut b1, 7);
		write_int(&mut b1, 1); // mixed = int(99)
		write_int(&mut b1, 99);
		write_int(&mut b1, 1); // color = GREEN
		b1.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]); // tag4
		write_int(&mut b1, 0); // day = 1970-01-01
		write_long(&mut b1, 1_500); // ts_ms = 1970-01-01 00:00:01.500Z
		write_long(&mut b1, 1_700_000_000_000_001); // ts_us
		write_bytes(&mut b1, &[0x30, 0x39]); // amount = 123.45 (12345)
		write_int(&mut b1, 1); // nested = Some(Point{x: 3, note: "p1"})
		write_int(&mut b1, 3);
		write_str(&mut b1, "p1");
		// nums: negative block count (-2) with byte size prefix!
		let mut arr_payload = Vec::new();
		write_int(&mut arr_payload, 10);
		write_int(&mut arr_payload, 20);
		write_long(&mut b1, -2);
		write_long(&mut b1, arr_payload.len() as i64);
		b1.extend_from_slice(&arr_payload);
		write_long(&mut b1, 0);
		// attrs: map { "a": 1, "b": 2 } with negative count.
		let mut map_payload = Vec::new();
		write_str(&mut map_payload, "a");
		write_int(&mut map_payload, 1);
		write_str(&mut map_payload, "b");
		write_int(&mut map_payload, 2);
		write_long(&mut b1, -2);
		write_long(&mut b1, map_payload.len() as i64);
		b1.extend_from_slice(&map_payload);
		write_long(&mut b1, 0);

		// Row 1
		b1.push(0); // flag = false
		write_int(&mut b1, i32::MIN); // i
		write_long(&mut b1, i64::MIN); // l
		b1.extend_from_slice(&f32::NAN.to_le_bytes()); // f -> NULL in SQLite
		b1.extend_from_slice(&0.0_f64.to_le_bytes()); // d
		write_bytes(&mut b1, b""); // bin
		write_str(&mut b1, "héllo"); // s
		write_int(&mut b1, 0); // opt_s = null
		write_int(&mut b1, 1); // opt_i = null
		write_int(&mut b1, 2); // mixed = string("hi")
		write_str(&mut b1, "hi");
		write_int(&mut b1, 2); // color = BLUE
		b1.extend_from_slice(&[0x01, 0x02, 0x03, 0x04]); // tag4
		write_int(&mut b1, -1); // day = 1969-12-31
		write_long(&mut b1, 0); // ts_ms = 1970-01-01 00:00:00.000Z
		write_long(&mut b1, -1); // ts_us = 1969-12-31 23:59:59.999999Z
		write_bytes(&mut b1, &[0xff, 0xfb]); // amount = -0.05 (-5)
		write_int(&mut b1, 0); // nested = null
		write_long(&mut b1, 0); // nums = []
		write_long(&mut b1, 0); // attrs = {}

		// Block 2: 1 row.
		let mut b2 = Vec::new();
		b2.push(1); // flag = true
		write_int(&mut b2, i32::MAX); // i
		write_long(&mut b2, i64::MAX); // l
		b2.extend_from_slice(&(-0.25_f32).to_le_bytes()); // f
		b2.extend_from_slice(&42.5_f64.to_le_bytes()); // d
		write_bytes(&mut b2, b"xy"); // bin
		write_str(&mut b2, "third"); // s
		write_int(&mut b2, 1); // opt_s = Some("ok")
		write_str(&mut b2, "ok");
		write_int(&mut b2, 0); // opt_i = Some(0)
		write_int(&mut b2, 0);
		write_int(&mut b2, 0); // mixed = null
		write_int(&mut b2, 0); // color = RED
		b2.extend_from_slice(&[0, 0, 0, 0]); // tag4
		write_int(&mut b2, 19_000); // day = 2022-01-08
		write_long(&mut b2, 86_400_000); // ts_ms = 1970-01-02 00:00:00.000Z
		write_long(&mut b2, 0); // ts_us = 1970-01-01 00:00:00.000000Z
		write_bytes(&mut b2, &[0x00]); // amount = 0
		write_int(&mut b2, 1); // nested = Some(Point{x: -5, note: "q\"w"})
		write_int(&mut b2, -5);
		write_str(&mut b2, "q\"w");
		write_long(&mut b2, 1); // nums = [99]
		write_int(&mut b2, 99);
		write_long(&mut b2, 0);
		write_long(&mut b2, 1); // attrs = {"k": 7}
		write_str(&mut b2, "k");
		write_int(&mut b2, 7);
		write_long(&mut b2, 0);

		vec![(2, b1), (1, b2)]
	}

	#[test]
	fn crc32_matches_ieee_test_vector() {
		assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
		assert_eq!(crc32(b""), 0x0000_0000);
	}

	#[test]
	fn all_four_codecs_and_all_types_query_through_sqlite() {
		let dir = tempfile::tempdir().unwrap();
		let blocks = encode_sample_blocks();
		let text = |s: &str| Value::Text(s.to_owned());

		for codec in
			[None, Some("null"), Some("deflate"), Some("snappy"), Some("zstandard"), Some("zstd")]
		{
			let label = codec.unwrap_or("default");
			let path = dir.path().join(format!("events_{label}.avro"));
			let data = build_ocf(FULL_SCHEMA, codec, &blocks);
			std::fs::write(&path, &data).unwrap();
			assert_eq!(detect(&path).map(|f| f.name()), Some(AVRO.name()));

			let db = open_oracle("avro", &path);
			let got = rows(&db, "SELECT * FROM t ORDER BY rowid");
			assert_eq!(got.len(), 3, "codec={label}");
			assert_eq!(got[0], [
				Value::Null,
				Value::Integer(1),
				Value::Integer(-42),
				Value::Integer(9_000_000_000_000),
				Value::Real(1.5),
				Value::Real(-2.25),
				Value::Blob(vec![0x00, 0x01, 0xff]),
				text("hello"),
				text("world"),
				Value::Integer(7),
				text("99"),
				text("GREEN"),
				Value::Blob(vec![0xde, 0xad, 0xbe, 0xef]),
				text("1970-01-01"),
				text("1970-01-01 00:00:01.500Z"),
				text("2023-11-14 22:13:20.000001Z"),
				Value::Real(123.45),
				text(r#"{"x":3,"note":"p1"}"#),
				text("[10,20]"),
				text(r#"{"a":1,"b":2}"#),
			]);
			assert_eq!(got[1], [
				Value::Null,
				Value::Integer(0),
				Value::Integer(i64::from(i32::MIN)),
				Value::Integer(i64::MIN),
				Value::Null,
				Value::Real(0.0),
				Value::Blob(Vec::new()),
				text("héllo"),
				Value::Null,
				Value::Null,
				text(r#""hi""#),
				text("BLUE"),
				Value::Blob(vec![1, 2, 3, 4]),
				text("1969-12-31"),
				text("1970-01-01 00:00:00.000Z"),
				text("1969-12-31 23:59:59.999999Z"),
				Value::Real(-0.05),
				Value::Null,
				text("[]"),
				text("{}"),
			]);
			assert_eq!(got[2], [
				Value::Null,
				Value::Integer(1),
				Value::Integer(i64::from(i32::MAX)),
				Value::Integer(i64::MAX),
				Value::Real(-0.25),
				Value::Real(42.5),
				Value::Blob(b"xy".to_vec()),
				text("third"),
				text("ok"),
				Value::Integer(0),
				Value::Null,
				text("RED"),
				Value::Blob(vec![0, 0, 0, 0]),
				text("2022-01-08"),
				text("1970-01-02 00:00:00.000Z"),
				text("1970-01-01 00:00:00.000000Z"),
				Value::Integer(0),
				text(r#"{"x":-5,"note":"q\"w"}"#),
				text("[99]"),
				text(r#"{"k":7}"#),
			]);

			assert_eq!(
				column::<i64>(&db, "SELECT json_extract(nested, '$.x') FROM t WHERE rowid = 0"),
				[3]
			);
			assert_eq!(
				column::<i64>(&db, "SELECT json_extract(attrs, '$.b') FROM t WHERE rowid = 0"),
				[2]
			);
			assert_eq!(
				column::<String>(&db, "SELECT date(ts_us, '+1 day') FROM t WHERE rowid = 0"),
				["2023-11-15"]
			);

			same_filters(&db, &[
				"flag = 1",
				"opt_s IS NULL",
				"color = 'BLUE'",
				"day >= '1970-01-01'",
				"rowid = 2",
			]);
			same_pages(&db, &[(0, 2), (1, 2), (2, 5)]);
			same_sorts(&db, &["s, i", "i DESC", "color"], &[(0, 3), (1, 2)]);
		}
	}

	#[test]
	fn snappy_crc32_mismatch_fails() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("bad_crc.avro");
		let mut data = build_ocf(FULL_SCHEMA, Some("snappy"), &encode_sample_blocks());
		// Corrupt the last byte of the final block's 4-byte CRC-32 (right before
		// the 16-byte sync).
		let crc_byte = data.len() - SYNC_LEN - 1;
		data[crc_byte] ^= 0x01;
		std::fs::write(&path, &data).unwrap();

		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();
		let err = db
			.execute_batch(&create_sql("avro", "t", &path))
			.unwrap_err()
			.to_string();
		assert!(err.contains("CRC-32"), "expected CRC-32 mismatch error, got: {err}");
	}

	#[test]
	fn sync_marker_mismatch_fails() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("bad_sync.avro");
		let mut data = build_ocf(FULL_SCHEMA, Some("null"), &encode_sample_blocks());
		let last = data.len() - 1;
		data[last] ^= 0xff;
		std::fs::write(&path, &data).unwrap();

		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();
		let err = db
			.execute_batch(&create_sql("avro", "t", &path))
			.unwrap_err()
			.to_string();
		assert!(err.contains("sync marker"), "expected sync marker error, got: {err}");
	}

	#[test]
	fn zero_row_avro_file_opens_cleanly() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("empty_rows.avro");
		let data = build_ocf(FULL_SCHEMA, Some("null"), &[]);
		std::fs::write(&path, &data).unwrap();

		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();
		db.execute_batch(&create_sql("avro", "t", &path)).unwrap();
		assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), [0]);
		assert_eq!(column::<String>(&db, "SELECT name FROM pragma_table_info('t')").len(), 20);
	}

	#[test]
	fn corrupt_and_truncated_avro_files_fail_cleanly() {
		let dir = tempfile::tempdir().unwrap();
		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();

		let mut missing_schema = Vec::new();
		missing_schema.extend_from_slice(MAGIC);
		write_long(&mut missing_schema, 0);
		missing_schema.extend_from_slice(&TEST_SYNC);

		let mut bad_codec = Vec::new();
		bad_codec.extend_from_slice(MAGIC);
		write_long(&mut bad_codec, 2);
		write_str(&mut bad_codec, "avro.schema");
		write_bytes(
			&mut bad_codec,
			br#"{"type":"record","name":"R","fields":[{"name":"a","type":"int"}]}"#,
		);
		write_str(&mut bad_codec, "avro.codec");
		write_bytes(&mut bad_codec, b"bzip2");
		write_long(&mut bad_codec, 0);
		bad_codec.extend_from_slice(&TEST_SYNC);

		let mut huge_block = build_ocf(
			r#"{"type":"record","name":"R","fields":[{"name":"a","type":"int"}]}"#,
			Some("null"),
			&[],
		);
		write_long(&mut huge_block, 1); // 1 object
		write_long(&mut huge_block, 100_000_000); // claims 100MB in tiny file

		let mut bad_deflate = build_ocf(
			r#"{"type":"record","name":"R","fields":[{"name":"a","type":"int"}]}"#,
			Some("deflate"),
			&[],
		);
		write_long(&mut bad_deflate, 1);
		write_long(&mut bad_deflate, 4);
		bad_deflate.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
		bad_deflate.extend_from_slice(&TEST_SYNC);

		let mut bad_zstd = build_ocf(
			r#"{"type":"record","name":"R","fields":[{"name":"a","type":"int"}]}"#,
			Some("zstandard"),
			&[],
		);
		write_long(&mut bad_zstd, 1);
		write_long(&mut bad_zstd, 4);
		bad_zstd.extend_from_slice(&[0x00, 0x01, 0x02, 0x03]);
		bad_zstd.extend_from_slice(&TEST_SYNC);

		let cases: &[(&str, &[u8])] = &[
			("empty.avro", b""),
			("short.avro", b"Obj"),
			("wrong_version.avro", b"Obj\x02\x00"),
			("wrong_magic.avro", b"not an avro file"),
			("trunc_header.avro", b"Obj\x01\x02"),
			("missing_schema.avro", &missing_schema),
			("bad_codec.avro", &bad_codec),
			("huge_block.avro", &huge_block),
			("bad_deflate.avro", &bad_deflate),
			("bad_zstd.avro", &bad_zstd),
		];

		for (i, (name, data)) in cases.iter().enumerate() {
			let path = dir.path().join(name);
			std::fs::write(&path, data).unwrap();
			let sql = create_sql("avro", &format!("t{i}"), &path);
			let err = db.execute_batch(&sql).unwrap_err().to_string();
			assert!(err.contains("Avro"), "expected Avro error for {name}, got: {err}");
		}

		// Missing file reports I/O error.
		let missing = dir.path().join("missing.avro");
		let err = db
			.execute_batch(&create_sql("avro", "missing", &missing))
			.unwrap_err()
			.to_string();
		assert!(err.contains("cannot read"), "{err}");

		// Unknown option rejected.
		let valid = dir.path().join("valid.avro");
		std::fs::write(&valid, build_ocf(FULL_SCHEMA, Some("null"), &[])).unwrap();
		let escaped = valid.to_string_lossy().replace('\'', "''");
		let err = db
			.execute_batch(&format!("CREATE VIRTUAL TABLE opt USING avro('{escaped}', foo=bar)"))
			.unwrap_err()
			.to_string();
		assert!(err.contains("foo"), "{err}");
	}
}
