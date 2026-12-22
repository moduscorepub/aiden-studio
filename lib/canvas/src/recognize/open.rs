//! Open figures: square brackets, curly braces and arcs.
//!
//! A bracket or brace is read in the frame of its spine (the stroke's
//! principal axis, upright when nearly so), opening toward local `+x`
//! (where its ends are). Across the spine, as a share of the box's depth,
//! a bracket keeps to the bar (`[`) between its serifs; a brace keeps to
//! its spine halfway in and reaches the far side only at its point, in the
//! middle (`{`). The stroke must also run from one tip to the other and
//! follow the form's outline closely both ways, so an `L`, a `V`, a check
//! mark or a `U` with long legs is neither.
//!
//! Real hands draw braces far looser than that: a long slanted arm, a
//! wobbly spine, a point off center, a hooked foot. A stroke that misses
//! the strict reading is read again in the frame of its chord (start to
//! end: their ends are their tips), against a family of brace outlines
//! (point position, spine depth and arm length on each side, point width),
//! of bracket outlines (square to slightly splayed serifs) and against what
//! else such a stroke could be (a `V` or check mark, an arc, a splayed
//! `U`): it is the brace or bracket that fits it closely and clearly better
//! than anything else.
//!
//! An arc is a stroke that keeps to one circle over between
//! [`ARC_MIN_SWEEP`] and [`ARC_MAX_SWEEP`] of it, turning one way: a
//! parenthesis, or a bow too round for a line.

use std::f64::consts::{FRAC_PI_2, PI};

use aiden_math::DVec2;

use super::{
	CONFIDENCE, FIT_SAMPLES, Kind, MIN_TILT, Recognized, cloud, distance_to, normalize_angle, spaced,
};
use crate::{
	geom::{self, DRect, flatten::Polyline},
	model::Form,
};

/// Points an arc is snapped to.
pub const ARC_POINTS: usize = 5;
/// The least an arc sweeps.
const ARC_MIN_SWEEP: f64 = 50.0 * PI / 180.0;
/// The most an arc sweeps (a `C` beyond it is left alone).
const ARC_MAX_SWEEP: f64 = 190.0 * PI / 180.0;
/// How far (root mean square, share of the radius) an arc's stroke may
/// stray from its circle…
const ARC_MAX_RMS: f64 = 0.035;
/// …and at most this share of the arc's depth (a shallow arc's radius is
/// long).
const ARC_MAX_RMS_DEPTH: f64 = 0.12;
/// How far an arc's stroke may stray from its circle at worst, as a share
/// of the radius…
const ARC_MAX_STRAY: f64 = 0.1;
/// …and of the arc's depth.
const ARC_MAX_STRAY_DEPTH: f64 = 0.3;
/// The most a bracket's or brace's depth may be of its length.
const MAX_DEPTH: f64 = 0.6;
/// The least.
const MIN_DEPTH: f64 = 0.05;
/// How far (share of the box's diagonal) a stroke and a form's outline
/// may stray from each other on average.
const MAX_ERROR: f64 = 0.035;
/// A tilted reading must fit this much better than the upright one.
const TILT_ADVANTAGE: f64 = 0.85;

/// How far (mean, both ways, in the chord frame scaled to a unit box) a
/// loose brace may stray from its best brace outline.
const LOOSE_ERROR: f64 = 0.065;
/// …and how much better than any other reading it must fit.
const LOOSE_ADVANTAGE: f64 = 0.8;
/// The least share of a stroke's extent along its chord the chord spans
/// (a brace's ends are its tips).
const LOOSE_CHORD: f64 = 0.7;
/// How far behind its chord (share of its depth) a loose brace may reach
/// on the open side (hooked tips).
const LOOSE_OVERHANG: f64 = 0.25;
/// Confidence of a loose brace.
const LOOSE_SCORE: f64 = 0.9;

/// The bracket, brace or arc an open stroke draws, if any.
pub(super) fn figure(points: &[DVec2]) -> Option<Recognized> {
	let samples = cloud::resample(points, FIT_SAMPLES);
	bracket_or_brace(&samples)
		.or_else(|| loose_brace(&samples))
		.or_else(|| arc(&samples))
		.filter(|r| r.score >= CONFIDENCE)
}

/// An open stroke in the frame of its chord: `t` along it from the start
/// (`0..1` over the stroke's extent), `d` toward its bulk (`1` at the
/// deepest point, `0` on the chord).
struct Chord {
	/// The samples as `(t, d)`.
	unit: Vec<DVec2>,
	/// Page direction of growing `d`.
	back: DVec2,
}

