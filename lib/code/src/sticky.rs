//! Sticky Scroll headers and Gutter Runnables support for [`CodeView`].
//!
//! Sticky Scroll pins up to [`MAX_STICKY_LINES`] enclosing scope header lines
//! (from Tree-sitter [`Document::for_each_ast_scope_line`]) at the top of a
//! block code view as the viewport scrolls inside functions, impls, classes,
//! modules, and data sections. Clicking a pinned line jumps to that scope's
//! header.
//!
//! Steady-state scrolling allocates nothing: pinned scope lines are collected
//! on the stack into a [`SmallVec`] and copied into pre-allocated [`StickyRow`]
//! buffers owned by [`paint::Frame`].
//!
//! Gutter Runnables mark runnable tests, suites, benchmarks, and entry points
//! (`▶`) in the leading gutter lane so clicking executes the target directly.

use smallvec::SmallVec;
use aiden_ast::Runnable;

use crate::{CodeView, Document, Layout, Slot, paint};

/// Maximum number of enclosing scope lines pinned at the top of the viewport.
pub const MAX_STICKY_LINES: usize = 5;

/// Maximum bytes copied for a single sticky header line.
pub(crate) const MAX_STICKY_BYTES: usize = 512;

/// One pinned scope header line drawn at the top of the viewport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickyRow {
	/// 0-based document line of the scope header.
	pub line:  usize,
	/// Header line text (capped at [`MAX_STICKY_BYTES`]).
	pub text:  String,
	/// Syntax highlight token spans `(ink, start, end)` in `text`.
	pub spans: SmallVec<[(u8, u32, u32); 16]>,
}

impl StickyRow {
	/// Pre-sized row buffer that refills without allocating on scroll frames.
	pub(crate) fn sized() -> Self {
		Self {
			line:  usize::MAX,
			text:  String::with_capacity(MAX_STICKY_BYTES),
			spans: SmallVec::new(),
		}
	}
}

impl CodeView {
	/// Recomputes the Sticky Scroll pinned header lines and the Gutter Runnable
	/// flags on visible rows for the current scroll position and AST, without
	/// heap allocations during steady scrolling.
	pub(crate) fn sync_ast_chrome(&self, doc: &Document) {
		let mut frame = self.rows.frame.borrow_mut();

		// 1. Gutter runnable markers on visible rows (zero-alloc borrow).
		if self.layout == Layout::Block && self.gutter_cols(doc) > paint::GUTTER_PAD {
			doc.with_ast_runnables(|runnables| {
				for row in &mut frame.rows {
					row.runnable = row.sub == 0
						&& row.ghost.is_none()
						&& row.line != usize::MAX
						&& runnables
							.binary_search_by_key(&row.line, |r| r.line)
							.is_ok();
				}
			});
		} else {
			for row in &mut frame.rows {
				row.runnable = false;
			}
		}

		// 2. Sticky Scroll pinned scope headers.
		if self.layout != Layout::Block || !self.text.sticky_scroll || self.text.glance {
			frame.sticky_len = 0;
			frame.sticky_hover = None;
			return;
		}
		let Some(m) = self.font.metrics else {
			frame.sticky_len = 0;
			return;
		};
		let max_by_height = ((self.text.size[1] * 0.35) / m.h.max(1.0)).floor() as usize;
		let limit = MAX_STICKY_LINES.min(max_by_height);
		if limit == 0 {
			frame.sticky_len = 0;
			frame.sticky_hover = None;
			return;
		}

		// Only show sticky headers once scrolled past line 0 (or partway into
		// line 0).
		let anchor_line = self.scroll.anchor.line;
		if anchor_line == 0 && self.scroll.anchor.sub == 0 && self.scroll.anchor.px <= 0.5 {
			frame.sticky_len = 0;
			frame.sticky_hover = None;
			return;
		}

		// Fixed-point probe on the stack (zero allocations).
		let total_lines = doc.text.len_lines();
		let mut pinned: SmallVec<[usize; MAX_STICKY_LINES]> = SmallVec::new();
		let mut next: SmallVec<[usize; MAX_STICKY_LINES]> = SmallVec::new();
		for _ in 0..=limit {
			next.clear();
			let probe_line = (anchor_line + pinned.len()).min(total_lines.saturating_sub(1));
			doc.for_each_ast_scope_line(probe_line, |start, end| {
				if next.len() < limit && start < probe_line && end >= probe_line {
					next.push(start);
				}
			});
			if next == pinned {
				break;
			}
			pinned.clear();
			pinned.extend_from_slice(&next);
		}

		if pinned.is_empty() {
			frame.sticky_len = 0;
			frame.sticky_hover = None;
			return;
		}

		// Fast path: if the pinned lines and document version are unchanged,
		// keep the existing filled buffers untouched.
		if frame.sticky_len == pinned.len()
			&& frame.sticky_version == doc.version
			&& frame.sticky[..frame.sticky_len]
				.iter()
				.zip(&pinned)
				.all(|(r, &l)| r.line == l)
		{
			return;
		}

		if frame.sticky.len() < MAX_STICKY_LINES {
			frame.sticky.resize_with(MAX_STICKY_LINES, StickyRow::sized);
		}
		let mut count = 0;
		for line in pinned {
			if line >= total_lines || count >= MAX_STICKY_LINES {
				continue;
			}
			let srow = &mut frame.sticky[count];
			srow.line = line;
			srow.text.clear();
			srow.spans.clear();
			let range = doc.text.line_range(line);
			let end = doc
				.text
				.floor_char(range.end.min(range.start + MAX_STICKY_BYTES));
			for chunk in doc.text.chunks_in(range.start..end) {
				srow.text.push_str(chunk);
			}
			let len = srow.text.len() as u32;
			let grammar = self.spans(doc, line).map_or(&[][..], |(runs, _)| runs);
			aiden_highlight::overlay(grammar, self.semantic.line(range), |token, r| {
				let (a, b) = (r.start.min(len), r.end.min(len));
				if a < b {
					srow.spans.push((paint::token_ink(token), a, b));
				}
			});
			count += 1;
		}
		frame.sticky_len = count;
		frame.sticky_version = doc.version;
		if frame.sticky_hover.is_some_and(|idx| idx >= count) {
			frame.sticky_hover = None;
		}
	}

