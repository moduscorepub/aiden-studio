#![allow(clippy::literal_string_with_formatting_args, reason = "TeX sources are full of braces")]

use std::borrow::Cow;

use aiden_color::Rgba8;
use aiden_i18n::{Locale, with_locale};

use super::parse;
use crate::ast::{
	Array, ArrayKind, Class, ColumnAlign, Limits, List, MathStyle, Node, OpNucleus, TextFont,
};

const fn sym(ch: char, class: Class) -> Node<'static> {
	Node::Symbol { ch, class }
}

const fn ord(ch: char) -> Node<'static> {
	sym(ch, Class::Ord)
}

fn ok(tex: &str) -> List<'_> {
	parse(tex).unwrap_or_else(|err| panic!("{tex:?}: {err}"))
}

/// The error message and offset of an invalid formula.
fn fails(tex: &str) -> (String, usize) {
	let err = with_locale(Locale::EN, || parse(tex).expect_err(tex));
	(err.message, err.offset)
}

fn array(tex: &str) -> Array<'_> {
	match ok(tex).as_slice() {
		[Node::Array(array)] => array.clone(),
		other => panic!("{tex:?}: not one array: {other:?}"),
	}
}

fn scripts<'a>(base: Node<'a>, sup: Option<List<'a>>, sub: Option<List<'a>>) -> Node<'a> {
	Node::Scripts { base: Box::new(base), sup, sub }
}

#[test]
fn letters_digits_and_greek_take_the_default_math_alphabet() {
	assert_eq!(ok("x2\\alpha\\Gamma h\\imath\\partial"), [
		ord('𝑥'),
		ord('2'),
		ord('𝛼'),
		ord('Γ'),
		ord('ℎ'),
		ord('𝚤'),
		ord('𝜕')
	]);
	assert_eq!(ok("\\mathrm{\\partial}"), [ord('∂')]);
}

#[test]
fn math_alphabets_map_to_unicode_math_alphanumerics_and_holes() {
	let cases = [
		("\\mathbb{R}", '\u{211d}'),
		("\\mathbb{A}", '𝔸'),
		("\\mathbb 1", '𝟙'),
		("\\mathcal{B}", 'ℬ'),
		("\\mathcal{A}", '𝒜'),
		("\\mathscr{e}", 'ℯ'),
		("\\mathfrak{C}", 'ℭ'),
		("\\mathfrak{a}", '𝔞'),
		("\\mathbf{x}", '𝐱'),
		("\\mathbf{2}", '𝟐'),
		("\\mathbf{\\Gamma}", '𝚪'),
		("\\boldsymbol{\\alpha}", '𝜶'),
		("\\boldsymbol{x}", '𝒙'),
		("\\mathit{\\Gamma}", '𝛤'),
		("\\mathrm{d}", 'd'),
		("\\mathrm{\\alpha}", 'α'),
		("\\mathsf{A}", '𝖠'),
		("\\mathtt{0}", '𝟶'),
	];
	for (tex, ch) in cases {
		assert_eq!(ok(tex), [ord(ch)], "{tex}");
	}
	assert_eq!(ok("\\mathbf{ab}"), [Node::Group(vec![ord('𝐚'), ord('𝐛')])]);
}

#[test]
fn old_style_font_declarations_last_until_the_group_ends() {
	assert_eq!(ok("{\\bf x}y"), [Node::Group(vec![ord('𝐱')]), ord('𝑦')]);
}

#[test]
fn atoms_get_their_tex_classes() {
	assert_eq!(ok("a+b-c=d,(e)!\\le\\to\\langle"), [
		ord('𝑎'),
		sym('+', Class::Bin),
		ord('𝑏'),
		sym('−', Class::Bin),
		ord('𝑐'),
		sym('=', Class::Rel),
		ord('𝑑'),
		sym(',', Class::Punct),
		sym('(', Class::Open),
		ord('𝑒'),
		sym(')', Class::Close),
		sym('!', Class::Close),
		sym('≤', Class::Rel),
		sym('→', Class::Rel),
		sym('⟨', Class::Open),
	]);
	assert_eq!(ok("≤∑"), [sym('≤', Class::Rel), Node::Op {
		nucleus: OpNucleus::Symbol('∑'),
		limits:  Limits::Display,
	}]);
	assert_eq!(ok("\\ldots\\cdot"), [sym('…', Class::Inner), sym('⋅', Class::Bin)]);
}

