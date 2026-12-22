//! Box-drawing glyphs (U+2500–U+257F) painted as strokes on the cell grid
//! instead of as font glyphs.
//!
//! Most faces draw a box-drawing stroke wider than its advance — SF Mono's
//! `─` ink spans 1538 units to a 1266-unit advance — so tiling the glyphs
//! double-inks every cell seam into a dark bead, and a ~0.7 px stroke reads
//! as a dashed line. One arm per cell edge, snapped to device pixels, tiles
//! exactly: neighbours abut without overlap, so a border is a continuous
//! crisp line whatever the face. Block elements are filled parts of the cell
//! instead ([`crate::blocks`]).

use std::f32::consts::FRAC_PI_2;

use aiden_ui::{PaintCx, gfx};

/// Which stroke family an arm uses; `Nil` is an absent arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Weight {
	Nil,
	Light,
	Heavy,
	Double,
}

/// How a dashed arm is broken up (Unicode's `DOUBLE`/`TRIPLE`/`QUADRUPLE
/// DASH`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dash {
	Solid,
	Double,
	Triple,
	Quad,
}

/// A diagonal (U+2571–U+2573).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Diag {
	None,
	Slash,
	Backslash,
	Cross,
}

/// A box-drawing glyph: the arm reaching each cell edge (drawn from the cell
/// centre), the dash pattern of a dashed arm, and the rounded / diagonal
/// shapes Unicode folds into the block.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Shape {
	l:     Weight,
	r:     Weight,
	u:     Weight,
	d:     Weight,
	dash:  Dash,
	/// The elbow is a quarter arc (U+256D–U+2570).
	round: bool,
	diag:  Diag,
}

impl Shape {
	/// Solid arms, no elbow arc or diagonal.
	const fn arms(l: Weight, r: Weight, u: Weight, d: Weight) -> Self {
		Self { l, r, u, d, dash: Dash::Solid, round: false, diag: Diag::None }
	}

	/// Dashed arms (U+2504–U+250B, U+254C–U+254F).
	const fn dashed(l: Weight, r: Weight, u: Weight, d: Weight, dash: Dash) -> Self {
		Self { l, r, u, d, dash, round: false, diag: Diag::None }
	}

	/// A rounded elbow between the two arms present.
	const fn arc(l: Weight, r: Weight, u: Weight, d: Weight) -> Self {
		Self { l, r, u, d, dash: Dash::Solid, round: true, diag: Diag::None }
	}

	/// A diagonal, with no arms.
	const fn diagonal(diag: Diag) -> Self {
		let n = Weight::Nil;
		Self { l: n, r: n, u: n, d: n, dash: Dash::Solid, round: false, diag }
	}
}

