//! The transient chrome the editor shows over the document: selection,
//! handles, guides, the stroke being drawn, previews and readouts.
//!
//! The editor fills an [`Overlay`] each frame; the renderer draws it above the
//! shapes. Page coordinates unless a field says otherwise.

use std::sync::Arc;

use aiden_math::{DAffine2, DVec2, Vec2};

use crate::{
	geom::{DRect, Path},
	model::{Color, Id, Pen, Shape},
	render::HANDLE,
};

/// What to draw over the document this frame.
#[derive(Clone, Debug, Default)]
pub struct Overlay {
	/// The selection's box and handles.
	pub selection: Option<Selection>,
	/// Shapes outlined as selected (each one's own frame, under the box).
	pub selected:  Vec<Id>,
	/// The shape under the pointer, outlined.
	pub hover:     Option<Id>,
	/// The shapes arrow ends would attach to, highlighted.
	pub targets:   Vec<Id>,
	/// A marquee being dragged.
	pub marquee:   Option<DRect>,
	/// A lasso being drawn (closed for display).
	pub lasso:     Vec<DVec2>,
	/// Snap guides.
	pub guides:    Vec<Guide>,
	/// The stroke being drawn.
	pub wet:       Option<Wet>,
	/// How far the stroke being drawn is faded, `0..=1`: a held stroke
	/// fades under the ghost of the figure it is about to become.
	pub wet_fade:  f32,
	/// Shapes not to draw from the document (the one being edited as text,
	/// those under a live gesture drawn from `previews`).
	pub hidden:    Vec<Id>,
	/// Shapes drawn faded (the eraser's victims, at 0.3).
	pub faded:     Vec<Id>,
	/// Shapes drawn that are not (yet) in the document: a recognition ghost,
	/// a polygon or curve draft, a shape being created.
	pub previews:  Vec<Preview>,
	/// Shapes drawn in the world at the paint depth of a document shape
	/// they stand in for (the pieces the partial eraser leaves of a hidden
	/// stroke), so what lies above it stays above.
	pub inplace:   Vec<InPlace>,
	/// The pointer's tool preview: the eraser's circle, or the nib a
	/// hovering pen or mouse would draw with.
	pub tip:       Option<Tip>,
	/// A hovering pen's shadow on the paper, under the tip.
	pub shadow:    Option<Shadow>,
	/// A shape is painted under the hovering pointer's landing point: its
	/// dot draws in the paper's color so it reads on ink of its own color.
	pub inked:     bool,
	/// A hold-to-snap progress arc at a page point, `0..=1`.
	pub progress:  Option<(DVec2, f32)>,
	/// A readout pill (size while resizing, angle while rotating).
	pub pill:      Option<Pill>,
	/// The laser pointer's fading trail and dot.
	pub laser:     Laser,
	/// Crop mode's box and handles (the selection box gives way to it).
	pub crop:      Option<CropBox>,
}

/// An image's crop box in crop mode, with its corner and edge handles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropBox {
	/// Corners, page, clockwise from the image's own top-left.
	pub corners: [DVec2; 4],
	/// The handles are finger-sized (the last press was a finger or pen).
	pub coarse:  bool,
}

/// The laser pointer: never part of the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laser {
	/// Every trail's points, oldest first, trails one after another.
	pub points: Vec<LaserPoint>,
	/// Where each trail ends in `points` (exclusive), in order.
	pub runs:   Vec<usize>,
	/// The pointer's dot, view px (it stays under a still pointer as the
	/// camera moves; `None` while the pointer is elsewhere).
	pub dot:    Option<DVec2>,
}

/// One point of a laser trail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaserPoint {
	/// Where, page.
	pub at:   DVec2,
	/// How much of it is left, `0..=1`: opacity and width as it fades.
	pub fade: f32,
}

