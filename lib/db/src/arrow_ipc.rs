//! Apache Arrow IPC files, streams and Feather v2 files as tables
//! ([`crate::format::ARROW_IPC`], module `arrow_ipc`).
//!
//! `CREATE VIRTUAL TABLE t USING arrow_ipc('data.arrow')` reads both the Arrow
//! IPC file format (`ARROW1\0\0` magic, including Feather v2 `.feather` files)
//! and the Arrow IPC stream format (`0xFFFFFFFF` continuation marker,
//! `.arrows`/`.ipc`/`.arrow`), exposing the schema's top-level fields as SQLite
//! columns through [`crate::table`].

use std::{
	fmt,
	fs::File as OsFile,
	io::{BufReader, Read, Seek, SeekFrom},
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::RecordBatch;
use arrow_ipc::reader::{FileReader, StreamReader};
use arrow_schema::{ArrowError, Fields, SchemaRef};

use crate::table::{Batches, Error, Statistics, Table};

/// Leading magic of an Arrow IPC file (and Feather v2): `ARROW1` + 2 padding
/// bytes.
const FILE_MAGIC: &[u8; 8] = b"ARROW1\0\0";

/// Trailing magic at the end of an Arrow IPC file.
const FILE_TRAILER: &[u8; 6] = b"ARROW1";

/// Legacy Feather v1 magic (not Arrow IPC).
const FEATHER_V1_MAGIC: &[u8; 4] = b"FEA1";

/// Continuation marker starting a modern Arrow IPC stream message.
const STREAM_CONTINUATION: [u8; 4] = [0xff, 0xff, 0xff, 0xff];

/// Minimum valid Arrow IPC file size: 8-byte header + 4-byte footer length +
/// 6-byte trailer.
const MIN_FILE_LEN: u64 = 18;

/// Maximum Flatbuffers metadata / footer message size accepted from untrusted
/// input.
const MAX_METADATA_BYTES: u64 = 64 << 20;

/// Maximum decoded Arrow buffer memory accepted per file.
const MAX_MEMORY_BYTES: usize = 512 << 20;

/// Maximum total rows accepted per file.
const MAX_ROWS: u64 = 50_000_000;

/// Maximum columns accepted per schema.
const MAX_COLUMNS: usize = 10_000;

/// Maximum record batches accepted per file.
const MAX_BATCHES: usize = 1_000_000;

/// Opens the Arrow IPC file, Feather v2 file, or Arrow IPC stream at `path`
/// (it takes no options).
///
/// # Errors
///
/// An option is given, or the file can't be read as Arrow IPC.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	if let Some((name, _)) = options.first() {
		return Err(Error::Usage(aiden_i18n::tr!("table.arrow_ipc_option", name = name)));
	}
	Ok(Arc::new(File::open(path)?))
}

/// An open Arrow IPC file, Feather v2 file, or Arrow IPC stream.
#[derive(Debug)]
pub struct File {
	path:    PathBuf,
	fields:  Fields,
	batches: Vec<RecordBatch>,
	chunks:  Vec<Range<u64>>,
	sizes:   Vec<u64>,
}

/// A format-level reason an Arrow IPC file could not be read.
#[derive(Debug)]
struct FormatMessage(String);

