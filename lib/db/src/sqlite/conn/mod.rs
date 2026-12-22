//! One SQLite connection and everything the SQLite block does through it.
//!
//! Opening (a file, a new file, in memory,
//! read-only), the schema it reads back after every structure change,
//! attaching, the savepoints every edit happens in (Write Changes = release
//! them all, Revert Changes = roll them all back, Undo = back to the last
//! undo point), pragmas with DB4S's special cases, record edits, table
//! creation and renaming, extensions, the `REGEXP`, composite-key and
//! collation helpers it registers, paged reads, and the log of every
//! statement it runs.
//!
//! Every method is synchronous; the UI calls them on the worker through
//! [`crate::sqlite::Db::call`]. DB4S's "the database is busy: abort the other
//! operation?" prompt becomes the worker's queue plus
//! [`crate::sqlite::Db::interrupt`].

use std::{
	path::{Path, PathBuf},
	sync::Arc,
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::sqlite::{
	Class, Value,
	schema::{Field, Table},
};

#[cfg(native)]
mod engine;

#[cfg(native)]
pub use engine::{Ahead, Conn};

/// Where a log entry came from (the SQL Log's three sources).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
	/// The user's own SQL (Execute SQL, filters they typed).
	User,
	/// SQL the application generated (browsing, edits, schema reads).
	App,
	/// SQLite's error log (`SQLITE_CONFIG_LOG`): `(code) message`, as DB4S's
	/// Error Log shows it. Process-wide, so every open connection's log
	/// gets every entry.
	Error,
}

/// One logged statement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
	/// Who issued it.
	pub source: Source,
	/// The statement as run (bound values expanded).
	pub sql:    String,
}

/// Every statement a connection ran, shared between the worker and the UI.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<LogInner>>);

impl std::fmt::Debug for Log {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Log")
			.field("seq", &self.0.lock().seq)
			.finish_non_exhaustive()
	}
}

#[derive(Default)]
struct LogInner {
	entries: Vec<Entry>,
	/// Bumped on every change, so views redraw only when it moved.
	seq:     u64,
}

impl Log {
	/// Appends a statement, trimmed like DB4S's `logSQL`.
	pub fn push(&self, source: Source, sql: impl Into<String>) {
		let sql = sql.into();
		let trimmed = sql.trim();
		let sql = if trimmed.len() == sql.len() {
			sql
		} else {
			trimmed.to_owned()
		};
		let mut log = self.0.lock();
		log.entries.push(Entry { source, sql });
		log.seq += 1;
	}

	/// Forgets the statements from `source` (the log's Clear).
	pub fn clear(&self, source: Source) {
		let mut log = self.0.lock();
		log.entries.retain(|e| e.source != source);
		log.seq += 1;
	}

	/// The entries after the first `seen` (every source), oldest first: what
	/// a mirror of a log nobody clears still lacks.
	pub fn since(&self, seen: usize) -> Vec<Entry> {
		self
			.0
			.lock()
			.entries
			.get(seen..)
			.map_or_default(<[Entry]>::to_vec)
	}

	/// Appends entries taken from another log (a mirror).
	pub fn extend(&self, entries: Vec<Entry>) {
		if entries.is_empty() {
			return;
		}
		let mut log = self.0.lock();
		log.entries.extend(entries);
		log.seq += 1;
	}

	/// The change counter: equal counters, equal logs.
	pub fn seq(&self) -> u64 {
		self.0.lock().seq
	}

	/// The statements from `source`, oldest first.
	pub fn entries(&self, source: Source) -> Vec<Entry> {
		self
			.0
			.lock()
			.entries
			.iter()
			.filter(|e| e.source == source)
			.cloned()
			.collect()
	}
}

/// The savepoint every edit sets once (unique) until Write or Revert
/// (DB4S's default savepoint name).
pub const RESTOREPOINT: &str = "RESTOREPOINT";

/// The non-unique savepoint set before every single write, so Undo rolls
/// back only the last one (DB4S `setUndoSavepoint`).
pub const UNDOPOINT: &str = "UNDOPOINT";

