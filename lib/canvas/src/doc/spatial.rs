//! A uniform grid over page bounds: what [`super::Doc::query`] searches.
//!
//! A grid hash rather than an R-tree because the workload is dominated by
//! updates (a drag moves shapes every frame, a stroke lands every second)
//! and by viewport-sized queries: an update touches the handful of cells a
//! shape covers, with no rebalancing, and a query visits the cells under
//! the view. Shapes spanning more than [`MAX_CELLS`] cells (huge frames,
//! long strokes across the board) live in a separate list every query
//! checks, so they do not bloat thousands of cells.

use aiden_hash::HashMap;

use crate::{geom::DRect, model::Id};

/// Cell size in page units.
const CELL: f64 = 512.0;
/// The most cells a shape is filed under before it goes to the big list.
const MAX_CELLS: i64 = 64;

/// An inclusive range of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
	x0: i32,
	y0: i32,
	x1: i32,
	y1: i32,
}

impl Span {
	/// The cells `rect` covers; `None` when it is not finite.
	fn of(rect: &DRect) -> Option<Self> {
		let finite = [rect.x, rect.y, rect.w, rect.h]
			.iter()
			.all(|v| v.is_finite());
		// Float-to-int `as` saturates, so far-away shapes clamp to the edge
		// cells instead of wrapping.
		finite.then(|| Self {
			x0: (rect.x / CELL).floor() as i32,
			y0: (rect.y / CELL).floor() as i32,
			x1: ((rect.x + rect.w) / CELL).floor() as i32,
			y1: ((rect.y + rect.h) / CELL).floor() as i32,
		})
	}

	/// How many cells the span covers, saturating: each side is at most
	/// 2^32 cells, so the product can exceed `i64`.
	fn count(self) -> i64 {
		let w = i64::from(self.x1) - i64::from(self.x0) + 1;
		let h = i64::from(self.y1) - i64::from(self.y0) + 1;
		w.saturating_mul(h)
	}

	fn cells(self) -> impl Iterator<Item = (i32, i32)> {
		(self.y0..=self.y1).flat_map(move |y| (self.x0..=self.x1).map(move |x| (x, y)))
	}
}

/// A shape filed in a cell.
#[derive(Clone, Copy, Debug)]
struct Entry {
	id:   Id,
	rect: DRect,
	span: Span,
}

/// Where a shape is filed.
#[derive(Clone, Copy, Debug)]
enum Place {
	Cells(Span),
	Big,
}

/// The grid.
#[derive(Debug, Default)]
pub(super) struct Grid {
	cells: HashMap<(i32, i32), Vec<Entry>>,
	big:   Vec<(Id, DRect)>,
	at:    HashMap<Id, Place>,
}

impl Grid {
	/// Files `id` under `rect`, replacing where it was.
	pub(super) fn set(&mut self, id: Id, rect: DRect) {
		let span = Span::of(&rect).filter(|s| s.count() <= MAX_CELLS);
		match (self.at.get(&id).copied(), span) {
			(Some(Place::Cells(old)), Some(span)) if old == span => {
				for cell in span.cells() {
					if let Some(entry) = self
						.cells
						.get_mut(&cell)
						.and_then(|v| v.iter_mut().find(|e| e.id == id))
					{
						entry.rect = rect;
					}
				}
				return;
			},
			(Some(Place::Big), None) => {
				if let Some(entry) = self.big.iter_mut().find(|e| e.0 == id) {
					entry.1 = rect;
				}
				return;
			},
			(Some(_), _) => self.unplace(id),
			(None, _) => {},
		}
		if let Some(span) = span {
			for cell in span.cells() {
				self
					.cells
					.entry(cell)
					.or_default()
					.push(Entry { id, rect, span });
			}
			self.at.insert(id, Place::Cells(span));
		} else {
			self.big.push((id, rect));
			self.at.insert(id, Place::Big);
		}
	}

	/// Unfiles `id` (nothing when it is not filed).
	pub(super) fn remove(&mut self, id: Id) {
		self.unplace(id);
	}

