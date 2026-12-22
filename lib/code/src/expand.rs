//! Expand and shrink selection without a syntax tree.
//!
//! Each expand grows every selection to the first of these that holds it
//! and is larger: the subword around it, the word, the string literal's
//! contents, the literal with its quotes, the contents of the enclosing
//! bracket pair, the pair with its brackets (outward, pair by pair), its
//! whole lines, the document; selections that meet merge. Shrink returns to
//! the selections the last expand replaced ([`History`]).

use std::ops::Range;

use aiden_highlight::{Run, Token};
use aiden_textbuf::{Rope, Selection, Selections, segment};

use super::select;

/// What growing a selection reads besides the text.
pub struct Scope<'a> {
	/// The text.
	pub text:     &'a Rope,
	/// Whether byte `at` sits in a string or comment token (its brackets
	/// don't pair).
	pub quoted:   &'a dyn Fn(usize) -> bool,
	/// The string literal holding caret `at`: with its quotes, and its
	/// contents.
	pub string:   &'a dyn Fn(usize) -> Option<(Range<usize>, Range<usize>)>,
	/// The whole the last step selects (an inline view's lines).
	pub doc:      Range<usize>,
	/// Bytes a bracket scan reads at most.
	pub limit:    usize,
	/// Optional Tree-sitter AST ancestor range lookup (preferred when fresh).
	pub ast_grow: Option<&'a dyn Fn(Range<usize>) -> Option<Range<usize>>>,
}

/// Every selection grown by [`grow`], merged where they meet.
pub fn expand(s: &Scope<'_>, sels: &Selections) -> Selections {
	let mut out = sels.clone();
	out.transform(|sel| {
		let r = grow(s, sel.range());
		if r == sel.range() {
			sel
		} else {
			Selection { goal: None, ..sel.with_range(r.start, r.end) }
		}
	});
	out
}

/// The first range larger than `r` holding it, in the order of the module
/// docs; `r` itself when nothing is (the whole document).
pub fn grow(s: &Scope<'_>, r: Range<usize>) -> Range<usize> {
	let text = s.text;
	let holds = |c: &Range<usize>| c.start <= r.start && r.end <= c.end && *c != r;
	let ast_next = s
		.ast_grow
		.and_then(|f| f(r.clone()))
		.map(|c| c.start.max(s.doc.start)..c.end.min(s.doc.end))
		.filter(holds);

	let sub = segment::subword_at(text, r.start).map(|(a, b)| a..b);
	if let Some(c) = sub.clone().filter(holds)
		&& ast_next
			.as_ref()
			.is_none_or(|a| c.len() < a.len() && a.start <= c.start && c.end <= a.end)
	{
		return c;
	}
	if sub.is_some() {
		let (a, b) = segment::word_at(text, r.start);
		let word = a..b;
		if holds(&word)
			&& ast_next
				.as_ref()
				.is_none_or(|n| word.len() < n.len() && n.start <= word.start && word.end <= n.end)
		{
			return word;
		}
	}
	if let Some(ast) = ast_next {
		return ast;
	}
	if let Some((full, contents)) = (s.string)(r.start) {
		if holds(&contents) {
			return contents;
		}
		if holds(&full) {
			return full;
		}
	}
	if let Some((open, close)) = select::enclosing_pair(text, r.clone(), s.quoted, s.limit) {
		let contents = open + 1..close;
		return if holds(&contents) {
			contents
		} else {
			open..close + 1
		};
	}
	let first = text.byte_to_line(r.start);
	let end_line = text.byte_to_line(r.end);
	let last = if r.end > r.start && r.end == text.line_to_byte(end_line) {
		end_line - 1
	} else {
		end_line
	};
	let lines = text.line_to_byte(first).max(s.doc.start)
		..(text.line_range(last).end + text.line_end_len(last)).min(s.doc.end);
	if holds(&lines) {
		return lines;
	}
	if holds(&s.doc) { s.doc.clone() } else { r }
}

/// Whether `c` delimits string literals.
const fn is_quote(c: char) -> bool {
	matches!(c, '"' | '\'' | '`')
}

