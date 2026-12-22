//! A port of perfect-freehand 1.2.3 (`getStrokePoints` and
//! `getStrokeOutlinePoints`), split so the live stroke can run it
//! incrementally: [`Streamline`] turns input samples into [`StrokePoint`]s
//! one at a time, [`Rails`] walks stroke points into the outline's left and
//! right rails carrying its state across calls, and [`assemble`] closes a run
//! of rails with round caps.
//!
//! Deviations from the library: a single point (or points that all coincide)
//! draws a dot centered on the point (the library offsets a partner point by
//! `(1, 1)`, drawing a capsule off center), and pressure is clamped to `0..=1`.
//! Taper and flat caps are not ported: ink never uses them.
//!
//! Beyond the library, a stroke may have a fountain pen's flat nib
//! ([`Ink::nib`]): an ellipse [`NIB_LENGTH`] by [`NIB_THICKNESS`] times the
//! pressure radius, turned to the nib's angle. Its outline is the nib swept
//! along the line (a Minkowski sum): each rail point is the point of the
//! ellipse whose normal is the stroke's normal there, so the stroke is broad
//! across the nib, a hairline along it, and its caps, corners and dots are
//! the nib's own shape.
//!
//! Two more deviations keep handwriting clean. A sharp reversal in the input
//! (more than a right angle between segments at least half a size long) is
//! reached exactly instead of streamlined (the lagging line would cut the
//! corner and bend where it catches up: a knee), and the rails leave a
//! corner's round cap along the outgoing direction (the library leaves it
//! along the incoming one, a spur when the turn is not a full reversal). A
//! pen scribble within a few sizes ([`scribble`]) draws as a round disc
//! ([`disc`]): the library blots tight loops into lumps with ears.

use std::f64::consts::{FRAC_PI_2, PI};

use aiden_math::DVec2;

use crate::{
	geom::Path,
	model::{Easing, Ink, InkPoint, Pressure},
};

/// Simulated pressure's rate of change.
const RATE_OF_PRESSURE_CHANGE: f64 = 0.275;
/// π nudged the way the library does (kept for output parity).
const FIXED_PI: f64 = PI + 0.0001;
const START_CAP_SEGMENTS: u32 = 13;
const END_CAP_SEGMENTS: u32 = 29;
const CORNER_CAP_SEGMENTS: u32 = 13;
/// Length at the end of a stroke whose points are skipped as noise.
pub(super) const END_NOISE_THRESHOLD: f64 = 3.0;
/// At most this many points either side of a loop's seam ease its width
/// from the end's to the start's.
const SEAM_EASE: usize = 16;
const MIN_STREAMLINE_T: f64 = 0.15;
const STREAMLINE_T_RANGE: f64 = 0.85;
const MIN_RADIUS: f64 = 0.01;
/// Pressure of a first point that reports none (strokes start slow).
const DEFAULT_FIRST_PRESSURE: f64 = 0.25;
/// Pressure of a later point that reports none.
const DEFAULT_PRESSURE: f64 = 0.5;
/// A fountain pen nib's half length, in pressure radii (its broad stroke is
/// ~1.75× the size at an average touch).
const NIB_LENGTH: f64 = 1.5;
/// A fountain pen nib's half thickness, in pressure radii (its hairline is
/// ~0.23× the size).
const NIB_THICKNESS: f64 = 0.2;
/// A fountain pen's dot is its nib drawn this fraction of its length across
/// itself: the calligrapher's lozenge.
const NIB_DOT_SPREAD: f64 = 0.4;
/// Outline points of a fountain pen's dot and of a scribble's disc.
const DOT_SEGMENTS: u32 = 26;
/// A scribble whose samples span at most this many sizes...
const SCRIBBLE_SPAN: f64 = 3.5;
/// ...and that spans at most one size or curls back on itself (its path at
/// least this many times its span) is a disc.
const SCRIBBLE_CURL: f64 = 1.5;
/// Input segments shorter than this many sizes never make a corner the
/// streamline reaches exactly (tremor; dense samples lag too little to
/// matter).
const CORNER_MIN_SEGMENT: f64 = 0.5;

