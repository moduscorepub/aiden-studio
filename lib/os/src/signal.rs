//! Unix signals as events a loop waits for, instead of actions that end the
//! process.
//!
//! [`catch`] gives each signal a handler that notes it in one set for the
//! process and writes a byte to a socket; the handler is async-signal-safe
//! and leaves `errno` as it found it. The process then [`take`]s the
//! signals noted, [`wait`]s for one, or polls [`fd`] beside descriptors of
//! its own (the session daemon's loop). The notes are the process's: one
//! consumer takes them.
//!
//! The handler is a real one, not `SIG_IGN`, so programs the process starts
//! get each signal's default action back at `exec`. A library that installs
//! handlers of its own (aiden-sdk's raw mode) replaces it; [`catch`] again
//! puts it back.
//!
//! [`hangup`](crate::hangup) is built on it: the terminal going away.
//!
//! # Example
//! ```ignore
//! signal::catch(&[libc::SIGTERM, libc::SIGINT])?;
//! loop {
//! 	let caught = signal::wait(Some(Duration::from_secs(1)));
//! 	if let Some(signal) = caught.first(&[libc::SIGTERM, libc::SIGINT]) {
//! 		break signal;
//! 	}
//! }
//! ```

use std::{
	io::{self, Read as _},
	os::{
		fd::{AsFd as _, AsRawFd as _, BorrowedFd, IntoRawFd as _},
		unix::net::UnixStream,
	},
	sync::{
		OnceLock,
		atomic::{AtomicI32, AtomicU64, Ordering},
	},
	time::Duration,
};

use parking_lot::Mutex;

/// The signals noted since the last [`take`], one bit per signal number.
static NOTED: AtomicU64 = AtomicU64::new(0);
/// The socket end the handler writes to; -1 until the first [`catch`].
/// Never closed.
static POKE: AtomicI32 = AtomicI32::new(-1);
/// The end [`wait`] and [`fd`] read.
static WAKE: OnceLock<UnixStream> = OnceLock::new();
/// Serializes [`catch`]es, which make the socket pair once.
static CATCHING: Mutex<()> = Mutex::new(());

/// Signals noted together, as [`take`] and [`wait`] return them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caught(u64);

impl Caught {
	/// Whether `signal` is among them.
	pub fn has(self, signal: libc::c_int) -> bool {
		bit(signal).is_some_and(|bit| self.0 & bit != 0)
	}

	/// The first of `signals` among them, in the order given.
	pub fn first(self, signals: &[libc::c_int]) -> Option<libc::c_int> {
		signals.iter().copied().find(|&signal| self.has(signal))
	}

	/// Whether no signal came.
	pub const fn is_empty(self) -> bool {
		self.0 == 0
	}
}

/// The bit of `signal` in a [`Caught`]; `None` for numbers it cannot hold.
fn bit(signal: libc::c_int) -> Option<u64> {
	u32::try_from(signal)
		.ok()
		.and_then(|n| 1_u64.checked_shl(n))
}

/// Installs (or puts back) the handler for each of `signals`, which from
/// then on are noted instead of acted on.
///
/// # Errors
/// When the wake socket cannot be made (the first call) or a handler cannot
/// be installed (a signal that cannot be caught, such as `SIGKILL`); the
/// signals before it keep theirs.
pub fn catch(signals: &[libc::c_int]) -> io::Result<()> {
	let _alone = CATCHING.lock();
	if WAKE.get().is_none() {
		let (wake, poke) = UnixStream::pair()?;
		wake.set_nonblocking(true)?;
		poke.set_nonblocking(true)?;
		POKE.store(poke.into_raw_fd(), Ordering::SeqCst);
		let _ = WAKE.set(wake);
	}
	for &signal in signals {
		if bit(signal).is_none() {
			return Err(io::Error::from_raw_os_error(libc::EINVAL));
		}
		// SAFETY: a zeroed `sigaction` is a valid value to fill in; the
		// handler only does async-signal-safe work (atomics, `write`,
		// `errno`), and the pointers passed outlive the call.
		let installed = unsafe {
			let mut action: libc::sigaction = std::mem::zeroed();
			action.sa_sigaction = note as extern "C" fn(libc::c_int) as libc::sighandler_t;
			action.sa_flags = libc::SA_RESTART;
			libc::sigemptyset(&raw mut action.sa_mask);
			libc::sigaction(signal, &raw const action, std::ptr::null_mut())
		};
		if installed != 0 {
			return Err(io::Error::last_os_error());
		}
	}
	Ok(())
}

/// The handler: notes `signal` and pokes the wake socket, never blocking (a
/// full socket has been poked already) and leaving `errno` as it was.
extern "C" fn note(signal: libc::c_int) {
	let saved = crate::errno::get();
	if let Some(bit) = bit(signal) {
		NOTED.fetch_or(bit, Ordering::SeqCst);
	}
	let fd = POKE.load(Ordering::SeqCst);
	if fd >= 0 {
		// SAFETY: `write` is async-signal-safe; one byte from the stack to
		// the socket's nonblocking end, which stays open for the process's
		// life.
		unsafe { libc::write(fd, [1_u8].as_ptr().cast(), 1) };
	}
	crate::errno::set(saved);
}

/// The signals noted since the last look, without waiting.
pub fn take() -> Caught {
	if let Some(mut wake) = WAKE.get() {
		let mut drain = [0_u8; 64];
		while wake.read(&mut drain).is_ok_and(|read| read > 0) {}
	}
	Caught(NOTED.swap(0, Ordering::SeqCst))
}

/// Waits for a signal [`catch`] was given, up to `timeout` (`None`: until
/// one comes); the signals noted meanwhile, none when the time ran out.
/// Without a [`catch`] first, nothing can come: returns at once.
pub fn wait(timeout: Option<Duration>) -> Caught {
	let Some(wake) = WAKE.get() else {
		return Caught::default();
	};
	let millis = timeout.map_or(-1, |timeout| {
		libc::c_int::try_from(timeout.as_millis().saturating_add(1)).unwrap_or(libc::c_int::MAX)
	});
	loop {
		let caught = take();
		if !caught.is_empty() {
			return caught;
		}
		let mut poll = libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 };
		// SAFETY: one valid pollfd, alive for the call. An interrupted poll
		// is a signal, which `take` finds.
		unsafe { libc::poll(&raw mut poll, 1, millis) };
		if timeout.is_some() {
			return take();
		}
	}
}

/// The descriptor that turns readable when a signal is noted, for a loop
/// that polls descriptors of its own; [`take`] empties it. `None` before
/// the first [`catch`].
pub fn fd() -> Option<BorrowedFd<'static>> {
	WAKE.get().map(|wake| wake.as_fd())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A caught signal is noted, wakes a waiter and is gone after it is
	/// taken; the process lives on.
	#[test]
	fn caught_signals_are_noted_once() {
		catch(&[libc::SIGUSR2]).unwrap();
		// SAFETY: raises a signal this test caught.
		assert_eq!(unsafe { libc::raise(libc::SIGUSR2) }, 0);
		let caught = wait(Some(Duration::from_secs(5)));
		assert_eq!(caught.first(&[libc::SIGUSR1, libc::SIGUSR2]), Some(libc::SIGUSR2));
		assert!(!caught.has(libc::SIGUSR1));
		assert!(take().is_empty());
	}

	/// Signals that cannot be caught are refused.
	#[test]
	fn uncatchable_signals_are_refused() {
		assert!(catch(&[libc::SIGKILL]).is_err());
		assert!(catch(&[64]).is_err());
	}
}
