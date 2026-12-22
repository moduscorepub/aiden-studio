//! Grids: matrices, arrays, `cases`, and the `align` / `gather` families.
//! Rows are at least a strut tall (LaTeX's `\@arstrut`, scaled by the
//! environment's `\arraystretch`), display environments add `\jot` between
//! rows, columns are separated per kind (`\arraycolsep` on both sides,
//! `\quad` in `cases`, nothing inside an `align` pair), and the grid is
//! centered on the math axis between its stretchy delimiters.

use super::{
	Ctx, St,
	boxes::MathBox,
	delimiter,
	fraction::{STRUT_DEPTH, STRUT_HEIGHT},
	list,
};
use crate::{
	ast::{Array, ArrayKind, ColumnAlign},
	font::font,
};

/// Padding on each side of a matrix column (`\arraycolsep`, 5pt).
const ARRAY_COLSEP: f32 = 0.5;
/// Column gap of a script-style (`smallmatrix`) matrix (`\thickspace`, 5mu).
const SMALL_COLUMN_GAP: f32 = 5.0 / 18.0;
/// Gap between `cases` columns and between `align` pairs (`\quad`).
const QUAD: f32 = 1.0;
/// Extra space between rows of display environments (`\jot`, 3pt).
const JOT: f32 = 0.3;
/// Thickness of `|` column rules and `\hline` (`\arrayrulewidth`, 0.4pt).
const ARRAY_RULE: f32 = 0.04;

/// Typesets a grid met in style `st`.
pub(super) fn layout(grid: &Array<'_>, st: St, ctx: Ctx) -> MathBox {
	let cell_st = St::new(grid.style);
	let scale = cell_st.scale();
	let rows: Vec<Vec<MathBox>> = grid
		.rows
		.iter()
		.map(|row| {
			row.iter()
				.map(|cell| list::hlist(cell, cell_st, ctx))
				.collect()
		})
		.collect();
	let column_count = rows
		.iter()
		.map(Vec::len)
		.max()
		.unwrap_or(0)
		.max(grid.columns.len());

	let stretch = match grid.kind {
		ArrayKind::Cases => 1.2,
		ArrayKind::Substack => 0.5,
		ArrayKind::Matrix | ArrayKind::Align | ArrayKind::Gather => 1.0,
	};
	let row_gap = match grid.kind {
		ArrayKind::Align | ArrayKind::Gather => JOT,
		ArrayKind::Matrix | ArrayKind::Cases | ArrayKind::Substack => 0.0,
	};
	let strut = (STRUT_HEIGHT * stretch * scale, STRUT_DEPTH * stretch * scale);
	let extents: Vec<(f32, f32)> = rows
		.iter()
		.map(|row| {
			row.iter()
				.fold(strut, |(h, d), cell| (h.max(cell.height), d.max(cell.depth)))
		})
		.collect();
	let mut widths = vec![0.0_f32; column_count];
	for row in &rows {
		for (width, cell) in widths.iter_mut().zip(row) {
			*width = width.max(cell.width);
		}
	}

	// Horizontal positions.
	let rule = ARRAY_RULE;
	let has_vline = |i: usize| grid.vlines.get(i).copied().unwrap_or(false);
	let gap = |j: usize| match grid.kind {
		ArrayKind::Matrix if cell_st.is_script() => SMALL_COLUMN_GAP,
		ArrayKind::Matrix => 2.0 * ARRAY_COLSEP,
		ArrayKind::Cases => QUAD,
		ArrayKind::Align if j.is_multiple_of(2) => QUAD,
		ArrayKind::Align | ArrayKind::Gather | ArrayKind::Substack => 0.0,
	};
	let edge = |i: usize| {
		if has_vline(i) {
			rule + ARRAY_COLSEP
		} else {
			0.0
		}
	};
	let mut column_x = Vec::with_capacity(column_count);
	let mut vline_x = Vec::new();
	let mut x = edge(0);
	if has_vline(0) {
		vline_x.push(0.0);
	}
	for (j, width) in widths.iter().enumerate() {
		if j > 0 {
			let gap = gap(j);
			if has_vline(j) {
				vline_x.push(x + (gap - rule) / 2.0);
			}
			x += gap;
		}
		column_x.push(x);
		x += width;
	}
	if has_vline(column_count) {
		vline_x.push(x + ARRAY_COLSEP);
	}
	let total_width = x + edge(column_count);

	// Vertical positions from the top.
	let has_hline = |i: usize| grid.hlines.get(i).copied().unwrap_or(false);
	let mut hline_y = Vec::new();
	let mut baselines = Vec::with_capacity(rows.len());
	let mut y = 0.0;
	for (i, &(height, depth)) in extents.iter().enumerate() {
		if i > 0 {
			y += row_gap / 2.0;
		}
		if has_hline(i) {
			hline_y.push(y);
			y += rule;
		}
		baselines.push(y + height);
		y += height + depth;
		if i + 1 < extents.len() {
			y += row_gap / 2.0;
		}
	}
	if has_hline(rows.len()) {
		hline_y.push(y);
		y += rule;
	}
	let total_height = y;

	let axis = font().constants().axis_height * st.scale();
	let top = -(total_height / 2.0 + axis);
	let mut grid_box = MathBox {
		width:  total_width,
		height: total_height / 2.0 + axis,
		depth:  total_height / 2.0 - axis,
		items:  Vec::new(),
	};
	for (i, row) in rows.into_iter().enumerate() {
		for (j, cell) in row.into_iter().enumerate() {
			let slack = widths[j] - cell.width;
			let offset = match alignment(grid, j) {
				ColumnAlign::Left => 0.0,
				ColumnAlign::Center => slack / 2.0,
				ColumnAlign::Right => slack,
			};
			grid_box.place(cell, column_x[j] + offset, top + baselines[i]);
		}
	}
	for x in vline_x {
		grid_box.place(MathBox::rule(rule, 0.0, total_height, ctx.color), x, top);
	}
	for y in hline_y {
		grid_box.place(MathBox::rule(total_width, 0.0, rule, ctx.color), 0.0, top + y);
	}

	if grid.open.is_none() && grid.close.is_none() {
		return grid_box;
	}
	let size = delimiter::enclosing_size(grid_box.height, grid_box.depth, st);
	let mut out = delimiter::delimiter(grid.open, size, st, ctx.color);
	out.append(grid_box);
	out.append(delimiter::delimiter(grid.close, size, st, ctx.color));
	out
}

/// Alignment of column `j`: the spec (its last entry repeating), else right
/// / left pairs for `align`, else centered.
fn alignment(grid: &Array<'_>, j: usize) -> ColumnAlign {
	match grid.columns.get(j).or_else(|| grid.columns.last()) {
		Some(&align) => align,
		None if grid.kind == ArrayKind::Align => {
			if j.is_multiple_of(2) {
				ColumnAlign::Right
			} else {
				ColumnAlign::Left
			}
		},
		None if grid.kind == ArrayKind::Cases => ColumnAlign::Left,
		None => ColumnAlign::Center,
	}
}
