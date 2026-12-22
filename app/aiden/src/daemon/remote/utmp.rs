//! The `utmpx` record of a login, so `who` and `w` list it: a
//! `USER_PROCESS` entry while it lasts, a `DEAD_PROCESS` one after (macOS
//! also copies both to its wtmp for `last`).
//!
//! Writing `utmpx` needs root; nothing here runs in tests. Failures are
//! logged, not fatal: a login without a `who` line is still a login.

/// Whether this system keeps `utmpx` records Aiden writes.
pub(super) const SUPPORTED: bool =
	cfg!(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")));

/// A login's `utmpx` entry, marked dead when dropped.
pub(super) struct Entry {
	/// The record as written.
	#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
	record: libc::utmpx,
}

/// Copies `src` into a fixed-size C char field, truncated, NUL-padded.
#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
fn put(dst: &mut [libc::c_char], src: &[u8]) {
	dst.fill(0);
	for (d, &s) in dst.iter_mut().zip(src) {
		*d = libc::c_char::from_ne_bytes([s]);
	}
}

/// Writes `record` with the current time as `kind`.
#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
fn write(record: &mut libc::utmpx, kind: libc::c_short) -> bool {
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default();
	record.ut_type = kind;
	record.ut_tv.tv_sec = now.as_secs().try_into().unwrap_or_default();
	record.ut_tv.tv_usec = now.subsec_micros().try_into().unwrap_or_default();
	// SAFETY: a fully initialized record; the utmpx calls are paired.
	unsafe {
		libc::setutxent();
		let ok = !libc::pututxline(record).is_null();
		libc::endutxent();
		ok
	}
}

impl Entry {
	/// Records `user` logged in on `line` (e.g. `aiden/4242`) from `host`
	/// for process `pid`; `None` when the record cannot be written.
	#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
	pub(super) fn login(user: &str, line: &str, host: &str, pid: u32) -> Option<Self> {
		// SAFETY: utmpx is plain data; all zeroes is a valid empty record.
		let mut record: libc::utmpx = unsafe { std::mem::zeroed() };
		put(&mut record.ut_user, user.as_bytes());
		put(&mut record.ut_line, line.as_bytes());
		put(&mut record.ut_host, host.as_bytes());
		// The id tells this login's record from others' (pututxline
		// replaces the record with the same id): the pid's bytes.
		put(&mut record.ut_id, &pid.to_le_bytes());
		record.ut_pid = pid.try_into().ok()?;
		write(&mut record, libc::USER_PROCESS).then_some(Self { record })
	}

	/// No `utmpx` here.
	#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
	pub(super) fn login(_user: &str, _line: &str, _host: &str, _pid: u32) -> Option<Self> {
		None
	}
}

#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
impl Drop for Entry {
	fn drop(&mut self) {
		// A dead process keeps its line and id but no user.
		put(&mut self.record.ut_user, b"");
		put(&mut self.record.ut_host, b"");
		if !write(&mut self.record, libc::DEAD_PROCESS) {
			tracing::warn!(pid = self.record.ut_pid, "cannot mark login record dead");
		}
	}
}

#[cfg(all(test, any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
mod tests {
	use super::*;

	#[test]
	fn fields_are_truncated_and_padded() {
		let mut field = [libc::c_char::from_ne_bytes([1]); 4];
		put(&mut field, b"aiden/1234");
		assert_eq!(field.map(|c| c.to_ne_bytes()[0]), *b"aide");
		put(&mut field, b"ab");
		assert_eq!(field.map(|c| c.to_ne_bytes()[0]), *b"ab\0\0");
	}
}
