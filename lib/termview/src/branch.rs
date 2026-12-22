//! Branch drawing glyphs (U+F5D0–U+F60D) painted as cell-sized sprites
//! instead of as font glyphs.
//!
//! kitty added these private-use characters for git graphs
//! (<https://github.com/kovidgoyal/kitty/pull/7681>): lines, rounded elbows
//! bending between them, lines fading out and commit dots. No font has
//! them, so graph viewers print them only to terminals that draw them
//! (lazygit to any that reports itself as kitty, as Aiden does). Like a
//! powerline separator ([`crate::powerline`]), each glyph is rasterized to
//! its cell's device pixels as one coverage mask, so where an elbow leaves a
//! line or a line meets a dot the ink is laid once, even by a translucent
//! pen; its lines lie on the pixels box drawing puts its own on ([`Axes`]),
//! so a graph runs on into the ─ and │ beside it without a step.

use aiden_ui::{PaintCx, gfx};
use tiny_skia::{
	Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, PixmapMut, Point, Rect,
	SpreadMode, Stroke, Transform,
};

use crate::{
	boxdraw::Axes,
	shape::{self, K},
};

/// Tags the glyphs' masks in the shared mask cache.
const KEY: u64 = u64::from_be_bytes(*b"tv-brnch");
/// A commit dot's radius, per distance from the centre to the nearest edge.
const DOT: f32 = 0.9;

// The cell edges a glyph's lines reach, as bits.
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const UP: u8 = 4;
const DOWN: u8 = 8;
/// ─'s edges.
const ACROSS: u8 = LEFT | RIGHT;
/// │'s edges.
const ALONG: u8 = UP | DOWN;

/// The edges the lines of commit U+F5EE + 2`i` reach, at `i`: kitty pairs
/// each filled dot with the hollow one after it.
const COMMITS: [u8; 16] = [
	0,
	RIGHT,
	LEFT,
	ACROSS,
	DOWN,
	UP,
	ALONG,
	RIGHT | DOWN,
	LEFT | DOWN,
	RIGHT | UP,
	LEFT | UP,
	ALONG | RIGHT,
	ALONG | LEFT,
	ACROSS | DOWN,
	ACROSS | UP,
	ACROSS | ALONG,
];

/// A branch drawing glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
	code: u32,
	form: Form,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
	/// Straight lines from the edges in `arms` to the centre, rounded
	/// elbows each bending between the two edges it names (0: none), and a
	/// commit's dot over the centre.
	Graph { arms: u8, elbows: [u8; 2], dot: Dot },
	/// A line from edge `from` fading out toward the opposite one.
	Fade { from: u8 },
}

/// What a commit's dot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dot {
	None,
	/// A filled disc (a merge, in lazygit).
	Filled,
	/// A ring, which the lines stop at.
	Hollow,
}

