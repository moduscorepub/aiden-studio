//! The process's open-file limit (`RLIMIT_NOFILE`).
//!
//! A terminal holds several descriptors per pane (pseudoterminal, pipes,
//! sockets), and the soft limit services start with is small: 256 under
//! macOS launchd (about 41 panes), 1024 under systemd. Processes that host
//! panes or many connections [`raise`] the soft limit to the hard one at
//! startup, and give programs they start the limit they found
//! ([`restore`] between fork and exec), so shells see the usual value and
//! programs that size tables by the limit, or `close` every descriptor up to
//! it, are not slowed down.

use std::{
	io,
	sync::atomic::{AtomicU8, AtomicU64, Ordering},
};

/// No limit recorded.
const UNSET: u8 = 0;
/// A [`raise`] claimed the record and is writing [`INHERITED`].
const CLAIMED: u8 = 1;
/// [`INHERITED`] holds the limit programs get.
const KNOWN: u8 = 2;

/// Whether [`INHERITED`] holds a limit; a separate flag because every value,
/// `RLIM_INFINITY` included, is a legal soft limit.
static STATE: AtomicU8 = AtomicU8::new(UNSET);
/// The soft limit programs this process starts get, valid once [`STATE`] is
/// [`KNOWN`] (`rlim_t` is a `u64` on every target this crate builds for).
/// Atomics only: [`restore`] reads it in a forked child, where a lock some
/// other thread held at the fork would never be released.
static INHERITED: AtomicU64 = AtomicU64::new(0);

/// Raises the calling process's soft `RLIMIT_NOFILE` to its hard limit and
/// remembers the soft limit it found as the one programs it starts get
/// ([`inherited`]).
///
/// On macOS the limit goes to at most `kern.maxfilesperproc`, as
/// `setrlimit` refuses more; it is never lowered. Aiden's window, session
/// daemon and remote and web servers call it first thing, as each holds
/// descriptors for every pane it hosts. Idempotent: later calls keep the
/// first record. Failure is logged, never fatal.
pub fn raise() {
	let Some(mut limit) = current() else {
		tracing::warn!(error = %io::Error::last_os_error(), "cannot read the open-file limit");
		return;
	};
	let found = limit.rlim_cur;
	if STATE
		.compare_exchange(UNSET, CLAIMED, Ordering::Relaxed, Ordering::Relaxed)
		.is_ok()
	{
		INHERITED.store(found, Ordering::Relaxed);
		STATE.store(KNOWN, Ordering::Release);
	}
	let target = limit.rlim_max.min(per_process_cap());
	if found >= target {
		return;
	}
	limit.rlim_cur = target;
	// SAFETY: `limit` is a valid `rlimit` for the call to read.
	if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == 0 {
		tracing::debug!(from = found, to = target, "raised the open-file limit");
	} else {
		tracing::warn!(
			error = %io::Error::last_os_error(),
			from = found,
			to = target,
			"cannot raise the open-file limit"
		);
	}
}

/// The soft limit programs this process starts should run with: what
/// [`raise`] found, or what [`inherit`] recorded; `None` when neither ran.
///
/// Read by whoever spawns programs or hands the process over to a newer
/// image, which must pass the user's limit on rather than the raised one.
pub fn inherited() -> Option<libc::rlim_t> {
	(STATE.load(Ordering::Acquire) == KNOWN).then(|| INHERITED.load(Ordering::Relaxed))
}

/// Records `limit` as the [`inherited`] one, replacing what [`raise`] found.
///
/// For a process image that took over from one that raised the limit
/// already: an `exec` keeps the raised limit, so `raise` in the new image
/// finds (and would pass on) the raised value.
pub fn inherit(limit: libc::rlim_t) {
	INHERITED.store(limit, Ordering::Relaxed);
	STATE.store(KNOWN, Ordering::Release);
}

/// Sets the soft limit back to [`inherited`], keeping the hard limit (and
/// at most it); nothing when that is `None`.
///
/// For the child between fork and exec (`CommandExt::pre_exec`), so the
/// program it runs starts with the user's limit. Async-signal-safe: an
/// atomic load, `getrlimit` and `setrlimit`, no allocation or locks.
pub fn restore() -> io::Result<()> {
	let Some(soft) = inherited() else {
		return Ok(());
	};
	let Some(mut limit) = current() else {
		return Err(io::Error::last_os_error());
	};
	let soft = soft.min(limit.rlim_max);
	if limit.rlim_cur == soft {
		return Ok(());
	}
	limit.rlim_cur = soft;
	// SAFETY: `limit` is a valid `rlimit` for the call to read.
	if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == 0 {
		Ok(())
	} else {
		Err(io::Error::last_os_error())
	}
}

/// The process's current open-file limits; `None` (with `errno` set) when
/// `getrlimit` fails.
fn current() -> Option<libc::rlimit> {
	let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
	// SAFETY: `limit` is a valid `rlimit` for the call to write.
	(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit)
}

/// The most descriptors one process may have open: `kern.maxfilesperproc`
/// on Apple systems, where `setrlimit` refuses a soft limit above it even
/// when the hard limit is `RLIM_INFINITY` (Go's runtime caps it the same
/// way); no cap elsewhere.
#[cfg_attr(
	not(target_vendor = "apple"),
	expect(clippy::missing_const_for_fn, reason = "the Apple body reads a sysctl")
)]
fn per_process_cap() -> libc::rlim_t {
	#[cfg(target_vendor = "apple")]
	{
		let mut max: libc::c_int = 0;
		let mut len = size_of::<libc::c_int>();
		// SAFETY: the name is NUL-terminated and `max` is `len` writable
		// bytes; nothing is written to the system.
		let status = unsafe {
			libc::sysctlbyname(
				c"kern.maxfilesperproc".as_ptr(),
				(&raw mut max).cast(),
				&mut len,
				std::ptr::null_mut(),
				0,
			)
		};
		if status == 0 && max > 0 {
			return max as libc::rlim_t;
		}
		tracing::debug!(error = %io::Error::last_os_error(), "cannot read kern.maxfilesperproc");
	}
	libc::RLIM_INFINITY
}

#[cfg(test)]
mod tests {
	use std::{os::unix::process::CommandExt, process::Command};

	use super::*;

	/// After [`raise`], the process may open at least as many files as
	/// before, and a program started through [`restore`] sees the limit the
	/// process started with.
	#[test]
	fn children_get_the_limit_raise_found() {
		// Start from a service-like limit: test runners raise their own.
		let mut limit = current().expect("getrlimit");
		limit.rlim_cur = limit.rlim_cur.min(256);
		// SAFETY: `limit` is a valid `rlimit` for the call to read.
		assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
		let original = limit.rlim_cur;

		raise();
		assert!(current().expect("getrlimit").rlim_cur >= original);
		assert_eq!(inherited(), Some(original));

		let mut shell = Command::new("/bin/sh");
		shell.args(["-c", "ulimit -n"]);
		// SAFETY: `restore` is async-signal-safe.
		unsafe { shell.pre_exec(restore) };
		let output = shell.output().expect("run /bin/sh");
		assert!(output.status.success());
		let printed = String::from_utf8(output.stdout).expect("UTF-8 output");
		let seen = match printed.trim() {
			"unlimited" => libc::RLIM_INFINITY,
			number => number.parse().expect("a number"),
		};
		assert_eq!(seen, original);
	}
}
