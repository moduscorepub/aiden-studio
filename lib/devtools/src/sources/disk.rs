//! Finds a stylesheet's source file on disk.
//!
//! Under the checkout root above a starting directory, it is the one file
//! named like the sheet whose content equals the sheet's original text. Runs
//! on a worker thread ([`Finder`]); the answer wakes the devtools window.

use std::{
	fs,
	path::{Path, PathBuf},
};

use aiden_thread::{Builder, Qos, Wake};

/// Directories never searched: build output, dependencies, VCS data.
const SKIP: &[&str] = &["target", "node_modules", "dist", "build", "vendor"];

/// The answer to one lookup: the sheet and its file, if exactly one matched.
pub type Found = (String, Option<PathBuf>);

/// Looks sheets up on worker threads.
pub struct Finder {
	/// Where workers answer.
	tx: flume::Sender<Found>,
	/// Answers not yet taken.
	rx: flume::Receiver<Found>,
}

impl Default for Finder {
	fn default() -> Self {
		let (tx, rx) = flume::unbounded();
		Self { tx, rx }
	}
}

impl Finder {
	/// Starts looking up sheet `name` with original text `text`, from the
	/// crate selected by Cargo, or the working directory; `wake` runs once
	/// it answered.
	pub fn find(&self, name: String, text: std::sync::Arc<str>, wake: Wake) {
		let tx = self.tx.clone();
		let start = std::env::var_os("CARGO_MANIFEST_DIR")
			.map_or_else(|| std::env::current_dir().unwrap_or_default(), PathBuf::from);
		// A dedicated thread: the walk blocks on the disk. The user asked
		// for the source.
		let spawned = Builder::new("devtools-sources-find", Qos::User).spawn(move || {
			let path = find(&start, &name, &text);
			tracing::debug!(sheet = %name, ?path, "devtools source lookup");
			if tx.send((name, path)).is_ok() {
				wake.wake();
			}
		});
		if let Err(err) = spawned {
			tracing::warn!(%err, "devtools source lookup could not start");
		}
	}

	/// Answers that arrived.
	pub fn drain(&self) -> Vec<Found> {
		let mut out = Vec::new();
		while let Ok(found) = self.rx.try_recv() {
			out.push(found);
		}
		out
	}
}

/// The nearest checkout root above `start`, or `start` itself. Cargo's
/// workspace lockfile survives lightweight checkouts with no Git metadata.
pub fn root(start: &Path) -> PathBuf {
	start
		.ancestors()
		.find(|dir| dir.join(".git").exists() || dir.join("Cargo.lock").is_file())
		.unwrap_or(start)
		.to_path_buf()
}

/// The single file under the [`root`] above `start` named like sheet `name`
/// whose content is `text`; `None` when none or several match.
pub fn find(start: &Path, name: &str, text: &str) -> Option<PathBuf> {
	let file_name = Path::new(name).file_name()?;
	let mut found = None;
	let mut stack = vec![root(start)];
	while let Some(dir) = stack.pop() {
		let Ok(entries) = fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.flatten() {
			let Ok(kind) = entry.file_type() else {
				continue;
			};
			let entry_name = entry.file_name();
			if kind.is_dir() {
				let skip = entry_name
					.to_str()
					.is_none_or(|n| n.starts_with('.') || SKIP.contains(&n));
				if !skip {
					stack.push(entry.path());
				}
			} else if kind.is_file() && entry_name == file_name {
				let same_size = entry
					.metadata()
					.is_ok_and(|m| usize::try_from(m.len()).is_ok_and(|len| len == text.len()));
				if same_size && fs::read(entry.path()).is_ok_and(|bytes| bytes == text.as_bytes()) {
					if found.is_some() {
						return None;
					}
					found = Some(entry.path());
				}
			}
		}
	}
	found
}
