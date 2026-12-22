//! The lease on the global hotkeys among the Terns of one configuration
//! folder (macOS, Windows).
//!
//! The system gives a hotkey to one app at a time: a second Aiden process (a
//! `aiden` typed on macOS while Aiden runs, a restart's Aiden while the one it
//! replaces quits, a `--control` Aiden) would be refused the keys the first
//! one holds, and say so. So the Terns take turns: the one holding
//! [`FILE`] locked registers them ([`super::sync_global`]); the others wait
//! for the lock on a thread, and the first to get it once that Aiden quits
//! registers them in turn.

use std::fs::{self, File, TryLockError};

use parking_lot::Mutex;
use aiden_thread::{Qos, Wake};

/// The lock file, in the configuration folder.
const FILE: &str = "hotkeys.lock";

/// This process's lease, shared with the thread waiting for it.
static LEASE: Mutex<Lease> = Mutex::new(Lease::Free);

/// Where this process stands.
enum Lease {
	/// Not held: no hotkey is set.
	Free,
	/// Another Aiden holds it: a thread waits for it, then wakes this (the
	/// wake of the window registering the hotkeys).
	Waiting(Wake),
	/// Held through the locked file; `None` when it could not be locked, and
	/// the system alone decides.
	Held(#[expect(dead_code, reason = "held for its lock, released on drop")] Option<File>),
}

/// Whether this process may register the global hotkeys, which the window
/// registering them for it, woken by `wake`, wants (`want`) or not.
///
/// Wanted, the lease is asked for: held at once unless another Aiden holds
/// it, else `wake` wakes once it came free. Not wanted, it is given up, for
/// another Aiden to register its own.
pub(super) fn leased(want: bool, wake: &Wake) -> bool {
	let mut lease = LEASE.lock();
	match (&mut *lease, want) {
		(Lease::Held(_), true) => true,
		(Lease::Waiting(waiting), _) => {
			waiting.clone_from(wake);
			false
		},
		(Lease::Held(_), false) => {
			*lease = Lease::Free;
			false
		},
		(Lease::Free, false) => false,
		(Lease::Free, true) => {
			*lease = ask(wake);
			matches!(*lease, Lease::Held(_))
		},
	}
}

/// Asks for the lease: held unless another Aiden holds it, then waited for
/// ([`wait`]).
fn ask(wake: &Wake) -> Lease {
	let Some(dir) = crate::settings::config_dir() else {
		return Lease::Held(None);
	};
	let file = fs::create_dir_all(&dir).and_then(|()| {
		File::options()
			.create(true)
			.truncate(false)
			.write(true)
			.open(dir.join(FILE))
	});
	let file = match file {
		Ok(file) => file,
		Err(error) => {
			tracing::warn!(%error, "cannot open the hotkey lease");
			return Lease::Held(None);
		},
	};
	match file.try_lock() {
		Ok(()) => Lease::Held(Some(file)),
		Err(TryLockError::WouldBlock) => wait(file, wake),
		Err(TryLockError::Error(error)) => {
			tracing::warn!(%error, "cannot lock the hotkey lease");
			Lease::Held(None)
		},
	}
}

/// Waits on a thread for the lease another Aiden holds through `file`, then
/// wakes the window registering the hotkeys.
fn wait(file: File, wake: &Wake) -> Lease {
	tracing::info!("another Aiden holds the global hotkeys: waiting for it to quit");
	let spawned = aiden_thread::Builder::new("hotkey-lease", Qos::Background).spawn(move || {
		let locked = file.lock();
		if let Err(error) = &locked {
			tracing::warn!(%error, "cannot lock the hotkey lease");
		}
		let held = Lease::Held(locked.is_ok().then_some(file));
		let waiting = std::mem::replace(&mut *LEASE.lock(), held);
		if let Lease::Waiting(wake) = waiting {
			tracing::info!("took over the global hotkeys");
			wake.wake();
		}
	});
	match spawned {
		Ok(_) => Lease::Waiting(wake.clone()),
		Err(error) => {
			tracing::warn!(%error, "cannot wait for the hotkey lease");
			Lease::Held(None)
		},
	}
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use super::*;

	/// A Aiden starting while another holds the hotkeys registers none and
	/// waits; once that Aiden quits it takes them over, waking the window
	/// registering them, and gives them up when no hotkey is set.
	#[test]
	fn a_second_aiden_takes_the_hotkeys_over_once_the_first_quits() {
		let dir = tempfile::tempdir().expect("a config directory");
		// SAFETY: nextest runs each test in a process of its own; nothing
		// else reads the environment here.
		unsafe { std::env::set_var(crate::settings::CONFIG_DIR_ENV, dir.path()) };
		let path = dir.path().join(FILE);
		let first = File::create(&path).expect("the lock file");
		first.lock().expect("the first Aiden's lease");
		let (tx, woken) = flume::bounded(1);
		let wake = Wake::Channel(tx);
		assert!(!leased(true, &wake), "the first Aiden holds the hotkeys");
		assert!(!leased(true, &wake), "still the first Aiden's");
		assert!(woken.try_recv().is_err(), "no wake while it runs");
		drop(first);
		woken
			.recv_timeout(Duration::from_secs(10))
			.expect("a wake once the first Aiden quit");
		assert!(leased(true, &wake), "taken over");
		assert!(!leased(false, &wake), "no hotkey set: given up");
		let next = File::open(&path).expect("the lock file");
		assert!(next.try_lock().is_ok(), "free for another Aiden");
	}
}
