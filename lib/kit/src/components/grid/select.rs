//! The grid's selection model ([`GridSelection`]: a current cell, an anchor
//! and rectangular ranges) and keyboard navigation ([`Nav`], [`nav_for`],
//! [`step`]): pure state, no DOM.

use std::ops::Range;

use aiden_ui::{Key, Modifiers};

use crate::components::SelectMode;

/// A cell: row index and **model** column index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pos {
	/// Row index.
	pub row: usize,
	/// Model column index.
	pub col: usize,
}

impl Pos {
	/// The cell at `row`, `col`.
	pub const fn new(row: usize, col: usize) -> Self {
		Self { row, col }
	}
}

/// A rectangle of cells (half-open row and model-column ranges). Hidden
/// columns inside `cols` count as selected (copy drops them).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CellRange {
	/// Rows.
	pub rows: Range<usize>,
	/// Model columns.
	pub cols: Range<usize>,
}

impl CellRange {
	/// The one cell `p`.
	pub const fn cell(p: Pos) -> Self {
		Self { rows: p.row..p.row + 1, cols: p.col..p.col + 1 }
	}

	/// The rectangle spanning `a` and `b` (inclusive, either order).
	pub fn span(a: Pos, b: Pos) -> Self {
		Self {
			rows: a.row.min(b.row)..a.row.max(b.row) + 1,
			cols: a.col.min(b.col)..a.col.max(b.col) + 1,
		}
	}

	/// Whether the rectangle holds the cell.
	pub fn contains(&self, row: usize, col: usize) -> bool {
		self.rows.contains(&row) && self.cols.contains(&col)
	}

	/// Whether it holds no cell.
	pub const fn is_empty(&self) -> bool {
		self.rows.start >= self.rows.end || self.cols.start >= self.cols.end
	}

	/// The number of cells.
	pub const fn cells(&self) -> usize {
		self.rows.end.saturating_sub(self.rows.start) * self.cols.end.saturating_sub(self.cols.start)
	}
}

/// Grid selection: the current cell (keyboard focus, the ring), the anchor
/// that ⇧ extends from, and disjoint-or-overlapping rectangles whose last
/// one is the active range (the one ⇧ and drags reshape).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridSelection {
	/// The current cell.
	cursor: Option<Pos>,
	/// Where extension starts.
	anchor: Option<Pos>,
	/// Selected rectangles; the last is active.
	ranges: Vec<CellRange>,
}

impl GridSelection {
	/// Nothing selected, no current cell.
	pub const fn new() -> Self {
		Self { cursor: None, anchor: None, ranges: Vec::new() }
	}

	/// The current cell.
	pub const fn cursor(&self) -> Option<Pos> {
		self.cursor
	}

	/// The cell ⇧ extends from.
	pub const fn anchor(&self) -> Option<Pos> {
		self.anchor
	}

	/// The selected rectangles (may overlap; the last is active).
	pub fn ranges(&self) -> &[CellRange] {
		&self.ranges
	}

	/// Whether no cell is selected.
	pub fn is_empty(&self) -> bool {
		self.ranges.iter().all(CellRange::is_empty)
	}

	/// Whether the cell is selected.
	pub fn contains(&self, row: usize, col: usize) -> bool {
		self.ranges.iter().any(|r| r.contains(row, col))
	}

	/// Whether exactly one cell is selected.
	pub fn is_single(&self) -> bool {
		self.bounds().is_some_and(|b| b.cells() == 1)
	}

	/// The smallest rectangle holding every selected cell.
	pub fn bounds(&self) -> Option<CellRange> {
		let mut it = self.ranges.iter().filter(|r| !r.is_empty());
		let first = it.next()?.clone();
		Some(it.fold(first, |b, r| CellRange {
			rows: b.rows.start.min(r.rows.start)..b.rows.end.max(r.rows.end),
			cols: b.cols.start.min(r.cols.start)..b.cols.end.max(r.cols.end),
		}))
	}

	/// Moves the current cell without touching the ranges or the anchor.
	pub const fn set_cursor(&mut self, p: Pos) {
		self.cursor = Some(p);
	}

