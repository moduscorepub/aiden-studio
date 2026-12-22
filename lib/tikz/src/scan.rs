//! Reading TikZ source text: comments, balanced groups, top-level splits and
//! macro substitution. Everything works on byte offsets into `&str`; group
//! delimiters are ASCII, so every offset found is a char boundary.

use std::borrow::Cow;

use crate::{Error, syntax};

/// `src` without its `%` comments (to the end of the line; an escaped `\%`
/// stays).
pub(crate) fn strip_comments(src: &str) -> Cow<'_, str> {
	if !src.contains('%') {
		return Cow::Borrowed(src);
	}
	let mut out = String::with_capacity(src.len());
	for line in src.split_inclusive('\n') {
		let b = line.as_bytes();
		let mut at = 0;
		let mut cut = None;
		while at < b.len() {
			match b[at] {
				b'\\' => at += 2,
				b'%' => {
					cut = Some(at);
					break;
				},
				_ => at += 1,
			}
		}
		match cut {
			Some(cut) => {
				out.push_str(&line[..cut]);
				// A comment eats the line end too, as TeX's does.
			},
			None => out.push_str(line),
		}
	}
	Cow::Owned(out)
}

/// Nesting of `{}`, `[]` and `()` while scanning, escapes skipped.
#[derive(Default)]
struct Depth {
	brace: usize,
	other: usize,
}

impl Depth {
	/// Updates the depth for byte `b`; whether it is at depth zero after.
	const fn step(&mut self, b: u8) {
		match b {
			b'{' => self.brace += 1,
			b'}' => self.brace = self.brace.saturating_sub(1),
			b'[' | b'(' if self.brace == 0 => self.other += 1,
			b']' | b')' if self.brace == 0 => self.other = self.other.saturating_sub(1),
			_ => {},
		}
	}

	const fn top(&self) -> bool {
		self.brace == 0 && self.other == 0
	}
}

/// The offsets of byte `sep` in `s` outside braces, brackets and
/// parentheses (escapes skipped).
fn top_offsets(s: &str, sep: u8) -> impl Iterator<Item = usize> + '_ {
	let b = s.as_bytes();
	let mut depth = Depth::default();
	let mut at = 0;
	std::iter::from_fn(move || {
		while at < b.len() {
			let i = at;
			if b[i] == b'\\' {
				at += 2;
				continue;
			}
			at += 1;
			if b[i] == sep && depth.top() {
				return Some(i);
			}
			depth.step(b[i]);
		}
		None
	})
}

/// Splits `s` at `sep` outside braces, brackets and parentheses; pieces
/// are trimmed and empty ones dropped.
pub(crate) fn split_top(s: &str, sep: u8) -> Vec<&str> {
	let mut out = Vec::new();
	let mut start = 0;
	for at in top_offsets(s, sep).chain(std::iter::once(s.len())) {
		let piece = s[start..at].trim();
		if !piece.is_empty() {
			out.push(piece);
		}
		start = at + 1;
	}
	out
}

/// The first offset of `pat` in `s` outside braces, brackets and
/// parentheses.
pub(crate) fn find_top(s: &str, pat: &str) -> Option<usize> {
	let first = *pat.as_bytes().first()?;
	top_offsets(s, first).find(|&at| s[at..].starts_with(pat))
}

/// `s` trimmed, without one pair of braces around the whole of it.
pub(crate) fn unbrace(s: &str) -> &str {
	let s = s.trim();
	if let Some(inner) = s.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
		// `{a}{b}` is two groups, not one.
		let mut cur = Cursor::new(s);
		if cur.group(b'{', b'}').is_ok() && cur.at_end() {
			return inner.trim();
		}
	}
	s
}

/// Replaces control sequence `\name` in `text` by `value`; a control word
/// eats one space after it, as TeX's tokenizer does.
pub(crate) fn substitute<'t>(text: &'t str, name: &str, value: &str) -> Cow<'t, str> {
	let word = name.bytes().all(|b| b.is_ascii_alphabetic());
	let mut out = String::new();
	let mut copied = 0;
	let b = text.as_bytes();
	let mut at = 0;
	while let Some(found) = text[at..].find('\\') {
		let start = at + found;
		let after = start + 1 + name.len();
		let matches = text[start + 1..].starts_with(name)
			&& !(word && b.get(after).is_some_and(u8::is_ascii_alphabetic));
		if !matches {
			// Skip the escaped character, or the whole control word.
			at = start + 1;
			while at < b.len() && b[at].is_ascii_alphabetic() {
				at += 1;
			}
			at = at.max(start + 2).min(b.len());
			continue;
		}
		out.push_str(&text[copied..start]);
		out.push_str(value);
		at = after;
		if word && b.get(at) == Some(&b' ') {
			at += 1;
		}
		copied = at;
	}
	if copied == 0 {
		return Cow::Borrowed(text);
	}
	out.push_str(&text[copied..]);
	Cow::Owned(out)
}

