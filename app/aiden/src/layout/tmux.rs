//! A tmux window's panes as a split tree ([`Cuts`]), from where each sits
//! in the window: the tab a `tmux -CC` client's window becomes is laid out
//! with it, and the daemon sizes the tmux window from it to fit the panes
//! as the tab sizes them.
//!
//! tmux lays a window out by cutting it in two, again and again, with a
//! one-cell separator between the halves: so somewhere a column (or row)
//! of separator crosses the whole window, and the panes fall on either side
//! of it.

use super::Axis;

/// Where a tmux pane sits in its window, in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
	/// Its first column.
	pub left: u16,
	/// Its first row.
	pub top:  u16,
	/// Its width.
	pub cols: u16,
	/// Its height.
	pub rows: u16,
}

impl Cell {
	/// One past its last column.
	const fn right(self) -> u32 {
		self.left as u32 + self.cols as u32
	}

	/// One past its last row.
	const fn bottom(self) -> u32 {
		self.top as u32 + self.rows as u32
	}
}

/// A window's panes as tmux cut it: a pane (its index in the list given)
/// or a cut in two.
#[derive(Clone, Debug, PartialEq)]
pub enum Cuts {
	/// The pane at this index.
	Pane(usize),
	/// A cut: `a` left of (or above) `b`, `share` the part of the whole
	/// `a` takes.
	Cut {
		/// Side by side ([`Axis::Row`]) or stacked ([`Axis::Column`]).
		axis:  Axis,
		/// `a`'s part of the whole along `axis`.
		share: f32,
		/// The left or top side.
		a:     Box<Cuts>,
		/// The right or bottom side.
		b:     Box<Cuts>,
	},
}

impl Cuts {
	/// The cuts of panes `cells`; `None` when there are none, or no cut
	/// crossing the whole window parts them (not a layout tmux makes).
	pub fn of(cells: &[Cell]) -> Option<Self> {
		cut(cells, (0..cells.len()).collect())
	}

	/// The size (columns, rows) its panes take with one-cell separators,
	/// each pane `size` gives.
	pub fn size(&self, size: &impl Fn(usize) -> (u16, u16)) -> (u16, u16) {
		match self {
			Self::Pane(at) => size(*at),
			Self::Cut { axis, a, b, .. } => {
				let (a, b) = (a.size(size), b.size(size));
				match axis {
					Axis::Row => (a.0.saturating_add(1).saturating_add(b.0), a.1.max(b.1)),
					Axis::Column => (a.0.max(b.0), a.1.saturating_add(1).saturating_add(b.1)),
				}
			},
		}
	}
}

/// The cuts of the panes `of` (indices into `cells`).
fn cut(cells: &[Cell], of: Vec<usize>) -> Option<Cuts> {
	match of[..] {
		[] => return None,
		[one] => return Some(Cuts::Pane(one)),
		_ => {},
	}
	let left = of.iter().map(|&i| u32::from(cells[i].left)).min()?;
	let top = of.iter().map(|&i| u32::from(cells[i].top)).min()?;
	let right = of.iter().map(|&i| cells[i].right()).max()?;
	let bottom = of.iter().map(|&i| cells[i].bottom()).max()?;
	for axis in [Axis::Row, Axis::Column] {
		let (start, end, from, to): (u32, u32, fn(Cell) -> u32, fn(Cell) -> u32) = match axis {
			Axis::Row => (left, right, |c| u32::from(c.left), Cell::right),
			Axis::Column => (top, bottom, |c| u32::from(c.top), Cell::bottom),
		};
		let mut edges: Vec<u32> = of
			.iter()
			.map(|&i| to(cells[i]))
			.filter(|&e| e < end)
			.collect();
		edges.sort_unstable();
		edges.dedup();
		for edge in edges {
			// Every pane wholly before the separator at `edge`, or after it.
			let (a, b): (Vec<usize>, Vec<usize>) = of.iter().partition(|&&i| to(cells[i]) <= edge);
			if a.is_empty() || b.is_empty() || b.iter().any(|&i| from(cells[i]) < edge) {
				continue;
			}
			let share = (edge - start) as f32 / (end - start).max(1) as f32;
			return Some(Cuts::Cut {
				axis,
				share,
				a: Box::new(cut(cells, a)?),
				b: Box::new(cut(cells, b)?),
			});
		}
	}
	None
}

#[cfg(test)]
mod tests {
	use super::*;

	const fn cell(left: u16, top: u16, cols: u16, rows: u16) -> Cell {
		Cell { left, top, cols, rows }
	}

	#[test]
	fn side_by_side_then_stacked_on_the_right() {
		// ┌──┬──┐
		// │0 │1 │
		// │  ├──┤
		// │  │2 │
		// └──┴──┘
		let cells = [cell(0, 0, 40, 24), cell(41, 0, 39, 12), cell(41, 13, 39, 11)];
		let Some(Cuts::Cut { axis, share, a, b }) = Cuts::of(&cells) else {
			panic!("no cut");
		};
		assert_eq!(axis, Axis::Row);
		assert!((share - 0.5).abs() < 0.01, "{share}");
		assert_eq!(*a, Cuts::Pane(0));
		let Cuts::Cut { axis, a, b, .. } = *b else {
			panic!("the right side is not cut");
		};
		assert_eq!((axis, *a, *b), (Axis::Column, Cuts::Pane(1), Cuts::Pane(2)));
	}

	#[test]
	fn three_columns_cut_leftmost_first_and_size_adds_separators() {
		let cells = [cell(0, 0, 20, 10), cell(21, 0, 20, 10), cell(42, 0, 18, 10)];
		let cuts = Cuts::of(&cells).expect("cuts");
		let Cuts::Cut { ref a, ref b, .. } = cuts else {
			panic!("no cut");
		};
		assert_eq!(**a, Cuts::Pane(0));
		assert!(matches!(**b, Cuts::Cut { axis: Axis::Row, .. }));
		assert_eq!(cuts.size(&|at| (cells[at].cols, cells[at].rows)), (60, 10));
		assert_eq!(cuts.size(&|_| (30, 5)), (92, 5), "each pane at 30 columns");
	}

	#[test]
	fn one_pane_and_none() {
		assert_eq!(Cuts::of(&[cell(0, 0, 80, 24)]), Some(Cuts::Pane(0)));
		assert_eq!(Cuts::of(&[]), None);
	}

	#[test]
	fn overlapping_panes_have_no_cuts() {
		// A pinwheel: no separator crosses the whole window.
		let cells = [
			cell(0, 0, 50, 10),
			cell(51, 0, 29, 15),
			cell(30, 16, 50, 8),
			cell(0, 11, 29, 13),
			cell(30, 11, 20, 4),
		];
		assert_eq!(Cuts::of(&cells), None);
	}
}
