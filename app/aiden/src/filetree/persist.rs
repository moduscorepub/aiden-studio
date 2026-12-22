//! What the Files pane remembers per root across restarts.
//!
//! Open folders,
//! the scroll anchor (the top row's path and offset) and the selection, in
//! `files.json` beside `settings.json`, most recently used 64 roots, keyed
//! by the host's identity and the root's path; the tab it showed
//! ([`super::FilesTab`]); and each folder's manual order (Sort by Manual),
//! keyed by the host's identity and the folder's path, whatever root shows
//! it. Writes are debounced
//! ([`FLUSH_AFTER`]) and atomic (temp file, then rename), off the UI
//! thread. One shared writer serializes every window's saves, coalescing
//! queued documents for the same directory; quitting drains it before a
//! synchronous save. Headless sessions never read or write it.

use std::{
	collections::BTreeMap,
	path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use super::FilesTab;

/// The file's name in the configuration directory.
#[cfg(native)]
const FILE: &str = "files.json";
/// Roots remembered.
const MAX_ROOTS: usize = 64;
/// Open folders remembered per root.
pub const MAX_OPEN: usize = 4096;
/// How long after a change the file is written.
const FLUSH_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// The shared writer keeps windows from racing on the same temporary file.
#[cfg(native)]
static WRITER: parking_lot::Mutex<Option<Writer>> = parking_lot::Mutex::new(None);

/// A document waiting to be written.
#[cfg(native)]
struct Write {
	dir:  PathBuf,
	text: Vec<u8>,
}

#[cfg(native)]
impl Write {
	/// Replaces the saved state atomically.
	fn save(self) {
		let Self { dir, text } = self;
		let _span = tracing::debug_span!("filetree_state_save", path = %dir.display(),
			bytes = text.len())
		.entered();
		if let Err(error) = std::fs::create_dir_all(&dir) {
			tracing::warn!(path = %dir.display(), error = %error,
				"cannot create filetree state directory");
		}
		let path = dir.join(FILE);
		let tmp = path.with_added_extension("tmp");
		match std::fs::write(&tmp, &text) {
			Ok(()) => {
				if let Err(error) = std::fs::rename(&tmp, &path) {
					tracing::warn!(path = %dir.display(), error = %error,
						"cannot replace filetree state");
				}
			},
			Err(error) => {
				tracing::warn!(path = %tmp.display(), error = %error,
					"cannot write filetree state");
			},
		}
	}
}

/// A single background thread drains saves in order until its sender closes.
#[cfg(native)]
struct Writer {
	tx:     flume::Sender<Write>,
	thread: std::thread::JoinHandle<()>,
}

#[cfg(native)]
impl Writer {
	/// Starts the writer on the first asynchronous save.
	fn start() -> std::io::Result<Self> {
		let (tx, rx) = flume::unbounded::<Write>();
		let thread = aiden_thread::Builder::new("files-save", aiden_thread::Qos::Background)
			.spawn(move || {
				while let Ok(mut write) = rx.recv() {
					while let Ok(next) = rx.try_recv() {
						if next.dir != write.dir {
							write.save();
						}
						write = next;
					}
					write.save();
				}
			})?;
		Ok(Self { tx, thread })
	}

	/// Finishes every queued save before a synchronous quitting save can begin.
	fn finish(self) {
		drop(self.tx);
		if self.thread.join().is_err() {
			tracing::warn!("filetree state writer panicked");
		}
	}
}

/// One root's saved state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
	/// Open folders (relative paths).
	#[serde(default)]
	pub open: Vec<String>,
	/// The top row's path and how far it is scrolled past (px).
	#[serde(default)]
	pub top:  Option<(String, f32)>,
	/// Selected paths.
	#[serde(default)]
	pub sel:  Vec<String>,
}

/// A saved root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
	/// `local`, or the remote host's identity.
	host:  String,
	/// The root's path.
	root:  String,
	/// Last used (seconds since the epoch).
	used:  u64,
	/// Its state.
	#[serde(flatten)]
	saved: Saved,
}

/// The file's contents.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Doc {
	/// Format version.
	v:      u32,
	/// Roots, most recently used first.
	roots:  Vec<Entry>,
	/// The tab shown.
	#[serde(default)]
	tab:    FilesTab,
	/// Manual orders: host identity → folder path → its entries' names in
	/// order.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	orders: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// The loaded store.
