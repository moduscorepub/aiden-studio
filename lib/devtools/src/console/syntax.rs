//! Console syntax on top of Luau: Chrome's `$`-names (`$0`, `$_`, `$()`,
//! `$$()`, `$temp1`) are not Luau identifiers, so code is rewritten before
//! it compiles: every `$` outside strings and comments becomes [`DOLLAR`]
//! (`$0` → `__S0`, `$$(` → `__S__S(`), and [`restore`] turns names in
//! messages back. Also finds the word Tab completes.

/// What `$` stands for in compiled code.
pub(super) const DOLLAR: &str = "__S";

/// `src` with every `$` in code (not in strings or comments) replaced by
/// [`DOLLAR`].
pub(super) fn rewrite(src: &str) -> String {
	let b = src.as_bytes();
	let mut out = String::with_capacity(src.len() + 16);
	let mut copied = 0;
	// Brace depth inside each open `{…}` of an interpolated string.
	let mut interpolations: Vec<u32> = Vec::new();
	let mut i = 0;
	while i < b.len() {
		match b[i] {
			b'-' if b.get(i + 1) == Some(&b'-') => {
				i = match long_bracket(b, i + 2) {
					Some(level) => skip_long(b, i + 2, level),
					None => b[i..]
						.iter()
						.position(|&c| c == b'\n')
						.map_or(b.len(), |n| i + n),
				};
			},
			b'"' | b'\'' => i = skip_quoted(b, i),
			b'[' if long_bracket(b, i).is_some() => {
				let level = long_bracket(b, i).unwrap_or(0);
				i = skip_long(b, i, level);
			},
			b'`' => i = skip_interpolated(b, i + 1, &mut interpolations),
			b'{' if !interpolations.is_empty() => {
				if let Some(depth) = interpolations.last_mut() {
					*depth += 1;
				}
				i += 1;
			},
			b'}' if !interpolations.is_empty() => {
				let closes = interpolations.last().is_some_and(|d| *d == 0);
				if closes {
					interpolations.pop();
					i = skip_interpolated(b, i + 1, &mut interpolations);
				} else {
					if let Some(depth) = interpolations.last_mut() {
						*depth -= 1;
					}
					i += 1;
				}
			},
			b'$' => {
				out.push_str(&src[copied..i]);
				out.push_str(DOLLAR);
				i += 1;
				copied = i;
			},
			_ => i += 1,
		}
	}
	out.push_str(&src[copied..]);
	out
}

/// `text` (a message, a name) with [`DOLLAR`] spelled `$` again.
pub(super) fn restore(text: &str) -> String {
	text.replace(DOLLAR, "$")
}

/// The level of a long bracket (`[[` 0, `[==[` 2) opening at `at`.
fn long_bracket(b: &[u8], at: usize) -> Option<usize> {
	if b.get(at) != Some(&b'[') {
		return None;
	}
	let level = b[at + 1..].iter().take_while(|&&c| c == b'=').count();
	(b.get(at + 1 + level) == Some(&b'[')).then_some(level)
}

/// Past the long string or comment opening at `at` with `level`.
fn skip_long(b: &[u8], at: usize, level: usize) -> usize {
	let mut i = at + level + 2;
	while i < b.len() {
		if b[i] == b']'
			&& b[i + 1..].iter().take(level).all(|&c| c == b'=')
			&& b.get(i + 1 + level) == Some(&b']')
		{
			return i + level + 2;
		}
		i += 1;
	}
	b.len()
}

/// Past the quoted string opening at `at` (or its line, unterminated).
const fn skip_quoted(b: &[u8], at: usize) -> usize {
	let quote = b[at];
	let mut i = at + 1;
	while i < b.len() {
		match b[i] {
			b'\\' => i += 2,
			b'\n' => return i,
			c if c == quote => return i + 1,
			_ => i += 1,
		}
	}
	b.len()
}

/// Past the text of an interpolated string from `at`: to its closing
/// backtick, or into the code of its next `{` (pushing a depth).
fn skip_interpolated(b: &[u8], at: usize, interpolations: &mut Vec<u32>) -> usize {
	let mut i = at;
	while i < b.len() {
		match b[i] {
			b'\\' => i += 2,
			b'`' => return i + 1,
			b'{' => {
				interpolations.push(0);
				return i + 1;
			},
			_ => i += 1,
		}
	}
	b.len()
}

