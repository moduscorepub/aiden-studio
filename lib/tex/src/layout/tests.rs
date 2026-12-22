use aiden_color::Rgba8;
use aiden_math::Vec2;

use super::{
	Ctx, St,
	boxes::{Item, MathBox},
	delimiter, list,
};
use crate::{
	Paint, Style,
	ast::{ArrayKind, ColumnAlign, MathStyle},
	font::font,
	parse::parse,
	render,
};

const DISPLAY: St = St::new(MathStyle::Display);
const TEXT: St = St::new(MathStyle::Text);

fn hlist(tex: &str, st: St) -> MathBox {
	list::hlist(&parse(tex).expect("valid TeX"), st, Ctx::default())
}

/// Any Han the text cascade draws draws in math too, including
/// Simplified-only Han (积) that macOS's Japanese face lacks, whose cascade
/// face (`PingFang`'s `hvgl` build) has no outline tables.
#[test]
fn cjk_symbols_and_text_use_the_drawable_fallback() {
	let mut fonts = aiden_text::FontSystem::new();
	for ch in ['中', '积'] {
		if fonts
			.face_for_char(&aiden_text::TextStyle::default(), ch)
			.is_none()
		{
			continue;
		}
		for formula in [ch.to_string(), format!(r"\text{{{ch}}}")] {
			let bx = hlist(&formula, DISPLAY);
			assert!(
				matches!(&bx.items[..], [Item::Fallback { outline, .. }] if !outline.path.is_empty()),
				"{formula} has no drawable outline",
			);
			assert!(bx.width > 0.0 && bx.height > 0.0, "{formula} is empty");
		}
	}
}

fn axis() -> f32 {
	font().constants().axis_height
}

/// Positions of the glyph items drawing `ch` at `scale`, in paint order.
fn glyphs_of(bx: &MathBox, ch: char) -> Vec<Vec2> {
	let font = font();
	let base = font.glyph(ch).expect("glyph in font");
	bx.items
		.iter()
		.filter_map(|item| match *item {
			Item::Glyph { glyph, x, y, scale, .. } => {
				let level = if scale >= 1.0 {
					super::ScriptLevel::Base
				} else if scale > font.constants().script_script_percent_scale_down {
					super::ScriptLevel::Script
				} else {
					super::ScriptLevel::ScriptScript
				};
				(glyph == font.at_level(base, level)).then_some(Vec2::new(x, y))
			},
			_ => None,
		})
		.collect()
}

fn rules(bx: &MathBox) -> Vec<super::boxes::Rect> {
	bx.items
		.iter()
		.filter_map(|item| match item {
			Item::Rule { rect, .. } => Some(*rect),
			_ => None,
		})
		.collect()
}

/// Ink bounds of everything painted: left, top, right, bottom (y down).
fn ink(bx: &MathBox) -> (f32, f32, f32, f32) {
	let font = font();
	let mut out = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
	for item in &bx.items {
		let (x0, y0, x1, y1) = match *item {
			Item::Glyph { glyph, x, y, scale, .. } => {
				let b = font.bounds(glyph);
				(x + b.x_min * scale, y - b.y_max * scale, x + b.x_max * scale, y - b.y_min * scale)
			},
			Item::Fallback { ref outline, x, y, scale, .. } => {
				let b = crate::font::ink_bounds(&outline.path, scale);
				(x + b.x_min, y - b.y_max, x + b.x_max, y - b.y_min)
			},
			Item::Rule { rect, .. } | Item::Background { rect, .. } | Item::Frame { rect, .. } => {
				(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h)
			},
			Item::Line { from, to, .. } => {
				(from.x.min(to.x), from.y.min(to.y), from.x.max(to.x), from.y.max(to.y))
			},
		};
		out = (out.0.min(x0), out.1.min(y0), out.2.max(x1), out.3.max(y1));
	}
	out
}