/// The sprite of branch drawing glyph `c` (U+F5D0–U+F60D, as kitty draws
/// them), or `None` for any other character.
pub const fn shape(c: char) -> Option<Shape> {
	const fn lines(arms: u8, elbows: [u8; 2]) -> Form {
		Form::Graph { arms, elbows, dot: Dot::None }
	}
	let form = match c {
		'\u{f5d0}' => lines(ACROSS, [0, 0]),
		'\u{f5d1}' => lines(ALONG, [0, 0]),
		'\u{f5d2}' => Form::Fade { from: LEFT },
		'\u{f5d3}' => Form::Fade { from: RIGHT },
		'\u{f5d4}' => Form::Fade { from: UP },
		'\u{f5d5}' => Form::Fade { from: DOWN },
		// ╭ ╮ ╰ ╯
		'\u{f5d6}' => lines(0, [DOWN | RIGHT, 0]),
		'\u{f5d7}' => lines(0, [DOWN | LEFT, 0]),
		'\u{f5d8}' => lines(0, [UP | RIGHT, 0]),
		'\u{f5d9}' => lines(0, [UP | LEFT, 0]),
		// Elbows leaving a line, or two meeting.
		'\u{f5da}' => lines(ALONG, [UP | RIGHT, 0]),
		'\u{f5db}' => lines(ALONG, [DOWN | RIGHT, 0]),
		'\u{f5dc}' => lines(0, [UP | RIGHT, DOWN | RIGHT]),
		'\u{f5dd}' => lines(ALONG, [UP | LEFT, 0]),
		'\u{f5de}' => lines(ALONG, [DOWN | LEFT, 0]),
		'\u{f5df}' => lines(0, [DOWN | LEFT, UP | LEFT]),
		'\u{f5e0}' => lines(ACROSS, [DOWN | LEFT, 0]),
		'\u{f5e1}' => lines(ACROSS, [DOWN | RIGHT, 0]),
		'\u{f5e2}' => lines(0, [DOWN | RIGHT, DOWN | LEFT]),
		'\u{f5e3}' => lines(ACROSS, [UP | LEFT, 0]),
		'\u{f5e4}' => lines(ACROSS, [UP | RIGHT, 0]),
		'\u{f5e5}' => lines(0, [UP | RIGHT, UP | LEFT]),
		// Two elbows leaving a line.
		'\u{f5e6}' => lines(ALONG, [UP | RIGHT, UP | LEFT]),
		'\u{f5e7}' => lines(ALONG, [DOWN | RIGHT, DOWN | LEFT]),
		'\u{f5e8}' => lines(ACROSS, [DOWN | LEFT, UP | LEFT]),
		'\u{f5e9}' => lines(ACROSS, [UP | RIGHT, DOWN | RIGHT]),
		'\u{f5ea}' => lines(ALONG, [DOWN | RIGHT, UP | LEFT]),
		'\u{f5eb}' => lines(ALONG, [DOWN | LEFT, UP | RIGHT]),
		'\u{f5ec}' => lines(ACROSS, [DOWN | RIGHT, UP | LEFT]),
		'\u{f5ed}' => lines(ACROSS, [DOWN | LEFT, UP | RIGHT]),
		'\u{f5ee}'..='\u{f60d}' => {
			let i = (c as u32 - 0xf5ee) as usize;
			let dot = if i.is_multiple_of(2) {
				Dot::Filled
			} else {
				Dot::Hollow
			};
			Form::Graph { arms: COMMITS[i / 2], elbows: [0, 0], dot }
		},
		_ => return None,
	};
	Some(Shape { code: c as u32, form })
}

/// Paints branch glyph `shape` over `rect` (the character's box on the
/// grid), tinted `paint`.
pub fn draw(cx: &mut PaintCx<'_>, shape: Shape, rect: gfx::Rect, scale: f32, paint: &gfx::Paint) {
	let axes = Axes::of(rect, scale);
	// Where the lines lie changes the pixels as much as the glyph does. The
	// code sets the top bits, where the other sprites' keys keep their tag.
	let key = KEY
		^ (u64::from(shape.code) << 48
			| u64::from(axes.x) << 32
			| u64::from(axes.y) << 16
			| u64::from(axes.width));
	shape::cover(cx, key, rect, scale, paint, &|pix| rasterize(shape.form, axes, pix));
}

/// Draws `form` as coverage over the whole of `pix`, the cell's pixels, its
/// lines on `axes`.
fn rasterize(form: Form, axes: Axes, pix: &mut PixmapMut<'_>) {
	let (arms, elbows, dot) = match form {
		Form::Fade { from } => return fade(from, axes, pix),
		Form::Graph { arms, elbows, dot } => (arms, elbows, dot),
	};
	let (w, h) = (pix.width() as f32, pix.height() as f32);
	let t = f32::from(axes.width);
	// The centre lines of │ and ─.
	let (mx, my) = (f32::from(axes.x) + t * 0.5, f32::from(axes.y) + t * 0.5);
	// A dot stops short of the nearest edge, as kitty's does, so whether a
	// line leaves it on that side shows.
	let r = DOT * mx.min(my).min(w - mx).min(h - my);
	// How far short of the centre an arm stops: in the middle of a dot's
	// rim, so a hollow one's lines end on its ring; with no dot, half a
	// stroke past the centre, so arms meeting there close their corner.
	let short = if dot == Dot::None {
		-t * 0.5
	} else {
		r - t * 0.5
	};
	let mut pb = PathBuilder::new();
	for (side, from, to) in [
		(LEFT, [0.0, my], [mx - short, my]),
		(RIGHT, [w, my], [mx + short, my]),
		(UP, [mx, 0.0], [mx, my - short]),
		(DOWN, [mx, h], [mx, my + short]),
	] {
		if arms & side != 0 {
			pb.move_to(from[0], from[1]);
			pb.line_to(to[0], to[1]);
		}
	}
	for elbow in elbows.into_iter().filter(|&e| e != 0) {
		// Box drawing's ╭ ╮ ╰ ╯: a quarter arc centred as far into the
		// quadrant the elbow opens toward as the nearer edge is.
		let (sx, ex) = if elbow & RIGHT != 0 {
			(1.0, w)
		} else {
			(-1.0, 0.0)
		};
		let (sy, ey) = if elbow & DOWN != 0 {
			(1.0, h)
		} else {
			(-1.0, 0.0)
		};
		let r = (ex - mx).abs().min((ey - my).abs());
		pb.move_to(mx, ey);
		pb.line_to(mx, my + sy * r);
		let (cx, cy) = (mx + sx * (1.0 - K) * r, my + sy * (1.0 - K) * r);
		pb.cubic_to(mx, cy, cx, my, mx + sx * r, my);
		pb.line_to(ex, my);
	}
	if dot == Dot::Hollow {
		pb.push_circle(mx, my, r - t * 0.5);
	}
	let paint = Paint::default();
	if let Some(path) = pb.finish() {
		let stroke = Stroke { width: t, ..Stroke::default() };
		pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
	}
	if dot == Dot::Filled
		&& let Some(disc) = PathBuilder::from_circle(mx, my, r)
	{
		pix.fill_path(&disc, &paint, FillRule::Winding, Transform::identity(), None);
	}
}

