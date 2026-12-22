//! Kinetic scrolling of trackpad scrolls whose platform supplies no
//! momentum ([`HostCaps::kinetic_wheel`](crate::HostCaps::kinetic_wheel)):
//! Wayland ends a two-finger scroll
//! with `axis_stop` when the fingers lift and leaves the coast to the
//! client, where AppKit goes on with momentum-phase events.
//!
//! The travel of a phased precise scroll is sampled while the fingers move;
//! a lift faster than [`InputTuning::fling_min`] coasts on at the lift
//! velocity, decaying by [`InputTuning::fling_decay`] per ms (as touch momentum
//! does) until slower than [`InputTuning::fling_stop`]. Each frame's travel
//! goes through the Wheel path as a
//! momentum `Began`, `Changed`… `Ended`, exactly like the platform's
//! momentum: Wheel handlers (terminal grids, code views) see it, the gesture
//! stays latched to its box, scroll-snap settles once it ends and a claimed
//! navigation swipe swallows it. Any wheel input or press stops it
//! (`Canceled`).

use super::{
	HitTest, Modifiers, ScrollPhase, momentum,
	scroll::{self, Wheel},
};
use crate::{Document, InputTuning, gfx::Vec2};

/// Kinetic scrolling state of the document.
#[derive(Clone, Debug, Default)]
pub(super) struct Kinetic {
	/// The trackpad scroll whose fingers are down.
	gesture: Option<Gesture>,
	/// The coast after the last one.
	fling:   Option<Fling>,
}

/// A trackpad scroll in progress.
#[derive(Clone, Debug, Default)]
struct Gesture {
	/// Scroll delta summed since it began (CSS px).
	travel:  Vec2,
	/// Recent `travel` with its times.
	samples: momentum::Tracker,
}

impl Gesture {
	/// Adds a step of `delta` at time `now`.
	fn step(&mut self, now: f64, delta: Vec2) {
		self.travel += delta;
		self.samples.sample(now, self.travel);
	}
}

/// A coast after the fingers lifted.
#[derive(Clone, Copy, Debug)]
struct Fling {
	/// Velocity per axis, CSS px per ms (scroll-delta convention); zero once
	/// it is slower than [`InputTuning::fling_stop`] and only its `Ended` is
	/// left.
	velocity: Vec2,
	/// Time of the last step (ms).
	last:     f64,
	/// Whether its momentum `Began` went out.
	began:    bool,
	/// Where the fingers lifted (viewport CSS px), for when the pointer has
	/// left since.
	pos:      Vec2,
	/// Modifier keys at the lift.
	mods:     Modifiers,
}

impl Fling {
	/// A coast at `velocity` from time `now`, or `None` when it is slower
	/// than `tuning`'s [`InputTuning::fling_min`].
	fn new(
		tuning: &InputTuning,
		velocity: Vec2,
		now: f64,
		pos: Vec2,
		mods: Modifiers,
	) -> Option<Self> {
		(velocity.length() >= tuning.fling_min).then_some(Self {
			velocity,
			last: now,
			began: false,
			pos,
			mods,
		})
	}

	/// Advances to time `now`, decaying as `tuning` says: the travel since
	/// the last step and its momentum phase, or `None` when no time passed.
	/// After `Ended` the coast is over.
	fn step(&mut self, tuning: &InputTuning, now: f64) -> Option<(Vec2, ScrollPhase)> {
		if self.velocity == Vec2::ZERO {
			return Some((Vec2::ZERO, ScrollPhase::Ended));
		}
		#[expect(clippy::cast_possible_truncation, reason = "frame intervals")]
		let dt = (now - self.last).max(0.0) as f32;
		if dt == 0.0 {
			return None;
		}
		self.last = now;
		let decay = tuning.fling_decay.powf(dt);
		// Distance covered by the exponentially decaying velocity over `dt`.
		let travel = self
			.velocity
			.map(|v| v * (decay - 1.0) / tuning.fling_decay.ln());
		self.velocity = self.velocity.map(|v| v * decay);
		if self.velocity.length() < tuning.fling_stop {
			self.velocity = Vec2::ZERO;
		}
		let phase = if self.began {
			ScrollPhase::Changed
		} else {
			ScrollPhase::Began
		};
		self.began = true;
		Some((travel, phase))
	}
}