/// The string literal holding caret `at` (a byte of `line`) by the line's
/// highlight `runs`: adjacent string and escape runs and the quotes around
/// them, or, where the grammar colors its quotes as string too, the quotes
/// inside them. `(with quotes, contents)`.
pub fn literal_in_runs(
	runs: &[Run],
	line: &str,
	at: usize,
) -> Option<(Range<usize>, Range<usize>)> {
	let stringy = |t: Token| matches!(t, Token::String | Token::Escape);
	let at = u32::try_from(at).ok()?;
	let i = runs
		.iter()
		.position(|(t, r)| stringy(*t) && r.start <= at && at <= r.end)?;
	let (mut a, mut b) = (runs[i].1.start, runs[i].1.end);
	for (t, r) in runs[..i].iter().rev() {
		if !stringy(*t) || r.end != a {
			break;
		}
		a = r.start;
	}
	for (t, r) in &runs[i + 1..] {
		if !stringy(*t) || r.start != b {
			break;
		}
		b = r.end;
	}
	let (a, b) = (a as usize, b as usize);
	let body = line.get(a..b)?;
	let lead = body.chars().take_while(|&c| is_quote(c)).count();
	if lead == body.len() && lead > 0 {
		let mid = a + lead / 2;
		return Some((a..b, mid..mid));
	}
	if lead > 0 {
		let trail = body[lead..]
			.chars()
			.rev()
			.take_while(|&c| is_quote(c))
			.count();
		return Some((a..b, a + lead..b - trail));
	}
	let before = line[..a].chars().rev().take_while(|&c| is_quote(c)).count();
	let after = line[b..].chars().take_while(|&c| is_quote(c)).count();
	Some((a - before..b + after, a..b))
}

/// The quoted text holding caret `at` on `line` by scanning its quotes
/// (no highlighting): backslash escapes, and a quote after a letter or
/// digit is an apostrophe. `(with quotes, contents)`.
pub fn quoted_on_line(line: &str, at: usize) -> Option<(Range<usize>, Range<usize>)> {
	let mut open: Option<(usize, char)> = None;
	let mut prev: Option<char> = None;
	let mut escaped = false;
	for (i, c) in line.char_indices() {
		match open {
			Some(_) if escaped => escaped = false,
			Some(_) if c == '\\' => escaped = true,
			Some((o, q)) if c == q => {
				if o < at && at <= i {
					return Some((o..i + 1, o + 1..i));
				}
				open = None;
			},
			Some(_) => {},
			None if is_quote(c) && !prev.is_some_and(char::is_alphanumeric) => open = Some((i, c)),
			None => {},
		}
		prev = Some(c);
	}
	None
}

/// The selections each expand replaced, the last on top, for shrink. They
/// hold while the selections and the text are the ones the last expand or
/// shrink left; any other change of either empties them.
#[derive(Debug, Default)]
pub struct History {
	/// The selections before each expand.
	stack: Vec<Selections>,
	/// The selections the last step left and the document version then.
	left:  Option<(Selections, u64)>,
}

impl History {
	/// Records an expand from `from` to `to` at document `version`.
	pub fn expanded(&mut self, from: &Selections, to: &Selections, version: u64) {
		self.sync(from, version);
		if !to.same_ranges(from) {
			self.stack.push(from.clone());
		}
		self.left = Some((to.clone(), version));
	}

	/// The selections the expand that led to `sels` replaced; `None` when
	/// none did.
	pub fn shrink(&mut self, sels: &Selections, version: u64) -> Option<Selections> {
		self.sync(sels, version);
		let prev = self.stack.pop()?;
		self.left = Some((prev.clone(), version));
		Some(prev)
	}

	/// Empties the stack unless `sels` at `version` are what the last step
	/// left.
	fn sync(&mut self, sels: &Selections, version: u64) {
		let held = self
			.left
			.as_ref()
			.is_some_and(|(left, v)| *v == version && left.same_ranges(sels));
		if !held {
			self.stack.clear();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A scope over the whole of `text`.
	fn scope<'a>(
		text: &'a Rope,
		quoted: &'a dyn Fn(usize) -> bool,
		string: &'a dyn Fn(usize) -> Option<(Range<usize>, Range<usize>)>,
	) -> Scope<'a> {
		Scope { text, quoted, string, doc: 0..text.len(), limit: 10_000, ast_grow: None }
	}

	/// The ranges of `sels`.
	fn ranges(sels: &Selections) -> Vec<Range<usize>> {
		sels.iter().map(Selection::range).collect()
	}

	const CODE: &str = r#"f(a, g("fooBar baz", [1, 2]))"#;

	#[test]
	fn expand_goes_subword_word_string_brackets_lines_document() {
		let text = Rope::from(CODE);
		let quoted = |p: usize| quoted_on_line(CODE, p).is_some();
		let string = |at: usize| quoted_on_line(CODE, at);
		let s = scope(&text, &quoted, &string);
		let mut r = 9..9;
		let mut seen = Vec::new();
		for _ in 0..10 {
			r = grow(&s, r);
			seen.push(&CODE[r.clone()]);
		}
		assert_eq!(seen, [
			"foo",
			"fooBar",
			"fooBar baz",
			r#""fooBar baz""#,
			r#""fooBar baz", [1, 2]"#,
			r#"("fooBar baz", [1, 2])"#,
			r#"a, g("fooBar baz", [1, 2])"#,
			r#"(a, g("fooBar baz", [1, 2]))"#,
			CODE,
			CODE,
		]);
		// From inside the square pair: its contents, the pair, then g's.
		assert_eq!(grow(&s, 22..23), 22..26);
		assert_eq!(grow(&s, 22..26), 21..27);
		assert_eq!(grow(&s, 21..27), 7..27);
		// An empty pair: the brackets.
		let text = Rope::from("x()");
		let none = |_: usize| None;
		let no = |_: usize| false;
		assert_eq!(grow(&scope(&text, &no, &none), 2..2), 1..3);
	}

