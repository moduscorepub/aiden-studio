//! `aiden.kv.get(key)` / `aiden.kv.set(key, value?)`: JSON values in
//! `<data>/kv.json`, rewritten atomically (temp file + rename) on every set.
//!
//! Both halves of a plugin, and every window, share one file: each VM keeps
//! the map it last saw with the file's stamp and reads the file again when
//! the stamp changed, so a set never writes back another VM's stale copy.
//! An absent file is an empty store. Other I/O errors and invalid JSON raise
//! without replacing the last successful cache or allowing a set to write.
//!
//! Window VMs ([`Context::Window`]) run on the UI thread, where `rename(2)` on
//! APFS can block for seconds under I/O or snapshot pressure: their writes
//! update an in-process pending overlay immediately (so subsequent reads in
//! the same or another VM see the new value at once) and coalesce onto a
//! per-file background writer (`Qos::Utility`). Host VMs ([`Context::Host`])
//! run on worker threads and write synchronously.

use std::{
	cell::RefMut,
	fs,
	path::{Path, PathBuf},
	rc::Rc,
	sync::{
		Arc, LazyLock,
		atomic::{AtomicU64, Ordering},
	},
	time::SystemTime,
};

use mlua::{Lua, Table, Value};
use parking_lot::{Condvar, Mutex};
use serde_json::{Map, Value as Json};
use aiden_hash::HashMap;

use super::json::{from_json, to_json};
use crate::vm::{Context, State};

#[cfg(test)]
mod tests;

/// Per-file background writer state shared by every VM in this process
/// addressing the same `kv.json`.
#[derive(Default)]
struct WriterState {
	/// Latest map waiting to be flushed to disk, or currently being written.
	/// `Some` means in-process readers see this map rather than a stale file
	/// on disk.
	pending:    Option<Map<String, Json>>,
	/// Monotonic generation bumped on every queued write, so the worker knows
	/// whether a newer write arrived while it was writing to disk.
	generation: u64,
	/// Whether a background flush worker is currently active for this file.
	running:    bool,
}

/// Coordinates coalesced background writes for one `kv.json` path.
struct Writer {
	path:  PathBuf,
	state: Mutex<WriterState>,
	idle:  Condvar,
}

impl Writer {
	fn for_path(path: &Path) -> Arc<Self> {
		static WRITERS: LazyLock<Mutex<HashMap<PathBuf, Arc<Writer>>>> =
			LazyLock::new(|| Mutex::new(HashMap::default()));
		let mut map = WRITERS.lock();
		Arc::clone(map.entry(path.to_path_buf()).or_insert_with(|| {
			Arc::new(Self {
				path:  path.to_path_buf(),
				state: Mutex::default(),
				idle:  Condvar::new(),
			})
		}))
	}

	/// Queues `map` to be written atomically on a background worker, coalescing
	/// rapid writes so only the newest snapshot hits disk.
	fn enqueue(self: &Arc<Self>, map: Map<String, Json>) {
		let spawn = {
			let mut st = self.state.lock();
			st.pending = Some(map);
			st.generation = st.generation.wrapping_add(1);
			if st.running {
				false
			} else {
				st.running = true;
				true
			}
		};
		if !spawn {
			return;
		}
		let writer = Arc::clone(self);
		if let Err(error) =
			aiden_thread::blocking::run(aiden_thread::Qos::Utility, move || writer.drain())
		{
			tracing::warn!(path = %self.path.display(), %error, "cannot start kv writer");
			let mut st = self.state.lock();
			st.running = false;
			self.idle.notify_all();
		}
	}

	/// Writes queued snapshots to disk until none remain.
	fn drain(&self) {
		loop {
			let (generation, bytes) = {
				let mut st = self.state.lock();
				let Some(map) = st.pending.as_ref() else {
					st.running = false;
					self.idle.notify_all();
					return;
				};
				match serde_json::to_vec_pretty(map) {
					Ok(bytes) => (st.generation, bytes),
					Err(error) => {
						tracing::warn!(path = %self.path.display(), %error, "cannot encode kv store");
						st.pending = None;
						st.running = false;
						self.idle.notify_all();
						return;
					},
				}
			};
			let result = self
				.path
				.parent()
				.map_or(Ok(()), fs::create_dir_all)
				.and_then(|()| write_atomic(&self.path, &bytes));
			if let Err(error) = result {
				tracing::warn!(path = %self.path.display(), %error, "cannot write kv store");
			}
			let mut st = self.state.lock();
			if st.generation == generation {
				st.pending = None;
				st.running = false;
				self.idle.notify_all();
				return;
			}
		}
	}

	/// Waits until any in-flight background write for this path finishes.
	fn wait_idle(&self) {
		let mut st = self.state.lock();
		while st.running {
			self.idle.wait(&mut st);
		}
	}
}