#[test]
fn fraction_bar_sits_on_the_axis_between_numerator_and_denominator() {
	for st in [DISPLAY, TEXT] {
		let bx = hlist(r"\frac{a}{b}", st);
		let [bar] = rules(&bx)[..] else {
			panic!("one fraction bar")
		};
		let thickness = font().constants().fraction_rule_thickness;
		assert!((bar.y + bar.h / 2.0 + axis()).abs() < 1e-4, "bar centered on the axis");
		assert!((bar.h - thickness).abs() < 1e-4);
		let [Vec2 { y: num_y, .. }] = glyphs_of(&bx, '𝑎')[..] else {
			panic!("one numerator glyph")
		};
		let [Vec2 { y: den_y, .. }] = glyphs_of(&bx, '𝑏')[..] else {
			panic!("one denominator glyph")
		};
		assert!(num_y < bar.y, "numerator baseline above the bar");
		assert!(den_y > 0.0, "denominator baseline below the math baseline");
	}
	// Display fractions spread further than text ones.
	let display = hlist(r"\frac{a}{b}", DISPLAY);
	let text = hlist(r"\frac{a}{b}", TEXT);
	assert!(display.height > text.height && display.depth > text.depth);
}

#[test]
fn binomial_stacks_without_bar_inside_grown_parentheses() {
	let bx = hlist(r"\binom{n}{k}", DISPLAY);
	assert!(rules(&bx).is_empty());
	let [Vec2 { y: n_y, .. }] = glyphs_of(&bx, '𝑛')[..] else {
		panic!()
	};
	let [Vec2 { y: k_y, .. }] = glyphs_of(&bx, '𝑘')[..] else {
		panic!()
	};
	let gap = font().constants().stack_display_style_gap_min;
	assert!(k_y - n_y > gap, "halves at least the display stack gap apart");
	// The parentheses cover both halves.
	assert!(bx.height >= -n_y && bx.depth >= k_y);
}

#[test]
fn display_limits_stack_while_inline_scripts_attach_at_the_side() {
	let display = hlist(r"\sum_{k}^{n}", DISPLAY);
	let inline = hlist(r"\sum_{k}^{n}", TEXT);
	let sigma = |bx: &MathBox| {
		bx.items
			.iter()
			.find_map(|item| match item {
				Item::Glyph { glyph, x, .. } if font().advance(*glyph) > 0.9 => Some((*glyph, *x)),
				_ => None,
			})
			.expect("the summation sign")
	};
	let (glyph, sigma_x) = sigma(&display);
	let width = font().advance(glyph);
	let [Vec2 { x: k_x, y: k_y }] = glyphs_of(&display, '𝑘')[..] else {
		panic!()
	};
	let [Vec2 { x: n_x, y: n_y }] = glyphs_of(&display, '𝑛')[..] else {
		panic!()
	};
	assert!(k_x > sigma_x && k_x < sigma_x + width, "lower limit under the operator");
	assert!(n_x > sigma_x && n_x < sigma_x + width, "upper limit over the operator");
	let bounds = font().bounds(glyph);
	assert!(n_y < -bounds.y_max && k_y > 0.0);
	// The display variant is at least `DisplayOperatorMinHeight` tall.
	assert!(bounds.y_max - bounds.y_min >= font().constants().display_operator_min_height - 1e-3);

	let (glyph, sigma_x) = sigma(&inline);
	let right = sigma_x + font().advance(glyph);
	let [Vec2 { x: k_x, .. }] = glyphs_of(&inline, '𝑘')[..] else {
		panic!()
	};
	let [Vec2 { x: n_x, .. }] = glyphs_of(&inline, '𝑛')[..] else {
		panic!()
	};
	assert!(k_x >= right - 1e-4 && n_x >= right - 1e-4, "scripts to the right");
}

#[test]
fn delimiters_grow_with_content_and_assemble_when_very_tall() {
	let paren = font().glyph('(').unwrap();
	let mut previous = 0.0;
	for size in [0.5, 1.2, 2.0, 2.9] {
		let bx = delimiter::vertical(paren, size, 1.0, None);
		let total = bx.height + bx.depth;
		assert!(total >= size - 1e-3, "variant covers {size}");
		assert!(total >= previous);
		assert_eq!(bx.items.len(), 1, "a single size variant up to 3em");
		previous = total;
	}
	for size in [4.0, 7.3, 12.0] {
		let bx = delimiter::vertical(paren, size, 1.0, None);
		assert!(bx.items.len() > 2, "assembled from parts");
		assert!((bx.height + bx.depth - size).abs() < 1e-3, "assembly lands on {size}");
	}

	// `\left( … \right)` around ever taller content.
	let mut previous = 0.0;
	for rows in [1, 3, 6, 12] {
		let body = vec![r"x"; rows].join(r"\\");
		let bx = hlist(&format!(r"\left(\begin{{matrix}}{body}\end{{matrix}}\right)"), DISPLAY);
		assert!(bx.height + bx.depth >= previous);
		previous = bx.height + bx.depth;
	}
}