/// The outline options of one stroke.
#[derive(Clone, Copy, Debug)]
pub(super) struct Opts {
	size:      f64,
	thinning:  f64,
	smoothing: f64,
	/// Streamline interpolation factor.
	t:         f64,
	simulate:  bool,
	easing:    Easing,
	/// The fountain pen nib's unit axis (its broad edge); `None` for a
	/// round tip.
	nib:       Option<DVec2>,
}

impl Opts {
	pub(super) fn new(
		size: f32,
		thinning: f32,
		smoothing: f32,
		streamline: f32,
		pressure: Pressure,
		easing: Easing,
		nib: Option<f32>,
	) -> Self {
		Self {
			size: f64::from(size),
			thinning: f64::from(thinning),
			smoothing: f64::from(smoothing),
			t: MIN_STREAMLINE_T + (1.0 - f64::from(streamline)) * STREAMLINE_T_RANGE,
			simulate: pressure == Pressure::Simulated,
			easing,
			nib: nib.map(|angle| DVec2::from_angle(f64::from(angle))),
		}
	}

	pub(super) fn of(ink: &Ink) -> Self {
		Self::new(
			ink.size,
			ink.thinning,
			ink.smoothing,
			ink.streamline,
			ink.pressure,
			ink.easing,
			ink.nib,
		)
	}

	/// The outline's offset from the center line toward `normal` for a tip
	/// of `radius`: `normal · radius` for the round tip (a shorter normal,
	/// the library's, thins an inner corner), else the point of the nib's
	/// ellipse whose outward normal is `normal`.
	fn offset(&self, normal: DVec2, radius: f64) -> DVec2 {
		let Some(axis) = self.nib else {
			return normal * radius;
		};
		let (a, b) = (radius * NIB_LENGTH, radius * NIB_THICKNESS);
		let side = axis.perp();
		let (along, across) = (normal.dot(axis) * a * a, normal.dot(side) * b * b);
		let reach = (normal.dot(axis) * along + normal.dot(side) * across).sqrt();
		if reach > 0.0 {
			(axis * along + side * across) / reach
		} else {
			DVec2::ZERO
		}
	}

	/// `getStrokeRadius`.
	fn radius(&self, pressure: f64) -> f64 {
		self.size * ease(self.easing, 0.5 - self.thinning * (0.5 - pressure))
	}

	/// The tip's radius at `pressure` (a nib's in pressure radii).
	fn tip(&self, pressure: f64) -> f64 {
		if self.thinning == 0.0 {
			self.size / 2.0
		} else {
			self.radius(pressure).max(MIN_RADIUS)
		}
	}

	/// The half width a point of `pressure` gets (simulated strokes: the
	/// pressure their speed simulates); a nib's across a level stroke.
	pub(super) fn radius_at(&self, pressure: f64) -> f64 {
		self.offset(DVec2::Y, self.tip(pressure)).y
	}

	/// The farthest any outline point gets from the center line.
	pub(super) fn max_radius(&self) -> f64 {
		let reach = if self.nib.is_some() { NIB_LENGTH } else { 1.0 };
		if self.thinning == 0.0 {
			return reach * self.size / 2.0;
		}
		// Pressure stays in 0..=1, so the eased argument `x` stays in
		// `..=0.5 + |thinning| / 2`, and every easing is at most `max(x, 1)`.
		reach * self.size * (0.5 + self.thinning.abs() * 0.5).max(1.0)
	}

	/// `simulatePressure`: fast segments thin the stroke.
	fn simulated(&self, prev: f64, distance: f64) -> f64 {
		let sp = (distance / self.size).min(1.0);
		let rp = (1.0 - sp).min(1.0);
		(prev + (rp - prev) * (sp * RATE_OF_PRESSURE_CHANGE)).min(1.0)
	}
}

