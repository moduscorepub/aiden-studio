//! Settings › Git › Fast-forward the default branch: once per auto-fetch
//! interval, every checkout on this machine that a pane works in or a git
//! view shows fetches its remote, and its default branch moves to the
//! remote's when nothing can be lost ([`aiden_git::fastforward`]). A
//! checkout where an agent works or a command runs keeps its files as they
//! are. The runs go one after another off the UI thread; a move is a quiet
//! toast, and a divergence is told once.

use std::{
	path::PathBuf,
	time::{Duration, Instant},
};

use aiden_git::{
	GitConfig, Repo,
	fastforward::{self, Outcome},
};
use aiden_hash::HashMap;
use aiden_i18n::tr;
use aiden_kit::ToastLevel;

use super::hosts;

/// The window's fast-forwarding.
#[derive(Default)]
pub(super) struct FastForward {
	/// When the last batch started.
	at:      Option<Instant>,
	/// The batch running.
	running: Option<flume::Receiver<Vec<Ran>>>,
	/// The divergence last told, by checkout.
	told:    HashMap<PathBuf, String>,
}

/// One checkout's run.
struct Ran {
	/// Its root.
	root:    PathBuf,
	/// What happened.
	outcome: Result<Outcome, String>,
}

/// Runs every checkout holding one of `dirs` once (whether something works
/// in each directory beside it): a checkout is busy when anything in it is.
fn run(dirs: Vec<(PathBuf, bool)>, config: &GitConfig, prune: bool) -> Vec<Ran> {
	let mut roots: Vec<(Repo, bool)> = Vec::new();
	for (dir, busy) in dirs {
		let Ok(repo) = Repo::open(&dir, config.clone()) else {
			continue;
		};
		match roots.iter_mut().find(|(r, _)| r.root == repo.root) {
			Some((_, b)) => *b |= busy,
			None => roots.push((repo, busy)),
		}
	}
	roots
		.into_iter()
		.map(|(repo, busy)| Ran {
			outcome: fastforward::run(&repo, prune, busy).map_err(|e| e.to_string()),
			root:    repo.root,
		})
		.collect()
}

impl super::Session {
	/// Starts a batch when the setting is on and an auto-fetch interval
	/// passed since the last one (the auto-fetch clock's check).
	pub fn fast_forward(&mut self) {
		let settings = self.repos.settings();
		let minutes = u64::from(settings.auto_fetch_minutes);
		let interval = Duration::from_secs(minutes * 60);
		if !settings.fast_forward_default
			|| minutes == 0
			|| !hosts::runs_git_here(hosts::LOCAL)
			|| self.fast_forward.running.is_some()
			|| self
				.fast_forward
				.at
				.is_some_and(|at| at.elapsed() < interval)
		{
			return;
		}
		let (config, prune) = (settings.git_config(), settings.auto_prune);
		let mut dirs: Vec<(PathBuf, bool)> = self
			.panes
			.iter()
			.filter(|p| Self::reads_here(p))
			.map(|p| (p.dir.path.clone(), p.busy()))
			.collect();
		dirs.extend(
			self
				.repos
				.roots()
				.filter(|place| place.host == hosts::LOCAL)
				.map(|place| (place.root.clone(), false)),
		);
		if dirs.is_empty() {
			return;
		}
		self.fast_forward.at = Some(Instant::now());
		let (tx, rx) = flume::bounded(1);
		let wake = self.waker();
		match aiden_thread::blocking::run(aiden_thread::Qos::Utility, move || {
			if tx.send(run(dirs, &config, prune)).is_ok() {
				wake.wake();
			}
		}) {
			Ok(()) => self.fast_forward.running = Some(rx),
			Err(error) => tracing::warn!(%error, "cannot start fast-forwarding"),
		}
	}

	/// Applies a finished batch: moved branches refresh their views and
	/// toast; says whether anything changed.
	pub(super) fn poll_fast_forward(&mut self) -> bool {
		let Some(rx) = &self.fast_forward.running else {
			return false;
		};
		let ran = match rx.try_recv() {
			Ok(ran) => ran,
			Err(flume::TryRecvError::Empty) => return false,
			Err(flume::TryRecvError::Disconnected) => Vec::new(),
		};
		self.fast_forward.running = None;
		let mut changed = false;
		for Ran { root, outcome } in ran {
			let name = root
				.file_name()
				.map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
			match outcome {
				Ok(Outcome::Moved { branch, commits }) => {
					tracing::info!(commits, "default branch fast-forwarded");
					self.fast_forward.told.remove(&root);
					self.command_refresh.queue(&root, true);
					self.git.refresh(&root);
					self.out.toasts.push(super::Toast {
						level: ToastLevel::Info,
						text:  tr!("git.fast_forward.moved", branch = &branch, count = commits),
						sub:   name,
						pane:  None,
					});
					changed = true;
				},
				Ok(Outcome::Diverged { branch, key }) => {
					if self.fast_forward.told.get(&root) != Some(&key) {
						self.fast_forward.told.insert(root, key);
						self.out.toasts.push(super::Toast {
							level: ToastLevel::Info,
							text:  tr!("git.fast_forward.diverged", branch = &branch),
							sub:   tr!("git.fast_forward.diverged_sub", name = &name),
							pane:  None,
						});
						changed = true;
					}
				},
				Ok(Outcome::Skipped(skip)) => {
					tracing::debug!(?skip, "default branch not fast-forwarded")
				},
				// Offline or signed out: the next interval tries again.
				Err(error) => tracing::debug!(%error, "fast-forwarding failed"),
			}
		}
		changed
	}
}