#[test]
fn middle_delimiter_matches_the_outer_ones() {
	let bx = hlist(r"\left( \frac{a}{b} \middle| \frac{\frac{c}{d}}{e} \right)", DISPLAY);
	let delimiter_heights: Vec<f32> = bx
		.items
		.iter()
		.filter_map(|item| match item {
			Item::Glyph { glyph, .. }
				if ['(', '|', ')'].iter().any(|&c| {
					let base = font().glyph(c).unwrap();
					font()
						.vertical(base)
						.is_some_and(|v| v.variants().any(|(g, _)| g == *glyph))
				}) =>
			{
				let b = font().bounds(*glyph);
				Some(b.y_max - b.y_min)
			},
			_ => None,
		})
		.collect();
	assert_eq!(delimiter_heights.len(), 3);
	assert!(
		delimiter_heights
			.iter()
			.all(|h| (h - delimiter_heights[0]).abs() < 0.15)
	);
	assert!(delimiter_heights[0] > 1.5, "grown past the base size");
}

#[test]
fn superscripts_rise_more_than_subscripts_drop_and_cramping_lowers_them() {
	let sup = hlist("x^2", TEXT);
	let sub = hlist("x_2", TEXT);
	let [Vec2 { y: sup_y, .. }] = glyphs_of(&sup, '2')[..] else {
		panic!()
	};
	let [Vec2 { y: sub_y, .. }] = glyphs_of(&sub, '2')[..] else {
		panic!()
	};
	assert!(-sup_y > sub_y && sub_y > 0.0);

	let cramped = hlist("x^2", TEXT.cramp());
	let [Vec2 { y: cramped_y, .. }] = glyphs_of(&cramped, '2')[..] else {
		panic!()
	};
	assert!(cramped_y > sup_y, "cramped superscript sits lower");

	// With both scripts, they keep at least `SubSuperscriptGapMin` apart.
	let both = hlist("x^{2}_{2}", TEXT);
	let positions = glyphs_of(&both, '2');
	let [Vec2 { y: up, .. }, Vec2 { y: down, .. }] = positions[..] else {
		panic!()
	};
	let two = font().bounds(font().at_level(font().glyph('2').unwrap(), super::ScriptLevel::Script));
	let scale = font().constants().script_percent_scale_down;
	let gap = (down - two.y_max * scale) - (up - two.y_min * scale);
	assert!(gap >= font().constants().sub_superscript_gap_min * scale - 1e-4);
}

#[test]
fn subscript_tucks_under_an_italic_overhang() {
	// 𝑓 has an italic correction: the superscript clears it, the subscript
	// does not.
	let bx = hlist("f^2_2", TEXT);
	let [Vec2 { x: sup_x, .. }, Vec2 { x: sub_x, .. }] = glyphs_of(&bx, '2')[..] else {
		panic!()
	};
	let italic = font().italic(font().glyph('𝑓').unwrap());
	assert!(italic > 0.0);
	assert!((sup_x - sub_x - italic).abs() < 1e-4);
}

#[test]
fn array_columns_align_left_center_right() {
	let bx = hlist(r"\begin{array}{lcr} a & a & a \\ www & www & www \end{array}", TEXT);
	let a = glyphs_of(&bx, '𝑎');
	let w = glyphs_of(&bx, '𝑤');
	assert_eq!((a.len(), w.len()), (3, 9));
	let a_width = hlist("a", TEXT).width;
	let w_width = hlist("www", TEXT).width;
	let columns: Vec<f32> = [0, 3, 6].iter().map(|&i| w[i].x).collect();
	assert!((a[0].x - columns[0]).abs() < 1e-4, "left");
	assert!((a[1].x - (columns[1] + (w_width - a_width) / 2.0)).abs() < 1e-3, "center");
	assert!((a[2].x - (columns[2] + w_width - a_width)).abs() < 1e-3, "right");
	// Rows stack downward at least a strut apart.
	assert!(w[0].y - a[0].y >= 1.2 - 1e-4);
	// Centered on the axis.
	assert!(((bx.height - bx.depth) / 2.0 - axis()).abs() < 1e-4);
}

