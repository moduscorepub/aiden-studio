//! Stars the way hands draw them: point to point in one go (a pentagram)
//! or round the outline, lopsided, edges bowed, with a hook where the pen
//! landed and an end running past the start.
//!
//! The strict reading fits a regular star's outline; this one reads a
//! closed stroke by its points instead: five sharp turns (or its start and
//! end, where it closes) far out from the middle and spread round it, the
//! stroke dipping in toward the middle between each point and the next (a
//! box's corners are sharp and spread too, but its edges stay out).

use std::f64::consts::{FRAC_PI_2, PI};

use aiden_math::DVec2;

use super::{Kind, MIN_TILT, Recognized, cloud, normalize_angle};
use crate::{geom::DRect, model::Form};

/// Evenly spaced samples a stroke is read at.
const SAMPLES: usize = 120;
/// Samples either side a turn is measured over.
const SPAN: usize = 3;
/// A turn at least this sharp is a point (a regular star's turn 144°, a
/// box's 90°).
const POINT_TURN: f64 = 105.0 * PI / 180.0;
/// Points closer than this share of the stroke's diagonal are one (a hook
/// at a point, the end running over the start).
const SAME_POINT: f64 = 0.18;
/// Every point reaches at least this share of the farthest one's distance
/// from the middle.
const MIN_REACH: f64 = 0.55;
/// Nothing of the stroke reaches farther than this many times the
/// farthest point.
const MAX_OVERREACH: f64 = 1.15;
/// Neighboring points round the middle are at least and at most this far
/// apart (a regular star's are 72°).
const GAPS: (f64, f64) = (30.0 * PI / 180.0, 115.0 * PI / 180.0);
/// Between two points the stroke comes this close to the middle, as a
/// share of the points' mean reach (a pentagram's edges pass at 0.31, an
/// outline's inner corners sit at 0.38, a box's edges stay past 0.7).
const DIP: f64 = 0.62;
/// Confidence of a star read this way.
const SCORE: f64 = 0.9;

/// A run of samples read as one point.
#[derive(Clone, Copy, Debug)]
struct Point {
	/// Its first and last sample (cyclic: `first > last` wraps the seam).
	first: usize,
	last:  usize,
	/// The sample farthest out.
	tip:   usize,
}

/// The star a closed stroke draws, read by its points (see the module
/// docs); `None` unless it has exactly five.
pub(super) fn loose(points: &[DVec2]) -> Option<Recognized> {
	let s = cloud::resample(points, SAMPLES);
	let n = s.len();
	if n < 4 * SPAN {
		return None;
	}
	let bounds = DRect::from_points(s.iter().copied())?;
	let diag = bounds.w.hypot(bounds.h);
	let (first, last) = (s[0], s[n - 1]);
	if first.distance(last) > SAME_POINT * diag {
		return None;
	}
	let middle = bounds.center();
	let far = |i: usize| s[i].distance(middle);
	let turn = |i: usize| (s[i] - s[i - SPAN]).angle_to(s[i + SPAN] - s[i]).abs();
	// Sharp turns, each run of them as its sharpest sample; then the ends,
	// where the stroke closes on a point.
	let mut marks: Vec<usize> = Vec::new();
	let mut run: Option<(usize, f64)> = None;
	for i in SPAN..n - SPAN {
		let t = turn(i);
		if t >= POINT_TURN {
			run = match run {
				Some((at, best)) if best >= t => Some((at, best)),
				_ => Some((i, t)),
			};
		} else if let Some((at, _)) = run.take() {
			marks.push(at);
		}
	}
	marks.extend(run.map(|(at, _)| at));
	let reach_of_ends = far(0).max(far(n - 1));
	let farthest = (0..n).map(far).fold(0.0, f64::max);
	if reach_of_ends >= MIN_REACH * farthest {
		marks.insert(0, 0);
		marks.push(n - 1);
	}
	// Marks next to each other and close together are one point, the last
	// and the first too when the stroke closes on one.
	let mut found: Vec<Point> = Vec::new();
	for &i in &marks {
		match found.last_mut() {
			Some(p) if s[p.last].distance(s[i]) <= SAME_POINT * diag => {
				p.last = i;
				if far(i) > far(p.tip) {
					p.tip = i;
				}
			},
			_ => found.push(Point { first: i, last: i, tip: i }),
		}
	}
	if found.len() > 1 {
		let (head, tail) = (found[0], found[found.len() - 1]);
		if s[tail.last].distance(s[head.first]) <= SAME_POINT * diag {
			found.pop();
			let tip = if far(tail.tip) > far(head.tip) {
				tail.tip
			} else {
				head.tip
			};
			found[0] = Point { first: tail.first, last: head.last, tip };
		}
	}
	if found.len() != 5 {
		return None;
	}
	let tips: Vec<DVec2> = found.iter().map(|p| s[p.tip]).collect();
	let center = tips.iter().copied().sum::<DVec2>() / 5.0;
	let reaches: Vec<f64> = tips.iter().map(|t| t.distance(center)).collect();
	let (least, most) = reaches
		.iter()
		.fold((f64::INFINITY, 0.0_f64), |(a, b), &r| (a.min(r), b.max(r)));
	let mean = reaches.iter().sum::<f64>() / 5.0;
	if least < MIN_REACH * most || s.iter().any(|p| p.distance(center) > MAX_OVERREACH * most) {
		return None;
	}
	// Spread round the middle.
	let mut angles: Vec<f64> = tips.iter().map(|t| (*t - center).to_angle()).collect();
	angles.sort_by(f64::total_cmp);
	let spread = (0..5).all(|k| {
		let gap = if k == 4 {
			angles[0] + 2.0 * PI - angles[4]
		} else {
			angles[k + 1] - angles[k]
		};
		(GAPS.0..=GAPS.1).contains(&gap)
	});
	if !spread {
		return None;
	}
	// In toward the middle between each point and the next.
	let dips = (0..5).all(|k| {
		let (from, to) = (found[k].last, found[(k + 1) % 5].first);
		let steps = (to + n - from) % n;
		(0..=steps)
			.map(|j| s[(from + j) % n].distance(center))
			.fold(f64::INFINITY, f64::min)
			<= DIP * mean
	});
	if !dips {
		return None;
	}
	// One point straight up (five-fold mean of the points' directions),
	// upright within MIN_TILT.
	let sum = tips
		.iter()
		.map(|t| DVec2::from_angle(5.0 * (*t - center).to_angle()))
		.sum::<DVec2>();
	let rotation = if sum == DVec2::ZERO {
		0.0
	} else {
		let turn = normalize_angle(sum.to_angle() + FRAC_PI_2) / 5.0;
		if turn.abs() < MIN_TILT { 0.0 } else { turn }
	};
	let back = DVec2::from_angle(-rotation);
	let b = DRect::from_points(tips.iter().map(|&t| back.rotate(t - center)))?;
	Some(Recognized {
		kind: Kind::Geo { form: Form::Star, w: b.w, h: b.h },
		origin: center + DVec2::from_angle(rotation).rotate(b.origin()),
		rotation,
		score: SCORE,
		strokes: 1,
	})
}
