//! Caret timing shared by painting and frame scheduling.

use crate::{
	Document, NodeId,
	css::{Property, Value},
};

/// How long a caret blinks after the last input, focus or caret move (ms): then
/// it holds solid and wakes nothing until the next one (GTK's
/// `gtk-cursor-blink-timeout` default).
///
/// Every caret shares it: text fields',
/// the code and Markdown editors', terminal cursors and the carets of a
/// terminal's content.
pub const CARET_BLINK_TIMEOUT_MS: f64 = 10_000.0;

/// A text caret's on/off cycle in milliseconds; fades need frames only during
/// their ramps, and nothing past [`CARET_BLINK_TIMEOUT_MS`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretAnimation {
	/// Visible interval, including the fade-out at its end.
	pub on_ms:   f64,
	/// Hidden interval, including the fade-in at its end; zero keeps the caret
	/// solid.
	pub off_ms:  f64,
	/// Each fade's duration, limited to the shorter interval.
	pub fade_ms: f64,
}

impl Default for CaretAnimation {
	fn default() -> Self {
		Self { on_ms: 500.0, off_ms: 500.0, fade_ms: 0.0 }
	}
}

impl CaretAnimation {
	/// A house breathing preset inspired by the Siri recording, not a
	/// platform-wide default.
	pub const BREATHING: Self = Self { on_ms: 680.0, off_ms: 320.0, fade_ms: 70.0 };
	/// A continuously visible caret without periodic wakeups.
	pub const STEADY: Self = Self { on_ms: 500.0, off_ms: 0.0, fade_ms: 0.0 };

	fn normalized(self) -> Self {
		let on_ms = if self.on_ms.is_finite() {
			self.on_ms.max(1.0)
		} else {
			500.0
		};
		let off_ms = if self.off_ms.is_finite() {
			self.off_ms.max(0.0)
		} else {
			500.0
		};
		let fade_ms = if self.fade_ms.is_finite() {
			self.fade_ms.clamp(0.0, on_ms.min(off_ms))
		} else {
			0.0
		};
		if (on_ms + off_ms).is_finite() {
			Self { on_ms, off_ms, fade_ms }
		} else {
			Self::default()
		}
	}

	fn sample(self, elapsed: f64) -> Sample {
		if self.off_ms == 0.0 {
			return Sample { opacity: 1.0, next: None, fading: false };
		}
		let period = self.on_ms + self.off_ms;
		let phase = elapsed.rem_euclid(period);
		let cycle = elapsed - phase;
		let fade_out = self.on_ms - self.fade_ms;
		// Idle past the timeout, no cycle starts hiding the caret: it holds
		// solid.
		if cycle + fade_out >= CARET_BLINK_TIMEOUT_MS {
			return Sample { opacity: 1.0, next: None, fading: false };
		}
		let fade_in = period - self.fade_ms;
		if phase < fade_out {
			Sample { opacity: 1.0, next: Some(cycle + fade_out), fading: false }
		} else if phase < self.on_ms && self.fade_ms > 0.0 {
			Sample {
				opacity: ((self.on_ms - phase) / self.fade_ms) as f32,
				next:    Some(cycle + self.on_ms),
				fading:  true,
			}
		} else if phase < fade_in {
			Sample { opacity: 0.0, next: Some(cycle + fade_in), fading: false }
		} else if self.fade_ms > 0.0 {
			Sample {
				opacity: ((phase - fade_in) / self.fade_ms) as f32,
				next:    Some(cycle + period),
				fading:  true,
			}
		} else {
			Sample { opacity: 0.0, next: Some(cycle + period), fading: false }
		}
	}
}

struct Sample {
	opacity: f32,
	next:    Option<f64>,
	fading:  bool,
}

impl Document {
	/// Sets caret timing and restarts the focused field at full opacity; reduced
	/// motion stays solid.
	pub fn set_caret_animation(&mut self, animation: CaretAnimation) {
		let animation = animation.normalized();
		if self.input.caret_animation == animation {
			return;
		}
		self.input.caret_animation = animation;
		if let Some(node) = super::focus::focused_field(self) {
			self.node_mut(node).input.field_mut().caret_epoch = self.now;
			self.mark_repaint(node);
		}
	}
}

fn visible(doc: &Document, node: NodeId) -> bool {
	let input = &doc.input;
	let n = doc.node(node);
	let field = n.input.field();
	input.focused == Some(node)
		&& !input.window_blurred
		&& !input.caret_hidden
		// The host's text interaction draws the caret of a field it edits.
		&& !doc.host_interacts(node)
		&& (field.caret == field.anchor || field.preedit.is_some())
		&& super::caret_color(&n.style.computed).0[3] > 0.0
}

