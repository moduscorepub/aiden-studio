//! Vector shapes on the cell grid: the rasterizer powerline separators
//! ([`crate::powerline`]) and shaped prompt bars share, and the geometry of
//! a shaped bar ([`aiden_term::prompt_bar::ShapedBar`]) in its [`Form`].
//!
//! Filled outlines (arrows, slants, half ellipses) are rasterized to exactly
//! their cell's device pixels and drawn as cached coverage masks: the sides
//! on the cell's edges are flush with the neighbouring backgrounds and only
//! slanted or curved edges are anti-aliased. Block backgrounds are rounded
//! rects on device pixels ([`gfx::Scene::fill`] with per-corner radii) and
//! divider lines are strokes ([`gfx::Scene::stroke`]), so a bar is crisp at
//! any zoom and scale.
//!
//! A bar side is a [`Strip`]: a cap at each end and its blocks' columns
//! between, one divider column between two blocks unless the second is
//! joined to the first. A cap is a column but for a fade's three stripes
//! ([`caps`]), so a change of edges moves text only to or from a fade:
//! [`pieces`] decides, per edge, which columns each block's background
//! covers and what edges and lines go over the cap and divider columns.

use aiden_term::{
	Color,
	prompt_bar::{Cap, Divider, Form},
};
use aiden_ui::{PaintCx, color::Rgba, gfx};
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Stroke, Transform};

/// The cubic Bézier handle length of a quarter ellipse, per radius.
pub const K: f32 = 0.552_284_8;
/// Tags the bar edges' masks in the shared mask cache.
const KEY: u64 = u64::from_be_bytes(*b"tv-shape");
/// A chip's corner radius, per chip height ([`Form::Chips`]; the native
/// chips' 6 px on their 16.5 px).
const CHIP: f32 = 0.36;
/// The part of the column between two chips left bare, per cell width (the
/// native chips' 6 px gap at a 7.8 px cell).
const CHIP_GAP: f32 = 0.77;
/// How far a chip stays off the row's top and bottom, per row height (the
/// native chips' 1 px of an 18.5 px row), at least a device pixel.
const CHIP_INSET: f32 = 0.055;

/// The edge `divider` draws between two blocks: its fill where their
/// backgrounds differ, its line where they are the same.
const fn divider(divider: Divider) -> Edge {
	match divider {
		Divider::Flat => Edge::Mid,
		Divider::Arrow => Edge::Arrow,
		Divider::Round => Edge::Round,
		Divider::Slant => Edge::Slant,
	}
}

/// The edge `cap` fills over its column; `None` for a flat cap (the
/// block's background) and a fade (its stripes).
const fn cap_edge(cap: Cap) -> Option<Edge> {
	match cap {
		Cap::Flat | Cap::Fade => None,
		Cap::Round => Some(Edge::Round),
		Cap::Arrow => Some(Edge::Arrow),
		Cap::Slant => Some(Edge::Slant),
	}
}

/// Columns a side's caps take in `form`, (start, end): one each but for a
/// fade's three stripes, and none for chips, whose chips are their blocks'
/// columns alone (as the native chips are).
pub const fn caps(form: Form) -> (u16, u16) {
	const fn cols(cap: Cap) -> u16 {
		if matches!(cap, Cap::Fade) { FADE } else { 1 }
	}
	match form {
		Form::Strip(edges) => (cols(edges.start), cols(edges.end)),
		Form::Chips => (0, 0),
	}
}

/// Columns of a fade's stripes ([`Cap::Fade`]), `░▒▓`.
const FADE: u16 = 3;
/// How much of its block's color each of a fade's stripes takes over the
/// background, from the outermost.
const STRIPES: [f32; FADE as usize] = [0.3, 0.55, 0.8];
/// The part of its column a stripe leaves bare on its block's side, so the
/// three read as stripes.
const STRIPE_GAP: f32 = 0.18;

/// How an outline is drawn, in cell units (0 at the left / top edge, 1 at
/// the right / bottom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outline {
	/// A filled polygon with these corners.
	Fill(&'static [gfx::Vec2]),
	/// A polyline through these points, one light box-drawing stroke thick.
	Line(&'static [gfx::Vec2]),
	/// A half ellipse spanning the cell's height from its left (`right`) or
	/// right edge to the opposite one: filled, or its arc as a light stroke.
	Half {
		/// Bulging to the right, from the left edge.
		right: bool,
		/// Filled rather than stroked.
		solid: bool,
	},
}

/// ▶: the cell's left edge to a point in the middle of its right edge.
pub const RIGHT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 0.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 0.5 }, gfx::Vec2 { x: 0.0, y: 1.0 }];
/// ◀: [`RIGHT`] mirrored.
pub const LEFT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 1.0, y: 0.0 }, gfx::Vec2 { x: 0.0, y: 0.5 }, gfx::Vec2 { x: 1.0, y: 1.0 }];
/// ◤: the upper left half.
pub const UPPER_LEFT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 0.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 0.0 }, gfx::Vec2 { x: 0.0, y: 1.0 }];
/// ◥: the upper right half.
pub const UPPER_RIGHT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 0.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 1.0 }];
/// ◢: the lower right half.
pub const LOWER_RIGHT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 1.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 1.0 }, gfx::Vec2 { x: 0.0, y: 1.0 }];
/// ◣: the lower left half.
pub const LOWER_LEFT: &[gfx::Vec2] =
	&[gfx::Vec2 { x: 0.0, y: 0.0 }, gfx::Vec2 { x: 1.0, y: 1.0 }, gfx::Vec2 { x: 0.0, y: 1.0 }];

/// `rect` on device pixels, snapped as the grid snaps cell backgrounds, and
/// its size in device pixels; `None` when it covers no pixel.
pub fn device_box(rect: gfx::Rect, scale: f32) -> Option<(gfx::Rect, [u32; 2])> {
	let snap = |v: f32| (v * scale).round() / scale;
	let (x0, x1, y0, y1) = (snap(rect.x), snap(rect.right()), snap(rect.y), snap(rect.bottom()));
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a cell's size in device pixels"
	)]
	let px = |v: f32| (v * scale).round().max(0.0) as u32;
	let size = [px(x1 - x0), px(y1 - y0)];
	(size[0] > 0 && size[1] > 0).then(|| (gfx::Rect::new(x0, y0, x1 - x0, y1 - y0), size))
}

/// Paints `outline` over `rect` (a cell's box on the grid), tinted `paint`;
/// `key` names the outline in the shared mask cache (one key per outline).
pub fn sprite(
	cx: &mut PaintCx<'_>,
	key: u64,
	outline: Outline,
	rect: gfx::Rect,
	scale: f32,
	paint: &gfx::Paint,
) {
	cover(cx, key, rect, scale, paint, &|pix| rasterize(outline, pix));
}

