//! What the app's background task (`grace`) runs for: the grace the app
//! asked for, a hold for work the system handed the app in the background,
//! or both. It stands apart from the task itself, which needs `UIKit`, so that
//! it is tested everywhere.

/// What still needs the background task.
#[derive(Debug)]
pub struct Reasons {
	/// The app asked for the grace as it entered the background.
	grace: bool,
	/// Whether the latest hold still needs the task.
	held:  bool,
	/// How many holds began: the number of the latest.
	#[cfg(any(test, feature = "notifications"))]
	holds: u64,
}

impl Reasons {
	/// Nothing needs a task.
	pub const NONE: Self = Self {
		grace: false,
		held: false,
		#[cfg(any(test, feature = "notifications"))]
		holds: 0,
	};

	/// The app entered the background asking for the grace.
	pub const fn grace(&mut self) {
		self.grace = true;
	}

	/// The app stopped asking for the grace. Whether nothing needs the task
	/// any more.
	pub const fn grace_over(&mut self) -> bool {
		self.grace = false;
		self.none()
	}

	/// A hold begins, in place of an earlier one. Its number, which its
	/// limit ends it by ([`Self::hold_over`]).
	#[cfg(any(test, feature = "notifications"))]
	pub const fn hold(&mut self) -> u64 {
		self.holds += 1;
		self.held = true;
		self.holds
	}

	/// The limit of hold `hold` passed. Whether that ended it and nothing
	/// needs the task any more: the limit of a hold that was replaced or
	/// had ended has no say.
	#[cfg(any(test, feature = "notifications"))]
	pub const fn hold_over(&mut self, hold: u64) -> bool {
		if !self.held || self.holds != hold {
			return false;
		}
		self.held = false;
		self.none()
	}

	/// The task ended whatever needed it: the app is back in front, or the
	/// system's time is up.
	pub const fn clear(&mut self) {
		self.grace = false;
		self.held = false;
	}

	/// Whether nothing needs the task.
	const fn none(&self) -> bool {
		!self.grace && !self.held
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_grace_needs_the_task_until_the_app_stops_asking() {
		let mut reasons = Reasons::NONE;
		reasons.grace();
		assert!(reasons.grace_over());
		assert!(reasons.grace_over(), "nothing needs a task that never began either");
	}

	#[test]
	fn a_hold_needs_the_task_until_its_limit() {
		let mut reasons = Reasons::NONE;
		let hold = reasons.hold();
		assert!(reasons.hold_over(hold));
		assert!(!reasons.hold_over(hold), "its limit passes once");
	}

	#[test]
	fn a_hold_keeps_the_task_when_the_app_stops_asking() {
		let mut reasons = Reasons::NONE;
		reasons.grace();
		let hold = reasons.hold();
		assert!(!reasons.grace_over());
		assert!(reasons.hold_over(hold));
	}

	#[test]
	fn the_grace_keeps_the_task_past_a_holds_limit() {
		let mut reasons = Reasons::NONE;
		reasons.grace();
		let hold = reasons.hold();
		assert!(!reasons.hold_over(hold));
		assert!(reasons.grace_over());
	}

	#[test]
	fn a_later_hold_outlasts_the_earlier_limit() {
		let mut reasons = Reasons::NONE;
		let first = reasons.hold();
		let second = reasons.hold();
		assert!(!reasons.hold_over(first));
		assert!(reasons.hold_over(second));
	}

	#[test]
	fn a_limit_passing_after_the_task_ended_ends_no_later_one() {
		let mut reasons = Reasons::NONE;
		let hold = reasons.hold();
		reasons.clear();
		// The app left the screen again, asking for the grace.
		reasons.grace();
		assert!(!reasons.hold_over(hold));
		assert!(reasons.grace_over());
	}

	#[test]
	fn a_hold_after_the_task_ended_has_a_limit_of_its_own() {
		let mut reasons = Reasons::NONE;
		let first = reasons.hold();
		reasons.clear();
		let second = reasons.hold();
		assert!(!reasons.hold_over(first));
		assert!(reasons.hold_over(second));
	}
}
