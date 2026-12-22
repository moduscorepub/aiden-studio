//! Text fields as AccessKit text runs: one run per visual line (split every
//! [`MAX_RUN`] characters), characters as grapheme clusters, geometry from
//! the field's shaped paragraph, and the caret / selection as positions in
//! the runs. Edit contexts ([`crate::input::edit`]) expose the text window
//! their app reports the same way: one run per line of the window, line
//! boxes from the app, run ids offset by the window's first buffer line.

use accesskit::{Node, NodeId as AkId, Role, TextPosition, TextSelection};
use slotmap::Key;
use aiden_math::Mat4;
use aiden_textbuf::segment;

use super::build::ak_rect;
use crate::{
	Document, NodeId, Tag, gfx,
	input::{
		AccessibleText,
		glyphs::{self, LineGeom},
	},
	paint,
};

/// The most characters in one run (word starts are `u8` character indices).
const MAX_RUN: usize = 255;

/// What a secret field ([`Document::is_secret`]) shows for each character.
pub const MASK: char = '•';

/// One text run: a byte range of the field value on one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
	/// First byte.
	pub(crate) start: usize,
	/// End byte (exclusive).
	pub(crate) end:   usize,
	/// Paragraph line (`None` without layout).
	pub(super) line:  Option<usize>,
	/// The next run continues the same line.
	continued:        bool,
}

/// The end of the character (grapheme cluster, or a lone scalar value in a
/// cluster too long for a `u8` length) starting at `at`.
pub fn next_char(s: &str, at: usize) -> usize {
	let next = segment::next_grapheme(s, at);
	if u8::try_from(next - at).is_ok() {
		next
	} else {
		at + s[at..].chars().next().map_or_default(char::len_utf8)
	}
}

/// `text` as a secret field shows it, one [`MASK`] per character
/// ([`next_char`]), and the byte offset in `text` of each mask's character
/// followed by `text`'s length: mask byte `i * MASK.len_utf8()` stands for
/// `text` byte `offsets[i]`.
pub fn mask(text: &str) -> (String, Vec<usize>) {
	let mut masked = String::new();
	let mut offsets = Vec::new();
	let mut at = 0;
	while at < text.len() {
		masked.push(MASK);
		offsets.push(at);
		at = next_char(text, at);
	}
	offsets.push(text.len());
	(masked, offsets)
}

/// The byte offset of character `index` of `s` (clamped to its end).
fn char_to_byte(s: &str, index: usize) -> usize {
	let mut at = 0;
	for _ in 0..index {
		if at >= s.len() {
			break;
		}
		at = next_char(s, at);
	}
	at
}

/// Splits bytes `start..end` of `s` into runs of at most [`MAX_RUN`]
/// characters (at least one, possibly empty).
fn split(s: &str, start: usize, end: usize, line: Option<usize>, out: &mut Vec<Run>) {
	let mut at = start;
	loop {
		let from = at;
		let mut count = 0;
		while at < end && count < MAX_RUN {
			at = next_char(s, at).min(end);
			count += 1;
		}
		out.push(Run { start: from, end: at, line, continued: at < end });
		if at >= end {
			break;
		}
	}
}

/// The text runs of text field `field` into `out`: one per visual line (a
/// hard line break ends its line's last run), the whole value without
/// layout.
pub fn runs(doc: &Document, field: NodeId, out: &mut Vec<Run>) {
	out.clear();
	let value = doc.node(field).input.field().value.as_str();
	let Some(para) = glyphs::paragraph(doc, field) else {
		split(value, 0, value.len(), None, out);
		return;
	};
	for (line, range) in glyphs::lines(para, value).enumerate() {
		split(value, range.start, range.end, Some(line), out);
	}
}

/// The text runs of the window `text` of an edit context or
/// [`crate::Painted`] content into `out`: one per
/// line (the `\n` ends its line's last run), `line` numbering the window's
/// lines.
pub fn edit_runs(text: &AccessibleText, out: &mut Vec<Run>) {
	out.clear();
	let value = text.text.as_str();
	let mut start = 0;
	for (line, part) in value.split_inclusive('\n').enumerate() {
		split(value, start, start + part.len(), Some(line), out);
		start += part.len();
	}
	if out.is_empty() || value.ends_with('\n') {
		// An empty window, or the empty last line after a final newline.
		let line = out.last().and_then(|r| r.line).map_or_default(|l| l + 1);
		out.push(Run {
			start:     value.len(),
			end:       value.len(),
			line:      Some(line),
			continued: false,
		});
	}
}

/// The run index an edit context's run ids start at: the window's first
/// buffer line (wrapped into the id space), so a line keeps its id while
/// the window scrolls.
pub const fn edit_base(text: &AccessibleText) -> usize {
	text.start_line & ((1 << 30) - 1)
}

