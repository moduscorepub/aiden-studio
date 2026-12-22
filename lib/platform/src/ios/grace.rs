//! Background grace: a UIKit background task that keeps the app running for
//! a while after it leaves the screen.
//!
//! The system suspends an app a fraction of a second after it goes to the
//! background (about 0.2 s, measured), so an app that learns something
//! moments later, such as that an agent on a remote host started waiting for
//! the user, can neither post a notification nor update anything. While the
//! app asks for the grace ([`set`]), entering the background begins a task
//! (`beginBackgroundTaskWithName:expirationHandler:`) that ends when the
//! scene returns to the foreground, when the system says the time is up, or
//! when the app stops asking. The system decides how long that is: on the
//! order of 30 s, and less when it is short of resources.
//!
//! The same task keeps the app running for work the system handed it in the
//! background (`hold`), whatever the app asked and for a time of its own.
//! At most one task runs at a time, until neither the grace nor a hold needs
//! it ([`Reasons`]).

use std::cell::{Cell, RefCell};
#[cfg(feature = "notifications")]
use std::time::Duration;

use block2::RcBlock;
#[cfg(feature = "notifications")]
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::msg_send;
use objc2_foundation::NSString;

use super::{reasons::Reasons, uikit};

thread_local! {
	/// Whether the app asked for the grace.
	static WANTED: Cell<bool> = const { Cell::new(false) };
	/// The running background task's identifier.
	static TASK: Cell<Option<usize>> = const { Cell::new(None) };
	/// What the running task is needed for.
	static NEEDED: RefCell<Reasons> = const { RefCell::new(Reasons::NONE) };
}

/// Turns the grace on or off; off ends a running task no hold needs.
pub fn set(on: bool) {
	WANTED.set(on);
	if !on && NEEDED.with_borrow_mut(Reasons::grace_over) {
		finish();
	}
}

/// The scene entered the background: begins a task when the app asked for
/// the grace and none runs.
pub fn entered_background() {
	if WANTED.get() {
		NEEDED.with_borrow_mut(Reasons::grace);
		begin();
	}
}

/// Keeps the app running for `limit` from now, whether or not the app asked
/// for the grace: the system handed it work in the background (a Live
/// Activity's button) and suspends it again before the work is done. The
/// hold ends sooner when the scene returns to the foreground or the system
/// says the time is up, and a later hold replaces it. Main thread only, as
/// the rest of the grace.
#[cfg(feature = "notifications")]
pub fn hold(limit: Duration) {
	let hold = NEEDED.with_borrow_mut(Reasons::hold);
	begin();
	let when = DispatchTime::try_from(limit).unwrap_or(DispatchTime::FOREVER);
	let _ = DispatchQueue::main().after(when, move || {
		if NEEDED.with_borrow_mut(|needed| needed.hold_over(hold)) {
			tracing::debug!("background hold ran out");
			finish();
		}
	});
}

/// Begins the task unless one runs.
fn begin() {
	if TASK.get().is_some() {
		return;
	}
	// UIKit calls the handler on the main thread shortly before the time
	// runs out; a task still running after it gets the app killed.
	let expired = RcBlock::new(|| {
		tracing::debug!("background grace expired");
		end();
	});
	let name = NSString::from_str("background grace");
	// SAFETY: `beginBackgroundTaskWithName:expirationHandler:` takes a name
	// and a block without arguments, and returns the task's
	// `UIBackgroundTaskIdentifier` (an `NSUInteger`).
	let task: usize = unsafe {
		msg_send![
			&*uikit::application(),
			beginBackgroundTaskWithName: &*name,
			expirationHandler: &*expired
		]
	};
	// SAFETY: an immutable UIKit constant.
	let invalid = unsafe { uikit::UIBackgroundTaskInvalid };
	if task == invalid {
		tracing::debug!("the system grants no background grace");
		return;
	}
	tracing::debug!("background grace began");
	TASK.set(Some(task));
}

/// Ends the running task, if any, whatever needed it: the scene is back in
/// the foreground or the time is up.
pub fn end() {
	NEEDED.with_borrow_mut(Reasons::clear);
	finish();
}

/// Tells UIKit the running task, if any, is over.
fn finish() {
	if let Some(task) = TASK.take() {
		// SAFETY: `endBackgroundTask:` takes the identifier
		// `beginBackgroundTaskWithName:expirationHandler:` returned.
		let _: () = unsafe { msg_send![&*uikit::application(), endBackgroundTask: task] };
	}
}
