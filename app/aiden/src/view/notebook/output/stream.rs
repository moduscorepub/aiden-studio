//! A stream's text (stdout, stderr) as chunks of lines, so a stream that
//! keeps growing re-renders only its tail and a very long one mounts only
//! the chunks near the viewport.
//!
//! A chunk holds [`CHUNK_LINES`] whole lines; the last one holds what is
//! left, the line still being written included. Text is stable up to its
//! last newline (carriage returns only rewrite the last line), so an update
//! keeps every chunk its new text still starts with and rebuilds the rest.
//! Each chunk parses on its own, starting in the style the one before it
//! ended in. Past [`LAZY_LINES`] lines, chunks away from the viewport are
//! empty boxes of their height until [`StreamView::reveal`] finds them near
//! it, and filled ones far from it are emptied again.

use std::{cell::RefCell, ops::Range, rc::Rc};

use aiden_notebook::ansi::{self, Style};
use aiden_ui::{Document, InlineStyle, NodeId, Tag, css::Property as P, gfx};

use super::text;

/// Lines per chunk.
pub const CHUNK_LINES: usize = 64;

/// Streams longer than this mount only the chunks near the viewport.
pub const LAZY_LINES: usize = 4000;

/// How far past the viewport (in viewport heights) chunks fill.
const FILL_MARGIN: f32 = 1.0;

/// How far past the viewport (in viewport heights) filled chunks empty.
const DROP_MARGIN: f32 = 4.0;

/// One chunk of lines.
struct Chunk {
	/// Its `div.nbo-chunk`.
	node:   NodeId,
	/// Its bytes of the text.
	range:  Range<usize>,
	/// Its lines.
	lines:  usize,
	/// It holds [`CHUNK_LINES`] whole lines (only the last chunk may not,
	/// and only complete chunks are kept across updates).
	whole:  bool,
	/// The style its text ends in (what the next chunk starts in).
	end:    Style,
	/// The style it starts in.
	start:  Style,
	/// Its spans are mounted.
	filled: bool,
}

/// A rendered stream.
pub struct StreamView {
	/// The `div.nbo-text`.
	pub root: NodeId,
	/// The text shown (shared with the output's Copy).
	text:     Rc<RefCell<String>>,
	/// Its chunks, in order.
	chunks:   Vec<Chunk>,
}

impl StreamView {
	/// Mounts an empty stream under `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId) -> Self {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "nbo-text");
		doc.append(parent, root);
		Self { root, text: Rc::default(), chunks: Vec::new() }
	}

	/// The text shown, shared (it changes as the stream grows).
	pub fn text(&self) -> Rc<RefCell<String>> {
		Rc::clone(&self.text)
	}

	/// Shows `new`, keeping the chunks it still starts with.
	pub fn set(&mut self, doc: &mut Document, new: &str) {
		let rc = Rc::clone(&self.text);
		let mut text = rc.borrow_mut();
		if new == *text {
			return;
		}
		let whole = self.chunks.iter().take_while(|c| c.whole).count();
		let keep = kept(&text, new, self.chunks[..whole].iter().map(|c| c.range.end));
		for chunk in self.chunks.drain(keep..) {
			doc.remove(chunk.node);
		}
		new.clone_into(&mut text);
		let text = &*text;
		let from = self.chunks.last().map_or_default(|c| c.range.end);
		let mut style = self.chunks.last().map_or_default(|c| c.end);
		let ranges = split(text, from);
		let total = self.chunks.iter().map(|c| c.lines).sum::<usize>()
			+ ranges.iter().map(|(_, lines)| lines).sum::<usize>();
		let lazy = total > LAZY_LINES;
		let first_new = self.chunks.len();
		let count = first_new + ranges.len();
		for (i, (range, lines)) in ranges.into_iter().enumerate() {
			let index = first_new + i;
			let node = doc.create(Tag::Div);
			doc.add_class(node, "nbo-chunk");
			doc.append(self.root, node);
			// The top of the stream shows first, the tail is where a running
			// cell writes: those fill at once.
			let now = !lazy || index * CHUNK_LINES < LAZY_LINES || index + 2 >= count;
			let whole = lines == CHUNK_LINES && text[range.clone()].ends_with('\n');
			let mut chunk =
				Chunk { node, range, lines, whole, end: style, start: style, filled: false };
			if now {
				fill(doc, text, &mut chunk);
			} else {
				chunk.end = end_style(&text[chunk.range.clone()], style);
				empty(doc, &chunk, None);
			}
			style = chunk.end;
			self.chunks.push(chunk);
		}
	}

	/// Fills the chunks near `view` (the visible part of the page, viewport
	/// px) and empties filled ones far from it; whether anything changed.
	pub fn reveal(&mut self, doc: &mut Document, view: gfx::Rect) -> bool {
		let total: usize = self.chunks.iter().map(|c| c.lines).sum();
		if total <= LAZY_LINES || view.h <= 0.0 {
			return false;
		}
		let near = |r: gfx::Rect, margin: f32| {
			r.y + r.h >= view.y - view.h * margin && r.y <= view.y + view.h * (1.0 + margin)
		};
		let mut changed = false;
		let text = self.text.borrow();
		for chunk in &mut self.chunks {
			let rect = doc.rect(chunk.node).raw();
			if !chunk.filled && near(rect, FILL_MARGIN) {
				fill(doc, &text, chunk);
				changed = true;
			} else if chunk.filled && !near(rect, DROP_MARGIN) {
				empty(doc, chunk, Some(rect.h));
				chunk.filled = false;
				changed = true;
			}
		}
		changed
	}
}

