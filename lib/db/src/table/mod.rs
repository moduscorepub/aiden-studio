//! Data files of any format as read-only SQLite virtual tables.
//!
//! A format implements [`Table`]: its columns as Arrow fields, its rows in
//! chunks that read independently (Parquet row groups, blocks of CSV
//! lines), what it knows of each chunk's values, and a reader of one column
//! over some rows. Everything else is shared:
//!
//! - [`vtab`] is the virtual table: `xBestIndex` plans, rowid bounds and, when
//!   a statement has no `WHERE`, its `LIMIT … OFFSET` and served sorts;
//! - [`prune`] skips the chunks and pages whose statistics rule out a `WHERE`
//!   comparison; SQLite still tests every row it gets;
//! - [`scan`] decodes columns lazily, only those SQLite asks a value of;
//! - [`sort`] serves `ORDER BY … LIMIT` from the key columns alone;
//! - [`cell`] and [`text`] are what each Arrow type becomes in SQLite, and
//!   [`compare`] SQLite's comparison rules, so pruning agrees with SQLite.
//!
//! [`register`] adds the module of every table format in
//! [`crate::format::FORMATS`] to a connection; [`load`] opens a large file
//! on its leading rows while the rest is read.

pub mod cell;
pub mod compare;
pub mod input;
pub mod load;
pub mod prune;
pub mod scan;
pub mod sort;
pub mod source;
#[cfg(test)]
pub mod testing;
pub mod text;
pub mod vtab;