	/// Selects only `p`, which becomes current and anchor (click, arrows).
	pub fn select(&mut self, p: Pos) {
		self.ranges.clear();
		self.ranges.push(CellRange::cell(p));
		self.cursor = Some(p);
		self.anchor = Some(p);
	}

	/// Reshapes the active range to span the anchor and `p`, which becomes
	/// current (⇧-click, ⇧-arrows, drags). Without an anchor, selects `p`.
	pub fn extend(&mut self, p: Pos) {
		let Some(anchor) = self.anchor else {
			self.select(p);
			return;
		};
		let span = CellRange::span(anchor, p);
		match self.ranges.last_mut() {
			Some(last) => *last = span,
			None => self.ranges.push(span),
		}
		self.cursor = Some(p);
	}

	/// ⌘-click: removes `p` when selected (splitting the rectangles around
	/// it), else adds it as a new active range; `p` becomes current and
	/// anchor either way.
	pub fn toggle(&mut self, p: Pos) {
		if self.contains(p.row, p.col) {
			self.subtract(&CellRange::cell(p));
		} else {
			self.ranges.push(CellRange::cell(p));
		}
		self.cursor = Some(p);
		self.anchor = Some(p);
	}

	/// Applies a click on `p` in `mode`.
	pub fn click(&mut self, p: Pos, mode: SelectMode) {
		match mode {
			SelectMode::Replace => self.select(p),
			SelectMode::Extend => self.extend(p),
			SelectMode::Toggle => self.toggle(p),
		}
	}

	/// Selects whole rows `row` (row header click) over `cols` columns in
	/// `mode`; `col` is the column the current cell keeps.
	pub fn rows(&mut self, row: usize, col: usize, cols: usize, mode: SelectMode) {
		let full = |rows: Range<usize>| CellRange { rows, cols: 0..cols };
		match mode {
			SelectMode::Replace => {
				self.ranges.clear();
				self.ranges.push(full(row..row + 1));
				self.anchor = Some(Pos::new(row, col));
			},
			SelectMode::Extend => {
				let from = self.anchor.map_or(row, |a| a.row);
				let span = full(from.min(row)..from.max(row) + 1);
				match self.ranges.last_mut() {
					Some(last) => *last = span,
					None => self.ranges.push(span),
				}
				self.anchor.get_or_insert_with(|| Pos::new(row, col));
			},
			SelectMode::Toggle => {
				let line = full(row..row + 1);
				if self.covers(&line) {
					self.subtract(&line);
				} else {
					self.ranges.push(line);
				}
				self.anchor = Some(Pos::new(row, col));
			},
		}
		self.cursor = Some(Pos::new(row, col));
	}

	/// Selects whole columns `col` (header selection) over `rows` rows in
	/// `mode`; `row` is the row the current cell keeps.
	pub fn columns(&mut self, col: usize, row: usize, rows: usize, mode: SelectMode) {
		let full = |cols: Range<usize>| CellRange { rows: 0..rows, cols };
		match mode {
			SelectMode::Replace => {
				self.ranges.clear();
				self.ranges.push(full(col..col + 1));
				self.anchor = Some(Pos::new(row, col));
			},
			SelectMode::Extend => {
				let from = self.anchor.map_or(col, |a| a.col);
				let span = full(from.min(col)..from.max(col) + 1);
				match self.ranges.last_mut() {
					Some(last) => *last = span,
					None => self.ranges.push(span),
				}
				self.anchor.get_or_insert_with(|| Pos::new(row, col));
			},
			SelectMode::Toggle => {
				let line = full(col..col + 1);
				if self.covers(&line) {
					self.subtract(&line);
				} else {
					self.ranges.push(line);
				}
				self.anchor = Some(Pos::new(row, col));
			},
		}
		self.cursor = Some(Pos::new(row, col));
	}

	/// Selects every cell of a `rows` × `cols` grid (current and anchor
	/// stay).
	pub fn select_all(&mut self, rows: usize, cols: usize) {
		self.ranges.clear();
		if rows > 0 && cols > 0 {
			self.ranges.push(CellRange { rows: 0..rows, cols: 0..cols });
		}
	}

	/// Collapses the selection to the current cell (Escape); empty without
	/// one.
	pub fn collapse(&mut self) {
		self.ranges.clear();
		if let Some(c) = self.cursor {
			self.ranges.push(CellRange::cell(c));
			self.anchor = Some(c);
		}
	}