/// Mounts `chunk`'s spans (of the stream's `text`).
fn fill(doc: &mut Document, all: &str, chunk: &mut Chunk) {
	// A chunk's final newline opens no line of its own (as in a browser's
	// pre-wrap): a chunk is a block, and the next one starts below it.
	let shown = &all[chunk.range.clone()];
	let spans = if chunk.start == Style::default() {
		ansi::parse(shown)
	} else {
		ansi::parse(&(text::sgr(&chunk.start) + shown))
	};
	chunk.end = spans.last().map_or(chunk.start, |s| s.style);
	doc.remove_class(chunk.node, "lazy");
	doc.set_style(chunk.node, InlineStyle::new());
	text::set_spans(doc, chunk.node, &spans);
	chunk.filled = true;
}

/// Empties `chunk` to a box of `height` window px (`None`: its lines'
/// height).
fn empty(doc: &mut Document, chunk: &Chunk, height: Option<f32>) {
	text::set_spans(doc, chunk.node, &[]);
	doc.add_class(chunk.node, "lazy");
	let style = match height {
		// Window px into the chunk's style: over its zoom (the notebook's
		// text size, notebook-output.css).
		Some(h) => InlineStyle::new().with(P::Height, doc.zoom_of(chunk.node).local(h)),
		None => InlineStyle::new().with_var("--n", chunk.lines),
	};
	doc.set_style(chunk.node, style);
}

/// The style `text` ends in, starting in `start`.
fn end_style(text: &str, start: Style) -> Style {
	let parsed = if start == Style::default() {
		ansi::parse(text)
	} else {
		ansi::parse(&(text::sgr(&start) + text))
	};
	parsed.last().map_or(start, |s| s.style)
}

/// How many chunks (ending at `ends`) `new` keeps from `old`: those whose
/// bytes it still starts with.
fn kept(
	old: &str,
	new: &str,
	ends: impl DoubleEndedIterator<Item = usize> + ExactSizeIterator,
) -> usize {
	let count = ends.len();
	// Most updates only append: check the last chunk first, then walk back.
	for (back, end) in ends.rev().enumerate() {
		if new.len() >= end && new.as_bytes()[..end] == old.as_bytes()[..end] {
			return count - back;
		}
	}
	0
}

/// `text[from..]` cut into chunks of [`CHUNK_LINES`] lines (the last one
/// takes what is left): each chunk's range and line count.
fn split(text: &str, from: usize) -> Vec<(Range<usize>, usize)> {
	let mut out = Vec::new();
	let mut start = from;
	let mut lines = 0;
	for line in xutf::lines_str(&text[from..], xutf::LineEnds::Lf) {
		if !line.end().is_empty() {
			lines += 1;
			if lines == CHUNK_LINES {
				let end = from + line.at() + line.with_end().len();
				out.push((start..end, lines));
				start = end;
				lines = 0;
			}
		}
	}
	if start < text.len() {
		let rest = &text[start..];
		let lines = xutf::lines_str(rest, xutf::LineEnds::Lf).count();
		out.push((start..text.len(), lines));
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn split_cuts_whole_lines() {
		let text = "x\n".repeat(CHUNK_LINES * 2 + 3);
		let chunks = split(&text, 0);
		assert_eq!(chunks.len(), 3);
		assert_eq!(chunks[0].1, CHUNK_LINES);
		assert_eq!(chunks[2].1, 3);
		assert_eq!(chunks[2].0.end, text.len());
		assert!(text[chunks[0].0.clone()].ends_with('\n'));
		assert_eq!(split("a\nb", 0), [(0..3, 2)]);
		assert_eq!(split("\r\nx\ry\n", 0), [(0..6, 2)]);
		assert!(split("", 0).is_empty());
	}

	#[test]
	fn kept_chunks_are_a_prefix_of_the_new_text() {
		let old = "aaa\nbbb\ncc";
		// Whole chunks ending after "aaa\n" (4) and "bbb\n" (8).
		assert_eq!(kept(old, "aaa\nbbb\ncccc", [4, 8].into_iter()), 2);
		assert_eq!(kept(old, "aaa\nBBB\ncc", [4, 8].into_iter()), 1);
		assert_eq!(kept(old, "x", [4, 8].into_iter()), 0);
		assert_eq!(kept(old, "aaa\nbbb\ncc", [].into_iter()), 0);
	}
}
