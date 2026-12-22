//! Carets that take an app's cursor settings.
//!
//! Their shape ([`CaretShape`]),
//! a glide to each new position (a smooth caret), a blink that can fade, and
//! trails and pulses after popular cursor shaders and Neovide's
//! cursor effects ([`Trail`], [`Pulse`]), all set by one [`CursorStyle`].
//! Terminal grids (`aiden-termview`, which also carries a program
//! composer's caret) and editors keep a [`Motion`] per
//! caret, feed it the caret's box as it changes, show the caret where
//! [`Motion::place`] puts it and draw [`Motion::effects`] under it with
//! [`draw`] (inside their own painter) or [`painter`] (an overlay element).
//!
//! The effects keep a custom-shader cursor model: the caret's box
//! now and before its last change, and when that change happened
//! (`iCurrentCursor`, `iPreviousCursor`, `iTimeCursorChange`). A trail runs
//! when the caret jumps farther than one and a half rows, a pulse when its
//! width changes by half or more (block ↔ bar, as Vim switches modes).
//! Scrolling carries the boxes with the content instead of setting anything
//! off, and with the glide on they lead to the caret as drawn, so a trail
//! streams behind it on its way. Each effect is evaluated once a frame into
//! quads, boxes, rings and dots the renderer fills with anti-aliased edges,
//! so nothing reads the text back; particles are seeded by the jump, so a
//! replayed frame draws the same. Lengths the shaders give in units of half
//! the screen's height are rows here, as they measure on a typical window.
//!
//! - `sahaj-b/ghostty-cursor-shaders` (`cursor_warp`, `cursor_tail`,
//!   `ripple_cursor`, `sonic_boom_cursor`, `ripple_rectangle_cursor`,
//!   `rectangle_boom_cursor`) for [`Trail::Warp`], [`Trail::Comet`] and every
//!   [`Pulse`].
//! - `KroneCorylus/ghostty-shader-playground` (`cursor_blaze`) for
//!   [`Trail::Blaze`].
//!
//! Both are under the MIT License:
//!
//! Copyright (c) 2026 Sahaj Bhatt
//! Copyright (c) 2025 Krone Corylus
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit
//! persons to whom the Software is furnished to do so, subject to the
//! following conditions:
//!
//! The above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//! OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//! MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
//! NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
//! USE OR OTHER DEALINGS IN THE SOFTWARE.

use std::{borrow::Cow, cell::RefCell, f32::consts::TAU, rc::Rc, sync::Arc};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
use aiden_math::{Vec2, Vec4};
use aiden_ui::{
	PaintCx, Painted,
	color::Rgba,
	css::Property as P,
	gfx::{self, Rect},
};

/// A caret's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum CaretShape {
	/// The whole cell (the character under it inverted, in terminals).
	Block,
	/// The whole cell with soft, deeply rounded corners: a gentler block.
	Soft,
	/// A thin beam before the character.
	Bar,
	/// A thin line under the character.
	Underline,
}

impl CaretShape {
	/// Every shape, in the picker's order.
	pub const ALL: [Self; 4] = [Self::Block, Self::Soft, Self::Bar, Self::Underline];

	/// Label for the picker.
	pub fn label(self) -> Cow<'static, str> {
		match self {
			Self::Block => aiden_i18n::tr!("caret.block"),
			Self::Soft => aiden_i18n::tr!("caret.soft"),
			Self::Bar => aiden_i18n::tr!("caret.bar"),
			Self::Underline => aiden_i18n::tr!("caret.underline"),
		}
	}

	/// Whether it covers the cell (a block, soft or not), so the character
	/// under it shows inside.
	pub const fn covers(self) -> bool {
		matches!(self, Self::Block | Self::Soft)
	}

	/// The box a caret of this shape takes of `cell`: all of it for a block,
	/// a beam `thin` px wide at its left edge for a bar, a line `thin` px
	/// tall along its bottom for an underline.
	pub fn of(self, cell: Rect, thin: f32) -> Rect {
		match self {
			Self::Block | Self::Soft => cell,
			Self::Bar => Rect::from_origin_size(cell.origin(), gfx::Size::new(thin, cell.h)),
			Self::Underline => Rect::new(cell.x, cell.bottom() - thin, cell.w, thin),
		}
	}

	/// The corners of its box `b`: a block's slightly rounded, a soft
	/// block's 40% of its width across and 25% of its height down (CSS
	/// `border-radius: 40% / 25%`), a beam's and a line's barely.
	pub fn radii(self, b: Rect) -> gfx::Radii {
		let radii = match self {
			Self::Block => gfx::Radii::all(2.0),
			Self::Soft => {
				let r = gfx::Vec2::new(b.w * 0.4, b.h * 0.25);
				gfx::Radii { tl: r, tr: r, br: r, bl: r, exponent: 2.0 }
			},
			Self::Bar | Self::Underline => gfx::Radii::all(1.0),
		};
		radii.clamped(&b)
	}
}

/// What the caret leaves behind when it jumps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Trail {
	/// Nothing.
	#[default]
	Off,
	/// Neovide's smear: the caret stretches to its new place, the leading
	/// corners first, fading toward where it left (`cursor_warp`, faded).
	Warp,
	/// A spike tapering back to where the caret left, which catches up as it
	/// fades, like kitty's `cursor_trail` (after `cursor_tail`).
	Comet,
	/// A yellow-to-red streak fading from the caret back to where it was
	/// (`cursor_blaze`).
	Blaze,
	/// Glitter left along the way, drifting off and twinkling out, like
	/// Neovide's pixiedust.
	Sparks,
	/// Afterimages of the caret along the way, fading oldest first.
	Echo,
}