	/// Forgets everything.
	pub fn clear(&mut self) {
		*self = Self::new();
	}

	/// Clips everything to a `rows` × `cols` grid (after the data changed):
	/// ranges shrink or go, the current cell and anchor clamp to the last
	/// row/column (or go when the grid is empty).
	pub fn clamp(&mut self, rows: usize, cols: usize) {
		for r in &mut self.ranges {
			r.rows.end = r.rows.end.min(rows);
			r.rows.start = r.rows.start.min(r.rows.end);
			r.cols.end = r.cols.end.min(cols);
			r.cols.start = r.cols.start.min(r.cols.end);
		}
		self.ranges.retain(|r| !r.is_empty());
		let fit = |p: Pos| {
			(rows > 0 && cols > 0).then(|| Pos::new(p.row.min(rows - 1), p.col.min(cols - 1)))
		};
		self.cursor = self.cursor.and_then(fit);
		self.anchor = self.anchor.and_then(fit);
	}

	/// Whether every cell of `area` is selected.
	pub fn covers(&self, area: &CellRange) -> bool {
		if area.is_empty() {
			return true;
		}
		// Walk `area`'s rows in bands where the set of covering rectangles
		// stays the same, checking that their columns cover `area`'s.
		let mut cuts: Vec<usize> = vec![area.rows.start, area.rows.end];
		for r in &self.ranges {
			for b in [r.rows.start, r.rows.end] {
				if area.rows.contains(&b) {
					cuts.push(b);
				}
			}
		}
		cuts.sort_unstable();
		cuts.dedup();
		cuts.array_windows().all(|&[row, _]| {
			let cols = merged(
				self
					.ranges
					.iter()
					.filter(|r| r.rows.contains(&row))
					.map(|r| r.cols.clone()),
			);
			cols
				.iter()
				.any(|c| c.start <= area.cols.start && c.end >= area.cols.end)
		})
	}

	/// Rows holding at least one selected cell, as sorted disjoint ranges
	/// (copy, delete, the status line's "N rows").
	pub fn touched_rows(&self) -> Vec<Range<usize>> {
		merged(
			self
				.ranges
				.iter()
				.filter(|r| !r.is_empty())
				.map(|r| r.rows.clone()),
		)
	}

	/// Model columns holding at least one selected cell, as sorted disjoint
	/// ranges.
	pub fn touched_columns(&self) -> Vec<Range<usize>> {
		merged(
			self
				.ranges
				.iter()
				.filter(|r| !r.is_empty())
				.map(|r| r.cols.clone()),
		)
	}

	/// Rows selected across all `cols` columns (an app deletes these records
	/// on Delete), as sorted disjoint ranges.
	pub fn full_rows(&self, cols: usize) -> Vec<Range<usize>> {
		let mut out = Vec::new();
		for band in self.touched_rows() {
			let mut cuts: Vec<usize> = vec![band.start, band.end];
			for r in &self.ranges {
				for b in [r.rows.start, r.rows.end] {
					if band.contains(&b) {
						cuts.push(b);
					}
				}
			}
			cuts.sort_unstable();
			cuts.dedup();
			for &[a, b] in cuts.array_windows() {
				if self.covers(&CellRange { rows: a..b, cols: 0..cols }) {
					push(&mut out, a..b);
				}
			}
		}
		out
	}

	/// Model columns selected across all `rows` rows (header resizes apply
	/// to these together), as sorted disjoint ranges.
	pub fn full_columns(&self, rows: usize) -> Vec<Range<usize>> {
		let mut out = Vec::new();
		for band in self.touched_columns() {
			let mut cuts: Vec<usize> = vec![band.start, band.end];
			for r in &self.ranges {
				for b in [r.cols.start, r.cols.end] {
					if band.contains(&b) {
						cuts.push(b);
					}
				}
			}
			cuts.sort_unstable();
			cuts.dedup();
			for &[a, b] in cuts.array_windows() {
				if self.covers(&CellRange { rows: 0..rows, cols: a..b }) {
					push(&mut out, a..b);
				}
			}
		}
		out
	}