/// Paints the coverage `draw` rasterizes over the device pixels of `rect` (a
/// cell's box on the grid, [`device_box`]), tinted `paint`. `key` names it
/// in the shared mask cache: everything the coverage depends on but its
/// size.
pub fn cover(
	cx: &mut PaintCx<'_>,
	key: u64,
	rect: gfx::Rect,
	scale: f32,
	paint: &gfx::Paint,
	draw: &dyn Fn(&mut PixmapMut<'_>),
) {
	let Some((rect, size)) = device_box(rect, scale) else {
		return;
	};
	if let Some(mask) = cx.vector_mask(key, size, draw) {
		cx.scene.mask(rect, mask, paint);
	}
}

/// Draws `outline` as coverage over the whole of `pix`, the cell's pixels.
pub fn rasterize(outline: Outline, pix: &mut PixmapMut<'_>) {
	#[expect(clippy::cast_precision_loss, reason = "a cell's size in device pixels")]
	let (w, h) = (pix.width() as f32, pix.height() as f32);
	// The light stroke of box drawing (see `boxdraw::Cell`).
	let t = (w / 8.0).round().max(1.0);
	let mut pb = PathBuilder::new();
	let solid = match outline {
		Outline::Fill(points) | Outline::Line(points) => {
			for (i, p) in points.iter().enumerate() {
				if i == 0 {
					pb.move_to(p.x * w, p.y * h);
				} else {
					pb.line_to(p.x * w, p.y * h);
				}
			}
			if matches!(outline, Outline::Fill(_)) {
				pb.close();
			}
			matches!(outline, Outline::Fill(_))
		},
		Outline::Half { right, solid } => {
			// A stroked arc runs half a stroke inside the cell, so its outer
			// edge is where the solid half's is.
			let inset = if solid { 0.0 } else { t * 0.5 };
			let (rx, ry) = (w - inset, h * 0.5 - inset);
			let (cx, cy) = (if right { 0.0 } else { w }, h * 0.5);
			let s = if right { 1.0 } else { -1.0 };
			pb.move_to(cx, cy - ry);
			pb.cubic_to(cx + s * K * rx, cy - ry, cx + s * rx, cy - K * ry, cx + s * rx, cy);
			pb.cubic_to(cx + s * rx, cy + K * ry, cx + s * K * rx, cy + ry, cx, cy + ry);
			if solid {
				pb.close();
			}
			solid
		},
	};
	let Some(path) = pb.finish() else {
		return;
	};
	let paint = Paint::default();
	if solid {
		pix.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
	} else {
		let stroke = Stroke { width: t, ..Stroke::default() };
		pix.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
	}
}

// ---------------------------------------------------------------- bars

/// One side of a shaped bar on its row: a cap column at each end, its
/// blocks between them with a divider column before every block not joined
/// to the one before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strip {
	/// Its leftmost column on the row.
	pub col:      u16,
	/// Columns it spans, caps included.
	pub cols:     u16,
	/// Drawn from the right: the right side, whose start is at the row's
	/// right edge. Columns in [`Strip::blocks`] count from the start.
	pub mirrored: bool,
	/// Its blocks from the start, at least one.
	pub blocks:   Vec<Slab>,
}

/// One block's columns in a [`Strip`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slab {
	/// Its first column, counted from the strip's start (the start cap's
	/// columns come first).
	pub at:   u16,
	/// The columns its text takes.
	pub cols: u16,
	/// Its background.
	pub bg:   Color,
}

impl Strip {
	/// The row column of column `c` counted from the strip's start.
	const fn column(&self, c: u16) -> u16 {
		if self.mirrored {
			self.col + self.cols - 1 - c
		} else {
			self.col + c
		}
	}

	/// The row columns `start..end` (counted from the strip's start) cover.
	const fn span(&self, start: u16, end: u16) -> (u16, u16) {
		if self.mirrored {
			(self.col + self.cols - end, self.col + self.cols - start)
		} else {
			(self.col + start, self.col + end)
		}
	}

	/// Whether row column `col` shows one of its blocks' text.
	pub fn covers(&self, col: u16) -> bool {
		self.blocks.iter().any(|slab| {
			let (a, b) = self.span(slab.at, slab.at + slab.cols);
			(a..b).contains(&col)
		})
	}
}

/// A shaped bar's backgrounds on a row: its sides, the form they are laid
/// out for and whether it is a past prompt's (drawn faded toward the grid's
/// background).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plates {
	/// The sides with blocks.
	pub strips: Vec<Strip>,
	/// How they are drawn.
	pub form:   Form,
	/// A past prompt's bar.
	pub past:   bool,
}

/// How a block background's end is cornered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Round {
	/// Square corners.
	Flat,
	/// A chip's corners ([`CHIP`] of the row high, at most a column).
	Chip,
}

/// An edge drawn over a cap or divider column, facing the side's end (left
/// to right; mirrored on the right side). A start cap's faces the other way
/// ([`Piece::Fill`]'s `lead`): its fill is the part after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
	/// ▶: an arrow's point. Filled: the earlier block's part.
	Arrow,
	/// `/`: from the column's top right to its bottom left (on either side).
	/// Filled: the part before it.
	Slant,
	/// A vertical line through the middle. Filled: the half before it.
	Mid,
	/// ◗: a half ellipse bulging from the column's start side. Filled: the
	/// earlier block's rounded end.
	Round,
}

impl Edge {
	/// Its fill and its line, on a mirrored side or not. Slants keep their
	/// lean on the right side (a parallelogram, as powerlevel10k's slanted
	/// separators): only which half is filled swaps.
	const fn outline(self, mirrored: bool) -> (Outline, Outline) {
		if matches!(self, Self::Round) {
			return (Outline::Half { right: !mirrored, solid: true }, Outline::Half {
				right: !mirrored,
				solid: false,
			});
		}
		let (fill, line) = self.polygons(mirrored);
		(Outline::Fill(fill), Outline::Line(line))
	}

	/// The polygon of its fill and the polyline of its line (not for
	/// [`Self::Round`], which is curved).
	const fn polygons(self, mirrored: bool) -> (&'static [gfx::Vec2], &'static [gfx::Vec2]) {
		const SLASH: &[gfx::Vec2] = &[gfx::Vec2 { x: 1.0, y: 0.0 }, gfx::Vec2 { x: 0.0, y: 1.0 }];
		const MID: &[gfx::Vec2] = &[gfx::Vec2 { x: 0.5, y: 0.0 }, gfx::Vec2 { x: 0.5, y: 1.0 }];
		const HALF: &[gfx::Vec2] = &[
			gfx::Vec2 { x: 0.0, y: 0.0 },
			gfx::Vec2 { x: 0.5, y: 0.0 },
			gfx::Vec2 { x: 0.5, y: 1.0 },
			gfx::Vec2 { x: 0.0, y: 1.0 },
		];
		const OTHER_HALF: &[gfx::Vec2] = &[
			gfx::Vec2 { x: 0.5, y: 0.0 },
			gfx::Vec2 { x: 1.0, y: 0.0 },
			gfx::Vec2 { x: 1.0, y: 1.0 },
			gfx::Vec2 { x: 0.5, y: 1.0 },
		];
		match (self, mirrored) {
			(Self::Arrow, false) => (RIGHT, RIGHT),
			(Self::Arrow, true) => (LEFT, LEFT),
			(Self::Slant, false) => (UPPER_LEFT, SLASH),
			(Self::Slant, true) => (LOWER_RIGHT, SLASH),
			(Self::Mid, false) => (HALF, MID),
			(Self::Mid, true) | (Self::Round, _) => (OTHER_HALF, MID),
		}
	}