impl Trail {
	/// Every trail, in the picker's order.
	pub const ALL: [Self; 6] =
		[Self::Off, Self::Warp, Self::Comet, Self::Blaze, Self::Sparks, Self::Echo];

	/// Label for the picker.
	pub fn label(self) -> Cow<'static, str> {
		match self {
			Self::Off => aiden_i18n::tr!("caret.off"),
			Self::Warp => aiden_i18n::tr!("caret.warp"),
			Self::Comet => aiden_i18n::tr!("caret.comet"),
			Self::Blaze => aiden_i18n::tr!("caret.blaze"),
			Self::Sparks => aiden_i18n::tr!("caret.sparks"),
			Self::Echo => aiden_i18n::tr!("caret.echo"),
		}
	}
}

/// What a change of the caret's shape sets off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Pulse {
	/// Nothing.
	#[default]
	Off,
	/// A ring spreading from the caret (`ripple_cursor`).
	Ripple,
	/// A disc bursting from the caret (`sonic_boom_cursor`).
	SonicBoom,
	/// A box outline spreading from the caret (`ripple_rectangle_cursor`).
	BoxRipple,
	/// A box bursting from the caret (`rectangle_boom_cursor`).
	BoxBoom,
}

impl Pulse {
	/// Every pulse, in the picker's order.
	pub const ALL: [Self; 5] =
		[Self::Off, Self::Ripple, Self::SonicBoom, Self::BoxRipple, Self::BoxBoom];

	/// Label for the picker.
	pub fn label(self) -> Cow<'static, str> {
		match self {
			Self::Off => aiden_i18n::tr!("caret.off"),
			Self::Ripple => aiden_i18n::tr!("caret.ripple"),
			Self::SonicBoom => aiden_i18n::tr!("caret.boom"),
			Self::BoxRipple => aiden_i18n::tr!("caret.box_ripple"),
			Self::BoxBoom => aiden_i18n::tr!("caret.box_boom"),
		}
	}
}

/// How a caret looks and moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorStyle {
	/// Its shape; `None` keeps the host's own (a terminal's block, an
	/// editor's bar). Which wins over what programs ask for:
	/// [`CursorStyle::shape_for`].
	pub shape:        Option<CaretShape>,
	/// Programs may switch a picked [`Self::shape`] (DECSCUSR, Vim modes);
	/// off, it always shows. The host's own shape they always may.
	pub programs:     bool,
	/// It blinks (in terminals, as programs ask); off, it holds steady.
	pub blink:        bool,
	/// The blink fades out and in instead of switching.
	pub smooth_blink: bool,
	/// How long it glides to a new place (ms); 0 jumps there.
	pub glide_ms:     u16,
	/// What a jump leaves behind.
	pub trail:        Trail,
	/// What a change of shape sets off.
	pub pulse:        Pulse,
}

impl CursorStyle {
	/// The host's own caret: its shape, blinking by switching, jumping, no
	/// effects.
	pub const PLAIN: Self = Self {
		shape:        None,
		programs:     true,
		blink:        true,
		smooth_blink: false,
		glide_ms:     0,
		trail:        Trail::Off,
		pulse:        Pulse::Off,
	};

	/// The same caret without its glide and effects: where it does not have
	/// focus.
	pub const fn still(self) -> Self {
		Self { glide_ms: 0, trail: Trail::Off, pulse: Pulse::Off, ..self }
	}

	/// Whether any effect draws.
	pub const fn effects(self) -> bool {
		!matches!((self.trail, self.pulse), (Trail::Off, Pulse::Off))
	}

	/// The shape to show where a program asks for `program` (`None`: it has
	/// not, or took its request back) and the host's own is `own`: the
	/// picked one unless programs may switch it, else the program's, else
	/// the host's.
	pub fn shape_for(self, program: Option<CaretShape>, own: CaretShape) -> CaretShape {
		match self.shape {
			Some(picked) if !self.programs => picked,
			picked => program.or(picked).unwrap_or(own),
		}
	}
}

/// What a [`Shape`] is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
	/// The caret's color.
	Caret,
	/// [`BLAZE`] at corners 0 and 1 (the caret's end), [`BLAZE_TIP`] at 2
	/// and 3.
	Blaze,
}

/// One shape an effect draws this frame, in the caret's px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
	/// A quadrilateral (corners in order around it; a triangle repeats its
	/// last) with each corner's opacity.
	Quad {
		/// Its corners.
		corners: [Vec2; 4],
		/// Each corner's opacity.
		alpha:   Vec4,
		/// Its colors.
		tint:    Tint,
	},
	/// A filled box in the caret's color (a disc with a radius of half its
	/// size).
	Fill {
		/// Its bounds.
		rect:   Rect,
		/// Its corner radius.
		radius: f32,
		/// Its opacity.
		alpha:  f32,
	},
	/// A rim `width` wide just inside `rect`, in the caret's color.
	Ring {
		/// Its outer bounds.
		rect:   Rect,
		/// Its outer corner radius.
		radius: f32,
		/// Its width.
		width:  f32,
		/// Its opacity.
		alpha:  f32,
	},
}