impl Chord {
	/// The frame of `samples`; `None` unless the stroke runs from one end
	/// of its extent to the other, keeps to one side of its chord and is
	/// as deep as a brace may be for its length.
	fn of(samples: &[DVec2]) -> Option<Self> {
		let (first, last) = (samples[0], samples[samples.len() - 1]);
		let along = (last - first).try_normalize()?;
		let side = along.perp();
		let proj = |p: DVec2| (p - first).dot(along);
		let depth = |p: DVec2| (p - first).dot(side);
		let (lo, hi) = samples
			.iter()
			.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &p| {
				(lo.min(proj(p)), hi.max(proj(p)))
			});
		let (shallow, deep) = samples
			.iter()
			.fold((0.0_f64, 0.0_f64), |(a, b), &p| (a.min(depth(p)), b.max(depth(p))));
		// The bulk is on the side the stroke reaches farther to.
		let (back, reach, over) = if deep >= -shallow {
			(side, deep, -shallow)
		} else {
			(-side, -shallow, deep)
		};
		let length = hi - lo;
		if length <= 0.0
			|| reach <= 0.0
			|| first.distance(last) < LOOSE_CHORD * length
			|| over > LOOSE_OVERHANG * reach
			|| !(MIN_DEPTH..=MAX_DEPTH).contains(&(reach / length))
		{
			return None;
		}
		let unit = samples
			.iter()
			.map(|&p| DVec2::new((proj(p) - lo) / length, (p - first).dot(back) / reach))
			.collect();
		Some(Self { unit, back })
	}

	/// How far the stroke and `outline` (in `(t, d)`) stray from each
	/// other, both ways.
	fn error(&self, outline: &[DVec2]) -> f64 {
		let stroke = Polyline { points: self.unit.clone(), closed: false };
		let outline = Polyline { points: outline.to_vec(), closed: false };
		mutual_distance(&stroke, std::slice::from_ref(&outline))
	}
}

/// A brace in `(t, d)`: from its first tip, an arm curling `a1` along to
/// its spine `s1` deep, on to its point (`1` deep) at `c`, `w` wide, back
/// to its spine `s2` deep and an arm `a2` long to its other tip.
fn brace_outline([c, s1, s2, a1, a2, w]: [f64; 6]) -> Vec<DVec2> {
	let quad = |out: &mut Vec<DVec2>, a: DVec2, k: DVec2, b: DVec2| {
		out.extend((1..=8).map(|i| {
			let t = f64::from(i) / 8.0;
			a * (1.0 - t) * (1.0 - t) + k * 2.0 * t * (1.0 - t) + b * t * t
		}));
	};
	let v = DVec2::new;
	let mut out = vec![v(0.0, 0.0)];
	quad(&mut out, v(0.0, 0.0), v(0.0, s1), v(a1, s1));
	out.push(v(c - w, s1));
	quad(&mut out, v(c - w, s1), v(c, s1), v(c, 1.0));
	quad(&mut out, v(c, 1.0), v(c, s2), v(c + w, s2));
	out.push(v(1.0 - a2, s2));
	quad(&mut out, v(1.0 - a2, s2), v(1.0, s2), v(1.0, 0.0));
	out
}

/// Brackets in `(t, d)`: serifs from the tips straight or slightly splayed
/// back to the bar.
fn bracket_outlines() -> impl Iterator<Item = Vec<DVec2>> {
	[0.0, 0.04, 0.1].into_iter().map(|e| {
		vec![DVec2::new(0.0, 0.0), DVec2::new(e, 1.0), DVec2::new(1.0 - e, 1.0), DVec2::new(1.0, 0.0)]
	})
}

/// What else a stroke read in its chord frame could be: `V`s and check
/// marks (a point anywhere along), arcs and splayed `U`s.
fn rivals() -> impl Iterator<Item = Vec<DVec2>> {
	let v = DVec2::new;
	let chevrons =
		(1..=19).map(move |i| vec![v(0.0, 0.0), v(f64::from(i) * 0.05, 1.0), v(1.0, 0.0)]);
	let arcs = [false, true].into_iter().map(move |round| {
		(0..=32)
			.map(|i| {
				let t = f64::from(i) / 32.0;
				let x = 2.0 * t - 1.0;
				v(
					t,
					if round {
						(1.0 - x * x).max(0.0).sqrt()
					} else {
						1.0 - x * x
					},
				)
			})
			.collect()
	});
	let boxes = [0.2, 0.3]
		.into_iter()
		.map(move |e| vec![v(0.0, 0.0), v(e, 1.0), v(1.0 - e, 1.0), v(1.0, 0.0)]);
	chevrons.chain(arcs).chain(boxes)
}

