//! Atomic, process-shared self-hosted environment records.

use std::{
	collections::{BTreeMap, HashSet},
	fs,
	io::{self, Write},
	path::{Path, PathBuf},
	sync::{
		Arc, LazyLock, Weak,
		atomic::{AtomicU64, Ordering},
	},
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::environment::{Definition, ProjectKey};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Snapshot {
	pub id:              String,
	pub commit:          String,
	pub definition_hash: String,
	pub template:        String,
	pub built_at:        jiff::Timestamp,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Building {
	pub builder_sandbox: String,
	pub started_at:      jiff::Timestamp,
	pub version:         u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Record {
	pub definition:      Definition,
	pub version:         u64,
	pub definition_hash: String,
	pub active:          Option<Snapshot>,
	pub previous:        Option<Snapshot>,
	pub building:        Option<Building>,
	pub last_error:      Option<String>,
	pub last_log_path:   Option<PathBuf>,
}

pub(super) struct State {
	pub records: BTreeMap<String, Record>,
	// Never persisted: absence here distinguishes a crashed/restarted builder.
	pub running: HashSet<String>,
	pub pending: BTreeMap<String, PathBuf>,
}

pub(super) struct Store {
	pub path:  PathBuf,
	pub state: Mutex<State>,
}

impl Store {
	pub fn load() -> io::Result<Arc<Self>> {
		let state = crate::daemon::state_dir().ok_or_else(|| {
			io::Error::new(
				io::ErrorKind::NotFound,
				aiden_i18n::tr!("daemon.cloud_env_store.no_state_directory",).into_owned(),
			)
		})?;
		Self::at(state.join("cloud/environments.json"))
	}

	pub fn at(path: PathBuf) -> io::Result<Arc<Self>> {
		static STORES: LazyLock<Mutex<BTreeMap<PathBuf, Weak<Store>>>> =
			LazyLock::new(|| Mutex::new(BTreeMap::new()));
		let mut stores = STORES.lock();
		if let Some(store) = stores.get(&path).and_then(Weak::upgrade) {
			return Ok(store);
		}
		let records = match fs::read(&path) {
			Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
			Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
			Err(error) => return Err(error),
		};
		let store = Arc::new(Self {
			path:  path.clone(),
			state: Mutex::new(State { records, running: HashSet::new(), pending: BTreeMap::new() }),
		});
		stores.insert(path, Arc::downgrade(&store));
		Ok(store)
	}

	pub fn key(api: &str, project: &ProjectKey) -> String {
		// A serialized pair is collision-free even when URLs contain separators.
		serde_json::to_string(&(api.trim_end_matches('/'), &project.0))
			.expect("serializing two strings cannot fail")
	}

	/// Updates one record while holding the shared lock; disk failure rolls it
	/// back.
	pub fn put(&self, state: &mut State, key: &str, record: Record) -> io::Result<()> {
		let previous = state.records.insert(key.to_owned(), record);
		if let Err(error) = atomic_write(&self.path, &state.records) {
			match previous {
				Some(record) => {
					state.records.insert(key.to_owned(), record);
				},
				None => {
					state.records.remove(key);
				},
			}
			return Err(error);
		}
		Ok(())
	}

	pub fn log_path(&self, project: &ProjectKey, version: u64) -> PathBuf {
		use sha2::{Digest as _, Sha256};
		let hash = aiden_encoding::hex::encode(&Sha256::digest(project.0.as_bytes()));
		self
			.path
			.parent()
			.unwrap_or_else(|| Path::new("."))
			.join("builds")
			.join(format!("{hash}-v{version}.log"))
	}
}

pub(super) fn atomic_write(path: &Path, value: &impl Serialize) -> io::Result<()> {
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let parent = path
		.parent()
		.filter(|p| !p.is_empty())
		.unwrap_or_else(|| Path::new("."));
	fs::create_dir_all(parent)?;
	let (temp, mut file) = loop {
		let temp = parent.join(format!(
			".environments-{}-{}.tmp",
			std::process::id(),
			NEXT.fetch_add(1, Ordering::Relaxed)
		));
		match fs::File::create_new(&temp) {
			Ok(file) => break (temp, file),
			Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {},
			Err(error) => return Err(error),
		}
	};
	let result = (|| {
		serde_json::to_writer(&mut file, value).map_err(io::Error::other)?;
		file.flush()?;
		file.sync_all()?;
		drop(file);
		fs::rename(&temp, path)
	})();
	if result.is_err() {
		let _ = fs::remove_file(temp);
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;

	pub(super) fn record() -> Record {
		Record {
			definition:      Definition {
				dir:         "~/project".into(),
				size:        super::super::environment::Size::Default,
				setup:       "true".into(),
				maintenance: String::new(),
				start:       String::new(),
				env:         BTreeMap::new(),
				notes:       String::new(),
			},
			version:         1,
			definition_hash: "hash".into(),
			active:          None,
			previous:        None,
			building:        None,
			last_error:      None,
			last_log_path:   None,
		}
	}

	#[test]
	fn failed_atomic_write_does_not_change_cached_record() {
		let temp = tempfile::tempdir().unwrap();
		let store = Store::at(temp.path().join("cloud/environments.json")).unwrap();
		fs::write(temp.path().join("cloud"), "not a directory").unwrap();
		assert!(store.put(&mut store.state.lock(), "key", record()).is_err());
		assert!(store.state.lock().records.is_empty());
	}

	#[test]
	fn round_trip_and_concurrent_writers() {
		let temp = tempfile::tempdir().unwrap();
		let path = temp.path().join("environments.json");
		let a = Store::at(path.clone()).unwrap();
		let b = Store::at(path.clone()).unwrap();
		assert!(Arc::ptr_eq(&a, &b));
		let workers: Vec<_> = [a.clone(), b.clone()]
			.into_iter()
			.enumerate()
			.map(|(n, store)| {
				aiden_thread::Builder::new(format!("env-store-{n}"), aiden_thread::Qos::User)
					.spawn(move || {
						let mut state = store.state.lock();
						store.put(&mut state, &n.to_string(), record()).unwrap();
					})
					.unwrap()
			})
			.collect();
		for worker in workers {
			worker.join().unwrap();
		}
		let mut full = record();
		let snapshot = super::super::build::snapshot("active");
		full.active = Some(snapshot.clone());
		full.previous = Some(Snapshot { id: "previous".into(), ..snapshot });
		full.building = Some(Building {
			builder_sandbox: "builder".into(),
			started_at:      jiff::Timestamp::now(),
			version:         1,
		});
		full.last_error = Some("error".into());
		full.last_log_path = Some(PathBuf::from("build.log"));
		a.put(&mut a.state.lock(), "0", full).unwrap();
		drop(a);
		drop(b);
		let loaded = Store::at(path).unwrap();
		let state = loaded.state.lock();
		assert_eq!(state.records.len(), 2);
		assert_eq!(state.records["0"].definition, record().definition);
		assert_eq!(state.records["1"].version, 1);
		assert_eq!(state.records["0"].active.as_ref().unwrap().id, "active");
		assert_eq!(state.records["0"].previous.as_ref().unwrap().id, "previous");
		assert_eq!(
			state.records["0"]
				.building
				.as_ref()
				.unwrap()
				.builder_sandbox,
			"builder"
		);
		assert_eq!(state.records["0"].last_error.as_deref(), Some("error"));
		assert_eq!(state.records["0"].last_log_path.as_deref(), Some(Path::new("build.log")));
		assert!(state.running.is_empty());
	}
}