/// The AccessKit id of run `index` of field `field`: the field's slot index
/// with the run number above bit 32 (which stays clear, so it never equals
/// an element id).
pub(super) fn run_id(field: NodeId, index: usize) -> AkId {
	let slot = field.data().as_ffi() & 0xffff_ffff;
	AkId(((index as u64 + 1) << 33) | slot)
}

/// The run index of run id `id` of field `field`.
pub fn run_index(field: NodeId, id: AkId) -> Option<usize> {
	let slot = field.data().as_ffi() & 0xffff_ffff;
	if id.0 & 0x1_ffff_ffff != slot {
		return None;
	}
	usize::try_from(id.0 >> 33).ok()?.checked_sub(1)
}

/// The run position of byte `byte` (runs numbered from `base`): in the run
/// containing it, at the end of the last run past the end.
fn position(value: &str, field: NodeId, runs: &[Run], base: usize, byte: usize) -> TextPosition {
	let index = runs
		.iter()
		.position(|r| byte < r.end)
		.unwrap_or(runs.len() - 1);
	let run = runs[index];
	let mut at = run.start;
	let mut character_index = 0;
	while at < run.end {
		let next = next_char(value, at);
		if next > byte {
			break;
		}
		at = next;
		character_index += 1;
	}
	TextPosition { node: run_id(field, base + index), character_index }
}

/// The selection from byte `anchor` to byte `focus` of field `field` (runs
/// numbered from `base`).
pub(super) fn selection(
	value: &str,
	field: NodeId,
	runs: &[Run],
	base: usize,
	(anchor, focus): (usize, usize),
) -> TextSelection {
	TextSelection {
		anchor: position(value, field, runs, base, anchor),
		focus:  position(value, field, runs, base, focus),
	}
}

/// The value byte offset of `pos` in field `field`'s runs (numbered from
/// `base`; `None` for a position in another node).
pub fn byte_of(
	value: &str,
	field: NodeId,
	runs: &[Run],
	base: usize,
	pos: TextPosition,
) -> Option<usize> {
	let run = runs.get(run_index(field, pos.node)?.checked_sub(base)?)?;
	let mut at = run.start;
	for _ in 0..pos.character_index {
		if at >= run.end {
			break;
		}
		at = next_char(value, at).min(run.end);
	}
	Some(at)
}

/// [`super::field_selection`].
pub(super) fn char_selection(
	doc: &Document,
	field: NodeId,
	anchor: usize,
	focus: usize,
) -> Option<TextSelection> {
	if !doc.contains(field) || !doc.node(field).tag().is_some_and(Tag::is_text_field) {
		return None;
	}
	let mut list = Vec::new();
	runs(doc, field, &mut list);
	let value = doc.node(field).input.field().value.as_str();
	let range = (char_to_byte(value, anchor), char_to_byte(value, focus));
	Some(selection(value, field, &list, 0, range))
}

/// Pushes the text run nodes of `node` (an edit context, or an element with
/// [`crate::Painted`] text) showing window `text`
/// (runs `runs` from [`edit_runs`], border box to viewport `m`) to `out` and
/// their ids to `kids`. A run's bounds are its line's reported box (the
/// element's box without one); characters carry lengths and word starts.
pub(super) fn push_edit_runs(
	doc: &Document,
	node: NodeId,
	text: &AccessibleText,
	runs: &[Run],
	m: &Mat4,
	out: &mut Vec<(AkId, Node)>,
	kids: &mut Vec<AkId>,
) {
	let value = text.text.as_str();
	let base = edit_base(text);
	let layout = &doc.node(node).layout;
	let element =
		gfx::Rect::from_origin_size(gfx::Vec2::ZERO, gfx::Size::new(layout.width, layout.height));
	let words = segment::word_starts(value);
	for (index, run) in runs.iter().enumerate() {
		let mut ak = Node::new(Role::TextRun);
		let mut lengths = Vec::new();
		let mut starts = Vec::new();
		let mut at = run.start;
		while at < run.end {
			let next = next_char(value, at).min(run.end);
			lengths.push(u8::try_from(next - at).unwrap_or(u8::MAX));
			if words.binary_search(&at).is_ok() {
				starts.push(u8::try_from(lengths.len() - 1).unwrap_or(u8::MAX));
			}
			at = next;
		}
		let local = run
			.line
			.and_then(|line| text.line_rects.get(line))
			.copied()
			.unwrap_or(element);
		ak.set_bounds(ak_rect(paint::map_rect(m, &local)));
		ak.set_value(&value[run.start..run.end]);
		ak.set_character_lengths(lengths);
		ak.set_word_starts(starts);
		if run.continued {
			ak.set_next_on_line(run_id(node, base + index + 1));
		}
		if index > 0 && runs[index - 1].continued {
			ak.set_previous_on_line(run_id(node, base + index - 1));
		}
		let id = run_id(node, base + index);
		out.push((id, ak));
		kids.push(id);
	}
}

