//! The local checkout followed by the Files tabs, Git actions and avatars.
//! Keep this small lookup independent of the status worker: a large tree's
//! `git status` must not hold up a switch to an unrelated directory.

use std::{
	path::{Path, PathBuf},
	time::Duration,
};

use aiden_thread::{Qos, Wake, blocking};
use web_time::Instant;

use crate::gitinfo::canonical_root;

/// Recheck both hits and misses for checkouts made or removed outside Aiden.
const TTL: Duration = Duration::from_secs(2);

#[derive(Default)]
enum Read {
	#[default]
	New,
	Pending(flume::Receiver<Option<PathBuf>>),
	Checked(Instant),
}

/// One directory at a time. Replacing the receiver retires an old request,
/// even if focus goes A → B → A before the first A answers.
#[derive(Default)]
pub(super) struct Lookup {
	cwd:   PathBuf,
	epoch: u64,
	root:  Option<PathBuf>,
	read:  Read,
}

impl Lookup {
	pub(super) const fn pending(&self) -> bool {
		matches!(self.read, Read::Pending(_))
	}

	/// Never touch the filesystem during presentation. While rechecking the
	/// same directory, keep the current tab and its composer on screen.
	pub(super) fn focused(
		&mut self,
		cwd: &Path,
		epoch: u64,
		wake: impl FnOnce() -> Wake,
	) -> Option<PathBuf> {
		if let Some(tx) = self.request(cwd, epoch, Instant::now()) {
			let path = self.cwd.clone();
			let wake = wake();
			if let Err(error) = blocking::run(Qos::User, move || {
				if !tx.is_disconnected() && tx.send(canonical_root(&path)).is_ok() {
					wake.wake();
				}
			}) {
				tracing::error!(%error, path = %cwd.display(), "cannot start checkout lookup");
				self.read = Read::Checked(Instant::now());
			}
		}
		self.root.clone()
	}

	fn request(
		&mut self,
		cwd: &Path,
		epoch: u64,
		now: Instant,
	) -> Option<flume::Sender<Option<PathBuf>>> {
		if self.cwd == cwd {
			match self.read {
				// Commands can arrive faster than a slow volume can answer.
				// Let that read finish; poll discards a pre-command result.
				Read::Pending(_) => return None,
				Read::Checked(at) if self.epoch == epoch && now.saturating_duration_since(at) < TTL => {
					return None;
				},
				Read::New | Read::Checked(_) => {},
			}
		} else {
			cwd.clone_into(&mut self.cwd);
			self.root = None;
		}
		let (tx, rx) = flume::bounded(1);
		self.epoch = epoch;
		self.read = Read::Pending(rx);
		Some(tx)
	}

	/// Apply once per delivery, so all consumers in one presentation see
	/// the same answer. Reports a change to the followed checkout.
	pub(super) fn poll(&mut self, epoch: u64, now: Instant) -> bool {
		let Read::Pending(rx) = &self.read else {
			return false;
		};
		match rx.try_recv() {
			Ok(root) if epoch == self.epoch => {
				self.read = Read::Checked(now);
				let changed = self.root != root;
				self.root = root;
				return changed;
			},
			Ok(_) | Err(flume::TryRecvError::Disconnected) => self.read = Read::New,
			Err(flume::TryRecvError::Empty) => {},
		}
		false
	}

	/// Explicit Open and Review requests use a fresh answer and supersede
	/// any probe that was already running for the Files pane.
	pub(super) fn open(&mut self, cwd: &Path, epoch: u64) -> Option<PathBuf> {
		cwd.clone_into(&mut self.cwd);
		self.epoch = epoch;
		self.root = canonical_root(cwd);
		self.read = Read::Checked(Instant::now());
		self.root.clone()
	}
}

#[cfg(test)]
mod tests {
	use std::fs;

	use super::*;

