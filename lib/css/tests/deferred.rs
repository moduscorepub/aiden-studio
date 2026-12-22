//! A deferred parse ([`parse_stylesheet_deferred`]) with each rule's
//! declarations parsed afterwards ([`Deferred::parse`]) gives what the eager
//! parse gives: the same rules in the same places, the same errors on the
//! same lines.

use aiden_css::{
	Deferred, ParseError, StyleRule, Stylesheet, parse_stylesheet, parse_stylesheet_deferred,
};

/// The deferred parse of `src` with every rule's declarations parsed, minus
/// the rules left declaring nothing (the eager parse files none), and the
/// lines of both steps' errors.
fn deferred(src: &str) -> (Stylesheet, Vec<u32>) {
	let (sheet, mut errors) = parse_stylesheet_deferred(src, "t.css");
	let Stylesheet { rules, keyframes, font_faces, layers } = sheet;
	let rules = rules
		.into_iter()
		.filter_map(|rule: StyleRule<Deferred>| {
			let (declarations, more) = rule.declarations.parse(src, "t.css");
			errors.extend(more);
			let StyleRule { selectors, media, layer, conditions, starting, line, column, .. } = rule;
			let rule =
				StyleRule { selectors, declarations, media, layer, conditions, starting, line, column };
			(!rule.declarations.is_empty()).then_some(rule)
		})
		.collect();
	(Stylesheet { rules, keyframes, font_faces, layers }, lines(errors))
}

/// The eager parse of `src` and the lines of its errors.
fn eager(src: &str) -> (Stylesheet, Vec<u32>) {
	let (sheet, errors) = parse_stylesheet(src, "t.css");
	(sheet, lines(errors))
}

/// The errors' lines, sorted. Only lines: a deferred declaration's column
/// counts from its run's start, and the excerpt of the run's last one lacks
/// the `;` after it.
fn lines(errors: Vec<ParseError>) -> Vec<u32> {
	let mut lines: Vec<_> = errors.into_iter().map(|e| e.line).collect();
	lines.sort_unstable();
	lines
}

#[test]
fn deferred_declarations_parse_to_the_eager_rules() {
	let src = "
		:root { --gap: 4px; color: red }
		.a { margin: 1px 2px; padding: var(--gap) !important; -webkit-font-smoothing: auto }
		.b {
			color: blue;
			/* a comment between declarations */
			&:hover { color: green; }
			opacity: 0.5;
			@media (max-width: 600px) { opacity: 1 }
			width: 2em
		}
		@layer base { .c { border: 1px solid light-dark(#000, #fff) } }
		@media (prefers-reduced-motion: reduce) { .d { transition: none } }
		@keyframes spin { from { rotate: 0deg } to { rotate: 360deg } }
		.e {
			color: red;
			a:hover, .x:hover { box-shadow: inset 0 -1px 0 var(--gap) }
			code { font: 12px monospace; &.ref { color: blue } }
			font:hover { color: green }
			--block: { a: b };
		}
	";
	let (sheet, errors) = eager(src);
	assert!(errors.is_empty(), "{errors:?}");
	assert_eq!(deferred(src), (sheet, errors));
}

#[test]
fn deferred_errors_report_the_eager_parse_lines() {
	let src = ".a {\n  color: red;\n  colour: blue;\n  width: nonsense;\n}\n.b { nope: 1 }\n";
	let (sheet, errors) = eager(src);
	assert_eq!(errors, [3, 4, 6]);
	assert_eq!(deferred(src), (sheet, errors));
}
