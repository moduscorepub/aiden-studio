//! The calling thread's CPU clock: what a call's budget of native calls
//! counts, so a thread the system starves or naps (App Nap, a busy machine)
//! does not run out of time it never got.

use std::time::Duration;

/// CPU time the calling thread has run (`CLOCK_THREAD_CPUTIME_ID`).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(super) fn thread_cpu() -> Duration {
	/// `CLOCK_THREAD_CPUTIME_ID` in `<time.h>`.
	const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
	unsafe extern "C" {
		/// libSystem's `clock_gettime_nsec_np`: nanoseconds on `clock`.
		safe fn clock_gettime_nsec_np(clock: u32) -> u64;
	}
	Duration::from_nanos(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID))
}

/// CPU time the calling thread has run (`CLOCK_THREAD_CPUTIME_ID`).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn thread_cpu() -> Duration {
	use std::ffi::{c_int, c_long};
	/// `CLOCK_THREAD_CPUTIME_ID` in `<time.h>`.
	const CLOCK_THREAD_CPUTIME_ID: c_int = 3;
	/// `struct timespec`.
	#[repr(C)]
	struct Timespec {
		/// Seconds.
		sec:  c_long,
		/// Nanoseconds.
		nsec: c_long,
	}
	unsafe extern "C" {
		/// libc's `clock_gettime`.
		fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
	}
	let mut time = Timespec { sec: 0, nsec: 0 };
	// SAFETY: `time` is writable; the thread CPU clock always exists.
	unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &raw mut time) };
	Duration::new(u64::try_from(time.sec).unwrap_or(0), u32::try_from(time.nsec).unwrap_or(0))
}

/// CPU time the calling thread has run, kernel and user (`GetThreadTimes`,
/// which advances at scheduler ticks: fine for budgets of 100s of ms).
#[cfg(windows)]
pub(super) fn thread_cpu() -> Duration {
	use std::ffi::c_void;
	/// `FILETIME`: 100 ns units.
	#[repr(C)]
	#[derive(Default)]
	struct FileTime {
		/// Low 32 bits.
		low:  u32,
		/// High 32 bits.
		high: u32,
	}
	impl FileTime {
		/// Its 100 ns units.
		fn ticks(&self) -> u64 {
			u64::from(self.high) << 32 | u64::from(self.low)
		}
	}
	#[link(name = "kernel32")]
	unsafe extern "system" {
		/// The pseudo handle of the calling thread.
		safe fn GetCurrentThread() -> *mut c_void;
		/// The thread's creation, exit, kernel and user times.
		fn GetThreadTimes(
			thread: *mut c_void,
			creation: *mut FileTime,
			exit: *mut FileTime,
			kernel: *mut FileTime,
			user: *mut FileTime,
		) -> i32;
	}
	let (mut creation, mut exit, mut kernel, mut user) =
		(FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
	// SAFETY: every out pointer is writable; the pseudo handle is always valid.
	unsafe {
		GetThreadTimes(
			GetCurrentThread(),
			&raw mut creation,
			&raw mut exit,
			&raw mut kernel,
			&raw mut user,
		);
	}
	Duration::from_nanos((kernel.ticks() + user.ticks()) * 100)
}

/// Wall time since the thread first asked: no thread CPU clock here.
#[cfg(not(any(
	target_os = "macos",
	target_os = "ios",
	target_os = "linux",
	target_os = "android",
	windows
)))]
pub(super) fn thread_cpu() -> Duration {
	use std::time::Instant;
	thread_local! {
		/// The clock's origin.
		static ORIGIN: Instant = Instant::now();
	}
	ORIGIN.with(Instant::elapsed)
}