/// The selection box: four page corners (clockwise from the box's own
/// top-left, so rotated selections stay rotated) and which handles show.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
	/// Corners, page.
	pub corners:  [DVec2; 4],
	/// Show the resize handles (those its size leaves room for:
	/// [`Selection::handles`]).
	pub resize:   bool,
	/// A lone text box: no top or bottom handles, and its side handles
	/// (drawn as bars) rewrap it.
	pub wrap:     bool,
	/// Show the rotate handle.
	pub rotate:   bool,
	/// Arrow/line ends with their handles, page (two, or none).
	pub ends:     Option<[DVec2; 2]>,
	/// A curve or elbow arrow's bend handle, page.
	pub bend:     Option<DVec2>,
	/// A line's points between its ends, page, each with a handle.
	pub vertices: Vec<DVec2>,
	/// A line's "add" handles, page, one per span in order (`None` where
	/// the span is too short on screen to hold one): dragging one inserts
	/// a point there.
	pub adds:     Vec<Option<DVec2>>,
	/// A lone sticky note: a `+` beside each edge's middle makes the note
	/// next to it ([`crate::render::clone_handles`]); those middles hold no
	/// resize or rotate handles.
	pub clones:   bool,
}

/// A box under this many CSS px on an axis is tiny there: two corner
/// handles at most, no edge targets.
const TINY: f64 = 2.0 * HANDLE;
/// Edge-middle handles need this many CSS px of edge, so they stand clear
/// of the corners; the rotate handle goes when both sides are shorter.
const SMALL: f64 = 4.0 * HANDLE;
/// A note's clone handles need this many CSS px of every side (tldraw's
/// hide below a quarter of the note's 200 units).
const CLONES_MIN: f64 = 48.0;

/// Which of a selection box's handles show and take presses at its size
/// on screen, so small boxes stay clean and their insides draggable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handles {
	/// Resize handles, by [`crate::render::resize_handles`] index (corners
	/// clockwise from the top-left, then the top, right, bottom and left
	/// edges' middles).
	pub resize:  [bool; 8],
	/// The edges between the handles resize too, unseen: top, right,
	/// bottom, left.
	pub edges:   [bool; 4],
	/// The rotate handle.
	pub rotate:  bool,
	/// The unseen rotate zones just outside the corners, which a mouse
	/// (not a finger or a pen) rotates by: wherever the box rotates and is
	/// not tiny on either axis.
	pub corners: bool,
	/// A note's clone handles, beside its edges' middles.
	pub clones:  bool,
}

impl Selection {
	/// The handles that show on this box at view corners `view`: a box tiny
	/// on one axis keeps the top-left and bottom-right corners, tiny on
	/// both only the bottom-right; edge middles need room beside the
	/// corners; a text box has no top or bottom handles.
	#[must_use]
	pub fn handles(&self, view: &[DVec2; 4]) -> Handles {
		let (w, h) = (view[0].distance(view[1]), view[0].distance(view[3]));
		let rotate = self.rotate && (w >= SMALL || h >= SMALL);
		let (tiny_x, tiny_y) = (w < TINY, h < TINY);
		let full = !tiny_x && !tiny_y;
		let corners = self.rotate && full;
		let clones = self.clones && w >= CLONES_MIN && h >= CLONES_MIN;
		// A note's top middle is its clone handle's; it turns by its corners.
		let rotate = rotate && !self.clones;
		if !self.resize {
			return Handles { resize: [false; 8], edges: [false; 4], rotate, corners, clones };
		}
		let pair = !(tiny_x && tiny_y);
		let rows = !self.wrap && !self.clones && full && w >= SMALL;
		let sides = !self.clones && full && (h >= SMALL || self.wrap && wrap_bar(h).is_some());
		Handles {
			resize: [pair, full, true, full, rows, sides, rows, sides],
			edges: [!self.wrap && full, full, !self.wrap && full, full],
			rotate,
			corners,
			clones,
		}
	}
}

/// A text box's side bar length for a box `h` CSS px tall: what fits
/// between its corner handles, up to [`WRAP_BAR`]; `None` when too short
/// to read.
#[must_use]
pub fn wrap_bar(h: f64) -> Option<f64> {
	let len = (h - 2.0 * HANDLE - 4.0).min(WRAP_BAR);
	(len >= WRAP_BAR_MIN).then_some(len)
}

