//! Text runs (`\text`, `\textbf`, operator names, unknown commands): the
//! font's upright Latin for regular text, the Unicode mathematical
//! alphanumerics for bold, italic, sans-serif and monospace. Accented
//! letters the font has no precomposed glyph for are built as math accents
//! over their base letter.

use std::borrow::Cow;

use aiden_color::Rgba8;
use xutf::{ToUnicodeNormalized, canonical_combining_class, is_nfc};

use super::{
	Ctx, St,
	boxes::MathBox,
	node::{self, MISSING_ADVANCE},
};
use crate::{
	ast::{Node, TextFont},
	font::font,
};

/// Typesets `text` in `text_font` at the size of `st`.
pub(super) fn run(text: &str, text_font: TextFont, st: St, color: Option<Rgba8>) -> MathBox {
	let font = font();
	let scale = st.scale();
	let mut out = MathBox::default();
	let text = if is_nfc(text) {
		Cow::Borrowed(text)
	} else {
		Cow::Owned(text.to_nfc())
	};
	let mut chars = text.chars().peekable();
	while let Some(ch) = chars.next() {
		// Marks composition left over: Unicode has no such letter.
		let mut marks = Vec::new();
		while let Some(mark) = chars.next_if(|&next| canonical_combining_class(next as u32) != 0) {
			marks.push(mark);
		}
		let glyph = font.glyph(styled(ch, text_font)).or_else(|| font.glyph(ch));
		if let Some(glyph) = glyph
			&& marks.is_empty()
		{
			out.append(MathBox::glyph(font.at_level(glyph, st.level()), scale, color));
		} else if let Some(accented) = accented(ch, &marks, text_font) {
			out.append(node::layout(&accented, st, Ctx { color, middle: None }).bx);
		} else if ch.is_whitespace() {
			out.width += font
				.glyph(' ')
				.map_or(MISSING_ADVANCE, |space| font.advance(space))
				* scale;
		} else {
			out.append(MathBox::fallback(ch, scale, color));
		}
	}
	out
}

/// `ch` (decomposed) with `marks` as its base letter under one accent node
/// per combining mark; `None` when there is no mark.
fn accented(ch: char, marks: &[char], text_font: TextFont) -> Option<Node<'static>> {
	let decomposed = ch.encode_utf8(&mut [0; char::MAX_LEN_UTF8]).to_nfd();
	let mut parts = decomposed.chars().chain(marks.iter().copied());
	let base = parts.next()?;
	let mut node = Node::Text { text: Cow::Owned(base.to_string()), font: text_font };
	let mut marked = false;
	for mark in parts {
		// Classes 202 (attached below) through 220 (below) go under.
		let under = (202..=220).contains(&canonical_combining_class(mark as u32));
		node = Node::Accent { accent: mark, body: vec![node], stretchy: false, under };
		marked = true;
	}
	marked.then_some(node)
}

/// `ch` in the mathematical alphanumeric block of `text_font`; unchanged
/// when the block has no such character.
fn styled(ch: char, text_font: TextFont) -> char {
	// (capital A, small a, digit zero) of each alphabet; 0 = none.
	let (upper, lower, digit) = match text_font {
		TextFont::Regular => return ch,
		TextFont::Bold => (0x1d400, 0x1d41a, 0x1d7ce),
		TextFont::Italic => (0x1d434, 0x1d44e, 0),
		TextFont::Sans => (0x1d5a0, 0x1d5ba, 0x1d7e2),
		TextFont::Mono => (0x1d670, 0x1d68a, 0x1d7f6),
	};
	// The italic h lives in the Letterlike Symbols block.
	if text_font == TextFont::Italic && ch == 'h' {
		return 'ℎ';
	}
	let code = match ch {
		'A'..='Z' => upper + (ch as u32 - 'A' as u32),
		'a'..='z' => lower + (ch as u32 - 'a' as u32),
		'0'..='9' if digit != 0 => digit + (ch as u32 - '0' as u32),
		_ => return ch,
	};
	char::from_u32(code).unwrap_or(ch)
}
