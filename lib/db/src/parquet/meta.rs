//! Table-valued functions over a Parquet file's footer:
//!
//! - `parquet_file_metadata(path)`: one row: writer, format version, rows, row
//!   groups, columns and sizes;
//! - `parquet_schema(path)`: one row per schema element, depth first;
//! - `parquet_metadata(path)`: one row per column chunk (row group × leaf
//!   column): codec, encodings, sizes, offsets and statistics;
//! - `parquet_kv_metadata(path)`: the footer's key/value pairs (the embedded
//!   Arrow schema, pandas metadata, …).
//!
//! A relative path is taken from the main database's directory.

use std::{
	borrow::Cow,
	ffi::{CStr, CString, c_int},
};

use parquet::{
	basic::{Compression, Type as PhysicalType},
	file::statistics::Statistics,
	schema::types::Type,
};
use rusqlite::{
	Connection, ffi,
	types::Value,
	vtab::{
		Context, Filters, IndexConstraintOp, IndexInfo, Module, VTab, VTabConnection, VTabCursor,
	},
};

use super::file::File;
use crate::table::{Source, Table as _, vtab};

/// One of the functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
	File,
	Schema,
	Metadata,
	KeyValue,
}

impl Function {
	const ALL: [Self; 4] = [Self::File, Self::Schema, Self::Metadata, Self::KeyValue];

	const fn name(self) -> &'static CStr {
		match self {
			Self::File => c"parquet_file_metadata",
			Self::Schema => c"parquet_schema",
			Self::Metadata => c"parquet_metadata",
			Self::KeyValue => c"parquet_kv_metadata",
		}
	}

	/// The columns before the hidden `file` argument.
	const fn columns(self) -> &'static str {
		match self {
			Self::File => {
				"created_by TEXT, format_version INTEGER, num_rows INTEGER, num_row_groups INTEGER, \
				 num_columns INTEGER, file_bytes INTEGER, compressed_bytes INTEGER, uncompressed_bytes \
				 INTEGER"
			},
			Self::Schema => {
				"path TEXT, name TEXT, depth INTEGER, physical_type TEXT, type_length INTEGER, \
				 repetition TEXT, num_children INTEGER, converted_type TEXT, logical_type TEXT, \
				 precision INTEGER, scale INTEGER, field_id INTEGER"
			},
			Self::Metadata => {
				"row_group INTEGER, row_group_rows INTEGER, row_group_bytes INTEGER, column_id \
				 INTEGER, path TEXT, physical_type TEXT, num_values INTEGER, compression TEXT, \
				 encodings TEXT, compressed_bytes INTEGER, uncompressed_bytes INTEGER, null_count \
				 INTEGER, distinct_count INTEGER, stats_min, stats_max, data_page_offset INTEGER, \
				 dictionary_page_offset INTEGER, has_page_index INTEGER, has_bloom_filter INTEGER"
			},
			Self::KeyValue => "key TEXT, value TEXT",
		}
	}

	/// How many columns precede `file`.
	fn width(self) -> usize {
		self.columns().split(',').count()
	}

	fn rows(self, file: &File, source: &Source) -> Vec<Vec<Value>> {
		match self {
			Self::File => vec![file_row(file)],
			Self::Schema => {
				let mut rows = Vec::new();
				let root = file.metadata().file_metadata().schema();
				for field in root.get_fields() {
					schema_rows(field, "", 0, &mut rows);
				}
				rows
			},
			Self::Metadata => chunk_rows(file, source),
			Self::KeyValue => file
				.metadata()
				.file_metadata()
				.key_value_metadata()
				.into_iter()
				.flatten()
				.map(|kv| {
					vec![text_value(&kv.key), kv.value.as_deref().map_or(Value::Null, text_value)]
				})
				.collect(),
		}
	}
}

