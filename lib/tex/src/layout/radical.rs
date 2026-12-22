//! Radicals (Appendix G rule 11 with the `MATH` radical constants): a surd
//! grown to the cramped radicand plus gap and rule, the rule continuing from
//! the surd's top, and an optional degree in script-script style raised by
//! `RadicalDegreeBottomRaisePercent` and kerned into the surd.

use super::{Ctx, St, boxes::MathBox, delimiter, list, node::MISSING_ADVANCE};
use crate::{
	ast::{MathStyle, Node},
	font::font,
};

/// Typesets `\sqrt[index]{body}`.
pub(super) fn layout(index: Option<&[Node<'_>]>, body: &[Node<'_>], st: St, ctx: Ctx) -> MathBox {
	let font = font();
	let c = font.constants();
	let scale = st.scale();
	let body = list::hlist(body, st.cramp(), ctx);
	let thickness = c.radical_rule_thickness * scale;
	let mut gap = if st.is_display() {
		c.radical_display_style_vertical_gap
	} else {
		c.radical_vertical_gap
	} * scale;
	let inner = body.height + body.depth;
	let Some(glyph) = font.glyph('√') else {
		let mut out = MathBox::kern(MISSING_ADVANCE * scale);
		out.append(body);
		return out;
	};
	let surd = delimiter::vertical(glyph, inner + gap + thickness, scale, ctx.color);
	// A surd taller than needed centers the radicand in the extra room.
	let excess = surd.height + surd.depth - thickness - (inner + gap);
	if excess > 0.0 {
		gap += excess / 2.0;
	}
	// The surd's ink top is the rule's top.
	let top = body.height + gap + thickness;
	let surd_drop = surd.height - top;
	let surd_bottom = surd.depth + surd_drop;
	let surd_width = surd.width;

	let mut radical = MathBox {
		width:  surd_width + body.width,
		height: top + c.radical_extra_ascender * scale,
		depth:  body.depth.max(surd_bottom),
		items:  Vec::new(),
	};
	radical.place(surd, 0.0, surd_drop);
	radical.place(MathBox::rule(body.width, top, thickness - top, ctx.color), surd_width, 0.0);
	radical.place(body, surd_width, 0.0);

	let Some(index) = index else { return radical };
	let degree = list::hlist(index, St::new(MathStyle::ScriptScript), ctx);
	let raise = c.radical_degree_bottom_raise_percent * (top + surd_bottom) - surd_bottom;
	let before = c.radical_kern_before_degree * scale;
	let after = c.radical_kern_after_degree * scale;
	let surd_x = before + degree.width + after;
	// A degree wider than the kerns allow pushes the radical right instead of
	// hanging out on the left.
	let shift = (-surd_x).max(0.0);
	let mut out = MathBox::default();
	out.include(degree, before + shift, -raise);
	out.include(radical, surd_x + shift, 0.0);
	out
}
