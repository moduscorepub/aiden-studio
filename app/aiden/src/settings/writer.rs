//! The `aiden-settings` thread: writes `settings.json` off the window's
//! thread, where a read, write and rename can stall the UI (on Windows a
//! virus scanner opens every new file). A save queues the newest JSON,
//! replacing one still waiting; a failed write is kept for [`take_failure`] and
//! wakes the window that saved. Every window of the process shares the thread.

use std::{path::PathBuf, sync::LazyLock};

use parking_lot::{Condvar, Mutex, MutexGuard};
use serde_json::Value;
use aiden_thread::Wake;

/// One save: the changed settings for `dir`, and the window to wake should
/// it fail.
pub(super) struct Save {
	/// The folder `settings.json` goes in.
	pub dir:     PathBuf,
	/// The settings off their defaults (`Settings::changes`).
	pub changes: Value,
	/// Woken when the write fails.
	pub wake:    Wake,
}

/// What the savers and the thread share.
#[derive(Default)]
struct State {
	/// The newest save the thread has not taken yet.
	queued:  Option<Save>,
	/// The thread is writing a save it took.
	writing: bool,
	/// Why the last write failed, until a window takes it.
	failure: Option<String>,
}

/// The shared state and its signal (a save queued, a write done).
static STATE: LazyLock<(Mutex<State>, Condvar)> = LazyLock::new(Default::default);

/// Whether the thread runs, started by the first save (`false`: it could
/// not start, saves write on the saver's thread).
static STARTED: LazyLock<bool> = LazyLock::new(|| {
	aiden_thread::Builder::new("aiden-settings", aiden_thread::Qos::Background)
		.spawn(run)
		.inspect_err(|error| tracing::warn!(%error, "cannot start the settings writer"))
		.is_ok()
});

/// Hands `save` to the thread.
pub(super) fn queue(save: Save) {
	if !*STARTED {
		write(save);
		return;
	}
	let (state, signal) = &*STATE;
	state.lock().queued = Some(save);
	signal.notify_all();
}

/// Waits until every queued save is written.
pub(super) fn flush() {
	let (state, signal) = &*STATE;
	let mut state = state.lock();
	while state.queued.is_some() || state.writing {
		signal.wait(&mut state);
	}
}

/// Why the last write failed, once.
pub(super) fn take_failure() -> Option<String> {
	STATE.0.lock().failure.take()
}

/// Thread body: writes each save it takes.
fn run() {
	let (state, signal) = &*STATE;
	let mut guard = state.lock();
	loop {
		let Some(save) = guard.queued.take() else {
			signal.wait(&mut guard);
			continue;
		};
		guard.writing = true;
		MutexGuard::unlocked(&mut guard, || write(save));
		guard.writing = false;
		signal.notify_all();
	}
}

/// Writes `save`, keeping and reporting a failure.
fn write(save: Save) {
	let Err(error) = super::write(&save.dir, save.changes) else {
		return;
	};
	tracing::error!(%error, "cannot save settings");
	STATE.0.lock().failure = Some(error.to_string());
	save.wake.wake();
}