/// Follows the trackpad scroll `wheel` the document just handled: samples
/// its travel while the fingers move and starts the coast when they lift
/// fast enough. Platform momentum and wheels without phases are left alone.
pub(super) fn track(doc: &mut Document, wheel: &Wheel) {
	if !doc.host.caps.kinetic_wheel || !wheel.precise || wheel.momentum != ScrollPhase::None {
		doc.input.kinetic.gesture = None;
		return;
	}
	let now = doc.input.time.unwrap_or(doc.now);
	let tuning = &doc.host.tuning;
	let kinetic = &mut doc.input.kinetic;
	match wheel.phase {
		ScrollPhase::Began => {
			let mut gesture = Gesture::default();
			gesture.step(now, wheel.delta);
			kinetic.gesture = Some(gesture);
		},
		ScrollPhase::Changed => {
			if let Some(gesture) = &mut kinetic.gesture {
				gesture.step(now, wheel.delta);
			}
		},
		ScrollPhase::Ended => {
			if let Some(mut gesture) = kinetic.gesture.take() {
				gesture.step(now, wheel.delta);
				let velocity = gesture.samples.velocity();
				kinetic.fling = Fling::new(tuning, velocity, now, wheel.pos, wheel.mods);
			}
		},
		ScrollPhase::None | ScrollPhase::Canceled => kinetic.gesture = None,
	}
}

/// Whether a coast runs (it asks for frames).
pub(super) const fn running(doc: &Document) -> bool {
	doc.input.kinetic.fling.is_some()
}

/// Stops the coast before new wheel input or a press, sending its
/// momentum `Canceled` when it began. Returns whether a handler ran.
pub(super) fn stop(doc: &mut Document, hit_test: HitTest<'_>) -> bool {
	match doc.input.kinetic.fling.take() {
		Some(fling) if fling.began => emit(doc, hit_test, &fling, Vec2::ZERO, ScrollPhase::Canceled),
		_ => false,
	}
}

/// Steps the coast to the document time, sending its travel as momentum.
/// Returns whether a handler ran.
pub(super) fn run(doc: &mut Document, hit_test: HitTest<'_>) -> bool {
	let now = doc.now;
	let Some(fling) = &mut doc.input.kinetic.fling else {
		return false;
	};
	let Some((travel, momentum)) = fling.step(&doc.host.tuning, now) else {
		return false;
	};
	let fling = *fling;
	if momentum == ScrollPhase::Ended {
		doc.input.kinetic.fling = None;
	}
	emit(doc, hit_test, &fling, travel, momentum)
}