/// The brace outline that fits the chord-framed stroke best: the best of a
/// coarse grid, refined one parameter at a time; with its error.
fn best_brace(chord: &Chord) -> f64 {
	let error = |p: [f64; 6]| chord.error(&brace_outline(p));
	let mut best = ([0.5, 0.45, 0.45, 0.12, 0.12, 0.12], f64::INFINITY);
	for c in [0.35, 0.43, 0.5, 0.57, 0.65] {
		for s in [0.3, 0.45, 0.6] {
			for a in [0.05, 0.12, 0.22] {
				for w in [0.06, 0.12, 0.2] {
					let p = [c, s, s, a, a, w];
					let e = error(p);
					if e < best.1 {
						best = (p, e);
					}
				}
			}
		}
	}
	// Limits per parameter; steps finer and finer, each taken while it
	// helps (a few times at most).
	let limits = [(0.25, 0.75), (0.15, 0.8), (0.15, 0.8), (0.02, 0.35), (0.02, 0.35), (0.03, 0.25)];
	for step in [0.08, 0.04, 0.02] {
		for _ in 0..8 {
			let mut moved = false;
			for (i, &(lo, hi)) in limits.iter().enumerate() {
				for dir in [-1.0, 1.0] {
					let mut p = best.0;
					p[i] = (p[i] + dir * step).clamp(lo, hi);
					let e = error(p);
					if e < best.1 {
						best = (p, e);
						moved = true;
					}
				}
			}
			if !moved {
				break;
			}
		}
	}
	best.1
}

/// A brace or bracket drawn the way hands draw them, read in its chord
/// frame (see the module docs), as a box opening toward its tips.
fn loose_brace(samples: &[DVec2]) -> Option<Recognized> {
	let chord = Chord::of(samples)?;
	let least = |outlines: &mut dyn Iterator<Item = Vec<DVec2>>| {
		outlines
			.map(|outline| chord.error(&outline))
			.fold(f64::INFINITY, f64::min)
	};
	let brace = best_brace(&chord);
	let bracket = least(&mut bracket_outlines());
	let rival = least(&mut rivals());
	let (form, error, other) = if brace <= bracket {
		(Form::Brace, brace, bracket.min(rival))
	} else {
		(Form::Bracket, bracket, brace.min(rival))
	};
	if error > LOOSE_ERROR || error > LOOSE_ADVANTAGE * other {
		return None;
	}
	// Local +x opens toward the tips (a brace or bracket is the same either
	// way along); nearly upright stays upright.
	let tilted = (-chord.back).to_angle();
	let upright = FRAC_PI_2 * (tilted / FRAC_PI_2).round();
	let rotation = if normalize_angle(tilted - upright).abs() < MIN_TILT {
		normalize_angle(upright)
	} else {
		tilted
	};
	let open = DVec2::from_angle(rotation);
	let local = |p: DVec2| DVec2::new(p.dot(open), p.dot(open.perp()));
	let b = DRect::from_points(samples.iter().map(|&p| local(p)))?;
	let origin = open * b.x + open.perp() * b.y;
	Some(Recognized {
		kind: Kind::Geo { form, w: b.w, h: b.h },
		origin,
		rotation,
		score: LOOSE_SCORE,
		strokes: 1,
	})
}

/// A box an open form was fitted in.
#[derive(Clone, Copy, Debug)]
struct Fit {
	form:     Form,
	rotation: f64,
	origin:   DVec2,
	w:        f64,
	h:        f64,
	/// Mean distance between the stroke and the outline, both ways.
	error:    f64,
}

fn bracket_or_brace(samples: &[DVec2]) -> Option<Recognized> {
	let center = samples.iter().copied().sum::<DVec2>() / samples.len() as f64;
	let spine = principal_axis(samples, center)?;
	// Open toward the stroke's ends: away from its bulk.
	let ends = (samples[0] + samples[samples.len() - 1]) * 0.5 - center;
	let mut open = spine.perp();
	if ends.dot(open) < 0.0 {
		open = -open;
	}
	let tilted = open.to_angle();
	let upright = FRAC_PI_2 * (tilted / FRAC_PI_2).round();
	let fits = |rotation: f64| {
		[Form::Bracket, Form::Brace]
			.into_iter()
			.filter_map(move |form| fit(samples, center, form, rotation))
	};
	let best = |rotation| fits(rotation).min_by(|a, b| a.error.total_cmp(&b.error));
	let upright_fit = best(normalize_angle(upright));
	let tilted_fit = (normalize_angle(tilted - upright).abs() >= MIN_TILT)
		.then(|| best(tilted))
		.flatten();
	let chosen = match (upright_fit, tilted_fit) {
		(Some(u), Some(t)) => {
			if t.error < u.error * TILT_ADVANTAGE {
				t
			} else {
				u
			}
		},
		(u, t) => u.or(t)?,
	};
	let diag = chosen.w.hypot(chosen.h);
	Some(Recognized {
		kind:     Kind::Geo { form: chosen.form, w: chosen.w, h: chosen.h },
		origin:   chosen.origin,
		rotation: chosen.rotation,
		score:    (0.98 - 4.0 * chosen.error / diag).min(0.95),
		strokes:  1,
	})
}