impl fmt::Display for FormatMessage {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for FormatMessage {}

impl File {
	/// Reads the Arrow IPC file, Feather v2 file, or Arrow IPC stream at `path`.
	///
	/// # Errors
	///
	/// The file can't be opened, isn't valid Arrow IPC, or exceeds safety
	/// limits.
	pub fn open(path: &Path) -> Result<Self, Error> {
		let _span = tracing::debug_span!("arrow_ipc_open", path = %path.display()).entered();
		let mut os_file = OsFile::open(path).map_err(|source| io_err(path, source))?;
		let len = os_file
			.metadata()
			.map_err(|source| io_err(path, source))?
			.len();

		let mut head = [0_u8; 8];
		let head_len = read_prefix(&mut os_file, &mut head).map_err(|source| io_err(path, source))?;
		if head_len < 4 {
			return Err(msg_err(path, "file is too short to be an Arrow IPC file or stream"));
		}

		let (schema, raw_batches) = if head_len == 8 && &head == FILE_MAGIC {
			read_ipc_file(path, os_file, len)?
		} else if &head[..4] == FEATHER_V1_MAGIC {
			return Err(msg_err(
				path,
				"Feather v1 format is not supported; only Feather v2 (Arrow IPC) is readable",
			));
		} else if head_len == 8 && head[..4] == STREAM_CONTINUATION {
			read_ipc_stream(path, os_file, len, head)?
		} else {
			return Err(msg_err(path, "unrecognized Arrow IPC magic header"));
		};

		let fields = schema.fields().clone();
		if fields.is_empty() {
			return Err(msg_err(path, "Arrow IPC schema has no columns"));
		}
		if fields.len() > MAX_COLUMNS {
			return Err(msg_err(
				path,
				format!("Arrow IPC schema has too many columns ({})", fields.len()),
			));
		}

		let mut batches = Vec::with_capacity(raw_batches.len());
		let mut chunks = Vec::with_capacity(raw_batches.len());
		let mut sizes = vec![0_u64; fields.len()];
		let mut row = 0_u64;

		for batch in raw_batches {
			if batch.num_rows() == 0 {
				continue;
			}
			if batch.num_columns() != fields.len() {
				return Err(msg_err(path, "record batch column count does not match schema"));
			}
			let end = row
				.checked_add(batch.num_rows() as u64)
				.filter(|&r| r <= MAX_ROWS)
				.ok_or_else(|| msg_err(path, "Arrow IPC row count exceeds limit"))?;
			for (size, column) in sizes.iter_mut().zip(batch.columns()) {
				*size = size.saturating_add(column.get_array_memory_size() as u64);
			}
			chunks.push(row..end);
			batches.push(batch);
			row = end;
		}

		tracing::debug!(
			rows = row,
			columns = fields.len(),
			batches = batches.len(),
			"arrow ipc opened"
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

/// Reads an Arrow IPC file (or Feather v2 file) after pre-validating its
/// trailer and footer size against the file length.
fn read_ipc_file(
	path: &Path,
	mut file: OsFile,
	len: u64,
) -> Result<(SchemaRef, Vec<RecordBatch>), Error> {
	if len < MIN_FILE_LEN {
		return Err(msg_err(path, "truncated Arrow IPC file"));
	}
	file
		.seek(SeekFrom::Start(len - 10))
		.map_err(|source| io_err(path, source))?;
	let mut tail = [0_u8; 10];
	file
		.read_exact(&mut tail)
		.map_err(|source| io_err(path, source))?;
	if &tail[4..10] != FILE_TRAILER {
		return Err(msg_err(path, "missing Arrow IPC trailing magic"));
	}
	let footer_len = i32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
	if footer_len <= 0 {
		return Err(msg_err(path, "invalid Arrow IPC footer size"));
	}
	let footer_len = footer_len as u64;
	if footer_len > len - MIN_FILE_LEN || footer_len > MAX_METADATA_BYTES {
		return Err(msg_err(path, "Arrow IPC footer size exceeds file bounds"));
	}
	file
		.seek(SeekFrom::Start(0))
		.map_err(|source| io_err(path, source))?;
	let reader = FileReader::try_new(BufReader::new(file), None)
		.map_err(|source| arrow_format_err(path, source))?;
	let schema = reader.schema();
	let batches = collect_batches(path, reader)?;
	Ok((schema, batches))
}

/// Reads an Arrow IPC stream after pre-validating its initial message header
/// against the file length.
fn read_ipc_stream(
	path: &Path,
	mut file: OsFile,
	len: u64,
	head: [u8; 8],
) -> Result<(SchemaRef, Vec<RecordBatch>), Error> {
	let meta_len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]);
	if meta_len <= 0 {
		return Err(msg_err(path, "invalid Arrow IPC stream metadata size"));
	}
	let meta_len = meta_len as u64;
	if meta_len > len.saturating_sub(8) || meta_len > MAX_METADATA_BYTES {
		return Err(msg_err(path, "Arrow IPC stream metadata size exceeds file bounds"));
	}
	file
		.seek(SeekFrom::Start(0))
		.map_err(|source| io_err(path, source))?;
	let reader = StreamReader::try_new(BufReader::new(file), None)
		.map_err(|source| arrow_format_err(path, source))?;
	let schema = reader.schema();
	let batches = collect_batches(path, reader)?;
	Ok((schema, batches))
}

/// Collects record batches from `reader` while enforcing batch, row and memory
/// limits.
fn collect_batches(
	path: &Path,
	reader: impl Iterator<Item = Result<RecordBatch, ArrowError>>,
) -> Result<Vec<RecordBatch>, Error> {
	let mut batches = Vec::new();
	let mut total_rows = 0_u64;
	let mut total_bytes = 0_usize;
	let mut count = 0_usize;
	for item in reader {
		count += 1;
		if count > MAX_BATCHES {
			return Err(msg_err(path, "Arrow IPC batch count exceeds limit"));
		}
		let batch = item.map_err(|source| arrow_format_err(path, source))?;
		total_rows = total_rows
			.checked_add(batch.num_rows() as u64)
			.filter(|&r| r <= MAX_ROWS)
			.ok_or_else(|| msg_err(path, "Arrow IPC row count exceeds limit"))?;
		let batch_bytes = batch
			.columns()
			.iter()
			.map(|c| c.get_array_memory_size())
			.try_fold(0_usize, usize::checked_add)
			.ok_or_else(|| msg_err(path, "Arrow IPC memory size overflow"))?;
		total_bytes = total_bytes
			.checked_add(batch_bytes)
			.filter(|&b| b <= MAX_MEMORY_BYTES)
			.ok_or_else(|| msg_err(path, "Arrow IPC decoded size exceeds memory limit"))?;
		batches.push(batch);
	}
	Ok(batches)
}

/// Reads up to `buf.len()` leading bytes from `reader`, returning how many were
/// read.
fn read_prefix(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
	let mut total = 0;
	while total < buf.len() {
		match reader.read(&mut buf[total..]) {
			Ok(0) => break,
			Ok(n) => total += n,
			Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {},
			Err(e) => return Err(e),
		}
	}
	Ok(total)
}

fn io_err(path: &Path, source: std::io::Error) -> Error {
	Error::Io { path: path.to_owned(), source }
}

fn arrow_format_err(path: &Path, source: ArrowError) -> Error {
	Error::Format { path: path.to_owned(), format: "Arrow IPC", source: Box::new(source) }
}

fn msg_err(path: &Path, message: impl Into<String>) -> Error {
	Error::Format {
		path:   path.to_owned(),
		format: "Arrow IPC",
		source: Box::new(FormatMessage(message.into())),
	}
}

#[cfg(test)]
mod tests {
	use std::{path::Path, sync::Arc};