#[test]
fn align_pairs_meet_at_the_alignment_point() {
	let parsed = parse(r"\begin{aligned} a &= b \\ aaa &= c \end{aligned}").unwrap();
	let crate::ast::Node::Array(grid) = &parsed[0] else {
		panic!("an array")
	};
	assert_eq!(grid.kind, ArrayKind::Align);
	assert_eq!(grid.columns.first(), Some(&ColumnAlign::Right));
	let bx = list::hlist(&parsed, DISPLAY, Ctx::default());
	let equals = glyphs_of(&bx, '=');
	assert_eq!(equals.len(), 2);
	assert!((equals[0].x - equals[1].x).abs() < 1e-4, "relations line up");
}

#[test]
fn binary_operators_without_left_operand_become_ordinary() {
	let [plus, a, b, equals] = ["+", "a", "b", "="].map(|tex| hlist(tex, TEXT).width);
	let medium = 4.0 / 18.0;
	assert!((hlist("a+b", TEXT).width - (a + plus + b + 2.0 * medium)).abs() < 1e-4);
	assert!((hlist("+b", TEXT).width - (plus + b)).abs() < 1e-4, "leading");
	assert!((hlist("a+", TEXT).width - (a + plus)).abs() < 1e-4, "trailing");
	let thick = 5.0 / 18.0;
	assert!(
		(hlist("a=+b", TEXT).width - (a + equals + plus + b + 2.0 * thick)).abs() < 1e-4,
		"after a relation"
	);
	// Script styles drop medium and thick spaces.
	let script = TEXT.sup();
	let [plus, a, b] = ["+", "a", "b"].map(|tex| hlist(tex, script).width);
	assert!((hlist("a+b", script).width - (a + plus + b)).abs() < 1e-4);
}

#[test]
fn radical_rule_continues_the_surd_top_above_the_radicand() {
	let bx = hlist(r"\sqrt{x}", DISPLAY);
	let [rule] = rules(&bx)[..] else {
		panic!("one radical rule")
	};
	let c = font().constants();
	assert!((rule.h - c.radical_rule_thickness).abs() < 1e-4);
	let x_top = font().bounds(font().glyph('𝑥').unwrap()).y_max;
	assert!(-(rule.y + rule.h) >= x_top + c.radical_display_style_vertical_gap - 1e-4);
	let surd_top = bx
		.items
		.iter()
		.find_map(|item| match *item {
			Item::Glyph { glyph, y, .. } if Some(glyph) != font().glyph('𝑥') => {
				Some(y - font().bounds(glyph).y_max)
			},
			_ => None,
		})
		.unwrap();
	assert!((surd_top - rule.y).abs() < 1e-4, "surd ink top is the rule top");
	assert!((bx.height - (-rule.y + c.radical_extra_ascender)).abs() < 1e-4);
}

#[test]
fn boxes_cover_their_ink() {
	for tex in [
		r"\frac{a+b}{c} = \sqrt[3]{\frac{x}{y}}",
		r"\left[\sum_{i=1}^{n} i\right]^2 + \int_0^1 x\,dx",
		r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix} \overbrace{a+b}^{n} \underline{c}",
		r"\boxed{x} \colorbox{red}{y} \xrightarrow[n]{f}",
		r"\cancel{x} + \xcancel{\frac{a}{b}}",
	] {
		let bx = hlist(tex, DISPLAY);
		let (x0, y0, x1, y1) = ink(&bx);
		let tolerance = 0.06;
		assert!(x0 >= -tolerance && x1 <= bx.width + tolerance, "{tex}: horizontal ink inside");
		assert!(
			-y0 <= bx.height + tolerance && y1 <= bx.depth + tolerance,
			"{tex}: vertical ink inside"
		);
		assert!(-y0 >= bx.height - 0.25, "{tex}: height not grossly padded");
	}
}

