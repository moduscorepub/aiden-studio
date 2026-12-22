//! Superscripts and subscripts (Appendix G rules 18a–f with the `MATH` script
//! constants), large operators (rule 13: display variants centered on the
//! axis) and limits stacked above and below (rule 13a).

use super::{
	Ctx, St,
	boxes::MathBox,
	list,
	node::{self, Laid, MISSING_ADVANCE},
	text,
};
use crate::{
	ast::{Limits, Node, OpNucleus, TextFont},
	font::font,
};

/// The gaps of a stack of limits: the `UpperLimit*` / `LowerLimit*`
/// constants for operators, the `StretchStack*` ones over a stretched
/// glyph.
#[derive(Clone, Copy)]
pub(super) struct LimitGaps {
	/// Minimum rise of the upper element's baseline above the base's top.
	pub rise:      f32,
	/// Minimum gap between the upper element's bottom and the base's top.
	pub gap_above: f32,
	/// Minimum drop of the lower element's baseline below the base's bottom.
	pub drop:      f32,
	/// Minimum gap between the base's bottom and the lower element's top.
	pub gap_below: f32,
}

impl LimitGaps {
	/// The large-operator limit gaps at `scale`.
	pub fn limits(scale: f32) -> Self {
		let c = font().constants();
		Self {
			rise:      c.upper_limit_baseline_rise_min * scale,
			gap_above: c.upper_limit_gap_min * scale,
			drop:      c.lower_limit_baseline_drop_min * scale,
			gap_below: c.lower_limit_gap_min * scale,
		}
	}

	/// The stretch-stack gaps at `scale`.
	pub fn stretch_stack(scale: f32) -> Self {
		let c = font().constants();
		Self {
			rise:      c.stretch_stack_top_shift_up * scale,
			gap_above: c.stretch_stack_gap_above_min * scale,
			drop:      c.stretch_stack_bottom_shift_down * scale,
			gap_below: c.stretch_stack_gap_below_min * scale,
		}
	}
}

