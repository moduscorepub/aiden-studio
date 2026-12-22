//! One node of a math list to a box, dispatching to the construction that
//! typesets it.

use aiden_color::Rgba8;
use aiden_math::Vec2;
use xutf::ToUnicodeNormalized;

use super::{
	Ctx, St,
	accent::{self, Side, Width},
	array,
	boxes::{Item, MathBox, Rect},
	delimiter, fraction, list, radical, scripts, text,
};
use crate::{
	ast::{Lap, Node, TextFont},
	font::font,
};

/// Padding between a `\boxed` / `\colorbox` body and its frame (`\fboxsep`,
/// 3pt).
const BOX_SEPARATION: f32 = 0.3;
/// Frame thickness of `\boxed` / `\fcolorbox` (`\fboxrule`, 0.4pt).
const BOX_RULE: f32 = 0.04;
/// Space around a `\cancel` body, horizontally and vertically.
const CANCEL_PAD: f32 = 0.1;
/// Stroke width of `\cancel` lines.
const CANCEL_RULE: f32 = 0.046;
/// Color of unknown control sequences.
const ERROR_COLOR: Rgba8 = Rgba8::new(0xcc, 0, 0, 0xff);
/// Advance of a character the font lacks.
pub(super) const MISSING_ADVANCE: f32 = 0.5;

/// A laid-out nucleus with what scripts and accents need to know about it.
pub(super) struct Laid {
	pub bx:     MathBox,
	/// How far a subscript tucks in from the right edge (the italic
	/// correction of a slanted character, of a large operator).
	pub italic: f32,
	/// The glyph, when the nucleus is a single character: scripts then
	/// ignore its height and depth (Appendix G rule 18a) and accents use its
	/// top accent attachment.
	pub glyph:  Option<u16>,
}

impl Laid {
	pub const fn plain(bx: MathBox) -> Self {
		Self { bx, italic: 0.0, glyph: None }
	}
}

/// Typesets one node.
pub(super) fn layout(node: &Node<'_>, st: St, ctx: Ctx) -> Laid {
	match node {
		Node::Symbol { ch, .. } => symbol(*ch, st, ctx.color),
		Node::Text { text, font } => Laid::plain(text::run(text, *font, st, ctx.color)),
		Node::Group(body) => Laid::plain(list::hlist(body, st, ctx)),
		Node::Frac(frac) => Laid::plain(fraction::layout(frac, st, ctx)),
		Node::Radical { index, body } => {
			Laid::plain(radical::layout(index.as_deref(), body, st, ctx))
		},
		Node::Scripts { base, sup, sub } => {
			Laid::plain(scripts::layout(base, sup.as_deref(), sub.as_deref(), st, ctx))
		},
		Node::Op { nucleus, .. } => scripts::operator(nucleus, st, ctx),
		Node::LeftRight { open, body, close } => {
			Laid::plain(list::left_right(*open, body, *close, st, ctx))
		},
		Node::Middle(ch) => Laid::plain(
			ctx.middle
				.map_or_default(|size| delimiter::delimiter(*ch, size, st, ctx.color)),
		),
		Node::SizedDelim { ch, size, .. } => Laid::plain(delimiter::sized(*ch, *size, st, ctx.color)),
		Node::Accent { accent, body, stretchy, under } => {
			let width = if *stretchy {
				Width::Stretchy
			} else {
				Width::Natural
			};
			Laid::plain(accent::accent(*accent, body, Side::new(!*under), width, st, ctx))
		},
		Node::Line { body, over } => Laid::plain(accent::line(body, Side::new(*over), st, ctx)),
		Node::Brace { body, ch, over, label } => {
			Laid::plain(accent::brace(body, *ch, Side::new(*over), label.as_deref(), st, ctx))
		},
		Node::Stack { base, over, under, .. } => {
			Laid::plain(accent::stack(base, over.as_deref(), under.as_deref(), st, ctx))
		},
		Node::Arrow { ch, over, under } => {
			Laid::plain(accent::arrow(*ch, over.as_deref(), under.as_deref(), st, ctx))
		},
		Node::Array(grid) => Laid::plain(array::layout(grid, st, ctx)),
		Node::Space(width) => Laid::plain(MathBox::kern(width * st.scale())),
		Node::Color { color, body } => Laid::plain(list::hlist(body, st, ctx.with_color(*color))),
		Node::Boxed { body, background, frame } => {
			let frame = frame.map(|color| Frame { color: color.or(ctx.color) });
			Laid::plain(boxed(body, *background, frame, st, ctx))
		},
		Node::Phantom { body, width, height } => {
			let mut bx = list::hlist(body, st, ctx);
			bx.items.clear();
			if !*width {
				bx.width = 0.0;
			}
			if !*height {
				bx.height = 0.0;
				bx.depth = 0.0;
			}
			Laid::plain(bx)
		},
		Node::Smash { body, height, depth } => {
			let mut bx = list::hlist(body, st, ctx);
			if *height {
				bx.height = 0.0;
			}
			if *depth {
				bx.depth = 0.0;
			}
			Laid::plain(bx)
		},
		Node::Lap { body, align } => {
			let inner = list::hlist(body, st, ctx);
			let x = match align {
				Lap::Left => -inner.width,
				Lap::Right => 0.0,
				Lap::Center => -inner.width / 2.0,
			};
			let mut bx = MathBox { height: inner.height, depth: inner.depth, ..MathBox::default() };
			bx.place(inner, x, 0.0);
			Laid::plain(bx)
		},
		Node::Cancel { body, rising, falling } => {
			Laid::plain(cancel(body, *rising, *falling, st, ctx))
		},
		Node::Style { style, body } => Laid::plain(list::hlist(body, St::new(*style), ctx)),
		Node::Negate(inner) => Laid::plain(negate(inner, st, ctx)),
		Node::Error(name) => Laid::plain(text::run(name, TextFont::Regular, st, Some(ERROR_COLOR))),
	}
}