/// The strokes of box-drawing `c` (U+2500–U+257F), or `None` for any other
/// character.
pub const fn shape(c: char) -> Option<Shape> {
	use Weight::{Double as D, Heavy as H, Light as L, Nil as N};
	Some(match c {
		'\u{2500}' => Shape::arms(L, L, N, N),
		'\u{2501}' => Shape::arms(H, H, N, N),
		'\u{2502}' => Shape::arms(N, N, L, L),
		'\u{2503}' => Shape::arms(N, N, H, H),
		'\u{2504}' => Shape::dashed(L, L, N, N, Dash::Triple),
		'\u{2505}' => Shape::dashed(H, H, N, N, Dash::Triple),
		'\u{2506}' => Shape::dashed(N, N, L, L, Dash::Triple),
		'\u{2507}' => Shape::dashed(N, N, H, H, Dash::Triple),
		'\u{2508}' => Shape::dashed(L, L, N, N, Dash::Quad),
		'\u{2509}' => Shape::dashed(H, H, N, N, Dash::Quad),
		'\u{250a}' => Shape::dashed(N, N, L, L, Dash::Quad),
		'\u{250b}' => Shape::dashed(N, N, H, H, Dash::Quad),
		'\u{250c}' => Shape::arms(N, L, N, L),
		'\u{250d}' => Shape::arms(N, H, N, L),
		'\u{250e}' => Shape::arms(N, L, N, H),
		'\u{250f}' => Shape::arms(N, H, N, H),
		'\u{2510}' => Shape::arms(L, N, N, L),
		'\u{2511}' => Shape::arms(H, N, N, L),
		'\u{2512}' => Shape::arms(L, N, N, H),
		'\u{2513}' => Shape::arms(H, N, N, H),
		'\u{2514}' => Shape::arms(N, L, L, N),
		'\u{2515}' => Shape::arms(N, H, L, N),
		'\u{2516}' => Shape::arms(N, L, H, N),
		'\u{2517}' => Shape::arms(N, H, H, N),
		'\u{2518}' => Shape::arms(L, N, L, N),
		'\u{2519}' => Shape::arms(H, N, L, N),
		'\u{251a}' => Shape::arms(L, N, H, N),
		'\u{251b}' => Shape::arms(H, N, H, N),
		'\u{251c}' => Shape::arms(N, L, L, L),
		'\u{251d}' => Shape::arms(N, H, L, L),
		'\u{251e}' => Shape::arms(N, L, H, L),
		'\u{251f}' => Shape::arms(N, L, L, H),
		'\u{2520}' => Shape::arms(N, L, H, H),
		'\u{2521}' => Shape::arms(N, H, H, L),
		'\u{2522}' => Shape::arms(N, H, L, H),
		'\u{2523}' => Shape::arms(N, H, H, H),
		'\u{2524}' => Shape::arms(L, N, L, L),
		'\u{2525}' => Shape::arms(H, N, L, L),
		'\u{2526}' => Shape::arms(L, N, H, L),
		'\u{2527}' => Shape::arms(L, N, L, H),
		'\u{2528}' => Shape::arms(L, N, H, H),
		'\u{2529}' => Shape::arms(H, N, H, L),
		'\u{252a}' => Shape::arms(H, N, L, H),
		'\u{252b}' => Shape::arms(H, N, H, H),
		'\u{252c}' => Shape::arms(L, L, N, L),
		'\u{252d}' => Shape::arms(H, L, N, L),
		'\u{252e}' => Shape::arms(L, H, N, L),
		'\u{252f}' => Shape::arms(H, H, N, L),
		'\u{2530}' => Shape::arms(L, L, N, H),
		'\u{2531}' => Shape::arms(H, L, N, H),
		'\u{2532}' => Shape::arms(L, H, N, H),
		'\u{2533}' => Shape::arms(H, H, N, H),
		'\u{2534}' => Shape::arms(L, L, L, N),
		'\u{2535}' => Shape::arms(H, L, L, N),
		'\u{2536}' => Shape::arms(L, H, L, N),
		'\u{2537}' => Shape::arms(H, H, L, N),
		'\u{2538}' => Shape::arms(L, L, H, N),
		'\u{2539}' => Shape::arms(H, L, H, N),
		'\u{253a}' => Shape::arms(L, H, H, N),
		'\u{253b}' => Shape::arms(H, H, H, N),
		'\u{253c}' => Shape::arms(L, L, L, L),
		'\u{253d}' => Shape::arms(H, L, L, L),
		'\u{253e}' => Shape::arms(L, H, L, L),
		'\u{253f}' => Shape::arms(H, H, L, L),
		'\u{2540}' => Shape::arms(L, L, H, L),
		'\u{2541}' => Shape::arms(L, L, L, H),
		'\u{2542}' => Shape::arms(L, L, H, H),
		'\u{2543}' => Shape::arms(H, L, H, L),
		'\u{2544}' => Shape::arms(L, H, H, L),
		'\u{2545}' => Shape::arms(H, L, L, H),
		'\u{2546}' => Shape::arms(L, H, L, H),
		'\u{2547}' => Shape::arms(H, H, H, L),
		'\u{2548}' => Shape::arms(H, H, L, H),
		'\u{2549}' => Shape::arms(H, L, H, H),
		'\u{254a}' => Shape::arms(L, H, H, H),
		'\u{254b}' => Shape::arms(H, H, H, H),
		'\u{254c}' => Shape::dashed(L, L, N, N, Dash::Double),
		'\u{254d}' => Shape::dashed(H, H, N, N, Dash::Double),
		'\u{254e}' => Shape::dashed(N, N, L, L, Dash::Double),
		'\u{254f}' => Shape::dashed(N, N, H, H, Dash::Double),
		'\u{2550}' => Shape::arms(D, D, N, N),
		'\u{2551}' => Shape::arms(N, N, D, D),
		'\u{2552}' => Shape::arms(N, D, N, L),
		'\u{2553}' => Shape::arms(N, L, N, D),
		'\u{2554}' => Shape::arms(N, D, N, D),
		'\u{2555}' => Shape::arms(D, N, N, L),
		'\u{2556}' => Shape::arms(L, N, N, D),
		'\u{2557}' => Shape::arms(D, N, N, D),
		'\u{2558}' => Shape::arms(N, D, L, N),
		'\u{2559}' => Shape::arms(N, L, D, N),
		'\u{255a}' => Shape::arms(N, D, D, N),
		'\u{255b}' => Shape::arms(D, N, L, N),
		'\u{255c}' => Shape::arms(L, N, D, N),
		'\u{255d}' => Shape::arms(D, N, D, N),
		'\u{255e}' => Shape::arms(N, D, L, L),
		'\u{255f}' => Shape::arms(N, L, D, D),
		'\u{2560}' => Shape::arms(N, D, D, D),
		'\u{2561}' => Shape::arms(D, N, L, L),
		'\u{2562}' => Shape::arms(L, N, D, D),
		'\u{2563}' => Shape::arms(D, N, D, D),
		'\u{2564}' => Shape::arms(D, D, N, L),
		'\u{2565}' => Shape::arms(L, L, N, D),
		'\u{2566}' => Shape::arms(D, D, N, D),
		'\u{2567}' => Shape::arms(D, D, L, N),
		'\u{2568}' => Shape::arms(L, L, D, N),
		'\u{2569}' => Shape::arms(D, D, D, N),
		'\u{256a}' => Shape::arms(D, D, L, L),
		'\u{256b}' => Shape::arms(L, L, D, D),
		'\u{256c}' => Shape::arms(D, D, D, D),
		'\u{256d}' => Shape::arc(N, L, N, L),
		'\u{256e}' => Shape::arc(L, N, N, L),
		'\u{256f}' => Shape::arc(L, N, L, N),
		'\u{2570}' => Shape::arc(N, L, L, N),
		'\u{2571}' => Shape::diagonal(Diag::Slash),
		'\u{2572}' => Shape::diagonal(Diag::Backslash),
		'\u{2573}' => Shape::diagonal(Diag::Cross),
		'\u{2574}' => Shape::arms(L, N, N, N),
		'\u{2575}' => Shape::arms(N, N, L, N),
		'\u{2576}' => Shape::arms(N, L, N, N),
		'\u{2577}' => Shape::arms(N, N, N, L),
		'\u{2578}' => Shape::arms(H, N, N, N),
		'\u{2579}' => Shape::arms(N, N, H, N),
		'\u{257a}' => Shape::arms(N, H, N, N),
		'\u{257b}' => Shape::arms(N, N, N, H),
		'\u{257c}' => Shape::arms(L, H, N, N),
		'\u{257d}' => Shape::arms(N, N, L, H),
		'\u{257e}' => Shape::arms(H, L, N, N),
		'\u{257f}' => Shape::arms(N, N, H, L),
		_ => return None,
	})
}

