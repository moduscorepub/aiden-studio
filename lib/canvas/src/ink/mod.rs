//! Pressure strokes: the outline of an [`Ink`] shape and the live stroke
//! while it is drawn.
//!
//! The outline is perfect-freehand's (1.2.3, ported in `freehand`), drawn
//! as a smooth path, or a fountain pen's nib swept along the line. [`params`]
//! gives a new stroke's options per input and [`Brush`] (pen, monoline,
//! fountain pen), [`PenPressure`] smooths a pen's pressure, and [`Drawing`]
//! builds the stroke being drawn: its wet outline in cached chunks while it
//! grows, and the finished [`Ink`]. [`cut`] is what the partial eraser leaves
//! of a stroke.

mod cut;
mod freehand;
mod presets;
mod stroke;

use aiden_math::DVec2;

use self::freehand::Opts;
pub use self::{
	cut::cut,
	presets::{
		Brush, HIGHLIGHTER_SCALE, Input, Params, PenPressure, curve, params, rebrush, streamline_for,
	},
	stroke::{Drawing, Sample},
};
use crate::{
	geom::{DRect, Path},
	model::{Ink, Pen, Pressure},
};

/// The stroke's filled outline (nonzero), local.
///
/// Perfect-freehand over its points with its size, thinning, smoothing,
/// streamline and easing. A pen scribble within a few sizes (a tap, the
/// dot of an i drawn as a loop) is a round disc covering it. A loop
/// ([`ring`]) is a band with no ends: its two rails, each closed around it.
#[must_use]
pub fn outline(ink: &Ink) -> Path {
	let opts = Opts::of(ink);
	if let Some(disc) = disc(ink, &opts) {
		return freehand::smooth(&disc);
	}
	let points = freehand::stroke_points(&ink.points, &opts);
	// Not a disc, so closed pen ink is a loop ([`loops`]).
	if ink.closed && ink.pen == Pen::Ink && points.len() >= 3 {
		let [left, mut right] = freehand::loop_rails(&points, &opts);
		// One rail runs back, so the band between them winds once and the
		// inside of the loop not at all.
		right.reverse();
		let mut path = freehand::smooth(&left);
		path.els.extend(freehand::smooth(&right).els);
		return path;
	}
	freehand::smooth(&freehand::outline_points(&points, &opts))
}

/// Whether `ink` is drawn as a loop: closed, pen ink (the highlighter's
/// never close) and not a scribble's disc.
fn loops(ink: &Ink) -> bool {
	ink.closed && ink.pen == Pen::Ink && disc(ink, &Opts::of(ink)).is_none()
}

/// The center line of a stroke drawn as a loop, closing back to its first
/// point: what its fill fills and what hit tests measure; `None` for an
/// open stroke.
#[must_use]
pub fn ring(ink: &Ink) -> Option<Vec<DVec2>> {
	let line = centerline(ink);
	(loops(ink) && line.len() >= 3).then_some(line)
}

/// Whether a pen stroke drawn at `zoom` ends close enough to where it began
/// to close into a loop.
///
/// tldraw's rule: longer than four sizes, its ends within
/// `6 + 2·√(0.8·size)` page units, more when zoomed far out
/// (`100 / (1 + (zoom / 0.18)³)`). The highlighter's never close, nor does
/// a scribble (it is drawn as a disc).
#[must_use]
pub fn closes(ink: &Ink, zoom: f64) -> bool {
	let (Some(first), Some(last)) = (ink.points.first(), ink.points.last()) else {
		return false;
	};
	if ink.pen != Pen::Ink || ink.points.len() < 3 {
		return false;
	}
	let pos = |p: &crate::model::InkPoint| DVec2::new(f64::from(p.x), f64::from(p.y));
	let size = f64::from(ink.size);
	let length: f64 = ink
		.points
		.array_windows()
		.map(|[a, b]| pos(a).distance(pos(b)))
		.sum();
	let reach = 6.0 + 2.0 * (size * 0.8).sqrt() + 100.0 / (1.0 + (zoom / 0.18).powi(3));
	let gap = pos(first).distance(pos(last));
	gap > 0.0 && length > size * 4.0 && gap < reach && disc(ink, &Opts::of(ink)).is_none()
}

/// The disc pen stroke `ink` draws instead of its outline, when it is a
/// scribble (the highlighter's never are).
fn disc(ink: &Ink, opts: &Opts) -> Option<Vec<DVec2>> {
	if ink.pen != Pen::Ink {
		return None;
	}
	let scribble = freehand::scribble(ink.points.iter().copied(), opts)?;
	Some(freehand::disc(scribble, f64::from(presets::nominal(ink.pressure)), opts))
}

/// The stroke's smoothed center line, local: what zoomed-out views draw
/// instead of the outline once it is thinner than a device pixel or two,
/// and what hit tests measure against.
#[must_use]
pub fn centerline(ink: &Ink) -> Vec<DVec2> {
	let opts = Opts::of(ink);
	let points = freehand::stroke_points(&ink.points, &opts);
	chaikin(points.iter().map(|p| p.point), points.len())
}

/// The stroke's typical radius, local: at its mean pressure (half pressure
/// when simulated).
#[must_use]
pub fn radius(ink: &Ink) -> f64 {
	let pressure = match ink.pressure {
		Pressure::Real if !ink.points.is_empty() => {
			ink.points
				.iter()
				.map(|p| f64::from(p.pressure))
				.sum::<f64>()
				/ ink.points.len() as f64
		},
		_ => 0.5,
	};
	Opts::of(ink).radius_at(pressure.clamp(0.0, 1.0))
}

/// Local bounds of everything the stroke paints.
#[must_use]
pub fn bounds(ink: &Ink) -> DRect {
	let opts = Opts::of(ink);
	if let Some(disc) = disc(ink, &opts) {
		return DRect::from_points(disc).unwrap_or_default();
	}
	let points = ink
		.points
		.iter()
		.map(|p| DVec2::new(f64::from(p.x), f64::from(p.y)));
	DRect::from_points(points).map_or_default(|r| r.outset(opts.max_radius()))
}

/// One endpoint-preserving Chaikin pass: cuts every corner at a quarter and
/// three quarters of its segments, rounding per-sample tremor.
fn chaikin(points: impl Iterator<Item = DVec2>, n: usize) -> Vec<DVec2> {
	if n <= 2 {
		return points.collect();
	}
	let mut out = Vec::with_capacity(2 * n);
	let mut prev = None;
	for p in points {
		match prev {
			None => out.push(p),
			Some(q) => {
				out.push(q * 0.75 + p * 0.25);
				out.push(q * 0.25 + p * 0.75);
			},
		}
		prev = Some(p);
	}
	out.extend(prev);
	out
}

#[cfg(test)]
mod tests;
