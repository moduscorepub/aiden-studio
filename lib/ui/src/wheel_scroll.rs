//! Frame-rate-independent gliding of discrete wheel travel. Trackpads already
//! supply pixel deltas and momentum, so they bypass this accumulator.
//!
//! A critically damped spring pulls the view toward the wheel's target. Each
//! step only moves the target, so the speed stays continuous while steps
//! keep coming: a wheel turned at a steady rate scrolls at a steady speed
//! instead of lurching at every notch and coasting between them, as easing
//! each step out from scratch does. A step from rest launches at
//! [`LAUNCH`] of the speed that would close the gap exponentially.

/// The spring's time constant (ms): its natural frequency is `1 / TAU_MS`.
const TAU_MS: f64 = 25.0;
/// Share of the exponential closing speed (`gap / TAU_MS`) a glide from rest
/// starts at: 1 jumps to full speed, 0 eases in from a standstill; from 0.5
/// up the speed only falls.
const LAUNCH: f64 = 0.5;
/// Travel (px) left at which a glide ends on its target.
const DONE_PX: f64 = 0.25;

/// A critically damped accumulator for one axis of discrete mouse-wheel
/// travel, shared by DOM scroll containers and app-owned views.
///
/// Positions and deltas use the same units (normally CSS px), and timestamps
/// are milliseconds. Feed nonprecise wheel steps with [`Self::push`], apply
/// the travel returned by [`Self::step`] each frame, and keep requesting
/// frames while [`Self::active`]. Precise trackpad/touch deltas stay direct
/// and should [`Self::clear`] this motion. Passing `false` to `step` applies
/// all pending travel immediately for reduced motion or disabled smoothing.
#[derive(Debug, Default)]
pub struct WheelScroll {
	left:  f64,
	/// px/ms, toward the target.
	speed: f64,
	at:    f64,
}

impl WheelScroll {
	/// Adds a wheel step, discarding old travel on reversal and at the edges.
	/// A step joining a glide keeps its speed; one from rest or reversing it
	/// launches at [`LAUNCH`]. `position` is the current offset and `end` its
	/// nonnegative maximum, in the same units as `delta`.
	pub fn push(&mut self, delta: f64, now: f64, position: f64, end: f64) {
		let fresh = !self.active() || self.left.signum() != delta.signum();
		if fresh {
			self.left = 0.0;
			self.at = now;
		}
		self.left = (position + self.left + delta).clamp(0.0, end) - position;
		if fresh {
			self.speed = LAUNCH * self.left / TAU_MS;
		}
	}

	/// Takes this frame's share, or all remaining travel when `animate` is
	/// false. The glide never passes its target: it ends there instead.
	pub fn step(&mut self, now: f64, animate: bool) -> f64 {
		let t = (now - self.at).max(0.0);
		self.at = now;
		if !animate {
			let rest = self.left;
			self.clear();
			return rest;
		}
		// Critically damped: gap(t) = (g₀ − c·t)·e^(−t/τ) with c = v₀ − g₀/τ,
		// speed(t) = (v₀ − c·t/τ)·e^(−t/τ).
		let decay = (-t / TAU_MS).exp();
		let c = self.speed - self.left / TAU_MS;
		let gap = c.mul_add(-t, self.left) * decay;
		if gap.abs() < DONE_PX || gap.signum() != self.left.signum() {
			let rest = self.left;
			self.clear();
			return rest;
		}
		self.speed = (c * t).mul_add(-1.0 / TAU_MS, self.speed) * decay;
		let delta = self.left - gap;
		self.left = gap;
		delta
	}

	/// Whether another frame is needed.
	pub fn active(&self) -> bool {
		self.left != 0.0
	}

	/// Drops pending travel when another interaction takes over.
	pub const fn clear(&mut self) {
		self.left = 0.0;
		self.speed = 0.0;
	}

	/// The intended position, clamped to the current content.
	pub fn target(&self, position: f64, end: f64) -> f64 {
		(position + self.left).clamp(0.0, end)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 120 Hz.
	const FRAME: f64 = 1000.0 / 120.0;

	#[test]
	fn wheel_travel_accumulates_reverses_and_clamps_without_edge_debt() {
		let mut scroll = WheelScroll::default();
		scroll.push(-60.0, 0.0, 100.0, 200.0);
		scroll.push(-60.0, 0.0, 100.0, 200.0);
		assert_eq!(scroll.target(100.0, 200.0), 0.0);
		scroll.push(10.0, 0.0, 100.0, 200.0);
		assert_eq!(scroll.step(0.0, false), 10.0);
		assert!(!scroll.active());
		scroll.push(100.0, 1.0, 195.0, 200.0);
		assert_eq!(scroll.step(1.0, false), 5.0);
		scroll.push(-1.0, 2.0, 200.0, 200.0);
		assert_eq!(scroll.step(2.0, false), -1.0);
	}

	#[test]
	fn easing_is_cadence_independent_and_stops_at_the_requested_distance() {
		let mut fast = WheelScroll::default();
		let mut slow = WheelScroll::default();
		fast.push(-120.0, 0.0, 500.0, 1000.0);
		slow.push(-120.0, 0.0, 500.0, 1000.0);
		let half = fast.step(8.0, true);
		assert!(half < 0.0 && half > -120.0);
		let fast_step = half + fast.step(16.0, true);
		assert!((fast_step - slow.step(16.0, true)).abs() < 1e-9);
		let mut total = fast_step;
		for now in (32..=400).step_by(16) {
			total += fast.step(f64::from(now), true);
		}
		assert!((total + 120.0).abs() < 1e-9);
		assert!(!fast.active());
	}

	#[test]
	fn a_wheel_turned_at_a_steady_rate_scrolls_at_a_steady_speed() {
		// 40 px notches 15 times a second: 5 px per 120 Hz frame on average.
		// Easing each notch out on its own swings between ~10 and ~2 px.
		let notch = 1000.0 / 15.0;
		let mut scroll = WheelScroll::default();
		let mut steps = Vec::new();
		let mut pushed = 0;
		for frame in 1..=180 {
			let now = f64::from(frame) * FRAME;
			while pushed < 15 && f64::from(pushed) * notch < now - FRAME {
				scroll.push(40.0, f64::from(pushed) * notch, 0.0, 1e6);
				pushed += 1;
			}
			steps.push(scroll.step(now, true));
		}
		// Past the spin-up, before the last notch.
		let steady = &steps[30..110];
		let (lo, hi) = steady
			.iter()
			.fold((f64::MAX, f64::MIN), |(lo, hi), &s| (lo.min(s), hi.max(s)));
		assert!(lo > 2.4 && hi < 7.0, "steps between {lo:.1} and {hi:.1} px");
		let total: f64 = steps.iter().sum();
		assert!((total - 40.0 * 15.0).abs() < 1e-9, "moved {total}");
	}

	#[test]
	fn a_glide_never_passes_its_target() {
		// Spinning toward the end, the clamp leaves a short gap at speed.
		let mut scroll = WheelScroll::default();
		scroll.push(400.0, 0.0, 0.0, 1e6);
		let mut position = scroll.step(10.0, true);
		scroll.push(400.0, 10.0, position, position + 30.0);
		let target = scroll.target(position, position + 30.0);
		let mut now = 10.0;
		while scroll.active() {
			now += FRAME;
			position += scroll.step(now, true);
			assert!(position <= target + 1e-9, "{position} past {target}");
		}
		assert!((position - target).abs() < 1e-9);
	}
}
