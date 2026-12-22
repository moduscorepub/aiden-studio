//! What views draw over plain text: hex color swatches, severity pills and
//! `[[wikilinks]]`.
//!
//! The tree keeps them as the text they are (they have no syntax of their
//! own, so the writer writes them back byte for byte); these are the
//! parser's rules for them, applied to a tree's text, so a view decorates
//! exactly what the reader would.

use std::ops::Range;

use aiden_color::Rgba8;

use crate::{
	Severity,
	edit::model::{MarkType, Node, NodeType},
};

/// A `[[target]]` or `[[target|shown text]]` in text ([`wikilinks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLink {
	/// The whole link, brackets included (byte range in the text).
	pub range:  Range<usize>,
	/// What it links to: the text before any `|`, spaces trimmed.
	pub target: Range<usize>,
}

/// The wikilinks in the text of a text node without a code or link mark:
/// `[[`, text with no `[`, `]` or line break whose target (before any `|`)
/// is not blank, then `]]`. Only views draw them; the tree keeps the text.
pub fn wikilinks(text: &str) -> Vec<WikiLink> {
	let b = text.as_bytes();
	let mut out = Vec::new();
	let mut from = 0;
	while let Some(found) = text[from..].find("[[") {
		let start = from + found;
		let open = start + 2;
		let close = b[open..]
			.iter()
			.position(|&c| matches!(c, b'[' | b']' | b'\n' | b'\r'))
			.map_or(b.len(), |n| open + n);
		if !text[close..].starts_with("]]") {
			from = start + 1;
			continue;
		}
		let inner = &text[open..close];
		let name = inner.split_once('|').map_or(inner, |(name, _)| name);
		let lead = name.len() - name.trim_start().len();
		let target = open + lead..open + name.trim_end().len();
		if !target.is_empty() {
			out.push(WikiLink { range: start..close + 2, target });
		}
		from = close + 2;
	}
	out
}

/// The hex color swatches in the text of a text node without a code mark:
/// each one's byte range in `text` and its color.
///
/// A swatch is `#` and 3
/// (with a hex letter), 6 or 8 hex digits, not glued to a word, `#`, `&` or
/// a UUID (the parser's `Inline::Swatch`, `inline.rs` `swatch`).
pub fn swatches(text: &str) -> Vec<(Range<usize>, Rgba8)> {
	let b = text.as_bytes();
	let mut out = Vec::new();
	for at in memchr::memchr_iter(b'#', b) {
		let glued = text[..at]
			.chars()
			.next_back()
			.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '#' | '&'));
		if glued || uuid_at(b, at + 1) {
			continue;
		}
		let digits = b[at + 1..]
			.iter()
			.take_while(|c| c.is_ascii_hexdigit())
			.count();
		let end = at + 1 + digits;
		let hex = &text[at + 1..end];
		let word_after = b
			.get(end)
			.is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_');
		let needs_letter = digits == 3 && hex.bytes().all(|c| c.is_ascii_digit());
		if word_after || needs_letter {
			continue;
		}
		if let Some(color) = hex_color(hex) {
			out.push((at..end, color));
		}
	}
	out
}

/// The color of inline code whose whole text (trimmed) is `#` and 3, 6 or 8
/// hex digits (the parser's `Inline::Code::swatch`).
pub fn code_swatch(text: &str) -> Option<Rgba8> {
	hex_color(text.trim().strip_prefix('#')?)
}

/// The swatch color of `node` when it is a code-marked text node that is
/// one ([`code_swatch`]).
pub fn code_swatch_of(node: &Node) -> Option<Rgba8> {
	node
		.marks()
		.has(MarkType::Code)
		.then(|| code_swatch(node.text_str()))
		.flatten()
}

/// The severity pill of a body table cell whose whole content is one
/// unmarked text `high`, `medium` or `low` (any ASCII case; the parser's
/// `Cell::Severity`).
pub fn severity(cell: &Node) -> Option<Severity> {
	if cell.kind() != NodeType::TableCell || cell.child_count() != 1 {
		return None;
	}
	let text = cell.child(0);
	if !text.is_text() || !text.marks().is_empty() {
		return None;
	}
	Severity::from_cell(text.text_str())
}

/// A hex color written as 3, 6 or 8 hex digits (no `#`; the 4-digit CSS form
/// is not a swatch).
fn hex_color(hex: &str) -> Option<Rgba8> {
	if hex.len() == 4 || hex.starts_with('#') {
		return None;
	}
	Rgba8::parse_hex(hex)
}

/// Whether `b[at..]` starts a UUID (`8-4-4-4-12` hex digits).
fn uuid_at(b: &[u8], at: usize) -> bool {
	let mut i = at;
	for (k, len) in [8, 4, 4, 4, 12].into_iter().enumerate() {
		if k > 0 {
			if b.get(i) != Some(&b'-') {
				return false;
			}
			i += 1;
		}
		if b
			.get(i..i + len)
			.is_none_or(|run| !run.iter().all(u8::is_ascii_hexdigit))
		{
			return false;
		}
		i += len;
	}
	true
}
