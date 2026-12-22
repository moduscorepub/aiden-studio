//! The daemon's profile recordings ([`Recordings`]), which windows start
//! and follow through profile sessions ([`crate::daemon::profile`]).
//!
//! A recording belongs to the daemon, not to the client that started it:
//! a client going only stops it being followed, so link drops, redials and
//! closed windows lose nothing. Finished recordings linger [`LINGER`] for a
//! window to replay its request after a reconnect; the table is swept on
//! every request and every recording's news, so it needs no timer.

use std::{
	collections::{HashMap, HashSet},
	path::{Path, PathBuf},
	time::{Duration, Instant},
};

use aiden_thread::Wake;

use crate::{
	daemon::profile::{Failure, Key, ProfileReply, Progress, Recorded, forget, profile_path},
	profiling::{Phase, Recording},
};

/// Most recordings sampling at once on this daemon: each runs `sample` or
/// `perf`, or suspends its process's threads.
const MAX_RECORDINGS: usize = 4;
/// How long a finished recording stays to be followed (as the window's
/// stale guess for recordings another window runs).
const LINGER: Duration = Duration::from_secs(60);

/// Who follows a recording: (client, session).
pub(super) type Watcher = (u64, u64);

/// What to send whom: a profile session's reply.
pub(super) type Sends = Vec<(Watcher, ProfileReply)>;

/// The daemon's recordings, by key; they outlive the clients that follow
/// them.
pub(super) struct Recordings {
	/// The recordings.
	recs:           HashMap<Key, Rec>,
	/// Most recordings sampling at once ([`MAX_RECORDINGS`]; a field so
	/// tests set it).
	pub(super) cap: usize,
}

/// One recording.
struct Rec {
	/// The profile's file.
	path:     PathBuf,
	/// Running or done.
	state:    State,
	/// Who follows it.
	watchers: HashSet<Watcher>,
}

/// Where a recording is.
enum State {
	/// Sampling or reading.
	Running {
		/// The recording.
		recording: Recording,
		/// How long it sampled, once it stopped sampling.
		sampled:   Option<Duration>,
		/// The last phase sent (reading, stopping), to send only changes.
		sent:      Option<(bool, bool)>,
	},
	/// Ended: the outcome, and when.
	Done {
		/// The file and how long it sampled, or why there is none.
		result: Result<Recorded, Failure>,
		/// When it ended.
		at:     Instant,
	},
}

impl Default for Recordings {
	fn default() -> Self {
		Self { recs: HashMap::new(), cap: MAX_RECORDINGS }
	}
}

impl Recordings {
	/// Starts recording `pid` (`process`) under `key` for up to `secs`
	/// (clamped to 1..=3600) for `watcher`, removing `old` (the block's
	/// previous file, when it is in this machine's cache); `wake` tells the
	/// loop it has news ([`Recordings::events`]). A key already here is
	/// followed instead (a replay).
	pub(super) fn record(
		&mut self,
		watcher: Watcher,
		key: Key,
		pid: u32,
		process: &str,
		secs: u32,
		old: Option<&str>,
		wake: Wake,
	) -> Sends {
		if self.recs.contains_key(&key) {
			return self.watch(watcher, key);
		}
		self.sweep();
		let running = self
			.recs
			.values()
			.filter(|r| matches!(r.state, State::Running { .. }))
			.count();
		if running >= self.cap {
			let why = String::from("This machine is recording too many profiles at once.");
			return vec![(watcher, ProfileReply::Refused(why))];
		}
		let Some(path) = profile_path(process, pid, key.since) else {
			let why = String::from("Aiden has no cache folder to keep the profile in.");
			return vec![(watcher, ProfileReply::Refused(why))];
		};
		if let Some(old) = old {
			forget(Path::new(old));
		}
		tracing::debug!(pid, block = key.block, "daemon profile recording");
		let duration = Duration::from_secs(u64::from(secs.clamp(1, 3600)));
		let recording = Recording::start(pid, duration, path.clone(), wake);
		let started = ProfileReply::Started { path: path.to_string_lossy().into_owned() };
		self.recs.insert(key, Rec {
			path,
			state: State::Running { recording, sampled: None, sent: None },
			watchers: HashSet::from([watcher]),
		});
		vec![(watcher, started)]
	}

