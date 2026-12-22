//! Haptics a view asks its host for ([`crate::Output::Haptic`]).
//!
//! A touch control drawn here (a chip, a long press's lift, a sheet's detent)
//! pairs the moment the user caused with a feel, which the host plays where it
//! has an actuator (Aiden's phone shell) and drops elsewhere.

/// What a haptic feels like, by what happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Haptic {
	/// A discrete value changed: a segment, picker or chip stepped to the next
	/// choice.
	Selection,
	/// A light snap: a page popped, a sheet settled.
	Light,
	/// A threshold crossed or an element lifted: a long press's lift.
	Medium,
	/// A crisp detent or a commit point: a sheet at a detent, a Stop pressed.
	Rigid,
	/// An action succeeded where its effect isn't in sight.
	Success,
	/// An action needs attention: a destructive confirm presented.
	Warning,
	/// An action failed.
	Error,
}