	/// Takes `id` out of `at` and out of the cells or big list it names: the
	/// one way an id leaves the grid, so `at` never outlives its entries.
	fn unplace(&mut self, id: Id) {
		match self.at.remove(&id) {
			Some(Place::Cells(span)) => {
				for cell in span.cells() {
					if let Some(entries) = self.cells.get_mut(&cell) {
						if let Some(i) = entries.iter().position(|e| e.id == id) {
							entries.swap_remove(i);
						}
						if entries.is_empty() {
							self.cells.remove(&cell);
						}
					}
				}
			},
			Some(Place::Big) => {
				if let Some(i) = self.big.iter().position(|e| e.0 == id) {
					self.big.swap_remove(i);
				}
			},
			None => {},
		}
	}

	/// Appends the shapes whose rectangles meet `area` to `out`, each once.
	pub(super) fn query(&self, area: DRect, out: &mut Vec<Id>) {
		out.extend(self.big.iter().filter(|e| e.1.touches(&area)).map(|e| e.0));
		let Some(q) = Span::of(&area) else {
			return;
		};
		// A shape filed in several cells is reported from the first of its
		// cells inside the query only.
		let mut visit = |cell: (i32, i32), entries: &[Entry]| {
			for e in entries {
				if cell == (e.span.x0.max(q.x0), e.span.y0.max(q.y0)) && e.rect.touches(&area) {
					out.push(e.id);
				}
			}
		};
		if q.count() > self.cells.len() as i64 {
			for (&cell, entries) in &self.cells {
				let inside = (q.x0..=q.x1).contains(&cell.0) && (q.y0..=q.y1).contains(&cell.1);
				if inside {
					visit(cell, entries);
				}
			}
		} else {
			for cell in q.cells() {
				if let Some(entries) = self.cells.get(&cell) {
					visit(cell, entries);
				}
			}
		}
	}

	/// How many shapes are filed.
	#[cfg(test)]
	pub(super) fn len(&self) -> usize {
		self.at.len()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ids(grid: &Grid, area: DRect) -> Vec<u64> {
		let mut out = Vec::new();
		grid.query(area, &mut out);
		let mut ids: Vec<u64> = out.into_iter().map(|i| i.0).collect();
		ids.sort_unstable();
		ids
	}

	#[test]
	fn queries_follow_moves_and_removes() {
		let mut grid = Grid::default();
		grid.set(Id(1), DRect::new(0.0, 0.0, 100.0, 100.0));
		grid.set(Id(2), DRect::new(1000.0, 1000.0, 2000.0, 50.0));
		grid.set(Id(3), DRect::new(-1e6, -1e6, 2e6, 2e6));
		grid.set(Id(4), DRect::new(f64::NAN, 0.0, 1.0, 1.0));
		assert_eq!(ids(&grid, DRect::new(50.0, 50.0, 10.0, 10.0)), [1, 3]);
		assert_eq!(ids(&grid, DRect::new(2500.0, 1020.0, 10.0, 10.0)), [2, 3]);
		assert_eq!(ids(&grid, DRect::new(-1e7, -1e7, 2e7, 2e7)), [1, 2, 3]);

		grid.set(Id(1), DRect::new(5000.0, 5000.0, 10.0, 10.0));
		assert_eq!(ids(&grid, DRect::new(50.0, 50.0, 10.0, 10.0)), [3]);
		assert_eq!(ids(&grid, DRect::new(5005.0, 5005.0, 1.0, 1.0)), [1, 3]);
		grid.set(Id(1), DRect::new(5001.0, 5001.0, 10.0, 10.0));
		assert_eq!(ids(&grid, DRect::new(5010.5, 5010.5, 0.1, 0.1)), [1, 3]);

		grid.remove(Id(3));
		grid.remove(Id(2));
		grid.remove(Id(99));
		assert_eq!(ids(&grid, DRect::new(-1e7, -1e7, 2e7, 2e7)), [1]);
		assert_eq!(grid.len(), 2);
		grid.remove(Id(1));
		grid.remove(Id(4));
		assert!(grid.cells.is_empty() && grid.big.is_empty());
	}

	#[test]
	fn page_sized_shapes_go_to_the_big_list() {
		// Both axes saturate to the full i32 range: 2^32 × 2^32 cells.
		let mut grid = Grid::default();
		grid.set(Id(1), DRect::new(-1e20, -1e20, 2e20, 2e20));
		assert!(grid.cells.is_empty());
		assert_eq!(ids(&grid, DRect::new(0.0, 0.0, 1.0, 1.0)), [1]);
		assert_eq!(ids(&grid, DRect::new(-1e20, -1e20, 2e20, 2e20)), [1]);
	}
}
