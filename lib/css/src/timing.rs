//! Easing functions: `linear`, `cubic-bezier()` (and the named eases) and
//! `steps()`.
//!
//! The cubic Bézier solver is a port of Chromium's `gfx::CubicBezier`
//! (`ui/gfx/geometry/cubic_bezier.cc`): an initial guess from 11 spline
//! samples, up to four Newton–Raphson iterations, then bisection for
//! reliability, all in `f64`. Inputs outside `[0, 1]` extrapolate along the
//! end-point tangents.

/// Where the jumps of a `steps()` easing happen.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepPosition {
	/// `jump-start` / `start`: the first jump happens at the start.
	JumpStart,
	/// `jump-end` / `end`: the last jump happens at the end (default).
	JumpEnd,
	/// `jump-none`: no jump at either end.
	JumpNone,
	/// `jump-both`: jumps at both ends.
	JumpBoth,
}

/// A CSS `<easing-function>`.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimingFunction {
	/// `linear`.
	Linear,
	/// `cubic-bezier(x1, y1, x2, y2)`; `ease`, `ease-in`, `ease-out`,
	/// `ease-in-out` map here.
	CubicBezier(f32, f32, f32, f32),
	/// `steps(n, position)`; `step-start` / `step-end` map here.
	Steps(u32, StepPosition),
	/// Analytic spring, with perceptual duration in seconds and bounce in (-1,
	/// 1).
	Spring {
		/// Positive perceptual duration in seconds.
		duration: f32,
		/// Signed bounce strictly between -1 and 1.
		bounce:   f32,
	},
}

/// Solver tolerance, as in Chromium (`kBezierEpsilon`).
const BEZIER_EPSILON: f64 = 1e-7;
/// Newton iterations before falling back to bisection (`kMaxNewtonIterations`).
const MAX_NEWTON_ITERATIONS: usize = 4;
/// Number of precomputed x samples used for the initial guess.
const SPLINE_SAMPLES: usize = 11;
/// Spacing of the precomputed samples in t.
const SAMPLE_DELTA: f64 = 0.1;

impl TimingFunction {
	/// `ease`.
	pub const EASE: Self = Self::CubicBezier(0.25, 0.1, 0.25, 1.0);
	/// `ease-in`.
	pub const EASE_IN: Self = Self::CubicBezier(0.42, 0.0, 1.0, 1.0);
	/// `ease-in-out`.
	pub const EASE_IN_OUT: Self = Self::CubicBezier(0.42, 0.0, 0.58, 1.0);
	/// `ease-out`.
	pub const EASE_OUT: Self = Self::CubicBezier(0.0, 0.0, 0.58, 1.0);

	/// Maps unit progress to output progress; springs use their own response
	/// interval. Timelines with an independent duration use
	/// [`Self::evaluate_in`].
	#[must_use]
	pub fn evaluate(&self, t: f32) -> f32 {
		match *self {
			Self::Linear => t,
			Self::CubicBezier(x1, y1, x2, y2) => {
				UnitBezier::new(f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2))
					.solve(f64::from(t)) as f32
			},
			Self::Steps(steps, position) => evaluate_steps(steps, position, t),
			Self::Spring { duration, .. } => self.evaluate_in(t, duration),
		}
	}
}

impl TimingFunction {
	/// Samples a timeline lasting `seconds`; a spring's response remains
	/// independent of playback time.
	#[must_use]
	pub fn evaluate_in(&self, t: f32, seconds: f32) -> f32 {
		let Self::Spring { duration, bounce } = *self else {
			return self.evaluate(t);
		};
		if t <= 0.0 {
			return 0.0;
		}
		if t >= 1.0 {
			return 1.0;
		}
		let spring =
			crate::physics::SpringParams::from_duration(f64::from(duration), f64::from(bounce));
		(1.0
			+ spring
				.eval(-1.0, 0.0, f64::from(t) * f64::from(seconds.max(0.0)))
				.0) as f32
	}
}

/// CSS Easing 1 §2.3 step easing (without the before flag).
fn evaluate_steps(steps: u32, position: StepPosition, t: f32) -> f32 {
	let steps = steps.max(1) as f32;
	let mut current = (t * steps).floor();
	if matches!(position, StepPosition::JumpStart | StepPosition::JumpBoth) {
		current += 1.0;
	}
	let jumps = match position {
		StepPosition::JumpStart | StepPosition::JumpEnd => steps,
		StepPosition::JumpNone => (steps - 1.0).max(1.0),
		StepPosition::JumpBoth => steps + 1.0,
	};
	if t >= 0.0 && current < 0.0 {
		current = 0.0;
	}
	if t <= 1.0 && current > jumps {
		current = jumps;
	}
	current / jumps
}

