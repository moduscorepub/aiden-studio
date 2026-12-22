//! Durable local identities of cloud machines and the tab each was sent:
//! the exact git commits of its checkouts, where its panes went, their omp
//! conversations and its splits (what Bring back restores).

use std::{
	fs,
	io::{self, Write},
	path::PathBuf,
	sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use super::tab::Layout;
use crate::session::TabColor;

/// A cloud provider's stable identity, without credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderId {
	/// Aiden Cloud for the signed-in account.
	Aiden,
	/// A self-hosted API, distinguished by its normalized base URL.
	SelfHosted {
		/// Lifecycle API base URL.
		api: String,
	},
}

/// Exact commits used as the base of a sent checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
	/// Original branch, absent for a detached HEAD.
	pub branch:   Option<String>,
	/// HEAD commit.
	pub head:     String,
	/// Commit capturing the index.
	pub index:    String,
	/// Commit capturing the worktree.
	pub worktree: String,
}

/// A sandbox a local tab was sent to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Machine {
	/// Server owning the sandbox.
	pub provider:  ProviderId,
	/// Provider sandbox identifier.
	pub sandbox:   String,
	/// Aiden remote host identifier.
	pub host:      String,
	/// The session's name on the machine (the first checkout's project
	/// name).
	pub name:      String,
	/// The tab's checkouts, in the manifest's order.
	pub checkouts: Vec<SentCheckout>,
	/// The tab as it was sent.
	pub tab:       SentTab,
}

/// A checkout sent to a machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentCheckout {
	/// The local checkout root.
	pub root: PathBuf,
	/// Its directory on the machine, home-relative (`~/work/pi`).
	pub dir:  String,
	/// The exact base sent.
	pub sent: Sent,
}

/// A tab sent to a machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SentTab {
	/// Its name.
	pub name:   Option<String>,
	/// Its color.
	pub color:  Option<TabColor>,
	/// Its splits; leaf `n` is `panes[n]`.
	pub layout: Layout,
	/// The pane (reading order) that had focus.
	pub focus:  usize,
	/// Its panes in reading order.
	pub panes:  Vec<SentPane>,
}

/// A pane of a sent tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentPane {
	/// Its working directory here.
	pub cwd:          PathBuf,
	/// Its working directory on the machine, home-relative.
	pub dir:          String,
	/// The id of the omp conversation it ran, which travelled.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub conversation: Option<String>,
	/// That conversation's session file here (marked moved).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_file:   Option<String>,
	/// That conversation's session file on the machine.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote_file:  Option<String>,
}

/// Loaded cloud machine records with atomic replacement on changes.
#[derive(Debug)]
pub struct Store {
	path:    PathBuf,
	records: Vec<Machine>,
}

impl Store {
	/// Loads `cloud/machines.json` in Aiden's existing state directory.
	///
	/// # Errors
	/// No state directory, unreadable state, or malformed JSON.
	pub fn load() -> io::Result<Self> {
		let dir = crate::daemon::state_dir().ok_or_else(|| {
			io::Error::new(
				io::ErrorKind::NotFound,
				aiden_i18n::tr!("daemon.cloud_machines.no_state_directory",).into_owned(),
			)
		})?;
		Self::at(dir.join("cloud/machines.json"))
	}

	/// Loads an explicit state file; a missing file is an empty store.
	///
	/// # Errors
	/// Unreadable state or malformed JSON.
	pub fn at(path: PathBuf) -> io::Result<Self> {
		let records = match fs::read(&path) {
			Ok(bytes) => serde_json::from_slice(&bytes)
				.map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
			Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
			Err(e) => return Err(e),
		};
		Ok(Self { path, records })
	}

	/// All saved records, in insertion order.
	pub fn records(&self) -> &[Machine] {
		&self.records
	}

	/// Finds the machine recorded for a remote daemon address.
	pub fn host(&self, host: &str) -> Option<&Machine> {
		self.records.iter().find(|machine| machine.host == host)
	}

	/// Inserts or replaces a record keyed by provider and sandbox.
	///
	/// # Errors
	/// The atomic save failed; the in-memory store remains unchanged.
	pub fn upsert(&mut self, machine: Machine) -> io::Result<()> {
		let mut records = self.records.clone();
		if let Some(existing) = records
			.iter_mut()
			.find(|m| m.provider == machine.provider && m.sandbox == machine.sandbox)
		{
			*existing = machine;
		} else {
			records.push(machine);
		}
		self.save(&records)?;
		self.records = records;
		Ok(())
	}

	/// Removes a provider's sandbox without touching other providers.
	///
	/// # Errors
	/// The atomic save failed; the in-memory store remains unchanged.
	pub fn remove(&mut self, provider: &ProviderId, sandbox: &str) -> io::Result<()> {
		let records: Vec<_> = self
			.records
			.iter()
			.filter(|m| &m.provider != provider || m.sandbox != sandbox)
			.cloned()
			.collect();
		if records.len() == self.records.len() {
			return Ok(());
		}
		self.save(&records)?;
		self.records = records;
		Ok(())
	}