	#[test]
	fn whole_lines_come_before_the_document() {
		let text = Rope::from("one two\nthree\nfour");
		let none = |_: usize| None;
		let no = |_: usize| false;
		let s = scope(&text, &no, &none);
		assert_eq!(grow(&s, 1..1), 0..3);
		assert_eq!(grow(&s, 0..3), 0..8);
		assert_eq!(grow(&s, 2..10), 0..14);
		assert_eq!(grow(&s, 0..8), 0..18, "whole lines already: the document");
		// An inline view's whole is its own lines.
		let inline = Scope { doc: 8..13, ..scope(&text, &no, &none) };
		assert_eq!(grow(&inline, 8..13), 8..13);
	}

	#[test]
	fn carets_grow_apart_then_merge() {
		let text = Rope::from(CODE);
		let quoted = |p: usize| quoted_on_line(CODE, p).is_some();
		let string = |at: usize| quoted_on_line(CODE, at);
		let s = scope(&text, &quoted, &string);
		let sels = Selections::new([Selection::caret(9), Selection::caret(16)], 1);
		let once = expand(&s, &sels);
		assert_eq!(ranges(&once), [8..11, 15..18]);
		let twice = expand(&s, &once);
		let merged = ranges(&twice);
		assert_eq!(merged.len(), 1, "the word and the string contents merge");
		assert_eq!(merged[0], 8..18);
	}

	#[test]
	fn shrink_retraces_expands_until_the_selections_change() {
		let text = Rope::from(CODE);
		let quoted = |p: usize| quoted_on_line(CODE, p).is_some();
		let string = |at: usize| quoted_on_line(CODE, at);
		let s = scope(&text, &quoted, &string);
		let mut h = History::default();
		let s0 = Selections::caret(9);
		let s1 = expand(&s, &s0);
		h.expanded(&s0, &s1, 1);
		let s2 = expand(&s, &s1);
		h.expanded(&s1, &s2, 1);
		assert_eq!(h.shrink(&s2, 1).as_ref().map(ranges), Some(ranges(&s1)));
		assert_eq!(h.shrink(&s1, 1).as_ref().map(ranges), Some(ranges(&s0)));
		assert_eq!(h.shrink(&s0, 1), None, "back at the start");
		// Moving the carets empties the stack.
		h.expanded(&s0, &s1, 1);
		assert_eq!(h.shrink(&Selections::caret(3), 1), None);
		assert_eq!(h.shrink(&s1, 1), None);
		// So does an edit.
		h.expanded(&s0, &s1, 1);
		assert_eq!(h.shrink(&s1, 2), None);
		// Expanding the whole document records nothing to shrink to.
		let all = Selections::single(Selection::new(0, CODE.len()));
		h.expanded(&all, &expand(&s, &all), 2);
		assert_eq!(h.shrink(&all, 2), None);
	}

	#[test]
	fn literals_from_runs_take_escapes_and_quotes() {
		let line = r#"x = "a\nb";"#;
		let runs: Vec<Run> = vec![
			(Token::Variable, 0..1),
			(Token::Operator, 2..3),
			(Token::Punctuation, 4..5),
			(Token::String, 5..6),
			(Token::Escape, 6..8),
			(Token::String, 8..9),
			(Token::Punctuation, 9..10),
		];
		assert_eq!(literal_in_runs(&runs, line, 7), Some((4..10, 5..9)));
		assert_eq!(literal_in_runs(&runs, line, 9), Some((4..10, 5..9)), "before the closing quote");
		assert_eq!(literal_in_runs(&runs, line, 1), None);
		// Quotes colored as string.
		let line = r#"x = "ab";"#;
		assert_eq!(literal_in_runs(&[(Token::String, 4..8)], line, 5), Some((4..8, 5..7)));
		let line = r#"x = "";"#;
		assert_eq!(literal_in_runs(&[(Token::String, 4..6)], line, 5), Some((4..6, 5..5)));
	}

	#[test]
	fn quote_scanning_skips_escapes_and_apostrophes() {
		let line = r#"say "a \"b\"" and 'c' don't"#;
		assert_eq!(quoted_on_line(line, 6), Some((4..13, 5..12)));
		assert_eq!(quoted_on_line(line, 19), Some((18..21, 19..20)));
		assert_eq!(quoted_on_line(line, 25), None, "an apostrophe opens nothing");
		assert_eq!(quoted_on_line(line, 15), None);
	}
}