/// Registers every function on `db`.
pub fn register(db: &Connection) -> rusqlite::Result<()> {
	const MODULE: Module<'static, Listing> = Module::eponymous_only_module();
	for function in Function::ALL {
		db.create_module(function.name(), &MODULE, Some(function))?;
	}
	Ok(())
}

/// A function's table.
#[repr(C)]
struct Listing {
	/// SQLite's part; must come first.
	base:     ffi::sqlite3_vtab,
	function: Function,
	db:       *mut ffi::sqlite3,
}

// SAFETY: `base` comes first and `#[repr(C)]` keeps it there, as SQLite's
// casts between `sqlite3_vtab` and `Listing` need.
unsafe impl<'vtab> VTab<'vtab> for Listing {
	type Aux = Function;
	type Cursor = Listed<'vtab>;

	fn connect(
		db: &mut VTabConnection,
		aux: Option<&Function>,
		_module: &[u8],
		_database: &[u8],
		_table: &[u8],
		_args: &[&[u8]],
	) -> rusqlite::Result<(Cow<'static, CStr>, Self)> {
		let function = *aux.ok_or_else(|| {
			rusqlite::Error::ModuleError(aiden_i18n::tr!("table.missing_function").into_owned())
		})?;
		let sql = format!("CREATE TABLE x({}, file HIDDEN)", function.columns());
		let sql = CString::new(sql).map_err(|e| rusqlite::Error::ModuleError(e.to_string()))?;
		// SAFETY: SQLite hands `xConnect` its open connection.
		let handle = unsafe { db.handle() };
		Ok((Cow::Owned(sql), Self { base: ffi::sqlite3_vtab::default(), function, db: handle }))
	}

	fn best_index(&self, info: &mut IndexInfo) -> rusqlite::Result<bool> {
		let file = self.function.width() as c_int;
		let mut found = None;
		for (i, c) in info.constraints().enumerate() {
			if c.column() == file && c.operator() == IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ {
				if !c.is_usable() {
					// Ask for a plan where the file name is known.
					return Ok(false);
				}
				found = Some(i);
			}
		}
		if let Some(i) = found {
			let mut usage = info.constraint_usage(i);
			usage.set_argv_index(1);
			usage.set_omit(true);
			info.set_idx_num(1);
		}
		info.set_estimated_cost(1.0);
		Ok(true)
	}

	fn open(&'vtab mut self) -> rusqlite::Result<Listed<'vtab>> {
		let listing: &'vtab Self = self;
		Ok(Listed {
			base: ffi::sqlite3_vtab_cursor::default(),
			listing,
			file: Value::Null,
			rows: Vec::new(),
			at: 0,
		})
	}
}

/// A pass over a function's rows.
#[repr(C)]
struct Listed<'vtab> {
	/// SQLite's part; must come first.
	base:    ffi::sqlite3_vtab_cursor,
	listing: &'vtab Listing,
	file:    Value,
	rows:    Vec<Vec<Value>>,
	at:      usize,
}

// SAFETY: `base` comes first and `#[repr(C)]` keeps it there, as SQLite's
// casts between `sqlite3_vtab_cursor` and `Listed` need.
unsafe impl VTabCursor for Listed<'_> {
	fn filter(
		&mut self,
		idx_num: c_int,
		_: Option<&str>,
		args: &Filters<'_>,
	) -> rusqlite::Result<()> {
		let function = self.listing.function;
		let name = function.name().to_string_lossy();
		let path = if idx_num == 1 {
			args.get::<Option<String>>(0)?
		} else {
			None
		};
		let Some(path) = path else {
			return Err(rusqlite::Error::ModuleError(aiden_i18n::tr!(
				"table.parquet_usage",
				name = name
			)));
		};
		let resolved = vtab::resolve(self.listing.db, b"main", &path);
		let (file, source) = vtab::guarded(|| {
			let file = std::sync::Arc::new(File::open(&resolved)?);
			Ok((std::sync::Arc::clone(&file), Source::new(file)))
		})?;
		self.rows = function.rows(&file, &source);
		self.file = Value::Text(path);
		self.at = 0;
		Ok(())
	}

	fn next(&mut self) -> rusqlite::Result<()> {
		self.at += 1;
		Ok(())
	}

	fn eof(&self) -> bool {
		self.at >= self.rows.len()
	}

	fn column(&self, ctx: &mut Context, i: c_int) -> rusqlite::Result<()> {
		let row = &self.rows[self.at];
		match row.get(i as usize) {
			Some(value) => ctx.set_result(value),
			None => ctx.set_result(&self.file),
		}
	}

	fn rowid(&self) -> rusqlite::Result<i64> {
		Ok(self.at as i64)
	}
}