/// The cell a box-drawing glyph occupies, in the geometry its strokes are
/// built from.
struct Cell {
	x0:    f32,
	y0:    f32,
	w:     f32,
	h:     f32,
	/// Snapped centre lines, where arms meet.
	mid_x: f32,
	mid_y: f32,
	/// Stroke thicknesses.
	light: f32,
	heavy: f32,
	scale: f32,
}

impl Cell {
	fn new(rect: gfx::Rect, scale: f32) -> Self {
		let snap = |v: f32| (v * scale).round() / scale;
		// At least one device pixel, so a stroke stays visible on a small cell.
		let dev = |v: f32| (v * scale).round().max(1.0) / scale;
		let center = rect.center();
		Self {
			x0: rect.x,
			y0: rect.y,
			w: rect.w,
			h: rect.h,
			mid_x: snap(center.x),
			mid_y: snap(center.y),
			light: dev(rect.w / 8.0),
			heavy: dev(rect.w / 4.0),
			scale,
		}
	}

	const fn thick(&self, weight: Weight) -> f32 {
		match weight {
			Weight::Heavy => self.heavy,
			_ => self.light,
		}
	}

	/// A horizontal band from `xa` to `xb` centred on `y`, on device pixels.
	fn hband(&self, xa: f32, xb: f32, y: f32, t: f32) -> gfx::Rect {
		let snap = |v: f32| (v * self.scale).round() / self.scale;
		let x = snap(xa.min(xb));
		let y = snap(y - t * 0.5);
		gfx::Rect::new(x, y, snap(xa.max(xb)) - x, t)
	}

	/// A vertical band from `ya` to `yb` centred on `x`, on device pixels.
	fn vband(&self, ya: f32, yb: f32, x: f32, t: f32) -> gfx::Rect {
		let snap = |v: f32| (v * self.scale).round() / self.scale;
		let y = snap(ya.min(yb));
		let x = snap(x - t * 0.5);
		gfx::Rect::new(x, y, t, snap(ya.max(yb)) - y)
	}

	/// A band `t` thick along `side`'s arm, from the cell edge to `reach`
	/// past the centre (negative: stopping short of it).
	fn arm(&self, side: Side, reach: f32, t: f32) -> gfx::Rect {
		match side {
			Side::L => self.hband(self.x0, self.mid_x + reach, self.mid_y, t),
			Side::R => self.hband(self.mid_x - reach, self.x0 + self.w, self.mid_y, t),
			Side::U => self.vband(self.y0, self.mid_y + reach, self.mid_x, t),
			Side::D => self.vband(self.mid_y - reach, self.y0 + self.h, self.mid_x, t),
		}
	}