/// One character: its script-size alternate in script styles, with the
/// italic correction added to its width (Appendix G rule 17).
pub(super) fn symbol(ch: char, st: St, color: Option<Rgba8>) -> Laid {
	let font = font();
	let scale = st.scale();
	let Some(glyph) = font.glyph(ch).or_else(|| font.glyph(unstyled(ch)?)) else {
		return Laid::plain(MathBox::fallback(ch, scale, color));
	};
	let glyph = font.at_level(glyph, st.level());
	let mut bx = MathBox::glyph(glyph, scale, color);
	let italic = font.italic(glyph) * scale;
	bx.width += italic;
	Laid { bx, italic, glyph: (!font.is_extended(glyph)).then_some(glyph) }
}

/// The plain letter or digit behind a mathematical alphanumeric or one of
/// its Letterlike Symbols holes (`𝓍` → `x`, `ℯ` → `e`), drawn when the font
/// lacks the styled one (Latin Modern Math has no lowercase script).
fn unstyled(ch: char) -> Option<char> {
	if !matches!(ch, '\u{1d400}'..='\u{1d7ff}' | '\u{2100}'..='\u{214f}') {
		return None;
	}
	let plain = ch.encode_utf8(&mut [0; char::MAX_LEN_UTF8]).to_nfkd();
	let mut plain = plain.chars();
	plain
		.next()
		.filter(|first| first.is_ascii_alphanumeric() && plain.next().is_none())
}

/// A box frame with its resolved color (`None` = `currentColor`).
#[derive(Clone, Copy)]
struct Frame {
	color: Option<Rgba8>,
}

/// `\boxed`, `\colorbox`, `\fcolorbox`: the body in display style (as
/// `\fbox{$\displaystyle …$}`), padded, over its background and inside its
/// frame.
fn boxed(
	body: &[Node<'_>],
	background: Option<Rgba8>,
	frame: Option<Frame>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let scale = st.scale();
	let inner = list::hlist(body, St::new(crate::ast::MathStyle::Display), ctx);
	let rule = if frame.is_some() {
		BOX_RULE * scale
	} else {
		0.0
	};
	let pad = BOX_SEPARATION * scale + rule;
	let mut out = MathBox {
		width:  inner.width + 2.0 * pad,
		height: inner.height + pad,
		depth:  inner.depth + pad,
		items:  Vec::new(),
	};
	let outer = Rect { x: 0.0, y: -out.height, w: out.width, h: out.height + out.depth };
	if let Some(color) = background {
		out.items.push(Item::Background { rect: outer, color });
	}
	out.place(inner, pad, 0.0);
	if let Some(frame) = frame {
		let half = rule / 2.0;
		out.items.push(Item::Frame {
			rect:   Rect {
				x: outer.x + half,
				y: outer.y + half,
				w: outer.w - rule,
				h: outer.h - rule,
			},
			stroke: rule,
			color:  frame.color,
		});
	}
	out
}

/// `\cancel`, `\bcancel`, `\xcancel`: the body padded on every side, with
/// strokes between the corners of the padded box so the strokes overshoot
/// the ink.
fn cancel(body: &[Node<'_>], rising: bool, falling: bool, st: St, ctx: Ctx) -> MathBox {
	let scale = st.scale();
	let inner = list::hlist(body, st, ctx);
	let pad = CANCEL_PAD * scale;
	let mut out = MathBox {
		width:  inner.width + 2.0 * pad,
		height: inner.height + pad,
		depth:  inner.depth + pad,
		items:  Vec::new(),
	};
	out.place(inner, pad, 0.0);
	let stroke = CANCEL_RULE * scale;
	let (top, bottom) = (-out.height, out.depth);
	if rising {
		out.items.push(Item::Line {
			from: Vec2::new(0.0, bottom),
			to: Vec2::new(out.width, top),
			stroke,
			color: ctx.color,
		});
	}
	if falling {
		out.items.push(Item::Line {
			from: Vec2::new(0.0, top),
			to: Vec2::new(out.width, bottom),
			stroke,
			color: ctx.color,
		});
	}
	out
}

/// `\not`: a long solidus centered over the negated atom.
fn negate(inner: &Node<'_>, st: St, ctx: Ctx) -> MathBox {
	let font = font();
	let mut out = layout(inner, st, ctx).bx;
	let Some(glyph) = font.glyph('\u{338}').or_else(|| font.glyph('/')) else {
		return out;
	};
	let scale = st.scale();
	let bounds = font.bounds(glyph);
	let slash = MathBox::glyph(glyph, scale, ctx.color);
	let x = out.width / 2.0 - f32::midpoint(bounds.x_min, bounds.x_max) * scale;
	out.height = out.height.max(slash.height);
	out.depth = out.depth.max(slash.depth);
	out.place(slash, x, 0.0);
	out
}
