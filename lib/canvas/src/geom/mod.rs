//! Pure geometry per shape kind, in the shape's local space.
//!
//! Everything here is a function of one [`Shape`] record (and the
//! document's [`Look`]): the renderer, the SVG exporter, hit testing and
//! snapping all read the same [`Outline`]s, frames and routes, so what is
//! drawn is what is hit.

pub use aiden_math::DRect;
use aiden_math::DVec2;

use crate::model::{Bind, Color, Dash, Form, Look, Shape};

mod arrow;
pub mod flatten;
mod shape;
pub mod sketch;
#[cfg(test)]
mod tests;

pub use arrow::{
	arrow_label_at, bend_handle, bend_to, default_bend, elbow_axes, follow, head_size, label_along,
	label_box, line_midpoints, line_path, line_points, route, vertical_elbow,
};
pub use shape::Skeleton;
use shape::ellipse_path;

/// The highlighter's group opacity ([`Outline::alpha`] of highlighter ink;
/// the wet stroke composites with it too).
pub const HIGHLIGHTER_ALPHA: f32 = 0.38;

/// The distance between a pattern fill's hatching lines, local units
/// (across them).
pub const HATCH_GAP: f64 = 6.0;
/// A pattern fill's hatching line width, local units.
pub const HATCH_WIDTH: f32 = 1.25;

/// One soft shadow under a sticky note, in page units.
///
/// Its offset down, its blur (a CSS blur radius; the Gaussian's sigma is
/// half of it), how much smaller than the note it is, and its black's
/// opacity over the light and the dark page (a shadow darkens a share of
/// what it falls on, so the dark page needs more to show it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lift {
	/// Offset down.
	pub dy:     f64,
	/// Blur radius.
	pub blur:   f64,
	/// Spread (negative: smaller than the note).
	pub spread: f64,
	/// Opacity over the light and the dark page.
	pub alpha:  [f32; 2],
}

/// A sticky note's shadows, back to front: a wide soft one that lifts it
/// off the page and a tight contact one along its lower edge.
pub const NOTE_LIFT: [Lift; 2] =
	[Lift { dy: 7.0, blur: 18.0, spread: -5.0, alpha: [0.16, 0.42] }, Lift {
		dy:     1.0,
		blur:   2.5,
		spread: 0.0,
		alpha:  [0.12, 0.45],
	}];

/// How far a note's shadows reach past its box, page units (three sigmas
/// of the widest, plus its offset).
pub const NOTE_LIFT_REACH: f64 = 7.0 + 18.0 * 1.5 - 5.0;

/// One path element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum El {
	/// Start a contour.
	Move(DVec2),
	/// A straight segment.
	Line(DVec2),
	/// A quadratic Bézier: control, end.
	Quad(DVec2, DVec2),
	/// A cubic Bézier: two controls, end.
	Cubic(DVec2, DVec2, DVec2),
	/// Close the contour.
	Close,
}

/// A vector path in a shape's local units; the renderer turns it into a
/// shared retained outline, the SVG exporter into path data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
	/// The elements, in order.
	pub els: Vec<El>,
}

impl Path {
	/// Starts a contour at `p`.
	pub fn move_to(&mut self, p: DVec2) -> &mut Self {
		self.els.push(El::Move(p));
		self
	}

	/// A segment to `p`.
	pub fn line_to(&mut self, p: DVec2) -> &mut Self {
		self.els.push(El::Line(p));
		self
	}

	/// A quadratic to `p` through control `c`.
	pub fn quad_to(&mut self, c: DVec2, p: DVec2) -> &mut Self {
		self.els.push(El::Quad(c, p));
		self
	}

	/// A cubic to `p` through controls `c1`, `c2`.
	pub fn cubic_to(&mut self, c1: DVec2, c2: DVec2, p: DVec2) -> &mut Self {
		self.els.push(El::Cubic(c1, c2, p));
		self
	}

