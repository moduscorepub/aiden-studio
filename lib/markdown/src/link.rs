//! Link syntax shared by the block machine (reference definitions) and the
//! inline machine (inline and reference links): labels, destinations,
//! titles, backslash-escape and entity decoding, and the definition map.

use std::{borrow::Cow, collections::HashMap, ops::Range};

use crate::{Definitions, content::Content, entity};

/// A link target: destination and optional title, decoded.
#[derive(Clone, Debug)]
pub struct Target<'a> {
	/// Destination.
	pub href:  Cow<'a, str>,
	/// Title.
	pub title: Option<Cow<'a, str>>,
}

/// Link reference definitions by normalized label; the first definition of
/// a label wins. A chunk parse also sees the whole document's
/// [`Definitions`], which win over the chunk's own (they hold every
/// definition in document order, the chunk's included).
#[derive(Debug, Default)]
pub struct Refs<'a, 'd> {
	/// Definitions found in the parsed source.
	local:  HashMap<String, Target<'a>>,
	/// The whole document's definitions, for a chunk parse.
	global: Option<&'d Definitions>,
}

impl<'a, 'd> Refs<'a, 'd> {
	/// Definitions backed by the document's `global` ones (none when empty).
	pub fn new(global: &'d Definitions) -> Self {
		Self { local: HashMap::new(), global: (!global.is_empty()).then_some(global) }
	}

	/// Records a definition unless its label is already defined.
	pub fn define(&mut self, label: String, target: Target<'a>) {
		self.local.entry(label).or_insert(target);
	}

	/// The definition for a raw label, if any.
	pub fn get(&self, label: &str) -> Option<Target<'a>> {
		if self.local.is_empty() && self.global.is_none() {
			return None;
		}
		let key = normalize(label);
		if let Some((href, title)) = self.global.and_then(|g| g.get(&key)) {
			return Some(Target {
				href:  Cow::Owned(href.to_owned()),
				title: title.map(|t| Cow::Owned(t.to_owned())),
			});
		}
		self.local.get(&key).cloned()
	}

	/// The definitions found in the parsed source, owned.
	pub fn into_local(self) -> impl Iterator<Item = (String, Target<'a>)> {
		self.local.into_iter()
	}
}

/// Normalizes a label for matching: case-folded (lowercase of uppercase of
/// lowercase, which folds `ẞ` / `ß` to `ss` and final `ς` to `σ`), inner
/// whitespace runs collapsed to one space, outer whitespace dropped.
pub fn normalize(label: &str) -> String {
	let mut out = String::with_capacity(label.len());
	for word in label.split_whitespace() {
		if !out.is_empty() {
			out.push(' ');
		}
		out.extend(
			word
				.chars()
				.flat_map(char::to_lowercase)
				.flat_map(char::to_uppercase)
				.flat_map(char::to_lowercase),
		);
	}
	out
}

/// The link label `[…]` at `s[at..]`: the range inside the brackets and the
/// offset past `]`. At most 999 characters, no unescaped brackets, not blank.
pub fn label(s: &str, at: usize) -> Option<(Range<usize>, usize)> {
	let b = s.as_bytes();
	if b.get(at) != Some(&b'[') {
		return None;
	}
	let mut i = at + 1;
	while i < b.len() {
		match b[i] {
			b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
			b'[' => return None,
			b']' => {
				let inner = at + 1..i;
				let text = &s[inner.clone()];
				return (text.chars().count() <= 999 && !text.trim().is_empty())
					.then_some((inner, i + 1));
			},
			_ => i += 1,
		}
	}
	None
}

/// The link destination at `s[at..]`: the range to decode and the offset
/// past it. `<…>` may be empty but holds no line ending or unescaped `<` /
/// `>`; a bare destination is non-empty, has no whitespace or control
/// characters, and balanced unescaped parentheses nested at most 32 deep.
pub fn destination(s: &str, at: usize) -> Option<(Range<usize>, usize)> {
	let b = s.as_bytes();
	if b.get(at) == Some(&b'<') {
		let mut i = at + 1;
		while i < b.len() {
			match b[i] {
				b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
				b'>' => return Some((at + 1..i, i + 1)),
				b'<' | b'\n' => return None,
				_ => i += 1,
			}
		}
		return None;
	}
	let mut depth = 0usize;
	let mut i = at;
	while i < b.len() {
		match b[i] {
			b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
			b'(' if depth == 32 => return None,
			b'(' => {
				depth += 1;
				i += 1;
			},
			b')' if depth == 0 => break,
			b')' => {
				depth -= 1;
				i += 1;
			},
			c if c <= b' ' || c == 0x7f => break,
			_ => i += 1,
		}
	}
	(i > at && depth == 0).then_some((at..i, i))
}

