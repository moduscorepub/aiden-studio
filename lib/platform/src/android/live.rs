//! A host's live activity as an ongoing notification, which Android 16
//! promotes to a Live Update: a chip in the status bar and a card atop the
//! shade and the lock screen.
//!
//! The activity's Java side builds it (`LiveUpdate`) from a content state:
//! one notification per grant, tagged `<grant>.activity`, on its own
//! channel `live-update`. The channel is of high importance, so a state
//! shown with an alert sounds and peeks, each time; every other post is
//! silent. The title is the agent's label and the text the agent's
//! message, opened with the key
//! [`Host::set_push_keys`](crate::Host::set_push_keys) left for the grant;
//! the sub text is that key's host label, the phone's own name for the
//! host, not the one in the text. A state whose text that key does not
//! open is not shown. While an agent works or waits the notification is
//! ongoing and counts the time since then; on Android 16 it asks to be
//! promoted, a working agent shows an indeterminate bar and the chip says
//! `Allow?` while an approval waits. Older systems show the same
//! notification in its ordinary place.
//!
//! The messaging service shows what a host pushes through the same class
//! (`push`), also in a process with no native code in it; there is no token
//! to report. It takes a pushed state only under the id `<grant>.activity`,
//! and no other notification changes for one. A grant's states are numbered
//! inside their sealed text, the app's and the pushed ones alike: one not
//! above the last shown is not shown, and the members beside the text are
//! never consulted. A pushed one is not shown either while the user is in
//! the app.
//!
//! An approval that can be answered adds Allow and Deny. Only the app can
//! post an answer, so both buttons open it, unlocking the device first,
//! and arrive as
//! [`Event::LiveActivityAnswer`](crate::Event::LiveActivityAnswer) through
//! the queue of notification clicks (`notify`). A tap on the rest arrives
//! as [`Event::NotificationClicked`](crate::Event::NotificationClicked)
//! with the id `<grant>.activity`.

use jni::{
	EnvUnowned,
	errors::ThrowRuntimeExAndDefault,
	jni_sig, jni_str,
	objects::{JClass, JString, JValue},
	sys::{jlong, jstring},
};

use super::{notify::optional, storage::with_activity};
use crate::{LiveActivity, LiveActivityEnd, LiveActivityError};

/// `LiveUpdate.show`'s answer for a state that shows.
const SHOWN: i32 = 0;
/// `LiveUpdate.show`'s answer while the user has notifications off.
const DISABLED: i32 = 1;
/// `LiveUpdate.show`'s answer for a state whose text the grant's key does
/// not open.
const MALFORMED: i32 = 2;

/// Resolves a label while Java builds a live update on the calling native
/// thread. Background push has no Rust context and keeps its own English
/// labels.
pub(super) extern "system" fn native_live_text<'local>(
	mut env: EnvUnowned<'local>,
	_class: JClass<'local>,
	key: JString<'local>,
	count: jlong,
) -> jstring {
	env.with_env(|env| -> jni::errors::Result<jstring> {
		let key = key.mutf8_chars(env)?;
		let key = key.to_str();
		let label = match key.as_ref() {
			"live_activity.android.working_count" | "live_activity.android.waiting_count" => {
				aiden_i18n::tr!(key.as_ref(), count = count).into()
			},
			key => aiden_i18n::tr!(key),
		};
		Ok(env.new_string(label.as_ref())?.into_raw())
	})
	.resolve::<ThrowRuntimeExAndDefault>()
}

/// Whether a live update would show: the user allows the app's
/// notifications and its channel (`AidenActivity.liveUpdatesEnabled`).
pub(super) fn enabled() -> bool {
	let enabled = with_activity(|env, activity| {
		env.call_method(activity, jni_str!("liveUpdatesEnabled"), jni_sig!("()Z"), &[])?
			.z()
	});
	enabled.unwrap_or_else(|error| {
		tracing::warn!(%error, "cannot read whether live updates show");
		false
	})
}

/// Shows `activity`'s state as its grant's live update, starting it or
/// replacing what it showed (`AidenActivity.showLiveUpdate`).
pub(super) fn show(activity: &LiveActivity) -> Result<(), LiveActivityError> {
	let answer = with_activity(|env, object| {
		let grant = env.new_string(&activity.id)?;
		let state = env.new_string(&activity.state)?;
		env.call_method(
			object,
			jni_str!("showLiveUpdate"),
			jni_sig!("(Ljava/lang/String;Ljava/lang/String;Z)I"),
			&[JValue::Object(&grant), JValue::Object(&state), JValue::Bool(activity.alert)],
		)?
		.i()
	});
	match answer {
		Ok(code) => outcome(code),
		Err(error) => {
			tracing::warn!(%error, "cannot show the live update");
			Err(LiveActivityError::System)
		},
	}
}

/// What `LiveUpdate.show`'s answer `code` means.
const fn outcome(code: i32) -> Result<(), LiveActivityError> {
	match code {
		SHOWN => Ok(()),
		DISABLED => Err(LiveActivityError::Disabled),
		MALFORMED => Err(LiveActivityError::State),
		_ => Err(LiveActivityError::System),
	}
}

/// How long an ended live update stays, as `LiveUpdate.end` takes it: 0
/// takes it away at once.
fn stays(end: LiveActivityEnd) -> i64 {
	match end {
		LiveActivityEnd::Now => 0,
		LiveActivityEnd::After(seconds) => i64::from(seconds),
	}
}

/// Ends the live update of the grant `id`, showing `state` until it leaves
/// (`AidenActivity.endLiveUpdate`).
pub(super) fn end(id: &str, state: Option<&str>, end: LiveActivityEnd) {
	let ended = with_activity(|env, activity| {
		let grant = env.new_string(id)?;
		let state = optional(env, state)?;
		env.call_method(
			activity,
			jni_str!("endLiveUpdate"),
			jni_sig!("(Ljava/lang/String;Ljava/lang/String;J)V"),
			&[JValue::Object(&grant), JValue::Object(&state), JValue::Long(stays(end))],
		)?;
		Ok(())
	});
	if let Err(error) = ended {
		tracing::warn!(%error, "cannot end the live update");
	}
}
