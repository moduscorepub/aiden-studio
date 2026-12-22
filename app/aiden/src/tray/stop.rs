//! Stop Sessions…, step by step ([`Flow`]).
//!
//! The daemon decides whether stopping needs its user's word, not the
//! helper: the summaries the helper holds may be late, or none may have
//! come yet. So the row first asks the daemon unconfirmed. Programs run:
//! the daemon answers with what a stop would end and changes nothing, the
//! helper asks its user naming exactly that, and only their Stop sends the
//! request again, confirmed. Whatever else comes back, or nothing at all,
//! stops nothing and says so.

use aiden_platform::{DialogResult, MessageBox};

use super::menu;
use crate::daemon::wire::Stop;

/// Where Stop Sessions… stands. One runs at a time: the row does nothing
/// until the one before it is back at [`Flow::Rest`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Flow {
	/// Nothing is under way.
	#[default]
	Rest,
	/// The daemon was asked and has not answered.
	Asked,
	/// The question is up.
	Question,
	/// A box saying why nothing stopped is up.
	Notice,
}

/// What the helper does next for a [`Flow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
	/// Ask the daemon to stop; `confirmed` once its user said Stop to the
	/// question. Its answer comes back through [`Flow::heard`].
	Request {
		/// The user answered the question naming what ends.
		confirmed: bool,
	},
	/// Show this box. Its answer comes back through [`Flow::answered`].
	Show(MessageBox),
}

impl Flow {
	/// The row was chosen: asks the daemon, unconfirmed.
	pub(super) fn chosen(&mut self) -> Option<Step> {
		if *self != Self::Rest {
			return None;
		}
		*self = Self::Asked;
		Some(Step::Request { confirmed: false })
	}

	/// The daemon answered `answer` (`None`: it did not, in the time a
	/// request gets). It stops, or a box says what it wants to hear first
	/// or why nothing stopped. An answer nobody waits for is dropped.
	pub(super) fn heard(&mut self, answer: Option<Stop>) -> Option<Step> {
		if *self != Self::Asked {
			return None;
		}
		let (next, message) = match answer {
			Some(Stop::Stopping { .. }) => {
				*self = Self::Rest;
				return None;
			},
			Some(Stop::Confirm { programs, working }) => {
				(Self::Question, menu::stop_question(programs, working))
			},
			Some(Stop::Refused { reason }) => (Self::Notice, menu::refusal(&reason)),
			None => (Self::Notice, menu::unreachable()),
		};
		*self = next;
		Some(Step::Show(message))
	}

	/// The box that was up closed with `result`. Only the question's Stop
	/// button goes on, to the confirmed request; closing it any other way,
	/// a question nobody saw, and a notice's OK end the flow.
	pub(super) fn answered(&mut self, result: &DialogResult) -> Option<Step> {
		let stop = *self == Self::Question
			&& matches!(result, DialogResult::Message { button, .. } if *button == menu::STOP_BUTTON);
		if !stop {
			*self = Self::Rest;
			return None;
		}
		*self = Self::Asked;
		Some(Step::Request { confirmed: true })
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The box closed by its button `button`.
	const fn pressed(button: usize) -> DialogResult {
		DialogResult::Message { button, checked: false }
	}

	/// The step after the user pressed the Stop button's place in the box
	/// that is up.
	fn said_stop(flow: &mut Flow) -> Option<Step> {
		flow.answered(&pressed(menu::STOP_BUTTON))
	}

	/// A flow whose first, unconfirmed request the daemon answered `answer`;
	/// the step that followed.
	fn asked(answer: Option<Stop>) -> (Flow, Option<Step>) {
		let mut flow = Flow::default();
		assert_eq!(flow.chosen(), Some(Step::Request { confirmed: false }));
		let step = flow.heard(answer);
		(flow, step)
	}

	#[test]
	fn the_row_asks_the_daemon_unconfirmed_and_once_at_a_time() {
		let mut flow = Flow::default();
		assert_eq!(flow.chosen(), Some(Step::Request { confirmed: false }));
		assert_eq!(flow.chosen(), None, "a second choice sends no second request");
		assert_eq!(flow.heard(Some(Stop::Stopping { programs: 0, working: 0 })), None);
		assert_eq!(flow.chosen(), Some(Step::Request { confirmed: false }), "done: it may ask again");
	}

	#[test]
	fn the_daemon_s_numbers_word_the_question_and_only_stop_confirms() {
		let confirm = Stop::Confirm { programs: 4, working: 2 };
		let (mut flow, step) = asked(Some(confirm.clone()));
		assert_eq!(step, Some(Step::Show(menu::stop_question(4, 2))));
		assert_eq!(flow.chosen(), None, "the question is up");
		assert_eq!(said_stop(&mut flow), Some(Step::Request { confirmed: true }));
		assert_eq!(flow.heard(Some(Stop::Stopping { programs: 4, working: 2 })), None);
		assert_eq!(flow, Flow::Rest);

		for kept in [pressed(menu::STOP_BUTTON + 1), DialogResult::Unshown] {
			let (mut flow, _) = asked(Some(confirm.clone()));
			assert_eq!(flow.answered(&kept), None, "{kept:?} sends nothing");
			assert_eq!(flow, Flow::Rest);
		}
	}

	#[test]
	fn a_confirmed_stop_the_daemon_wants_confirmed_again_asks_again() {
		let (mut flow, _) = asked(Some(Stop::Confirm { programs: 1, working: 0 }));
		assert_eq!(said_stop(&mut flow), Some(Step::Request { confirmed: true }));
		let again = flow.heard(Some(Stop::Confirm { programs: 3, working: 1 }));
		assert_eq!(again, Some(Step::Show(menu::stop_question(3, 1))), "with what runs now");
	}

	#[test]
	fn a_refusal_shows_its_reason_and_stops_nothing() {
		let reason = String::from("Close the Aiden windows opened before the update.");
		let (mut flow, step) = asked(Some(Stop::Refused { reason: reason.clone() }));
		assert_eq!(step, Some(Step::Show(menu::refusal(&reason))));
		// OK sits where the question has Stop.
		assert_eq!(said_stop(&mut flow), None);
		assert_eq!(flow, Flow::Rest);
	}

	#[test]
	fn no_answer_says_so_and_stops_nothing() {
		let (mut flow, step) = asked(None);
		assert_eq!(step, Some(Step::Show(menu::unreachable())));
		assert_eq!(said_stop(&mut flow), None);
		assert_eq!(flow, Flow::Rest);

		let (mut flow, _) = asked(Some(Stop::Confirm { programs: 2, working: 0 }));
		assert_eq!(said_stop(&mut flow), Some(Step::Request { confirmed: true }));
		assert_eq!(flow.heard(None), Some(Step::Show(menu::unreachable())));
		assert_eq!(said_stop(&mut flow), None, "OK does not ask again");
	}

	#[test]
	fn an_answer_nobody_waits_for_is_dropped() {
		let mut flow = Flow::default();
		assert_eq!(flow.heard(Some(Stop::Confirm { programs: 9, working: 9 })), None);
		assert_eq!(flow, Flow::Rest);

		let (mut flow, _) = asked(Some(Stop::Confirm { programs: 1, working: 0 }));
		assert_eq!(flow.heard(Some(Stop::Confirm { programs: 5, working: 0 })), None);
		assert_eq!(flow, Flow::Question, "the question that is up stays the one answered");
	}
}
