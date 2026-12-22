//! Semantic haptics through UIKit's feedback generators: one generator per
//! kind (selection, each impact style, notification), made with the host
//! and kept prepared, so the Taptic Engine is awake for the first tap and
//! for the taps that follow one another. Whether the device has a Taptic
//! Engine comes from CoreHaptics (`CHHapticEngine.capabilitiesForHardware`),
//! read once.
//!
//! UIKit honors the user's System Haptics setting, Low Power Mode and camera
//! recording on its own; generators are main-thread objects, like the host
//! that owns them.

use objc2::{
	msg_send,
	rc::{Allocated, Retained},
	runtime::{AnyClass, AnyObject},
};

use super::uikit;
use crate::{HapticCapability, HapticFeedback, HapticOutcome, HostError};

// Links CoreHaptics so `CHHapticEngine` is registered with the runtime; the
// class is only looked up by name, so a missing framework reads as unknown
// hardware rather than a crash.
#[link(name = "CoreHaptics", kind = "framework")]
unsafe extern "C" {}

/// The host's feedback generators.
pub struct Haptics {
	/// What CoreHaptics says about the hardware.
	capability:   HapticCapability,
	/// `UISelectionFeedbackGenerator`.
	selection:    Retained<AnyObject>,
	/// `UIImpactFeedbackGenerator`s, indexed by `UIImpactFeedbackStyle`.
	impacts:      [Retained<AnyObject>; 5],
	/// `UINotificationFeedbackGenerator`.
	notification: Retained<AnyObject>,
}

impl Haptics {
	/// Makes and prepares a generator of each kind. Main thread only.
	pub fn new() -> Self {
		let impacts = [
			uikit::IMPACT_LIGHT,
			uikit::IMPACT_MEDIUM,
			uikit::IMPACT_HEAVY,
			uikit::IMPACT_SOFT,
			uikit::IMPACT_RIGID,
		]
		.map(impact);
		let haptics = Self {
			capability: capability(),
			selection: generator(c"UISelectionFeedbackGenerator"),
			impacts,
			notification: generator(c"UINotificationFeedbackGenerator"),
		};
		if haptics.capability != HapticCapability::Unsupported {
			for generator in haptics.generators() {
				prepare(generator);
			}
		}
		haptics
	}

	/// What the hardware can play, read at creation.
	pub const fn capability(&self) -> HapticCapability {
		self.capability
	}

	/// Plays `feedback` on its generator, then prepares that generator again
	/// for the next one.
	pub fn play(&self, feedback: HapticFeedback) -> Result<HapticOutcome, HostError> {
		if self.capability == HapticCapability::Unsupported {
			return Err(HostError::Unsupported);
		}
		let notification = |kind: isize| {
			// SAFETY: `notificationOccurred:` takes a
			// `UINotificationFeedbackType`; the generator is a
			// `UINotificationFeedbackGenerator`.
			let _: () = unsafe { msg_send![&*self.notification, notificationOccurred: kind] };
			&self.notification
		};
		let played = match feedback {
			HapticFeedback::Selection => {
				// SAFETY: `selectionChanged` takes no arguments; the generator
				// is a `UISelectionFeedbackGenerator`.
				let _: () = unsafe { msg_send![&*self.selection, selectionChanged] };
				&self.selection
			},
			HapticFeedback::ImpactLight => self.impact(uikit::IMPACT_LIGHT),
			HapticFeedback::ImpactMedium => self.impact(uikit::IMPACT_MEDIUM),
			HapticFeedback::ImpactHeavy => self.impact(uikit::IMPACT_HEAVY),
			HapticFeedback::ImpactSoft => self.impact(uikit::IMPACT_SOFT),
			HapticFeedback::ImpactRigid => self.impact(uikit::IMPACT_RIGID),
			HapticFeedback::Success => notification(uikit::NOTIFICATION_SUCCESS),
			HapticFeedback::Warning => notification(uikit::NOTIFICATION_WARNING),
			HapticFeedback::Error => notification(uikit::NOTIFICATION_ERROR),
		};
		prepare(played);
		Ok(HapticOutcome::Submitted)
	}

	/// Plays the impact generator of `style` (a `UIImpactFeedbackStyle`) and
	/// returns it.
	fn impact(&self, style: isize) -> &Retained<AnyObject> {
		let generator = &self.impacts[style.unsigned_abs()];
		// SAFETY: `impactOccurred` takes no arguments; the generator is a
		// `UIImpactFeedbackGenerator`.
		let _: () = unsafe { msg_send![&**generator, impactOccurred] };
		generator
	}

	/// Every generator.
	fn generators(&self) -> impl Iterator<Item = &Retained<AnyObject>> {
		[&self.selection, &self.notification]
			.into_iter()
			.chain(&self.impacts)
	}
}

/// CoreHaptics' answer for this device: `Available` with a Taptic Engine,
/// `Unsupported` without one (iPads, the simulator), `Unverified` when
/// CoreHaptics cannot be asked.
fn capability() -> HapticCapability {
	let Some(engine) = AnyClass::get(c"CHHapticEngine") else {
		tracing::debug!("CoreHaptics is unavailable; haptic hardware unverified");
		return HapticCapability::Unverified;
	};
	// SAFETY: `+capabilitiesForHardware` takes no arguments and returns an
	// object conforming to `CHHapticDeviceCapability`.
	let capabilities: Option<Retained<AnyObject>> =
		unsafe { msg_send![engine, capabilitiesForHardware] };
	let Some(capabilities) = capabilities else {
		return HapticCapability::Unverified;
	};
	// SAFETY: `supportsHaptics` is a `BOOL` property of
	// `CHHapticDeviceCapability`.
	let supported: bool = unsafe { msg_send![&*capabilities, supportsHaptics] };
	if supported {
		HapticCapability::Available
	} else {
		HapticCapability::Unsupported
	}
}

/// A new generator of the UIKit class `name`.
fn generator(name: &std::ffi::CStr) -> Retained<AnyObject> {
	let class = AnyClass::get(name).expect("UIKit defines its feedback generators");
	// SAFETY: `new` makes an instance of a UIKit feedback generator class.
	unsafe { msg_send![class, new] }
}

/// A new `UIImpactFeedbackGenerator` of `style`.
fn impact(style: isize) -> Retained<AnyObject> {
	let class =
		AnyClass::get(c"UIImpactFeedbackGenerator").expect("UIKit defines its feedback generators");
	// SAFETY: `initWithStyle:` initializes a freshly allocated
	// `UIImpactFeedbackGenerator` with a `UIImpactFeedbackStyle`.
	unsafe {
		let generator: Allocated<AnyObject> = msg_send![class, alloc];
		msg_send![generator, initWithStyle: style]
	}
}

/// Wakes the Taptic Engine for `generator`'s next feedback (UIKit keeps it
/// awake a few seconds).
fn prepare(generator: &AnyObject) {
	// SAFETY: `prepare` takes no arguments; every `UIFeedbackGenerator`
	// responds to it.
	let _: () = unsafe { msg_send![generator, prepare] };
}