/// The longest and shortest side bar a text box shows (CSS px).
const WRAP_BAR: f64 = 16.0;
const WRAP_BAR_MIN: f64 = 6.0;

/// A snap guide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
	/// An alignment line from one page point to another.
	Line(DVec2, DVec2),
	/// An equal-gap marker: a short segment between two page points with
	/// end ticks.
	Gap(DVec2, DVec2),
}

/// A live pressure stroke: baked chunks that no longer change (shared, so
/// the renderer keeps their paths) and a tail that changes every sample.
#[derive(Clone, Debug)]
pub struct Wet {
	/// Local → page.
	pub transform: DAffine2,
	/// Color.
	pub color:     Color,
	/// Instrument (the highlighter composites the whole stroke as one
	/// translucent group, so chunk seams never darken).
	pub pen:       Pen,
	/// Finished outline chunks, local.
	pub chunks:    Vec<Arc<Path>>,
	/// The changing end, local.
	pub tail:      Path,
}

/// A shape drawn from the overlay.
#[derive(Clone, Debug)]
pub struct Preview {
	/// The shape, positioned as if it were on the page.
	pub shape: Shape,
	/// Opacity multiplier (ghosts are faint).
	pub alpha: f32,
}

/// A shape drawn where a document shape sits in paint order.
#[derive(Clone, Debug)]
pub struct InPlace {
	/// The document shape whose paint depth it takes.
	pub of:    Id,
	/// The shape, positioned as if it were on the page (its own id).
	pub shape: Shape,
}

/// Where and how big the pointer's tool would mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
	/// Center, page.
	pub at:     DVec2,
	/// Radius, page.
	pub radius: f64,
	/// What it previews.
	pub kind:   TipKind,
}

/// What a [`Tip`] previews.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipKind {
	/// The eraser's circle.
	Eraser,
	/// A round pen nib in its ink color.
	Nib(Color),
	/// The highlighter's chisel in its color.
	Marker(Color),
}

/// A hovering pen's shadow on the paper, cast as if lit from straight
/// above: its silhouette lies from the nib along the way it leans.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
	/// Where the nib would land, page.
	pub at:   DVec2,
	/// The lean ([`lean`]): view-space direction from the nib to the
	/// barrel, length the sine of the tilt from upright.
	pub lean: DVec2,
	/// Whose silhouette it is.
	pub tool: Instrument,
}

/// The instrument a [`Shadow`] is the silhouette of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instrument {
	/// A pen: a slim barrel with a pointed tip.
	Pen,
	/// The highlighter: a wide marker with a chisel tip.
	Marker,
	/// A pen's eraser end: a blunt barrel.
	Eraser,
	/// Anything else (laser, lasso): a plain pencil.
	Pencil,
}

/// The steepest tilt read, degrees: ±90 (flat) has no tangent.
const MAX_TILT: f32 = 89.5;

/// How a pen tilted `[tiltX, tiltY]` degrees leans, as a view-space vector
/// from the nib toward its top.
///
/// DOM convention: positive tiltX leans its top toward +x, tiltY toward
/// +y; 0, 0 is upright. The vector is zero upright, its
/// length the sine of the angle from upright (`1` flat). Inverts
/// `tan tiltX = cos azimuth / tan altitude`,
/// `tan tiltY = sin azimuth / tan altitude`.
#[must_use]
pub fn lean(tilt: Vec2) -> DVec2 {
	let x = f64::from(tilt.x.clamp(-MAX_TILT, MAX_TILT))
		.to_radians()
		.tan();
	let y = f64::from(tilt.y.clamp(-MAX_TILT, MAX_TILT))
		.to_radians()
		.tan();
	// (tan tiltX, tan tiltY) = cot altitude · (cos, sin) azimuth: its
	// length is the tangent of the tilt from upright, so its sine is
	// length / √(1 + length²).
	let t = DVec2::new(x, y);
	if !t.is_finite() {
		return DVec2::ZERO;
	}
	t / (1.0 + t.length_squared()).sqrt()
}