fn ease(easing: Easing, t: f64) -> f64 {
	match easing {
		Easing::Linear => t,
		Easing::Sine => (t * FRAC_PI_2).sin(),
		Easing::Pen => t * 0.65 + (t * FRAC_PI_2).sin() * 0.35,
	}
}

/// The library's `per`: a quarter turn the other way from glam's `perp`.
fn per(v: DVec2) -> DVec2 {
	DVec2::new(v.y, -v.x)
}

/// `v` turned by `angle` (radians, toward +y).
fn turn(v: DVec2, angle: f64) -> DVec2 {
	let (s, c) = angle.sin_cos();
	v.rotate(DVec2::new(c, s))
}

fn rot_around(p: DVec2, center: DVec2, angle: f64) -> DVec2 {
	turn(p - center, angle) + center
}

fn pressure_or(pressure: f32, default: f64) -> f64 {
	if pressure.is_finite() && pressure >= 0.0 {
		f64::from(pressure).min(1.0)
	} else {
		default
	}
}

/// A streamlined center-line sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StrokePoint {
	pub(super) point:    DVec2,
	pub(super) pressure: f64,
	/// Unit vector back toward the previous point.
	pub(super) vector:   DVec2,
	/// Distance from the previous point.
	pub(super) distance: f64,
	/// Length of the line up to here.
	pub(super) running:  f64,
}

/// `getStrokePoints`, one input point at a time.
#[derive(Clone, Copy, Debug)]
pub(super) struct Streamline {
	prev:    StrokePoint,
	running: f64,
	reached: bool,
	t:       f64,
	size:    f64,
	/// The last input point and its pressure.
	input:   (DVec2, f32),
	/// The input point before it.
	before:  Option<DVec2>,
}

impl Streamline {
	/// Starts at the first input point, returning its stroke point.
	pub(super) fn start(point: DVec2, pressure: f32, opts: &Opts) -> (Self, StrokePoint) {
		let first = StrokePoint {
			point,
			pressure: pressure_or(pressure, DEFAULT_FIRST_PRESSURE),
			vector: DVec2::ONE,
			distance: 0.0,
			running: 0.0,
		};
		let line = Self {
			prev:    first,
			running: 0.0,
			reached: false,
			t:       opts.t,
			size:    opts.size,
			input:   (point, pressure),
			before:  None,
		};
		(line, first)
	}

	/// Feeds the next input point; `last` anchors the stroke's true end.
	/// Yields nothing when the point adds nothing (unmoved, or still inside
	/// the start-noise radius), and two points when the input turned back
	/// sharply at the previous input point: that corner, reached exactly,
	/// then the point.
	pub(super) fn step(
		&mut self,
		target: DVec2,
		pressure: f32,
		last: bool,
	) -> impl Iterator<Item = StrokePoint> + use<> {
		let corner = if self.turns_back(target) {
			let (point, pressure) = self.input;
			self.advance(point, pressure, true)
		} else {
			None
		};
		self.before = Some(self.input.0);
		self.input = (target, pressure);
		let point = self.advance(target, pressure, last);
		[corner, point].into_iter().flatten()
	}

	/// Whether the input turns back by more than a right angle at its last
	/// point on the way to `target`, both segments long enough to be drawn
	/// (not tremor), and the line has not reached that point.
	fn turns_back(&self, target: DVec2) -> bool {
		let (Some(before), (corner, _)) = (self.before, self.input) else {
			return false;
		};
		let (into, out) = (corner - before, target - corner);
		let min = self.size * CORNER_MIN_SEGMENT;
		self.reached
			&& self.prev.point != corner
			&& into.length() >= min
			&& out.length() >= min
			&& into.dot(out) < 0.0
	}