#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "TeX groups, not format arguments")]
fn shapes_merge_per_color_with_backgrounds_first_and_frames_last() {
	let math =
		render(r"\fcolorbox{red}{yellow}{a} + \textcolor{blue}{b} + c + d", Style::Inline).unwrap();
	let red = Rgba8::new(255, 0, 0, 255);
	let yellow = Rgba8::new(255, 255, 0, 255);
	let blue = Rgba8::new(0, 0, 255, 255);
	let summary: Vec<(Option<Rgba8>, Paint)> = math
		.shapes
		.iter()
		.map(|shape| (shape.color, shape.paint))
		.collect();
	assert_eq!(summary[0], (Some(yellow), Paint::Fill), "background first");
	assert!(
		matches!(summary.last(), Some((Some(color), Paint::Stroke(_))) if *color == red),
		"frame last"
	);
	let fills: Vec<Option<Rgba8>> = summary
		.iter()
		.filter(|(_, paint)| *paint == Paint::Fill)
		.skip(1)
		.map(|(color, _)| *color)
		.collect();
	assert_eq!(fills, [None, Some(blue)], "one merged path per color");
}

#[test]
fn cancel_strokes_span_the_padded_box_corner_to_corner() {
	let bx = hlist(r"\xcancel{x}", TEXT);
	let lines: Vec<_> = bx
		.items
		.iter()
		.filter_map(|item| match *item {
			Item::Line { from, to, .. } => Some((from, to)),
			_ => None,
		})
		.collect();
	let (w, top, bottom) = (bx.width, -bx.height, bx.depth);
	assert_eq!(lines, [
		(Vec2::new(0.0, bottom), Vec2::new(w, top)),
		(Vec2::new(0.0, top), Vec2::new(w, bottom))
	]);
	let letter = hlist("x", TEXT);
	assert!(bx.width > letter.width && bx.height > letter.height, "padded around the letter");
}

#[test]
#[expect(clippy::literal_string_with_formatting_args, reason = "TeX groups, not format arguments")]
fn laps_take_no_width_and_overhang_their_side() {
	let x = hlist("x", TEXT).width;
	for (tex, left) in [(r"\mathllap{x}", -x), (r"\mathrlap{x}", 0.0), (r"\mathclap{x}", -x / 2.0)] {
		let bx = hlist(tex, TEXT);
		assert!(bx.width.abs() < 1e-6, "{tex}: zero width");
		let [Vec2 { x: glyph_x, .. }] = glyphs_of(&bx, '𝑥')[..] else {
			panic!("{tex}: one x")
		};
		assert!((glyph_x - left).abs() < 1e-4, "{tex}: x at {glyph_x}, want {left}");
	}
	// A whole formula keeps an overhang at its start in view.
	let math = render(r"\mathllap{x}", Style::Inline).unwrap();
	assert!(math.width > x * 0.8, "widened to the ink: {}", math.width);
}

#[test]
fn letters_the_font_lacks_are_rebuilt_not_dropped() {
	// No lowercase script and no precomposed ǎ in Latin Modern Math: the
	// plain letter, and the letter under a caron accent.
	for tex in [r"\mathcal{x}", r"\mathscr{e}", r"\text{ǎ}", r"\text{\v{a}}"] {
		let bx = hlist(tex, TEXT);
		assert!(!bx.items.is_empty(), "{tex}: drawn");
	}
	let accented = hlist(r"\text{ǎ}", TEXT);
	let plain = hlist(r"\text{a}", TEXT);
	assert!((accented.width - plain.width).abs() < 1e-4, "the accent takes no width");
	assert!(accented.height > plain.height, "the accent sits above the letter");
}

#[test]
fn unknown_characters_advance_without_ink() {
	let bx = hlist("\u{e000}", TEXT);
	assert!(bx.items.is_empty());
	assert!((bx.width - super::node::MISSING_ADVANCE).abs() < 1e-6);
	let math = render("\\text{\u{e000}}x", Style::Inline).unwrap();
	assert!(math.width > super::node::MISSING_ADVANCE);
}

/// Characters the math font lacks take a text face's glyph, or advance
/// without ink when no face maps them, whatever fonts the system has: on
/// Windows the text fallback's font system resolved no face at all, and
/// every formula with Hangul panicked.
#[test]
fn hangul_lays_out_with_or_without_a_text_face() {
	for formula in ["가", r"\text{한글}", "x^{가}"] {
		let bx = hlist(formula, TEXT);
		assert!(bx.width > 0.0, "{formula} takes no width");
	}
}

#[test]
fn path_numbers_are_compact() {
	let mut d = String::new();
	super::paint::command(&mut d, 'M', &[-0.5, 1.0, 0.0004, -0.0004, 12.3456, 0.05]);
	assert_eq!(d, "M-.5 1 0 0 12.346 .05");
}