/// A line from edge `from`, full there, fading to nothing at the opposite
/// edge.
fn fade(from: u8, axes: Axes, pix: &mut PixmapMut<'_>) {
	let (w, h) = (pix.width() as f32, pix.height() as f32);
	let (x, y, t) = (f32::from(axes.x), f32::from(axes.y), f32::from(axes.width));
	let (band, start, end) = match from {
		LEFT => (Rect::from_xywh(0.0, y, w, t), (0.0, 0.0), (w, 0.0)),
		RIGHT => (Rect::from_xywh(0.0, y, w, t), (w, 0.0), (0.0, 0.0)),
		UP => (Rect::from_xywh(x, 0.0, t, h), (0.0, 0.0), (0.0, h)),
		_ => (Rect::from_xywh(x, 0.0, t, h), (0.0, h), (0.0, 0.0)),
	};
	let stops =
		vec![GradientStop::new(0.0, Color::BLACK), GradientStop::new(1.0, Color::TRANSPARENT)];
	let start = Point::from_xy(start.0, start.1);
	let end = Point::from_xy(end.0, end.1);
	let shader = LinearGradient::new(start, end, stops, SpreadMode::Pad, Transform::identity());
	if let (Some(band), Some(shader)) = (band, shader) {
		let paint = Paint { shader, ..Paint::default() };
		pix.fill_rect(band, &paint, Transform::identity(), None);
	}
}

#[cfg(test)]
mod tests {
	use tiny_skia::Pixmap;

	use super::*;

	/// A cell at a fractional device position, where the centre's snapping
	/// and the box's differ.
	const CELL: gfx::Rect = gfx::Rect { x: 15.6, y: 40.3, w: 7.8, h: 17.6 };

	/// The coverage of `c` over `rect`'s device pixels at `scale`, one row
	/// per `Vec`, and the axes its lines lie on.
	fn coverage(c: char, rect: gfx::Rect, scale: f32) -> (Vec<Vec<u8>>, Axes) {
		let (_, [w, h]) = shape::device_box(rect, scale).unwrap();
		let axes = Axes::of(rect, scale);
		let mut pix = Pixmap::new(w, h).unwrap();
		rasterize(super::shape(c).unwrap().form, axes, &mut pix.as_mut());
		let rows = pix
			.pixels()
			.chunks(w as usize)
			.map(|row| row.iter().map(|p| p.alpha()).collect())
			.collect();
		(rows, axes)
	}

	/// The edges `cov`'s lines reach: mostly inked where the axes cross
	/// them (an arc ending on an edge is anti-aliased there).
	fn reaches(cov: &[Vec<u8>], axes: Axes) -> u8 {
		let (x, y) = (usize::from(axes.x), usize::from(axes.y));
		let (right, bottom) = (cov[0].len() - 1, cov.len() - 1);
		[(LEFT, cov[y][0]), (RIGHT, cov[y][right]), (UP, cov[0][x]), (DOWN, cov[bottom][x])]
			.into_iter()
			.filter(|&(_, a)| a > 192)
			.fold(0, |edges, (side, _)| edges | side)
	}