	/// Removes `area` from every rectangle, splitting those it cuts into
	/// up to four (above, below, left, right).
	fn subtract(&mut self, area: &CellRange) {
		let mut out = Vec::with_capacity(self.ranges.len() + 3);
		for r in self.ranges.drain(..) {
			let rows = r.rows.start.max(area.rows.start)..r.rows.end.min(area.rows.end);
			let cols = r.cols.start.max(area.cols.start)..r.cols.end.min(area.cols.end);
			if rows.is_empty() || cols.is_empty() {
				out.push(r);
				continue;
			}
			let parts = [
				CellRange { rows: r.rows.start..rows.start, cols: r.cols.clone() },
				CellRange { rows: rows.end..r.rows.end, cols: r.cols.clone() },
				CellRange { rows: rows.clone(), cols: r.cols.start..cols.start },
				CellRange { rows, cols: cols.end..r.cols.end },
			];
			out.extend(parts.into_iter().filter(|p| !p.is_empty()));
		}
		self.ranges = out;
	}
}

/// Sorted union of `ranges` as disjoint, non-adjacent ranges.
fn merged(ranges: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
	let mut all: Vec<Range<usize>> = ranges.filter(|r| !r.is_empty()).collect();
	all.sort_unstable_by_key(|r| r.start);
	let mut out = Vec::with_capacity(all.len());
	for r in all {
		push(&mut out, r);
	}
	out
}

/// Appends `r` to sorted `out`, merging with the last when they touch.
fn push(out: &mut Vec<Range<usize>>, r: Range<usize>) {
	match out.last_mut() {
		Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
		_ => out.push(r),
	}
}

/// A keyboard move of the current cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
	/// One row up (↑).
	Up,
	/// One row down (↓).
	Down,
	/// One column left (←).
	Left,
	/// One column right (→).
	Right,
	/// A page up (`PgUp`).
	PageUp,
	/// A page down (`PgDn`).
	PageDown,
	/// First row, same column (⌘↑).
	Top,
	/// Last row, same column (⌘↓).
	Bottom,
	/// First column, same row (⌘←, Home).
	RowStart,
	/// Last column, same row (⌘→, End).
	RowEnd,
	/// First cell (⌘Home).
	First,
	/// Last cell (⌘End).
	Last,
	/// Next cell in reading order, wrapping rows (Tab).
	Next,
	/// Previous cell in reading order, wrapping rows (⇧Tab).
	Prev,
}

/// The move a key press asks for and whether it extends the selection
/// (⇧, except for Tab where ⇧ reverses).
pub const fn nav_for(key: &Key, mods: Modifiers) -> Option<(Nav, bool)> {
	let jump = mods.primary || mods.secondary;
	let nav = match key {
		Key::Up if jump => Nav::Top,
		Key::Down if jump => Nav::Bottom,
		Key::Left if jump => Nav::RowStart,
		Key::Right if jump => Nav::RowEnd,
		Key::Up => Nav::Up,
		Key::Down => Nav::Down,
		Key::Left => Nav::Left,
		Key::Right => Nav::Right,
		Key::Home if jump => Nav::First,
		Key::End if jump => Nav::Last,
		Key::Home => Nav::RowStart,
		Key::End => Nav::RowEnd,
		// ⌃/⌘ PageUp/PageDown belong to the app (e.g. to switch tables).
		Key::PageUp | Key::PageDown if jump => return None,
		Key::PageUp => Nav::PageUp,
		Key::PageDown => Nav::PageDown,
		Key::Tab if jump || mods.alt => return None,
		Key::Tab if mods.shift => return Some((Nav::Prev, false)),
		Key::Tab => return Some((Nav::Next, false)),
		_ => return None,
	};
	if mods.alt {
		return None;
	}
	Some((nav, mods.shift))
}

/// Where a move lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	/// On this cell.
	To(Pos),
	/// Tab from the last cell: the app may add a row.
	PastEnd,
}