/// Where a caret shows and the boxes its effects animate between.
#[derive(Debug, Default)]
pub struct Motion {
	/// The box the caret shows (mid-glide: on its way).
	shown:    Option<Rect>,
	/// The glide under way: the box it left from and when (document ms).
	glide:    Option<(Rect, f64)>,
	/// The caret's box since its last change (`iCurrentCursor`).
	current:  Option<Rect>,
	/// Its box before that change (`iPreviousCursor`).
	previous: Option<Rect>,
	/// When it changed (`iTimeCursorChange`, document ms).
	changed:  f64,
}

impl Motion {
	/// The caret shows at `to` without moving there: first shown, or shown
	/// again after its text was measured anew.
	pub const fn jump(&mut self, to: Rect) {
		self.shown = Some(to);
		self.glide = None;
		self.current = Some(to);
		self.previous = Some(to);
	}

	/// The content moved `dy` px under a caret that kept its place (a
	/// scroll): the glide and the effects move with it.
	pub fn shift(&mut self, dy: f32) {
		let by = |r: &mut Rect| *r = r.translate(0.0, dy);
		for r in [&mut self.shown, &mut self.current, &mut self.previous]
			.into_iter()
			.flatten()
		{
			by(r);
		}
		if let Some((from, _)) = &mut self.glide {
			by(from);
		}
	}

	/// The caret moved to box `to` (another place or shape) at document time
	/// `now`: it glides there from where it shows, and its effects start
	/// from the box it had. A caret never shown jumps.
	pub fn moved(&mut self, to: Rect, now: f64) {
		if self.current.is_none() {
			self.jump(to);
			return;
		}
		self.glide = Some((self.shown.unwrap_or(to), now));
		self.previous = self.current;
		self.current = Some(to);
		self.changed = now;
	}

	/// Feeds the caret's box as it is now: [`Motion::moved`] when it
	/// changed, nothing otherwise; true when it moved.
	pub fn follow(&mut self, to: Rect, now: f64) -> bool {
		let moved = self.current != Some(to);
		if moved {
			self.moved(to, now);
		}
		moved
	}

	/// The caret is hidden or out of view: a glide never resumes from where
	/// it was. Effects under way finish.
	pub const fn hide(&mut self) {
		self.shown = None;
		self.glide = None;
	}

	/// The box to show at `now` for a caret at `to` gliding for `ms`; the
	/// glide ends once it arrives.
	pub fn place(&mut self, to: Rect, now: f64, ms: u16) -> Rect {
		let at = match self.glide {
			Some((from, start)) if ms > 0 && now - start < f64::from(ms) => {
				#[expect(clippy::cast_possible_truncation, reason = "a fraction in 0..1")]
				let t = ((now - start).max(0.0) / f64::from(ms)) as f32;
				lerp_rect(from, to, ease_out_cubic(t))
			},
			_ => {
				self.glide = None;
				to
			},
		};
		self.shown = Some(at);
		at
	}

	/// A glide is under way.
	pub const fn gliding(&self) -> bool {
		self.glide.is_some()
	}

	/// The caret's box since its last change, where a glide ends.
	pub const fn target(&self) -> Option<Rect> {
		self.current
	}

	/// The shapes `style`'s effects draw at `now` into `out` (cleared
	/// first); rows are `row` px tall. Empty once they are done.
	pub fn effects(&self, now: f64, style: CursorStyle, row: f32, out: &mut Vec<Shape>) {
		out.clear();
		let (Some(current), Some(previous)) = (self.current, self.previous) else {
			return;
		};
		if !style.effects() {
			return;
		}
		#[expect(clippy::cast_possible_truncation, reason = "seconds of an animation")]
		let t = ((now - self.changed).max(0.0) / 1000.0) as f32;
		// Mid-glide the caret shows on its way: the effects lead there.
		let drawn = self.shown.unwrap_or(current);
		let jump = Jump::of(previous, current, drawn);
		#[expect(clippy::cast_possible_truncation, reason = "a seed's low bits")]
		let seed = hash(self.changed.to_bits() as u32 ^ (self.changed.to_bits() >> 32) as u32, 0);
		match style.trail {
			Trail::Off => {},
			Trail::Warp => out.extend(warp(previous, drawn, t)),
			Trail::Comet => out.extend(comet(previous, drawn, t)),
			Trail::Blaze => out.extend(blaze(previous, drawn, t)),
			Trail::Sparks => sparks(&jump, current, t, row, seed, out),
			Trail::Echo => echo(&jump, previous, current, t, out),
		}
		out.extend(pulse(style.pulse, previous, current, drawn, t, row));
	}
}

/// A jump's path between the boxes' centers and how much of it the caret
/// as drawn has covered (all of it, without a glide).
struct Jump {
	/// The old box's center.
	from:    Vec2,
	/// The new box's center.
	to:      Vec2,
	/// The distance between them.
	length:  f32,
	/// The unit direction from `from` to `to`.
	dir:     Vec2,
	/// The share of the way the drawn caret has come.
	reached: f32,
}

