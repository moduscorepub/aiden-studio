//! Semantic haptics through `View.performHapticFeedback` on the activity's
//! decor view, with the closest `HapticFeedbackConstants` for the device's
//! API level (see [`HapticFeedback`] for the table). Without
//! `FLAG_IGNORE_GLOBAL_SETTING` the system honors the user's touch-feedback
//! setting; whether the device has a vibrator comes from `Vibrator`.

use android_activity::AndroidApp;
use jni::{
	JavaVM, jni_sig, jni_str,
	objects::{JObject, JValue},
};

use super::{ime::on_ui_thread, storage::sdk};
use crate::{HapticCapability, HapticFeedback};

/// `HapticFeedbackConstants.LONG_PRESS`: the heaviest click.
const LONG_PRESS: i32 = 0;
/// `HapticFeedbackConstants.VIRTUAL_KEY`: a firm click.
const VIRTUAL_KEY: i32 = 1;
/// `HapticFeedbackConstants.CLOCK_TICK` (API 21): a faint tick.
const CLOCK_TICK: i32 = 4;
/// `HapticFeedbackConstants.CONTEXT_CLICK` (API 23): a light click.
const CONTEXT_CLICK: i32 = 6;
/// `HapticFeedbackConstants.CONFIRM` (API 30).
const CONFIRM: i32 = 16;
/// `HapticFeedbackConstants.REJECT` (API 30).
const REJECT: i32 = 17;
/// `HapticFeedbackConstants.SEGMENT_TICK` (API 34): stepping through
/// discrete choices.
const SEGMENT_TICK: i32 = 26;

/// Android 11, which added `CONFIRM` and `REJECT`.
const CONFIRM_SDK: i32 = 30;
/// Android 14, which added `SEGMENT_TICK`.
const SEGMENT_TICK_SDK: i32 = 34;

/// The `HapticFeedbackConstants` value for `feedback` on API level `sdk`
/// (the app's minimum is 28).
const fn constant(feedback: HapticFeedback, sdk: i32) -> i32 {
	match feedback {
		HapticFeedback::Selection if sdk >= SEGMENT_TICK_SDK => SEGMENT_TICK,
		HapticFeedback::Selection => CLOCK_TICK,
		HapticFeedback::ImpactLight | HapticFeedback::ImpactSoft => CONTEXT_CLICK,
		HapticFeedback::ImpactMedium | HapticFeedback::ImpactRigid => VIRTUAL_KEY,
		HapticFeedback::ImpactHeavy | HapticFeedback::Warning => LONG_PRESS,
		HapticFeedback::Success if sdk >= CONFIRM_SDK => CONFIRM,
		HapticFeedback::Success => VIRTUAL_KEY,
		HapticFeedback::Error if sdk >= CONFIRM_SDK => REJECT,
		HapticFeedback::Error => LONG_PRESS,
	}
}

/// Whether the device has a vibrator (`Vibrator.hasVibrator`), asked on
/// the calling thread: `Unverified` when the question fails.
pub(super) fn capability(app: &AndroidApp) -> HapticCapability {
	// SAFETY: AndroidApp's VM pointer is valid for the process lifetime.
	let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
	let result = vm.attach_current_thread(|env| -> jni::errors::Result<bool> {
		// SAFETY: the glue owns this global reference for the activity's
		// lifetime; JObject borrows it without deleting it.
		let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
		let service = env.new_string("vibrator")?;
		let vibrator = env
			.call_method(
				&activity,
				jni_str!("getSystemService"),
				jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
				&[JValue::Object(&service)],
			)?
			.l()?;
		if vibrator.is_null() {
			return Ok(false);
		}
		env.call_method(&vibrator, jni_str!("hasVibrator"), jni_sig!("()Z"), &[])?
			.z()
	});
	match result {
		Ok(true) => HapticCapability::Available,
		Ok(false) => HapticCapability::Unsupported,
		Err(error) => {
			tracing::warn!(%error, "cannot ask for the vibrator; haptics unverified");
			HapticCapability::Unverified
		},
	}
}

/// Performs `feedback` on the decor view on the Java UI thread, where views
/// live; a refusal (touch feedback off, the view not attached) is logged.
pub(super) fn perform(app: &AndroidApp, feedback: HapticFeedback) {
	on_ui_thread(app, "perform haptic feedback", move |env, activity| {
		let effect = constant(feedback, sdk(env)?);
		let window = env
			.call_method(activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?
			.l()?;
		let decor = env
			.call_method(&window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?
			.l()?;
		let performed = env
			.call_method(&decor, jni_str!("performHapticFeedback"), jni_sig!("(I)Z"), &[JValue::Int(
				effect,
			)])?
			.z()?;
		if !performed {
			tracing::debug!(feedback = feedback.name(), "the system declined haptic feedback");
		}
		Ok(())
	});
}