/// Moves `from` by `nav`; `None` when the grid has no cell.
///
/// The grid has `rows` rows and shows model columns `shown` (ascending;
/// hidden ones are skipped), `page` rows per page. A current cell on a
/// hidden column moves from the nearest shown one.
pub fn step(from: Pos, nav: Nav, rows: usize, shown: &[usize], page: usize) -> Option<Step> {
	if rows == 0 || shown.is_empty() {
		return None;
	}
	let last_row = rows - 1;
	let last_col = shown.len() - 1;
	let row = from.row.min(last_row);
	let at = shown.partition_point(|&c| c < from.col).min(last_col);
	let page = page.max(1);
	let (row, at) = match nav {
		Nav::Up => (row.saturating_sub(1), at),
		Nav::Down => ((row + 1).min(last_row), at),
		Nav::Left => (row, at.saturating_sub(1)),
		Nav::Right => (row, (at + 1).min(last_col)),
		Nav::PageUp => (row.saturating_sub(page), at),
		Nav::PageDown => ((row + page).min(last_row), at),
		Nav::Top => (0, at),
		Nav::Bottom => (last_row, at),
		Nav::RowStart => (row, 0),
		Nav::RowEnd => (row, last_col),
		Nav::First => (0, 0),
		Nav::Last => (last_row, last_col),
		Nav::Next if at < last_col => (row, at + 1),
		Nav::Next if row < last_row => (row + 1, 0),
		Nav::Next => return Some(Step::PastEnd),
		Nav::Prev if at > 0 => (row, at - 1),
		Nav::Prev if row > 0 => (row - 1, last_col),
		Nav::Prev => (0, 0),
	};
	Some(Step::To(Pos::new(row, shown[at])))
}

#[cfg(test)]
#[expect(clippy::single_range_in_vec_init, reason = "lists of one range are the expected values")]
mod tests {
	use super::*;

	const fn p(row: usize, col: usize) -> Pos {
		Pos::new(row, col)
	}

	#[test]
	fn shift_extends_from_the_anchor_and_reshapes_the_active_range() {
		let mut s = GridSelection::new();
		s.select(p(2, 1));
		s.extend(p(4, 3));
		assert_eq!(s.ranges(), [CellRange { rows: 2..5, cols: 1..4 }]);
		// A second extension reshapes, never grows a union.
		s.extend(p(1, 1));
		assert_eq!(s.ranges(), [CellRange { rows: 1..3, cols: 1..2 }]);
		assert_eq!(s.cursor(), Some(p(1, 1)));
		assert_eq!(s.anchor(), Some(p(2, 1)));
	}

	#[test]
	fn toggle_adds_a_range_and_removing_splits_rectangles() {
		let mut s = GridSelection::new();
		s.select(p(0, 0));
		s.extend(p(2, 2));
		s.toggle(p(5, 5));
		assert!(s.contains(5, 5) && s.contains(1, 1));
		// Removing the middle of the 3×3 leaves its 8 cells.
		s.toggle(p(1, 1));
		assert!(!s.contains(1, 1));
		let cells: usize = (0..3)
			.flat_map(|r| (0..3).map(move |c| (r, c)))
			.filter(|&(r, c)| s.contains(r, c))
			.count();
		assert_eq!(cells, 8);
		// ⇧ after ⌘ extends the newest range only.
		s.extend(p(1, 0));
		assert!(s.contains(0, 2), "the older range stays");
	}

	#[test]
	fn rows_and_columns_select_whole_lines_and_toggle_off() {
		let mut s = GridSelection::new();
		s.rows(3, 1, 10, SelectMode::Replace);
		s.rows(5, 1, 10, SelectMode::Extend);
		assert_eq!(s.full_rows(10), [3..6]);
		s.rows(4, 1, 10, SelectMode::Toggle);
		assert_eq!(s.full_rows(10), [3..4, 5..6]);
		assert_eq!(s.cursor(), Some(p(4, 1)));

		s.columns(2, 0, 100, SelectMode::Replace);
		s.columns(4, 0, 100, SelectMode::Extend);
		assert_eq!(s.full_columns(100), [2..5]);
		assert!(s.full_rows(10).is_empty(), "columns cover no whole row");
	}

	#[test]
	fn full_rows_need_every_column_even_across_rectangles() {
		let mut s = GridSelection::new();
		s.select(p(0, 0));
		s.extend(p(3, 4));
		s.toggle(p(2, 5));
		// Rows 0..4 cover columns 0..5 only; row 2 adds column 5.
		assert_eq!(s.full_rows(6), [2..3]);
		assert_eq!(s.full_rows(5), [0..4]);
		assert_eq!(s.touched_rows(), [0..4]);
		assert_eq!(s.touched_columns(), [0..6]);
	}

