//! POSIX shared memory objects by name (kitty's `t=s` transmissions and
//! kittens' answers): libc's, but on Android, whose libc has none, every
//! open and unlink fails with `ENOSYS`.

#[cfg(not(target_os = "android"))]
pub use libc::{shm_open as open, shm_unlink as unlink};

/// Fails with `ENOSYS`: Android has no named shared memory.
///
/// # Safety
/// None needed; unsafe to match libc's `shm_open`.
#[cfg(target_os = "android")]
pub unsafe fn open(
	_name: *const libc::c_char,
	_flags: libc::c_int,
	_mode: libc::mode_t,
) -> libc::c_int {
	aiden_os::errno::set(libc::ENOSYS);
	-1
}

/// Fails with `ENOSYS`: see [`open`].
///
/// # Safety
/// None needed; unsafe to match libc's `shm_unlink`.
#[cfg(target_os = "android")]
pub unsafe fn unlink(_name: *const libc::c_char) -> libc::c_int {
	aiden_os::errno::set(libc::ENOSYS);
	-1
}
