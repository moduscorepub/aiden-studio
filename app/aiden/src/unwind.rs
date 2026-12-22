//! A safe start: restoring one pane or block can't take the window, the
//! launch or the daemon down with it (#113).
//!
//! [`isolate`] runs one pane's restore and turns a panic in it into `None`,
//! logged; the caller skips that pane and the rest restore as usual.
//!
//! This guards against Rust panics only. A GPU driver that hangs, or a
//! kernel panic, happens below the process and isn't caught here. Neither
//! is a stack overflow, which aborts.

use std::{
	any::Any,
	cell::Cell,
	panic::{UnwindSafe, catch_unwind},
};

thread_local! {
	/// How many [`isolate`] calls this thread is inside of.
	static ISOLATING: Cell<u32> = const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
	/// The restore step and pane whose [`isolate`] panics on this thread
	/// (tests only: [`trip`]).
	static TRIP: Cell<Option<(&'static str, u64)>> = const { Cell::new(None) };
}

/// Runs `restore`, step `step` of restoring pane `id`. `None` when it
/// panicked: the panic is logged with both, and the caller skips the pane.
/// The panic hooks still run (the log's backtrace, Windows' `crash.log`).
pub fn isolate<T>(
	step: &'static str,
	id: u64,
	restore: impl FnOnce() -> T + UnwindSafe,
) -> Option<T> {
	ISOLATING.update(|n| n + 1);
	let restored = catch_unwind(move || {
		#[cfg(test)]
		assert!(TRIP.get() != Some((step, id)), "test trip: step {step} of pane {id}");
		restore()
	});
	ISOLATING.update(|n| n.saturating_sub(1));
	match restored {
		Ok(value) => Some(value),
		Err(payload) => {
			let panic = message(&*payload);
			tracing::error!(id, step, panic, "pane restore panicked; skipped");
			None
		},
	}
}

/// Whether this thread runs inside [`isolate`]: a panic now is caught,
/// so the panic hook doesn't tell the user Aiden stopped
/// (`crate::crashlog`).
pub fn isolating() -> bool {
	ISOLATING.get() > 0
}

/// Makes every later [`isolate`] of step `step` for pane `id` on this
/// thread panic, as a restore that panics on bad saved state would.
#[cfg(test)]
pub(crate) fn trip(step: &'static str, id: u64) {
	TRIP.set(Some((step, id)));
}

/// A panic payload's message.
fn message(payload: &(dyn Any + Send)) -> &str {
	payload
		.downcast_ref::<&str>()
		.copied()
		.or_else(|| payload.downcast_ref::<String>().map(String::as_str))
		.unwrap_or("(not a string)")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_panicking_restore_is_none_and_the_next_one_runs() {
		assert_eq!(isolate("test", 1, || -> u32 { panic!("bad saved state") }), None);
		assert!(!isolating(), "the depth unwinds with the panic");
		assert_eq!(isolate("test", 2, || 7), Some(7));
	}
}