/// Installs `aiden.kv`.
pub(super) fn install(lua: &Lua, aiden: &Table, state: &Rc<State>) -> mlua::Result<()> {
	let kv = lua.create_table()?;
	let writer = Writer::for_path(&state.data.join("kv.json"));
	let st = Rc::clone(state);
	let path = st.data.join("kv.json");
	let w = Arc::clone(&writer);
	kv.set(
		"get",
		lua.create_function(move |lua, key: String| {
			let cache = load(&st, &path, &w)?;
			cache
				.map
				.get(&key)
				.map_or(Ok(Value::Nil), |v| from_json(lua, v))
		})?,
	)?;
	let st = Rc::clone(state);
	let path = st.data.join("kv.json");
	let w = Arc::clone(&writer);
	kv.set(
		"set",
		lua.create_function(move |_, (key, value): (String, Value)| {
			let value = to_json(&value)?;
			let mut cache = load(&st, &path, &w)?;
			if st.context == Context::Window {
				if value.is_null() {
					cache.map.remove(&key);
				} else {
					cache.map.insert(key, value);
				}
				// Persist off the UI thread so APFS rename/sync never stalls
				// frames.
				w.enqueue(cache.map.clone());
				return Ok(());
			}
			// Host VMs run on worker threads: finish any queued window write
			// first so a synchronous write never races it on disk, then re-read
			// if another write landed meanwhile.
			w.wait_idle();
			drop(cache);
			let mut cache = load(&st, &path, &w)?;
			if cache.stamp.is_none() {
				fs::create_dir_all(&st.data).map_err(mlua::Error::external)?;
			}
			// Don't serve a change that failed to reach disk. Take rather than
			// clone the map and publish it again only on a successful write.
			let mut map = std::mem::take(&mut *cache).map;
			if value.is_null() {
				map.remove(&key);
			} else {
				map.insert(key, value);
			}
			let bytes = serde_json::to_vec_pretty(&map).map_err(mlua::Error::external)?;
			write_atomic(&path, &bytes).map_err(mlua::Error::external)?;
			if let Some(stamp) = stamp(&path).map_err(mlua::Error::external)? {
				*cache = Cache { stamp: Some(stamp), map };
			}
			Ok(())
		})?,
	)?;
	aiden.set("kv", kv)
}

/// Flushes any pending background write for `data/kv.json`, if one is running.
#[cfg(test)]
pub(crate) fn flush(data: &Path) {
	Writer::for_path(&data.join("kv.json")).wait_idle();
}

/// A VM's copy of `kv.json` and the file's stamp when it was read or written.
#[derive(Debug, Default)]
pub struct Cache {
	/// The file's modification time and length; `None` when it was absent.
	stamp: Option<(SystemTime, u64)>,
	/// Empty when the file is absent, including before the first stat.
	map:   Map<String, Json>,
}

/// The modification time and length of the file at `path`.
fn stamp(path: &Path) -> std::io::Result<Option<(SystemTime, u64)>> {
	match fs::metadata(path) {
		Ok(meta) => Ok(Some((meta.modified()?, meta.len()))),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
		Err(error) => Err(error),
	}
}

/// Check every call for writes from other VMs. An absent stamp already
/// tells us the store is empty; don't try to open the missing file too.
fn load<'a>(state: &'a State, path: &Path, writer: &Writer) -> mlua::Result<RefMut<'a, Cache>> {
	{
		let st = writer.state.lock();
		if let Some(pending) = st.pending.as_ref() {
			let mut cache = state.kv.borrow_mut();
			cache.map.clone_from(pending);
			cache.stamp = None;
			return Ok(cache);
		}
	}
	let now = stamp(path).map_err(mlua::Error::external)?;
	let mut cache = state.kv.borrow_mut();
	if cache.stamp != now {
		*cache = if now.is_some() {
			match fs::read(path) {
				Ok(bytes) => Cache {
					stamp: now,
					map:   serde_json::from_slice(&bytes).map_err(mlua::Error::external)?,
				},
				Err(error) if error.kind() == std::io::ErrorKind::NotFound => Cache::default(),
				Err(error) => return Err(mlua::Error::external(error)),
			}
		} else {
			Cache::default()
		};
	}
	Ok(cache)
}

/// Writes `bytes` to `path` through a sibling temp file and a rename, so
/// readers never see a partial file.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
	write_atomic_with(path, |tmp| fs::write(tmp, bytes))
}

/// Keeps cleanup identical for write and rename errors.
fn write_atomic_with(
	path: &Path,
	write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
	/// Tells apart the temp files of VMs writing in one process at once.
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let mut tmp = path.as_os_str().to_owned();
	tmp.push(format!(".{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
	let tmp = Path::new(&tmp);
	write(tmp)
		.and_then(|()| fs::rename(tmp, path))
		.inspect_err(|_| {
			let _ = fs::remove_file(tmp);
		})
}