fn file_row(source: &File) -> Vec<Value> {
	let metadata = source.metadata();
	let file = metadata.file_metadata();
	let groups = metadata.row_groups();
	let compressed = groups.iter().map(|g| g.compressed_size()).sum::<i64>();
	let uncompressed = groups.iter().map(|g| g.total_byte_size()).sum::<i64>();
	let bytes = std::fs::metadata(source.path()).map_or(Value::Null, |m| int(m.len()));
	vec![
		file.created_by().map_or(Value::Null, text_value),
		Value::Integer(file.version().into()),
		Value::Integer(file.num_rows()),
		int(metadata.num_row_groups() as u64),
		int(file.schema_descr().num_columns() as u64),
		bytes,
		Value::Integer(compressed),
		Value::Integer(uncompressed),
	]
}

fn schema_rows(field: &Type, parent: &str, depth: i64, rows: &mut Vec<Vec<Value>>) {
	let info = field.get_basic_info();
	let path = if parent.is_empty() {
		info.name().to_owned()
	} else {
		format!("{parent}.{}", info.name())
	};
	let (physical, length, precision, scale) = match field {
		Type::PrimitiveType { physical_type, type_length, precision, scale, .. } => (
			text_value(&physical_type.to_string()),
			if *physical_type == PhysicalType::FIXED_LEN_BYTE_ARRAY {
				Value::Integer((*type_length).into())
			} else {
				Value::Null
			},
			(*precision > 0).then(|| Value::Integer((*precision).into())),
			(*precision > 0).then(|| Value::Integer((*scale).into())),
		),
		Type::GroupType { .. } => (Value::Null, Value::Null, None, None),
	};
	let children = if field.is_group() {
		Value::Integer(field.get_fields().len() as i64)
	} else {
		Value::Null
	};
	let converted = info.converted_type();
	rows.push(vec![
		text_value(&path),
		text_value(info.name()),
		Value::Integer(depth),
		physical,
		length,
		if info.has_repetition() {
			text_value(&info.repetition().to_string())
		} else {
			Value::Null
		},
		children,
		if converted == parquet::basic::ConvertedType::NONE {
			Value::Null
		} else {
			text_value(&converted.to_string())
		},
		info
			.logical_type_ref()
			.map_or(Value::Null, |t| text_value(&format!("{t:?}"))),
		precision.unwrap_or(Value::Null),
		scale.unwrap_or(Value::Null),
		if info.has_id() {
			Value::Integer(info.id().into())
		} else {
			Value::Null
		},
	]);
	if field.is_group() {
		for child in field.get_fields() {
			schema_rows(child, &path, depth + 1, rows);
		}
	}
}