	/// Its slot in the mask cache's keys.
	const fn id(self, mirrored: bool) -> u64 {
		let n = match self {
			Self::Arrow => 0,
			Self::Slant => 1,
			Self::Mid => 2,
			Self::Round => 3,
		};
		n * 2 + mirrored as u64
	}
}

/// What a strip draws, in its own columns (counted from its start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
	/// A background over columns `start..end`, cornered at the strip's
	/// start side by `first` and at its end side by `last`.
	Back { start: u16, end: u16, bg: Color, first: Round, last: Round },
	/// `edge` filled in `bg` over column `col`; a start cap's (`lead`)
	/// faces the side's start, filled after it.
	Fill { col: u16, edge: Edge, bg: Color, lead: bool },
	/// `edge`'s line over column `col`, on a `bg` background: a thin
	/// divider in a shade of it.
	Line { col: u16, edge: Edge, bg: Color },
	/// Stripe `step` (0 outermost) of a fade over column `col`, in a share
	/// ([`STRIPES`]) of `bg` over the background; a start cap's (`lead`)
	/// or an end cap's.
	Stripe { col: u16, step: u8, bg: Color, lead: bool },
}

/// What `strip` draws in `form`: backgrounds first, then the edges over
/// them.
pub fn pieces(form: Form, strip: &Strip) -> Vec<Piece> {
	let Form::Strip(edges) = form else {
		return chips(strip);
	};
	let blocks = &strip.blocks;
	let (Some(first), Some(last)) = (blocks.first(), blocks.last()) else {
		return Vec::new();
	};
	let end = strip.cols.saturating_sub(1);
	let mut backs: Vec<(u16, u16)> = blocks.iter().map(|b| (b.at, b.at + b.cols)).collect();
	let mut over = Vec::new();
	// A fade's stripes over its cap's `cols` columns, from the outermost.
	let fade = move |lead: bool, cols: u16, bg: Color| {
		(0..cols.min(FADE)).map(move |step| Piece::Stripe {
			col: if lead { step } else { end - step },
			step: u8::try_from(step).unwrap_or(0),
			bg,
			lead,
		})
	};
	match edges.start {
		Cap::Flat => backs[0].0 = 0,
		Cap::Fade => over.extend(fade(true, first.at, first.bg)),
		cap => over.extend(cap_edge(cap).map(|edge| Piece::Fill {
			col: 0,
			edge,
			bg: first.bg,
			lead: true,
		})),
	}
	let n = backs.len();
	match edges.end {
		Cap::Flat => backs[n - 1].1 = strip.cols,
		Cap::Fade => {
			over.extend(fade(false, strip.cols.saturating_sub(last.at + last.cols), last.bg));
		},
		cap => over.extend(cap_edge(cap).map(|edge| Piece::Fill {
			col: end,
			edge,
			bg: last.bg,
			lead: false,
		})),
	}
	let edge = divider(edges.divider);
	for (i, &[a, b]) in blocks.array_windows().enumerate() {
		let col = a.at + a.cols;
		// Joined: no divider.
		if b.at == col {
			continue;
		}
		if a.bg == b.bg {
			backs[i].1 = col + 1;
			over.push(Piece::Line { col, edge, bg: a.bg });
		} else {
			backs[i + 1].0 = col;
			over.push(Piece::Fill { col, edge, bg: a.bg, lead: false });
		}
	}
	// Each background runs a column on under the next one's, which is
	// painted over it: neighbours overlap rather than meet on an edge.
	for i in 1..n {
		backs[i - 1].1 = backs[i - 1].1.max(backs[i].0 + 1);
	}
	let mut out: Vec<Piece> = backs
		.into_iter()
		.zip(blocks)
		.map(|((start, end), slab)| Piece::Back {
			start,
			end,
			bg: slab.bg,
			first: Round::Flat,
			last: Round::Flat,
		})
		.collect();
	out.extend(over);
	out
}

/// What `strip` draws as chips ([`Form::Chips`]): a chip per run of joined
/// blocks, rounded at its own ends.
fn chips(strip: &Strip) -> Vec<Piece> {
	let blocks = &strip.blocks;
	// Whether block `i` is joined to the one before it (one chip with it).
	let joined =
		|i: usize| i > 0 && i < blocks.len() && blocks[i].at == blocks[i - 1].at + blocks[i - 1].cols;
	let corner = |round: bool| if round { Round::Chip } else { Round::Flat };
	blocks
		.iter()
		.enumerate()
		.map(|(i, slab)| {
			// Inside a chip, a background runs a column on under the next
			// one's, which is painted over it.
			let inside = joined(i + 1);
			Piece::Back {
				start: slab.at,
				end:   slab.at + slab.cols + u16::from(inside),
				bg:    slab.bg,
				first: corner(!joined(i)),
				last:  corner(!inside),
			}
		})
		.collect()
}

/// The color of a divider line on background `bg`: `mix` of the way toward
/// white on a dark background, toward black on a light one.
pub fn rule(bg: Rgba, mix: f32) -> Rgba {
	let luma = 0.2126f32.mul_add(bg.r(), 0.7152f32.mul_add(bg.g(), 0.0722 * bg.b()));
	let to = if luma < 0.5 {
		Rgba::new(1.0, 1.0, 1.0, bg.a())
	} else {
		Rgba::new(0.0, 0.0, 0.0, bg.a())
	};
	self::mix(bg, to, mix)
}

/// `t` of the way from `a` to `b`, componentwise.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
	Rgba(std::array::from_fn(|i| (b.0[i] - a.0[i]).mul_add(t, a.0[i])))
}

/// A row's geometry for [`draw`]: where its cells start and their size.
#[derive(Clone, Copy, Debug)]
pub struct Cells {
	/// The row's left edge (px).
	pub x:     f32,
	/// The row's top (px).
	pub top:   f32,
	/// A cell's width (px).
	pub w:     f32,
	/// The row's height (px).
	pub h:     f32,
	/// Device pixels per px.
	pub scale: f32,
}

/// One thing a strip paints, on device pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
	/// A block's background: a rounded rect.
	Rect {
		/// Its box.
		rect:  gfx::Rect,
		/// Its corners.
		radii: gfx::Radii,
		/// Its color.
		color: Rgba,
	},
	/// An edge over a column's box: a filled one reaches [`OVERLAP`] past
	/// the side it shares with its block ([`rasterize_edge`]), a divider
	/// line is drawn as the powerline thin separators are.
	Mask {
		/// Names the mask in the shared mask cache.
		key:     u64,
		/// The box, on device pixels, overlap included.
		rect:    gfx::Rect,
		/// Its size in device pixels.
		size:    [u32; 2],
		/// The edge, in the column's units.
		outline: Outline,
		/// The side a filled edge's overlap is on.
		side:    Side,
		/// Its color.
		color:   Rgba,
	},
}

/// The side of a column a filled edge shares with its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
	/// The column's left edge.
	Left,
	/// Its right edge.
	Right,
}