	/// How far a perpendicular arm of `weight` spreads either side of its
	/// centre line.
	fn half(&self, weight: Weight) -> f32 {
		match weight {
			Weight::Nil => 0.0,
			Weight::Light => self.light * 0.5,
			Weight::Heavy => self.heavy * 0.5,
			Weight::Double => self.light * 1.5,
		}
	}

	/// How far past the centre an arm of `weight` reaches: its ink, and for
	/// a double line its hollow (the gap between the two strokes), which is
	/// cut out afterwards. `opposite` is the arm on the same axis, `perp`
	/// the two across it. The cases are the junctions a font draws: a
	/// single line runs to the far side of what it meets, a double meeting
	/// a double nests its strokes, a double crossed by a single line is cut.
	fn reach(&self, weight: Weight, opposite: Weight, perp: [Weight; 2]) -> (f32, f32) {
		let l = self.light;
		let p = self.half(perp[0]).max(self.half(perp[1]));
		let doubles = perp.iter().filter(|&&w| w == Weight::Double).count();
		let crossed = perp.iter().all(|&w| w != Weight::Nil);
		match weight {
			Weight::Nil => (0.0, 0.0),
			// Stop at the near stroke of a double that runs straight through
			// (╟'s branch); else run to the far side of what is met (╓, ┌).
			Weight::Light | Weight::Heavy if doubles == 2 => (-0.5 * l, 0.0),
			Weight::Light | Weight::Heavy if doubles == 1 => (1.5 * l, 0.0),
			Weight::Light | Weight::Heavy => (p, 0.0),
			// Doubles meeting: outer strokes join, inner ones nest (╔ ╦ ╬).
			Weight::Double if doubles > 0 => (1.5 * l, 0.5 * l),
			// A plain double line, or one a single branch leaves (╤, ╟):
			// both strokes run straight on.
			Weight::Double if p == 0.0 || (!crossed && opposite == Weight::Double) => (0.0, 0.0),
			// Ending at or crossed by a single line (╒, ╞, ╪): the strokes
			// meet it, the hollow stops at its far side.
			Weight::Double => (p, -p),
		}
	}
}

/// Where box drawing puts a cell's light lines through its centre, in device
/// pixels from the top left of the cell's device box
/// ([`crate::shape::device_box`]): the left edge of │ (`x`), the top of ─
/// (`y`) and their `width`. Glyphs rasterized as masks ([`crate::branch`])
/// draw their lines there, so they run on into the box drawing beside them
/// without a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axes {
	pub x:     u16,
	pub y:     u16,
	pub width: u16,
}

impl Axes {
	/// The axes of the cell `rect` (the character's box on the grid) at
	/// `scale`.
	pub fn of(rect: gfx::Rect, scale: f32) -> Self {
		let cell = Cell::new(rect, scale);
		let v = cell.vband(cell.y0, cell.mid_y, cell.mid_x, cell.light);
		let h = cell.hband(cell.x0, cell.mid_x, cell.mid_y, cell.light);
		let px = |v: f32, from: f32| ((v * scale).round() - (from * scale).round()).max(0.0) as u16;
		Self { x: px(v.x, rect.x), y: px(h.y, rect.y), width: px(cell.light, 0.0) }
	}
}

#[derive(Clone, Copy)]
enum Side {
	L,
	R,
	U,
	D,
}

/// The solid strokes of a line glyph as non-overlapping rects on device
/// pixels: every arm's ink, minus double lines' hollows. Overlap would
/// double-ink junctions under a translucent pen (dim text, faded colors).
fn lines(shape: Shape, cell: &Cell) -> Vec<gfx::Rect> {
	let mut ink = Vec::new();
	let mut hollow = Vec::new();
	let arms = [
		(Side::L, shape.l, shape.r, [shape.u, shape.d]),
		(Side::R, shape.r, shape.l, [shape.u, shape.d]),
		(Side::U, shape.u, shape.d, [shape.l, shape.r]),
		(Side::D, shape.d, shape.u, [shape.l, shape.r]),
	];
	for (side, weight, opposite, perp) in arms {
		let (outer, inner) = cell.reach(weight, opposite, perp);
		match weight {
			Weight::Nil => {},
			Weight::Double => {
				ink.push(cell.arm(side, outer, 3.0 * cell.light));
				hollow.push(cell.arm(side, inner, cell.light));
			},
			w => ink.push(cell.arm(side, outer, cell.thick(w))),
		}
	}
	region(&ink, &hollow)
}