#[test]
fn operators_carry_their_limits() {
	let op = |nucleus, limits| Node::Op { nucleus, limits };
	assert_eq!(ok("\\sum\\int\\lim\\sin\\limsup"), [
		op(OpNucleus::Symbol('∑'), Limits::Display),
		op(OpNucleus::Symbol('∫'), Limits::Never),
		op(OpNucleus::Name(Cow::Borrowed("lim")), Limits::Display),
		op(OpNucleus::Name(Cow::Borrowed("sin")), Limits::Never),
		op(OpNucleus::Name(Cow::Borrowed("lim sup")), Limits::Display),
	]);
	assert_eq!(ok("\\int\\limits_0^1"), [scripts(
		op(OpNucleus::Symbol('∫'), Limits::Always),
		Some(vec![ord('1')]),
		Some(vec![ord('0')]),
	)]);
	assert_eq!(ok("\\sum_i\\nolimits"), [scripts(
		op(OpNucleus::Symbol('∑'), Limits::Never),
		None,
		Some(vec![ord('𝑖')]),
	)]);
}

#[test]
fn operatorname_borrows_plain_names_and_star_sets_display_limits() {
	let parsed = ok("\\operatorname{rank}");
	let [Node::Op { nucleus: OpNucleus::Name(name), limits }] = parsed.as_slice() else {
		panic!("not an operator")
	};
	assert!(matches!(name, Cow::Borrowed("rank")));
	assert_eq!(*limits, Limits::Never);
	assert_eq!(ok("\\operatorname*{arg\\,max}"), [Node::Op {
		nucleus: OpNucleus::Name(Cow::Owned("arg max".into())),
		limits:  Limits::Display,
	}]);
}

#[test]
fn scripts_attach_in_either_order() {
	let expected = [scripts(ord('𝑎'), Some(vec![ord('𝑏')]), Some(vec![ord('𝑐')]))];
	assert_eq!(ok("a^b_c"), expected);
	assert_eq!(ok("a_c^b"), expected);
	assert_eq!(ok("x^12"), [scripts(ord('𝑥'), Some(vec![ord('1')]), None), ord('2')]);
	assert_eq!(ok("^2"), [scripts(Node::Group(vec![]), Some(vec![ord('2')]), None)]);
	assert_eq!(ok("a\\,_1"), [
		ord('𝑎'),
		Node::Space(3.0 / 18.0),
		scripts(Node::Group(vec![]), None, Some(vec![ord('1')])),
	]);
	assert_eq!(ok("{x^2}^3"), [scripts(
		Node::Group(vec![scripts(ord('𝑥'), Some(vec![ord('2')]), None)]),
		Some(vec![ord('3')]),
		None,
	)]);
}

#[test]
fn double_scripts_are_errors() {
	assert_eq!(fails("a^b^c"), ("double superscript".into(), 3));
	assert_eq!(fails("a_b_c"), ("double subscript".into(), 3));
	assert_eq!(fails("a^b'"), ("double superscript".into(), 3));
	assert_eq!(fails("a^"), ("missing argument for `^`".into(), 2));
	assert_eq!(fails("a_}"), ("missing argument for `_`".into(), 2));
}

#[test]
fn primes_are_superscripts_merged_with_an_explicit_one() {
	let prime = |ch| sym(ch, Class::Ord);
	assert_eq!(ok("f'"), [scripts(ord('𝑓'), Some(vec![prime('′')]), None)]);
	assert_eq!(ok("f'''"), [scripts(ord('𝑓'), Some(vec![prime('‴')]), None)]);
	assert_eq!(ok("f''^2"), [scripts(ord('𝑓'), Some(vec![prime('″'), ord('2')]), None)]);
	assert_eq!(ok("f_1'"), [scripts(ord('𝑓'), Some(vec![prime('′')]), Some(vec![ord('1')]))]);
}