	use arrow_array::{
		ArrayRef, BinaryArray, BooleanArray, Date32Array, Float32Array, Float64Array, Int32Array,
		Int64Array, RecordBatch, StringArray, StructArray, TimestampMicrosecondArray,
		TimestampMillisecondArray,
		builder::{Int32Builder, ListBuilder},
	};
	use arrow_ipc::writer::{FileWriter, StreamWriter};
	use arrow_schema::{DataType, Field, Schema};
	use rusqlite::{Connection, types::Value};

	use crate::{
		format::{ARROW_IPC, detect},
		table::{
			create_sql, register,
			testing::{column, open as open_oracle, rows, same_filters, same_pages, same_sorts},
		},
	};

	fn sample_batches() -> (Arc<Schema>, Vec<RecordBatch>) {
		let mut list1 = ListBuilder::new(Int32Builder::new());
		list1.append_value([Some(10), Some(20)]);
		list1.append_value([]);
		list1.append_null();

		let point1 = StructArray::try_new(
			vec![Field::new("x", DataType::Int32, true), Field::new("label", DataType::Utf8, true)]
				.into(),
			vec![
				Arc::new(Int32Array::from(vec![Some(1), None, None])),
				Arc::new(StringArray::from(vec![Some("alpha"), Some("beta"), None])),
			],
			Some(vec![true, true, false].into()),
		)
		.unwrap();

		let batch1 = RecordBatch::try_from_iter(vec![
			("id", Arc::new(Int64Array::from(vec![Some(1), Some(2), Some(3)])) as ArrayRef),
			("score", Arc::new(Float64Array::from(vec![Some(1.5), Some(-2.25), None])) as ArrayRef),
			("ratio", Arc::new(Float32Array::from(vec![Some(0.5), Some(2.0), None])) as ArrayRef),
			("name", Arc::new(StringArray::from(vec![Some("alice"), Some("bob"), None])) as ArrayRef),
			("active", Arc::new(BooleanArray::from(vec![Some(true), Some(false), None])) as ArrayRef),
			("day", Arc::new(Date32Array::from(vec![Some(0), Some(19_000), None])) as ArrayRef),
			(
				"ts",
				Arc::new(TimestampMicrosecondArray::from(vec![
					Some(1_700_000_000_000_001),
					Some(-1),
					None,
				])) as ArrayRef,
			),
			(
				"tz",
				Arc::new(
					TimestampMillisecondArray::from(vec![Some(0), Some(1_500), None])
						.with_timezone("UTC"),
				) as ArrayRef,
			),
			(
				"raw",
				Arc::new(BinaryArray::from(vec![Some(&b"\x00\x01"[..]), Some(&b""[..]), None]))
					as ArrayRef,
			),
			("tags", Arc::new(list1.finish()) as ArrayRef),
			("point", Arc::new(point1) as ArrayRef),
		])
		.unwrap();

		let mut list2 = ListBuilder::new(Int32Builder::new());
		list2.append_value([Some(30)]);
		list2.append_value([Some(40), None, Some(50)]);

		let point2 = StructArray::try_new(
			vec![Field::new("x", DataType::Int32, true), Field::new("label", DataType::Utf8, true)]
				.into(),
			vec![
				Arc::new(Int32Array::from(vec![Some(7), Some(8)])),
				Arc::new(StringArray::from(vec![Some("gamma"), Some("delta\"q")])),
			],
			None,
		)
		.unwrap();

		let batch2 = RecordBatch::try_new(batch1.schema(), vec![
			Arc::new(Int64Array::from(vec![Some(4), Some(5)])),
			Arc::new(Float64Array::from(vec![Some(3.75), Some(f64::NAN)])),
			Arc::new(Float32Array::from(vec![Some(1.25), Some(-0.5)])),
			Arc::new(StringArray::from(vec![Some("carol"), Some("dave")])),
			Arc::new(BooleanArray::from(vec![Some(true), Some(false)])),
			Arc::new(Date32Array::from(vec![Some(-1), Some(19_500)])),
			Arc::new(TimestampMicrosecondArray::from(vec![Some(0), Some(1_000_000)])),
			Arc::new(
				TimestampMillisecondArray::from(vec![Some(86_400_000), Some(0)]).with_timezone("UTC"),
			),
			Arc::new(BinaryArray::from(vec![Some(&b"\xde\xad"[..]), Some(&b"\xbe\xef"[..])])),
			Arc::new(list2.finish()),
			Arc::new(point2),
		])
		.unwrap();

		(batch1.schema(), vec![batch1, batch2])
	}