	#[cfg(unix)]
	#[test]
	fn a_retargeted_symlink_follows_the_new_checkout_when_the_worker_answers() {
		let home = tempfile::tempdir().unwrap();
		let dir = dunce::canonicalize(home.path()).unwrap();
		let link = dir.join("project");
		let mut lookup = Lookup::default();
		let (tx, wake) = flume::bounded(1);
		let mut previous = None;
		for (epoch, name) in [(0, "a"), (1, "b")] {
			let repo = dir.join(name);
			fs::create_dir_all(repo.join(".git")).unwrap();
			fs::create_dir(repo.join("src")).unwrap();
			std::os::unix::fs::symlink(repo.join("src"), &link).unwrap();
			assert_eq!(lookup.focused(&link, epoch, || Wake::Channel(tx.clone())), previous);
			wake.recv_timeout(Duration::from_secs(5)).unwrap();
			assert!(lookup.poll(epoch, Instant::now()));
			assert_eq!(lookup.root.as_ref(), Some(&repo));
			previous = Some(repo);
			fs::remove_file(&link).unwrap();
		}
	}

	#[test]
	fn missed_checkout_appears_after_init_and_disappears_after_external_removal() {
		let home = tempfile::tempdir().unwrap();
		let repo = dunce::canonicalize(home.path()).unwrap();
		let cwd = repo.join("src");
		fs::create_dir(&cwd).unwrap();
		let mut lookup = Lookup::default();
		let now = Instant::now();
		let first = lookup.request(&cwd, 0, now).unwrap();
		assert!(lookup.request(&cwd, 0, now + TTL).is_none());
		first.send(canonical_root(&cwd)).unwrap();
		lookup.poll(0, now + TTL);
		assert!(lookup.root.is_none());
		assert!(lookup.request(&cwd, 0, now + TTL).is_none(), "cache misses too");

		fs::write(repo.join(".git"), "gitdir: ../primary/.git/worktrees/repo").unwrap();
		let init = lookup.request(&cwd, 1, now + TTL).unwrap();
		init.send(canonical_root(&cwd)).unwrap();
		lookup.poll(1, now + TTL);
		assert_eq!(lookup.root.as_ref(), Some(&repo));
		fs::remove_file(repo.join(".git")).unwrap();
		let refresh = lookup.request(&cwd, 1, now + 2 * TTL).unwrap();
		assert_eq!(lookup.root.as_ref(), Some(&repo), "no flicker on refresh");
		refresh.send(canonical_root(&cwd)).unwrap();
		lookup.poll(1, now + 2 * TTL);
		assert!(lookup.root.is_none());
	}

	#[test]
	fn switching_directories_or_finishing_a_command_retires_stale_answers() {
		let home = tempfile::tempdir().unwrap();
		let dir = dunce::canonicalize(home.path()).unwrap();
		let a = dir.join("a");
		let b = dir.join("b");
		fs::create_dir_all(a.join(".git")).unwrap();
		fs::create_dir_all(b.join(".git")).unwrap();
		let mut lookup = Lookup::default();
		assert_eq!(lookup.open(&a, 0).as_ref(), Some(&a));
		let now = Instant::now() + TTL;
		let old = lookup.request(&a, 0, now).unwrap();
		let new = lookup.request(&b, 0, now).unwrap();
		assert!(lookup.root.is_none(), "never lend A's root to B");
		let _ = old.send(canonical_root(&a));
		new.send(canonical_root(&b)).unwrap();
		lookup.poll(0, now);
		assert_eq!(lookup.root.as_ref(), Some(&b));

		let stale = lookup.request(&a, 0, now).unwrap();
		stale.send(canonical_root(&a)).unwrap();
		fs::remove_dir(a.join(".git")).unwrap();
		lookup.poll(1, now);
		assert!(lookup.root.is_none(), "a pre-command hit must not reappear");
		let current = lookup.request(&a, 1, now).unwrap();
		current.send(canonical_root(&a)).unwrap();
		lookup.poll(1, now);
		assert!(lookup.root.is_none());
	}
}
