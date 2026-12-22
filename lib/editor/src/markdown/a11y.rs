//! The accessibility text window ([`aiden_ui::Document::set_edit_text`]
//! on the editor's root): the text of the blocks on screen as assistive
//! technologies read it, with the selection in it and each line's box.
//!
//! The window holds what the view draws, not the Markdown: one line per
//! textblock (a code block's lines each a line, a hard break starting a
//! new one; a soft line break reads as the space it draws), and an
//! object replacement character (U+FFFC) for each inline atom (images,
//! math) and leaf block (math blocks, dividers). Raw HTML reads as its
//! source, an HTML block's lines each a line. An
//! assistive technology's selection in the window comes back through
//! [`Window::pos_at`]. Find searches the same text over the whole document
//! ([`document_text`]).

use aiden_code::limits;
use aiden_markdown::edit::{Node, NodeType};
use aiden_ui::{AccessibleText, Document, gfx};

use super::MarkdownEditor;

/// How long the selection, the text and the scroll position must hold
/// before the window is published again (ms): a burst of caret moves or a
/// scroll publishes once.
pub const A11Y_MS: f64 = 150.0;

/// What an atom reads as.
const OBJECT: char = '\u{fffc}';

/// A run of window text drawn by one stretch of the document: text (a
/// window byte per position: the document's text is its UTF-8) or an atom
/// (one object character for the whole node).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seg {
	/// Where the stretch starts in the document.
	pos:     usize,
	/// Its size in the document.
	len_pos: usize,
	/// Where its text starts in the window (bytes).
	at:      usize,
	/// Its text's length in the window (bytes).
	len_at:  usize,
	/// An atom: the window's character stands for the whole node.
	atom:    bool,
}

/// A window line: the position it starts at and the block it is in.
#[derive(Clone, Copy, Debug)]
struct Line {
	/// The position before its block (the block's DOM).
	block: usize,
	/// Where the line starts (a caret position on it).
	start: usize,
	/// It is all of its block (else one of several lines, or a part of a
	/// code block cut to the screen).
	whole: bool,
}

/// The window last published: maps between its text and document
/// positions.
#[derive(Debug, Default)]
pub struct Window {
	/// Its runs, in document and window order.
	segs: Vec<Seg>,
}

impl Window {
	/// The window offset of document position `pos`: positions before the
	/// window map to its start, positions after it (or between blocks) to
	/// the end of the line before.
	pub fn at_of(&self, pos: usize) -> usize {
		let i = self.segs.partition_point(|s| s.pos <= pos);
		let Some(s) = i.checked_sub(1).map(|i| self.segs[i]) else {
			return 0;
		};
		if pos > s.pos + s.len_pos {
			s.at + s.len_at
		} else if s.atom {
			if pos == s.pos { s.at } else { s.at + s.len_at }
		} else {
			s.at + (pos - s.pos)
		}
	}

	/// The document position of window offset `at` (a line break: the end
	/// of the line before it); `None` for an empty window.
	pub fn pos_at(&self, at: usize) -> Option<usize> {
		let i = self.segs.partition_point(|s| s.at <= at);
		let Some(s) = i.checked_sub(1).map(|i| self.segs[i]) else {
			return self.segs.first().map(|s| s.pos);
		};
		Some(if at > s.at + s.len_at {
			s.pos + s.len_pos
		} else if s.atom {
			if at == s.at { s.pos } else { s.pos + s.len_pos }
		} else {
			s.pos + (at - s.at)
		})
	}
}

/// Builds the window's text, runs and lines over the blocks overlapping
/// `from..to` (document positions), at most `cap` characters.
struct Builder {
	/// The window's text.
	text:  String,
	/// Its characters so far.
	chars: usize,
	/// Characters it may hold.
	cap:   usize,
	/// Its runs.
	segs:  Vec<Seg>,
	/// Its lines.
	lines: Vec<Line>,
}