#[test]
fn not_prefers_precomposed_negations() {
	assert_eq!(ok("\\not=\\not\\in\\not{\\subseteq}"), [
		sym('≠', Class::Rel),
		sym('∉', Class::Rel),
		sym('⊈', Class::Rel),
	]);
	assert_eq!(ok("\\not\\sqsubset"), [Node::Negate(Box::new(sym('⊏', Class::Rel)))]);
}

#[test]
fn left_right_pairs_with_middle_and_null_delimiters() {
	assert_eq!(ok("\\left\\{a\\middle|b\\right."), [Node::LeftRight {
		open:  Some('{'),
		body:  vec![ord('𝑎'), Node::Middle(Some('|')), ord('𝑏')],
		close: None,
	}]);
	assert_eq!(ok("\\left<x\\right\\rangle"), [Node::LeftRight {
		open:  Some('⟨'),
		body:  vec![ord('𝑥')],
		close: Some('⟩'),
	}]);
	assert_eq!(ok("\\Bigr)"), [Node::SizedDelim {
		ch:    Some(')'),
		size:  2,
		class: Class::Close,
	}]);
}

#[test]
fn unbalanced_delimiters_report_where() {
	assert_eq!(fails("a\\left(b"), ("`\\left` without matching `\\right`".into(), 1));
	assert_eq!(fails("{\\left(b}"), ("`\\left` without matching `\\right`".into(), 1));
	assert_eq!(fails("ab\\right)"), ("`\\right` without `\\left`".into(), 2));
	assert_eq!(fails("a\\middle|"), ("`\\middle` without `\\left`".into(), 1));
	assert_eq!(fails("\\left x\\right)"), ("missing delimiter after `\\left`".into(), 6));
	assert_eq!(fails("x{a"), ("missing `}`".into(), 1));
	assert_eq!(fails("a}"), ("unmatched `}`".into(), 1));
	assert_eq!(fails("\\frac{a}"), ("missing argument for `\\frac`".into(), 8));
	assert_eq!(fails("\\sqrt[3{x}"), ("missing `]`".into(), 5));
}

#[test]
fn fractions_radicals_and_infix_fractions() {
	let Node::Frac(frac) = &ok("\\dbinom12")[0] else {
		panic!("not a fraction")
	};
	assert_eq!(
		(frac.bar, frac.open, frac.close, frac.style),
		(false, Some('('), Some(')'), Some(MathStyle::Display))
	);
	assert_eq!(ok("\\sqrt[3]{x}"), [Node::Radical {
		index: Some(vec![ord('3')]),
		body:  vec![ord('𝑥')],
	}]);
	let Node::Group(group) = &ok("{a+b \\over c}")[0] else {
		panic!("not a group")
	};
	let [Node::Frac(frac)] = group.as_slice() else {
		panic!("not a fraction")
	};
	assert_eq!((frac.num.len(), frac.den.as_slice(), frac.bar), (3, [ord('𝑐')].as_slice(), true));
	assert_eq!(fails("a\\over b\\over c"), ("ambiguous fraction: use `\\frac`".into(), 8));
}

#[test]
fn braces_take_their_label_from_the_matching_script() {
	assert_eq!(ok("\\overbrace{a}^n"), [Node::Brace {
		body:  vec![ord('𝑎')],
		ch:    '⏞',
		over:  true,
		label: Some(vec![ord('𝑛')]),
	}]);
	assert_eq!(ok("\\underbrace{a}^n"), [scripts(
		Node::Brace { body: vec![ord('𝑎')], ch: '⏟', over: false, label: None },
		Some(vec![ord('𝑛')]),
		None,
	)]);
}

