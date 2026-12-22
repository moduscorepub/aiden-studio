//! Cutting a stroke's points with an eraser's swept capsule: what the
//! partial eraser leaves of a stroke.

use aiden_math::DVec2;

use crate::{geom::flatten::segment_distance, model::InkPoint};

/// Search steps when closing in on where a segment enters or leaves the
/// capsule (each halves the uncertainty).
const STEPS: u32 = 24;

/// The runs of `points` (local) outside the capsule around `a`–`b` of
/// `radius`.
///
/// Each is cut where the stroke crosses its edge (the cut point's
/// pressure interpolated), dropping cut runs shorter than `min_length`.
/// `None` when the capsule touches no part of the stroke.
#[must_use]
pub fn cut(
	points: &[InkPoint],
	a: DVec2,
	b: DVec2,
	radius: f64,
	min_length: f64,
) -> Option<Vec<Vec<InkPoint>>> {
	let inside = |p: DVec2| segment_distance(p, a, b) < radius;
	let (lo, hi) = (a.min(b) - DVec2::splat(radius), a.max(b) + DVec2::splat(radius));
	let first = *points.first()?;
	let mut touched = inside(pos(first));
	let mut runs = Vec::new();
	let mut run = Vec::new();
	if !touched {
		run.push(first);
	}
	for &[p, q] in points.array_windows() {
		let (pp, pq) = (pos(p), pos(q));
		let outside_box = pp.min(pq).cmpgt(hi).any() || pp.max(pq).cmplt(lo).any();
		let erased = if outside_box {
			None
		} else {
			span(|t| segment_distance(pp.lerp(pq, t), a, b), radius)
		};
		match erased {
			None => run.push(q),
			Some((t0, t1)) => {
				touched = true;
				if t0 > 0.0 {
					run.push(lerp(p, q, t0));
				}
				if !run.is_empty() {
					runs.push(std::mem::take(&mut run));
				}
				if t1 < 1.0 {
					run.push(lerp(p, q, t1));
					run.push(q);
				}
			},
		}
	}
	if !touched {
		return None;
	}
	if !run.is_empty() {
		runs.push(run);
	}
	runs.retain(|run| length(run) >= min_length);
	Some(runs)
}

/// The part `t0..=t1` of a segment inside a capsule of `radius` (`0` or
/// `1` when an end is inside), given the distance `d(t)` from the
/// segment's point `t` to the capsule's spine, which is convex in `t`, so
/// the inside is one span.
fn span(d: impl Fn(f64) -> f64, radius: f64) -> Option<(f64, f64)> {
	let within = |t: f64| d(t) < radius;
	// The closest approach: ternary search on the convex distance.
	let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
	for _ in 0..STEPS * 2 {
		let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
		if d(m1) <= d(m2) {
			hi = m2;
		} else {
			lo = m1;
		}
	}
	let closest = f64::midpoint(lo, hi);
	let closest = [0.0, closest, 1.0]
		.into_iter()
		.min_by(|&x, &y| d(x).total_cmp(&d(y)))
		.unwrap_or(closest);
	if !within(closest) {
		return None;
	}
	// Where it enters and leaves: bisect between the closest point and
	// each end that lies outside.
	let edge = |outside: f64| {
		let (mut out, mut inn) = (outside, closest);
		for _ in 0..STEPS {
			let mid = f64::midpoint(out, inn);
			if within(mid) {
				inn = mid;
			} else {
				out = mid;
			}
		}
		out
	};
	let t0 = if within(0.0) { 0.0 } else { edge(0.0) };
	let t1 = if within(1.0) { 1.0 } else { edge(1.0) };
	Some((t0, t1))
}

fn pos(p: InkPoint) -> DVec2 {
	DVec2::new(f64::from(p.x), f64::from(p.y))
}

/// The point `t` of the way from `p` to `q`, pressure included.
fn lerp(p: InkPoint, q: InkPoint, t: f64) -> InkPoint {
	let at = pos(p).lerp(pos(q), t);
	InkPoint {
		x:        at.x as f32,
		y:        at.y as f32,
		pressure: p.pressure + (q.pressure - p.pressure) * t as f32,
	}
}

/// A run's length along its points.
fn length(run: &[InkPoint]) -> f64 {
	run.array_windows()
		.map(|&[a, b]| pos(a).distance(pos(b)))
		.sum()
}