impl Jump {
	fn of(previous: Rect, current: Rect, drawn: Rect) -> Self {
		let (from, to) = (center(previous), center(current));
		let length = from.distance(to);
		let dir = if length > 0.0 {
			(to - from) / length
		} else {
			Vec2::ZERO
		};
		let at = center(drawn);
		let reached = if length > 0.0 {
			((at - from).dot(dir) / length).clamp(0.0, 1.0)
		} else {
			1.0
		};
		Self { from, to, length, dir, reached }
	}
}

/// `cursor_warp`, smoothed into one tapered quad: the edge of the box facing
/// the move leads (it lands almost at once), the trailing edge follows it
/// along the way, narrowing as it goes, so the trail is a single convex
/// sweep with no elbow on a diagonal; opaque at the caret, clear where it
/// left (the shader's `FADE_ENABLED`).
fn warp(previous: Rect, current: Rect, t: f32) -> Option<Shape> {
	const DURATION: f32 = 0.2;
	/// 0: both edges move together; 1: the leading one jumps at once.
	const TRAIL_SIZE: f32 = 0.8;
	/// The trail's width across the box's extent.
	const THICKNESS: f32 = 0.9;
	/// The trailing edge's width against the leading one's at the start.
	const TAPER: f32 = 0.6;
	let (from, to) = (center(previous), center(current));
	let length = from.distance(to);
	if length <= 1.5 * current.h || t >= DURATION - 0.001 {
		return None;
	}
	let dir = (to - from) / length;
	let across = dir.perp();
	// Half the box's extent along the move and across it.
	let along = |r: Rect| (dir.x * r.w).abs() * 0.5 + (dir.y * r.h).abs() * 0.5;
	let wide = |r: Rect| (across.x * r.w).abs() * 0.5 + (across.y * r.h).abs() * 0.5;
	let lead = DURATION * (1.0 - TRAIL_SIZE);
	let head_from = from + dir * along(previous);
	let head_to = to + dir * along(current);
	let tail_from = from - dir * along(previous);
	let tail_to = to - dir * along(current);
	let head = head_from.lerp(head_to, ease_out_circ((t / lead).clamp(0.0, 1.0)));
	let p = ease_out_circ((t / DURATION).clamp(0.0, 1.0));
	let tail = tail_from.lerp(tail_to, p);
	let head_half = wide(current) * THICKNESS;
	let tail_half = head_half * (TAPER + (1.0 - TAPER) * p);
	let quad = [
		tail - across * tail_half,
		head - across * head_half,
		head + across * head_half,
		tail + across * tail_half,
	];
	// Opaque where it reached, clear where it left.
	let way = to - from;
	let span = way.length_squared();
	let alpha = Vec4::from(quad.map(|c| ((c - from).dot(way) / span).clamp(0.0, 1.0)));
	Some(Shape::Quad { corners: quad, alpha, tint: Tint::Caret })
}

/// A comet: a spike from across the caret back to a tip that starts where
/// it left and catches up, clear at the tip (kitty's `cursor_trail`, after
/// `cursor_tail`).
fn comet(previous: Rect, current: Rect, t: f32) -> Option<Shape> {
	const DURATION: f32 = 0.28;
	let (from, to) = (center(previous), center(current));
	let length = from.distance(to);
	let progress = t / DURATION;
	if length <= 1.5 * current.h || progress >= 1.0 {
		return None;
	}
	let dir = (to - from) / length;
	let across = dir.perp();
	// Half the caret's extent across the move.
	let half = (across.x * current.w).abs() * 0.5 + (across.y * current.h).abs() * 0.5;
	let base = |side: f32| to + across * (half * side);
	let tip = from.lerp(to, ease_out_cubic(progress));
	Some(Shape::Quad {
		corners: [base(-1.0), base(1.0), tip, tip],
		alpha:   Vec4::new(1.0, 1.0, 0.0, 0.0),
		tint:    Tint::Caret,
	})
}

/// `cursor_blaze`: the parallelogram between the boxes, opaque at the caret
/// and fading out over a reach that decays to nothing (it ends once that is
/// under half a pixel).
fn blaze(previous: Rect, current: Rect, t: f32) -> Option<Shape> {
	const DURATION: f32 = 0.5;
	let to = center(current);
	let length = center(previous).distance(to);
	let reach = (1.0 - blend(t / DURATION)).powi(10);
	if t >= DURATION || length <= 1.5 * current.w.max(current.h) || length * reach < 0.5 {
		return None;
	}
	let [v0, v1, v2, v3] = band(previous, current);
	let near = |v: Vec2| (1.0 - v.distance(to) / (length * reach)).clamp(0.0, 1.0);
	Some(Shape::Quad {
		corners: [v0, v1, v1.lerp(v2, reach), v0.lerp(v3, reach)],
		alpha:   Vec4::new(near(v0), near(v1), 0.0, 0.0),
		tint:    Tint::Blaze,
	})
}

