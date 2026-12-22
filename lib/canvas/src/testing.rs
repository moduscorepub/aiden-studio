//! Helpers shared by the crate's tests.

use std::time::{Duration, Instant};

use aiden_thread::{Builder, Qos};

/// Runs `f` on its own thread with the default 8 MiB stack; see
/// [`within_stack`].
pub fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
	within_stack(secs, 8 << 20, f)
}

/// Runs `f` on its own thread with a `stack`-byte stack and returns its
/// result, failing the test when it has not finished after `secs` seconds
/// (a hang becomes a failure; the stuck thread is abandoned with the test
/// process). A stack overflow aborts the test process, which fails it too.
pub fn within_stack<T: Send + 'static>(
	secs: u64,
	stack: usize,
	f: impl FnOnce() -> T + Send + 'static,
) -> T {
	let deadline = Instant::now() + Duration::from_secs(secs);
	let handle = Builder::new("canvas-test", Qos::User)
		.stack_size(stack)
		.spawn(f)
		.expect("test thread spawns");
	while !handle.is_finished() {
		assert!(Instant::now() < deadline, "did not finish within {secs} s");
		std::thread::sleep(Duration::from_millis(5));
	}
	match handle.join() {
		Ok(value) => value,
		Err(panic) => std::panic::resume_unwind(panic),
	}
}