/// `pos` minus `neg` as disjoint rects: swept in horizontal slabs between
/// every edge, each slab's covered spans emitted once, and a slab with the
/// same spans as the one above folded into it.
fn region(pos: &[gfx::Rect], neg: &[gfx::Rect]) -> Vec<gfx::Rect> {
	let mut ys: Vec<f32> = pos
		.iter()
		.chain(neg)
		.flat_map(|r| [r.y, r.bottom()])
		.collect();
	ys.sort_by(f32::total_cmp);
	ys.dedup();
	let mut out: Vec<gfx::Rect> = Vec::new();
	// The previous slab's spans and the rects they extend.
	let mut above: (Vec<(f32, f32)>, std::ops::Range<usize>) = (Vec::new(), 0..0);
	for &[ya, yb] in ys.array_windows() {
		let spans = subtract(&spans_at(pos, ya, yb), &spans_at(neg, ya, yb));
		let joins = !spans.is_empty()
			&& spans == above.0
			&& out.get(above.1.start).is_some_and(|r| r.bottom() == ya);
		if joins {
			for r in &mut out[above.1.clone()] {
				r.h = yb - r.y;
			}
		} else {
			let start = out.len();
			out.extend(
				spans
					.iter()
					.map(|&(a, b)| gfx::Rect::new(a, ya, b - a, yb - ya)),
			);
			above = (spans, start..out.len());
		}
	}
	out
}

/// The merged x spans of `rects` covering the slab `ya..yb`.
fn spans_at(rects: &[gfx::Rect], ya: f32, yb: f32) -> Vec<(f32, f32)> {
	let mut spans: Vec<(f32, f32)> = rects
		.iter()
		.filter(|r| !r.is_empty() && r.y <= ya && r.bottom() >= yb)
		.map(|r| (r.x, r.right()))
		.collect();
	spans.sort_by(|a, b| a.0.total_cmp(&b.0));
	let mut merged: Vec<(f32, f32)> = Vec::with_capacity(spans.len());
	for (a, b) in spans {
		match merged.last_mut() {
			Some(last) if a <= last.1 => last.1 = last.1.max(b),
			_ => merged.push((a, b)),
		}
	}
	merged
}

/// Sorted disjoint spans `a` minus sorted disjoint spans `b`.
fn subtract(a: &[(f32, f32)], b: &[(f32, f32)]) -> Vec<(f32, f32)> {
	let mut out = Vec::new();
	for &(mut lo, hi) in a {
		for &(cut_lo, cut_hi) in b {
			if cut_hi <= lo || cut_lo >= hi {
				continue;
			}
			if cut_lo > lo {
				out.push((lo, cut_lo));
			}
			lo = lo.max(cut_hi);
		}
		if lo < hi {
			out.push((lo, hi));
		}
	}
	out
}

/// Paints box-drawing `shape` into `rect` (the character's box on the grid),
/// tinted `paint`.
pub fn draw(cx: &mut PaintCx<'_>, shape: Shape, rect: gfx::Rect, scale: f32, paint: &gfx::Paint) {
	if rect.w <= 0.0 || rect.h <= 0.0 {
		return;
	}
	let cell = Cell::new(rect, scale);
	if shape.diag != Diag::None {
		diagonal(cx, shape.diag, &cell, paint);
		return;
	}
	if shape.dash != Dash::Solid {
		dashed(cx, shape, &cell, paint);
		return;
	}
	if shape.round {
		rounded(cx, shape, &cell, paint);
		return;
	}
	for rect in lines(shape, &cell) {
		fill(cx, rect, paint);
	}
}

fn fill(cx: &mut PaintCx<'_>, rect: gfx::Rect, paint: &gfx::Paint) {
	if !rect.is_empty() {
		cx.scene.fill(rect, gfx::Radii::ZERO, paint);
	}
}

/// A dashed horizontal or vertical cell: `n` dashes, each centred in an
/// `n`th of the cell, so the gap across a cell seam (two half gaps) matches
/// the gaps inside it and a run of cells keeps an even rhythm.
fn dashes(shape: Shape, cell: &Cell) -> Vec<gfx::Rect> {
	let (horizontal, weight) = match (shape.l, shape.r, shape.u, shape.d) {
		(l, r, Weight::Nil, Weight::Nil) if l != Weight::Nil && r != Weight::Nil => (true, l),
		(Weight::Nil, Weight::Nil, u, d) if u != Weight::Nil && d != Weight::Nil => (false, u),
		_ => return Vec::new(),
	};
	let n: u8 = match shape.dash {
		Dash::Double => 2,
		Dash::Triple => 3,
		Dash::Quad => 4,
		Dash::Solid => return Vec::new(),
	};
	let t = cell.thick(weight);
	let (start, len) = if horizontal {
		(cell.x0, cell.w)
	} else {
		(cell.y0, cell.h)
	};
	let seg = len / f32::from(n);
	(0..n)
		.map(|i| {
			let a = start + f32::from(i) * seg + seg * 0.25;
			let b = a + seg * 0.5;
			if horizontal {
				cell.hband(a, b, cell.mid_y, t)
			} else {
				cell.vband(a, b, cell.mid_x, t)
			}
		})
		.collect()
}

