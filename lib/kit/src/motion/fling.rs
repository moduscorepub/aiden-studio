//! Fluid-gesture math for things you throw.
//!
//! From WWDC18 *Designing Fluid Interfaces*: release velocity from a pointer's
//! recent samples ([`VelocityTracker`], a recency-weighted least-squares line),
//! where a throw would coast to ([`project`], `UIScrollView`'s normal
//! deceleration), resistance past an edge ([`rubber_band`]), and the
//! interruptible spring a thrown thing lands on ([`SpringParams`]: analytic
//! position and velocity at any time, sampled into keyframes by
//! [`spring_frames_from`] from a release velocity).
//!
//! Nothing here allocates except [`spring_frames_from`]'s keyframes, so a
//! drag frame (sample, rubber band, write a transform into a reused buffer)
//! is allocation free.

use aiden_math::DVec2;

use super::Keyframe;

/// `UIScrollView`'s normal deceleration rate (per millisecond).
pub const DECELERATION: f64 = 0.998;
/// How many recent samples the tracker keeps: the whole horizon at 120 Hz.
const SAMPLES: usize = 16;
/// Samples older than this before the newest are ignored (ms).
const HORIZON_MS: f64 = 100.0;
/// Samples closer than this to the newest replace it (ms): coalesced
/// events, and events stamped with one frame's time.
const COALESCE_MS: f64 = 0.5;
/// The oldest sample in the horizon counts this much of the newest.
const OLDEST_WEIGHT: f64 = 0.25;
/// A pause this long before release means "place", not "throw" (ms).
const PAUSE_MS: f64 = 40.0;
/// Release speeds are clamped to this (px/s).
pub const MAX_SPEED: f64 = 8000.0;
/// `UIScrollView`'s rubber band constant.
const RUBBER: f64 = 0.55;

/// Where something moving at `v` px/s from `p` px coasts to under
/// [`DECELERATION`]: `p + v/1000 · r/(1 − r)`.
pub fn project(p: f64, v: f64) -> f64 {
	p + v / 1000.0 * DECELERATION / (1.0 - DECELERATION)
}

/// How far something dragged `overshoot` px past an edge shows past it,
/// for a thing `d` px long on that axis: `UIScrollView`'s
/// `(1 − 1/(o·0.55/d + 1))·d`, keeping the sign. Monotonic, never beyond `d`.
pub fn rubber_band(overshoot: f64, d: f64) -> f64 {
	if d <= 0.0 || overshoot == 0.0 {
		return 0.0;
	}
	let o = overshoot.abs();
	(1.0 - 1.0 / (o * RUBBER / d + 1.0)) * d * overshoot.signum()
}

/// One pointer sample: time (ms) and position (px).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sample {
	/// When.
	t: f64,
	/// Where, x.
	x: f64,
	/// Where, y.
	y: f64,
}

/// A pointer's release velocity from its last few samples.
///
/// A fixed ring of [`SAMPLES`] within [`HORIZON_MS`] of the newest, fit per
/// axis by a least-squares line weighted toward the newest. A line, not a
/// curve: a quadratic's slope at the end swings wildly when samples bunch in
/// time (coalesced or frame-stamped events), sending throws the wrong way.
/// Samples within [`COALESCE_MS`] merge. Zero after a pause of
/// [`PAUSE_MS`]; clamped to [`MAX_SPEED`].
#[derive(Clone, Debug, Default)]
pub struct VelocityTracker {
	/// The ring.
	ring: [Sample; SAMPLES],
	/// Samples in it.
	len:  usize,
	/// Where the next goes.
	next: usize,
	/// A velocity carried in (a flight grabbed mid-air), used until enough
	/// samples say otherwise.
	seed: DVec2,
}

impl VelocityTracker {
	/// Forgets every sample and the seed.
	pub fn reset(&mut self) {
		*self = Self::default();
	}

	/// Starts from velocity `v` (px/s): what a grabbed flight was doing.
	pub const fn seed(&mut self, v: DVec2) {
		self.seed = v;
	}

