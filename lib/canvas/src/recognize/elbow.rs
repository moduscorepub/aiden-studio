//! Elbow connectors: a stroke of three straight legs at right angles, the
//! first and last running the same way (a step, `─┐` then `└─`), maybe
//! with a hooked head at its end. An `L` (two legs) is half a rectangle
//! and a `U` (outer legs opposed) three quarters of one; neither is a
//! connector.

use std::f64::consts::FRAC_PI_2;

use aiden_math::DVec2;

use super::{Kind, MIN_TILT, Recognized, distance_to, normalize_angle, rdp};
use crate::geom::flatten::Polyline;

/// Consecutive legs meet at a right angle when the cosine between them is
/// at most this (70°–110°).
const RIGHT_ANGLE: f64 = 0.342;
/// The outer legs run the same way within this cosine (20°).
const SAME_WAY: f64 = 0.94;
/// The shortest leg, as a share of the stroke's diagonal.
const MIN_LEG: f64 = 0.1;
/// How far (share of the diagonal) a stroke without a head may stray from
/// its snapped route at worst…
const MAX_STRAY: f64 = 0.08;
/// …and on average.
const MAX_MEAN: f64 = 0.03;

/// The elbow connector `points` draw, either way round; `diag` is the
/// diagonal of their box.
pub(super) fn figure(points: &[DVec2], diag: f64) -> Option<Recognized> {
	let reversed: Vec<DVec2> = points.iter().rev().copied().collect();
	read(points, diag).or_else(|| read(&reversed, diag))
}

/// The connector drawn from the first point: its legs, then any hooks at
/// its end.
fn read(points: &[DVec2], diag: f64) -> Option<Recognized> {
	let simplified = rdp(points, (0.04 * diag).max(1.0));
	if simplified.len() < 4 {
		return None;
	}
	let legs = [0, 1, 2].map(|i| simplified[i + 1] - simplified[i]);
	let lengths = legs.map(DVec2::length);
	if lengths.iter().any(|&l| l < 8.0 || l < MIN_LEG * diag) {
		return None;
	}
	let u = [0, 1, 2].map(|i| legs[i] / lengths[i]);
	if u[0].dot(u[1]).abs() > RIGHT_ANGLE
		|| u[1].dot(u[2]).abs() > RIGHT_ANGLE
		|| u[0].dot(u[2]) < SAME_WAY
	{
		return None;
	}
	let barbs = hooks(simplified[3], u[2], &simplified[4..], lengths[2])?;
	let rotation = frame(&legs);
	let back = DVec2::from_angle(-rotation);
	let origin = simplified[0];
	let local = |p: DVec2| back.rotate(p - origin);
	let bend = f64::midpoint(local(simplified[1]).x, local(simplified[2]).x);
	let end = local(simplified[3]);
	let route = [Polyline {
		points: vec![DVec2::ZERO, DVec2::new(bend, 0.0), DVec2::new(bend, end.y), end],
		closed: false,
	}];
	// Hooks stray from the route by design; the legs may not.
	let legs_drawn = if barbs == 0 {
		points
	} else {
		&points[..arrival(points, simplified[3], 0.04 * diag)]
	};
	let strays: Vec<f64> = legs_drawn
		.iter()
		.map(|&p| distance_to(local(p), &route))
		.collect();
	let worst = strays.iter().copied().fold(0.0, f64::max);
	let mean = strays.iter().sum::<f64>() / strays.len().max(1) as f64;
	if worst > MAX_STRAY * diag || mean > MAX_MEAN * diag {
		return None;
	}
	Some(Recognized {
		kind: Kind::Elbow { end, bend, head: barbs > 0 },
		origin,
		rotation,
		score: (0.95 - mean / diag).min(0.95),
		strokes: 1,
	})
}

/// How many barbs turn back from `tip` against the last leg's direction
/// `out` (`length` long); `None` when anything else follows the tip.
fn hooks(tip: DVec2, out: DVec2, after: &[DVec2], length: f64) -> Option<usize> {
	let mut count = 0;
	for &p in after {
		let v = p - tip;
		let reach = v.length();
		if reach < 0.08 * length {
			continue;
		}
		let back = -v.dot(out) / reach;
		let across = v.perp_dot(out).abs() / reach;
		if reach > 0.6 * length || back < 0.45 || across < 0.25 {
			return None;
		}
		count += 1;
	}
	Some(count)
}

/// The connector's turn: its legs' mean direction modulo a quarter turn
/// (the longer legs counting more), the quarter nearest the first leg,
/// upright within [`MIN_TILT`].
fn frame(legs: &[DVec2; 3]) -> f64 {
	let mean = legs
		.iter()
		.map(|leg| DVec2::from_angle(4.0 * leg.to_angle()) * leg.length())
		.sum::<DVec2>()
		.to_angle()
		/ 4.0;
	let quarters = ((legs[0].to_angle() - mean) / FRAC_PI_2).round();
	let rotation = normalize_angle(mean + quarters * FRAC_PI_2);
	let upright = normalize_angle(FRAC_PI_2 * (rotation / FRAC_PI_2).round());
	if normalize_angle(rotation - upright).abs() < MIN_TILT {
		upright
	} else {
		rotation
	}
}

/// The index just past where `points` first come within `near` of `to`.
fn arrival(points: &[DVec2], to: DVec2, near: f64) -> usize {
	points
		.iter()
		.position(|p| p.distance(to) <= near)
		.map_or(points.len(), |i| i + 1)
}