	/// Gives every record whose host `rename` maps (a host moved to a new
	/// key) the host it maps to, saving once; whether any moved.
	///
	/// # Errors
	/// The atomic save failed; the in-memory store remains unchanged.
	pub fn rename_hosts(&mut self, rename: impl Fn(&str) -> Option<String>) -> io::Result<bool> {
		let mut records = self.records.clone();
		let mut renamed = false;
		for machine in &mut records {
			if let Some(host) = rename(&machine.host) {
				machine.host = host;
				renamed = true;
			}
		}
		if !renamed {
			return Ok(false);
		}
		self.save(&records)?;
		self.records = records;
		Ok(true)
	}

	fn save(&self, records: &[Machine]) -> io::Result<()> {
		static NEXT: AtomicU64 = AtomicU64::new(0);
		let parent = self
			.path
			.parent()
			.filter(|p| !p.is_empty())
			.unwrap_or_else(|| std::path::Path::new("."));
		fs::create_dir_all(parent)?;
		let (temp, mut file) = loop {
			let temp = parent.join(format!(
				".machines-{}-{}.tmp",
				std::process::id(),
				NEXT.fetch_add(1, Ordering::Relaxed)
			));
			match fs::File::create_new(&temp) {
				Ok(file) => break (temp, file),
				Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {},
				Err(e) => return Err(e),
			}
		};
		let result = (|| {
			serde_json::to_writer(&mut file, records).map_err(io::Error::other)?;
			file.flush()?;
			file.sync_all()?;
			drop(file);
			fs::rename(&temp, &self.path)
		})();
		if result.is_err() {
			let _ = fs::remove_file(temp);
		}
		result
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn machine(provider: ProviderId) -> Machine {
		Machine {
			provider,
			sandbox: "sandbox".into(),
			host: "host".into(),
			name: "project".into(),
			checkouts: vec![SentCheckout {
				root: PathBuf::from("/checkout"),
				dir:  "~/project".into(),
				sent: Sent {
					branch:   Some("main".into()),
					head:     "head-exact".into(),
					index:    "index-exact".into(),
					worktree: "worktree-exact".into(),
				},
			}],
			tab: SentTab {
				name:   Some("work".into()),
				color:  Some(TabColor::Blue),
				layout: Layout::Split {
					axis:  crate::layout::Axis::Row,
					ratio: 0.25,
					a:     Box::new(Layout::Pane(0)),
					b:     Box::new(Layout::Pane(1)),
				},
				focus:  1,
				panes:  vec![
					SentPane {
						cwd:          PathBuf::from("/checkout"),
						dir:          "~/project".into(),
						conversation: Some("conversation".into()),
						local_file:   Some("/local/s.jsonl".into()),
						remote_file:  Some("/home/user/.omp/s.jsonl".into()),
					},
					SentPane {
						cwd:          PathBuf::from("/tmp"),
						dir:          "~".into(),
						conversation: None,
						local_file:   None,
						remote_file:  None,
					},
				],
			},
		}
	}

	#[test]
	fn round_trip_upsert_remove_and_malformed() {
		let dir = std::env::temp_dir().join(format!(
			"aiden-machines-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let path = dir.join("cloud/machines.json");
		let mut store = Store::at(path.clone()).unwrap();
		assert!(store.records().is_empty());
		let first = machine(ProviderId::Aiden);
		store.upsert(first.clone()).unwrap();
		assert_eq!(store.host("host"), Some(&first));
		assert!(store.host("unrecorded").is_none());
		assert_eq!(Store::at(path.clone()).unwrap().records(), std::slice::from_ref(&first));
		let mut changed = first;
		changed.checkouts[0].sent.branch = None;
		changed.checkouts[0].sent.worktree = "new-worktree".into();
		store.upsert(changed.clone()).unwrap();
		let other = machine(ProviderId::SelfHosted { api: "https://api.example".into() });
		store.upsert(other.clone()).unwrap();
		assert_eq!(Store::at(path.clone()).unwrap().records(), &[changed, other.clone()]);
		store.remove(&ProviderId::Aiden, "sandbox").unwrap();
		assert_eq!(Store::at(path.clone()).unwrap().records(), std::slice::from_ref(&other));
		store.remove(&other.provider, "sandbox").unwrap();
		assert!(Store::at(path.clone()).unwrap().records().is_empty());
		fs::write(&path, b"{broken").unwrap();
		assert_eq!(Store::at(path).unwrap_err().kind(), io::ErrorKind::InvalidData);
		fs::remove_dir_all(dir).unwrap();
	}
}
