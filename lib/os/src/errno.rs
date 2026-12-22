//! This thread's `errno`, which std reads but never writes.
//!
//! For libc calls that tell an error from a plain end only through it
//! (`getpwent`, which needs it cleared first), stand-ins that fail the way
//! libc would, and signal handlers that must leave it as they found it
//! ([`crate::signal`]). Both functions are async-signal-safe.

/// This thread's `errno` location.
fn location() -> *mut libc::c_int {
	#[cfg(target_os = "android")]
	use libc::__errno as errno_location;
	#[cfg(target_os = "linux")]
	use libc::__errno_location as errno_location;
	#[cfg(target_vendor = "apple")]
	use libc::__error as errno_location;

	// SAFETY: returns the calling thread's `errno` location, valid for the
	// thread's life.
	unsafe { errno_location() }
}

/// This thread's `errno`.
pub fn get() -> i32 {
	// SAFETY: this thread's `errno`, read on it.
	unsafe { *location() }
}

/// Sets this thread's `errno` to `value`.
pub fn set(value: i32) {
	// SAFETY: this thread's `errno`, written on it.
	unsafe { *location() = value };
}

#[cfg(test)]
mod tests {
	/// A value set is the value libc's own failures overwrite and std reads.
	#[test]
	fn set_values_read_back_and_libc_overwrites_them() {
		super::set(libc::EAGAIN);
		assert_eq!(super::get(), libc::EAGAIN);
		// SAFETY: closing a descriptor that is never open fails with EBADF.
		assert_eq!(unsafe { libc::close(-1) }, -1);
		assert_eq!(super::get(), libc::EBADF);
		assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EBADF));
	}
}