/// Sparks: dots scattered across the way as the caret passes, each drifting
/// off, shrinking and twinkling out over its own life.
fn sparks(jump: &Jump, current: Rect, t: f32, row: f32, seed: u32, out: &mut Vec<Shape>) {
	/// The longest a spark lives (s).
	const LIFE: f32 = 0.55;
	/// How long the sparks take to appear along the way (s).
	const SPAWN: f32 = 0.08;
	if jump.length <= 1.5 * current.h || t >= SPAWN + LIFE {
		return;
	}
	let across = jump.dir.perp();
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a small positive count"
	)]
	let count = ((jump.length / (0.4 * row)) as u32).clamp(10, 48);
	#[expect(clippy::cast_precision_loss, reason = "a small count")]
	let total = count as f32;
	for i in 0..count {
		let r = |k: u32| unit(seed, i * 8 + k);
		#[expect(clippy::cast_precision_loss, reason = "a small index")]
		let f = (i as f32 + r(0)) / total;
		let age = t - f * SPAWN;
		let life = LIFE * (0.55 + 0.45 * r(1));
		if f > jump.reached || age < 0.0 || age >= life {
			continue;
		}
		let p = age / life;
		let base = jump.from.lerp(jump.to, f);
		let side = (r(2) - 0.5) * current.h * 0.9;
		let angle = r(3) * TAU;
		let travel = row * (0.8 + 1.6 * r(4)) * age * (1.0 - 0.5 * p);
		let pos = base + across * side + Vec2::new(angle.cos(), angle.sin()) * travel
			- Vec2::new(0.0, row * 0.6 * age);
		let radius = row * (0.08 + 0.1 * r(5)) * (1.0 - 0.6 * p);
		let twinkle = 0.6 + 0.4 * (age * 36.0 + r(6) * TAU).sin();
		let alpha = ((1.0 - p) * (1.0 - p) * twinkle).clamp(0.0, 1.0);
		out.push(Shape::Fill { rect: boxed(pos, Vec2::splat(2.0 * radius)), radius, alpha });
	}
}

/// Echo: afterimages of the caret along the way, brighter nearer it, the
/// oldest fading first.
fn echo(jump: &Jump, previous: Rect, current: Rect, t: f32, out: &mut Vec<Shape>) {
	const DURATION: f32 = 0.34;
	const GHOSTS: u8 = 5;
	if jump.length <= 1.5 * current.h || t >= DURATION {
		return;
	}
	for k in 1..=GHOSTS {
		let f = f32::from(k) / f32::from(GHOSTS + 1);
		let fade = 1.0 - t / (DURATION * (0.45 + 0.55 * f));
		if f > jump.reached || fade <= 0.0 {
			continue;
		}
		let ghost = lerp_rect(previous, current, f);
		out.push(Shape::Fill {
			rect:   ghost,
			radius: ghost.w.min(ghost.h) * 0.2,
			alpha:  fade * (0.18 + 0.5 * f),
		});
	}
}

/// The pulse around box `drawn` of a caret whose box went from `previous`
/// to `current` `t` seconds ago, rows `row` px tall: only a change of width
/// by half or more (block ↔ bar) sets one off.
fn pulse(
	kind: Pulse,
	previous: Rect,
	current: Rect,
	drawn: Rect,
	t: f32,
	row: f32,
) -> Option<Shape> {
	const DURATION: f32 = 0.15;
	let progress = t / DURATION;
	let widest = current.w.max(previous.w);
	if kind == Pulse::Off || progress >= 1.0 || (current.w - previous.w).abs() < 0.5 * widest {
		return None;
	}
	let grown = ease_out_circ(progress);
	let alpha = (1.0 - progress) * (1.0 - progress);
	let thickness = 0.5 * row;
	let middle = center(drawn);
	Some(match kind {
		Pulse::Off => return None,
		Pulse::Ripple => ring(boxed(middle, Vec2::ZERO), grown * 1.25 * row, thickness, alpha, true),
		Pulse::SonicBoom => {
			let r = grown * 1.5 * row;
			Shape::Fill { rect: boxed(middle, Vec2::splat(2.0 * r)), radius: r, alpha }
		},
		Pulse::BoxRipple => ring(drawn.outset(grown * 1.25 * row), 0.0, thickness, alpha, false),
		Pulse::BoxBoom => Shape::Fill { rect: drawn.outset(grown * 1.25 * row), radius: 0.0, alpha },
	})
}

/// The band `thickness` wide along the edge of `inner` grown by `by`:
/// round (a circle's) or square.
fn ring(inner: Rect, by: f32, thickness: f32, alpha: f32, round: bool) -> Shape {
	let half = thickness * 0.5;
	let outer = inner.outset(by).outset(half);
	let radius = if round { by + half } else { half };
	let width = thickness.min(outer.w.min(outer.h) * 0.5);
	Shape::Ring { rect: outer, radius, width, alpha }
}

/// The parallelogram a box sweeps from `previous` to `current` (corners
/// 0–1 at `current`): along the diagonal facing the move, so it spans both
/// boxes (the shaders' `getTopVertexFlag`).
fn band(previous: Rect, current: Rect) -> [Vec2; 4] {
	let down_right = current.x >= previous.x && current.y >= previous.y;
	let up_left = previous.x >= current.x && current.y <= previous.y;
	let f = if down_right || up_left { 0.0 } else { 1.0 };
	let w = current.w;
	[
		Vec2::new(current.x + w * f, current.bottom()),
		Vec2::new(current.x + w * (1.0 - f), current.y),
		Vec2::new(previous.x + w * (1.0 - f), previous.y),
		Vec2::new(previous.x + w * f, previous.bottom()),
	]
}

/// The box of `size` centered on `middle`.
const fn boxed(middle: Vec2, size: Vec2) -> Rect {
	Rect::new(middle.x - size.x * 0.5, middle.y - size.y * 0.5, size.x, size.y)
}

fn center(r: Rect) -> Vec2 {
	r.center()
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
	a.lerp(&b, t)
}