/// Typesets `base` with its scripts.
pub(super) fn layout(
	base: &Node<'_>,
	sup: Option<&[Node<'_>]>,
	sub: Option<&[Node<'_>]>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let nucleus = node::layout(base, st, ctx);
	let sup = sup.map(|list| list::hlist(list, st.sup(), ctx));
	let sub = sub.map(|list| list::hlist(list, st.sub(), ctx));
	if let Node::Op { limits, .. } = base
		&& match limits {
			Limits::Never => false,
			Limits::Display => st.is_display(),
			Limits::Always => true,
		} {
		return stack(nucleus.bx, sup, sub, nucleus.italic, LimitGaps::limits(st.scale()));
	}
	attach(nucleus, sup, sub, st)
}

/// Scripts at the side of `nucleus` (rules 18a–f).
fn attach(nucleus: Laid, sup: Option<MathBox>, sub: Option<MathBox>, st: St) -> MathBox {
	let c = font().constants();
	let scale = st.scale();
	let base = nucleus.bx;
	let (mut up, mut down) = if nucleus.glyph.is_some() {
		(0.0, 0.0)
	} else {
		(
			base.height - c.superscript_baseline_drop_max * scale,
			base.depth + c.subscript_baseline_drop_min * scale,
		)
	};
	if let Some(sup) = &sup {
		let shift = if st.cramped {
			c.superscript_shift_up_cramped
		} else {
			c.superscript_shift_up
		};
		up = up
			.max(shift * scale)
			.max(sup.depth + c.superscript_bottom_min * scale);
	}
	match (&sup, &sub) {
		(None, Some(sub)) => {
			down = down
				.max(c.subscript_shift_down * scale)
				.max(sub.height - c.subscript_top_max * scale);
		},
		(Some(sup), Some(sub)) => {
			down = down.max(c.subscript_shift_down * scale);
			let gap = (up - sup.depth) - (sub.height - down);
			let minimum = c.sub_superscript_gap_min * scale;
			if gap < minimum {
				down += minimum - gap;
			}
			let lift = c.superscript_bottom_max_with_subscript * scale - (up - sup.depth);
			if lift > 0.0 {
				up += lift;
				down -= lift;
			}
		},
		_ => {},
	}

	let sup_x = base.width;
	let sub_x = base.width - nucleus.italic;
	let mut out = MathBox::default();
	out.include(base, 0.0, 0.0);
	let mut right = out.width;
	if let Some(sup) = sup {
		right = right.max(sup_x + sup.width);
		out.include(sup, sup_x, -up);
	}
	if let Some(sub) = sub {
		right = right.max(sub_x + sub.width);
		out.include(sub, sub_x, down);
	}
	out.width = right + c.space_after_script * scale;
	out
}

/// `over` and `under` centered above and below `base`, the upper one shifted
/// right and the lower one left by half of `italic` (rule 13a).
pub(super) fn stack(
	base: MathBox,
	over: Option<MathBox>,
	under: Option<MathBox>,
	italic: f32,
	gaps: LimitGaps,
) -> MathBox {
	let width = [Some(&base), over.as_ref(), under.as_ref()]
		.into_iter()
		.flatten()
		.fold(0.0_f32, |w, b| w.max(b.width));
	let mut out = MathBox { width, height: base.height, depth: base.depth, items: Vec::new() };
	let (base_height, base_depth) = (base.height, base.depth);
	if let Some(over) = over {
		let lift = gaps.rise.max(gaps.gap_above + over.depth);
		let x = (width - over.width) / 2.0 + italic / 2.0;
		out.include(over, x, -(base_height + lift));
	}
	if let Some(under) = under {
		let drop = gaps.drop.max(gaps.gap_below + under.height);
		let x = (width - under.width) / 2.0 - italic / 2.0;
		out.include(under, x, base_depth + drop);
	}
	let base_x = (width - base.width) / 2.0;
	out.place(base, base_x, 0.0);
	out.width = width;
	out
}

/// A large operator's nucleus: a symbol (its display variant in display
/// style, centered on the axis) or an upright name.
pub(super) fn operator(nucleus: &OpNucleus<'_>, st: St, ctx: Ctx) -> Laid {
	let font = font();
	let c = font.constants();
	let scale = st.scale();
	match nucleus {
		OpNucleus::Name(name) => {
			// Multi-word names (`lim sup`, `arg max`) join with a thin space.
			let mut out = MathBox::default();
			for (i, word) in name.split(' ').enumerate() {
				if i > 0 {
					out.append(MathBox::kern(3.0 * st.mu()));
				}
				out.append(text::run(word, TextFont::Regular, st, ctx.color));
			}
			Laid::plain(out)
		},
		OpNucleus::Symbol(ch) => {
			let Some(glyph) = font.glyph(*ch) else {
				return Laid::plain(MathBox::kern(MISSING_ADVANCE * scale));
			};
			let glyph = if st.is_display() {
				display_variant(glyph, c.display_operator_min_height * scale, scale)
			} else {
				font.at_level(glyph, st.level())
			};
			let mut bx = MathBox::glyph(glyph, scale, ctx.color);
			bx.center_on(c.axis_height * scale);
			Laid { bx, italic: font.italic(glyph) * scale, glyph: None }
		},
	}
}

/// The first vertical variant of `glyph` at least `min_height` tall, else
/// its largest one.
fn display_variant(glyph: u16, min_height: f32, scale: f32) -> u16 {
	let Some(construction) = font().vertical(glyph) else {
		return glyph;
	};
	let mut chosen = glyph;
	for (variant, size) in construction.variants() {
		chosen = variant;
		if size * scale >= min_height {
			break;
		}
	}
	chosen
}

/// Script-style lists for labels above and below a construction.
pub(super) fn labels(
	over: Option<&[Node<'_>]>,
	under: Option<&[Node<'_>]>,
	st: St,
	ctx: Ctx,
) -> (Option<MathBox>, Option<MathBox>) {
	(
		over.map(|list| list::hlist(list, st.sup(), ctx)),
		under.map(|list| list::hlist(list, st.sub(), ctx)),
	)
}