	/// The bug: lazygit printed these to Aiden, which reports itself as
	/// kitty, and they showed as tofu.
	#[test]
	fn the_table_covers_the_block() {
		for cp in 0xf5d0..=0xf60d {
			assert!(shape(char::from_u32(cp).unwrap()).is_some(), "U+{cp:04X} unhandled");
		}
		assert!(shape('\u{f5cf}').is_none());
		assert!(shape('\u{f60e}').is_none());
	}

	/// A graph's ─ and │ fill exactly box drawing's light bands, from edge to
	/// edge, so they run on into its lines in the next cell.
	#[test]
	fn lines_lie_on_the_box_drawing_axes() {
		for (rect, scale) in [(CELL, 1.0), (CELL, 2.0), (gfx::Rect::new(0.0, 0.0, 9.0, 20.0), 1.5)] {
			let (across, axes) = coverage('\u{f5d0}', rect, scale);
			let band = usize::from(axes.y)..usize::from(axes.y + axes.width);
			for (y, row) in across.iter().enumerate() {
				let want = if band.contains(&y) { 255 } else { 0 };
				assert!(row.iter().all(|&a| a == want), "─ row {y} at {rect:?}×{scale}: {row:?}");
			}
			let (along, _) = coverage('\u{f5d1}', rect, scale);
			let band = usize::from(axes.x)..usize::from(axes.x + axes.width);
			for row in &along {
				for (x, &a) in row.iter().enumerate() {
					assert_eq!(a, if band.contains(&x) { 255 } else { 0 }, "│ column {x}");
				}
			}
		}
	}

	/// Each elbow bends between the edges its box-drawing twin does, and
	/// cuts the corner: nothing at the centre.
	#[test]
	fn elbows_bend_between_their_edges() {
		for (c, edges) in [
			('\u{f5d6}', DOWN | RIGHT),
			('\u{f5d7}', DOWN | LEFT),
			('\u{f5d8}', UP | RIGHT),
			('\u{f5d9}', UP | LEFT),
		] {
			let (cov, axes) = coverage(c, CELL, 2.0);
			assert_eq!(reaches(&cov, axes), edges, "U+{:04X}", c as u32);
			let (x, y) = (usize::from(axes.x), usize::from(axes.y));
			assert_eq!(cov[y][x], 0, "U+{:04X} centre", c as u32);
		}
		// │ with ╰ runs through the centre; ╰ with ╭ does not.
		let (line, axes) = coverage('\u{f5da}', CELL, 2.0);
		let (x, y) = (usize::from(axes.x), usize::from(axes.y));
		assert_eq!((reaches(&line, axes), line[y][x]), (ALONG | RIGHT, 255));
		let (elbows, _) = coverage('\u{f5dc}', CELL, 2.0);
		assert_eq!((reaches(&elbows, axes), elbows[y][x]), (ALONG | RIGHT, 0));
	}

	/// A merge is a filled dot, a commit a ring whose lines stop at it:
	/// lazygit's commits read as hollow only if the line does not run on
	/// through the middle.
	#[test]
	fn commits_are_rings_and_merges_discs() {
		let (merge, axes) = coverage('\u{f5fa}', CELL, 2.0);
		let (commit, _) = coverage('\u{f5fb}', CELL, 2.0);
		let (x, y) = (usize::from(axes.x), usize::from(axes.y));
		assert_eq!((reaches(&merge, axes), merge[y][x]), (ALONG, 255));
		assert_eq!((reaches(&commit, axes), commit[y][x]), (ALONG, 0));
		// The ring's left side, on the centre row.
		assert!(commit[y][1] > 0, "{:?}", commit[y]);
		let (lone, _) = coverage('\u{f5ef}', CELL, 2.0);
		assert_eq!(reaches(&lone, axes), 0);
	}

	/// A fading line is full at the edge it comes from and all but gone at
	/// the other.
	#[test]
	fn a_fade_thins_away_from_its_edge() {
		let (right, axes) = coverage('\u{f5d2}', CELL, 2.0);
		let row = &right[usize::from(axes.y)];
		assert!(
			row.is_sorted_by(|a, b| a >= b) && row[0] > 230 && row[row.len() - 1] < 30,
			"{row:?}"
		);
		let (up, _) = coverage('\u{f5d5}', CELL, 2.0);
		let column: Vec<u8> = up.iter().map(|row| row[usize::from(axes.x)]).collect();
		assert!(column.is_sorted() && column[0] < 30 && column[column.len() - 1] > 230, "{column:?}");
	}
}
