//! Temporary directories for the transfer tests.
//!
//! Tests run in parallel and share one process, so names carry a process id and
//! a counter, and the directory is removed when the guard is dropped, including
//! while unwinding from a failed assertion.

use std::{
	path::{Path, PathBuf},
	sync::atomic::{AtomicU64, Ordering},
};

/// A directory that is deleted when it goes out of scope.
pub(crate) struct TempDir {
	path: PathBuf,
}

impl TempDir {
	/// Creates a fresh empty directory whose name starts with `prefix`.
	pub(crate) fn new(prefix: &str) -> Self {
		static COUNTER: AtomicU64 = AtomicU64::new(0);
		let n = COUNTER.fetch_add(1, Ordering::Relaxed);
		let path =
			std::env::temp_dir().join(format!("aiden-term-{prefix}-{}-{n}", std::process::id()));
		let _ = std::fs::remove_dir_all(&path);
		std::fs::create_dir_all(&path).expect("could not create a temporary directory");
		Self { path }
	}

	/// The directory itself.
	pub(crate) fn path(&self) -> &Path {
		&self.path
	}

	/// A path inside the directory.
	pub(crate) fn join(&self, name: &str) -> PathBuf {
		self.path.join(name)
	}
}

impl Drop for TempDir {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.path);
	}
}