fn sample(doc: &Document, node: NodeId) -> Sample {
	if !visible(doc, node) {
		return Sample { opacity: 0.0, next: None, fading: false };
	}
	let animation = if doc.reduced_motion {
		CaretAnimation::STEADY
	} else if let Value::CaretAnimation(Some([on, off, fade])) = doc
		.node(node)
		.style
		.computed
		.get(Property::AidenCaretAnimation)
	{
		CaretAnimation {
			on_ms:   f64::from(*on) * 1000.0,
			off_ms:  f64::from(*off) * 1000.0,
			fade_ms: f64::from(*fade) * 1000.0,
		}
		.normalized()
	} else {
		doc.input.caret_animation
	};
	animation.sample((doc.now - doc.node(node).input.field().caret_epoch).max(0.0))
}

/// Whether newly resolved CSS caret timing needs frames between timer
/// boundaries.
pub fn caret_fading(doc: &Document) -> bool {
	super::focus::focused_field(doc).is_some_and(|node| sample(doc, node).fading)
}

/// How field `node`'s caret paints now: its opacity, and whether that
/// changes with time (a blink or fade under way, before the idle timeout);
/// `None` when it shows nothing at all (unfocused, the window blurred, hidden,
/// a selection, a transparent `caret-color`).
pub fn caret_paint(doc: &Document, node: NodeId) -> Option<(f32, bool)> {
	visible(doc, node).then(|| {
		let s = sample(doc, node);
		(s.opacity, s.next.is_some())
	})
}

/// The focused field's caret opacity, including visibility and reduced-motion
/// preferences.
pub fn caret_opacity(doc: &Document, node: NodeId) -> f32 {
	sample(doc, node).opacity
}

/// The next plateau/ramp boundary; static, hidden, unfocused and idle (past
/// [`CARET_BLINK_TIMEOUT_MS`]) carets, and those of a document out of sight,
/// schedule no wakeup.
pub fn caret_due(doc: &Document) -> Option<f64> {
	if doc.occluded {
		return None;
	}
	let node = super::focus::focused_field(doc)?;
	sample(doc, node)
		.next
		.map(|next| doc.node(node).input.field().caret_epoch + next)
}

/// Brings a changed caret opacity to the screen and requests refresh-rate
/// frames only inside a fade. A caret painted through its value slot takes
/// the new opacity with the next slot push; any other repaints.
pub(super) fn tick(doc: &mut Document, node: NodeId) -> bool {
	let value = sample(doc, node);
	if value.opacity != doc.input.caret_alpha {
		doc.input.caret_alpha = value.opacity;
		if doc.paint.caret_slotted(node) {
			doc.anim.value_slots.dirty = true;
		} else {
			doc.mark_repaint(node);
		}
	}
	value.fading
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_blink_holds_solid_once_idle_past_the_timeout() {
		for animation in [CaretAnimation::default(), CaretAnimation::BREATHING] {
			let last = animation.sample(CARET_BLINK_TIMEOUT_MS - 50.0);
			assert_eq!(last.next, Some(CARET_BLINK_TIMEOUT_MS), "the cycle under way runs out");
			for time in [CARET_BLINK_TIMEOUT_MS, CARET_BLINK_TIMEOUT_MS + 650.0, 3_600_000.0] {
				let s = animation.sample(time);
				assert_eq!((s.opacity, s.next, s.fading), (1.0, None, false), "at {time}");
			}
		}
	}

	#[test]
	fn breathing_has_continuous_edges_and_sleeps_on_plateaus() {
		let animation = CaretAnimation::BREATHING;
		for (time, opacity, fading) in [
			(0.0, 1.0, false),
			(609.0, 1.0, false),
			(610.0, 1.0, true),
			(645.0, 0.5, true),
			(680.0, 0.0, false),
			(929.0, 0.0, false),
			(930.0, 0.0, true),
			(965.0, 0.5, true),
			(1000.0, 1.0, false),
		] {
			let sample = animation.sample(time);
			assert!((sample.opacity - opacity).abs() < 1e-6, "at {time}");
			assert_eq!(sample.fading, fading, "at {time}");
			assert!(sample.next.unwrap() > time);
		}
	}

	#[test]
	fn invalid_timings_cannot_create_nonfinite_opacity_or_an_immediate_wake_loop() {
		for animation in [
			CaretAnimation { on_ms: -1.0, off_ms: 0.0, fade_ms: 10.0 },
			CaretAnimation { on_ms: f64::NAN, off_ms: f64::INFINITY, fade_ms: -1.0 },
			CaretAnimation { on_ms: 20.0, off_ms: 10.0, fade_ms: 90.0 },
		] {
			let animation = animation.normalized();
			for time in [0.0, 10.0, 20.0, 500.0, 1000.0] {
				let sample = animation.sample(time);
				assert!((0.0..=1.0).contains(&sample.opacity));
				assert!(
					sample
						.next
						.is_none_or(|next| next.is_finite() && next > time)
				);
			}
		}
	}
}