fn dashed(cx: &mut PaintCx<'_>, shape: Shape, cell: &Cell, paint: &gfx::Paint) {
	for rect in dashes(shape, cell) {
		fill(cx, rect, paint);
	}
}

/// The diagonals of U+2571–U+2573, corner to corner. The strokes run past
/// the corners and are clipped to the cell: a butt cap ends square to the
/// stroke, so an unclipped end pokes into the neighbouring cells and
/// overlaps the next diagonal of a run.
fn diagonal(cx: &mut PaintCx<'_>, diag: Diag, cell: &Cell, paint: &gfx::Paint) {
	let (x0, y0, x1, y1) = (cell.x0, cell.y0, cell.x0 + cell.w, cell.y0 + cell.h);
	// Along the diagonal, one stroke width past each corner.
	let len = cell.w.hypot(cell.h);
	let off = gfx::Vec2::new(cell.w, cell.h) / len * cell.light;
	let slash = [gfx::Vec2::new(x1 + off.x, y0 - off.y), gfx::Vec2::new(x0 - off.x, y1 + off.y)];
	let backslash = [gfx::Vec2::new(x0 - off.x, y0 - off.y), gfx::Vec2::new(x1 + off.x, y1 + off.y)];
	cx.scene
		.push_clip(gfx::Rect::new(x0, y0, cell.w, cell.h), gfx::Radii::ZERO);
	match diag {
		Diag::Slash => cx.scene.stroke(&slash, cell.light, paint, None, false),
		Diag::Backslash => cx.scene.stroke(&backslash, cell.light, paint, None, false),
		Diag::Cross => {
			cx.scene.stroke(&slash, cell.light, paint, None, false);
			cx.scene.stroke(&backslash, cell.light, paint, None, false);
		},
		Diag::None => {},
	}
	cx.scene.pop_clip();
}

/// A rounded elbow (U+256D–U+2570).
fn rounded(cx: &mut PaintCx<'_>, shape: Shape, cell: &Cell, paint: &gfx::Paint) {
	let (vertical, horizontal, arc) = elbow(shape, cell);
	fill(cx, vertical, paint);
	fill(cx, horizontal, paint);
	cx.scene.stroke(&arc, cell.light, paint, None, false);
}