impl Side {
	/// The side filled `outline` runs a whole edge along: a polygon's
	/// that holds two of its corners, a half ellipse's flat one.
	fn of(outline: Outline) -> Self {
		let polygon = match outline {
			Outline::Fill(polygon) => polygon,
			Outline::Half { right, .. } => return if right { Self::Left } else { Self::Right },
			Outline::Line(_) => return Self::Left,
		};
		let on = |x: f32| {
			polygon
				.iter()
				.filter(|p| (p[0] - x).abs() < f32::EPSILON)
				.count()
		};
		if on(0.0) >= on(1.0) {
			Self::Left
		} else {
			Self::Right
		}
	}
}

/// Device pixels a filled edge reaches into the block beside it, so the two
/// overlap instead of meeting on a shared edge (two anti-aliased edges on
/// one line let the background through).
pub const OVERLAP: u32 = 1;
/// What `strip` paints in `form` on the row `at`, in order: backgrounds,
/// then edges. Every flat edge is on device pixels; a block's background
/// runs on under the next block's (painted over it) so neighbours never
/// meet on a shared edge, and a filled edge overlaps its block by
/// [`OVERLAP`]. Divider lines are a light box-drawing stroke, the bar's
/// height, `mix` of the way off their background ([`rule`]); each color goes
/// through `color`.
pub fn prims(
	form: Form,
	strip: &Strip,
	at: Cells,
	mix: f32,
	color: &dyn Fn(Color) -> Rgba,
) -> Vec<Prim> {
	let Cells { x, top, w, h, scale } = at;
	let snap = |v: f32| (v * scale).round() / scale;
	let (y0, y1) = (snap(top), snap(top + h));
	let edge_x = |c: u16| snap(x + f32::from(c) * w);
	let chip = form == Form::Chips;
	let pieces = pieces(form, strip);
	let mut out = Vec::with_capacity(pieces.len());
	for piece in pieces {
		match piece {
			Piece::Back { start, end, bg, first, last } => {
				let (a, b) = strip.span(start, end);
				let (mut x0, mut x1) = (edge_x(a), edge_x(b));
				// A chip reaches into the column between it and the next one,
				// leaving [`CHIP_GAP`] of it bare, as the native chips' gap.
				if chip {
					let reach = snap(w * (1.0 - CHIP_GAP) * 0.5);
					// Only a chip's own ends, not a joined block's inside it.
					let start_inner = start > 0 && first != Round::Flat;
					let end_inner = end < strip.cols && last != Round::Flat;
					let (left_inner, right_inner) = if strip.mirrored {
						(end_inner, start_inner)
					} else {
						(start_inner, end_inner)
					};
					if left_inner {
						x0 -= reach;
					}
					if right_inner {
						x1 += reach;
					}
				}
				let width = x1 - x0;
				let both = first != Round::Flat && last != Round::Flat;
				// Chips stand off the row's edges, as the native chips do.
				let inset = if chip {
					snap((y1 - y0) * CHIP_INSET).max(1.0 / scale)
				} else {
					0.0
				};
				let (y0, y1) = (y0 + inset, y1 - inset);
				let radius = |round: Round| -> f32 {
					let r = match round {
						Round::Flat => 0.0,
						Round::Chip => snap(((y1 - y0) * CHIP).min(w)),
					};
					r.min(if both { width * 0.5 } else { width })
				};
				let (left, right) = if strip.mirrored {
					(radius(last), radius(first))
				} else {
					(radius(first), radius(last))
				};
				let radii = gfx::Radii {
					tl:       gfx::Vec2::splat(left),
					bl:       gfx::Vec2::splat(left),
					tr:       gfx::Vec2::splat(right),
					br:       gfx::Vec2::splat(right),
					exponent: 2.0,
				};
				let rect = gfx::Rect::new(x0, y0, width, y1 - y0);
				out.push(Prim::Rect { rect, radii, color: color(bg) });
			},
			Piece::Fill { col, edge, bg, lead } => {
				// A start cap's edge faces the other way.
				let turned = strip.mirrored != lead;
				let (outline, _) = edge.outline(turned);
				let c = strip.column(col);
				let column = gfx::Rect::new(edge_x(c), y0, edge_x(c + 1) - edge_x(c), y1 - y0);
				let Some((mut rect, mut size)) = device_box(column, scale) else {
					continue;
				};
				let side = Side::of(outline);
				#[expect(clippy::cast_precision_loss, reason = "a pixel or two")]
				let reach = OVERLAP as f32 / scale;
				if side == Side::Left {
					rect.x -= reach;
				}
				rect.w += reach;
				size[0] += OVERLAP;
				let key = KEY ^ edge.id(turned);
				out.push(Prim::Mask { key, rect, size, outline, side, color: color(bg) });
			},
			Piece::Line { col, edge, bg } => {
				let (_, line) = edge.outline(strip.mirrored);
				let c = strip.column(col);
				let column = gfx::Rect::new(edge_x(c), y0, edge_x(c + 1) - edge_x(c), y1 - y0);
				let Some((rect, size)) = device_box(column, scale) else {
					continue;
				};
				// Line keys after the fills'.
				let key = KEY ^ (edge.id(strip.mirrored) + 16);
				let color = rule(color(bg), mix);
				out.push(Prim::Mask { key, rect, size, outline: line, side: Side::Left, color });
			},
			Piece::Stripe { col, step, bg, lead } => {
				let c = strip.column(col);
				let (mut x0, mut x1) = (edge_x(c), edge_x(c + 1));
				// Bare on the block's side: toward the strip's end for a
				// start cap's, its start for an end cap's.
				let gap = snap((x1 - x0) * STRIPE_GAP);
				if strip.mirrored == lead {
					x0 += gap;
				} else {
					x1 -= gap;
				}
				let share = STRIPES[usize::from(step).min(STRIPES.len() - 1)];
				let color = self::mix(color(Color::Default), color(bg), share);
				let rect = gfx::Rect::new(x0, y0, x1 - x0, y1 - y0);
				out.push(Prim::Rect { rect, radii: gfx::Radii::ZERO, color });
			},
		}
	}
	out
}

/// Paints `strip` in `form` on the row `at` ([`prims`]).
pub fn draw(
	cx: &mut PaintCx<'_>,
	form: Form,
	strip: &Strip,
	at: Cells,
	mix: f32,
	color: &dyn Fn(Color) -> Rgba,
) {
	for prim in prims(form, strip, at, mix, color) {
		match prim {
			Prim::Rect { rect, radii, color } => cx.scene.fill(rect, radii, &gfx::Paint::Solid(color)),
			Prim::Mask { key, rect, size, outline, side, color } => {
				let draw = |pix: &mut PixmapMut<'_>| rasterize_edge(outline, side, pix);
				if let Some(mask) = cx.vector_mask(key, size, &draw) {
					cx.scene.mask(rect, mask, &gfx::Paint::Solid(color));
				}
			},
		}
	}
}

