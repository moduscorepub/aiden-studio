//! Fractions and binomials (Appendix G rule 15 with the `MATH` fraction and
//! stack constants): numerator and denominator shifted from the baseline
//! and pushed apart to clear the bar on the axis, centered over each other,
//! with `\nulldelimiterspace` or sized delimiters on the sides.

use super::{
	Ctx, St,
	boxes::MathBox,
	delimiter::{self, NULL_DELIMITER_SPACE},
	list,
};
use crate::{
	ast::{Frac, MathStyle},
	font::font,
};

/// Height of `\strut` (0.7 `\baselineskip`), which `\cfrac` puts in its
/// numerators.
pub(super) const STRUT_HEIGHT: f32 = 0.84;
/// Depth of `\strut` (0.3 `\baselineskip`).
pub(super) const STRUT_DEPTH: f32 = 0.36;
/// Size of delimiters around a display-style generalized fraction
/// (`\delim1`, cmsy σ20).
const DISPLAY_DELIMITER: f32 = 2.39;
/// Size of delimiters around a generalized fraction in other styles
/// (`\delim2`, cmsy σ21).
const TEXT_DELIMITER: f32 = 1.01;

/// Typesets a fraction or binomial.
pub(super) fn layout(frac: &Frac<'_>, st: St, ctx: Ctx) -> MathBox {
	let c = font().constants();
	let st = match (frac.continued, frac.style) {
		(true, _) => St { style: MathStyle::Display, cramped: st.cramped },
		(false, Some(style)) => St { style, cramped: st.cramped },
		(false, None) => st,
	};
	let (num_st, den_st) = if frac.continued {
		let display = St::new(MathStyle::Display);
		(display, display)
	} else {
		(st.num(), st.den())
	};
	let scale = st.scale();
	let mut num = list::hlist(&frac.num, num_st, ctx);
	if frac.continued {
		num.height = num.height.max(STRUT_HEIGHT * scale);
		num.depth = num.depth.max(STRUT_DEPTH * scale);
	}
	let den = list::hlist(&frac.den, den_st, ctx);
	let axis = c.axis_height * scale;
	let display = st.is_display();

	let (shift_up, shift_down, bar) = if frac.bar {
		let thickness = c.fraction_rule_thickness * scale;
		let (up, down, num_gap, den_gap) = if display {
			(
				c.fraction_numerator_display_style_shift_up,
				c.fraction_denominator_display_style_shift_down,
				c.fraction_num_display_style_gap_min,
				c.fraction_denom_display_style_gap_min,
			)
		} else {
			(
				c.fraction_numerator_shift_up,
				c.fraction_denominator_shift_down,
				c.fraction_numerator_gap_min,
				c.fraction_denominator_gap_min,
			)
		};
		(
			(up * scale).max(num_gap * scale + thickness / 2.0 + axis + num.depth),
			(down * scale).max(den_gap * scale + thickness / 2.0 - axis + den.height),
			Some(thickness),
		)
	} else {
		let (up, down, gap) = if display {
			(
				c.stack_top_display_style_shift_up,
				c.stack_bottom_display_style_shift_down,
				c.stack_display_style_gap_min,
			)
		} else {
			(c.stack_top_shift_up, c.stack_bottom_shift_down, c.stack_gap_min)
		};
		let (up, down) = (up * scale, down * scale);
		// Short of the gap, both halves move apart by half the shortfall.
		let half = ((gap * scale - ((up - num.depth) - (den.height - down))) / 2.0).max(0.0);
		(up + half, down + half, None)
	};

	let width = num.width.max(den.width);
	let mut body = MathBox {
		width,
		height: shift_up + num.height,
		depth: shift_down + den.depth,
		items: Vec::new(),
	};
	let num_x = (width - num.width) / 2.0;
	let den_x = (width - den.width) / 2.0;
	body.place(num, num_x, -shift_up);
	body.place(den, den_x, shift_down);
	if let Some(thickness) = bar {
		body.include(
			MathBox::rule(width, axis + thickness / 2.0, thickness / 2.0 - axis, ctx.color),
			0.0,
			0.0,
		);
	}

	if frac.open.is_none() && frac.close.is_none() {
		let mut out = MathBox::kern(NULL_DELIMITER_SPACE * scale);
		out.append(body);
		out.append(MathBox::kern(NULL_DELIMITER_SPACE * scale));
		return out;
	}
	let size = (if display {
		DISPLAY_DELIMITER
	} else {
		TEXT_DELIMITER
	} * scale)
		.max(delimiter::enclosing_size(body.height, body.depth, st));
	let mut out = delimiter::delimiter(frac.open, size, st, ctx.color);
	out.append(body);
	out.append(delimiter::delimiter(frac.close, size, st, ctx.color));
	out
}