	/// `watcher` follows the recording under `key`: its state now, or
	/// [`ProfileReply::Unknown`] (not followed then).
	pub(super) fn watch(&mut self, watcher: Watcher, key: Key) -> Sends {
		self.sweep();
		let Some(rec) = self.recs.get_mut(&key) else {
			return vec![(watcher, ProfileReply::Unknown)];
		};
		rec.watchers.insert(watcher);
		let now = match &rec.state {
			State::Running { recording, .. } => ProfileReply::Progress(progress(recording)),
			State::Done { result, .. } => ProfileReply::Done(result.clone()),
		};
		vec![(watcher, now)]
	}

	/// Asks the recording under `key` to stop sampling; what was sampled is
	/// kept.
	pub(super) fn stop(&mut self, key: Key) -> Sends {
		if let Some(Rec { state: State::Running { recording, .. }, .. }) = self.recs.get(&key) {
			recording.stop();
		}
		self.events(key)
	}

	/// Drops the recording under `key` and its file; every follower hears
	/// it was canceled.
	pub(super) fn cancel(&mut self, key: Key) -> Sends {
		let Some(rec) = self.recs.remove(&key) else {
			return Vec::new();
		};
		// A running recording removes its file once dropped; a finished
		// one's is removed here.
		if let State::Done { result: Ok(_), .. } = rec.state
			&& let Err(err) = std::fs::remove_file(&rec.path)
			&& err.kind() != std::io::ErrorKind::NotFound
		{
			tracing::debug!(error = %err, "cannot remove a canceled profile");
		}
		let done = ProfileReply::Done(Err(Failure::canceled()));
		rec.watchers
			.into_iter()
			.map(|w| (w, done.clone()))
			.collect()
	}

	/// `watcher` stops following the recording under `key`; it goes on.
	pub(super) fn close(&mut self, watcher: Watcher, key: Key) {
		if let Some(rec) = self.recs.get_mut(&key) {
			rec.watchers.remove(&watcher);
		}
	}

	/// Client `client` went: it follows nothing (its recordings go on).
	pub(super) fn leave(&mut self, client: u64) {
		for rec in self.recs.values_mut() {
			rec.watchers.retain(|&(c, _)| c != client);
		}
	}

	/// The recording under `key` has news: its progress when its phase
	/// changed, or its outcome once it ended.
	pub(super) fn events(&mut self, key: Key) -> Sends {
		self.sweep();
		let Some(rec) = self.recs.get_mut(&key) else {
			return Vec::new();
		};
		let State::Running { recording, sampled, sent } = &mut rec.state else {
			return Vec::new();
		};
		if sampled.is_none() && recording.phase() != Phase::Sampling {
			*sampled = Some(recording.elapsed().min(recording.duration()));
		}
		let reply = if let Some(result) = recording.take() {
			let sampled = sampled.unwrap_or_else(|| recording.elapsed().min(recording.duration()));
			let ms = u64::try_from(sampled.as_millis()).unwrap_or(u64::MAX);
			// The parsed profile goes at once: windows read the file.
			let result = match result {
				Ok(_) => Ok(Recorded { path: rec.path.to_string_lossy().into_owned(), ms }),
				Err(err) => Err(Failure::from(&err)),
			};
			rec.state = State::Done { result: result.clone(), at: Instant::now() };
			ProfileReply::Done(result)
		} else {
			let now = progress(recording);
			let phase = match now {
				Progress::Sampling { stopping, .. } => (false, stopping),
				Progress::Reading => (true, false),
			};
			if *sent == Some(phase) {
				return Vec::new();
			}
			*sent = Some(phase);
			ProfileReply::Progress(now)
		};
		rec.watchers.iter().map(|&w| (w, reply.clone())).collect()
	}

	/// Drops finished recordings older than [`LINGER`] (their files stay:
	/// they are their blocks').
	fn sweep(&mut self) {
		self.recs.retain(|_, rec| match rec.state {
			State::Done { at, .. } => at.elapsed() < LINGER,
			State::Running { .. } => true,
		});
	}
}

/// How far `recording` is.
fn progress(recording: &Recording) -> Progress {
	match recording.phase() {
		Phase::Sampling => Progress::Sampling {
			elapsed_ms: u64::try_from(recording.elapsed().as_millis()).unwrap_or(u64::MAX),
			stopping:   recording.stopped(),
		},
		Phase::Symbolicating | Phase::Done => Progress::Reading,
	}
}
