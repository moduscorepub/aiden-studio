//! A mutex for state the UI thread takes every frame and shares with lower-QoS
//! threads.
//!
//! On macOS a contended `parking_lot::Mutex` may call `sched_yield`, dropping
//! the waiter to the lowest priority for up to one 10 ms quantum. It also lacks
//! priority inheritance, so a lower-priority holder can stay off-core while the
//! UI waits. `os_unfair_lock` lends the holder the waiter's priority without
//! calling `sched_yield`.

#[cfg(target_os = "macos")]
use std::cell::UnsafeCell;

#[cfg(target_os = "macos")]
use libc::{
	OS_UNFAIR_LOCK_INIT, os_unfair_lock, os_unfair_lock_lock, os_unfair_lock_trylock,
	os_unfair_lock_unlock,
};
#[cfg(not(target_os = "macos"))]
use parking_lot::RawMutex as ParkingMutex;
use parking_lot::lock_api::{self, GuardNoSend, RawMutex};

/// A mutex for state the UI thread takes every frame and shares with lower-QoS
/// threads.
///
/// On macOS, waiters lend the holder their priority instead of spinning and
/// calling `sched_yield` under contention. Elsewhere this wraps `parking_lot`'s
/// raw mutex.
///
/// Its guard is not [`Send`], and it does not support `parking_lot::Condvar` or
/// timed locking. It is not reentrant: locking it again on the owning thread
/// aborts on macOS.
///
/// # Example
///
/// ```
/// use aiden_thread::PriorityMutex;
///
/// let pending = PriorityMutex::new(Vec::new());
/// pending.lock().push("frame ready");
/// assert_eq!(pending.lock().pop(), Some("frame ready"));
/// ```
pub type PriorityMutex<T> = lock_api::Mutex<RawPriorityMutex, T>;

/// An acquired [`PriorityMutex`], released on the acquiring thread when
/// dropped.
pub type PriorityMutexGuard<'a, T> = lock_api::MutexGuard<'a, RawPriorityMutex, T>;

/// The raw lock behind [`PriorityMutex`], with thread-bound guards on every
/// target.
pub struct RawPriorityMutex {
	#[cfg(target_os = "macos")]
	inner: UnsafeCell<os_unfair_lock>,
	#[cfg(not(target_os = "macos"))]
	inner: ParkingMutex,
}

#[cfg(target_os = "macos")]
// SAFETY: moving the mutex cannot invalidate a guard's or waiter's borrow, and
// safe guards cannot move to a thread other than the one the OS records as
// owner.
unsafe impl Send for RawPriorityMutex {}

#[cfg(target_os = "macos")]
// SAFETY: the OS synchronizes concurrent access to the initialized lock word.
// Unlocking requires ownership, and safe guards are bound to the owning thread.
unsafe impl Sync for RawPriorityMutex {}

// SAFETY: both raw locks enforce exclusive ownership. GuardNoSend keeps unlocks
// through the safe API on the thread that acquired the lock.
unsafe impl RawMutex for RawPriorityMutex {
	type GuardMarker = GuardNoSend;

	const INIT: Self = Self {
		#[cfg(target_os = "macos")]
		inner:                                  UnsafeCell::new(OS_UNFAIR_LOCK_INIT),
		#[cfg(not(target_os = "macos"))]
		inner:                                  ParkingMutex::INIT,
	};

	#[inline]
	fn lock(&self) {
		#[cfg(target_os = "macos")]
		// SAFETY: self holds the initialized lock word at a stable address for the call.
		unsafe {
			os_unfair_lock_lock(self.inner.get());
		}
		#[cfg(not(target_os = "macos"))]
		self.inner.lock();
	}

	#[inline]
	fn try_lock(&self) -> bool {
		#[cfg(target_os = "macos")]
		// SAFETY: self holds the initialized lock word at a stable address for the call.
		unsafe {
			os_unfair_lock_trylock(self.inner.get())
		}
		#[cfg(not(target_os = "macos"))]
		self.inner.try_lock()
	}

	#[inline]
	unsafe fn unlock(&self) {
		#[cfg(target_os = "macos")]
		// SAFETY: the caller guarantees this thread owns the initialized lock.
		unsafe {
			os_unfair_lock_unlock(self.inner.get());
		}
		#[cfg(not(target_os = "macos"))]
		// SAFETY: the caller guarantees the underlying lock is held by this thread.
		unsafe {
			self.inner.unlock();
		}
	}

	#[cfg(not(target_os = "macos"))]
	#[inline]
	fn is_locked(&self) -> bool {
		self.inner.is_locked()
	}
}