/// The link title at `s[at..]` (`"…"`, `'…'` or `(…)`): the range to decode
/// and the offset past it.
pub fn title(s: &str, at: usize) -> Option<(Range<usize>, usize)> {
	let b = s.as_bytes();
	let close = match b.get(at) {
		Some(b'"') => b'"',
		Some(b'\'') => b'\'',
		Some(b'(') => b')',
		_ => return None,
	};
	let mut i = at + 1;
	while i < b.len() {
		match b[i] {
			b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
			c if c == close => return Some((at + 1..i, i + 1)),
			b'(' if close == b')' => return None,
			_ => i += 1,
		}
	}
	None
}

/// Offset past spaces and tabs and at most one line ending from `at`, and
/// whether any whitespace was skipped.
pub fn skip_space(s: &str, at: usize) -> (usize, bool) {
	let b = s.as_bytes();
	let mut i = at;
	let mut newline = false;
	while let Some(&c) = b.get(i) {
		match c {
			b' ' | b'\t' => i += 1,
			b'\n' if !newline => {
				newline = true;
				i += 1;
			},
			_ => break,
		}
	}
	(i, i > at)
}

/// `range` of `content` with backslash escapes and character references
/// decoded; borrowed when there is nothing to decode.
pub fn unescape<'a>(content: &Content<'a>, range: Range<usize>) -> Cow<'a, str> {
	let s = &content.as_str()[range.clone()];
	if !s.contains(['\\', '&']) {
		return content.cow(range);
	}
	let b = s.as_bytes();
	let mut out = String::with_capacity(s.len());
	let mut i = 0;
	let mut plain = 0;
	while i < b.len() {
		match b[i] {
			b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
				out.push_str(&s[plain..i]);
				plain = i + 1;
				i += 2;
			},
			b'&' if let Some((text, len)) = entity::decode(&s[i..]) => {
				out.push_str(&s[plain..i]);
				out.push_str(&text);
				i += len;
				plain = i;
			},
			_ => i += 1,
		}
	}
	out.push_str(&s[plain..]);
	if out.len() == s.len() {
		return content.cow(range);
	}
	Cow::Owned(out)
}

/// A link reference definition at offset `at` of `content`: its normalized
/// label, target, and the offset past it (through its line ending).
pub fn definition<'a>(content: &Content<'a>, at: usize) -> Option<(String, Target<'a>, usize)> {
	let s = content.as_str();
	let b = s.as_bytes();
	let indent = b[at..].iter().take_while(|&&c| c == b' ').count();
	if indent > 3 {
		return None;
	}
	let (label_range, after) = label(s, at + indent)?;
	if b.get(after) != Some(&b':') {
		return None;
	}
	let (at, _) = skip_space(s, after + 1);
	let (dest, after_dest) = destination(s, at)?;
	let key = normalize(&s[label_range]);
	let href = unescape(content, dest);
	let (title_at, spaced) = skip_space(s, after_dest);
	if spaced
		&& let Some((title_range, after_title)) = title(s, title_at)
		&& let Some(end) = line_end(s, after_title)
	{
		let title = Some(unescape(content, title_range));
		return Some((key, Target { href, title }, end));
	}
	let end = line_end(s, after_dest)?;
	Some((key, Target { href, title: None }, end))
}

/// Offset past the spaces and tabs at `at` and the line ending after them;
/// `None` when something else follows.
fn line_end(s: &str, at: usize) -> Option<usize> {
	let b = s.as_bytes();
	let i = at
		+ b[at..]
			.iter()
			.take_while(|&&c| c == b' ' || c == b'\t')
			.count();
	match b.get(i) {
		None => Some(i),
		Some(b'\n') => Some(i + 1),
		Some(_) => None,
	}
}