/// The values the Edit Pragmas journal-mode choice offers, in order
/// (DB4S `journalModeValues`).
pub const JOURNAL_MODES: [&str; 6] = ["DELETE", "TRUNCATE", "PERSIST", "MEMORY", "WAL", "OFF"];

/// The values the Edit Pragmas locking-mode choice offers, in order
/// (DB4S `lockingModeValues`).
pub const LOCKING_MODES: [&str; 2] = ["NORMAL", "EXCLUSIVE"];

/// What to open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
	/// An existing database file. A file (or its directory) that is not
	/// writable opens read-only whatever `read_only` says.
	///
	/// A Parquet file opens read-only as a database in memory holding one
	/// [`parquet`](crate::parquet) virtual table over the file, which
	/// Browse Data and Execute SQL query in place.
	File {
		/// The file.
		path:      PathBuf,
		/// Open read-only (DB4S Open Database Read Only).
		read_only: bool,
	},
	/// A new database file (DB4S New Database): written with a valid header
	/// in the default encoding, then opened like [`Target::File`].
	Create(PathBuf),
	/// A temporary database in memory (DB4S New In-Memory Database); never
	/// read-only, lost on close.
	Memory,
}

impl Target {
	/// `path`, writable.
	pub fn file(path: impl Into<PathBuf>) -> Self {
		Self::File { path: path.into(), read_only: false }
	}
}

/// The text encoding new databases get (DB4S `db/defaultencoding`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NewEncoding {
	/// UTF-8 (the default).
	#[default]
	Utf8,
	/// UTF-16 in the machine's byte order.
	Utf16,
	/// UTF-16 little endian.
	Utf16le,
	/// UTF-16 big endian.
	Utf16be,
}

impl NewEncoding {
	/// Every choice, in the order the preference lists them.
	pub const ALL: [Self; 4] = [Self::Utf8, Self::Utf16, Self::Utf16le, Self::Utf16be];

	/// The name `PRAGMA encoding` takes and shows.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Utf8 => "UTF-8",
			Self::Utf16 => "UTF-16",
			Self::Utf16le => "UTF-16le",
			Self::Utf16be => "UTF-16be",
		}
	}
}

/// What happens when a statement needs a collation SQLite doesn't know
/// (DB4S asks "Collation needed! Proceed?" unless told not to ask again,
/// then registers a byte-comparing stand-in).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Collations {
	/// Ask first: the collation stays missing, so the statement fails with
	/// [`crate::sqlite::Error::CollationNeeded`] (its name also in
	/// [`Conn::pending_collations`]) until the user allows it
	/// ([`Conn::allow_collation`]) and the UI retries.
	#[default]
	Ask,
	/// Don't ask again (DB4S `db/dont_ask_collation`): register the
	/// stand-in at once and remember its name ([`Conn::auto_collations`]).
	Fallback,
}

/// The collation a "no such collation sequence: NAME" message names (what
/// SQLite says, and Execute SQL's statement error shows, while a needed
/// collation waits for [`Conn::allow_collation`]).
pub fn needed_collation(message: &str) -> Option<&str> {
	message
		.strip_prefix("no such collation sequence: ")
		.map(str::trim)
		.filter(|name| !name.is_empty())
}

/// The DB4S preferences that shape a connection; [`Default`] is DB4S's
/// defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenOptions {
	/// `PRAGMA foreign_keys` at open (`db/foreignkeys`, on).
	pub foreign_keys:            bool,
	/// Register the `REGEXP` function (`extensions/disableregex` off).
	pub regex:                   bool,
	/// Let SQL call `load_extension()` (`extensions/enable_load_extension`,
	/// off).
	pub load_extension_from_sql: bool,
	/// Extension libraries loaded at open (`extensions/list` plus the
	/// enabled `extensions/builtin` ones).
	pub extensions:              Vec<PathBuf>,
	/// SQL run after opening a writable database (`db/defaultsqltext`).
	pub startup_sql:             String,
	/// The encoding of databases created through [`Target::Create`].
	pub encoding:                NewEncoding,
	/// Unknown collations: ask first or stand in at once.
	pub collations:              Collations,
}