fn chunk_rows(file: &File, source: &Source) -> Vec<Vec<Value>> {
	let metadata = file.metadata();
	let schema = metadata.file_metadata().schema_descr();
	let mut rows = Vec::new();
	for (g, group) in metadata.row_groups().iter().enumerate() {
		for (c, chunk) in group.columns().iter().enumerate() {
			// Statistics as the table shows them when the leaf is a
			// top-level column, else as Parquet stores them.
			let root = schema.get_column_root_idx(c);
			let bounds = source
				.columns
				.get(root)
				.filter(|_| file.leaf(root) == Some(c))
				.and_then(|column| column.chunks.get(g));
			let stats = chunk.statistics();
			let (min, max) = match bounds {
				Some(b) if b.min.is_some() || b.max.is_some() => (
					b.min.as_ref().map_or(Value::Null, Value::from),
					b.max.as_ref().map_or(Value::Null, Value::from),
				),
				_ => (
					stats.map_or(Value::Null, |s| physical(s, true)),
					stats.map_or(Value::Null, |s| physical(s, false)),
				),
			};
			let encodings = chunk
				.encodings()
				.map(|e| e.to_string())
				.collect::<Vec<_>>()
				.join(",");
			rows.push(vec![
				int(g as u64),
				Value::Integer(group.num_rows()),
				Value::Integer(group.total_byte_size()),
				int(c as u64),
				text_value(&chunk.column_path().string()),
				text_value(&chunk.column_type().to_string()),
				Value::Integer(chunk.num_values()),
				text_value(codec(chunk.compression())),
				text_value(&encodings),
				Value::Integer(chunk.compressed_size()),
				Value::Integer(chunk.uncompressed_size()),
				stats
					.and_then(Statistics::null_count_opt)
					.map_or(Value::Null, int),
				stats
					.and_then(Statistics::distinct_count_opt)
					.map_or(Value::Null, int),
				min,
				max,
				Value::Integer(chunk.data_page_offset()),
				chunk
					.dictionary_page_offset()
					.map_or(Value::Null, Value::Integer),
				Value::Integer(chunk.offset_index_offset().is_some().into()),
				Value::Integer(chunk.bloom_filter_offset().is_some().into()),
			]);
		}
	}
	rows
}

/// A codec's name, without its level.
const fn codec(compression: Compression) -> &'static str {
	match compression {
		Compression::UNCOMPRESSED => "UNCOMPRESSED",
		Compression::SNAPPY => "SNAPPY",
		Compression::GZIP(_) => "GZIP",
		Compression::LZO => "LZO",
		Compression::BROTLI(_) => "BROTLI",
		Compression::LZ4 => "LZ4",
		Compression::ZSTD(_) => "ZSTD",
		Compression::LZ4_RAW => "LZ4_RAW",
	}
}

/// A statistic as Parquet stores it: numbers as numbers, bytes as text
/// when UTF-8, else as a blob.
fn physical(stats: &Statistics, min: bool) -> Value {
	fn pick<T: Clone>(min: bool, lo: Option<&T>, hi: Option<&T>) -> Option<T> {
		if min { lo.cloned() } else { hi.cloned() }
	}
	let value = match stats {
		Statistics::Boolean(s) => {
			pick(min, s.min_opt(), s.max_opt()).map(|b| Value::Integer(b.into()))
		},
		Statistics::Int32(s) => pick(min, s.min_opt(), s.max_opt()).map(|v| Value::Integer(v.into())),
		Statistics::Int64(s) => pick(min, s.min_opt(), s.max_opt()).map(Value::Integer),
		Statistics::Float(s) => pick(min, s.min_opt(), s.max_opt()).map(|v| Value::Real(v.into())),
		Statistics::Double(s) => pick(min, s.min_opt(), s.max_opt()).map(Value::Real),
		Statistics::Int96(_) => None,
		Statistics::ByteArray(s) => pick(min, s.min_opt(), s.max_opt()).map(|b| bytes(b.data())),
		Statistics::FixedLenByteArray(s) => {
			pick(min, s.min_opt(), s.max_opt()).map(|b| bytes(b.data()))
		},
	};
	value.unwrap_or(Value::Null)
}

fn bytes(data: &[u8]) -> Value {
	std::str::from_utf8(data).map_or_else(|_| Value::Blob(data.to_vec()), text_value)
}

fn text_value(text: &str) -> Value {
	Value::Text(text.to_owned())
}

fn int(n: u64) -> Value {
	i64::try_from(n).map_or(Value::Real(n as f64), Value::Integer)
}