fn ease_out_cubic(x: f32) -> f32 {
	1.0 - (1.0 - x).powi(3)
}

fn ease_out_circ(x: f32) -> f32 {
	(1.0 - (x - 1.0).powi(2)).max(0.0).sqrt()
}

/// `cursor_blaze`'s S-curve over `0..=1`.
fn blend(t: f32) -> f32 {
	let t = t.clamp(0.0, 1.0);
	let sq = t * t;
	sq / (2.0 * (sq - t) + 1.0)
}

/// An integer hash (lowbias32) of `seed` and `n`.
const fn hash(seed: u32, n: u32) -> u32 {
	let mut x = seed ^ n.wrapping_mul(0x9e37_79b9);
	x ^= x >> 16;
	x = x.wrapping_mul(0x7feb_352d);
	x ^= x >> 15;
	x = x.wrapping_mul(0x846c_a68b);
	x ^ (x >> 16)
}

/// A number in `0..1` drawn from `seed` and `n`.
#[expect(clippy::cast_precision_loss, reason = "24 bits fit an f32 exactly")]
fn unit(seed: u32, n: u32) -> f32 {
	(hash(seed, n) >> 8) as f32 / (1 << 24) as f32
}

/// [`Trail::Blaze`]'s color at the caret.
const BLAZE: Rgba = Rgba::new(1.0, 0.725, 0.161, 1.0);
/// [`Trail::Blaze`]'s color at its far end.
const BLAZE_TIP: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);

/// Painted content drawing shared `shapes` over its element, relative to its
/// content box, in the element's `color` (the caret's); never culled, as
/// trails reach past the box.
pub struct ShapesPainted(pub Rc<RefCell<Vec<Shape>>>);

impl Painted for ShapesPainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let ink = cx.style.color(P::Color);
		draw(cx.scene, &self.0.borrow(), ink, cx.content.raw().origin());
	}

	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// Draws `shapes` (a [`Motion::effects`] frame) at `origin` in the caret's
/// color `ink`.
pub fn draw(scene: &mut gfx::Scene, shapes: &[Shape], ink: Rgba, origin: Vec2) {
	for &shape in shapes {
		match shape {
			Shape::Fill { rect, radius, alpha } => {
				let rect = rect.translate(origin.x, origin.y);
				scene.fill(rect, gfx::Radii::all(radius).clamped(&rect), &ink.fade(alpha).into());
			},
			Shape::Ring { rect, radius, width, alpha } => {
				let rect = rect.translate(origin.x, origin.y);
				let radii = gfx::Radii::all(radius).clamped(&rect);
				scene.ring(rect, radii, width, &ink.fade(alpha).into());
			},
			Shape::Quad { corners, alpha, tint } => quad(scene, corners, alpha, tint, ink, origin),
		}
	}
}