impl Default for OpenOptions {
	fn default() -> Self {
		Self {
			foreign_keys:            true,
			regex:                   true,
			load_extension_from_sql: false,
			extensions:              Vec::new(),
			startup_sql:             String::new(),
			encoding:                NewEncoding::Utf8,
			collations:              Collations::Ask,
		}
	}
}

/// What went wrong while opening without stopping it (DB4S shows each as
/// a warning and keeps the database open).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenReport {
	/// Extensions that failed to load, with SQLite's message.
	pub extension_errors:  Vec<(PathBuf, String)>,
	/// The startup SQL's error, if it failed.
	pub startup_sql_error: Option<String>,
}

/// Rows a query returned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rows {
	/// The result column names.
	pub columns:   Vec<String>,
	/// Each column's declared type when it comes straight from a table
	/// column.
	pub decltypes: Vec<Option<String>>,
	/// The rows, each as wide as `columns`.
	pub rows:      Vec<Vec<Value>>,
}

/// A schema object's kind, for [`Conn::drop_object`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectKind {
	/// `TABLE`.
	Table,
	/// `VIEW`.
	View,
	/// `INDEX`.
	Index,
	/// `TRIGGER`.
	Trigger,
}

impl ObjectKind {
	/// The keyword in `CREATE`/`DROP` statements.
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Table => "TABLE",
			Self::View => "VIEW",
			Self::Index => "INDEX",
			Self::Trigger => "TRIGGER",
		}
	}
}

/// How the grid stores an edited cell: the column's DB4S type (the
/// field's DB4S affinity for a table, the first row's value class for a
/// query result) and whether it is an integer primary-key column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditColumn {
	/// [`Class::Integer`] or [`Class::Real`] store numeric text as numbers;
	/// anything else stores text.
	pub class:      Class,
	/// An integer column in the primary key: an empty edit becomes `0`
	/// (SQLite would refuse it with "datatype mismatch").
	pub integer_pk: bool,
}

impl EditColumn {
	/// The column `field` of `table` as DB4S's `SqliteTableModel` types it
	/// (`Field::affinity`: integer, text, blob or float by DB4S's type-name
	/// lists, blob otherwise).
	pub fn of(table: &Table, field: &Field) -> Self {
		let class = if field.is_integer() {
			Class::Integer
		} else if field.is_text() {
			Class::Text
		} else if field.is_blob() {
			Class::Blob
		} else if field.is_real() || field.is_numeric() {
			Class::Real
		} else {
			Class::Blob
		};
		let integer_pk = field.is_integer()
			&& table
				.primary_key_columns()
				.iter()
				.any(|c| !c.is_expr && c.name_or_expr == field.name);
		Self { class, integer_pk }
	}
}

/// The value an in-place edit stores (DB4S `setTypedData`, non-blob).
///
/// An empty edit of an integer primary-key column is `0`; numeric text in
/// an integer or float column becomes that number; everything else is
/// text. Setting `NULL` or a blob bypasses this.
pub fn coerce_edit(text: &str, column: EditColumn) -> Value {
	let text = if text.is_empty() && column.integer_pk {
		"0"
	} else {
		text
	};
	match column.class {
		Class::Integer if let Ok(i) = text.trim().parse::<i64>() => Value::Integer(i),
		Class::Real if let Ok(f) = text.trim().parse::<f64>() => Value::Real(f),
		_ => Value::Text(text.to_owned()),
	}
}

/// A savepoint name nobody else uses: `db4s_<identifier>_<nanoseconds>`
/// (DB4S `generateSavepointName`), for imports, dialogs and table rebuilds
/// that need their own point to revert to.
pub fn generate_savepoint_name(identifier: &str) -> String {
	let nanos = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or_default(|d| d.as_nanos());
	format!("db4s_{identifier}_{nanos}")
}

/// The schema alias DB4S proposes when attaching `path`: the file name up
/// to its first dot (`QFileInfo::baseName`).
pub fn default_alias(path: &Path) -> String {
	let name = path
		.file_name()
		.map_or_default(|n| n.to_string_lossy().into_owned());
	match name.split_once('.') {
		Some((base, _)) => base.to_owned(),
		None => name,
	}
}