	fn write_ipc_file(path: &Path, schema: &Schema, batches: &[RecordBatch]) {
		let file = std::fs::File::create(path).unwrap();
		let mut writer = FileWriter::try_new(file, schema).unwrap();
		for batch in batches {
			writer.write(batch).unwrap();
		}
		writer.finish().unwrap();
	}

	fn write_ipc_stream(path: &Path, schema: &Schema, batches: &[RecordBatch]) {
		let file = std::fs::File::create(path).unwrap();
		let mut writer = StreamWriter::try_new(file, schema).unwrap();
		for batch in batches {
			writer.write(batch).unwrap();
		}
		writer.finish().unwrap();
	}

	fn assert_sample_rows(db: &Connection) {
		let text = |s: &str| Value::Text(s.to_owned());
		let got = rows(db, "SELECT * FROM t ORDER BY id");
		assert_eq!(got.len(), 5);
		assert_eq!(got[0], [
			Value::Integer(1),
			Value::Real(1.5),
			Value::Real(0.5),
			text("alice"),
			Value::Integer(1),
			text("1970-01-01"),
			text("2023-11-14 22:13:20.000001"),
			text("1970-01-01 00:00:00.000Z"),
			Value::Blob(vec![0, 1]),
			text("[10,20]"),
			text(r#"{"x":1,"label":"alpha"}"#),
		]);
		assert_eq!(got[1], [
			Value::Integer(2),
			Value::Real(-2.25),
			Value::Real(2.0),
			text("bob"),
			Value::Integer(0),
			text("2022-01-08"),
			text("1969-12-31 23:59:59.999999"),
			text("1970-01-01 00:00:01.500Z"),
			Value::Blob(Vec::new()),
			text("[]"),
			text(r#"{"x":null,"label":"beta"}"#),
		]);
		assert_eq!(got[2][0], Value::Integer(3));
		assert!(got[2][1..].iter().all(|v| *v == Value::Null), "{:?}", got[2]);
		assert_eq!(got[3], [
			Value::Integer(4),
			Value::Real(3.75),
			Value::Real(1.25),
			text("carol"),
			Value::Integer(1),
			text("1969-12-31"),
			text("1970-01-01 00:00:00.000000"),
			text("1970-01-02 00:00:00.000Z"),
			Value::Blob(vec![0xde, 0xad]),
			text("[30]"),
			text(r#"{"x":7,"label":"gamma"}"#),
		]);
		// NaN becomes NULL in SQLite.
		assert_eq!(got[4][1], Value::Null);
		assert_eq!(got[4][9], text("[40,null,50]"));
		assert_eq!(got[4][10], text(r#"{"x":8,"label":"delta\"q"}"#));

		assert_eq!(column::<i64>(db, "SELECT json_extract(point, '$.x') FROM t WHERE id = 1"), [1]);
		assert_eq!(column::<String>(db, "SELECT date(ts, '+1 day') FROM t WHERE id = 1"), [
			"2023-11-15"
		]);
	}

	#[test]
	fn ipc_file_and_feather_v2_query_through_sqlite() {
		let dir = tempfile::tempdir().unwrap();
		let (schema, batches) = sample_batches();

		for filename in ["data.arrow", "data.ipc", "data.feather"] {
			let path = dir.path().join(filename);
			write_ipc_file(&path, &schema, &batches);
			assert_eq!(detect(&path).map(|f| f.name()), Some(ARROW_IPC.name()));

			let db = open_oracle("arrow_ipc", &path);
			assert_sample_rows(&db);
			same_filters(&db, &[
				"id > 2",
				"name IS NOT NULL AND active = 1",
				"score < 0",
				"day >= '2022-01-01'",
				"rowid = 3",
			]);
			same_pages(&db, &[(0, 2), (2, 3), (4, 5), (10, 2)]);
			same_sorts(&db, &["name, id", "score DESC, id", "id DESC"], &[(0, 3), (2, 4)]);
		}
	}

	#[test]
	fn ipc_stream_format_queries_through_sqlite() {
		let dir = tempfile::tempdir().unwrap();
		let (schema, batches) = sample_batches();

		for filename in ["stream.arrows", "stream.ipc", "stream.arrow"] {
			let path = dir.path().join(filename);
			write_ipc_stream(&path, &schema, &batches);
			let bytes = std::fs::read(&path).unwrap();
			assert_eq!(&bytes[..4], &[0xff, 0xff, 0xff, 0xff]);
			assert!(!bytes.starts_with(b"ARROW1"));
			assert_eq!(detect(&path).map(|f| f.name()), Some(ARROW_IPC.name()));

			let db = open_oracle("arrow_ipc", &path);
			assert_sample_rows(&db);
			same_filters(&db, &["id BETWEEN 2 AND 4", "score IS NULL", "active = 0"]);
			same_pages(&db, &[(0, 2), (1, 3), (4, 2)]);
			same_sorts(&db, &["name DESC, id", "id DESC"], &[(0, 5), (1, 2)]);
		}
	}

	#[test]
	fn zero_row_ipc_file_opens_cleanly() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("empty_rows.arrow");
		let schema = Schema::new(vec![
			Field::new("id", DataType::Int64, false),
			Field::new("label", DataType::Utf8, true),
		]);
		write_ipc_file(&path, &schema, &[]);

		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();
		db.execute_batch(&create_sql("arrow_ipc", "t", &path))
			.unwrap();
		assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), [0]);
		assert_eq!(column::<String>(&db, "SELECT name FROM pragma_table_info('t')"), ["id", "label"]);
	}

	#[test]
	fn corrupt_and_truncated_files_fail_cleanly() {
		let dir = tempfile::tempdir().unwrap();
		let db = Connection::open_in_memory().unwrap();
		register(&db).unwrap();

		let cases: &[(&str, &[u8])] = &[
			("empty.arrow", b""),
			("short.arrow", b"ARR"),
			("wrong_magic.arrow", b"not arrow at all"),
			("feather_v1.feather", b"FEA1\x00\x00\x00\x00"),
			("trunc_file.arrow", b"ARROW1\0\0\x01\x02\x03\x04"),
			("bad_trailer.arrow", b"ARROW1\0\0\x04\x00\x00\x00XXXXXX"),
			("huge_footer.arrow", b"ARROW1\0\0\xff\xff\xff\x7fARROW1"),
			("trunc_stream.arrows", &[0xff, 0xff, 0xff, 0xff]),
			("huge_stream_meta.arrows", &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 0x00, 0x00]),
			("corrupt_stream_meta.arrows", &[
				0xff, 0xff, 0xff, 0xff, 0x08, 0x00, 0x00, 0x00, 1, 2, 3, 4, 5, 6, 7, 8,
			]),
		];

		for (i, (name, data)) in cases.iter().enumerate() {
			let path = dir.path().join(name);
			std::fs::write(&path, data).unwrap();
			let sql = create_sql("arrow_ipc", &format!("t{i}"), &path);
			let err = db.execute_batch(&sql).unwrap_err().to_string();
			assert!(err.contains("Arrow IPC"), "expected Arrow IPC error for {name}, got: {err}");
		}

		// Missing file reports I/O error.
		let missing = dir.path().join("missing.arrow");
		let err = db
			.execute_batch(&create_sql("arrow_ipc", "missing", &missing))
			.unwrap_err()
			.to_string();
		assert!(err.contains("cannot read"), "{err}");

		// Unknown option rejected.
		let valid = dir.path().join("valid.arrow");
		let (schema, batches) = sample_batches();
		write_ipc_file(&valid, &schema, &batches);
		let escaped = valid.to_string_lossy().replace('\'', "''");
		let err = db
			.execute_batch(&format!("CREATE VIRTUAL TABLE opt USING arrow_ipc('{escaped}', foo=bar)"))
			.unwrap_err()
			.to_string();
		assert!(err.contains("foo"), "{err}");
	}
}