#[test]
fn matrices_and_cases_carry_delimiters_and_alignment() {
	let m = array("\\begin{pmatrix} a & b \\\\ c & d \\\\ \\end{pmatrix}");
	assert_eq!(m.rows.len(), 2);
	assert_eq!(m.columns, [ColumnAlign::Center; 2]);
	assert_eq!(
		(m.open, m.close, m.kind, m.style),
		(Some('('), Some(')'), ArrayKind::Matrix, MathStyle::Text)
	);
	assert_eq!((m.vlines, m.hlines), (vec![false; 3], vec![false; 3]));

	let m = array("\\begin{bmatrix*}[r] 1 \\end{bmatrix*}");
	assert_eq!((m.columns, m.open), (vec![ColumnAlign::Right], Some('[')));

	let c = array("\\begin{cases} 1 & x>0 \\\\ 0 & \\text{else} \\end{cases}");
	assert_eq!((c.open, c.close, c.kind), (Some('{'), None, ArrayKind::Cases));
	assert_eq!(c.columns, [ColumnAlign::Left; 2]);
	let r = array("\\begin{drcases} a \\end{drcases}");
	assert_eq!((r.open, r.close, r.style), (None, Some('}'), MathStyle::Display));
	assert_eq!(array("\\begin{smallmatrix}a\\end{smallmatrix}").style, MathStyle::Script);
}

#[test]
fn array_specs_give_columns_and_rules() {
	let a = array(
		"\\begin{array}{@{}c|*{2}{r}|l@{}} \\hline a & b \\\\ \\hline \\hline c \\\\ \\hline \
		 \\end{array}",
	);
	assert_eq!(a.columns, [
		ColumnAlign::Center,
		ColumnAlign::Right,
		ColumnAlign::Right,
		ColumnAlign::Left
	]);
	assert_eq!(a.vlines, [false, true, false, true, false]);
	assert_eq!(a.rows.len(), 2);
	assert_eq!(a.hlines, [true, true, true]);
	assert_eq!(fails("\\begin{array}{cz} a \\end{array}").1, 14);
	assert_eq!(fails("a & \\hline b").0, "misplaced `\\hline`");
}

#[test]
fn align_cells_start_with_an_empty_group_on_the_left_side() {
	let a = array("\\begin{aligned} x &= 1 & y &= 2 \\\\ &\\le 3 \\end{aligned}");
	assert_eq!(a.kind, ArrayKind::Align);
	assert_eq!(a.columns, [
		ColumnAlign::Right,
		ColumnAlign::Left,
		ColumnAlign::Right,
		ColumnAlign::Left
	]);
	assert_eq!(a.rows[0][1], [Node::Group(vec![]), sym('=', Class::Rel), ord('1')]);
	assert_eq!(a.rows[0][2], [ord('𝑦')]);
	assert_eq!(a.rows[1][1], [Node::Group(vec![]), sym('≤', Class::Rel), ord('3')]);
}

#[test]
fn top_level_rows_become_gather_or_align_arrays() {
	let g = array("a \\\\ b");
	assert_eq!(
		(g.kind, g.rows.len(), g.columns.as_slice()),
		(ArrayKind::Gather, 2, [ColumnAlign::Center].as_slice())
	);
	let a = array("a &= b \\\\ c &= d");
	assert_eq!((a.kind, a.style), (ArrayKind::Align, MathStyle::Display));
	assert_eq!(ok("a \\\\"), [ord('𝑎')]);
	assert_eq!(ok("\\begin{equation} a \\end{equation}"), [Node::Style {
		style: MathStyle::Display,
		body:  vec![ord('𝑎')],
	}]);
	assert_eq!(array("\\begin{equation*} a &= b \\end{equation*}").kind, ArrayKind::Align);
	assert_eq!(array("\\substack{i<n \\\\ j}").kind, ArrayKind::Substack);
}

#[test]
fn environment_errors_point_at_the_culprit() {
	assert_eq!(
		fails("\\begin{matrix} a \\end{pmatrix}"),
		("`\\end{pmatrix}` does not match `\\begin{matrix}`".into(), 17)
	);
	assert_eq!(fails("x \\begin{matrix} a"), ("missing `\\end{matrix}`".into(), 2));
	assert_eq!(fails("a \\end{matrix}"), ("`\\end{matrix}` without `\\begin`".into(), 2));
	assert_eq!(
		fails("\\begin{tabular} a \\end{tabular}"),
		("unknown environment `tabular`".into(), 7)
	);
	assert_eq!(fails("\\begin{matrix} a } \\end{matrix}"), ("unmatched `}`".into(), 17));
	assert_eq!(fails("{a & b}").0, "misplaced `&`");
}