/// Draws a [`Shape::Quad`] as two vertex-colored triangles.
fn quad(
	scene: &mut gfx::Scene,
	corners: [Vec2; 4],
	alpha: Vec4,
	tint: Tint,
	ink: Rgba,
	origin: Vec2,
) {
	let corners = corners.map(|c| c + origin);
	let (x0, y0, x1, y1) = corners
		.iter()
		.fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(x0, y0, x1, y1), c| {
			(x0.min(c.x), y0.min(c.y), x1.max(c.x), y1.max(c.y))
		});
	// A pixel of room for the edges' anti-aliasing.
	let bounds = Rect::new(x0, y0, x1 - x0, y1 - y0).outset(1.0);
	let color = |i: usize| match tint {
		Tint::Caret => ink,
		Tint::Blaze if i < 2 => BLAZE,
		Tint::Blaze => BLAZE_TIP,
	};
	let vertices: Arc<[gfx::MeshVertex]> = (0..4)
		.map(|i| gfx::MeshVertex {
			position: corners[i] - bounds.origin(),
			color:    color(i).fade(alpha[i]),
		})
		.collect();
	let mesh = gfx::Mesh { vertices, triangles: Arc::new([[0, 1, 2], [0, 2, 3]]), tile: None };
	scene.fill(bounds, gfx::Radii::ZERO, &gfx::Paint::Mesh(mesh));
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A block caret of 8×16 px cells at (col, row).
	fn block(col: f32, row: f32) -> Rect {
		Rect::new(col * 8.0, row * 16.0, 8.0, 16.0)
	}

	/// A bar caret at (col, row).
	fn bar(col: f32, row: f32) -> Rect {
		CaretShape::Bar.of(block(col, row), 2.0)
	}

	/// A caret that moved from `from` to `to` at 1 s, without a glide.
	fn moved(from: Rect, to: Rect) -> Motion {
		let mut motion = Motion::default();
		motion.jump(from);
		motion.moved(to, 1000.0);
		motion.place(to, 1000.0, 0);
		motion
	}

	fn shapes(motion: &Motion, ms: f64, trail: Trail, pulse: Pulse) -> Vec<Shape> {
		let mut out = Vec::new();
		let style = CursorStyle { trail, pulse, ..CursorStyle::PLAIN };
		motion.effects(1000.0 + ms, style, 16.0, &mut out);
		out
	}

	/// The centers of `shapes`' boxes and corners.
	fn points(shapes: &[Shape]) -> Vec<Vec2> {
		shapes
			.iter()
			.flat_map(|s| match *s {
				Shape::Quad { corners, .. } => corners.to_vec(),
				Shape::Fill { rect, .. } | Shape::Ring { rect, .. } => vec![center(rect)],
			})
			.collect()
	}

	#[test]
	fn trails_follow_jumps_past_a_row_and_a_half_until_they_are_spent() {
		let typed = moved(block(4.0, 2.0), block(5.0, 2.0));
		let jumped = moved(block(4.0, 2.0), block(30.0, 9.0));
		let spent = [
			(Trail::Warp, 200.0),
			(Trail::Comet, 280.0),
			(Trail::Echo, 340.0),
			(Trail::Sparks, 630.0),
		];
		for (trail, ms) in spent {
			assert!(shapes(&typed, 10.0, trail, Pulse::Off).is_empty(), "{trail:?} on a keystroke");
			assert!(!shapes(&jumped, 30.0, trail, Pulse::Off).is_empty(), "{trail:?} on a jump");
			assert!(shapes(&jumped, ms, trail, Pulse::Off).is_empty(), "{trail:?} after {ms} ms");
		}
		assert_eq!(shapes(&jumped, 150.0, Trail::Blaze, Pulse::Off).len(), 1);
		assert!(shapes(&jumped, 400.0, Trail::Blaze, Pulse::Off).is_empty(), "sub-pixel reach");
	}

	#[test]
	fn warp_is_one_tapered_sweep_led_by_the_edge_facing_the_move() {
		let right = moved(block(0.0, 5.0), block(40.0, 5.0));
		let [Shape::Quad { corners, alpha, .. }] = shapes(&right, 36.0, Trail::Warp, Pulse::Off)[..]
		else {
			panic!("one quad");
		};
		// Top-right and bottom-right have nearly arrived, the left edge lags.
		let target = block(40.0, 5.0);
		assert!(target.right() - corners[1].x < 4.0);
		assert!((corners[1].x - corners[2].x).abs() < 1e-3, "the right rail moves as one");
		assert!(corners[0].x < target.x - 100.0);
		assert!(alpha[0] < 0.7 && alpha[1] > 0.95, "clear behind, opaque ahead: {alpha:?}");
		let tail = (corners[3] - corners[0]).length();
		let head = (corners[2] - corners[1]).length();
		assert!(tail < head, "tapers toward where it left");
		// A diagonal jump: one convex quad (every turn the same way), no elbow.
		let diagonal = moved(block(2.0, 1.0), block(30.0, 12.0));
		let [Shape::Quad { corners: c, .. }] = shapes(&diagonal, 40.0, Trail::Warp, Pulse::Off)[..]
		else {
			panic!("one quad");
		};
		let turn = |i: usize| (c[(i + 1) % 4] - c[i]).perp_dot(c[(i + 2) % 4] - c[(i + 1) % 4]);
		assert!((0..4).all(|i| turn(i) >= 0.0) || (0..4).all(|i| turn(i) <= 0.0), "convex: {c:?}");
	}

	#[test]
	fn the_comet_tapers_to_a_clear_tip_that_catches_up() {
		let down = moved(block(2.0, 1.0), block(20.0, 12.0));
		let tip = |ms: f64| match shapes(&down, ms, Trail::Comet, Pulse::Off)[..] {
			[Shape::Quad { corners: c, alpha, .. }] => {
				assert_eq!((c[2], alpha[2]), (c[3], 0.0), "one clear tip");
				c[2].distance(center(block(20.0, 12.0)))
			},
			_ => panic!("one spike at {ms} ms"),
		};
		assert!(tip(150.0) < tip(10.0) * 0.2);
	}

	#[test]
	fn the_blaze_reach_shrinks_toward_the_caret() {
		let up = moved(block(10.0, 20.0), block(30.0, 2.0));
		let far = |ms: f64| match shapes(&up, ms, Trail::Blaze, Pulse::Off)[..] {
			[Shape::Quad { corners: c, alpha, .. }] => {
				assert_eq!(alpha.to_array()[2..], [0.0, 0.0], "clear at the far end");
				c[2].distance(center(block(30.0, 2.0)))
			},
			_ => panic!("one quad"),
		};
		assert!(far(50.0) < far(0.0) && far(200.0) < far(50.0));
	}

	#[test]
	fn sparks_scatter_near_the_way_and_die_out() {
		let jumped = moved(block(0.0, 0.0), block(40.0, 10.0));
		let early = shapes(&jumped, 60.0, Trail::Sparks, Pulse::Off);
		let late = shapes(&jumped, 450.0, Trail::Sparks, Pulse::Off);
		assert!(early.len() >= 10 && late.len() < early.len(), "{} → {}", early.len(), late.len());
		let (a, b) = (center(block(0.0, 0.0)), center(block(40.0, 10.0)));
		let near = |p: &Vec2| {
			let ab = b - a;
			let k = ((*p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
			p.distance(a.lerp(b, k)) < 2.0 * 16.0
		};
		assert!(points(&early).iter().all(near), "within two rows of the way");
		// The same jump draws the same sparks.
		assert_eq!(early, shapes(&jumped, 60.0, Trail::Sparks, Pulse::Off));
	}

	#[test]
	fn echoes_brighten_toward_the_caret() {
		let jumped = moved(block(0.0, 3.0), block(50.0, 3.0));
		let ghosts: Vec<(f32, f32)> = shapes(&jumped, 20.0, Trail::Echo, Pulse::Off)
			.iter()
			.map(|s| match *s {
				Shape::Fill { rect, alpha, .. } => (rect.x, alpha),
				_ => panic!("ghost boxes"),
			})
			.collect();
		assert_eq!(ghosts.len(), 5);
		assert!(ghosts.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1), "{ghosts:?}");
	}

	#[test]
	fn a_picked_shape_yields_to_programs_only_when_allowed() {
		let bar = Some(CaretShape::Bar);
		let picked =
			|programs| CursorStyle { shape: Some(CaretShape::Soft), programs, ..CursorStyle::PLAIN };
		assert_eq!(picked(false).shape_for(bar, CaretShape::Block), CaretShape::Soft);
		assert_eq!(picked(true).shape_for(bar, CaretShape::Block), CaretShape::Bar);
		// A program taking its request back (DECSCUSR 0) returns to the pick.
		assert_eq!(picked(true).shape_for(None, CaretShape::Block), CaretShape::Soft);
		// Unpicked, programs always decide over the host's own.
		let auto = CursorStyle { programs: false, ..CursorStyle::PLAIN };
		assert_eq!(auto.shape_for(bar, CaretShape::Block), CaretShape::Bar);
		assert_eq!(auto.shape_for(None, CaretShape::Block), CaretShape::Block);
	}

	#[test]
	fn pulses_fire_on_a_change_of_shape_not_a_move() {
		let reshaped = moved(block(5.0, 5.0), bar(5.0, 5.0));
		let walked = moved(block(5.0, 5.0), block(30.0, 9.0));
		for pulse in &Pulse::ALL[1..] {
			assert_eq!(shapes(&reshaped, 50.0, Trail::Off, *pulse).len(), 1, "{pulse:?}");
			assert!(shapes(&reshaped, 150.0, Trail::Off, *pulse).is_empty(), "{pulse:?} ends");
			assert!(shapes(&walked, 50.0, Trail::Off, *pulse).is_empty(), "{pulse:?} on a move");
		}
		let disc = |ms: f64| match shapes(&reshaped, ms, Trail::Off, Pulse::SonicBoom)[..] {
			[Shape::Fill { rect, alpha, .. }] => (rect.w, alpha),
			_ => panic!("a disc"),
		};
		let ((small, early), (big, late)) = (disc(10.0), disc(100.0));
		assert!(big > small && late < early);
	}

	#[test]
	fn the_glide_eases_from_where_it_shows_and_arrives_on_time() {
		let mut motion = Motion::default();
		let (a, b, c) = (block(0.0, 0.0), block(10.0, 0.0), block(10.0, 4.0));
		motion.jump(a);
		motion.moved(b, 0.0);
		let mid = motion.place(b, 40.0, 80);
		assert!(mid.x > a.x && mid.x < b.x);
		assert!(motion.gliding());
		// Retargeted mid-way, it leaves from where it shows.
		motion.moved(c, 40.0);
		let next = motion.place(c, 41.0, 80);
		assert!((next.x - mid.x).abs() < 1.0 && next.y < c.y);
		assert_eq!(motion.place(c, 120.0, 80), c);
		assert!(!motion.gliding());
		// Off, it jumps.
		motion.moved(a, 200.0);
		assert_eq!(motion.place(a, 200.0, 0), a);
		// A caret never shown appears where it is.
		let mut fresh = Motion::default();
		assert!(fresh.follow(b, 0.0));
		assert_eq!(fresh.place(b, 0.0, 80), b);
		assert!(!fresh.follow(b, 5.0));
	}

	#[test]
	fn mid_glide_trails_stream_behind_the_caret_as_drawn() {
		for trail in [Trail::Warp, Trail::Comet, Trail::Blaze, Trail::Echo, Trail::Sparks] {
			let mut motion = Motion::default();
			let target = block(60.0, 5.0);
			motion.jump(block(0.0, 5.0));
			motion.moved(target, 1000.0);
			let drawn = motion.place(target, 1040.0, 160);
			assert!(drawn.right() < target.x - 100.0, "still on its way");
			let shapes = shapes(&motion, 40.0, trail, Pulse::Off);
			// Sparks drift up to about a row from where they were shed.
			let slack = if trail == Trail::Sparks { 16.0 } else { 1e-3 };
			assert!(
				points(&shapes)
					.iter()
					.all(|p| p[0] <= drawn.right() + slack),
				"{trail:?}: nothing ahead of the caret"
			);
		}
	}

	#[test]
	fn a_scroll_carries_the_effects_without_setting_one_off() {
		let mut motion = moved(block(0.0, 2.0), block(0.0, 12.0));
		let before = shapes(&motion, 20.0, Trail::Echo, Pulse::Off);
		motion.shift(-32.0);
		let after = shapes(&motion, 20.0, Trail::Echo, Pulse::Off);
		let shifted = points(&before)
			.iter()
			.zip(points(&after))
			.all(|(a, b)| (b[0] - a[0]).abs() < 1e-3 && (b[1] - (a[1] - 32.0)).abs() < 1e-3);
		assert!(!before.is_empty() && shifted);
		let mut still = Motion::default();
		still.jump(block(3.0, 3.0));
		still.shift(-32.0);
		assert!(shapes(&still, 0.0, Trail::Warp, Pulse::Ripple).is_empty());
	}
}