	/// Streamlines the line toward `target` (onto it when `anchor`).
	fn advance(&mut self, target: DVec2, pressure: f32, anchor: bool) -> Option<StrokePoint> {
		let point = if anchor {
			target
		} else {
			self.prev.point.lerp(target, self.t)
		};
		if point == self.prev.point {
			return None;
		}
		let distance = point.distance(self.prev.point);
		self.running += distance;
		if !anchor && !self.reached {
			if self.running < self.size {
				return None;
			}
			self.reached = true;
		}
		self.prev = StrokePoint {
			point,
			pressure: pressure_or(pressure, DEFAULT_PRESSURE),
			vector: (self.prev.point - point).normalize_or_zero(),
			distance,
			running: self.running,
		};
		Some(self.prev)
	}
}

/// Appends `p` to the stroke points, giving the first point the second's
/// vector the moment there is one.
pub(super) fn push_point(points: &mut Vec<StrokePoint>, p: StrokePoint) {
	points.push(p);
	if points.len() == 2 {
		points[0].vector = p.vector;
	}
}

/// `getStrokePoints` with `last: true` over `points`.
pub(super) fn stroke_points(points: &[InkPoint], opts: &Opts) -> Vec<StrokePoint> {
	let pos = |p: &InkPoint| DVec2::new(f64::from(p.x), f64::from(p.y));
	let mut out = Vec::with_capacity(points.len().max(5));
	let Some(first) = points.first() else {
		return out;
	};
	let (mut line, p) = Streamline::start(pos(first), first.pressure, opts);
	out.push(p);
	if let [a, b] = points {
		// Two points become five to avoid dashes. With real pressure the
		// in-between points take the ends' pressure blended (a short piece
		// the partial eraser leaves keeps its weight); simulated strokes'
		// carry none, as in the library.
		let (pa, pb) = (a.pressure, b.pressure);
		let (a, b) = (pos(a), pos(b));
		for i in 1..5 {
			let t = f64::from(i) / 4.0;
			let pressure = if opts.simulate {
				-1.0
			} else {
				pa + (pb - pa) * t as f32
			};
			for p in line.step(a.lerp(b, t), pressure, i == 4) {
				push_point(&mut out, p);
			}
		}
		return out;
	}
	let last = points.len() - 1;
	for (i, p) in points.iter().enumerate().skip(1) {
		for p in line.step(pos(p), p.pressure, i == last) {
			push_point(&mut out, p);
		}
	}
	out
}

/// `getStrokeOutlinePoints`'s walk along the stroke, resumable: the state
/// between two stroke points.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rails {
	prev_pressure:     f64,
	pub(super) radius: f64,
	/// The radius at the first point walked since the last
	/// [`begin`](Self::begin): the start cap's.
	first_radius:      Option<f64>,
	prev_vector:       DVec2,
	prev_left:         DVec2,
	prev_right:        DVec2,
	prev_sharp:        bool,
}

impl Rails {
	/// The state before the first stroke point. `points` must hold the first
	/// ten points the stroke will have (the initial pressure averages them).
	pub(super) fn start(points: &[StrokePoint], opts: &Opts) -> Self {
		let first = points[0];
		let mut acc = first.pressure;
		for p in points.iter().take(10) {
			let pressure = if opts.simulate {
				opts.simulated(acc, p.distance)
			} else {
				p.pressure
			};
			acc = f64::midpoint(acc, pressure);
		}
		let last = points[points.len() - 1];
		Self {
			prev_pressure: acc,
			radius:        opts.radius(last.pressure),
			first_radius:  None,
			prev_vector:   first.vector,
			prev_left:     first.point,
			prev_right:    first.point,
			prev_sharp:    false,
		}
	}

	/// Starts a new run of rails (a chunk): the next point walked is its
	/// start.
	pub(super) const fn begin(&mut self) {
		self.first_radius = None;
	}

	/// The radius at the run's first point (the current one before any).
	pub(super) const fn first_radius(&self) -> f64 {
		match self.first_radius {
			Some(radius) => radius,
			None => self.radius,
		}
	}

