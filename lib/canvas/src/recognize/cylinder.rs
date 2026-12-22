//! Database cylinders: an ellipse (the cap) with a `U` hanging from the
//! ends of its long axis (the body), drawn as two strokes in either order
//! or in one (the cap's loop, then on round the body).

use aiden_math::DVec2;

use super::{FIT_SAMPLES, Kind, Recognized, cloud, figure, open::mutual_distance};
use crate::{
	geom::{DRect, flatten::Polyline},
	model::Form,
};

/// The flattest cap's short axis over its long one is at most this.
const MAX_CAP_RATIO: f64 = 0.8;
/// How far (share of the cap's half width) the body's ends may land from
/// the cap's ends.
const END_REACH: f64 = 0.3;
/// How far (share of the cap's half width) the body may stray from the
/// cylinder's sides and bottom on average.
const MAX_ERROR: f64 = 0.08;
/// Samples per half ellipse of the body the stroke is measured against.
const ARC_SAMPLES: usize = 16;

/// The cylinder two strokes draw: a cap and a body, in either order.
pub(super) fn two_strokes(a: &[DVec2], b: &[DVec2]) -> Option<Recognized> {
	cylinder(a, b).or_else(|| cylinder(b, a))
}

/// The cylinder one stroke draws: its first loop the cap, the rest the
/// body (or, drawn the other way round, its last loop the cap).
pub(super) fn one_stroke(points: &[DVec2]) -> Option<Recognized> {
	if points.len() < 2 * super::MIN_POINTS {
		return None;
	}
	let split = |points: &[DVec2]| {
		let cut = loop_end(points)?;
		cylinder(&points[..=cut], &points[cut..])
	};
	let reversed: Vec<DVec2> = points.iter().rev().copied().collect();
	split(points).or_else(|| split(&reversed))
}

/// Where the stroke first comes back to its start after a loop, with a
/// good part of it still to come.
fn loop_end(points: &[DVec2]) -> Option<usize> {
	let bounds = DRect::from_points(points.iter().copied())?;
	let near = 0.12 * bounds.w.hypot(bounds.h);
	let total = cloud::length(points);
	let start = points[0];
	let mut travelled = 0.0;
	let mut best: Option<(usize, f64)> = None;
	for (i, &[p, q]) in points.array_windows().enumerate() {
		travelled += p.distance(q);
		if travelled < 0.2 * total {
			continue;
		}
		if travelled > 0.75 * total {
			break;
		}
		let d = q.distance(start);
		match best {
			// Past the closest approach of this return.
			Some((_, b)) if d > b && b <= near => break,
			Some((_, b)) if d >= b => {},
			_ => best = Some((i + 1, d)),
		}
	}
	best.filter(|&(_, d)| d <= near).map(|(i, _)| i)
}

/// The cylinder `cap` (an ellipse) and `body` (a `U` from one end of its
/// long axis round to the other) draw.
fn cylinder(cap: &[DVec2], body: &[DVec2]) -> Option<Recognized> {
	let ellipse = figure(cap)?;
	let Kind::Geo { form: Form::Ellipse, w, h } = ellipse.kind else {
		return None;
	};
	if body.len() < super::MIN_POINTS {
		return None;
	}
	let x = DVec2::from_angle(ellipse.rotation);
	let center = ellipse.origin + x * (w * 0.5) + x.perp() * (h * 0.5);
	// The long axis `along`, its half `a`; the short one `across`, `b`.
	let (along, a, across, b) = if w >= h {
		(x, w * 0.5, x.perp(), h * 0.5)
	} else {
		(x.perp(), h * 0.5, x, w * 0.5)
	};
	if b > MAX_CAP_RATIO * a {
		return None;
	}
	let samples = cloud::resample(body, FIT_SAMPLES);
	let (first, last) = (samples[0], samples[samples.len() - 1]);
	let (left, right) = (center - along * a, center + along * a);
	let reach = END_REACH * a;
	let ends = (first.distance(left) <= reach && last.distance(right) <= reach)
		|| (first.distance(right) <= reach && last.distance(left) <= reach);
	if !ends {
		return None;
	}
	// The body hangs to one side of the cap; `down` points there.
	let side: f64 = samples.iter().map(|&p| (p - center).dot(across)).sum();
	let down = if side < 0.0 { -across } else { across };
	let local: Vec<DVec2> = samples
		.iter()
		.map(|&p| DVec2::new((p - center).dot(along), (p - center).dot(down)))
		.collect();
	let depth = local.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
	if depth < 2.0 * b || depth < 0.4 * a || local.iter().any(|p| p.x.abs() > 1.25 * a) {
		return None;
	}
	// The sides and the bottom's front half, as drawn.
	let bottom = depth - b;
	let mut outline = vec![DVec2::new(-a, 0.0)];
	outline.extend((0..=ARC_SAMPLES).map(|i| {
		let t = std::f64::consts::PI * (1.0 - i as f64 / ARC_SAMPLES as f64);
		DVec2::new(a * t.cos(), bottom + b * t.sin())
	}));
	outline.push(DVec2::new(a, 0.0));
	let outline = [Polyline { points: outline, closed: false }];
	let error = mutual_distance(&Polyline { points: local, closed: false }, &outline);
	if error > MAX_ERROR * a {
		return None;
	}
	// The cylinder's local x runs along the cap, its y down the body.
	let x = if along.perp().dot(down) > 0.0 {
		along
	} else {
		-along
	};
	Some(Recognized {
		kind:     Kind::Geo { form: Form::Cylinder, w: 2.0 * a, h: depth + b },
		origin:   center - x * a - down * b,
		rotation: x.to_angle(),
		score:    (0.97 - error / a).min(0.95),
		strokes:  1,
	})
}