#[test]
fn color_declarations_wrap_the_rest_of_their_group() {
	let red = Rgba8::new(255, 0, 0, 255);
	assert_eq!(ok("{a\\color{red} b c} d"), [
		Node::Group(vec![ord('𝑎'), Node::Color {
			color: red, body: vec![ord('𝑏'), ord('𝑐')]
		}]),
		ord('𝑑'),
	]);
	assert_eq!(ok("\\textcolor[RGB]{255,0,0}{x}y"), [
		Node::Color { color: red, body: vec![ord('𝑥')] },
		ord('𝑦')
	]);
	assert_eq!(ok("\\displaystyle a"), [Node::Style {
		style: MathStyle::Display,
		body:  vec![ord('𝑎')],
	}]);
	assert_eq!(fails("x\\color{nope} y"), ("invalid color `nope`".into(), 8));
	assert_eq!(fails("\\textcolor[rgb]{1,0}{x}").1, 16);
}

#[test]
fn boxes_take_text_bodies_and_frame_colors() {
	let (red, blue) = (Rgba8::new(255, 0, 0, 255), Rgba8::new(0, 0, 255, 255));
	assert_eq!(ok("\\fcolorbox{red}{blue}{hi}"), [Node::Boxed {
		body:       vec![Node::Text { text: Cow::Borrowed("hi"), font: TextFont::Regular }],
		background: Some(blue),
		frame:      Some(Some(red)),
	}]);
	assert_eq!(ok("\\boxed{x}"), [Node::Boxed {
		body:       vec![Node::Style { style: MathStyle::Display, body: vec![ord('𝑥')] }],
		background: None,
		frame:      Some(None),
	}]);
}

#[test]
fn text_mode_keeps_spaces_decodes_escapes_and_borrows_when_it_can() {
	let text = |tex| match ok(tex).as_slice() {
		[Node::Text { text, font }] => (text.clone(), *font),
		other => panic!("{other:?}"),
	};
	let (plain, font) = text("\\text{ if  x }");
	assert_eq!((plain.as_ref(), font), (" if x ", TextFont::Regular));
	assert!(matches!(text("\\textbf{a b}"), (Cow::Borrowed("a b"), TextFont::Bold)));
	assert!(matches!(&text("\\text{50\\%}").0, Cow::Owned(s) if s == "50%"));
	assert_eq!(text("\\text{\\{a\\} \\& \\$ -- x}").0, "{a} & $ – x");
	assert_eq!(ok("\\text{if $x$ \\textit{or}}"), [Node::Group(vec![
		Node::Text { text: Cow::Borrowed("if "), font: TextFont::Regular },
		Node::Group(vec![ord('𝑥')]),
		Node::Text { text: Cow::Borrowed(" "), font: TextFont::Regular },
		Node::Text { text: Cow::Borrowed("or"), font: TextFont::Italic },
	])]);
	assert_eq!(fails("\\text{a $b}").0, "unterminated math in text");
}