/// Draws edge `outline` (in column units) over `pix`. A line is one light
/// box-drawing stroke inside the column across and past its top and bottom
/// along, cut square by them ([`rasterize_line`]); an arc is the powerline
/// sprite's ([`rasterize`]). A filled edge's column is all but `pix`'s
/// first [`OVERLAP`] pixels (`side` left) or its last, which carry the
/// edge's side on into the block beside it.
pub fn rasterize_edge(outline: Outline, side: Side, pix: &mut PixmapMut<'_>) {
	let polygon = match outline {
		Outline::Fill(polygon) => polygon,
		Outline::Line(points) => return rasterize_line(points, pix),
		Outline::Half { right, solid: true } => return rasterize_round(right, pix),
		Outline::Half { solid: false, .. } => return rasterize(outline, pix),
	};
	#[expect(clippy::cast_precision_loss, reason = "a cell's size in device pixels")]
	let (w, h, o) = (pix.width() as f32, pix.height() as f32, OVERLAP as f32);
	let cw = w - o;
	let (shift, edge) = match side {
		Side::Left => (o, 0.0),
		Side::Right => (0.0, 1.0),
	};
	let mut pb = PathBuilder::new();
	for (i, p) in polygon.iter().enumerate() {
		let (px, py) = (p.x.mul_add(cw, shift), p.y * h);
		if i == 0 {
			pb.move_to(px, py);
		} else {
			pb.line_to(px, py);
		}
	}
	pb.close();
	// The overlap: the polygon's whole side, carried on as a band.
	let ys: Vec<f32> = polygon
		.iter()
		.filter(|p| (p.x - edge).abs() < f32::EPSILON)
		.map(|p| p.y * h)
		.collect();
	if let (Some(&a), Some(&b)) =
		(ys.iter().min_by(|a, b| a.total_cmp(b)), ys.iter().max_by(|a, b| a.total_cmp(b)))
		&& let Some(band) = tiny_skia::Rect::from_ltrb(
			if side == Side::Left { 0.0 } else { cw },
			a,
			if side == Side::Left { o } else { w },
			b,
		) {
		pb.push_rect(band);
	}
	let Some(path) = pb.finish() else {
		return;
	};
	pix.fill_path(&path, &Paint::default(), FillRule::Winding, Transform::identity(), None);
}

/// Draws a filled half ellipse over `pix`: bulging right from the column's
/// left edge (`right`) or left from its right edge, across the column's
/// width and height, the column being all of `pix` but [`OVERLAP`] pixels
/// on the flat side, which carry the flat edge on into the block beside it.
fn rasterize_round(right: bool, pix: &mut PixmapMut<'_>) {
	#[expect(clippy::cast_precision_loss, reason = "a cell's size in device pixels")]
	let (w, h, o) = (pix.width() as f32, pix.height() as f32, OVERLAP as f32);
	let (rx, ry) = (w - o, h * 0.5);
	let (cx, s) = if right { (o, 1.0) } else { (w - o, -1.0) };
	let mut pb = PathBuilder::new();
	pb.move_to(cx, 0.0);
	pb.cubic_to(cx + s * K * rx, 0.0, cx + s * rx, ry - K * ry, cx + s * rx, ry);
	pb.cubic_to(cx + s * rx, ry + K * ry, cx + s * K * rx, h, cx, h);
	pb.close();
	let band = if right {
		tiny_skia::Rect::from_ltrb(0.0, 0.0, o, h)
	} else {
		tiny_skia::Rect::from_ltrb(w - o, 0.0, w, h)
	};
	if let Some(band) = band {
		pb.push_rect(band);
	}
	let Some(path) = pb.finish() else {
		return;
	};
	pix.fill_path(&path, &Paint::default(), FillRule::Winding, Transform::identity(), None);
}

/// Draws divider line `points` (in column units) over `pix`, the column: a
/// stroke an eighth of the column wide (whole pixels, at least one), its
/// sides within the column, its ends run past the top and bottom so the
/// pixmap's edges cut them square.
fn rasterize_line(points: &[gfx::Vec2], pix: &mut PixmapMut<'_>) {
	#[expect(clippy::cast_precision_loss, reason = "a cell's size in device pixels")]
	let (w, h) = (pix.width() as f32, pix.height() as f32);
	let t = (w / 8.0).round().max(1.0);
	let (left, span) = (t * 0.5, w - t);
	let reach = t * h / w.max(1.0);
	let mut pb = PathBuilder::new();
	for (i, p) in points.iter().enumerate() {
		let y = if p.y <= 0.0 {
			-reach
		} else if p.y >= 1.0 {
			h + reach
		} else {
			p.y * h
		};
		let x = p.x.mul_add(span, left);
		if i == 0 {
			pb.move_to(x, y);
		} else {
			pb.line_to(x, y);
		}
	}
	let Some(path) = pb.finish() else {
		return;
	};
	let stroke = Stroke { width: t, line_join: tiny_skia::LineJoin::Round, ..Stroke::default() };
	pix.stroke_path(&path, &Paint::default(), &stroke, Transform::identity(), None);
}

#[cfg(test)]
mod tests {
	use aiden_term::{PromptShape, prompt_bar::Edges};
	use tiny_skia::Pixmap;

	use super::*;

	const A: Color = Color::Indexed(236);
	const B: Color = Color::Indexed(31);

	/// A strip of blocks (columns, background, joined) from column 0, with
	/// its caps and dividers.
	fn strip(blocks: &[(u16, Color, bool)], mirrored: bool) -> Strip {
		strip_in(Form::default(), blocks, mirrored)
	}

	/// [`strip`] laid out for `form` (its caps' columns).
	fn strip_in(form: Form, blocks: &[(u16, Color, bool)], mirrored: bool) -> Strip {
		let mut at = caps(form).0;
		let mut slabs = Vec::new();
		for (i, &(cols, bg, joined)) in blocks.iter().enumerate() {
			if i > 0 && !joined {
				at += 1;
			}
			slabs.push(Slab { at, cols, bg });
			at += cols;
		}
		Strip { col: 0, cols: at + caps(form).1, mirrored, blocks: slabs }
	}

	/// The edges `start`, `divider` and `end` as a form.
	const fn edges(start: Cap, divider: Divider, end: Cap) -> Form {
		Form::Strip(Edges { start, divider, end })
	}

	/// What covers each of `strip`'s columns, from its start: `#` a flat
	/// background, `(`/`)` a chip's rounded end, a filled edge as it points
	/// (over a background or not: `◀▶` an arrow, `◖◗` a half ellipse, `◢◤` a
	/// slant, `▌` a cut), `|` a line, `░▒▓` a fade's stripes, `.` nothing.
	fn cover(form: Form, strip: &Strip) -> String {
		let mut row = vec!['.'; usize::from(strip.cols)];
		for piece in pieces(form, strip) {
			match piece {
				Piece::Back { start, end, first, last, .. } => {
					for c in start..end {
						row[usize::from(c)] = '#';
					}
					if first != Round::Flat {
						row[usize::from(start)] = '(';
					}
					if last != Round::Flat {
						row[usize::from(end - 1)] = ')';
					}
				},
				Piece::Fill { col, edge, lead, .. } => {
					row[usize::from(col)] = match (edge, lead) {
						(Edge::Arrow, false) => '▶',
						(Edge::Arrow, true) => '◀',
						(Edge::Round, false) => '◗',
						(Edge::Round, true) => '◖',
						(Edge::Slant, false) => '◤',
						(Edge::Slant, true) => '◢',
						(Edge::Mid, _) => '▌',
					};
				},
				Piece::Line { col, .. } => row[usize::from(col)] = '|',
				Piece::Stripe { col, step, .. } => {
					row[usize::from(col)] = ['░', '▒', '▓'][usize::from(step)];
				},
			}
		}
		row.into_iter().collect()
	}