	/// Adds the pointer at (`x`, `y`) px at `t` ms (monotonic). One within
	/// [`COALESCE_MS`] of the newest replaces it.
	pub fn add(&mut self, t: f64, x: f64, y: f64) {
		if let Some(last) = self.newest()
			&& t - last.t < COALESCE_MS
		{
			let at = (self.next + SAMPLES - 1) % SAMPLES;
			self.ring[at] = Sample { t: t.max(last.t), x, y };
			return;
		}
		self.ring[self.next] = Sample { t, x, y };
		self.next = (self.next + 1) % SAMPLES;
		self.len = (self.len + 1).min(SAMPLES);
	}

	/// The newest sample.
	fn newest(&self) -> Option<Sample> {
		(self.len > 0).then(|| self.ring[(self.next + SAMPLES - 1) % SAMPLES])
	}

	/// The velocity (px/s) at release time `now` (ms).
	pub fn velocity(&self, now: f64) -> DVec2 {
		let Some(last) = self.newest() else {
			return self.seed;
		};
		if now - last.t > PAUSE_MS {
			return DVec2::ZERO;
		}
		// Oldest first, within the horizon of the newest.
		let mut pts = [Sample::default(); SAMPLES];
		let mut n = 0;
		for i in 0..self.len {
			let s = self.ring[(self.next + SAMPLES - self.len + i) % SAMPLES];
			if last.t - s.t <= HORIZON_MS {
				pts[n] = Sample { t: s.t - last.t, ..s };
				n += 1;
			}
		}
		if n < 2 {
			return self.seed;
		}
		let v = slope(&pts[..n]) * 1000.0;
		let speed = v.length();
		if speed > MAX_SPEED {
			v * (MAX_SPEED / speed)
		} else {
			v
		}
	}
}