/// A small readout next to a gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct Pill {
	/// Text, as `"240 × 120"` or `"45°"`.
	pub text: String,
	/// Where, in view px (the pill's center).
	pub at:   DVec2,
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn handles_make_way_on_small_boxes() {
		let sel = |w: f64, h: f64, wrap: bool| {
			let corners = DRect::new(0.0, 0.0, w, h).corners();
			let s = Selection {
				corners,
				resize: true,
				wrap,
				rotate: true,
				ends: None,
				bend: None,
				vertices: Vec::new(),
				adds: Vec::new(),
				clones: false,
			};
			s.handles(&corners)
		};
		let roomy = sel(200.0, 100.0, false);
		assert_eq!((roomy.resize, roomy.edges, roomy.rotate), ([true; 8], [true; 4], true));
		// Short: no side middles, which would crowd the corners.
		let short = sel(200.0, 30.0, false);
		assert_eq!(short.resize, [true, true, true, true, true, false, true, false]);
		// A one-line text box: corners and its slim side bars; no top or
		// bottom handles, and its top and bottom edges do not resize.
		let line = sel(200.0, 30.0, true);
		assert_eq!(line.resize, [true, true, true, true, false, true, false, true]);
		assert_eq!(line.edges, [false, true, false, true]);
		assert!(line.rotate);
		// Too short for the bars: the sides still resize from the edges.
		let thin = sel(200.0, 24.0, true);
		assert_eq!(thin.resize, [true, true, true, true, false, false, false, false]);
		assert_eq!(thin.edges, [false, true, false, true]);
		// Tiny on one axis: two corners, no edges; on both: one corner, no
		// rotate handle.
		let sliver = sel(200.0, 10.0, false);
		assert_eq!(sliver.resize, [true, false, true, false, false, false, false, false]);
		assert_eq!(sliver.edges, [false; 4]);
		assert!(sliver.rotate);
		let dot = sel(10.0, 10.0, false);
		assert_eq!(dot.resize, [false, false, true, false, false, false, false, false]);
		assert!(!dot.rotate);
		// Locked: no resize handles at all.
		let corners = DRect::new(0.0, 0.0, 200.0, 100.0).corners();
		let locked = Selection {
			corners,
			resize: false,
			wrap: false,
			rotate: false,
			ends: None,
			bend: None,
			vertices: Vec::new(),
			adds: Vec::new(),
			clones: false,
		};
		assert_eq!(locked.handles(&corners).resize, [false; 8]);
		// A note: corners resize, its edges' middles clone; tiny, nothing
		// clones.
		let note = |w: f64| {
			let corners = DRect::new(0.0, 0.0, w, w).corners();
			Selection { clones: true, resize: true, rotate: true, ..locked.clone() }.handles(&corners)
		};
		let roomy = note(200.0);
		assert_eq!(roomy.resize, [true, true, true, true, false, false, false, false]);
		assert!(roomy.clones && !roomy.rotate && roomy.corners);
		assert!(!note(40.0).clones);
	}

	#[test]
	fn lean_points_where_the_pen_tops_and_grows_with_the_tilt() {
		assert_eq!(lean(Vec2::ZERO), DVec2::ZERO, "upright casts no lean");
		assert_eq!(lean(Vec2::new(f32::NAN, 0.0)), DVec2::ZERO);
		let right_down = lean(Vec2::new(40.0, 30.0));
		assert!(right_down.x > 0.0 && right_down.y > 0.0, "{right_down}");
		let left = lean(Vec2::new(-55.0, 10.0));
		assert!(left.x < 0.0 && left.y > 0.0 && left.x.abs() > left.y.abs(), "{left}");
		// One axis alone: the lean's length is the tilt's sine.
		assert!(
			(lean(Vec2::new(0.0, 60.0)) - DVec2::new(0.0, 60f64.to_radians().sin())).length() < 1e-6
		);
		let mut last = 0.0;
		for t in (5..=90).step_by(5) {
			let len = lean(Vec2::new(t as f32, t as f32 * 0.5)).length();
			assert!(len > last && len <= 1.0, "{t}°: {len}");
			last = len;
		}
		assert!(lean(Vec2::new(90.0, 0.0)).x > 0.999, "flat is a full lean");
	}
}