	/// Two blocks of one color and a third of another, joined to the second.
	/// Every shape but chips covers every column with no gap; text columns
	/// always have a flat background under them.
	#[test]
	fn each_shape_covers_its_strip() {
		let s = strip(&[(3, A, false), (2, A, false), (2, B, true)], false);
		assert_eq!(s.cols, 10);
		let expect = [
			(PromptShape::Rounded, "◖###|####▶"),
			(PromptShape::Pill, "◖###|####◗"),
			(PromptShape::Arrow, "####|####▶"),
			(PromptShape::Slanted, "◢###|####◤"),
			(PromptShape::Square, "####|#####"),
			(PromptShape::Chips, ".(#).(##)."),
			// Auto is Rounded.
			(PromptShape::Auto, "◖###|####▶"),
		];
		for (shape, row) in expect {
			assert_eq!(cover(shape.form(), &s), row, "{shape:?}");
		}
		// Chips lay out without caps: each chip is its blocks' columns, the
		// first at the side's start, a column between chips.
		let chips = strip_in(Form::Chips, &[(3, A, false), (2, A, false), (2, B, true)], false);
		assert_eq!(chips.cols, 8);
		assert_eq!(cover(Form::Chips, &chips), "(#).(##)");
	}

	/// The edges a shell names, each end and divider as named: powerlevel10k's
	/// round separators, heads and tails; its blurred ones, the end's stripes
	/// fading out as the start's fade in; a sharp tail.
	#[test]
	fn a_shells_edges_draw_each_end_and_divider_as_named() {
		let blocks = [(3, A, false), (2, B, false)];
		let round = edges(Cap::Round, Divider::Round, Cap::Round);
		assert_eq!(cover(round, &strip_in(round, &blocks, false)), "◖###◗##◗");
		let blurred = edges(Cap::Fade, Divider::Arrow, Cap::Fade);
		let s = strip_in(blurred, &blocks, false);
		assert_eq!(cover(blurred, &s), "░▒▓###▶##▓▒░");
		assert!(pieces(blurred, &s).contains(&Piece::Stripe {
			col:  11,
			step: 0,
			bg:   B,
			lead: false,
		}));
		let sharp = edges(Cap::Arrow, Divider::Slant, Cap::Flat);
		assert_eq!(cover(sharp, &strip_in(sharp, &blocks, false)), "◀###◤###");
		// A start's ◖ bulges out of the side, its flat edge on the block, on
		// either side.
		let at = Cells { x: 0.0, top: 0.0, w: 8.0, h: 20.0, scale: 1.0 };
		for mirrored in [false, true] {
			let s = strip_in(round, &blocks, mirrored);
			let mid = (f32::from(s.column(0)) + 0.5) * at.w;
			let start = prims(round, &s, at, 0.3, &|_| Rgba::new(0.5, 0.5, 0.5, 1.0))
				.into_iter()
				.find_map(|p| match p {
					Prim::Mask { rect, outline, side, .. } if rect.x < mid && mid < rect.right() => {
						Some((outline, side))
					},
					_ => None,
				});
			let block = if mirrored { Side::Left } else { Side::Right };
			assert_eq!(start, Some((Outline::Half { right: mirrored, solid: true }, block)));
		}
	}

	/// Chips look like the native chips at any size: inset from the row's
	/// top and bottom by about a pixel per 18 of its height (at least a
	/// device pixel), corners about a third of their height, on device
	/// pixels.
	#[test]
	fn chips_stand_off_the_row_with_native_corners() {
		let s = strip_in(Form::Chips, &[(5, A, false), (4, B, false)], false);
		for (w, h, scale) in
			[(7.83, 18.5, 2.0), (7.83, 18.5, 1.0), (15.6, 37.0, 2.0), (6.0, 14.0, 1.5)]
		{
			let at = Cells { x: 0.0, top: 0.0, w, h, scale };
			let rects: Vec<(gfx::Rect, gfx::Radii)> =
				prims(Form::Chips, &s, at, 0.3, &|_| Rgba::new(0.5, 0.5, 0.5, 1.0))
					.into_iter()
					.filter_map(|p| match p {
						Prim::Rect { rect, radii, .. } => Some((rect, radii)),
						Prim::Mask { .. } => None,
					})
					.collect();
			assert_eq!(rects.len(), 2, "one rect per chip");
			// The first chip starts at the side's start; the two leave about
			// three quarters of the column between them bare.
			assert_eq!(rects[0].0.x, 0.0);
			let gap = rects[1].0.x - rects[0].0.right();
			// Both edges on device pixels: off by up to a device pixel each.
			assert!((gap - w * CHIP_GAP).abs() <= 2.0 / scale + 0.01, "gap {gap} of {w} @{scale}");
			for (rect, radii) in rects {
				let inset = rect.y;
				assert!(inset >= 1.0 / scale && inset <= h * 0.08, "inset {inset} of {h} @{scale}");
				assert_eq!(rect.bottom(), (h * scale).round() / scale - inset, "symmetric");
				assert_eq!((rect.y * scale).fract(), 0.0, "on device pixels");
				let r = radii.tl[0] / rect.h;
				assert!((0.3..=0.4).contains(&r), "radius {r} of {} @{scale}", rect.h);
				assert_eq!((radii.tl, radii.bl), (radii.tr, radii.br), "every corner");
			}
		}
	}

	/// Tokyo Night's: three stripes stepping into the first block's color,
	/// a ◗ where the background changes, a rounded end.
	#[test]
	fn the_fade_leads_in_with_stripes_and_rounds_its_joins_and_end() {
		let fade = PromptShape::Fade.form();
		let s = strip_in(fade, &[(3, A, false), (2, B, false)], false);
		assert_eq!(s.cols, 3 + 3 + 1 + 2 + 1);
		assert_eq!(cover(fade, &s), "░▒▓###◗##◗");
		let pieces = pieces(fade, &s);
		assert!(pieces.contains(&Piece::Fill { col: 6, edge: Edge::Round, bg: A, lead: false }));
		assert!(pieces.contains(&Piece::Fill { col: 9, edge: Edge::Round, bg: B, lead: false }));
		assert!(pieces.contains(&Piece::Stripe { col: 2, step: 2, bg: A, lead: true }));
		// Its ◗ bulges from the earlier block's side, which it overlaps.
		assert_eq!(Edge::Round.outline(false).0, Outline::Half { right: true, solid: true });
		assert_eq!(Side::of(Edge::Round.outline(true).0), Side::Right);
		// The stripes step from the background into the block's color.
		let at = Cells { x: 0.0, top: 0.0, w: 8.0, h: 20.0, scale: 2.0 };
		let colors = |c: Color| match c {
			Color::Default => Rgba::new(0.0, 0.0, 0.0, 1.0),
			_ => Rgba::new(1.0, 1.0, 1.0, 1.0),
		};
		let shades: Vec<f32> = prims(fade, &s, at, 0.3, &colors)
			.iter()
			.filter_map(|p| match p {
				Prim::Rect { rect, color, .. } if rect.right() <= 24.0 => Some(color.r()),
				_ => None,
			})
			.collect();
		assert_eq!(shades, STRIPES.to_vec());
	}

