//! Performance hints (ADPF, `APerformanceHint`, Android 13): each frame's
//! work on the main thread reported against the share of a refresh it may
//! take. The scheduler otherwise runs the thread on the slowest core and
//! clock that kept up on average, so a frame heavier than the last ones
//! misses its refresh before the clock rises. The symbols are looked up at
//! runtime, as [`super::frame`]'s are.

use std::{cell::Cell, ffi::c_void, ptr::NonNull};

type Manager = unsafe extern "C" fn() -> *mut c_void;
type Create = unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void;
type Duration = unsafe extern "C" fn(*mut c_void, i64) -> i32;
type Close = unsafe extern "C" fn(*mut c_void);

/// The share of a refresh the main thread's part of a frame may take: the
/// rest goes to finishing, submitting and queuing the frame beside it
/// before the compositor latches.
const SHARE: f64 = 0.5;

/// A hint session over the main thread.
pub(super) struct Hints {
	session:  NonNull<c_void>,
	report:   Duration,
	retarget: Duration,
	close:    Close,
	/// The target the session has (ns).
	target:   Cell<i64>,
}

impl Hints {
	/// A session over the calling thread; `None` where the system has no
	/// hints (before Android 13, or a device without them).
	pub fn new(period: i64) -> Option<Self> {
		macro_rules! symbol {
			($name:literal, $ty:ty) => {{
				// SAFETY: the name is NUL-terminated; libandroid is already loaded.
				let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, $name.as_ptr()) };
				if address.is_null() {
					return None;
				}
				// SAFETY: each symbol below has exactly the NDK signature named.
				unsafe { std::mem::transmute::<*mut c_void, $ty>(address) }
			}};
		}
		let manager = symbol!(c"APerformanceHint_getManager", Manager);
		let create = symbol!(c"APerformanceHint_createSession", Create);
		let report = symbol!(c"APerformanceHint_reportActualWorkDuration", Duration);
		let retarget = symbol!(c"APerformanceHint_updateTargetWorkDuration", Duration);
		let close = symbol!(c"APerformanceHint_closeSession", Close);
		let target = share(period);
		// SAFETY: `gettid` has no preconditions.
		let thread = unsafe { libc::gettid() };
		// SAFETY: the manager is the process's own (null when the device has
		// none, checked); the session takes one live thread id of this process
		// and a positive target.
		let session = unsafe {
			let manager = manager();
			if manager.is_null() {
				return None;
			}
			create(manager, &raw const thread, 1, target)
		};
		let session = NonNull::new(session)?;
		Some(Self { session, report, retarget, close, target: Cell::new(target) })
	}

	/// A frame's work took `worked` seconds of a refresh `period` ns long.
	pub fn frame(&self, period: i64, worked: f64) {
		let target = share(period);
		// SAFETY: the session is open until drop; durations are positive.
		unsafe {
			if self.target.replace(target) != target {
				(self.retarget)(self.session.as_ptr(), target);
			}
			(self.report)(self.session.as_ptr(), ((worked * 1e9) as i64).max(1));
		}
	}
}

impl Drop for Hints {
	fn drop(&mut self) {
		// SAFETY: the session this opened, closed once.
		unsafe { (self.close)(self.session.as_ptr()) };
	}
}

/// The main thread's share of a refresh `period` ns long (ns).
fn share(period: i64) -> i64 {
	((period as f64 * SHARE) as i64).max(1)
}