	/// Returns `(sticky_index, document_line)` if viewport `y` lies inside the
	/// Sticky Scroll header band.
	pub(crate) fn sticky_hit(
		&self,
		ui: &mut aiden_ui::Document,
		y: f32,
	) -> Option<(usize, usize)> {
		let m = self.font.metrics?;
		let frame = self.rows.frame.borrow();
		if frame.sticky_len == 0 || m.h <= 0.0 {
			return None;
		}
		let origin_y = ui.rect(self.nodes.text).raw().y;
		let dy = y - origin_y;
		if dy < 0.0 {
			return None;
		}
		let idx = (dy / m.h).floor() as usize;
		(idx < frame.sticky_len).then(|| (idx, frame.sticky[idx].line))
	}

	/// Updates which sticky scroll row is hovered (`None`: none).
	pub(crate) fn hover_sticky(&self, ui: &mut aiden_ui::Document, idx: Option<usize>) {
		let mut frame = self.rows.frame.borrow_mut();
		if frame.sticky_hover != idx {
			frame.sticky_hover = idx;
			ui.mark_paint(self.nodes.text);
		}
	}

	/// Returns the runnable target on visual `row` when local x `local_x` falls
	/// on the leading runnable gutter lane (`▶`).
	pub(crate) fn runnable_at(&self, doc: &Document, row: u64, local_x: f32) -> Option<Runnable> {
		let m = self.font.metrics?;
		if self.layout != Layout::Block || self.gutter_cols(doc) <= paint::GUTTER_PAD {
			return None;
		}
		let lane = paint::run_lane_x(m.w);
		if local_x < lane || local_x >= lane + paint::run_lane_w(m.w) {
			return None;
		}
		let Slot::Text(line, 0) = self.text.map.slot(row) else {
			return None;
		};
		doc.with_ast_runnables(|runnables| {
			runnables
				.binary_search_by_key(&line, |r| r.line)
				.ok()
				.map(|idx| runnables[idx].clone())
		})
	}

	/// Updates which gutter runnable line is hovered (`None`: none).
	pub(crate) fn hover_runnable(&self, ui: &mut aiden_ui::Document, line: Option<usize>) {
		let mut frame = self.rows.frame.borrow_mut();
		if frame.runnable_hover != line {
			frame.runnable_hover = line;
			ui.mark_paint(self.nodes.text);
		}
	}
}
