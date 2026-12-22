//! Samples a desktop UI thread that stays inside one callback for five seconds.
//!
//! Windows render on demand: the watchdog times an unfinished callback, not
//! the interval between frames. Idle or hidden windows need no extra wakes.

use std::{
	cell::Cell,
	marker::PhantomData,
	sync::{
		OnceLock,
		atomic::{AtomicU64, Ordering},
	},
	thread,
	time::{Duration, Instant},
};

use aiden_thread::{Builder, Qos};

use crate::{crash, sample};

const POLL_MS: u64 = 1_000;
const FREEZE_MS: u64 = 5_000;
const MAX_REPORTS: usize = 3;

struct Heartbeat {
	epoch: Instant,
	/// Millisecond at which the outermost callback began, or zero while idle.
	busy:  AtomicU64,
}

impl Heartbeat {
	fn now(&self) -> u64 {
		self.epoch.elapsed().as_millis() as u64 + 1
	}
}

static HEARTBEAT: OnceLock<Heartbeat> = OnceLock::new();

thread_local! {
	static WATCHED: Cell<Option<&'static Heartbeat>> = const { Cell::new(None) };
	/// Live [`Turn`] guards on this thread.
	static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Starts the process's watchdog from the UI thread, if crash reports are
/// configured.
pub fn watch() {
	if !crash::enabled()
		|| HEARTBEAT
			.set(Heartbeat { epoch: Instant::now(), busy: AtomicU64::new(0) })
			.is_err()
	{
		return;
	}
	let heartbeat = HEARTBEAT.get().unwrap();
	let target = sample::Target::current();
	let ui = thread::current();
	match Builder::new("aiden-freeze", Qos::Utility)
		.stack_size(256 * 1024)
		.spawn(move || monitor(heartbeat, target, ui.name().unwrap_or("main")))
	{
		Ok(_) => arm(heartbeat),
		Err(error) => tracing::warn!(%error, "cannot start the freeze watchdog"),
	}
}

/// Watches `heartbeat` from this thread. Armed inside a callback (the one
/// that finishes setup), that callback counts as busy from now on.
fn arm(heartbeat: &'static Heartbeat) {
	WATCHED.set(Some(heartbeat));
	if DEPTH.get() != 0 {
		heartbeat.busy.store(heartbeat.now(), Ordering::Release);
	}
}

/// Marks an active desktop UI callback. Dropping the guard restores idle.
pub fn turn() -> Turn {
	let depth = DEPTH.get();
	DEPTH.set(depth + 1);
	// A nested callback must not reset the outer one's deadline.
	if depth == 0
		&& let Some(heartbeat) = WATCHED.get()
	{
		heartbeat.busy.store(heartbeat.now(), Ordering::Release);
	}
	Turn { _thread: PhantomData }
}

/// A callback on the watched UI thread; only the outermost guard clears it.
#[must_use]
pub struct Turn {
	_thread: PhantomData<*mut ()>,
}

impl Drop for Turn {
	fn drop(&mut self) {
		let depth = DEPTH.get() - 1;
		DEPTH.set(depth);
		if depth == 0
			&& let Some(heartbeat) = WATCHED.get()
		{
			heartbeat.busy.store(0, Ordering::Release);
		}
	}
}

#[derive(Default)]
struct Progress {
	polled_at:   u64,
	resumed_at:  u64,
	reported_at: u64,
}

impl Progress {
	fn overdue(&mut self, now: u64, busy: u64) -> bool {
		if now.saturating_sub(std::mem::replace(&mut self.polled_at, now)) >= 2 * POLL_MS {
			// The watchdog wasn't running either (sleep, debugger, or suspension).
			self.resumed_at = now;
		}
		busy != 0
			&& busy != self.reported_at
			&& now.saturating_sub(busy.max(self.resumed_at)) >= FREEZE_MS
	}

	/// Records a report for `busy` and resets `polled_at` to `after` (when
	/// reporting finished) so time spent writing/spawning the report does not
	/// trip the suspension check on the next poll.
	const fn reported(&mut self, busy: u64, after: u64) {
		self.reported_at = busy;
		self.polled_at = after;
	}
}

fn monitor(heartbeat: &Heartbeat, target: sample::Target, name: &str) {
	let mut progress = Progress { polled_at: heartbeat.now(), ..Progress::default() };
	let mut remaining = MAX_REPORTS;
	while remaining != 0 {
		thread::sleep(Duration::from_millis(POLL_MS));
		let busy = heartbeat.busy.load(Ordering::Acquire);
		if !progress.overdue(heartbeat.now(), busy) {
			continue;
		}
		let mut stack = [0; sample::MAX_DEPTH];
		let capture = target.capture(&mut stack);
		if heartbeat.busy.load(Ordering::Acquire) != busy {
			continue; // The UI recovered before the sample could identify the stalled callback.
		}
		remaining -= 1;
		crash::report_freeze(name, &stack[..capture.depth], capture.note.as_deref());
		progress.reported(busy, heartbeat.now());
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn idle_and_new_turns_do_not_inherit_a_stall() {
		let mut progress = Progress::default();
		assert!(!progress.overdue(10_000, 0));
		for now in (11_000..16_000).step_by(1_000) {
			assert!(!progress.overdue(now, 11_000));
		}
		assert!(progress.overdue(16_000, 11_000));
		progress.reported_at = 11_000;
		assert!(!progress.overdue(17_000, 11_000));
		assert!(!progress.overdue(18_000, 0));
		for now in (19_000..24_000).step_by(1_000) {
			assert!(!progress.overdue(now, 19_000));
		}
		assert!(progress.overdue(24_000, 19_000));
	}

	#[test]
	fn arming_inside_a_callback_watches_it_until_the_outermost_guard_drops() {
		static TEST: std::sync::LazyLock<Heartbeat> =
			std::sync::LazyLock::new(|| Heartbeat { epoch: Instant::now(), busy: AtomicU64::new(0) });
		let heartbeat: &'static Heartbeat = &TEST;
		let busy = || heartbeat.busy.load(Ordering::Acquire);
		let outer = turn();
		arm(heartbeat);
		assert_ne!(busy(), 0);
		let armed_at = busy();
		drop(turn());
		assert_eq!(busy(), armed_at);
		drop(outer);
		assert_eq!(busy(), 0);
		WATCHED.set(None);
	}

	#[test]
	fn time_when_the_watchdog_did_not_run_does_not_count() {
		let mut progress = Progress::default();
		assert!(!progress.overdue(1_000, 1));
		assert!(!progress.overdue(31_000, 1));
		for now in (32_000..36_000).step_by(1_000) {
			assert!(!progress.overdue(now, 1));
		}
		assert!(progress.overdue(36_000, 1));
	}

	#[test]
	fn slow_report_spool_does_not_mask_an_immediate_follow_up_stall() {
		let mut progress = Progress { polled_at: 10_000, ..Progress::default() };
		assert!(!progress.overdue(11_000, 10_500));
		for now in (12_000..16_000).step_by(1_000) {
			assert!(!progress.overdue(now, 10_500));
		}
		assert!(progress.overdue(16_000, 10_500));
		// Spooling took 3 s; a new callback that stalled at 19_000 should
		// still report after 5 s rather than having its deadline reset by a
		// false suspension gap between 16_000 and 20_000.
		progress.reported(10_500, 19_000);
		for now in (20_000..24_000).step_by(1_000) {
			assert!(!progress.overdue(now, 19_000));
		}
		assert!(progress.overdue(24_000, 19_000));
	}
}