#[test]
fn text_accents_precompose_and_declarations_end_with_their_group() {
	let text = |tex| match ok(tex).as_slice() {
		[Node::Text { text, .. }] => text.to_string(),
		other => panic!("{tex:?}: {other:?}"),
	};
	assert_eq!(text(r#"\text{Schr\"odinger na\"{\i}ve \v{C}ech}"#), "Schrödinger naïve Čech");
	// No precomposed letter: the combining mark follows the base.
	assert_eq!(text(r"\text{\'x}"), "x\u{301}");
	assert_eq!(text(r"\text{\S 2 \ss\textdegree}"), "§2 ß°");
	// Math mode takes them as text, as LaTeX does after a warning.
	assert_eq!(text(r"\'e"), "é");
	assert_eq!(ok(r"\text{a {\bf b} c \it d}"), [Node::Group(vec![
		Node::Text { text: Cow::Borrowed("a "), font: TextFont::Regular },
		Node::Text { text: Cow::Borrowed("b"), font: TextFont::Bold },
		Node::Text { text: Cow::Borrowed(" c "), font: TextFont::Regular },
		Node::Text { text: Cow::Borrowed("d"), font: TextFont::Italic },
	])]);
	assert_eq!(ok(r"\text{\'\foo}"), [Node::Error(r"\foo")]);
}

#[test]
fn braket_bars_become_middle_delimiters_only_in_sized_forms() {
	let middle = Node::Middle(Some('|'));
	let [Node::LeftRight { open: Some('⟨'), body, close: Some('⟩') }] = &ok(r"\Braket{a|b|c}")[..]
	else {
		panic!("\\Braket is a \\left … \\right")
	};
	assert_eq!(body.iter().filter(|node| **node == middle).count(), 2);
	let [Node::LeftRight { body, .. }] = &ok(r"\Set{x|y|z}")[..] else {
		panic!("\\Set is a \\left … \\right")
	};
	assert_eq!(body.iter().filter(|node| **node == middle).count(), 1, "only the first bar");
	assert!(body.contains(&ord('|')), "later bars stay");
	let bra = format!("{:?}", ok(r"\bra{a|b}"));
	assert!(!bra.contains("Middle"), "{bra}");
}

#[test]
fn arguments_may_be_single_tokens() {
	assert_eq!(ok(r"\operatorname g"), [Node::Op {
		nucleus: OpNucleus::Name(Cow::Borrowed("g")),
		limits:  Limits::Never,
	}]);
	let [Node::Frac(frac)] = &ok(r"\genfrac ( ] {0pt}{}a{b}")[..] else {
		panic!("a fraction")
	};
	assert_eq!((frac.open, frac.close, frac.bar), (Some('('), Some(']'), false));
	assert_eq!(fails(r"\smash[x]{a}").0, "invalid `\\smash` option");
}

#[test]
fn spacing_commands_measure_in_em() {
	assert_eq!(ok("\\,\\!\\quad\\hspace{2pt}\\kern-1em\\mkern 9mu~"), [
		Node::Space(3.0 / 18.0),
		Node::Space(-3.0 / 18.0),
		Node::Space(1.0),
		Node::Space(0.2),
		Node::Space(-1.0),
		Node::Space(0.5),
		Node::Space(1.0 / 3.0),
	]);
	assert_eq!(fails("\\hspace{3}").0, "invalid dimension");
}

#[test]
fn unknown_commands_become_error_nodes() {
	assert_eq!(ok("\\foo{x}"), [Node::Error("\\foo"), Node::Group(vec![ord('𝑥')])]);
}

#[test]
fn tags_render_in_place() {
	assert_eq!(ok("a\\tag{1}"), [
		ord('𝑎'),
		Node::Space(2.0),
		sym('(', Class::Open),
		Node::Text { text: Cow::Borrowed("1"), font: TextFont::Regular },
		sym(')', Class::Close),
	]);
}

#[test]
fn stacks_keep_the_class_of_their_base() {
	let Node::Stack { class, .. } = &ok("\\overset{!}{=}")[0] else {
		panic!("not a stack")
	};
	assert_eq!(*class, Class::Rel);
	let Node::Stack { class, .. } = &ok("\\stackrel{a}{b}")[0] else {
		panic!("not a stack")
	};
	assert_eq!(*class, Class::Rel);
	let Node::Stack { class, .. } = &ok("\\underset{a}{bc}")[0] else {
		panic!("not a stack")
	};
	assert_eq!(*class, Class::Ord);
}

#[test]
fn deep_nesting_is_rejected_not_overflowed() {
	let tex = "{".repeat(10_000);
	assert_eq!(fails(&tex).0, "formula nested too deeply");
}

#[test]
fn is_math_tells_math_from_document_latex() {
	use super::is_math;
	assert!(is_math(r"d(x,z) \le d(x,y) + d(y,z)"));
	assert!(is_math(r"a \\ b"));
	assert!(is_math(r"\begin{align} a &= b \end{align}"));
	assert!(!is_math(r"\section{Intro} text"));
	assert!(!is_math(r"\text{\foo}"));
	assert!(!is_math(r"\documentclass{article}\begin{document}x\end{document}"));
	assert!(!is_math("{"));
}
