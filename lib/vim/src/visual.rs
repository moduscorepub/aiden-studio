//! Visual mode selection building (characterwise, linewise, and columnar
//! blockwise).

use std::ops::Range;

use smallvec::SmallVec;
use aiden_textbuf::{Bias, ChangeSet, Rope, Selection, Selections};

use crate::{
	mode::VimMode,
	motion::{byte_at_char_col, char_col, clamp_normal, line_span_with_break, next_char_boundary},
};

/// Active visual selection state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisualState {
	/// Fixed anchor byte offset.
	pub anchor:     usize,
	/// Moving head byte offset.
	pub head:       usize,
	/// Anchor character column (used by `VisualBlock`).
	pub anchor_col: u32,
	/// Head character column (used by `VisualBlock`).
	pub head_col:   u32,
	/// Whether `$` was pressed in `VisualBlock` (extend to each line's end).
	pub block_eol:  bool,
}

impl VisualState {
	/// Starts a visual selection at `at`.
	#[must_use]
	pub fn start(rope: &Rope, at: usize) -> Self {
		let at = clamp_normal(rope, at);
		let col = char_col(rope, at);
		Self { anchor: at, head: at, anchor_col: col, head_col: col, block_eol: false }
	}

	/// Moves the moving end (`head`) to `at`.
	pub fn move_head(&mut self, rope: &Rope, at: usize, update_col: bool) {
		let at = clamp_normal(rope, at);
		self.head = at;
		if update_col {
			self.head_col = char_col(rope, at);
		}
	}

	/// Swaps anchor and head (`o` in Visual modes).
	pub const fn swap(&mut self) {
		std::mem::swap(&mut self.anchor, &mut self.head);
		std::mem::swap(&mut self.anchor_col, &mut self.head_col);
	}

	/// Line range covered by anchor and head (`first..=last`, inclusive).
	#[must_use]
	pub fn line_bounds(&self, rope: &Rope) -> (usize, usize) {
		let a = rope.byte_to_line(self.anchor.min(rope.len()));
		let b = rope.byte_to_line(self.head.min(rope.len()));
		if a <= b { (a, b) } else { (b, a) }
	}

	/// Remaps anchor and head through `changes`.
	pub fn map_changes(&mut self, changes: &ChangeSet) {
		if changes.is_empty() {
			return;
		}
		let mut m1 = changes.mapper();
		self.anchor = m1.map(self.anchor, Bias::Before);
		let mut m2 = changes.mapper();
		self.head = m2.map(self.head, Bias::Before);
	}
}

/// Converts the visual state into [`Selections`] for `mode`.
///
/// In [`VimMode::VisualBlock`], produces one [`Selection`] per line covering
/// the rectangular column range so multi-line block selections render and edit
/// natively.
#[must_use]
pub fn build_selections(rope: &Rope, mode: VimMode, vis: &VisualState) -> Selections {
	if rope.is_empty() {
		return Selections::caret(0);
	}
	match mode {
		VimMode::Visual => {
			let a = rope.floor_char(vis.anchor.min(rope.len()));
			let h = rope.floor_char(vis.head.min(rope.len()));
			if h >= a {
				let end = next_char_boundary(rope, h);
				Selections::single(Selection::new(a, end))
			} else {
				let end = next_char_boundary(rope, a);
				Selections::single(Selection::new(end, h))
			}
		},
		VimMode::VisualLine => {
			let (first, last) = vis.line_bounds(rope);
			let start = rope.line_to_byte(first);
			let end = rope.line_range(last).end;
			let sel = if vis.head >= vis.anchor {
				Selection::new(start, end)
			} else {
				Selection::new(end, start)
			};
			Selections::single(sel)
		},
		VimMode::VisualBlock => {
			let (first, last) = vis.line_bounds(rope);
			let head_line = rope.byte_to_line(vis.head.min(rope.len()));
			let (min_col, max_col) = if vis.anchor_col <= vis.head_col {
				(vis.anchor_col, vis.head_col)
			} else {
				(vis.head_col, vis.anchor_col)
			};
			let mut sels: SmallVec<[Selection; 8]> = SmallVec::new();
			let mut primary = 0usize;
			for line in first..=last {
				let line_range = rope.line_range(line);
				let start = byte_at_char_col(rope, line, min_col, false).min(line_range.end);
				let end = if vis.block_eol {
					line_range.end
				} else {
					let col_byte = byte_at_char_col(rope, line, max_col, false).min(line_range.end);
					if col_byte < line_range.end {
						next_char_boundary(rope, col_byte).min(line_range.end)
					} else {
						line_range.end
					}
				};
				if line == head_line {
					primary = sels.len();
				}
				let sel = if vis.head_col >= vis.anchor_col {
					Selection::new(start, end)
				} else {
					Selection::new(end, start)
				};
				sels.push(sel);
			}
			if sels.is_empty() {
				Selections::caret(clamp_normal(rope, vis.head))
			} else {
				Selections::new(sels, primary)
			}
		},
		_ => Selections::caret(clamp_normal(rope, vis.head)),
	}
}

/// Computes the byte range(s) targeted by an operator in visual mode.
#[must_use]
pub fn operator_ranges(rope: &Rope, mode: VimMode, vis: &VisualState) -> Vec<Range<usize>> {
	if rope.is_empty() {
		return Vec::new();
	}
	match mode {
		VimMode::Visual => {
			let a = rope.floor_char(vis.anchor.min(rope.len()));
			let h = rope.floor_char(vis.head.min(rope.len()));
			let (lo, hi) = if a <= h { (a, h) } else { (h, a) };
			vec![Range { start: lo, end: next_char_boundary(rope, hi) }]
		},
		VimMode::VisualLine => {
			let (first, last) = vis.line_bounds(rope);
			vec![line_span_with_break(rope, first, last)]
		},
		VimMode::VisualBlock => build_selections(rope, VimMode::VisualBlock, vis)
			.iter()
			.map(Selection::range)
			.collect(),
		_ => Vec::new(),
	}
}