/// Pushes the text run nodes of text field `field` (runs `runs`, border box
/// to viewport `m`) to `out` and their ids to `kids`; `masked` shows every
/// character as a bullet.
pub(super) fn push_runs(
	doc: &Document,
	field: NodeId,
	runs: &[Run],
	m: &Mat4,
	masked: bool,
	out: &mut Vec<(AkId, Node)>,
	kids: &mut Vec<AkId>,
) {
	let n = doc.node(field);
	let value = n.input.field().value.as_str();
	let para = glyphs::paragraph(doc, field);
	let origin = n.layout.inline.as_ref().map_or_default(|i| i.origin);
	let scroll = if n.tag() == Some(Tag::Textarea) {
		n.scroll
	} else {
		crate::input::input_scroll(n.input.scroll_x, para.map_or_default(|p| p.writing_mode))
	};
	let l = &n.layout;
	let insets = l.border + l.padding;
	let size = gfx::Size::new(
		(l.width - insets.horizontal()).max(0.0),
		(l.height - insets.vertical()).max(0.0),
	);
	let content = gfx::Rect::from_origin_size(gfx::Vec2::new(insets.left, insets.top), size);
	let words = segment::word_starts(value);
	let mut geom = LineGeom::default();
	for (index, run) in runs.iter().enumerate() {
		let mut node = Node::new(Role::TextRun);
		let mut lengths = Vec::new();
		let mut starts = Vec::new();
		let mut xs = Vec::new();
		let mut widths = Vec::new();
		let line = para.zip(run.line);
		if let Some((para, line)) = line
			&& geom.line != Some(line)
		{
			let last = runs[index..]
				.iter()
				.take_while(|r| r.line == Some(line))
				.last()
				.map_or(run.end, |r| r.end);
			geom.load(para, line, last);
		}
		let mut at = run.start;
		while at < run.end {
			let next = next_char(value, at).min(run.end);
			let len = if masked { MASK.len_utf8() } else { next - at };
			lengths.push(u8::try_from(len).unwrap_or(u8::MAX));
			if words.binary_search(&at).is_ok() {
				starts.push(u8::try_from(lengths.len() - 1).unwrap_or(u8::MAX));
			}
			if line.is_some() {
				let x = geom.x(value, at);
				let end = if next < geom.last && !value[next..].starts_with('\n') {
					geom.x(value, next)
				} else {
					geom.end
				};
				let vertical = para.is_some_and(|p| p.writing_mode.is_vertical());
				xs.push(if vertical { x.min(end) } else { x });
				widths.push(if value[at..].starts_with('\n') {
					0.0
				} else if vertical {
					(end - x).abs()
				} else {
					(end - x).max(0.0)
				});
			}
			at = next;
		}
		let text = if masked {
			std::iter::repeat_n(MASK, lengths.len()).collect()
		} else {
			value[run.start..run.end].to_owned()
		};
		let local = match (para, run.line) {
			(Some(para), Some(line)) => {
				let mut x0 = xs
					.first()
					.copied()
					.unwrap_or_else(|| geom.x(value, run.start));
				let mut x1 = xs.last().zip(widths.last()).map_or(x0, |(x, w)| x + w);
				if para.writing_mode.is_vertical() {
					for (&x, &width) in xs.iter().zip(&widths) {
						x0 = x0.min(x);
						x1 = x1.max(x + width);
					}
				}
				for x in &mut xs {
					*x -= x0;
				}
				// These positions are offsets from the left edge, even when
				// the field's base direction is right to left.
				node.set_text_direction(if para.writing_mode.is_vertical() {
					accesskit::TextDirection::TopToBottom
				} else {
					accesskit::TextDirection::LeftToRight
				});
				node.set_character_positions(std::mem::take(&mut xs));
				node.set_character_widths(widths);
				let l = &para.lines[line];
				para.physical_rect(gfx::Rect::new(x0, l.y, x1 - x0, l.height)) + origin - scroll
			},
			_ => content,
		};
		node.set_bounds(ak_rect(paint::map_rect(m, &local)));
		node.set_value(text);
		node.set_character_lengths(lengths);
		node.set_word_starts(starts);
		if run.continued {
			node.set_next_on_line(run_id(field, index + 1));
		}
		if index > 0 && runs[index - 1].continued {
			node.set_previous_on_line(run_id(field, index - 1));
		}
		let id = run_id(field, index);
		out.push((id, node));
		kids.push(id);
	}
}