/// A cursor over source text.
#[derive(Clone)]
pub(crate) struct Cursor<'a> {
	/// The text.
	pub src: &'a str,
	/// The byte offset read up to.
	pub pos: usize,
}

impl<'a> Cursor<'a> {
	/// A cursor at the start of `src`.
	pub const fn new(src: &'a str) -> Self {
		Self { src, pos: 0 }
	}

	/// The text not read yet.
	pub fn rest(&self) -> &'a str {
		&self.src[self.pos..]
	}

	/// Skips whitespace.
	pub fn skip_ws(&mut self) {
		let rest = self.rest();
		self.pos += rest.len() - rest.trim_ascii_start().len();
	}

	/// Whether only whitespace is left.
	pub fn at_end(&mut self) -> bool {
		self.skip_ws();
		self.pos >= self.src.len()
	}

	/// The next byte after whitespace, without consuming it.
	pub fn peek(&mut self) -> Option<u8> {
		self.skip_ws();
		self.src.as_bytes().get(self.pos).copied()
	}

	/// Consumes `lit` after whitespace when it is next.
	pub fn eat(&mut self, lit: &str) -> bool {
		self.skip_ws();
		let found = self.rest().starts_with(lit);
		if found {
			self.pos += lit.len();
		}
		found
	}

	/// Consumes keyword `word` after whitespace when it is next and not
	/// the start of a longer word.
	pub fn eat_word(&mut self, word: &str) -> bool {
		self.skip_ws();
		let rest = self.rest();
		let found = rest.starts_with(word)
			&& !rest
				.as_bytes()
				.get(word.len())
				.is_some_and(u8::is_ascii_alphabetic);
		if found {
			self.pos += word.len();
		}
		found
	}

	/// The name of the control word next (`\draw` → `draw`), consumed; a
	/// backslash before a non-letter reads as a one-character name.
	pub fn control_word(&mut self) -> Option<&'a str> {
		self.skip_ws();
		let rest = self.rest();
		let name = rest.strip_prefix('\\')?;
		let len = name.bytes().take_while(u8::is_ascii_alphabetic).count();
		let len = if len == 0 {
			name.chars().next().map_or(0, char::len_utf8)
		} else {
			len
		};
		self.pos += 1 + len;
		Some(&name[..len])
	}

	/// Reads the balanced group opened by `open` next (after whitespace)
	/// and returns its inside; braces nest inside any group, and
	/// parentheses inside parentheses.
	///
	/// # Errors
	/// No `open` next, or the group never closes.
	pub fn group(&mut self, open: u8, close: u8) -> Result<&'a str, Error> {
		self.skip_ws();
		let b = self.src.as_bytes();
		if b.get(self.pos) != Some(&open) {
			return Err(syntax("expected a group", self.rest()));
		}
		let start = self.pos + 1;
		let (mut brace, mut own) = (0usize, 0usize);
		let mut at = start;
		while at < b.len() {
			match b[at] {
				b'\\' => {
					at += 2;
					continue;
				},
				b'{' => brace += 1,
				b'}' if brace > 0 => brace -= 1,
				c if c == close && brace == 0 && own == 0 => {
					self.pos = at + 1;
					return Ok(&self.src[start..at]);
				},
				c if c == open && brace == 0 => own += 1,
				c if c == close && brace == 0 => own -= 1,
				_ => {},
			}
			at += 1;
		}
		Err(syntax("unbalanced group", &self.src[start - 1..]))
	}

	/// Reads an optional `[…]` group.
	///
	/// # Errors
	/// The group never closes.
	pub fn options(&mut self) -> Result<Option<&'a str>, Error> {
		if self.peek() == Some(b'[') {
			self.group(b'[', b']').map(Some)
		} else {
			Ok(None)
		}
	}

	/// Reads a `{…}` group, or else one control sequence or character, as
	/// TeX reads a macro argument.
	///
	/// # Errors
	/// Nothing is left, or the group never closes.
	pub fn argument(&mut self) -> Result<&'a str, Error> {
		match self.peek() {
			Some(b'{') => self.group(b'{', b'}'),
			Some(b'\\') => {
				let start = self.pos;
				self.control_word();
				Ok(&self.src[start..self.pos])
			},
			Some(_) => {
				let start = self.pos;
				let len = self.rest().chars().next().map_or(0, char::len_utf8);
				self.pos += len;
				Ok(&self.src[start..self.pos])
			},
			None => Err(syntax("missing argument", self.rest())),
		}
	}

	/// Reads up to the next `;` outside groups and consumes it; the text
	/// before it is returned (the rest of the source when none follows).
	pub fn statement(&mut self) -> &'a str {
		let rest = self.rest();
		if let Some(at) = top_offsets(rest, b';').next() {
			self.pos += at + 1;
			&rest[..at]
		} else {
			self.pos = self.src.len();
			rest
		}
	}
}
