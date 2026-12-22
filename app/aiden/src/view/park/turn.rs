//! Cards turning over, as a playing card does. The pile's card under the
//! pointer turns to its back, where its full title is set large under its
//! index ([`super::pile`]), and back to its face as the pointer leaves
//! ([`Turn`]): a turn reverses from wherever it is. The hand's cards leave
//! the pile back up and turn to their faces as they land ([`draw`]). The
//! face and back swap as the card passes edge-on (`.over`). At rest a card
//! lies flat, with no turn left on it and its back unmirrored (`.turning`
//! mirrors it only on the way), so its text is not resampled through a turn
//! and a mirror.

use aiden_ui::{
	Document, NodeId,
	css::{Property as P, TimingFunction, Transform},
};

/// A whole turn, face to back (ms).
const TURN_MS: f64 = 440.0;
/// How much a card grows halfway through its turn, lifted off the table.
const RISE: f32 = 0.06;

/// Where a card is in its turn.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Turn {
	/// Where the turn under way set off: 0 face up … 1 back up.
	from:  f32,
	/// When (ms).
	start: f64,
	/// Turning (or turned) over to its back.
	over:  bool,
}

impl Turn {
	/// Whether it is turning, or turned, over to its back.
	pub const fn over(self) -> bool {
		self.over
	}

	/// The end it turns to.
	const fn to(self) -> f32 {
		if self.over { 1.0 } else { 0.0 }
	}

	/// How far it has turned at `now`, linear in time: 0 face up … 1 back up.
	fn at(self, now: f64) -> f32 {
		let to = self.to();
		let span = f64::from((to - self.from).abs()) * TURN_MS;
		if span <= 0.0 {
			return to;
		}
		#[expect(clippy::cast_possible_truncation, reason = "a fraction")]
		let t = ((now - self.start) / span).clamp(0.0, 1.0) as f32;
		if t >= 1.0 {
			return to;
		}
		self.from + (to - self.from) * t
	}

	/// Turns it over to its back (`over`) or back to its face from where it
	/// is at `now`. Returns whether it has somewhere new to go.
	pub fn set(&mut self, over: bool, now: f64) -> bool {
		if over == self.over {
			return false;
		}
		*self = Self { from: self.at(now), start: now, over };
		true
	}
}

/// Draws card `card` (`.pk-c`) as `turn` has it at `now` ([`draw`]).
/// Returns whether it is still turning.
pub(super) fn show(ui: &mut Document, card: NodeId, turn: Turn, now: f64) -> bool {
	let at = turn.at(now);
	draw(ui, card, TimingFunction::EASE_IN_OUT.evaluate(at));
	at != turn.to()
}

/// Draws card `card` (`.pk-c`) `over` of the way to its back (0 face up … 1
/// back up): turned about its upright axis, a little larger mid-turn, its
/// back showing (`.over`) once past edge-on, and flat at either end. The
/// hand's cards turn over as they fly ([`super::hand`]).
pub(super) fn draw(ui: &mut Document, card: NodeId, over: f32) {
	let turning = over > 0.0 && over < 1.0;
	let mut style = ui.style(card);
	if turning {
		let rise = 1.0 + RISE * (over * std::f32::consts::PI).sin();
		style
			.set(P::Rotate, Transform::rotate_y(180.0 * over))
			.set(P::Scale, Transform::scale(rise));
	} else {
		style.clear(P::Rotate).clear(P::Scale);
	}
	ui.toggle_class(card, "over", over > 0.5);
	ui.toggle_class(card, "turning", turning);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_turn_reverses_from_where_it_is() {
		let mut turn = Turn::default();
		assert!(turn.set(true, 0.0));
		let half = TURN_MS / 2.0;
		assert!((turn.at(half) - 0.5).abs() < 1e-6);
		// Picked away halfway: it turns back from there, taking half a turn.
		assert!(turn.set(false, half));
		assert!((turn.at(half) - 0.5).abs() < 1e-6);
		assert_eq!(turn.at(half + half), 0.0);
		// Asking again for where it is going changes nothing.
		assert!(!turn.set(false, half + half));
	}
}
