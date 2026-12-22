//! Secure Keyboard Entry: Carbon's `EnableSecureEventInput` keeps other
//! processes' event taps and global monitors from reading keystrokes. The
//! call is a system-wide counter, so one app-wide state holds it once while
//! the app is active and any window asks, balanced by exactly one
//! `DisableSecureEventInput`.

use std::{cell::RefCell, ptr};

use super::{
	shortcuts::{NO_ERR, OsStatus},
	view::AidenView,
};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
	/// Raises the system's secure-input count.
	fn EnableSecureEventInput() -> OsStatus;
	/// Lowers the system's secure-input count.
	fn DisableSecureEventInput() -> OsStatus;
}

thread_local! {
	/// The app's secure-input state (main thread).
	static SECURE: RefCell<Secure> = const { RefCell::new(Secure::new()) };
}

/// Which windows want secure input, whether the app is active, and whether
/// this app holds the system's secure input.
#[derive(Debug)]
struct Secure {
	/// Addresses of the views of the windows that want it.
	owners:  Vec<usize>,
	/// The app is active (`NSApplication` became and did not resign
	/// active).
	active:  bool,
	/// The last `EnableSecureEventInput` succeeded and no
	/// `DisableSecureEventInput` balanced it yet.
	enabled: bool,
}

impl Secure {
	/// No window asks; the app is not active yet.
	const fn new() -> Self {
		Self { owners: Vec::new(), active: false, enabled: false }
	}

	/// Records whether window `owner` wants secure input.
	fn want(&mut self, owner: usize, on: bool) {
		let at = self.owners.iter().position(|&o| o == owner);
		match (at, on) {
			(None, true) => self.owners.push(owner),
			(Some(at), false) => {
				self.owners.swap_remove(at);
			},
			_ => {},
		}
	}

	/// The Carbon call due: `Some(true)` to enable, `Some(false)` to
	/// disable, `None` when the system already matches.
	fn due(&self) -> Option<bool> {
		let on = self.active && !self.owners.is_empty();
		(on != self.enabled).then_some(on)
	}

	/// Makes the due Carbon call; the state flips only when it succeeds,
	/// so the system's counter stays balanced and a refusal is retried at
	/// the next change.
	fn apply(&mut self) {
		let Some(on) = self.due() else { return };
		// SAFETY: both functions take no arguments; `enabled` pairs every
		// successful enable with one disable.
		let status = unsafe {
			if on {
				EnableSecureEventInput()
			} else {
				DisableSecureEventInput()
			}
		};
		if status == NO_ERR {
			self.enabled = on;
			tracing::debug!(on, "secure keyboard entry");
		} else {
			tracing::warn!(status, on, "cannot change secure keyboard entry");
		}
	}
}

/// Records whether `owner`'s window wants secure input and applies the
/// app's state.
pub fn set(owner: &AidenView, on: bool) {
	let owner = ptr::from_ref(owner).addr();
	SECURE.with_borrow_mut(|secure| {
		secure.want(owner, on);
		secure.apply();
	});
}

/// Drops `owner`'s wish (its window is closing).
pub fn window_closed(owner: &AidenView) {
	set(owner, false);
}

/// The app became (`true`) or resigned (`false`) active.
pub fn app_active(active: bool) {
	SECURE.with_borrow_mut(|secure| {
		secure.active = active;
		secure.apply();
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn any_window_asks_only_while_the_app_is_active() {
		let mut secure = Secure::new();
		secure.want(1, true);
		assert_eq!(secure.due(), None, "inactive app");
		secure.active = true;
		assert_eq!(secure.due(), Some(true));
		secure.enabled = true;
		secure.want(2, true);
		secure.want(1, false);
		assert_eq!(secure.due(), None, "window 2 still asks");
		secure.active = false;
		assert_eq!(secure.due(), Some(false));
		secure.enabled = false;
		secure.active = true;
		secure.want(2, false);
		assert_eq!(secure.due(), None, "no window asks");
	}

	#[test]
	fn repeated_wishes_need_one_release() {
		let mut secure = Secure::new();
		secure.active = true;
		secure.want(1, true);
		secure.want(1, true);
		secure.enabled = true;
		secure.want(1, false);
		assert_eq!(secure.due(), Some(false));
	}
}