impl Builder {
	/// Room for one more character; false (and no more after) once full.
	const fn room(&mut self) -> bool {
		if self.chars >= self.cap {
			return false;
		}
		self.chars += 1;
		true
	}

	/// Starts a line at `start` in the block before `block` (`whole`: the
	/// block's only line so far); false when the window is full.
	fn line(&mut self, block: usize, start: usize, whole: bool) -> bool {
		if !self.lines.is_empty() {
			if !self.room() {
				return false;
			}
			self.text.push('\n');
		}
		if let Some(last) = self.lines.last_mut().filter(|l| !whole && l.block == block) {
			last.whole = false;
		}
		self.lines.push(Line { block, start, whole });
		true
	}

	/// Adds an atom at `pos`, `len_pos` long in the document; false when
	/// the window is full.
	fn atom(&mut self, pos: usize, len_pos: usize) -> bool {
		if !self.room() {
			return false;
		}
		let at = self.text.len();
		self.text.push(OBJECT);
		self
			.segs
			.push(Seg { pos, len_pos, at, len_at: OBJECT.len_utf8(), atom: true });
		true
	}

	/// Adds textblock `node` at `pos` (the position before it); a code
	/// block only its lines from the one at `from` to the one at `to`
	/// (the screen's). False when the window is full.
	fn textblock(&mut self, node: &Node, pos: usize, from: usize, to: usize) -> bool {
		let start = pos + 1;
		let code = node.kind().is_code();
		if code && let Some(t) = node.first_child().and_then(Node::text) {
			// Code is one text node: cut it to the lines on screen.
			let rel = |p: usize| p.saturating_sub(start).min(t.len());
			let lo = t[..rel(from)].rfind('\n').map_or_default(|i| i + 1);
			let hi = t[rel(to).max(lo)..]
				.find('\n')
				.map_or(t.len(), |i| rel(to).max(lo) + i);
			let whole = lo == 0 && hi == t.len();
			return self.line(pos, start + lo, whole) && self.text(&t[lo..hi], start + lo, pos, true);
		}
		if !self.line(pos, start, true) {
			return false;
		}
		if node.child_count() == 0 {
			let at = self.text.len();
			self
				.segs
				.push(Seg { pos: start, len_pos: 0, at, len_at: 0, atom: false });
			return true;
		}
		let mut p = start;
		for i in 0..node.child_count() {
			let child = node.child(i);
			let size = child.node_size();
			if let Some(t) = child.text() {
				if !self.text(t, p, pos, code) {
					return false;
				}
			} else if child.kind() == NodeType::HardBreak {
				if !self.room() {
					return false;
				}
				let at = self.text.len();
				self.text.push('\n');
				self
					.segs
					.push(Seg { pos: p, len_pos: 1, at, len_at: 1, atom: false });
				self.lines.last_mut().expect("the block's line").whole = false;
				self
					.lines
					.push(Line { block: pos, start: p + 1, whole: false });
			} else if !self.atom(p, size) {
				return false;
			}
			p += size;
		}
		true
	}

	/// Adds text `t` starting at `p` in the block before `block`: in code
	/// (`code`) each line break starts a line, elsewhere a soft break
	/// reads as the space it draws. False when the window is full.
	fn text(&mut self, t: &str, p: usize, block: usize, code: bool) -> bool {
		let at = self.text.len();
		let mut len = 0;
		let mut full = false;
		for (k, ch) in t.char_indices() {
			if !self.room() {
				full = true;
				break;
			}
			if ch == '\n' && code {
				// A code line of its own (its break is the line's
				// separator: one byte, as in the document).
				self.text.push('\n');
				self.lines.last_mut().expect("the block's line").whole = false;
				self
					.lines
					.push(Line { block, start: p + k + 1, whole: false });
			} else {
				// A soft line break draws as a space.
				self.text.push(if ch == '\n' { ' ' } else { ch });
			}
			len = k + ch.len_utf8();
		}
		self
			.segs
			.push(Seg { pos: p, len_pos: len, at, len_at: len, atom: false });
		!full
	}
}

