//! Where the shown lines' highlighting comes from (the document's
//! highlighter or an inline view's own), and what reads it: string and
//! comment lookups and the bracket pair at a lone caret.

use std::{ops::Range, sync::Arc};

use aiden_highlight::{Exact, Grammar, Run, Tracker};

use crate::{
	BRACKET_SCAN, CodeView, Document, HighlightSource, Layout, MARGIN_COLS, PairCache, RangeLines,
	expand, select,
};

impl CodeView {
	/// Highlights an inline view with `grammar` (a fence's info string).
	pub fn set_grammar(&mut self, doc: &Document, grammar: Grammar) {
		if self.highlight.grammar.as_ref() == Some(&grammar) {
			return;
		}
		self.highlight.grammar = Some(grammar);
		self.restart_tracker(doc);
		self.rows.stale = true;
	}

	/// Starts an inline view's own highlighter over its range.
	pub(crate) fn restart_tracker(&mut self, doc: &Document) {
		let Some(grammar) = &self.highlight.grammar else {
			return;
		};
		if self.layout != Layout::Inline {
			return;
		}
		let wake = self.work.waker.clone();
		let lines = Arc::new(RangeLines { text: doc.text.snapshot(), lines: self.text.map.lines() });
		self.highlight.tracker = Some(Tracker::start(grammar.clone(), lines, move || wake.wake()));
	}

	/// Where the shown lines' highlighting comes from and the line its
	/// line 0 is: the document's highlighter (a block view, or an inline
	/// view showing the whole document with no grammar of its own), the
	/// view's own (an inline view with a grammar), or none.
	fn highlight_source(&self, doc: &Document) -> (HighlightSource, usize) {
		match self.layout {
			Layout::Block => (HighlightSource::Document, 0),
			Layout::Inline if self.highlight.grammar.is_some() => {
				(HighlightSource::Own, self.text.map.lines().start)
			},
			Layout::Inline if self.text.map.lines() == (0..doc.text.len_lines()) => {
				(HighlightSource::Document, 0)
			},
			Layout::Inline => (HighlightSource::None, 0),
		}
	}

	/// The spans of document line `line` from the highlighting shown.
	pub(crate) fn spans<'a>(&'a self, doc: &'a Document, line: usize) -> Option<(&'a [Run], Exact)> {
		match self.highlight_source(doc) {
			(HighlightSource::Document, _) => doc.highlighter().and_then(|t| t.spans(line)),
			(HighlightSource::Own, base) => self
				.highlight
				.tracker
				.as_ref()
				.and_then(|t| t.spans(line.checked_sub(base)?)),
			(HighlightSource::None, _) => None,
		}
	}

	/// The highlighter of the text shown and the line its line 0 is.
	pub(crate) fn tracker_mut<'a>(
		&'a mut self,
		doc: &'a mut Document,
	) -> Option<(&'a mut Tracker, usize)> {
		match self.highlight_source(doc) {
			(HighlightSource::Document, base) => doc.highlight().map(|t| (t, base)),
			(HighlightSource::Own, base) => self.highlight.tracker.as_mut().map(|t| (t, base)),
			(HighlightSource::None, _) => None,
		}
	}

	/// Pulls highlighting results; true when shown rows changed.
	pub(crate) fn pull_highlight(&mut self, doc: &mut Document) -> bool {
		if self.work.moving {
			return false;
		}
		let Some((changed, base)) = self
			.tracker_mut(doc)
			.and_then(|(t, base)| Some((t.sync()?, base)))
		else {
			return false;
		};
		let changed = changed.start + base..changed.end + base;
		let pair = self.highlight.pair.get_mut();
		if pair
			.as_ref()
			.is_some_and(|c| c.lines.start < changed.end && changed.start < c.lines.end)
		{
			*pair = None;
		}
		let mut any = false;
		for row in &mut self.rows.frame.borrow_mut().rows {
			if changed.contains(&row.line) {
				row.line = usize::MAX;
				any = true;
			}
		}
		any
	}

	/// Tells the highlighter which lines are shown.
	pub(crate) fn want_highlight(&mut self, doc: &mut Document) {
		let (first, last) = {
			let frame = self.rows.frame.borrow();
			(frame.rows.first().map(|r| r.line), frame.rows.last().map(|r| r.line))
		};
		let (Some(first), Some(last)) = (first, last) else {
			return;
		};
		if first == usize::MAX || last == usize::MAX {
			return;
		}
		// The right edge's cell, plus the columns typing there scrolls in
		// before the next want. A char takes at least a cell (zero-width
		// ones aside, which the tracker's margin covers), so as many chars.
		let cols = self
			.font
			.metrics
			.filter(|_| !self.text.map.wraps())
			.map(|m| {
				let w = f64::from(m.w);
				let text_w = f64::from(self.text.size[0] - self.gutter_cols(doc) as f32 * m.w);
				((self.scroll.x + text_w) / w).ceil().max(0.0) as usize + MARGIN_COLS as usize
			});
		if let Some((t, base)) = self.tracker_mut(doc) {
			t.want(first.saturating_sub(base)..last.saturating_sub(base) + 1, cols);
		}
	}

	/// The bracket pair a lone caret at `at` shows ([`select::caret_pair`]),
	/// scanned once per text version and caret.
	pub(crate) fn caret_pair(&self, doc: &Document, at: usize) -> Option<(usize, usize)> {
		if let Some(c) = &*self.highlight.pair.borrow()
			&& c.version == doc.version
			&& c.at == at
		{
			return c.pair;
		}
		let text = &doc.text;
		let quoted = |at: usize| self.quoted(doc, at);
		let pair = select::caret_pair(text, at, &quoted, BRACKET_SCAN);
		let lines = text.byte_to_line(at.saturating_sub(BRACKET_SCAN))
			..text.byte_to_line((at + BRACKET_SCAN).min(text.len())) + 1;
		*self.highlight.pair.borrow_mut() = Some(PairCache { version: doc.version, at, lines, pair });
		pair
	}

	/// Whether byte `at` sits in a string or comment token; cheap for the
	/// next byte of the same line ([`quote::Quotes`](crate::quote::Quotes)).
	pub(crate) fn quoted(&self, doc: &Document, at: usize) -> bool {
		self
			.highlight
			.quotes
			.get(&doc.text, doc.version, at, |line| self.spans(doc, line).map(|(runs, _)| runs))
	}

	/// The string literal holding caret `at`, with its quotes and its
	/// contents: from the highlighting shown, else by scanning the line's
	/// quotes; within [`BRACKET_SCAN`] bytes of the line's start and of `at`.
	pub(crate) fn string_at(
		&self,
		doc: &Document,
		at: usize,
	) -> Option<(Range<usize>, Range<usize>)> {
		let text = &doc.text;
		let line = text.byte_to_line(at);
		let start = text.line_to_byte(line);
		if at - start > BRACKET_SCAN {
			return None;
		}
		let end = text.line_range(line).end.min(at + BRACKET_SCAN);
		let s = text.text(start..text.floor_char(end));
		let (full, contents) = match self.spans(doc, line) {
			Some((runs, _)) => expand::literal_in_runs(runs, &s, at - start),
			None => expand::quoted_on_line(&s, at - start),
		}?;
		let doc_range = |r: Range<usize>| start + r.start..start + r.end;
		Some((doc_range(full), doc_range(contents)))
	}
}