/// Sends one momentum step of `fling` through the Wheel path, at the
/// pointer (where the fingers lifted once it left the window).
fn emit(
	doc: &mut Document,
	hit_test: HitTest<'_>,
	fling: &Fling,
	delta: Vec2,
	momentum: ScrollPhase,
) -> bool {
	// Hit testing reads laid-out spans (see `handle`).
	doc.flush();
	let pos = doc.input.pointer.unwrap_or(fling.pos);
	let wheel =
		Wheel { pos, delta, precise: true, phase: ScrollPhase::None, momentum, mods: fling.mods };
	scroll::wheel(doc, |doc| hit_test(doc, pos[0], pos[1]), wheel)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The steps of `fling` over 16 ms frames until it ends, and the time
	/// its `Ended` came after the first step (ms).
	fn coast(mut fling: Fling) -> (Vec<(Vec2, ScrollPhase)>, f64) {
		let mut steps = Vec::new();
		let start = fling.last + 16.0;
		let mut t = start;
		loop {
			let step = fling.step(&InputTuning::default(), t).expect("time passed");
			steps.push(step);
			if step.1 == ScrollPhase::Ended {
				return (steps, t - start);
			}
			t += 16.0;
			assert!(t < 10_000.0, "never ends");
		}
	}

	/// A gesture sampled every 8 ms with `deltas`, released at the last.
	fn released(deltas: &[f32]) -> Vec2 {
		let mut gesture = Gesture::default();
		for (t, &dy) in (0..).map(|i| f64::from(i) * 8.0).zip(deltas) {
			gesture.step(t, Vec2::new(0.0, dy));
		}
		gesture.samples.velocity()
	}

	#[test]
	fn release_velocity_is_the_recent_travel_rate() {
		let v = released(&[4.0, 4.0, 4.0, 4.0, 4.0, 0.0]);
		assert!((v[1] - 0.4).abs() < 1e-4, "{v:?}");
		assert_eq!(v[0], 0.0);
		assert_eq!(released(&[6.0]), Vec2::ZERO, "one sample has no rate");
		// Fingers that rested before lifting have no velocity left.
		let mut gesture = Gesture::default();
		for i in 0..5 {
			gesture.step(f64::from(i) * 8.0, Vec2::new(0.0, 6.0));
		}
		gesture.step(200.0, Vec2::ZERO);
		assert_eq!(gesture.samples.velocity(), Vec2::ZERO);
	}

	#[test]
	fn a_slow_lift_does_not_coast() {
		let t = InputTuning::default();
		let min = t.fling_min;
		assert!(
			Fling::new(&t, Vec2::new(0.0, min * 0.9), 0.0, Vec2::ZERO, Modifiers::default()).is_none()
		);
		assert!(Fling::new(&t, Vec2::new(min, 0.0), 0.0, Vec2::ZERO, Modifiers::default()).is_some());
	}

	#[test]
	fn a_coast_decays_through_momentum_phases_to_the_closed_form_distance() {
		let v = 2.0;
		let t = InputTuning::default();
		let fling =
			Fling::new(&t, Vec2::new(0.0, v), 100.0, Vec2::ZERO, Modifiers::default()).unwrap();
		let (steps, ms) = coast(fling);
		let phases: Vec<_> = steps.iter().map(|s| s.1).collect();
		assert_eq!(phases[0], ScrollPhase::Began);
		assert!(
			phases[1..phases.len() - 1]
				.iter()
				.all(|&p| p == ScrollPhase::Changed)
		);
		assert_eq!(steps.last().unwrap(), &(Vec2::ZERO, ScrollPhase::Ended));
		let dys: Vec<f32> = steps.iter().map(|s| s.0[1]).collect();
		assert!((dys[0] - 31.5).abs() < 0.1, "moves at the lift velocity at once: {}", dys[0]);
		assert!(dys.is_sorted_by(|a, b| a > b), "decays: {dys:?}");
		// Coasting to the stop speed covers (v − stop) / −ln decay.
		let total: f32 = dys.iter().sum();
		let expected = (v - t.fling_stop) / -t.fling_decay.ln();
		assert!((total - expected).abs() < expected * 0.02, "{total} vs {expected}");
		assert!((2_000.0..2_600.0).contains(&ms), "lasts like a fling: {ms} ms");
		assert!(steps.iter().all(|s| s.0[0] == 0.0), "stays on its axis");
	}

	#[test]
	fn a_coast_waits_for_time_to_pass() {
		let t = InputTuning::default();
		let mut fling =
			Fling::new(&t, Vec2::new(0.0, 1.0), 50.0, Vec2::ZERO, Modifiers::default()).unwrap();
		assert_eq!(fling.step(&t, 50.0), None);
		assert_eq!(fling.step(&t, 40.0), None, "an earlier frame does not run it back");
		assert_eq!(fling.step(&t, 66.0).map(|s| s.1), Some(ScrollPhase::Began));
	}
}
