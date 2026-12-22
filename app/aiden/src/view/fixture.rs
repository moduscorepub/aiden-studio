//! [`Fixture`]: a file a world command reads (`feed "<file>"`, `surface-play
//! "<file.jsonl>"`, `file open …`).
//!
//! The path is taken as given when it exists from the current directory, else
//! under the crate: goldens run from the repository or the crate.
//!
//! The crate is `AIDEN_FIXTURE_ROOT` (see the [`super::world`] docs); the
//! web client runs no world commands and takes paths as given.

use std::{
	fmt,
	path::{Path, PathBuf},
	str::FromStr,
};

use aiden_window::grammar::Arg;

/// A fixture file's path, resolved when read ([`FromStr`]) and spelled as
/// written, so a command reads the same on every machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fixture {
	/// The path as written.
	given: String,
	/// Where it resolved to.
	path:  PathBuf,
}

impl Fixture {
	/// The resolved path.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// `path`, spelled as `given`.
	pub const fn resolved(given: String, path: PathBuf) -> Self {
		Self { given, path }
	}
}

impl FromStr for Fixture {
	type Err = String;

	fn from_str(given: &str) -> Result<Self, String> {
		let path = PathBuf::from(given.trim());
		let path = if path.is_absolute() || path.exists() {
			path
		} else {
			under_crate(path)?
		};
		Ok(Self { given: given.to_owned(), path })
	}
}

/// `path` under the crate directory (`AIDEN_FIXTURE_ROOT`).
#[cfg(native)]
fn under_crate(path: PathBuf) -> Result<PathBuf, String> {
	aiden_harness::fixture_root!()
		.map(|root| root.join(path))
		.map_err(|e| e.to_string())
}

/// The web client has no crate directory: the path as given.
#[cfg(wasm)]
#[expect(clippy::unnecessary_wraps, reason = "the desktop's, which can fail, has this signature")]
const fn under_crate(path: PathBuf) -> Result<PathBuf, String> {
	Ok(path)
}

impl fmt::Display for Fixture {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.given)
	}
}

impl Arg for Fixture {}
