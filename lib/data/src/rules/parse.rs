//! Reading ignore and attributes files line by line.

use super::{Attr, Flavor, Macro, Rule, Rules, Section, State};

/// A line: its content (line break excluded) and where the next starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
	/// Its first byte.
	pub start: usize,
	/// The end of its content, before `\r\n` or `\n`.
	pub end:   usize,
	/// The first byte of the next line (the text's length at the last).
	pub next:  usize,
}

/// The line starting at `start`.
pub(super) fn line_at(text: &str, start: usize) -> Line {
	let bytes = text.as_bytes();
	match bytes[start..].iter().position(|&b| b == b'\n') {
		Some(i) => {
			let nl = start + i;
			let end = if nl > start && bytes[nl - 1] == b'\r' {
				nl - 1
			} else {
				nl
			};
			Line { start, end, next: nl + 1 }
		},
		None => Line { start, end: text.len(), next: text.len() },
	}
}

/// The start of the line holding byte `pos`.
pub(super) fn line_start(text: &str, pos: usize) -> usize {
	text.as_bytes()[..pos]
		.iter()
		.rposition(|&b| b == b'\n')
		.map_or(0, |i| i + 1)
}

/// What a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
	/// Empty or only spaces and tabs.
	Blank,
	/// `# …`.
	Comment,
	/// `[attr]name …` (attributes files).
	Macro,
	/// A pattern.
	Rule,
}

/// What line `content` is in a `flavor` file.
pub(super) fn kind(content: &str, flavor: Flavor) -> Kind {
	let lead = match flavor {
		Flavor::Ignore => content,
		Flavor::Attributes => content.trim_start_matches([' ', '\t']),
	};
	if content.bytes().all(|b| matches!(b, b' ' | b'\t')) {
		Kind::Blank
	} else if lead.starts_with('#') {
		Kind::Comment
	} else if flavor == Flavor::Attributes && lead.starts_with("[attr]") {
		Kind::Macro
	} else {
		Kind::Rule
	}
}

/// The kind of the line starting at `start`.
pub(super) fn kind_at(text: &str, start: usize, flavor: Flavor) -> Kind {
	let line = line_at(text, start);
	kind(&text[line.start..line.end], flavor)
}

/// Reads `text` as a `flavor` rules file.
pub(super) fn parse(text: &str, flavor: Flavor) -> Rules {
	let mut out = Rules { flavor, rules: Vec::new(), sections: Vec::new(), macros: Vec::new() };
	let mut after_blank = true;
	let mut title: Option<Section> = None;
	let mut section = None;
	let mut pos = 0;
	let mut number = 0;
	while pos < text.len() {
		let line = line_at(text, pos);
		pos = line.next;
		number += 1;
		let content = &text[line.start..line.end];
		match kind(content, flavor) {
			Kind::Blank => {
				after_blank = true;
				title = None;
				section = None;
				continue;
			},
			Kind::Comment => {
				if after_blank {
					title = Some(Section { title: comment_text(content), span: line.start..line.end });
				}
			},
			Kind::Macro => {
				title = None;
				out.macros.push(macro_line(content, line.start));
			},
			Kind::Rule => {
				if let Some(t) = title.take() {
					out.sections.push(t);
					section = Some(out.sections.len() - 1);
				}
				let mut rule = match flavor {
					Flavor::Ignore => ignore_rule(content, line.start),
					Flavor::Attributes => attr_rule(content, line.start),
				};
				rule.line = number;
				rule.section = section;
				out.rules.push(rule);
			},
		}
		after_blank = false;
	}
	out
}

/// A comment line's text: marker, one space after it and trailing blanks
/// dropped.
pub(super) fn comment_text(content: &str) -> String {
	let body = content
		.trim_start_matches([' ', '\t'])
		.strip_prefix('#')
		.unwrap_or(content);
	body
		.strip_prefix(' ')
		.unwrap_or(body)
		.trim_end_matches([' ', '\t'])
		.to_owned()
}

/// Where a gitignore line's pattern ends: trailing spaces dropped unless
/// escaped (git's `trim_trailing_spaces`).
pub(super) fn trim_trailing_spaces(b: &[u8]) -> usize {
	let mut last_space = None;
	let mut i = 0;
	while i < b.len() {
		match b[i] {
			b' ' => {
				last_space.get_or_insert(i);
			},
			b'\\' => {
				i += 1;
				if i >= b.len() {
					return b.len();
				}
				last_space = None;
			},
			_ => last_space = None,
		}
		i += 1;
	}
	last_space.unwrap_or(b.len())
}