#[derive(Debug, Default)]
pub struct Store {
	/// Where it lives (`None`: memory only).
	dir:     Option<PathBuf>,
	/// Loaded from disk yet.
	loaded:  bool,
	/// The contents.
	doc:     Doc,
	/// Unsaved changes since.
	dirty:   Option<Instant>,
	/// The headless trash sandbox.
	sandbox: Option<PathBuf>,
}

impl Store {
	/// A store in `dir` (`None`: kept in memory, headless).
	pub fn new(dir: Option<PathBuf>) -> Self {
		Self { dir, ..Self::default() }
	}

	/// Loads the file on first use (never before the pane first shows).
	#[cfg_attr(
		wasm,
		expect(clippy::missing_const_for_fn, reason = "a browser tab has no file to load")
	)]
	fn load(&mut self) {
		if self.loaded {
			return;
		}
		self.loaded = true;
		#[cfg(native)]
		if let Some(dir) = &self.dir {
			let path = dir.join(FILE);
			let _span = tracing::debug_span!("filetree_state_load", path = %path.display()).entered();
			match std::fs::read(&path) {
				Ok(bytes) => match serde_json::from_slice::<Doc>(&bytes) {
					Ok(doc) => self.doc = doc,
					Err(error) => {
						tracing::warn!(path = %path.display(), error = %error,
							"cannot decode filetree state");
					},
				},
				Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
				Err(error) => {
					tracing::warn!(path = %path.display(), error = %error,
						"cannot load filetree state");
				},
			}
		}
	}

	/// Root `root`'s state on host `host`.
	pub fn get(&mut self, host: &str, root: &Path) -> Option<Saved> {
		self.load();
		let root = root.to_string_lossy();
		self
			.doc
			.roots
			.iter()
			.find(|e| e.host == host && e.root == root)
			.map(|e| e.saved.clone())
	}

	/// The tab the pane showed.
	pub fn tab(&mut self) -> FilesTab {
		self.load();
		self.doc.tab
	}

	/// Records the tab the pane shows.
	pub fn set_tab(&mut self, tab: FilesTab) {
		self.load();
		if self.doc.tab != tab {
			self.doc.tab = tab;
			self.dirty.get_or_insert_with(Instant::now);
		}
	}

	/// Folder `dir`'s manual order on host `host` (names; empty when it has
	/// none).
	pub fn order(&mut self, host: &str, dir: &Path) -> &[String] {
		self.load();
		self
			.doc
			.orders
			.get(host)
			.and_then(|dirs| dirs.get(&*dir.to_string_lossy()))
			.map_or(&[], Vec::as_slice)
	}

	/// Renames `from` to `to` in folder `dir`'s manual order on host `host`
	/// (`false` when `from` had no place there).
	pub fn rename_in_order(&mut self, host: &str, dir: &Path, from: &str, to: &str) -> bool {
		self.load();
		let Some(names) = self
			.doc
			.orders
			.get_mut(host)
			.and_then(|dirs| dirs.get_mut(&*dir.to_string_lossy()))
		else {
			return false;
		};
		let Some(at) = names.iter().position(|n| n == from) else {
			return false;
		};
		to.clone_into(&mut names[at]);
		self.dirty.get_or_insert_with(Instant::now);
		true
	}

	/// Records folder `dir`'s manual order on host `host`.
	pub fn set_order(&mut self, host: &str, dir: &Path, names: Vec<String>) {
		self.load();
		let dirs = self.doc.orders.entry(host.to_owned()).or_default();
		let dir = dir.to_string_lossy().into_owned();
		if dirs.get(&dir) != Some(&names) {
			dirs.insert(dir, names);
			self.dirty.get_or_insert_with(Instant::now);
		}
	}

	/// Records root `root`'s state on host `host` (most recent first).
	pub fn put(&mut self, host: &str, root: &Path, mut saved: Saved) {
		self.load();
		saved.open.truncate(MAX_OPEN);
		let root = root.to_string_lossy().into_owned();
		let at = self
			.doc
			.roots
			.iter()
			.position(|e| e.host == host && e.root == root);
		if let Some(i) = at {
			if self.doc.roots[i].saved == saved {
				return;
			}
			self.doc.roots.remove(i);
		}
		let used = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or_default(|d| d.as_secs());
		self
			.doc
			.roots
			.insert(0, Entry { host: host.to_owned(), root, used, saved });
		self.doc.roots.truncate(MAX_ROOTS);
		self.dirty.get_or_insert_with(Instant::now);
	}

	/// Queues changes [`FLUSH_AFTER`] old, or drains and writes synchronously
	/// when quitting.
	pub fn flush_due(&mut self, now: bool) {
		#[cfg(native)]
		let mut writer = (now && self.dir.is_some()).then(|| WRITER.lock());
		#[cfg(native)]
		if let Some(writer) = writer.as_deref_mut()
			&& let Some(writer) = writer.take()
		{
			writer.finish();
		}
		let Some(since) = self.dirty else { return };
		if !now && since.elapsed() < FLUSH_AFTER {
			return;
		}
		self.dirty = None;
		let Some(dir) = self.dir.clone() else { return };
		self.doc.v = 1;
		let text = match serde_json::to_vec_pretty(&self.doc) {
			Ok(text) => text,
			Err(error) => {
				tracing::warn!(error = %error, "cannot encode filetree state");
				return;
			},
		};
		#[cfg(native)]
		{
			let write = Write { dir, text };
			let mut writer = writer.unwrap_or_else(|| WRITER.lock());
			if now {
				write.save();
			} else {
				if writer.is_none() {
					match Writer::start() {
						Ok(started) => *writer = Some(started),
						Err(error) => {
							tracing::warn!(error = %error, "cannot start filetree state writer");
							return;
						},
					}
				}
				if let Some(writer) = writer.as_ref()
					&& writer.tx.send(write).is_err()
				{
					tracing::warn!("filetree state writer stopped");
				}
			}
		}
		#[cfg(wasm)]
		let _ = (dir, text);
	}

	/// When the next write is due.
	pub fn due(&self) -> Option<Instant> {
		self.dirty.map(|at| at + FLUSH_AFTER)
	}

	/// The headless trash sandbox: `aiden-trash` in the session's scratch
	/// directory ([`crate::session::scratch_dir`]), chosen once.
	pub fn sandbox(&mut self) -> PathBuf {
		self
			.sandbox
			.get_or_insert_with(|| crate::session::scratch_dir().join("aiden-trash"))
			.clone()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(native)]
	#[test]
	fn queued_saves_finish_before_quitting() {
		for changed_at_quit in [false, true] {
			let dir = tempfile::tempdir().unwrap();
			let mut store = Store::new(Some(dir.path().to_path_buf()));
			let root = Path::new("/root");
			for i in 0..16 {
				store.put("local", root, Saved { sel: vec![i.to_string()], ..Saved::default() });
				store.dirty = Instant::now().checked_sub(FLUSH_AFTER);
				store.flush_due(false);
			}
			let expected = if changed_at_quit {
				// Another window's synchronous save must follow this window's
				// queue.
				let mut other = Store::new(Some(dir.path().to_path_buf()));
				other.put("local", root, Saved { sel: vec!["last".into()], ..Saved::default() });
				other.flush_due(true);
				"last"
			} else {
				// A clean store still has to wait for its queued saves when
				// quitting.
				store.flush_due(true);
				"15"
			};
			let mut again = Store::new(Some(dir.path().to_path_buf()));
			assert_eq!(again.get("local", root).unwrap().sel, [expected]);
			assert!(!dir.path().join("files.json.tmp").exists());
		}
	}

	#[test]
	fn roots_round_trip_most_recent_first_and_capped() {
		let dir = tempfile::tempdir().unwrap();
		let mut store = Store::new(Some(dir.path().to_path_buf()));
		for i in 0..70 {
			let saved = Saved {
				open: vec![format!("d{i}")],
				top:  Some((String::from("a"), 3.0)),
				sel:  Vec::new(),
			};
			store.put("local", Path::new(&format!("/r{i}")), saved);
		}
		store.flush_due(true);
		let mut again = Store::new(Some(dir.path().to_path_buf()));
		assert_eq!(again.get("local", Path::new("/r69")).unwrap().open, ["d69"]);
		assert!(again.get("local", Path::new("/r0")).is_none());
		assert!(again.get("build-box", Path::new("/r69")).is_none());
	}
}