	/// Closes the contour.
	pub fn close(&mut self) -> &mut Self {
		self.els.push(El::Close);
		self
	}

	/// A polyline through `points`, closed when asked.
	#[must_use]
	pub fn polyline(points: &[DVec2], closed: bool) -> Self {
		let mut path = Self { els: Vec::with_capacity(points.len() + 1) };
		for (i, &p) in points.iter().enumerate() {
			path
				.els
				.push(if i == 0 { El::Move(p) } else { El::Line(p) });
		}
		if closed && !points.is_empty() {
			path.els.push(El::Close);
		}
		path
	}

	/// Whether there is nothing to draw.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.els.is_empty()
	}

	/// Bounds of every point and control point; `None` when empty.
	#[must_use]
	pub fn bounds(&self) -> Option<DRect> {
		DRect::from_points(self.els.iter().flat_map(|el| {
			let points: [Option<DVec2>; 3] = match *el {
				El::Move(p) | El::Line(p) => [Some(p), None, None],
				El::Quad(c, p) => [Some(c), Some(p), None],
				El::Cubic(a, b, p) => [Some(a), Some(b), Some(p)],
				El::Close => [None; 3],
			};
			points.into_iter().flatten()
		}))
	}
}

/// How a part ends its open contours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cap {
	/// Square at the end point.
	Butt,
	/// A half disc (joins are round too).
	#[default]
	Round,
}

/// How one [`Part`] is painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
	/// Fill the path (nonzero winding).
	Fill(Color),
	/// Fill the path as a sticky note's paper in the color
	/// ([`crate::theme::Theme::note`]: a soft pastel of it per theme).
	Note(Color),
	/// Fill the path with a faint tint of the fill color over the paper
	/// ([`crate::theme::Theme::faint`]): the ground of a pattern fill.
	Tint(Color),
	/// Hatch the path's inside (nonzero) in the fill color: [`HATCH_WIDTH`]
	/// lines [`HATCH_GAP`] apart along `x + y = k·HATCH_GAP·√2`, local
	/// ([`hatch`]); the SVG export paints them as a `<pattern>` tile.
	Hatch(Color),
	/// Stroke the path.
	Stroke {
		/// Color.
		color: Color,
		/// Width in local units.
		width: f32,
		/// Dash pattern (scaled by `width`).
		dash:  Dash,
		/// Caps and joins.
		cap:   Cap,
	},
}

/// How a shape composites over what is under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
	/// Over.
	#[default]
	Normal,
	/// Multiply (highlighter ink; screen in dark themes).
	Multiply,
}

/// One painted piece of a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
	/// The geometry, local.
	pub path:  Path,
	/// How it is painted.
	pub paint: Paint,
}

/// Everything a shape paints except its text, back to front, local.
///
/// The parts composite as one group: `alpha` and `blend` apply to the
/// group, so overlapping parts of one translucent shape do not darken
/// each other.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
	/// The parts, back to front.
	pub parts: Vec<Part>,
	/// Group opacity on top of the shape's own (the highlighter's 0.38).
	pub alpha: f32,
	/// Group blend.
	pub blend: Blend,
}

/// Where a point hit a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hit {
	/// On the outline or stroke (within the tolerance).
	Edge,
	/// Inside a filled or labelled area.
	Inside,
}

/// The shape's geometric box, local, without stroke width: what selection
/// chrome, snapping and alignment use. Empty for groups (their frame is
/// their children's).
#[must_use]
pub fn frame(shape: &Shape) -> DRect {
	shape::frame(shape)
}

/// Everything the shape may paint, local: the frame grown by stroke widths,
/// arrowheads, ink width and arrow labels. Used for culling and the spatial
/// index, so it may be loose but never too small.
#[must_use]
pub fn bounds(shape: &Shape) -> DRect {
	shape::bounds(shape)
}

/// The shape's painted parts in `look`.
#[must_use]
pub fn outline(shape: &Shape, look: Look) -> Outline {
	shape::outline(shape, look)
}