/// The slopes (x, y per ms) of the weighted least-squares lines through
/// `pts` (times ≤ 0 ms, distinct, oldest first): weight 1 at the newest
/// falling linearly to [`OLDEST_WEIGHT`] at the horizon. Centered on the
/// weighted mean time, so it stays well conditioned; monotonic motion
/// always gives a slope of its own sign.
fn slope(pts: &[Sample]) -> DVec2 {
	let weight = |t: f64| 1.0 + (1.0 - OLDEST_WEIGHT) * t / HORIZON_MS;
	let (mut sw, mut st, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
	for p in pts {
		let w = weight(p.t);
		sw += w;
		st += w * p.t;
		sx += w * p.x;
		sy += w * p.y;
	}
	let (mt, mx, my) = (st / sw, sx / sw, sy / sw);
	let (mut stt, mut stx, mut sty) = (0.0, 0.0, 0.0);
	for p in pts {
		let (w, dt) = (weight(p.t), p.t - mt);
		stt += w * dt * dt;
		stx += w * dt * (p.x - mx);
		sty += w * dt * (p.y - my);
	}
	if stt <= f64::EPSILON {
		DVec2::ZERO
	} else {
		DVec2::new(stx / stt, sty / stt)
	}
}

/// The shared CSS/runtime/gesture analytic spring, in one unit-mass convention.
pub use aiden_ui::css::physics::SpringParams;

/// Samples a two-axis spring into linear keyframes at `hz`.
///
/// From offset `x0` (px, relative to its target) with velocity `v0` (px/s),
/// at `hz` (the display rate), until both axes settle; `frame_at` builds each
/// frame from the offset. The last frame is exactly the target (0, 0). Returns
/// the frames and the duration in ms.
pub fn spring_frames_from(
	params: SpringParams,
	x0: DVec2,
	v0: DVec2,
	hz: f64,
	mut frame_at: impl FnMut(DVec2) -> Keyframe,
) -> (Vec<Keyframe>, f64) {
	let t_end = params
		.settle_time(x0.x, v0.x, hz)
		.max(params.settle_time(x0.y, v0.y, hz));
	let dt = 1.0 / hz;
	#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "≤ 2 s of frames")]
	let n = (t_end / dt).ceil().max(1.0) as usize;
	let mut out = Vec::with_capacity(n + 1);
	for i in 0..n {
		#[expect(clippy::cast_precision_loss, reason = "small frame counts")]
		let t = i as f64 * dt;
		let (x, _) = params.eval(x0.x, v0.x, t);
		let (y, _) = params.eval(x0.y, v0.y, t);
		out.push(frame_at(DVec2::new(x, y)));
	}
	out.push(frame_at(DVec2::ZERO));
	#[expect(clippy::cast_precision_loss, reason = "small frame counts")]
	let ms = (n as f64 * dt * 1000.0).max(1000.0 / hz);
	(out, ms)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::motion::Spring;

	#[test]
	fn projection_matches_the_deceleration_closed_form() {
		let r = DECELERATION;
		assert!((project(100.0, 1000.0) - (100.0 + r / (1.0 - r))).abs() < 1e-9);
		assert!((project(0.0, -2000.0) + 998.0).abs() < 1e-6);
		assert_eq!(project(40.0, 0.0), 40.0);
	}

	#[test]
	fn rubber_band_is_monotonic_signed_and_bounded_by_the_length() {
		let d = 260.0;
		let mut last = 0.0;
		for o in 1..4000 {
			let r = rubber_band(f64::from(o), d);
			assert!(r > last && r < d);
			last = r;
		}
		assert_eq!(rubber_band(-50.0, d), -rubber_band(50.0, d));
		assert_eq!(rubber_band(0.0, d), 0.0);
	}

	#[test]
	fn the_closed_form_agrees_with_integration() {
		for (zeta, x0, v0) in [(0.82, 300.0, -2400.0), (1.0, -120.0, 900.0), (1.4, 80.0, 0.0)] {
			let p = SpringParams::from_response(0.42, zeta);
			let mut s = Spring { x: x0, v: v0 };
			// Fine steps: the integration's own error stays far below the
			// tolerance.
			let dt = 1.0 / 4800.0;
			for i in 1..=2400 {
				s.step(0.0, p.k, p.c, dt);
				if i % 20 == 0 {
					let (x, _) = p.eval(x0, v0, f64::from(i) * dt);
					assert!((x - s.x).abs() < 0.5, "ζ {zeta} at {i}: {x} vs {}", s.x);
				}
			}
		}
	}

	#[test]
	fn sampled_frames_end_exactly_at_rest() {
		let p = SpringParams::from_response(0.42, 0.82);
		let mut last = DVec2::NAN;
		// A throw whose projection lands on the target (v ≈ −x0/0.499), the
		// case the corner snapping produces.
		let (frames, ms) =
			spring_frames_from(p, DVec2::new(220.0, -140.0), DVec2::new(-441.0, 281.0), 120.0, |at| {
				last = at;
				Keyframe::new()
			});
		assert_eq!(last, DVec2::ZERO);
		assert!(frames.len() > 10);
		let (x, v) = p.eval(220.0, -441.0, ms / 1000.0);
		assert!(x.abs() < 0.5 && v.abs() < 10.0);
		// Visually at rest (within a pixel, under a quarter pixel per 120 Hz
		// frame, for good) inside a 480 ms budget.
		let moving = |t: f64| {
			let (x, v) = p.eval(220.0, -441.0, t);
			let (y, w) = p.eval(-140.0, 281.0, t);
			x.abs().max(y.abs()) >= 1.0 || v.abs().max(w.abs()) >= 30.0
		};
		let last_moving = (0..240).map(|i| f64::from(i) / 240.0).rfind(|&t| moving(t));
		assert!(last_moving.is_some_and(|t| t <= 0.48), "{last_moving:?}");
	}

	#[test]
	fn the_tracker_reads_a_steady_throw_and_forgets_it_after_a_pause() {
		let mut t = VelocityTracker::default();
		for i in 0..8 {
			let ms = f64::from(i) * 8.0;
			t.add(ms, 100.0 + ms * 1.5, 40.0 - ms * 0.5);
		}
		let v = t.velocity(56.0);
		assert!((v.x - 1500.0).abs() < 1.0 && (v.y + 500.0).abs() < 1.0, "{} {}", v.x, v.y);
		assert_eq!(t.velocity(56.0 + 41.0), DVec2::ZERO);
	}

	/// How a pointer's moves reach the tracker: true times (ms) of the
	/// events and the times they are stamped with.
	fn cadences() -> [(&'static str, Vec<(f64, f64)>); 6] {
		let f = 1000.0 / 120.0;
		let steady = |dt: f64, n: u32| {
			(0..n)
				.map(|i| f64::from(i) * dt)
				.map(|t| (t, t))
				.collect::<Vec<_>>()
		};
		// Real 120 Hz HID with jitter: spacings wander 3–14 ms.
		let jitter = (0..24).scan(0.0, |t, i| {
			*t += [8.3, 3.1, 13.6, 8.4, 6.0, 10.9][i % 6];
			Some((*t, *t))
		});
		// Events every 2.5 ms, each stamped with its frame's start (the
		// document's clock), so several share a time.
		let framed = (0..80)
			.map(|i| f64::from(i) * 2.5)
			.map(|t| (t, (t / f).floor() * f));
		// A steady run, a 39 ms stall, then a burst 1 ms apart.
		let bursty = (0..14)
			.map(|i| f64::from(i) * f)
			.chain([13.0 * f + 39.0, 13.0 * f + 40.0, 13.0 * f + 41.0])
			.map(|t| (t, t));
		[
			("120 Hz", steady(f, 24)),
			("60 Hz", steady(2.0 * f, 12)),
			("240 Hz", steady(f / 2.0, 48)),
			("jittered", jitter.collect()),
			("frame-stamped", framed.collect()),
			("bursty", bursty.collect()),
		]
	}

	#[test]
	fn every_throw_is_read_in_its_direction_and_coasts_into_its_quadrant() {
		for (name, events) in cadences() {
			for deg in (0..360).step_by(5) {
				for speed in [150.0, 600.0, 1500.0, 3500.0, 7000.0] {
					let a = f64::from(deg).to_radians();
					let v = (speed * a.cos(), speed * a.sin());
					let mut t = VelocityTracker::default();
					// Whole pixels, like real pointer positions.
					let at = |ms: f64| {
						((500.0 + v.0 * ms / 1000.0).round(), (400.0 + v.1 * ms / 1000.0).round())
					};
					for &(true_ms, stamp) in &events {
						let (x, y) = at(true_ms);
						t.add(stamp, x, y);
					}
					// The release, one frame later where the pointer is.
					let (end, stamp) = *events.last().unwrap_or(&(0.0, 0.0));
					let (x, y) = at(end + 1.0);
					t.add(stamp + 1.0, x, y);
					let got = t.velocity(stamp + 1.0);
					let err = (got.x - v.0).hypot(got.y - v.1);
					assert!(err <= 0.1 * speed + 40.0, "{name} {deg}° {speed}: {got:?} for {v:?}");
					// Where it coasts to, from the card's center in a
					// 600×400 frame: the same quadrant as the true throw
					// whenever that is more than the error's reach from a
					// midline.
					let (cx, cy) = (300.0, 200.0);
					let reach = project(0.0, 0.1 * speed + 40.0);
					let (tx, ty) = (project(cx, v.0), project(cy, v.1));
					let (gx, gy) = (project(cx, got.x), project(cy, got.y));
					if (tx - cx).abs() > reach {
						assert_eq!(gx > cx, tx > cx, "{name} {deg}° {speed}: x {gx} vs {tx}");
					}
					if (ty - cy).abs() > reach {
						assert_eq!(gy > cy, ty > cy, "{name} {deg}° {speed}: y {gy} vs {ty}");
					}
				}
			}
		}
	}

	#[test]
	fn the_tracker_clamps_and_uses_its_seed_until_it_has_samples() {
		let mut t = VelocityTracker::default();
		t.seed(DVec2::new(300.0, -200.0));
		assert_eq!(t.velocity(0.0), DVec2::new(300.0, -200.0));
		t.add(0.0, 0.0, 0.0);
		assert_eq!(t.velocity(0.0), DVec2::new(300.0, -200.0));
		t.add(8.0, 800.0, 0.0);
		let v = t.velocity(8.0);
		assert!((v.x - MAX_SPEED).abs() < 1e-6);
	}
}