/// Whether `c` can be part of a console name (`$` counts).
const fn word(c: u8) -> bool {
	c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// What Tab completes at the end of the prompt text before the caret.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Word<'a> {
	/// Where the word starts.
	pub start:   usize,
	/// The word so far (may be empty).
	pub partial: &'a str,
	/// The expression before `.` / `:` and which of them, when the word is
	/// a key or method.
	pub base:    Option<(&'a str, char)>,
}

/// The word before the end of `text`, or `None` inside a string or
/// comment.
pub(super) fn word_at_end(text: &str) -> Option<Word<'_>> {
	if rewrite_ends_in_code(text) {
		let b = text.as_bytes();
		let start = b.len() - b.iter().rev().take_while(|&&c| word(c)).count();
		let partial = &text[start..];
		let base = match start.checked_sub(1).map(|i| b[i]) {
			Some(sep @ (b'.' | b':')) => {
				let end = start - 1;
				let from = base_start(b, end);
				(from < end).then(|| (&text[from..end], char::from(sep)))
			},
			_ => None,
		};
		Some(Word { start, partial, base })
	} else {
		None
	}
}

/// Whether the end of `text` is code (not inside a string or comment).
fn rewrite_ends_in_code(text: &str) -> bool {
	// A marker `$` at the end survives rewriting only in code.
	let marked = format!("{text}$");
	rewrite(&marked).ends_with(DOLLAR)
}

/// Where the expression ending at `end` starts: names, `.`/`:` steps and
/// trailing call or index brackets.
const fn base_start(b: &[u8], end: usize) -> usize {
	let mut i = end;
	while i > 0 {
		let c = b[i - 1];
		if word(c) || c == b'.' {
			i -= 1;
		} else if c == b')' || c == b']' {
			let (open, close) = if c == b')' {
				(b'(', b')')
			} else {
				(b'[', b']')
			};
			let mut depth = 0usize;
			let mut j = i;
			loop {
				if j == 0 {
					return end;
				}
				j -= 1;
				if b[j] == close {
					depth += 1;
				} else if b[j] == open {
					depth -= 1;
					if depth == 0 {
						break;
					}
				}
			}
			i = j;
		} else if c == b':' && i >= 2 && word(b[i - 2]) {
			i -= 1;
		} else {
			break;
		}
	}
	i
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dollar_names_are_rewritten_in_code_only() {
		assert_eq!(rewrite("$0.tag"), "__S0.tag");
		assert_eq!(rewrite(r#"$$("li")[1]"#), r#"__S__S("li")[1]"#);
		assert_eq!(rewrite(r#"$("a"):attr("$x")"#), r#"__S("a"):attr("$x")"#);
		assert_eq!(rewrite("x = '$' -- $0\nreturn $_"), "x = '$' -- $0\nreturn __S_");
		assert_eq!(rewrite("--[[ $0 ]] $temp1"), "--[[ $0 ]] __Stemp1");
		assert_eq!(rewrite("[==[ $ ]==] .. $1"), "[==[ $ ]==] .. __S1");
		assert_eq!(rewrite("`a {$0.tag} $b {({}).x}` .. $2"), "`a {__S0.tag} $b {({}).x}` .. __S2");
		assert_eq!(
			restore("attempt to index nil with 'tag' (__S0)"),
			"attempt to index nil with 'tag' ($0)"
		);
	}

	#[test]
	fn the_word_before_the_caret_and_its_base() {
		let w = word_at_end("print(doc").expect("code");
		assert_eq!((w.start, w.partial, w.base), (6, "doc", None));
		let w = word_at_end("document:qu").expect("code");
		assert_eq!((w.partial, w.base), ("qu", Some(("document", ':'))));
		let w = word_at_end(r##"$("#app"):cl"##).expect("code");
		assert_eq!((w.partial, w.base), ("cl", Some((r##"$("#app")"##, ':'))));
		let w = word_at_end("x = $0.").expect("code");
		assert_eq!((w.partial, w.base), ("", Some(("$0", '.'))));
		let w = word_at_end("$te").expect("code");
		assert_eq!(w.partial, "$te");
		assert!(word_at_end(r#"print("doc"#).is_none(), "inside a string");
		assert!(word_at_end("-- doc").is_none(), "inside a comment");
	}
}