/// The direction of the points' greatest spread about `center`.
fn principal_axis(points: &[DVec2], center: DVec2) -> Option<DVec2> {
	let (xx, xy, yy) = points.iter().fold((0.0, 0.0, 0.0), |(xx, xy, yy), &p| {
		let d = p - center;
		(xx + d.x * d.x, xy + d.x * d.y, yy + d.y * d.y)
	});
	if xx + yy == 0.0 {
		return None;
	}
	Some(DVec2::from_angle(0.5 * (2.0 * xy).atan2(xx - yy)))
}

/// `form` fitted in the box around `samples` turned by `rotation` (its
/// local `+x`, where it opens) about `center`; `None` unless the stroke has
/// the form's proportions and profile and follows its outline.
fn fit(samples: &[DVec2], center: DVec2, form: Form, rotation: f64) -> Option<Fit> {
	let back = DVec2::from_angle(-rotation);
	let local: Vec<DVec2> = samples.iter().map(|&p| back.rotate(p - center)).collect();
	let b = DRect::from_points(local.iter().copied())?;
	if b.h < 8.0 || !(MIN_DEPTH..=MAX_DEPTH).contains(&(b.w / b.h)) {
		return None;
	}
	// Normalized: 0 at the back of the box, 1 where it opens; 0..1 along.
	let unit: Vec<DVec2> = local
		.iter()
		.map(|&p| (p - b.origin()) / DVec2::from(b.size()))
		.collect();
	if !runs_tip_to_tip(&unit) || !profile(&unit, form, b.w / b.h) {
		return None;
	}
	let outline = geom::form_contours(form, b.w, b.h);
	let stroke = Polyline { points: local.iter().map(|&p| p - b.origin()).collect(), closed: false };
	let error = mutual_distance(&stroke, &outline);
	if error > MAX_ERROR * b.w.hypot(b.h) {
		return None;
	}
	let origin = center + DVec2::from_angle(rotation).rotate(b.origin());
	Some(Fit { form, rotation, origin, w: b.w, h: b.h, error })
}

/// Whether the stroke starts at one tip (open side, one end) and ends at
/// the other.
fn runs_tip_to_tip(unit: &[DVec2]) -> bool {
	let (first, last) = (unit[0], unit[unit.len() - 1]);
	let tip = |p: DVec2, end: f64| p.x >= 0.6 && (p.y - end).abs() <= 0.15;
	(tip(first, 0.0) && tip(last, 1.0)) || (tip(first, 1.0) && tip(last, 0.0))
}

/// Whether the normalized stroke keeps to `form`'s profile across its
/// spine, in a box `aspect` (depth over length) deep.
fn profile(unit: &[DVec2], form: Form, aspect: f64) -> bool {
	let depths = |lo: f64, hi: f64| {
		unit
			.iter()
			.filter(move |p| (lo..=hi).contains(&p.y))
			.map(|p| p.x)
	};
	match form {
		// The bar along the back between the serifs.
		Form::Bracket => depths(0.18, 0.82).all(|x| x <= 0.3),
		// The spine halfway in on both halves, running along (a `V` slants
		// across), the point in the middle. In a thin brace a hand's tremor
		// tilts the spine by much of its depth, but by little of its length
		// (a `V` as thin as that allows is a line).
		Form::Brace => {
			let tilt = (0.12 / aspect).max(1.0);
			let spine = |lo: f64, hi: f64| {
				let band: Vec<DVec2> = unit
					.iter()
					.copied()
					.filter(|p| (lo..=hi).contains(&p.y))
					.collect();
				let (min, max) = band
					.iter()
					.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.x), b.max(p.x)));
				band.len() >= 3
					&& min >= 0.15
					&& max <= 0.85
					&& max - min <= 0.35
					&& slope(&band).abs() <= tilt
			};
			let point = unit
				.iter()
				.min_by(|a, b| a.x.total_cmp(&b.x))
				.is_some_and(|p| (0.35..=0.65).contains(&p.y));
			spine(0.18, 0.34) && spine(0.66, 0.82) && point
		},
		_ => false,
	}
}