use std::{
	fmt,
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{ArrayRef, UInt64Array};
use arrow_schema::Fields;
use rusqlite::{Connection, vtab::Module};
pub use source::Source;

use crate::format::{FORMATS, Opens};

/// A file's rows as one format reads them.
pub trait Table: Send + Sync + fmt::Debug {
	/// The file (errors name it).
	fn path(&self) -> &Path;

	/// The columns, in order, as the Arrow fields [`Table::read`] decodes.
	fn fields(&self) -> &Fields;

	/// The rows of each chunk, in order and adjacent from row 0: what
	/// statistics describe and what is read as a unit.
	fn chunks(&self) -> &[Range<u64>];

	/// What the format knows of column `column` in each chunk; `None`
	/// without statistics.
	fn statistics(&self, column: usize) -> Option<Statistics>;

	/// Column `column`'s pages in chunk `chunk`: their rows (absolute) and
	/// statistics; `None` without a page index.
	fn pages(&self, column: usize, chunk: usize) -> Option<(Vec<Range<u64>>, Statistics)> {
		let _ = (column, chunk);
		None
	}

	/// About how many bytes column `column` decodes to (served sorts stay
	/// under a budget).
	fn size(&self, column: usize) -> u64;

	/// Column `column`'s values over `rows` (sorted, disjoint), in batches
	/// of about `batch` rows.
	///
	/// # Errors
	///
	/// The file can't be read, or no longer holds what it was opened with.
	fn read(&self, column: usize, rows: &[Range<u64>], batch: usize) -> Result<Batches, Error>;

	/// Every value of each of `columns` over `rows`, one array a column. A
	/// served sort gathers its page with it: a format that decodes whole
	/// rows (CSV) reads each once for all columns; by default each column
	/// reads on its own.
	///
	/// # Errors
	///
	/// As [`Table::read`].
	fn read_columns(&self, columns: &[usize], rows: &[Range<u64>]) -> Result<Vec<ArrayRef>, Error> {
		let count = rows.iter().map(|r| r.end - r.start).sum::<u64>() as usize;
		columns
			.iter()
			.map(|&column| {
				let arrays = self
					.read(column, rows, count.max(1))?
					.collect::<Result<Vec<_>, Error>>()?;
				concat(self, column, &arrays)
			})
			.collect()
	}
}

/// `values` with string and binary views copied into buffers of their own,
/// so a few rows kept don't hold on to the chunk they were decoded from.
pub fn compact(values: ArrayRef) -> ArrayRef {
	use arrow_array::cast::AsArray as _;
	match values.data_type() {
		arrow_schema::DataType::Utf8View => Arc::new(values.as_string_view().gc()),
		arrow_schema::DataType::BinaryView => Arc::new(values.as_binary_view().gc()),
		_ => values,
	}
}

/// `arrays`, column `column`'s values in parts, as one array.
///
/// # Errors
///
/// The parts don't fit together (a corrupt file).
pub fn concat(
	table: &(impl Table + ?Sized),
	column: usize,
	arrays: &[ArrayRef],
) -> Result<ArrayRef, Error> {
	match arrays {
		[one] => Ok(Arc::clone(one)),
		[] => Ok(arrow_array::new_empty_array(table.fields()[column].data_type())),
		_ => {
			let parts = arrays.iter().map(AsRef::as_ref).collect::<Vec<_>>();
			arrow_select::concat::concat(&parts)
				.map_err(|source| Error::Arrow { path: table.path().to_owned(), source })
		},
	}
}

/// A column's statistics: one entry per chunk (or page), as the column's
/// Arrow type; a `NULL` entry is unknown.
#[derive(Debug)]
pub struct Statistics {
	/// No value is below this.
	pub mins:  ArrayRef,
	/// No value is above this.
	pub maxes: ArrayRef,
	/// How many values are `NULL`; `None` when unknown everywhere.
	pub nulls: Option<UInt64Array>,
}

/// What [`Table::read`] returns: the values, batch by batch.
pub type Batches = Box<dyn Iterator<Item = Result<ArrayRef, Error>> + Send>;

/// Opens the file at `path` as a [`Table`]; `options` are the `name=value`
/// arguments after the file in `CREATE VIRTUAL TABLE … USING module('file',
/// …)`.
pub type Open = fn(&Path, &[(String, String)]) -> Result<Arc<dyn Table>, Error>;

/// Registers the module (and SQL functions) of every table format on `db`.
///
/// # Errors
///
/// SQLite refuses a registration (out of memory).
pub fn register(db: &Connection) -> rusqlite::Result<()> {
	const MODULE: Module<'static, vtab::Virtual> = Module::read_only_module();
	for format in FORMATS {
		if let Opens::Table(table) = &format.opens {
			db.create_module(table.module, &MODULE, Some(table.open))?;
			if let Some(functions) = table.functions {
				functions(db)?;
			}
		}
	}
	Ok(())
}

/// The statement making `path` table `name` of the main schema through
/// virtual table module `module`.
pub fn create_sql(module: &str, name: &str, path: &Path) -> String {
	create_sql_with(module, name, path, &[])
}

/// Like [`create_sql`], with extra `key='value'` module arguments.
pub fn create_sql_with(module: &str, name: &str, path: &Path, options: &[(&str, &str)]) -> String {
	let path = path.to_string_lossy().replace('\'', "''");
	let mut sql =
		format!("CREATE VIRTUAL TABLE \"main\".{} USING {module}('{path}'", source::quote(name));
	for &(key, value) in options {
		let value = value.replace('\'', "''");
		sql.push_str(", ");
		sql.push_str(key);
		sql.push_str("='");
		sql.push_str(&value);
		sql.push('\'');
	}
	sql.push(')');
	sql
}

/// Runs `create` (a [`create_sql`] statement) on `db` with `table` as the
/// file it names, already open, instead of opening the file again.
///
/// # Errors
///
/// SQLite refuses the statement.
pub fn create_with(db: &Connection, create: &str, table: Arc<dyn Table>) -> rusqlite::Result<()> {
	vtab::handing(table, || db.execute_batch(create))
}

/// Why a file can't be read as a table.
#[derive(Debug)]
pub enum Error {
	/// The file can't be opened or read.
	Io {
		/// The file.
		path:   PathBuf,
		/// What the system said.
		source: std::io::Error,
	},
	/// The file isn't in the format, or is corrupt, cut short or encoded in
	/// a way the format's reader doesn't take.
	Format {
		/// The file.
		path:   PathBuf,
		/// The format's name.
		format: &'static str,
		/// What its reader said.
		source: Box<dyn std::error::Error + Send + Sync>,
	},
	/// Decoded values didn't fit together (a corrupt file).
	Arrow {
		/// The file.
		path:   PathBuf,
		/// What Arrow said.
		source: arrow_schema::ArrowError,
	},
	/// A `CREATE VIRTUAL TABLE` argument the module doesn't take.
	Usage(String),
	/// SQLite failed handing over a value list.
	Sqlite(String),
	/// The statement was interrupted while sorting.
	Interrupted,
	/// The file holds fewer rows than when it was opened.
	Changed(PathBuf),
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Io { path, source } => f.write_str(&aiden_i18n::tr!(
				"table.read",
				path = path.display().to_string(),
				source = source.to_string()
			)),
			Self::Format { path, format, source } => f.write_str(&aiden_i18n::tr!(
				"table.format",
				path = path.display().to_string(),
				format = *format,
				source = source.to_string()
			)),
			Self::Arrow { path, source } => f.write_str(&aiden_i18n::tr!(
				"table.decode",
				path = path.display().to_string(),
				source = source.to_string()
			)),
			Self::Usage(message) | Self::Sqlite(message) => f.write_str(message),
			Self::Interrupted => f.write_str(&aiden_i18n::tr!("database.interrupted")),
			Self::Changed(path) => {
				f.write_str(&aiden_i18n::tr!("table.changed", path = path.display().to_string()))
			},
		}
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Io { source, .. } => Some(source),
			Self::Format { source, .. } => Some(source.as_ref()),
			Self::Arrow { source, .. } => Some(source),
			_ => None,
		}
	}
}