	/// Walks the stroke points at `range`, pushing rail points. `last` is the
	/// index of the stroke's final point when it is in `points`; every other
	/// walked point needs `points[i + 1]`. `total` is the stroke's length.
	/// Points below index `force` always save their rail points.
	pub(super) fn walk(
		&mut self,
		points: &[StrokePoint],
		range: std::ops::Range<usize>,
		last: Option<usize>,
		total: f64,
		force: usize,
		opts: &Opts,
		left: &mut Vec<DVec2>,
		right: &mut Vec<DVec2>,
	) {
		let min_distance = (opts.size * opts.smoothing).powi(2);
		for i in range {
			let cur = points[i];
			let is_last = last == Some(i);
			if !is_last && total - cur.running < END_NOISE_THRESHOLD {
				continue;
			}
			let mut pressure = cur.pressure;
			if opts.thinning == 0.0 {
				self.radius = opts.size / 2.0;
			} else {
				if opts.simulate {
					pressure = opts.simulated(self.prev_pressure, cur.distance);
				}
				self.radius = opts.radius(pressure);
			}
			self.first_radius.get_or_insert(self.radius);
			self.radius = self.radius.max(MIN_RADIUS);

			let next_vector = if is_last {
				cur.vector
			} else {
				points[i + 1].vector
			};
			let next_dpr = if is_last {
				1.0
			} else {
				cur.vector.dot(next_vector)
			};
			let prev_dpr = cur.vector.dot(self.prev_vector);
			let sharp = prev_dpr < 0.0 && !self.prev_sharp;
			let next_sharp = next_dpr < 0.0;
			if sharp || next_sharp {
				// More than a right angle: fan both rails around the point,
				// then leave the cap along the outgoing direction (the fans
				// cover the step between the two).
				let normal = per(self.prev_vector);
				for k in 0..=CORNER_CAP_SEGMENTS {
					let t = f64::from(k) / f64::from(CORNER_CAP_SEGMENTS);
					left.push(cur.point - opts.offset(turn(normal, FIXED_PI * t), self.radius));
					right.push(cur.point + opts.offset(turn(normal, -FIXED_PI * t), self.radius));
				}
				let out = if next_sharp { next_vector } else { cur.vector };
				let offset = opts.offset(per(out), self.radius);
				left.push(cur.point - offset);
				right.push(cur.point + offset);
				self.prev_left = cur.point - offset;
				self.prev_right = cur.point + offset;
				self.prev_vector = out;
				if next_sharp {
					self.prev_sharp = true;
				}
				continue;
			}
			self.prev_sharp = false;

			if is_last {
				let offset = opts.offset(per(cur.vector), self.radius);
				left.push(cur.point - offset);
				right.push(cur.point + offset);
				continue;
			}

			let offset = opts.offset(per(next_vector.lerp(cur.vector, next_dpr)), self.radius);
			let l = cur.point - offset;
			if i < force || self.prev_left.distance_squared(l) > min_distance {
				left.push(l);
				self.prev_left = l;
			}
			let r = cur.point + offset;
			if i < force || self.prev_right.distance_squared(r) > min_distance {
				right.push(r);
				self.prev_right = r;
			}
			self.prev_pressure = pressure;
			self.prev_vector = cur.vector;
		}
	}
}

/// Closes the rails `rails` walked from `points[first]` to `points[last]`
/// with caps of the tip's shape: left rail, end cap, right rail back, start
/// cap.
pub(super) fn assemble(
	points: &[StrokePoint],
	first: usize,
	last: usize,
	rails: &Rails,
	opts: &Opts,
	left: &[DVec2],
	right: &[DVec2],
	out: &mut Vec<DVec2>,
) {
	let start = points[first].point;
	let end = points[last].point;
	out.reserve(left.len() + right.len() + (END_CAP_SEGMENTS + START_CAP_SEGMENTS) as usize);
	out.extend_from_slice(left);
	let normal = per(-points[last].vector);
	for k in 1..END_CAP_SEGMENTS {
		let t = f64::from(k) / f64::from(END_CAP_SEGMENTS);
		out.push(end + opts.offset(turn(normal, FIXED_PI * 3.0 * t), rails.radius));
	}
	out.extend(right.iter().rev());
	if opts.nib.is_some() {
		let normal = per(points[first].vector);
		for k in 1..=START_CAP_SEGMENTS {
			let t = f64::from(k) / f64::from(START_CAP_SEGMENTS);
			out.push(start + opts.offset(turn(normal, FIXED_PI * t), rails.first_radius()));
		}
		return;
	}
	let first_right = right.first().copied().unwrap_or(start);
	for k in 1..=START_CAP_SEGMENTS {
		let t = f64::from(k) / f64::from(START_CAP_SEGMENTS);
		out.push(rot_around(first_right, start, FIXED_PI * t));
	}
}

