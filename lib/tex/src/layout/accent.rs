//! Constructions above and below a base: accents (Appendix G rule 12 with the
//! `MATH` top accent attachments and `AccentBaseHeight`, wide accents
//! stretched to the base), over- and underlines (rules 9 and 10 with the
//! `Overbar*` / `Underbar*` constants), horizontal braces with labels,
//! `\overset`-style stacks and extensible arrows with labels.

use super::{
	Ctx, St,
	boxes::{Item, MathBox},
	delimiter, list,
	node::{self, MISSING_ADVANCE},
	scripts::{self, LimitGaps},
};
use crate::{ast::Node, font::font};

/// Padding on each side of an extensible arrow's labels, in em of the label
/// size.
const ARROW_LABEL_PAD: f32 = 0.5;

/// Which side of the base a mark goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
	Over,
	Under,
}

impl Side {
	/// [`Side::Over`] when `over`, else [`Side::Under`].
	pub const fn new(over: bool) -> Self {
		if over { Self::Over } else { Self::Under }
	}
}

/// How wide an accent is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
	/// The accent glyph as designed (`\hat`).
	Natural,
	/// Stretched to the base (`\widehat`, `\overrightarrow`).
	Stretchy,
}

/// An accent over or under `body`.
pub(super) fn accent(
	ch: char,
	body: &[Node<'_>],
	side: Side,
	width: Width,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let font = font();
	let scale = st.scale();
	let body_st = if side == Side::Over { st.cramp() } else { st };
	let (base, base_attach) = if let [Node::Symbol { ch, .. }] = body {
		let laid = node::symbol(*ch, body_st, ctx.color);
		let attach = laid
			.glyph
			.and_then(|glyph| font.top_accent(glyph))
			.map_or((laid.bx.width - laid.italic) / 2.0, |attach| attach * scale);
		(laid.bx, attach)
	} else {
		let base = list::hlist(body, body_st, ctx);
		let middle = base.width / 2.0;
		(base, middle)
	};
	let mark_ch = combining(ch, side)
		.filter(|&mark| font.glyph(mark).is_some())
		.unwrap_or(ch);
	let Some(glyph) = font.glyph(mark_ch) else {
		return base;
	};
	let mark = match width {
		Width::Natural => MathBox::glyph(font.at_level(glyph, st.level()), scale, ctx.color),
		Width::Stretchy => delimiter::horizontal(glyph, base.width, scale, ctx.color),
	};
	let x = base_attach - attachment(&mark, scale);
	mark_base(base, mark, x, side, st)
}

/// Where a mark attaches horizontally: a lone glyph's top accent
/// attachment (else its ink center), an assembly's middle.
fn attachment(mark: &MathBox, scale: f32) -> f32 {
	let font = font();
	match mark.items.as_slice() {
		[Item::Glyph { glyph, .. }] => font.top_accent(*glyph).map_or_else(
			|| {
				let bounds = font.bounds(*glyph);
				f32::midpoint(bounds.x_min, bounds.x_max) * scale
			},
			|attach| attach * scale,
		),
		_ => mark.width / 2.0,
	}
}

/// Puts `mark` (an accent, a brace) above or below `base` with its origin at
/// `x`. Marks designed as accents (ink above `AccentBaseHeight`, or below the
/// baseline for under marks) keep their drawn position over a base up to
/// that height and rise with taller bases (Appendix G rule 12); other glyphs
/// stack with the overbar / underbar gap. The result keeps the base's width.
fn mark_base(base: MathBox, mark: MathBox, x: f32, side: Side, st: St) -> MathBox {
	let c = font().constants();
	let scale = st.scale();
	let accent_base = c.accent_base_height * scale;
	let dy = match side {
		Side::Over => {
			let ink_bottom = -mark.depth;
			if ink_bottom >= accent_base {
				-(base.height - accent_base).max(0.0)
			} else {
				-(base.height + c.overbar_vertical_gap * scale - ink_bottom)
			}
		},
		Side::Under => {
			let ink_top = mark.height;
			if ink_top <= 0.0 {
				base.depth
			} else {
				base.depth + c.underbar_vertical_gap * scale + ink_top
			}
		},
	};
	let mut out = MathBox {
		width:  base.width,
		height: base.height.max(mark.height - dy),
		depth:  base.depth.max(mark.depth + dy),
		items:  Vec::new(),
	};
	out.place(base, 0.0, 0.0);
	out.place(mark, x, dy);
	out
}

/// The combining mark drawing accent `ch` above or below a base in Unicode
/// math fonts, which hang their accent metrics and wide variants on them.
fn combining(ch: char, side: Side) -> Option<char> {
	let (over, under) = match ch {
		'^' | 'ˆ' => ('\u{302}', '\u{32d}'),
		'~' | '˜' => ('\u{303}', '\u{330}'),
		'¯' | 'ˉ' => ('\u{304}', '\u{331}'),
		'˘' => ('\u{306}', '\u{32e}'),
		'˙' => ('\u{307}', '\u{323}'),
		'¨' => ('\u{308}', '\u{324}'),
		'˚' => ('\u{30a}', '\u{325}'),
		'ˇ' => ('\u{30c}', '\u{32c}'),
		'´' => ('\u{301}', '\u{317}'),
		'`' => ('\u{300}', '\u{316}'),
		'→' => ('\u{20d7}', '\u{20ef}'),
		'←' => ('\u{20d6}', '\u{20ee}'),
		'↔' => ('\u{20e1}', '\u{34d}'),
		'↼' => ('\u{20d0}', '\u{20ed}'),
		'⇀' => ('\u{20d1}', '\u{20ec}'),
		_ => return None,
	};
	Some(if side == Side::Over { over } else { under })
}

/// `\overline` (the body cramped) or `\underline`.
pub(super) fn line(body: &[Node<'_>], side: Side, st: St, ctx: Ctx) -> MathBox {
	let c = font().constants();
	let scale = st.scale();
	match side {
		Side::Over => {
			let mut out = list::hlist(body, st.cramp(), ctx);
			let thickness = c.overbar_rule_thickness * scale;
			let top = out.height + c.overbar_vertical_gap * scale + thickness;
			out.place(MathBox::rule(out.width, top, thickness - top, ctx.color), 0.0, 0.0);
			out.height = top + c.overbar_extra_ascender * scale;
			out
		},
		Side::Under => {
			let mut out = list::hlist(body, st, ctx);
			let thickness = c.underbar_rule_thickness * scale;
			let bottom = out.depth + c.underbar_vertical_gap * scale + thickness;
			out.place(MathBox::rule(out.width, thickness - bottom, bottom, ctx.color), 0.0, 0.0);
			out.depth = bottom + c.underbar_extra_descender * scale;
			out
		},
	}
}

/// A horizontal brace stretched over or under `body`, with an optional
/// script-style label beyond it placed like an operator limit.
pub(super) fn brace(
	body: &[Node<'_>],
	ch: char,
	side: Side,
	label: Option<&[Node<'_>]>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let font = font();
	let scale = st.scale();
	let base = list::hlist(body, st, ctx);
	let Some(glyph) = font.glyph(ch) else {
		return base;
	};
	let mark = delimiter::horizontal(glyph, base.width, scale, ctx.color);
	let x = (base.width - mark.width) / 2.0;
	let braced = mark_base(base, mark, x, side, st);
	let Some(label) = label else { return braced };
	let gaps = LimitGaps::limits(scale);
	match side {
		Side::Over => {
			scripts::stack(braced, Some(list::hlist(label, st.sup(), ctx)), None, 0.0, gaps)
		},
		Side::Under => {
			scripts::stack(braced, None, Some(list::hlist(label, st.sub(), ctx)), 0.0, gaps)
		},
	}
}

/// `\overset` / `\underset` / `\stackrel`: script-style material stacked
/// over and under the base like operator limits.
pub(super) fn stack(
	base: &[Node<'_>],
	over: Option<&[Node<'_>]>,
	under: Option<&[Node<'_>]>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let base = list::hlist(base, st, ctx);
	let (over, under) = scripts::labels(over, under, st, ctx);
	scripts::stack(base, over, under, 0.0, LimitGaps::limits(st.scale()))
}

/// An extensible arrow stretched past its padded labels, which stack over
/// and under it with the stretch-stack gaps.
pub(super) fn arrow(
	ch: char,
	over: Option<&[Node<'_>]>,
	under: Option<&[Node<'_>]>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let font = font();
	let scale = st.scale();
	let (over, under) = scripts::labels(over, under, st, ctx);
	let Some(glyph) = font.glyph(ch) else {
		return MathBox::kern(MISSING_ADVANCE * scale);
	};
	let labels = [over.as_ref(), under.as_ref()]
		.into_iter()
		.flatten()
		.fold(0.0_f32, |w, b| w.max(b.width));
	let padded = labels + 2.0 * ARROW_LABEL_PAD * st.sup().scale();
	let width = padded.max(font.advance(glyph) * scale);
	let arrow = delimiter::horizontal(glyph, width, scale, ctx.color);
	scripts::stack(arrow, over, under, 0.0, LimitGaps::stretch_stack(scale))
}