	#[test]
	fn a_change_of_background_fills_the_divider_where_the_same_one_draws_a_line() {
		let s = strip(&[(2, A, false), (2, B, false)], false);
		let arrow = pieces(PromptShape::Arrow.form(), &s);
		// The second block's background takes the divider column, the
		// first's arrow drawn over it.
		assert!(arrow.contains(&Piece::Back {
			start: 3,
			end:   6,
			bg:    B,
			first: Round::Flat,
			last:  Round::Flat,
		}));
		assert!(arrow.contains(&Piece::Fill { col: 3, edge: Edge::Arrow, bg: A, lead: false }));
		assert!(!arrow.iter().any(|p| matches!(p, Piece::Line { .. })));
		let same = strip(&[(2, A, false), (2, A, false)], false);
		assert!(pieces(PromptShape::Arrow.form(), &same).contains(&Piece::Line {
			col:  3,
			edge: Edge::Arrow,
			bg:   A,
		}));
		let slanted = pieces(PromptShape::Slanted.form(), &s);
		assert!(slanted.contains(&Piece::Fill { col: 3, edge: Edge::Slant, bg: A, lead: false }));
		let square = pieces(PromptShape::Square.form(), &s);
		assert!(square.contains(&Piece::Fill { col: 3, edge: Edge::Mid, bg: A, lead: false }));
	}

	/// The right side runs from the row's right edge: its first block, its
	/// start cap, lands rightmost.
	#[test]
	fn the_right_side_mirrors_the_left() {
		let mut s = strip(&[(3, A, false), (2, B, false)], true);
		s.col = 20;
		assert_eq!(s.column(0), 27, "the start cap at the right end");
		assert_eq!(s.column(7), 20, "the end cap at the left end");
		assert_eq!(s.span(1, 4), (24, 27), "the first block's text");
		assert!(s.covers(24) && s.covers(26) && s.covers(21) && !s.covers(23) && !s.covers(27));
		assert_eq!(Edge::Arrow.outline(true).0, Outline::Fill(LEFT));
	}

	/// The coverage of `outline` on a `w`×`h` px cell, one row per `Vec`.
	fn coverage(outline: Outline, w: u32, h: u32) -> Vec<Vec<u8>> {
		let mut pix = Pixmap::new(w, h).unwrap();
		rasterize(outline, &mut pix.as_mut());
		pix.pixels()
			.chunks(w as usize)
			.map(|row| row.iter().map(|p| p.alpha()).collect())
			.collect()
	}

	/// A slanted edge meets the backgrounds on both sides: the part left of
	/// the `/` is full along the column's left edge and top, the part right
	/// of it along its right edge and bottom, and together they cover the
	/// column once. The right side fills the other part of the same `/`.
	#[test]
	fn slants_reach_the_cell_edges_and_tile() {
		for (w, h) in [(9, 26), (8, 23), (17, 51)] {
			let (wu, hu) = (w as usize, h as usize);
			for mirrored in [false, true] {
				let (before, line) = Edge::Slant.polygons(mirrored);
				// A start's slant: the same `/`, filled after it.
				let (lead, _) = Edge::Slant.polygons(!mirrored);
				assert_eq!(line, Edge::Slant.polygons(!mirrored).1, "one lean");
				let (left, right) = if mirrored {
					(lead, before)
				} else {
					(before, lead)
				};
				let a = coverage(Outline::Fill(left), w, h);
				let b = coverage(Outline::Fill(right), w, h);
				for (y, row) in a.iter().enumerate().take(hu * 3 / 4) {
					assert_eq!(row[0], 255, "left part's left edge at row {y} of {w}×{h}");
				}
				for (y, row) in b.iter().enumerate().skip(hu / 4) {
					assert_eq!(row[wu - 1], 255, "right part's right edge at row {y} of {w}×{h}");
				}
				assert_eq!(a[0][wu - 2], 255, "left part's top of {w}×{h}");
				assert_eq!(b[hu - 1][1], 255, "right part's bottom of {w}×{h}");
				for (y, (ra, rb)) in a.iter().zip(&b).enumerate() {
					for (x, (&pa, &pb)) in ra.iter().zip(rb).enumerate() {
						let sum = u16::from(pa) + u16::from(pb);
						assert!((250..=260).contains(&sum), "({x},{y}) of {w}×{h}: {pa}+{pb}");
					}
				}
			}
		}
	}

	/// The arrow ends a strip with its base flush against the last block
	/// and its point at the column's far edge; mirrored, the other way.
	#[test]
	fn the_end_arrow_spans_its_column() {
		let (w, h) = (9u32, 26u32);
		let right = coverage(Edge::Arrow.outline(false).0, w, h);
		let left = coverage(Edge::Arrow.outline(true).0, w, h);
		let last = w as usize - 1;
		for y in 2..h as usize - 2 {
			assert_eq!(right[y][0], 255, "▶ base at row {y}");
			assert_eq!(left[y][last], 255, "◀ base at row {y}");
		}
		assert!(right[h as usize / 2][last] > 0 && left[h as usize / 2][0] > 0, "points");
		assert_eq!(right[0][last], 0, "nothing past the slants");
	}

	/// A divider's middle fill takes exactly the half before the line.
	#[test]
	fn the_square_divider_fills_half_its_column() {
		let half = coverage(Edge::Mid.outline(false).0, 10, 20);
		assert!(
			half
				.iter()
				.all(|row| row[..5] == [255; 5] && row[5..] == [0; 5])
		);
		let other = coverage(Edge::Mid.outline(true).0, 10, 20);
		assert!(
			other
				.iter()
				.all(|row| row[..5] == [0; 5] && row[5..] == [255; 5])
		);
	}

	#[test]
	fn divider_lines_are_a_shade_off_their_background() {
		let dark = rule(Rgba::new(0.1, 0.1, 0.1, 1.0), 0.3);
		assert!(dark.r() > 0.1 && dark.r() < 0.5);
		let light = rule(Rgba::new(0.9, 0.9, 0.9, 1.0), 0.3);
		assert!(light.r() < 0.9 && light.r() > 0.5);
	}

