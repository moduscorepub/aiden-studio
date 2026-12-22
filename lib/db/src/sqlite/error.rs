//! The engine's errors.

/// What went wrong in the engine.
#[derive(Debug)]
pub enum Error {
	/// SQLite refused (its message, as `sqlite3_errmsg` words it).
	#[cfg(native)]
	Sqlite(rusqlite::Error),
	/// Reading or writing a file.
	Io(std::io::Error),
	/// SQL the engine could not parse (a `CREATE` statement, a filter).
	Parse(String),
	/// No database is open.
	Closed,
	/// The operation was interrupted ([`crate::sqlite::Db::interrupt`]) or
	/// canceled.
	Interrupted,
	/// The database is open read-only and the operation would write
	/// (setting a savepoint, as DB4S refuses it).
	ReadOnly,
	/// A statement needs a collation SQLite doesn't have and the user has
	/// not allowed its stand-in yet (DB4S's "Collation needed! Proceed?"):
	/// ask, then [`crate::sqlite::conn::Conn::allow_collation`] and retry.
	CollationNeeded(String),
	/// Anything else, worded for people.
	Message(String),
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			#[cfg(native)]
			Self::Sqlite(error) => std::fmt::Display::fmt(error, f),
			Self::Io(error) => std::fmt::Display::fmt(error, f),
			Self::Parse(message) | Self::Message(message) => f.write_str(message),
			Self::Closed => f.write_str(&aiden_i18n::tr!("database.closed")),
			Self::Interrupted => f.write_str(&aiden_i18n::tr!("database.interrupted")),
			Self::ReadOnly => f.write_str(&aiden_i18n::tr!("database.read_only")),
			Self::CollationNeeded(name) => {
				f.write_str(&aiden_i18n::tr!("database.missing_collation", name = name))
			},
		}
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Io(error) => Some(error),
			_ => None,
		}
	}
}

impl From<std::io::Error> for Error {
	fn from(error: std::io::Error) -> Self {
		Self::Io(error)
	}
}

#[cfg(native)]
impl From<rusqlite::Error> for Error {
	/// SQLite's errors, except `SQLITE_INTERRUPT` which is
	/// [`Error::Interrupted`] so callers tell a stop from a failure, and a
	/// missing collation, which is [`Error::CollationNeeded`] so the UI
	/// can ask for it.
	fn from(error: rusqlite::Error) -> Self {
		if let rusqlite::Error::SqliteFailure(_, Some(message)) = &error
			&& let Some(name) = crate::sqlite::conn::needed_collation(message)
		{
			return Self::CollationNeeded(name.to_owned());
		}
		match error.sqlite_error_code() {
			Some(rusqlite::ErrorCode::OperationInterrupted) => Self::Interrupted,
			_ => Self::Sqlite(error),
		}
	}
}

/// The engine's result.
pub type Result<T, E = Error> = std::result::Result<T, E>;