/// A rounded elbow's vertical arm, horizontal arm and the quarter arc
/// joining them. The arc has radius `r` and is centred `r` into the
/// quadrant the arms open toward; each arm runs from its cell edge to where
/// the arc leaves off, so nothing pokes past the bend.
fn elbow(shape: Shape, cell: &Cell) -> (gfx::Rect, gfx::Rect, Vec<gfx::Vec2>) {
	// +1 toward the right / bottom arm, -1 toward the left / top one.
	let sx = if shape.r == Weight::Nil { -1.0 } else { 1.0 };
	let sy = if shape.d == Weight::Nil { -1.0 } else { 1.0 };
	let (x_edge, y_edge) = (
		if sx > 0.0 { cell.x0 + cell.w } else { cell.x0 },
		if sy > 0.0 { cell.y0 + cell.h } else { cell.y0 },
	);
	// The centre lines the snapped bands (and a neighbouring ─ or │) are
	// really drawn on, so the arc meets them without a half-pixel step.
	let probe = cell.vband(cell.y0, y_edge, cell.mid_x, cell.light);
	let mx = probe.center().x;
	let probe = cell.hband(cell.x0, x_edge, cell.mid_y, cell.light);
	let my = probe.center().y;
	let r = (x_edge - mx).abs().min((y_edge - my).abs());
	let vertical = cell.vband(my + sy * r, y_edge, mx, cell.light);
	let horizontal = cell.hband(mx + sx * r, x_edge, my, cell.light);
	// From the vertical arm's end (t = 0) to the horizontal arm's (t = π/2).
	let (ax, ay) = (mx + sx * r, my + sy * r);
	const STEPS: usize = 8;
	let arc = (0..=STEPS)
		.map(|i| {
			#[expect(clippy::cast_precision_loss, reason = "arc subdivision")]
			let t = FRAC_PI_2 * i as f32 / STEPS as f32;
			gfx::Vec2::new(ax - sx * r * t.cos(), ay - sy * r * t.sin())
		})
		.collect();
	(vertical, horizontal, arc)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A 17 px tall cell `w` wide at `x`, on the device grid (scale 1).
	fn cell(x: f32, w: f32) -> Cell {
		Cell::new(gfx::Rect::new(x, 0.0, w, 17.0), 1.0)
	}

	/// A 16×32 cell at the origin: light strokes 2 px, centre (8, 16), so
	/// a double line's strokes are rows 13–14 and 17–18 around a hollow at
	/// 15–16.
	fn big() -> Cell {
		Cell::new(gfx::Rect::new(0.0, 0.0, 16.0, 32.0), 1.0)
	}

	/// How many of `rects` cover pixel (`x`, `y`).
	fn hits(rects: &[gfx::Rect], x: f32, y: f32) -> usize {
		let (px, py) = (x + 0.5, y + 0.5);
		rects
			.iter()
			.filter(|r| r.x <= px && px < r.right() && r.y <= py && py < r.bottom())
			.count()
	}

	/// The pixels of `c`'s glyph, `#` inked, one string per row.
	fn raster(c: char) -> Vec<String> {
		let cell = big();
		let rects = lines(shape(c).unwrap(), &cell);
		(0..32)
			.map(|y| {
				(0..16)
					.map(|x| {
						if hits(&rects, x as f32, y as f32) > 0 {
							'#'
						} else {
							'.'
						}
					})
					.collect()
			})
			.collect()
	}

	/// The original bug: a font glyph overshoots its advance, so neighbours
	/// double-ink the seam. Our strokes must abut exactly, on fractional
	/// widths especially.
	#[test]
	fn a_horizontal_run_has_no_seam_between_cells() {
		for c in ['\u{2500}', '\u{2550}'] {
			for w in [8.0, 7.5, 8.4] {
				let (a, b) = (cell(0.0, w), cell(w, w));
				let (ra, rb) = (lines(shape(c).unwrap(), &a), lines(shape(c).unwrap(), &b));
				let right = ra.iter().map(|r| r.right()).fold(f32::MIN, f32::max);
				let left = rb.iter().map(|r| r.x).fold(f32::MAX, f32::min);
				assert_eq!(right, left, "{c} seam at width {w}");
				let rows = |rs: &[gfx::Rect]| rs.iter().map(|r| (r.y, r.h)).collect::<Vec<_>>();
				assert_eq!(rows(&ra), rows(&rb), "{c} bands at width {w}");
			}
		}
	}

	/// Overlapping rects double-ink under a translucent pen (dim text):
	/// junctions showed darker dots. And a corner's arms each stopped at
	/// the centre, leaving its outer corner pixel blank.
	#[test]
	fn junctions_are_inked_once_and_corners_are_closed() {
		let c = big();
		for cp in 0x2500..=0x257f {
			let s = shape(char::from_u32(cp).unwrap()).unwrap();
			if s.dash != Dash::Solid || s.round || s.diag != Diag::None {
				continue;
			}
			let rects = lines(s, &c);
			for y in 0..32 {
				for x in 0..16 {
					assert!(hits(&rects, x as f32, y as f32) <= 1, "U+{cp:04X} overlaps at ({x}, {y})");
				}
			}
		}
		// ┌'s outer corner: the vertical's left edge on the horizontal's top row.
		assert_eq!(&raster('\u{250c}')[15][7..9], "##");
	}

	/// Double junctions must join like a font's: the bug drew each arm's two
	/// strokes in isolation, so they ran through one another.
	#[test]
	fn double_junctions_break_and_join_their_strokes() {
		// ╦: the top stroke runs through, the bottom one opens for the down arm.
		let t = raster('\u{2566}');
		assert_eq!(t[13], "################");
		assert_eq!(t[17], "#######..#######");
		// ╬: four corner pieces, nothing through the centre.
		let x = raster('\u{256c}');
		assert_eq!(x[13], "#######..#######");
		assert_eq!(x[15], "................");
		// ╔: the strokes nest; the outer corner is closed.
		let corner = raster('\u{2554}');
		assert_eq!(corner[13], ".....###########");
		assert_eq!(corner[15], ".....##.........");
		assert_eq!(corner[17], ".....##..#######");
		// ╠: the left stroke runs on, the right one opens for the branch.
		let tee = raster('\u{2560}');
		assert_eq!(tee[15], ".....##.........");
	}

	/// A single line meeting a double: it reaches the far stroke where the
	/// double ends (╓) but only the near one where it runs on (╟), and a
	/// double ending at a single line starts at it without poking past (╒).
	#[test]
	fn mixed_single_and_double_lines_join() {
		let ending = raster('\u{2553}');
		assert_eq!(ending[16], ".....###########");
		let through = raster('\u{255f}');
		assert_eq!(through[16], ".....##..#######");
		assert_eq!(through[20], ".....##..##.....");
		let corner = raster('\u{2552}');
		assert_eq!(corner[13], ".......#########");
		assert_eq!(corner[15], ".......##.......");
		assert_eq!(corner[17], ".......#########");
		// ╪ / ╫: a single line crossing a double runs through its hollow.
		assert_eq!(raster('\u{256a}')[15], ".......##.......");
		assert_eq!(raster('\u{256b}')[15], "################");
	}

	/// Dashes used to start and end at the cell edges, so neighbours fused
	/// into double-length dashes at every seam (a gap of 0). Snapping to
	/// pixels may still leave one gap a pixel off when `n` does not divide
	/// the cell.
	#[test]
	fn dashes_keep_one_rhythm_across_cell_seams() {
		let c = big();
		for ch in ['\u{2504}', '\u{254c}', '\u{2508}'] {
			let d = dashes(shape(ch).unwrap(), &c);
			let gap = d[1].x - d[0].right();
			let seam = d[0].x + (c.w - d[d.len() - 1].right());
			assert!(seam > 0.0 && (gap - seam).abs() <= 1.0, "{ch}: gap {gap}, seam {seam}");
		}
	}

	/// The bug: ╭'s vertical arm started `r` *above* the centre and ╰'s ran
	/// `r` below it, so a prompt's ╭─ / ╰─ grew stubs past the bend. Each arm
	/// must lie wholly on its own side and meet the arc's ends.
	#[test]
	fn a_rounded_elbow_stays_on_the_side_of_its_arms() {
		let c = cell(0.0, 8.0);
		for ch in ['\u{256d}', '\u{256e}', '\u{256f}', '\u{2570}'] {
			let s = shape(ch).unwrap();
			let (v, h, arc) = elbow(s, &c);
			// The centre lines the arms are drawn on.
			let (mx, my) = (v.center().x, h.center().y);
			let (down, right) = (s.d != Weight::Nil, s.r != Weight::Nil);
			if down {
				assert!(v.y >= my && v.bottom() == c.y0 + c.h, "{ch} vertical {v:?}");
			} else {
				assert!(v.bottom() <= my && v.y == c.y0, "{ch} vertical {v:?}");
			}
			if right {
				assert!(h.x >= mx, "{ch} horizontal {h:?}");
			} else {
				assert!(h.right() <= mx, "{ch} horizontal {h:?}");
			}
			let (first, last) = (arc[0], arc[arc.len() - 1]);
			assert_eq!(first[0], mx, "{ch} arc starts on the vertical arm");
			assert_eq!(last[1], my, "{ch} arc ends on the horizontal arm");
		}
	}

	/// Glyphs drawn as masks over the cell's device box put their lines on
	/// [`Axes`], which must be the pixels │ and ─ fill wherever the cell
	/// sits: at a fractional device position the centre snaps apart from
	/// the box.
	#[test]
	fn axes_are_where_the_light_lines_are() {
		for (x, w, scale) in [
			(0.0, 8.0, 1.0),
			(7.8, 7.8, 1.0),
			(15.6, 7.8, 1.0),
			(23.4, 7.8, 1.0),
			(10.25, 8.4, 2.0),
			(3.3, 7.5, 1.5),
		] {
			let rect = gfx::Rect::new(x, 5.3, w, 17.4);
			let (bx, _) = crate::shape::device_box(rect, scale).unwrap();
			let axes = Axes::of(rect, scale);
			let px = |v: f32| (v * scale).round();
			let c = Cell::new(rect, scale);
			let v = lines(shape('\u{2502}').unwrap(), &c)[0];
			let h = lines(shape('\u{2500}').unwrap(), &c)[0];
			let width = f32::from(axes.width);
			assert_eq!(
				(px(v.x) - px(bx.x), px(v.w)),
				(f32::from(axes.x), width),
				"│ {rect:?}×{scale}"
			);
			assert_eq!(
				(px(h.y) - px(bx.y), px(h.h)),
				(f32::from(axes.y), width),
				"─ {rect:?}×{scale}"
			);
		}
	}

	#[test]
	fn the_table_spans_the_block_and_carries_the_weights() {
		assert!(shape('A').is_none());
		let h = shape('\u{2500}').unwrap();
		assert_eq!((h.l, h.r, h.u, h.d), (Weight::Light, Weight::Light, Weight::Nil, Weight::Nil));
		let corner = shape('\u{250c}').unwrap();
		assert_eq!(
			(corner.l, corner.r, corner.u, corner.d),
			(Weight::Nil, Weight::Light, Weight::Nil, Weight::Light)
		);
		let cross = shape('\u{256c}').unwrap();
		assert_eq!(cross.l, Weight::Double);
		assert!(shape('\u{256d}').unwrap().round);
		assert_eq!(shape('\u{2572}').unwrap().diag, Diag::Backslash);
		assert_eq!(shape('\u{2504}').unwrap().dash, Dash::Triple);
	}

	#[test]
	fn every_box_drawing_character_has_strokes() {
		for cp in 0x2500..=0x257f {
			let c = char::from_u32(cp).unwrap();
			assert!(shape(c).is_some(), "U+{cp:04X} unhandled");
		}
	}
}