/// How fast the points' depth changes along the spine (least squares,
/// `dx/dy`).
fn slope(points: &[DVec2]) -> f64 {
	let mean = points.iter().copied().sum::<DVec2>() / points.len().max(1) as f64;
	let (xy, yy) = points.iter().fold((0.0, 0.0), |(xy, yy), &p| {
		let d = p - mean;
		(xy + d.x * d.y, yy + d.y * d.y)
	});
	if yy == 0.0 { 0.0 } else { xy / yy }
}

/// The mean distance from the stroke to the outline and from the outline
/// to the stroke, averaged: small only when each covers the other.
pub(super) fn mutual_distance(stroke: &Polyline, outline: &[Polyline]) -> f64 {
	let along = spaced(std::slice::from_ref(stroke), FIT_SAMPLES);
	let to_outline =
		along.iter().map(|&p| distance_to(p, outline)).sum::<f64>() / along.len().max(1) as f64;
	let missed = spaced(outline, FIT_SAMPLES);
	let to_stroke =
		missed.iter().map(|&p| stroke.distance(p)).sum::<f64>() / missed.len().max(1) as f64;
	f64::midpoint(to_outline, to_stroke)
}

/// A stroke keeping to one circle, turning one way, as the arc of that
/// circle between its ends.
fn arc(samples: &[DVec2]) -> Option<Recognized> {
	let (center, radius) = circle(samples)?;
	let span = samples[0].distance(samples[samples.len() - 1]);
	if radius > 4.0 * span.max(1.0) || radius < 4.0 {
		return None;
	}
	let strays = samples
		.iter()
		.map(|p| (p.distance(center) - radius).abs() / radius);
	let rms = (strays.clone().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt();
	let stray = strays.fold(0.0, f64::max);
	if rms > ARC_MAX_RMS || stray > ARC_MAX_STRAY {
		return None;
	}
	// The angle swept, step by step; every step turns the same way.
	let angle = |p: DVec2| (p - center).to_angle();
	let steps: Vec<f64> = samples
		.array_windows()
		.map(|&[a, b]| normalize_angle(angle(b) - angle(a)))
		.collect();
	let sweep: f64 = steps.iter().sum();
	let backwards: f64 = steps
		.iter()
		.filter(|s| s.signum() != sweep.signum())
		.map(|s| s.abs())
		.sum();
	if !(ARC_MIN_SWEEP..=ARC_MAX_SWEEP).contains(&sweep.abs()) || backwards > 0.05 * sweep.abs() {
		return None;
	}
	// The arc's depth over its radius: from its chord to its middle.
	let depth = 1.0 - (sweep.abs().min(PI) * 0.5).cos();
	if rms > ARC_MAX_RMS_DEPTH * depth || stray > ARC_MAX_STRAY_DEPTH * depth {
		return None;
	}
	let start = angle(samples[0]);
	let at = |i: usize| {
		center + DVec2::from_angle(start + sweep * i as f64 / (ARC_POINTS - 1) as f64) * radius
	};
	let origin = at(0);
	let points = std::array::from_fn(|i| at(i) - origin);
	Some(Recognized {
		kind: Kind::Curve { points },
		origin,
		rotation: 0.0,
		score: (0.97 - rms * 2.0).min(0.95),
		strokes: 1,
	})
}

/// The circle nearest the points (least squares, Kåsa): center and radius.
fn circle(points: &[DVec2]) -> Option<(DVec2, f64)> {
	let n = points.len() as f64;
	let mean = points.iter().copied().sum::<DVec2>() / n;
	let (mut suu, mut suv, mut svv, mut suuu, mut svvv, mut suvv, mut svuu) =
		(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
	for &p in points {
		let d = p - mean;
		let (u, v) = (d.x, d.y);
		suu += u * u;
		suv += u * v;
		svv += v * v;
		suuu += u * u * u;
		svvv += v * v * v;
		suvv += u * v * v;
		svuu += v * u * u;
	}
	let det = suu.mul_add(svv, -(suv * suv));
	if det.abs() < 1e-9 {
		return None;
	}
	let (bu, bv) = (f64::midpoint(suuu, suvv), f64::midpoint(svvv, svuu));
	let uc = (bu * svv - bv * suv) / det;
	let vc = (bv * suu - bu * suv) / det;
	let radius = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
	radius
		.is_finite()
		.then_some((mean + DVec2::new(uc, vc), radius))
}