/// A rule of an ignore file: `content` is its line, at `base`.
fn ignore_rule(content: &str, base: usize) -> Rule {
	let end = trim_trailing_spaces(content.as_bytes());
	let negated = content.starts_with('!');
	let mut body = &content[usize::from(negated)..end];
	let dir_only = body.len() > 1 && body.ends_with('/') && !body.ends_with("\\/");
	if dir_only {
		body = &body[..body.len() - 1];
	}
	Rule {
		line: 0,
		span: base..base + content.len(),
		pattern: unescape_ignore(body),
		pattern_span: base..base + end,
		negated,
		dir_only,
		anchored: body.contains('/'),
		attrs: Vec::new(),
		section: None,
	}
}

/// An ignore pattern's text: a leading `\#` or `\!` and every `\ ` lose
/// their backslash; glob escapes (`\*`, `\[`) stay.
fn unescape_ignore(body: &str) -> String {
	let mut out = String::with_capacity(body.len());
	let mut chars = body.char_indices().peekable();
	while let Some((i, c)) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.peek() {
			Some(&(_, n)) if n == ' ' || (i == 0 && matches!(n, '#' | '!')) => {
				out.push(n);
				chars.next();
			},
			Some(&(_, n)) => {
				out.push('\\');
				out.push(n);
				chars.next();
			},
			None => out.push('\\'),
		}
	}
	out
}

/// Whitespace between an attributes line's fields.
const fn is_ws(b: u8) -> bool {
	matches!(b, b' ' | b'\t' | b'\r')
}

const fn skip_ws(b: &[u8], mut i: usize) -> usize {
	while i < b.len() && is_ws(b[i]) {
		i += 1;
	}
	i
}

const fn token_end(b: &[u8], mut i: usize) -> usize {
	while i < b.len() && !is_ws(b[i]) {
		i += 1;
	}
	i
}

/// A rule of an attributes file: `content` is its line, at `base`.
fn attr_rule(content: &str, base: usize) -> Rule {
	let b = content.as_bytes();
	let start = skip_ws(b, 0);
	let (raw, end) = unquote(content, start).unwrap_or_else(|| {
		let end = token_end(b, start);
		(content[start..end].to_owned(), end)
	});
	let negated = raw.starts_with('!');
	let mut pattern = if negated { raw[1..].to_owned() } else { raw };
	let dir_only = pattern.len() > 1 && pattern.ends_with('/');
	if dir_only {
		pattern.pop();
	}
	Rule {
		line: 0,
		span: base..base + content.len(),
		anchored: pattern.contains('/'),
		pattern,
		pattern_span: base + start..base + end,
		negated,
		dir_only,
		attrs: attrs(content, base, end),
		section: None,
	}
}

/// A C-style quoted pattern starting at `at` (git's `unquote_c_style`):
/// its text and the byte after the closing quote.
pub(super) fn unquote(content: &str, at: usize) -> Option<(String, usize)> {
	let b = content.as_bytes();
	if b.get(at) != Some(&b'"') {
		return None;
	}
	let mut out = Vec::new();
	let mut i = at + 1;
	while i < b.len() {
		match b[i] {
			b'"' => return Some((String::from_utf8_lossy(&out).into_owned(), i + 1)),
			b'\\' => {
				let e = *b.get(i + 1)?;
				i += 2;
				out.push(match e {
					b'a' => 7,
					b'b' => 8,
					b'f' => 12,
					b'n' => b'\n',
					b'r' => b'\r',
					b't' => b'\t',
					b'v' => 11,
					b'\\' | b'"' => e,
					b'0'..=b'3' => {
						let d = b.get(i..i + 2)?;
						if !d.iter().all(|c| (b'0'..=b'7').contains(c)) {
							return None;
						}
						i += 2;
						(e - b'0') << 6 | (d[0] - b'0') << 3 | (d[1] - b'0')
					},
					_ => return None,
				});
			},
			c => {
				out.push(c);
				i += 1;
			},
		}
	}
	None
}

/// The attribute assignments of `content` from byte `from` on.
fn attrs(content: &str, base: usize, from: usize) -> Vec<Attr> {
	let b = content.as_bytes();
	let mut out = Vec::new();
	let mut i = skip_ws(b, from);
	while i < b.len() {
		let end = token_end(b, i);
		let token = &content[i..end];
		let (name, state) = if let Some(name) = token.strip_prefix('-') {
			(name, State::Unset)
		} else if let Some(name) = token.strip_prefix('!') {
			(name, State::Unspecified)
		} else if let Some((name, value)) = token.split_once('=') {
			(name, State::Value(value.to_owned()))
		} else {
			(token, State::Set)
		};
		out.push(Attr { name: name.to_owned(), state, span: base + i..base + end });
		i = skip_ws(b, end);
	}
	out
}

/// A `[attr]name …` line at `base`.
fn macro_line(content: &str, base: usize) -> Macro {
	let b = content.as_bytes();
	let start = skip_ws(b, 0) + "[attr]".len();
	let end = token_end(b, start);
	Macro {
		name:  content[start..end].to_owned(),
		attrs: attrs(content, base, end),
		span:  base..base + content.len(),
	}
}