	/// `prims` composited on the CPU into a transparent `w`×`h` px pixmap,
	/// moved `shift` device pixels right and down (a layer composited off the
	/// pixel grid): each opaque, so a pixel the bar covers is opaque and one
	/// letting the theme's background through is not.
	fn composite(prims: &[Prim], scale: f32, shift: f32, w: u32, h: u32) -> Pixmap {
		let mut pix = Pixmap::new(w, h).unwrap();
		let at = |x: f32, y: f32| (x.mul_add(scale, shift), y.mul_add(scale, shift));
		let paint = |c: Rgba| {
			let mut p = Paint::default();
			p.set_color_rgba8(
				(c.r() * 255.0) as u8,
				(c.g() * 255.0) as u8,
				(c.b() * 255.0) as u8,
				255,
			);
			p
		};
		for prim in prims {
			match prim {
				Prim::Rect { rect, radii, color } => {
					let (x0, y0) = at(rect.x, rect.y);
					let (x1, y1) = at(rect.right(), rect.bottom());
					let (l, r) = (radii.tl[0] * scale, radii.tr[0] * scale);
					let mut pb = PathBuilder::new();
					pb.move_to(x0 + l, y0);
					pb.line_to(x1 - r, y0);
					pb.cubic_to(x1 - r + K * r, y0, x1, y0 + r - K * r, x1, y0 + r);
					pb.line_to(x1, y1 - r);
					pb.cubic_to(x1, y1 - r + K * r, x1 - r + K * r, y1, x1 - r, y1);
					pb.line_to(x0 + l, y1);
					pb.cubic_to(x0 + l - K * l, y1, x0, y1 - l + K * l, x0, y1 - l);
					pb.line_to(x0, y0 + l);
					pb.cubic_to(x0, y0 + l - K * l, x0 + l - K * l, y0, x0 + l, y0);
					pb.close();
					let path = pb.finish().unwrap();
					pix.fill_path(&path, &paint(*color), FillRule::Winding, Transform::identity(), None);
				},
				Prim::Mask { rect, size, outline, side, color, .. } => {
					let mut mask = Pixmap::new(size[0], size[1]).unwrap();
					rasterize_edge(*outline, *side, &mut mask.as_mut());
					let mut tinted = Pixmap::new(size[0], size[1]).unwrap();
					tinted
						.fill(tiny_skia::Color::from_rgba(color.r(), color.g(), color.b(), 1.0).unwrap());
					let mask = tiny_skia::Mask::from_pixmap(mask.as_ref(), tiny_skia::MaskType::Alpha);
					tinted.apply_mask(&mask);
					let (x, y) = at(rect.x, rect.y);
					let quality = tiny_skia::PixmapPaint {
						quality: tiny_skia::FilterQuality::Bilinear,
						..tiny_skia::PixmapPaint::default()
					};
					pix.draw_pixmap(
						0,
						0,
						tinted.as_ref(),
						&quality,
						Transform::from_translate(x, y),
						None,
					);
				},
			}
		}
		pix
	}

	/// The user's bug: a thin line of the theme's background through the bar
	/// where a divider's column met the next block's cells. At fractional
	/// cell widths, scales and layer offsets, every pixel of a bar between
	/// its caps (its blocks' text and the dividers between them) is the
	/// bar's, in every shape and on both sides.
	#[test]
	fn no_background_shows_through_a_bar() {
		let blocks = [(3, A, false), (4, A, false), (2, B, false), (3, Color::Indexed(1), true)];
		let colors = |c: Color| match c {
			Color::Indexed(i) => Rgba::new(f32::from(i) / 255.0, 0.3, 0.6, 1.0),
			_ => Rgba::new(0.5, 0.5, 0.5, 1.0),
		};
		let forms = PromptShape::ALL.map(PromptShape::form).into_iter().chain([
			edges(Cap::Round, Divider::Round, Cap::Round),
			edges(Cap::Arrow, Divider::Flat, Cap::Fade),
		]);
		for form in forms {
			for mirrored in [false, true] {
				let mut s = strip_in(form, &blocks, mirrored);
				s.col = 3;
				for (w, h, scale) in [(7.83, 24.1, 1.0), (8.43, 18.46, 1.5), (9.61, 25.56, 2.0)] {
					for shift in [0.0, 0.37, 0.5] {
						let at = Cells { x: 14.3, top: 10.7, w, h, scale };
						let prims = prims(form, &s, at, 0.3, &colors);
						let (pw, ph) =
							(((14.3 + 22.0 * w) * scale) as u32 + 4, ((12.0 + h) * scale) as u32 + 4);
						let pix = composite(&prims, scale, shift, pw, ph);
						let dev = |v: f32| v.mul_add(scale, shift);
						// The text columns of each chip, or of the whole bar.
						let spans: Vec<(u16, u16)> = if form == Form::Chips {
							let mut spans: Vec<(u16, u16)> = Vec::new();
							for slab in &s.blocks {
								let next = s.span(slab.at, slab.at + slab.cols);
								match spans.last_mut() {
									Some(last) if last.1 == next.0 || last.0 == next.1 => {
										*last = (last.0.min(next.0), last.1.max(next.1));
									},
									_ => spans.push(next),
								}
							}
							spans
						} else {
							let last = s.blocks[s.blocks.len() - 1];
							vec![s.span(s.blocks[0].at, last.at + last.cols)]
						};
						let (y0, y1) = (dev(10.7 + h * 0.35) as u32, dev(10.7 + h * 0.65) as u32);
						for (a, b) in spans {
							let (x0, x1) = (
								dev(14.3 + f32::from(a) * w) as u32 + 2,
								dev(14.3 + f32::from(b) * w) as u32 - 2,
							);
							for y in y0..y1 {
								for x in x0..x1 {
									let alpha = pix.pixel(x, y).unwrap().alpha();
									assert_eq!(
										alpha, 255,
										"{form:?} mirrored {mirrored} at ({x},{y}), cell {w}×{h} @{scale} \
										 shifted {shift}"
									);
								}
							}
						}
					}
				}
			}
		}
	}

	/// A filled edge's mask carries its full side on into the block it
	/// belongs to, so the two overlap.
	#[test]
	fn a_filled_edge_overlaps_its_block() {
		let mut pix = Pixmap::new(9 + OVERLAP, 24).unwrap();
		rasterize_edge(Outline::Fill(RIGHT), Side::Left, &mut pix.as_mut());
		let alpha = |x: u32, y: u32| pix.pixel(x, y).unwrap().alpha();
		for y in 2..22 {
			assert_eq!(alpha(0, y), 255, "the overlap at row {y}");
			assert_eq!(alpha(OVERLAP, y), 255, "the base at row {y}");
		}
		assert!(alpha(9, 12) > 0 && alpha(9, 0) == 0, "the point");
		let mut pix = Pixmap::new(9 + OVERLAP, 24).unwrap();
		rasterize_edge(Outline::Fill(LEFT), Side::Right, &mut pix.as_mut());
		assert!((2..22).all(|y| pix.pixel(9, y).unwrap().alpha() == 255), "mirrored overlap");
		assert_eq!(Side::of(Outline::Fill(LOWER_RIGHT)), Side::Right);
		assert_eq!(Side::of(Outline::Fill(UPPER_LEFT)), Side::Left);
	}

	/// Snapped like the cells' backgrounds, so the edges meet them without a
	/// seam at any origin.
	#[test]
	fn the_sprite_box_is_snapped_like_the_backgrounds() {
		for scale in [1.0, 2.0, 1.5] {
			let snap = |v: f32| (v * scale).round() / scale;
			for x in [0.0, 3.3, 7.75, 101.6] {
				let rect = gfx::Rect::new(x, 12.4, 8.43, 23.0);
				let (b, size) = device_box(rect, scale).unwrap();
				assert_eq!((b.x, b.right()), (snap(x), snap(x + 8.43)));
				assert_eq!((b.y, b.bottom()), (snap(12.4), snap(35.4)));
				assert_eq!(size, [(b.w * scale).round() as u32, (b.h * scale).round() as u32]);
			}
		}
	}
}