/// Chromium's `gfx::CubicBezier`: polynomial coefficients plus end gradients.
struct UnitBezier {
	/// Cubic coefficient of x(t).
	ax:             f64,
	/// Quadratic coefficient of x(t).
	bx:             f64,
	/// Linear coefficient of x(t).
	cx:             f64,
	/// Cubic coefficient of y(t).
	ay:             f64,
	/// Quadratic coefficient of y(t).
	by:             f64,
	/// Linear coefficient of y(t).
	cy:             f64,
	/// Slope used to extrapolate below x = 0.
	start_gradient: f64,
	/// Slope used to extrapolate above x = 1.
	end_gradient:   f64,
	/// x(t) sampled at t = i / (`SPLINE_SAMPLES` - 1).
	samples:        [f64; SPLINE_SAMPLES],
}

impl UnitBezier {
	/// Builds the solver for control points `(p1x, p1y)` and `(p2x, p2y)`.
	fn new(p1x: f64, p1y: f64, p2x: f64, p2y: f64) -> Self {
		let cx = 3.0 * p1x;
		let bx = 3.0 * (p2x - p1x) - cx;
		let ax = 1.0 - cx - bx;
		let cy = 3.0 * p1y;
		let by = 3.0 * (p2y - p1y) - cy;
		let ay = 1.0 - cy - by;

		let start_gradient = if p1x > 0.0 {
			p1y / p1x
		} else if p1y == 0.0 && p2x > 0.0 {
			p2y / p2x
		} else if p1y == 0.0 && p2y == 0.0 {
			1.0
		} else {
			0.0
		};
		let end_gradient = if p2x < 1.0 {
			(p2y - 1.0) / (p2x - 1.0)
		} else if (p2y - 1.0).abs() < f64::EPSILON && p1x < 1.0 {
			(p1y - 1.0) / (p1x - 1.0)
		} else if (p2y - 1.0).abs() < f64::EPSILON && (p1y - 1.0).abs() < f64::EPSILON {
			1.0
		} else {
			0.0
		};

		let mut bezier = Self {
			ax,
			bx,
			cx,
			ay,
			by,
			cy,
			start_gradient,
			end_gradient,
			samples: [0.0; SPLINE_SAMPLES],
		};
		let mut t = 0.0;
		let mut samples = [0.0; SPLINE_SAMPLES];
		for sample in &mut samples {
			*sample = bezier.sample_x(t);
			t += SAMPLE_DELTA;
		}
		bezier.samples = samples;
		bezier
	}

	/// x(t) by Horner's rule.
	fn sample_x(&self, t: f64) -> f64 {
		((self.ax * t + self.bx) * t + self.cx) * t
	}

	/// y(t) by Horner's rule.
	fn sample_y(&self, t: f64) -> f64 {
		((self.ay * t + self.by) * t + self.cy) * t
	}

	/// dx/dt.
	fn sample_dx(&self, t: f64) -> f64 {
		(3.0 * self.ax * t + 2.0 * self.bx) * t + self.cx
	}

	/// Finds t with x(t) = x for x in [0, 1].
	fn solve_x(&self, x: f64, epsilon: f64) -> f64 {
		let mut t0 = 0.0;
		let mut t1 = 0.0;
		let mut t2 = x;
		let mut upper = 0.0;
		for &[lo, hi] in self.samples.array_windows() {
			upper += SAMPLE_DELTA;
			if x <= hi {
				t1 = upper;
				t0 = t1 - SAMPLE_DELTA;
				let span = hi - lo;
				t2 = if span.abs() > 0.0 {
					t0 + (t1 - t0) * (x - lo) / span
				} else {
					t0
				};
				break;
			}
		}

		let newton_epsilon = (epsilon * 1e1).min(epsilon.max(BEZIER_EPSILON));
		for _ in 0..MAX_NEWTON_ITERATIONS {
			let x2 = self.sample_x(t2) - x;
			if x2.abs() < newton_epsilon {
				return t2;
			}
			let d2 = self.sample_dx(t2);
			if d2.abs() < BEZIER_EPSILON {
				break;
			}
			t2 -= x2 / d2;
		}
		if (self.sample_x(t2) - x).abs() < epsilon {
			return t2;
		}

		// Bisection fallback over the bracketing sample interval (or [0, 1]).
		if t0 >= t1 {
			t0 = 0.0;
			t1 = 1.0;
		}
		t2 = t2.clamp(t0, t1);
		for _ in 0..64 {
			if t0 >= t1 {
				break;
			}
			let x2 = self.sample_x(t2);
			if (x2 - x).abs() < epsilon {
				return t2;
			}
			if x > x2 {
				t0 = t2;
			} else {
				t1 = t2;
			}
			t2 = f64::midpoint(t1, t0);
		}
		t2
	}

	/// Output progress for input progress `x`.
	fn solve(&self, x: f64) -> f64 {
		if x < 0.0 {
			return self.start_gradient * x;
		}
		if x > 1.0 {
			return 1.0 + self.end_gradient * (x - 1.0);
		}
		self.sample_y(self.solve_x(x, BEZIER_EPSILON))
	}
}