	#[test]
	fn select_all_is_one_range_and_clamp_follows_shrinking_data() {
		let mut s = GridSelection::new();
		s.select(p(9, 4));
		s.select_all(1_000_000, 200);
		assert_eq!(s.ranges().len(), 1);
		assert!(s.covers(&CellRange { rows: 0..1_000_000, cols: 0..200 }));
		s.clamp(5, 3);
		assert_eq!(s.ranges(), [CellRange { rows: 0..5, cols: 0..3 }]);
		assert_eq!(s.cursor(), Some(p(4, 2)));
		s.clamp(0, 3);
		assert!(s.is_empty());
		assert_eq!(s.cursor(), None);
	}

	#[test]
	fn keys_map_to_moves() {
		let none = Modifiers::default();
		let shift = Modifiers { shift: true, ..none };
		let meta = Modifiers { primary: true, ..none };
		assert_eq!(nav_for(&Key::Down, none), Some((Nav::Down, false)));
		assert_eq!(nav_for(&Key::Down, shift), Some((Nav::Down, true)));
		assert_eq!(nav_for(&Key::Down, meta), Some((Nav::Bottom, false)));
		assert_eq!(nav_for(&Key::Left, meta), Some((Nav::RowStart, false)));
		assert_eq!(nav_for(&Key::End, meta), Some((Nav::Last, false)));
		assert_eq!(nav_for(&Key::Tab, shift), Some((Nav::Prev, false)));
		assert_eq!(nav_for(&Key::Tab, meta), None, "⌘Tab is the system's");
		let ctrl = Modifiers { secondary: true, ..none };
		assert_eq!(nav_for(&Key::PageDown, none), Some((Nav::PageDown, false)));
		assert_eq!(nav_for(&Key::PageDown, ctrl), None, "⌃⇟ is the app's");
		assert_eq!(nav_for(&Key::PageUp, meta), None, "⌘⇞ is the app's");
		assert_eq!(nav_for(&Key::Char('a'), none), None);
	}

	#[test]
	fn steps_skip_hidden_columns_and_clamp() {
		let shown = [0, 2, 5];
		let at = |nav, from| step(from, nav, 10, &shown, 4);
		assert_eq!(at(Nav::Right, p(0, 0)), Some(Step::To(p(0, 2))));
		assert_eq!(at(Nav::Right, p(0, 5)), Some(Step::To(p(0, 5))));
		assert_eq!(at(Nav::Left, p(0, 0)), Some(Step::To(p(0, 0))));
		// A current cell on hidden column 3 moves from shown column 5.
		assert_eq!(at(Nav::Left, p(0, 3)), Some(Step::To(p(0, 2))));
		assert_eq!(at(Nav::PageDown, p(8, 2)), Some(Step::To(p(9, 2))));
		assert_eq!(at(Nav::PageUp, p(5, 2)), Some(Step::To(p(1, 2))));
		assert_eq!(at(Nav::Bottom, p(3, 2)), Some(Step::To(p(9, 2))));
		assert_eq!(at(Nav::RowEnd, p(3, 0)), Some(Step::To(p(3, 5))));
		assert_eq!(at(Nav::First, p(3, 5)), Some(Step::To(p(0, 0))));
		assert_eq!(at(Nav::Last, p(3, 0)), Some(Step::To(p(9, 5))));
		assert_eq!(step(p(0, 0), Nav::Down, 0, &shown, 1), None);
	}

	#[test]
	fn tab_wraps_rows_and_reports_the_end() {
		let shown = [0, 1];
		let at = |nav, from| step(from, nav, 2, &shown, 1);
		assert_eq!(at(Nav::Next, p(0, 1)), Some(Step::To(p(1, 0))));
		assert_eq!(at(Nav::Next, p(1, 1)), Some(Step::PastEnd));
		assert_eq!(at(Nav::Prev, p(1, 0)), Some(Step::To(p(0, 1))));
		assert_eq!(at(Nav::Prev, p(0, 0)), Some(Step::To(p(0, 0))));
	}
}
