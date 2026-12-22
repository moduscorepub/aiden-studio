//! Programmatic smooth scrolls for views that scroll themselves (a code
//! view's offset, a hex view's), on the curve the document's scroll
//! containers follow for [`ScrollBehavior::Smooth`](crate::ScrollBehavior):
//! Chrome's desktop delta-based curve, `sqrt(distance)` 60 Hz frames capped
//! at [`MAX_MS`], eased by [`EASE`].
//!
//! A view [`ScrollGlide::start`]s a glide to the place a jump goes and every
//! frame applies [`ScrollGlide::step`]'s position toward that place as it
//! stands then (rows measured on the way move it), while
//! [`ScrollGlide::active`]; it [`ScrollGlide::clear`]s the glide when the
//! user's own scrolling takes over.

use crate::css::TimingFunction;

/// Chrome's duration unit: durations are counted in 60 Hz frames.
pub const FRAMES_PER_SECOND: f64 = 60.0;
/// Longest glide (ms).
pub const MAX_MS: f64 = 1500.0;
/// Chrome's desktop programmatic-scroll Bézier (Android uses `ease-in-out`).
pub const EASE: TimingFunction = TimingFunction::CubicBezier(0.4, 0.0, 0.0, 1.0);

/// How long a smooth scroll over `distance` (px, either sign) takes (ms).
pub fn duration(distance: f64) -> f64 {
	(distance.abs().sqrt() * 1000.0 / FRAMES_PER_SECOND).min(MAX_MS)
}

/// One axis gliding to a place, in a view's own units (normally CSS px) and
/// document milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScrollGlide {
	/// The glide under way.
	run: Option<Run>,
}

/// A glide under way.
#[derive(Clone, Copy, Debug)]
struct Run {
	/// Where it started.
	from:  f64,
	/// Document time it started (ms).
	start: f64,
	/// How long it takes (ms), from the distance it started with.
	ms:    f64,
}

impl ScrollGlide {
	/// Glides from `from` toward `to` from document time `now`, replacing a
	/// glide under way; nothing when they are the same place.
	pub fn start(&mut self, from: f64, to: f64, now: f64) {
		self.run = (from != to).then(|| Run { from, start: now, ms: duration(to - from) });
	}

	/// Where the view stands at `now` on its way to `to`, the place as it
	/// stands now (`None` without a glide); the last step lands on `to` and
	/// ends the glide.
	pub fn step(&mut self, now: f64, to: f64) -> Option<f64> {
		let run = self.run?;
		let t = if run.ms > 0.0 {
			(now - run.start) / run.ms
		} else {
			1.0
		};
		if t >= 1.0 {
			self.run = None;
			return Some(to);
		}
		#[expect(clippy::cast_possible_truncation, reason = "a progress in 0..1")]
		let p = f64::from(EASE.evaluate(t.max(0.0) as f32));
		Some((to - run.from).mul_add(p, run.from))
	}

	/// Whether a glide is under way (another frame is needed).
	pub const fn active(&self) -> bool {
		self.run.is_some()
	}

	/// The document time the glide under way lands (ms).
	pub fn end(&self) -> Option<f64> {
		self.run.map(|r| r.start + r.ms)
	}

	/// Stops the glide where it is.
	pub const fn clear(&mut self) {
		self.run = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_glide_eases_from_its_start_and_lands_on_its_place_as_it_moves() {
		let mut glide = ScrollGlide::default();
		glide.start(100.0, 1000.0, 50.0);
		// 900 px: 30 frames at 60 Hz.
		assert_eq!(glide.end(), Some(550.0));
		assert_eq!(glide.step(50.0, 1000.0), Some(100.0));
		let mid = glide.step(300.0, 1000.0).expect("under way");
		assert!(mid > 550.0 && mid < 1000.0, "{mid}: past halfway at half time");
		// The place moved on the way (rows above it measured): it lands there.
		assert_eq!(glide.step(550.0, 1040.0), Some(1040.0));
		assert!(!glide.active());
		assert_eq!(glide.step(560.0, 1040.0), None);
	}

	#[test]
	fn long_glides_are_capped_and_a_glide_in_place_is_none() {
		assert_eq!(duration(-1_000_000.0), MAX_MS);
		let mut glide = ScrollGlide::default();
		glide.start(40.0, 40.0, 0.0);
		assert!(!glide.active());
	}
}