/// A dot of the tip at `center`: a circle of `radius` in `segments` points,
/// or a fountain pen's lozenge (its nib drawn a little way across itself).
fn dot(center: DVec2, radius: f64, segments: u32, opts: &Opts, out: &mut Vec<DVec2>) {
	let Some(axis) = opts.nib else {
		let start = center - DVec2::new(-1.0, 1.0).normalize() * radius;
		for k in 1..=segments {
			let t = f64::from(k) / f64::from(segments);
			out.push(rot_around(start, center, FIXED_PI * 2.0 * t));
		}
		return;
	};
	let spread = axis.perp() * (radius * (NIB_LENGTH - NIB_THICKNESS) * NIB_DOT_SPREAD);
	for k in 0..DOT_SEGMENTS {
		let normal =
			DVec2::from_angle(std::f64::consts::TAU * f64::from(k) / f64::from(DOT_SEGMENTS));
		let side = if normal.dot(spread) >= 0.0 {
			spread
		} else {
			-spread
		};
		out.push(center + opts.offset(normal, radius) + side);
	}
}

/// `getStrokeOutlinePoints` over a finished stroke's points.
pub(super) fn outline_points(points: &[StrokePoint], opts: &Opts) -> Vec<DVec2> {
	let mut out = Vec::new();
	if points.is_empty() || opts.size <= 0.0 {
		return out;
	}
	let last = points.len() - 1;
	let mut rails = Rails::start(points, opts);
	let (mut left, mut right) = (Vec::new(), Vec::new());
	rails.walk(
		points,
		0..points.len(),
		Some(last),
		points[last].running,
		2,
		opts,
		&mut left,
		&mut right,
	);
	if last == 0 {
		dot(points[0].point, rails.first_radius(), START_CAP_SEGMENTS, opts, &mut out);
	} else {
		assemble(points, 0, last, &rails, opts, &left, &right, &mut out);
	}
	out
}

/// The rails of a stroke that closes on itself (at least three `points`):
/// left and right, each a ring around the loop from the last point back to
/// the first, with no caps.
///
/// The walk is [`Rails::walk`]'s, around the loop: every point offset along
/// the normal between its segments, a turn of more than a right angle
/// fanned round on both rails. Widths ease across the seam (the start's and
/// the end's pressure meet halfway over up to [`SEAM_EASE`] points either
/// side), so the band has no step where the stroke began.
pub(super) fn loop_rails(points: &[StrokePoint], opts: &Opts) -> [Vec<DVec2>; 2] {
	let n = points.len();
	let mut pressure = Rails::start(points, opts).prev_pressure;
	let mut radii: Vec<f64> = points
		.iter()
		.map(|p| {
			if opts.thinning == 0.0 {
				return opts.size / 2.0;
			}
			if opts.simulate {
				pressure = opts.simulated(pressure, p.distance);
			} else {
				pressure = p.pressure;
			}
			opts.radius(pressure)
		})
		.collect();
	let step = radii[0] - radii[n - 1];
	let ease = (n / 4).clamp(1, SEAM_EASE);
	for i in 0..ease {
		let share = step * 0.5 * (1.0 - i as f64 / ease as f64);
		radii[i] -= share;
		radii[n - 1 - i] += share;
	}
	// Each point's unit vector back toward the point before it, around the
	// loop.
	let back = |i: usize| {
		let prev = points[(i + n - 1) % n].point;
		let v = (prev - points[i].point).normalize_or_zero();
		if v == DVec2::ZERO {
			points[i].vector
		} else {
			v
		}
	};
	let (mut left, mut right) = (Vec::with_capacity(n + 2), Vec::with_capacity(n + 2));
	for (i, p) in points.iter().enumerate() {
		let radius = radii[i].max(MIN_RADIUS);
		let (cur, next) = (back(i), back((i + 1) % n));
		let dpr = cur.dot(next);
		if dpr < 0.0 {
			let normal = per(cur);
			for k in 0..=CORNER_CAP_SEGMENTS {
				let t = f64::from(k) / f64::from(CORNER_CAP_SEGMENTS);
				left.push(p.point - opts.offset(turn(normal, FIXED_PI * t), radius));
				right.push(p.point + opts.offset(turn(normal, -FIXED_PI * t), radius));
			}
			let offset = opts.offset(per(next), radius);
			left.push(p.point - offset);
			right.push(p.point + offset);
			continue;
		}
		let offset = opts.offset(per(next.lerp(cur, dpr)), radius);
		left.push(p.point - offset);
		right.push(p.point + offset);
	}
	[left, right]
}

