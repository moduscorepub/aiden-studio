//! Live Activities: one per push grant on the Lock Screen and in the Dynamic
//! Island, through the app's Swift bridge.
//!
//! `ActivityKit` is Swift only, so the app links a static library
//! (`tools/ios/extensions/bridge/ActivityBridge.swift`, built and linked by
//! `tools/ios/build.sh`) whose five C functions are declared here; checking
//! this crate needs neither. Nothing calls the other four where
//! `aiden_activity_supported` says no ([`available`]).
//!
//! [`show`] starts or updates an activity and [`end`] ends it. The bridge
//! answers through two handlers: the push tokens a server updates the
//! activities through, and the Allow and Deny buttons of an activity. It
//! calls both on the main thread, the buttons' inside the system's call
//! that performs the button, so they only copy their text and leave the
//! event ([`Event::LiveActivityToken`], [`Event::LiveActivityAnswer`]) on
//! the main queue.
//!
//! The system launches the app in the background to perform a button, or to
//! issue the token of an activity a push started, and suspends it again
//! moments later. A button therefore holds a background task
//! ([`grace::hold`]) for [`ANSWER_TIME`], in which the app posts the answer,
//! and a button or a running activity's token starts an app that has no
//! scene ([`app::deliver_or_start`]). The other tokens wait for the app.

use std::{
	ffi::{CStr, c_char},
	ptr,
	sync::Once,
	time::Duration,
};

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};

use super::{app, bridge, grace};
use crate::{Event, LiveActivity, LiveActivityEnd, LiveActivityError};

/// How long a button's answer keeps the app running: time to post it, and
/// less than the 30 s or so after which the system ends the task itself.
const ANSWER_TIME: Duration = Duration::from_secs(25);

/// Hands the bridge its handlers once.
static HANDLERS: Once = Once::new();

// The bridge's functions, as `ActivityBridge.swift` documents them. Text is
// NUL-terminated UTF-8 that the bridge reads before it returns, and every
// function may be called from any thread.
unsafe extern "C" {
	/// Whether this system has Live Activities (iOS 17.2 or later) and the
	/// user has them turned on for the app.
	safe fn aiden_activity_supported() -> bool;
	/// Shows `state_json` in the activity of `grant`, starting one when none
	/// runs; [`bridge::outcome`] reads the result.
	fn aiden_activity_start_or_update(
		grant: *const c_char,
		state_json: *const c_char,
		alert: bool,
		stale_s: u32,
	) -> i32;
	/// Ends the activities of `grant`, leaving `state_json` (null: the state
	/// shown) on the Lock Screen for `dismiss_s` seconds.
	fn aiden_activity_end(grant: *const c_char, state_json: *const c_char, dismiss_s: u32);
	/// Installs the receiver of push tokens, which the bridge calls on the
	/// main thread with each argument null or text valid for the call.
	fn aiden_activity_set_token_handler(
		handler: unsafe extern "C" fn(grant: *const c_char, token: *const c_char),
	);
	/// Installs the receiver of an activity's buttons, which the bridge
	/// calls on the main thread with text valid for the call.
	fn aiden_activity_set_answer_handler(
		handler: unsafe extern "C" fn(
			grant: *const c_char,
			ask: *const c_char,
			answer: *const c_char,
		),
	);
}

/// Whether Live Activities can show now: the system has them and the user
/// has them turned on for the app, which may change while it runs. The
/// first time they can, the bridge gets its handlers.
pub fn available() -> bool {
	let available = aiden_activity_supported();
	if available {
		// SAFETY: each is the C function the bridge declares for it, kept
		// for the life of the process, and asks of its caller only what the
		// bridge promises: text that is null or NUL-terminated and valid for
		// the call.
		HANDLERS.call_once(|| unsafe {
			aiden_activity_set_token_handler(token_changed);
			aiden_activity_set_answer_handler(answered);
		});
	}
	available
}

/// Installs the handlers as the app launches, where there are Live
/// Activities: a button on one may be what the system launched the app for,
/// and its answer goes to the handler installed by then.
pub fn launched() {
	if !available() {
		tracing::debug!("no live activities");
	}
}

