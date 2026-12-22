//! [`Recording`]: a platform recorder on a thread of its own.

use std::{
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU8, Ordering},
	},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos, Wake};

use super::{Error, Profile};

/// Where a [`Recording`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
	/// Sampling the process.
	Sampling,
	/// Sampling is over; the profiler names the frames and the profile is
	/// read.
	Symbolicating,
	/// The profile (or the error) is ready to [`Recording::take`].
	Done,
}

/// What a recording thread and its owner share; the platform recorders
/// read the request from it and say how far they are.
pub struct Job {
	/// The process.
	pub pid:      u32,
	/// The longest it samples.
	pub duration: Duration,
	/// Where the profile goes.
	pub out:      PathBuf,
	/// The owner asked to stop early.
	stop:         AtomicBool,
	/// The owner let the recording go: its file is removed.
	dropped:      AtomicBool,
	/// The [`Phase`], as its discriminant.
	phase:        AtomicU8,
	/// The profile once read.
	result:       Mutex<Option<Result<Profile, Error>>>,
	/// Wakes the owner.
	wake:         Wake,
}

impl Job {
	/// A job sampling `pid` for up to `duration` into `out`; `wake` wakes
	/// its owner.
	pub(super) const fn new(pid: u32, duration: Duration, out: PathBuf, wake: Wake) -> Self {
		Self {
			pid,
			duration,
			out,
			stop: AtomicBool::new(false),
			dropped: AtomicBool::new(false),
			phase: AtomicU8::new(Phase::Sampling as u8),
			result: Mutex::new(None),
			wake,
		}
	}

	/// Asks it to stop sampling; what was sampled is kept.
	pub(super) fn stop(&self) {
		self.stop.store(true, Ordering::Release);
	}

	/// Whether the owner asked to stop sampling (or let the recording go).
	pub fn stopping(&self) -> bool {
		self.stop.load(Ordering::Acquire)
	}

	/// Sampling is over: says so and wakes the owner.
	pub fn symbolicating(&self) {
		let was = self
			.phase
			.swap(Phase::Symbolicating as u8, Ordering::AcqRel);
		if was != Phase::Symbolicating as u8 {
			self.wake.wake();
		}
	}

	/// Sleeps until `deadline` or until the owner asks to stop, in steps of
	/// at most `step`; whether it was asked to stop. The `perf` and synthetic
	/// recorders wait on it; the others pace themselves.
	pub fn sleep_until(&self, deadline: Instant, step: Duration) -> bool {
		loop {
			if self.stopping() {
				return true;
			}
			let now = Instant::now();
			if now >= deadline {
				return false;
			}
			std::thread::sleep(step.min(deadline - now));
		}
	}
}

/// A profile being recorded on a thread of its own.
///
/// It is [`Phase::Sampling`] for up to its duration (or until
/// [`Recording::stop`]), then [`Phase::Symbolicating`] while the tool names
/// frames and the file is read, then [`Phase::Done`]; each change wakes the
/// owner. Dropping it stops sampling and lets the thread finish alone; its
/// file is removed.
pub struct Recording {
	/// Shared with the thread.
	job:     Arc<Job>,
	/// When sampling started.
	started: Instant,
}

impl Recording {
	/// Starts sampling `pid` for up to `duration`, writing the profile to
	/// `out` (its folder is created). Failures arrive through
	/// [`Recording::take`], never here.
	pub fn start(pid: u32, duration: Duration, out: PathBuf, wake: Wake) -> Self {
		let job = Arc::new(Job::new(pid, duration, out, wake));
		spawn(&job);
		Self { job, started: Instant::now() }
	}

	/// Ends sampling now; what was sampled is kept.
	pub fn stop(&self) {
		self.job.stop();
	}

	/// Whether [`Recording::stop`] was asked.
	pub fn stopped(&self) -> bool {
		self.job.stopping()
	}

	/// Where it is.
	pub fn phase(&self) -> Phase {
		match self.job.phase.load(Ordering::Acquire) {
			0 => Phase::Sampling,
			1 => Phase::Symbolicating,
			_ => Phase::Done,
		}
	}

	/// The process sampled.
	pub fn pid(&self) -> u32 {
		self.job.pid
	}

	/// The longest it samples.
	pub fn duration(&self) -> Duration {
		self.job.duration
	}

	/// Time since sampling started.
	pub fn elapsed(&self) -> Duration {
		self.started.elapsed()
	}

	/// Where the profile goes.
	pub fn out(&self) -> &Path {
		&self.job.out
	}

	/// The profile (or why there is none) once [`Phase::Done`]; `None`
	/// before, and after it was taken.
	pub fn take(&self) -> Option<Result<Profile, Error>> {
		self.job.result.lock().take()
	}
}

impl Drop for Recording {
	fn drop(&mut self) {
		self.job.dropped.store(true, Ordering::Release);
		self.job.stop.store(true, Ordering::Release);
	}
}

/// Runs `job` on a thread: the platform's recorder, then [`super::load`].
fn spawn(job: &Arc<Job>) {
	let started = Builder::new("profile-record", Qos::User).spawn({
		let job = Arc::clone(job);
		move || run(&job)
	});
	if let Err(err) = started {
		finish(
			job,
			Err(Error::Failed(aiden_i18n::tr!(
				"cli.profiling_record.cannot_start_the_recording_thread",
				err = aiden_i18n::Arg::display(&err),
			))),
		);
	}
}

/// Records and reads `job`'s profile, then hands it over.
fn run(job: &Job) {
	let _span = tracing::debug_span!("profile_record", pid = job.pid).entered();
	let recorded = if aiden_procs::synthetic() {
		super::synthetic::record(job)
	} else {
		record(job)
	};
	let result = recorded.and_then(|()| {
		job.symbolicating();
		super::load(&job.out)
	});
	if let Err(err) = &result {
		tracing::debug!(error = %err, "profile not recorded");
	}
	finish(job, result);
}

/// The platform's recorder: samples `job.pid` into `job.out`.
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn record(job: &Job) -> Result<(), Error> {
	if let Some(dir) = job.out.parent() {
		std::fs::create_dir_all(dir)
			.map_err(|err| Error::Failed(format!("{}: {err}", dir.display())))?;
	}
	#[cfg(target_os = "linux")]
	return super::linux::record(job);
	#[cfg(target_os = "macos")]
	return super::mac::record(job);
	#[cfg(windows)]
	return super::win::record(job);
}

/// This system has no profiler.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn record(_job: &Job) -> Result<(), Error> {
	Err(Error::Missing(
		aiden_i18n::tr!("cli.profiling_record.this_system_has_no_process_profiler").into_owned(),
	))
}

/// Hands `result` to the owner (or drops it with its file when the owner
/// is gone) and wakes it.
fn finish(job: &Job, result: Result<Profile, Error>) {
	if job.dropped.load(Ordering::Acquire) {
		let _ = std::fs::remove_file(&job.out);
		return;
	}
	*job.result.lock() = Some(result);
	job.phase.store(Phase::Done as u8, Ordering::Release);
	job.wake.wake();
}