/// The segments of a [`Paint::Hatch`] part over `path`, as one path to
/// stroke [`HATCH_WIDTH`] wide with butt caps.
///
/// They are its inside (nonzero, open contours closed) crossed by the
/// hatching lines. The lines are anchored at the local origin, so every
/// shape's hatching (and the SVG export's pattern tile) lies on the same
/// lines.
#[must_use]
pub fn hatch(path: &Path) -> Path {
	flatten::hatch(path, HATCH_GAP, 0.1)
}

/// The local box a shape's label or text lays out in (inside its padding);
/// `None` for kinds without text.
#[must_use]
pub fn text_box(shape: &Shape) -> Option<DRect> {
	shape::text_box(shape)
}

/// The width over height of `form`'s perfect box: a square, circle or 1:1
/// diamond, a regular triangle, hexagon or star; `None` for forms with no
/// such proportion.
#[must_use]
pub fn perfect_aspect(form: Form) -> Option<f64> {
	shape::perfect_aspect(form)
}

/// Sizes a labelled shape (a closed box form or a polygon) to its label:
/// the size it was given (its extent less `grown`) plus what the label
/// needs, the difference kept in `grown` (tldraw's `growY`).
///
/// Its label box becomes at least two font sizes wide and as tall as
/// `height(w)`, the label's laid-out height wrapped at width `w`. Boxy forms
/// and polygons grow down and right (their drawn top-left stays); ellipses,
/// diamonds, triangles, hexagons and stars keep their proportion, growing
/// from the middle of their top. As the label gets shorter the shape
/// shrinks back the same way, never below the size it was given; an empty
/// label leaves it at that size. Other kinds are left alone. Whether it
/// changed.
///
/// Labels grow their shape instead of shrinking their text: hosts call this
/// with their text measurer when a label or its style changes.
pub fn fit_label(shape: &mut Shape, height: &mut dyn FnMut(f64) -> f64) -> bool {
	shape::fit_label(shape, height)
}

/// A [`Form`]'s painted geometry in its `w`×`h` box, flattened: its outline
/// (open for the open forms), then a cylinder's rim.
#[must_use]
pub fn form_contours(form: Form, w: f64, h: f64) -> Vec<flatten::Polyline> {
	shape::form_contours(form, w, h)
}

/// The `w`×`h` box with corners rounded by `radius`, flattened (a
/// [`Form::Pill`] rounds by half its shorter side).
#[must_use]
pub fn rounded_contours(w: f64, h: f64, radius: f64) -> Vec<flatten::Polyline> {
	flatten::flatten(&shape::rounded_path(w, h, radius), 0.1)
}

/// Whether arrows may attach to the shape.
#[must_use]
pub const fn can_bind(shape: &Shape) -> bool {
	shape::can_bind(shape)
}

/// The normalized anchor of local point `p` on `target`, snapped to the
/// center within a screen-sized zone around it (`zoom`).
#[must_use]
pub fn anchor_at(target: &Shape, p: DVec2, zoom: f64) -> DVec2 {
	shape::anchor_at(target, p, zoom)
}

/// Where a bound arrow end sits on `target`, local to the target.
///
/// The anchor itself when precise, else `gap` off the outline where the
/// line from `toward` (target-local) to the anchor first meets it (at most
/// half the way to `toward`); the anchor when `toward` is inside.
#[must_use]
pub fn bind_point(target: &Shape, bind: &Bind, toward: DVec2, gap: f64) -> DVec2 {
	shape::bind_point(target, bind, toward, gap)
}

/// The gap an arrow `width` wide keeps between its imprecisely bound end
/// and `target`'s outline: a little air beyond half of both strokes, so a
/// head never sits on the shape's border.
#[must_use]
pub fn bind_gap(target: &Shape, width: f32) -> f64 {
	shape::bind_gap(target, width)
}