/// The builder filled with the blocks of `doc` overlapping `from..to`
/// (document positions), at most `cap` characters.
fn build(doc: &Node, from: usize, to: usize, cap: usize) -> Builder {
	let size = doc.content().size();
	let mut b = Builder { text: String::new(), chars: 0, cap, segs: Vec::new(), lines: Vec::new() };
	let mut full = false;
	// Through the block the bottom position is in (or before).
	doc.nodes_between(from, (to + 1).min(size), &mut |node, pos, _, _| {
		if full {
			return false;
		}
		if node.is_textblock() {
			full = !b.textblock(node, pos, from, to);
			return false;
		}
		if node.is_block() && node.is_leaf() {
			full = !(b.line(pos, pos, true) && b.atom(pos, node.node_size()));
			return false;
		}
		true
	});
	b
}

/// The text all of `doc` draws, as the window would hold it, with its map
/// to document positions: what find searches.
pub fn document_text(doc: &Node) -> (String, Window) {
	let b = build(doc, 0, doc.content().size(), usize::MAX);
	(b.text, Window { segs: b.segs })
}

/// Publishes the window over the blocks on screen to assistive
/// technologies (at most [`limits::A11Y_CHARS`] characters) and keeps it
/// for [`Window::pos_at`].
pub fn publish(ed: &mut MarkdownEditor, ui: &mut Document, text: &aiden_textbuf::Rope) {
	let _span = tracing::trace_span!("md_a11y").entered();
	let root = ed.editor.root();
	let view = ui.rect_now(ed.root).raw();
	let column = ui.rect_now(root).raw();
	let doc = ed.editor.state().doc.clone();
	let size = doc.content().size();
	let x = column.x + 1.0;
	let from = ed
		.editor
		.view()
		.pos_at_coords(ui, x, view.y.max(column.y) + 1.0)
		.map_or_default(|p| p.pos);
	let to = ed
		.editor
		.view()
		.pos_at_coords(ui, x, (view.y + view.h).min(column.y + column.h) - 1.0)
		.map_or(size, |p| p.pos)
		.max(from);
	let b = build(&doc, from, to, limits::A11Y_CHARS);
	let rects = line_rects(ed, ui, &b.lines, column);
	let window = Window { segs: b.segs };
	let (anchor, head) = {
		let sel = ed.editor.state().selection;
		(window.at_of(sel.anchor()), window.at_of(sel.head()))
	};
	let first = window.segs.first().map_or_default(|s| s.pos);
	let start_line = text.byte_to_line(ed.editor.offset_of(first).min(text.len()));
	ui.set_edit_text(root, AccessibleText {
		text: b.text,
		start_line,
		selection: (anchor, head),
		line_rects: rects,
	});
	ed.a11y = window;
}

/// Each line's box in the editor root's border box: a block that is one
/// line is its box; a line of several (code, hard breaks) runs from its
/// caret to the next line's (the last: its caret's line).
fn line_rects(
	ed: &MarkdownEditor,
	ui: &mut Document,
	lines: &[Line],
	column: gfx::Rect,
) -> Vec<gfx::Rect> {
	let mut rects = Vec::with_capacity(lines.len());
	for (i, line) in lines.iter().enumerate() {
		let block = ed
			.editor
			.view()
			.node_dom(line.block)
			.map_or_default(|dom| ui.rect_now(dom).raw());
		let rect = if line.whole {
			block
		} else {
			let caret = ed.editor.coords_at_pos(ui, line.start, 1);
			let top = caret.map_or(block.y, |r| r.y);
			let bottom = lines
				.get(i + 1)
				.filter(|n| n.block == line.block)
				.and_then(|n| ed.editor.coords_at_pos(ui, n.start, 1))
				.map_or_else(|| caret.map_or(block.y + block.h, |r| r.y + r.h), |r| r.y);
			gfx::Rect::new(block.x, top, block.w, (bottom - top).max(0.0))
		};
		rects.push(rect - column.origin());
	}
	rects
}
