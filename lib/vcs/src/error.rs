//! Error type of repository discovery, diff rendering and patch application.

use std::{fmt, io, path::PathBuf};

use aiden_i18n::tr;

/// Crate-wide result alias.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Unified error for all VCS operations.
#[derive(Debug)]
pub enum Error {
	/// The directory is not inside a git repository.
	NotARepository {
		/// Directory the lookup started from.
		path: PathBuf,
	},

	/// A 3-way patch application hit conflicting changes.
	Conflict {
		/// Worktree-relative paths left in a conflicted state.
		paths: Vec<String>,
	},

	/// A patch did not apply (context mismatch, missing file, malformed input).
	PatchFailed {
		/// Human-readable reason, including the offending path when known.
		message: String,
	},

	/// A read through the git CLI (reftable refs, the working-tree summary)
	/// exceeded its deadline and was killed.
	CliTimeout {
		/// Rendered command line.
		command: String,
	},

	/// No git on the search path runs, so nothing ran: why (each one tried
	/// and how it failed, or none found).
	NoGit(String),

	/// Filesystem error outside any more specific failure mode.
	Io(io::Error),

	/// An underlying gix failure that has no dedicated variant.
	Backend {
		/// Operation being performed (`"git diff"`, `"git apply"`, …).
		context: &'static str,
		/// Backend error rendered as text (full source chain).
		message: String,
	},

	/// The rendered output crossed the caller's byte cap
	/// (`DiffOptions::max_bytes`); the operation stopped without producing it.
	OutputTooLarge {
		/// Operation name (camelCase).
		operation: &'static str,
		/// The cap that was crossed, in bytes.
		limit:     usize,
	},
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::NotARepository { path } => {
				f.write_str(&tr!("error.not_a_repository", path = path.to_string_lossy()))
			},
			Self::Conflict { paths } => f.write_str(&tr!("error.conflict", count = paths.len())),
			Self::PatchFailed { message } => {
				f.write_str(&tr!("error.patch_failed", message = message))
			},
			Self::CliTimeout { command } => f.write_str(&tr!("error.cli_timeout", command = command)),
			Self::NoGit(message) => f.write_str(message),
			Self::Io(error) => fmt::Display::fmt(error, f),
			Self::Backend { context, message } => {
				f.write_str(&tr!("error.backend", context = *context, message = message))
			},
			Self::OutputTooLarge { operation, limit } => {
				f.write_str(&tr!("error.output_too_large", operation = *operation, limit = *limit))
			},
		}
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Io(error) => std::error::Error::source(error),
			_ => None,
		}
	}
}

impl From<io::Error> for Error {
	fn from(error: io::Error) -> Self {
		Self::Io(error)
	}
}

impl Error {
	/// Wrap an arbitrary backend error with the operation it occurred in.
	pub fn backend(context: &'static str, err: impl std::fmt::Display) -> Self {
		Self::Backend { context, message: err.to_string() }
	}
}