/// A scribble: the center of its samples' box and the distance from it to
/// the farthest sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scribble {
	pub(super) center: DVec2,
	pub(super) reach:  f64,
}

/// The scribble `points` make, if they make one: they span at most
/// [`SCRIBBLE_SPAN`] sizes and either at most one size or curl back on
/// themselves ([`SCRIBBLE_CURL`]), like the dot of an i drawn as a tiny
/// loop. Stops at the first point leaving that box, so a long stroke costs
/// a few points.
pub(super) fn scribble(
	points: impl Iterator<Item = InkPoint> + Clone,
	opts: &Opts,
) -> Option<Scribble> {
	let pos = |p: InkPoint| DVec2::new(f64::from(p.x), f64::from(p.y));
	let limit = SCRIBBLE_SPAN * opts.size;
	let mut all = points.clone().map(pos);
	let first = all.next()?;
	let (mut lo, mut hi, mut prev, mut length) = (first, first, first, 0.0);
	for p in all {
		length += prev.distance(p);
		lo = lo.min(p);
		hi = hi.max(p);
		if (hi - lo).max_element() > limit {
			return None;
		}
		prev = p;
	}
	let span = (hi - lo).max_element();
	if span > opts.size && length < SCRIBBLE_CURL * span {
		return None;
	}
	let center = lo.midpoint(hi);
	let reach = points.map(|p| pos(p).distance(center)).fold(0.0, f64::max);
	Some(Scribble { center, reach })
}

/// The round disc a scribble draws: it covers every sample with the tip at
/// `pressure` around it (a fountain pen's lozenge, grown alike).
pub(super) fn disc(scribble: Scribble, pressure: f64, opts: &Opts) -> Vec<DVec2> {
	let tip = opts.tip(pressure);
	let half = opts.offset(DVec2::Y, tip).y;
	let mut out = Vec::with_capacity(DOT_SEGMENTS as usize);
	let radius = tip * (scribble.reach + half) / half;
	dot(scribble.center, radius, DOT_SEGMENTS, opts, &mut out);
	out
}

/// A closed outline polygon as a smooth path: quadratics through the
/// midpoints of its edges, controlled by its vertices (perfect-freehand's
/// `getSvgPathFromStroke`, closed seamlessly).
pub(super) fn smooth(points: &[DVec2]) -> Path {
	let n = points.len();
	if n < 3 {
		return Path::polyline(points, true);
	}
	let mut path = Path { els: Vec::with_capacity(n + 2) };
	path.move_to(points[n - 1].midpoint(points[0]));
	for (i, &p) in points.iter().enumerate() {
		path.quad_to(p, p.midpoint(points[(i + 1) % n]));
	}
	path.close();
	path
}