/// Shows `activity`: updates the running activity of its grant, else starts
/// one.
pub fn show(activity: &LiveActivity) -> Result<(), LiveActivityError> {
	if !available() {
		return Err(unavailable());
	}
	let grant = bridge::outgoing(&activity.id)?;
	let state = bridge::outgoing(&activity.state)?;
	// SAFETY: both are NUL-terminated strings alive across the call, which
	// reads them before it returns.
	let code = unsafe {
		aiden_activity_start_or_update(
			grant.as_ptr(),
			state.as_ptr(),
			activity.alert,
			activity.stale_s,
		)
	};
	bridge::outcome(code)
}

/// Why nothing shows where the bridge says there are no Live Activities:
/// the user turned them off on a system that has them (iOS 17.2 and later,
/// the bridge's own bound), or the system has none.
fn unavailable() -> LiveActivityError {
	let first = NSOperatingSystemVersion { majorVersion: 17, minorVersion: 2, patchVersion: 0 };
	if NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(first) {
		LiveActivityError::Disabled
	} else {
		LiveActivityError::Unsupported
	}
}

/// Ends the activities of the grant `id`, leaving `state` (`None`: the state
/// shown) on the Lock Screen until `when`.
pub fn end(id: &str, state: Option<&str>, when: LiveActivityEnd) {
	if !available() {
		return;
	}
	// No grant has an id that cannot cross, so no activity is its.
	let Ok(grant) = bridge::outgoing(id) else {
		return;
	};
	// A final state that cannot cross is one the view could not decode
	// either: the state shown stays, as the bridge leaves it for those.
	let state = state.and_then(|state| bridge::outgoing(state).ok());
	let state_json = state.as_deref().map_or(ptr::null(), CStr::as_ptr);
	// SAFETY: `grant`, and `state_json` unless null, are NUL-terminated
	// strings alive across the call, which reads them before it returns.
	unsafe { aiden_activity_end(grant.as_ptr(), state_json, bridge::dismiss_s(when)) };
}

/// The bridge's token handler: `(NULL, token)` is the device's push-to-start
/// token, `(grant, token)` the update token of that grant's activity,
/// `(grant, NULL)` says that activity is gone and `(NULL, NULL)` that the
/// user turned Live Activities off.
///
/// # Safety
/// Each argument is null or points to a NUL-terminated string that stays
/// valid for the call.
unsafe extern "C" fn token_changed(grant: *const c_char, token: *const c_char) {
	// SAFETY: each is null or a NUL-terminated string valid for this call,
	// as the caller promises.
	let (id, token) = unsafe { (bridge::incoming(grant), bridge::incoming(token)) };
	tracing::debug!(activity = id.is_some(), gone = token.is_none(), "live activity token");
	// A running activity's token is what its sender updates it through, and
	// the system may have launched the app only to issue it (a push started
	// the activity): the app has to run to pass it on. The other tokens can
	// wait for the app.
	let start = id.is_some() && token.is_some();
	DispatchQueue::main().exec_async(move || {
		deliver(Event::LiveActivityToken { id, token }, start);
	});
}

/// The bridge's answer handler: the button `answer` (`allow-once`,
/// `allow-session` or `deny`) to the question `ask` on the activity of
/// `grant`, which the system may have launched the app to perform.
///
/// # Safety
/// Each argument is null or points to a NUL-terminated string that stays
/// valid for the call.
unsafe extern "C" fn answered(grant: *const c_char, ask: *const c_char, answer: *const c_char) {
	// SAFETY: each is null or a NUL-terminated string valid for this call,
	// as the caller promises.
	let text = unsafe { (bridge::incoming(grant), bridge::incoming(ask), bridge::incoming(answer)) };
	let (Some(id), Some(ask), Some(answer)) = text else {
		return;
	};
	tracing::debug!("live activity answer");
	// Held from here rather than from the event: the system may suspend the
	// app once the button is performed, which is when this returns. The
	// task is the main thread's to hold, where the bridge calls.
	if MainThreadMarker::new().is_some() {
		grace::hold(ANSWER_TIME);
	}
	DispatchQueue::main().exec_async(move || {
		deliver(Event::LiveActivityAnswer { id, ask, answer }, true);
	});
}

/// Delivers `event` from the main queue. With `start`, an app the system
/// launched in the background starts for it ([`app::deliver_or_start`]).
fn deliver(event: Event, start: bool) {
	match MainThreadMarker::new() {
		Some(mtm) if start => app::deliver_or_start(mtm, event),
		_ => app::deliver(event),
	}
}
