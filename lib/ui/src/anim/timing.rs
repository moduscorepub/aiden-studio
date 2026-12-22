//! The Web Animations 1 timing model: phases, active time, iteration progress,
//! playback direction and the effect-level easing.

use crate::css::TimingFunction;

/// Converts a computed time in seconds (`f32`) to ms, rounded to whole µs so
/// `.3s` is exactly 300 ms rather than the widened `300.0000119…`.
pub fn secs_to_ms(secs: f32) -> f64 {
	(f64::from(secs) * 1e6).round() / 1e3
}

/// Whether an effect applies outside its active interval (`fill` /
/// `animation-fill-mode`).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fill {
	/// Applies only while active.
	#[default]
	None,
	/// Keeps the final value after the active interval.
	Forwards,
	/// Shows the initial value during the start delay.
	Backwards,
	/// Both [`Fill::Forwards`] and [`Fill::Backwards`].
	Both,
}

impl Fill {
	/// Fills during the start delay.
	pub const fn backwards(self) -> bool {
		matches!(self, Self::Backwards | Self::Both)
	}

	/// Fills after the active interval.
	pub const fn forwards(self) -> bool {
		matches!(self, Self::Forwards | Self::Both)
	}
}

/// Playback direction per iteration (`direction` / `animation-direction`).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
	/// Every iteration plays forwards.
	#[default]
	Normal,
	/// Every iteration plays backwards.
	Reverse,
	/// Even iterations forwards, odd ones backwards.
	Alternate,
	/// Even iterations backwards, odd ones forwards.
	AlternateReverse,
}

/// Effect timing in ms (WAAPI `EffectTiming`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
	/// Iteration duration in ms.
	pub duration:   f64,
	/// Start delay in ms (negative starts part-way through).
	pub delay:      f64,
	/// Easing over each whole iteration (keyframe easings apply per segment).
	pub easing:     TimingFunction,
	/// Fill mode.
	pub fill:       Fill,
	/// Iteration count (`f64::INFINITY` for `infinite`).
	pub iterations: f64,
	/// Playback direction.
	pub direction:  Direction,
}

impl Default for Timing {
	fn default() -> Self {
		Self {
			duration:   0.0,
			delay:      0.0,
			easing:     TimingFunction::Linear,
			fill:       Fill::None,
			iterations: 1.0,
			direction:  Direction::Normal,
		}
	}
}

impl Timing {
	/// Duration × iterations (0 for zero durations or counts, infinite for
	/// `infinite` iterations).
	pub fn active_duration(&self) -> f64 {
		if self.duration <= 0.0 || self.iterations <= 0.0 || self.duration.is_nan() {
			0.0
		} else {
			self.duration * self.iterations
		}
	}

	/// Local time at which the effect ends: delay plus active duration, never
	/// negative.
	pub fn end_time(&self) -> f64 {
		(self.delay + self.active_duration()).max(0.0)
	}

	/// The eased iteration progress at `local` time, or `None` when the effect
	/// does not apply (before or after its active interval without fill).
	/// Output may leave `0..=1` for overshooting easings.
	pub fn progress(&self, local: f64) -> Option<f64> {
		let active = self.active_duration();
		let end = self.end_time();
		let before_boundary = self.delay.min(end).max(0.0);
		let after_boundary = (self.delay + active).min(end).max(0.0);
		let before = local < before_boundary;
		let after = !before && local >= after_boundary;
		let active_time = if before {
			if !self.fill.backwards() {
				return None;
			}
			(local - self.delay).max(0.0)
		} else if after {
			if !self.fill.forwards() {
				return None;
			}
			(local - self.delay).min(active).max(0.0)
		} else {
			local - self.delay
		};

		let iterations = self.iterations.max(0.0);
		let overall = if self.duration <= 0.0 {
			if before { 0.0 } else { iterations }
		} else {
			active_time / self.duration
		};
		let mut simple = if overall.is_finite() {
			overall.rem_euclid(1.0)
		} else {
			0.0
		};
		if simple == 0.0 && !before && active_time == active && iterations != 0.0 {
			simple = 1.0;
		}
		let iteration = if after && iterations.is_infinite() {
			f64::INFINITY
		} else if simple == 1.0 {
			overall.floor() - 1.0
		} else {
			overall.floor()
		};
		let odd = iteration.is_finite() && iteration.rem_euclid(2.0) == 1.0;
		let forwards = match self.direction {
			Direction::Normal => true,
			Direction::Reverse => false,
			Direction::Alternate => !odd,
			Direction::AlternateReverse => odd,
		};
		let directed = if forwards { simple } else { 1.0 - simple };
		Some(f64::from(
			self
				.easing
				.evaluate_in(directed as f32, (self.duration / 1000.0) as f32),
		))
	}
}
