//! Unicode placeholders: the `U+10EEEE` characters that stand in for an image
//! inside ordinary text, with the image and placement named by the cell's
//! colors and the row and column by combining diacritics.
//!
//! Scanning a row is pure decoding: the result tells a renderer which image,
//! which virtual placement and which part of the source to draw for every run
//! of placeholder cells. See [`placeholders_in_row`].

use crate::cell::{Color, Line};

/// The codepoint a cell must hold to be a placeholder for an image.
pub const PLACEHOLDER_CHAR: char = '\u{10EEEE}';

/// The row and column numbers of placeholder diacritics: each entry is the
/// first codepoint of a run of consecutive diacritics and the number it stands
/// for (297 characters in all).
#[rustfmt::skip]
const DIACRITIC_RANGES: &[(u32, u32, u32)] = &[
	(0x0305, 0x0306, 1), (0x030d, 0x030f, 2), (0x0310, 0x0311, 4),
	(0x0312, 0x0313, 5), (0x033d, 0x0340, 6), (0x0346, 0x0347, 9),
	(0x034a, 0x034d, 10), (0x0350, 0x0353, 13), (0x0357, 0x0358, 16),
	(0x035b, 0x035c, 17), (0x0363, 0x0370, 18), (0x0483, 0x0488, 31),
	(0x0592, 0x0596, 36), (0x0597, 0x059a, 40), (0x059c, 0x05a2, 43),
	(0x05a8, 0x05aa, 49), (0x05ab, 0x05ad, 51), (0x05af, 0x05b0, 53),
	(0x05c4, 0x05c5, 54), (0x0610, 0x0618, 55), (0x0657, 0x065c, 63),
	(0x065d, 0x065f, 68), (0x06d6, 0x06dd, 70), (0x06df, 0x06e3, 77),
	(0x06e4, 0x06e5, 81), (0x06e7, 0x06e9, 82), (0x06eb, 0x06ed, 84),
	(0x0730, 0x0731, 86), (0x0732, 0x0734, 87), (0x0735, 0x0737, 89),
	(0x073a, 0x073b, 91), (0x073d, 0x073e, 92), (0x073f, 0x0742, 93),
	(0x0743, 0x0744, 96), (0x0745, 0x0746, 97), (0x0747, 0x0748, 98),
	(0x0749, 0x074b, 99), (0x07eb, 0x07f2, 101), (0x07f3, 0x07f4, 108),
	(0x0816, 0x081a, 109), (0x081b, 0x0824, 113), (0x0825, 0x0828, 122),
	(0x0829, 0x082e, 125), (0x0951, 0x0952, 130), (0x0953, 0x0955, 131),
	(0x0f82, 0x0f84, 133), (0x0f86, 0x0f88, 135), (0x135d, 0x1360, 137),
	(0x17dd, 0x17de, 140), (0x193a, 0x193b, 141), (0x1a17, 0x1a18, 142),
	(0x1a75, 0x1a7d, 143), (0x1b6b, 0x1b6c, 151), (0x1b6d, 0x1b74, 152),
	(0x1cd0, 0x1cd3, 159), (0x1cda, 0x1cdc, 162), (0x1ce0, 0x1ce1, 164),
	(0x1dc0, 0x1dc2, 165), (0x1dc3, 0x1dca, 167), (0x1dcb, 0x1dcd, 174),
	(0x1dd1, 0x1de7, 176), (0x1dfe, 0x1dff, 198), (0x20d0, 0x20d2, 199),
	(0x20d4, 0x20d8, 201), (0x20db, 0x20dd, 205), (0x20e1, 0x20e2, 207),
	(0x20e7, 0x20e8, 208), (0x20e9, 0x20ea, 209), (0x20f0, 0x20f1, 210),
	(0x2cef, 0x2cf2, 211), (0x2de0, 0x2e00, 214), (0xa66f, 0xa670, 246),
	(0xa67c, 0xa67e, 247), (0xa6f0, 0xa6f2, 249), (0xa8e0, 0xa8f2, 251),
	(0xaab0, 0xaab1, 269), (0xaab2, 0xaab4, 270), (0xaab7, 0xaab9, 272),
	(0xaabe, 0xaac0, 274), (0xaac1, 0xaac2, 276), (0xfe20, 0xfe27, 277),
	(0x10a0f, 0x10a10, 284), (0x10a38, 0x10a39, 285), (0x1d185, 0x1d18a, 286),
	(0x1d1aa, 0x1d1ae, 291), (0x1d242, 0x1d245, 295),
];

/// The number a diacritic stands for, 1 for the first one; 0 when the character
/// is not one of the row/column diacritics (which is also how kitty reads "the
/// value was not specified").
#[must_use]
pub const fn diacritic_number(c: char) -> u32 {
	let code = c as u32;
	let mut low = 0;
	let mut high = DIACRITIC_RANGES.len();
	while low < high {
		let mid = usize::midpoint(low, high);
		let (start, end, first) = DIACRITIC_RANGES[mid];
		if code < start {
			high = mid;
		} else if code >= end {
			low = mid + 1;
		} else {
			return code - start + first;
		}
	}
	0
}

/// The 24-bit value a cell's color encodes: the image id for a foreground color
/// and the placement id for an underline color.
///
/// An 8-bit color names a value below 256, a 24-bit color the full value, and
/// the default color names zero.
#[must_use]
pub const fn color_to_id(color: Color) -> u32 {
	match color {
		Color::Default => 0,
		Color::Indexed(index) => index as u32,
		Color::Rgb(rgb) => rgb.to_u32(),
	}
}

/// A run of cells that together display one row of one image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceholderSpan {
	/// The id of the image to display, from the foreground color (0 when the
	/// placeholder names the image that was transmitted without an id).
	pub image_id:     u32,
	/// The id of the virtual placement to use, from the underline color; 0
	/// means any virtual placement of the image.
	pub placement_id: u32,
	/// The first cell of the run.
	pub start_col:    u32,
	/// How many cells the run covers.
	pub len:          u32,
	/// The column of the source image shown at `start_col`, 0-based.
	pub src_col:      u32,
	/// The row of the source image shown, 0-based.
	pub src_row:      u32,
}

/// What a placeholder cell says, with 1-based values and 0 meaning "not
/// specified" exactly as kitty tracks it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CellValues {
	image_id_low24: u32,
	placement_id:   u32,
	image_id_high8: u32,
	row:            u32,
	col:            u32,
}

/// Decode a row of cells into the runs of Unicode placeholders in it.
///
/// Row, column and most significant image id byte may be left out; a cell then
/// inherits them from the placeholder cell to its left, which is what lets a
/// client draw a whole row of an image by emitting one row diacritic.
#[must_use]
pub fn placeholders_in_row(line: &Line) -> Vec<PlaceholderSpan> {
	let cells = line.cells();
	let mut spans = Vec::new();
	let mut run_length = 0u32;
	let mut previous = CellValues::default();
	for (index, cell) in cells.iter().enumerate() {
		let mut current = CellValues::default();
		if cell.ch() == PLACEHOLDER_CHAR {
			let pen = cell.pen();
			current.image_id_low24 = color_to_id(pen.fg);
			current.placement_id = color_to_id(pen.underline_color);
			if let Some(extra) = line.extra(index) {
				for (position, mark) in extra.chars().take(3).enumerate() {
					let number = diacritic_number(mark);
					if number == 0 {
						continue;
					}
					match position {
						0 => current.row = number,
						1 => current.col = number,
						_ => current.image_id_high8 = number,
					}
				}
			}
		}
		let continues = run_length > 0
			&& current.image_id_low24 == previous.image_id_low24
			&& current.placement_id == previous.placement_id
			&& (current.row == 0 || current.row == previous.row)
			&& (current.col == 0 || current.col == previous.col + 1)
			&& (current.image_id_high8 == 0 || current.image_id_high8 == previous.image_id_high8);
		if continues {
			run_length += 1;
			current.row = previous.row.max(1);
			current.col = previous.col + 1;
			current.image_id_high8 = previous.image_id_high8.max(1);
		} else {
			if run_length > 0 {
				spans.push(span(&previous, index as u32 - run_length, run_length));
			}
			if cell.ch() == PLACEHOLDER_CHAR {
				run_length = 1;
				current.col = current.col.max(1);
				current.row = current.row.max(1);
				current.image_id_high8 = current.image_id_high8.max(1);
			} else {
				run_length = 0;
			}
		}
		previous = current;
	}
	if run_length > 0 {
		spans.push(span(&previous, cells.len() as u32 - run_length, run_length));
	}
	spans
}

/// Turn the state of the last cell of a run into the span describing it.
const fn span(values: &CellValues, start_col: u32, len: u32) -> PlaceholderSpan {
	PlaceholderSpan {
		// Inside a run the high byte, the row and the column are always at
		// least one and never below the run length, so these cannot underflow.
		image_id: values.image_id_low24 | values.image_id_high8.saturating_sub(1) << 24,
		placement_id: values.placement_id,
		start_col,
		len,
		src_col: values.col.saturating_sub(len),
		src_row: values.row.saturating_sub(1),
	}
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgb8;

	use super::*;
	use crate::cell::{Cell, Pen, Style};

	fn placeholder(fg: Color, underline: Color, marks: &str) -> (Cell, &str) {
		let pen = Pen { fg, underline_color: underline, ..Pen::default() };
		(Cell::text(PLACEHOLDER_CHAR, Style::new(&pen), 0), marks)
	}

	/// A row of `cells`, each with its diacritics.
	fn row(cells: &[(Cell, &str)]) -> Line {
		let mut line = Line::from_cells(cells.iter().map(|&(cell, _)| cell).collect());
		for (col, &(_, marks)) in cells.iter().enumerate() {
			line.set_extra(col, Some(marks));
		}
		line
	}

	#[test]
	fn diacritics_map_to_their_numbers() {
		assert_eq!(diacritic_number('\u{0305}'), 1);
		assert_eq!(diacritic_number('\u{030d}'), 2);
		assert_eq!(diacritic_number('\u{030e}'), 3);
		assert_eq!(diacritic_number('\u{0310}'), 4);
		assert_eq!(diacritic_number('\u{059c}'), 43);
		assert_eq!(diacritic_number('\u{036f}'), 30);
		assert_eq!(diacritic_number('\u{1d244}'), 297);
		// The characters just outside the table stand for nothing.
		assert_eq!(diacritic_number('\u{0304}'), 0);
		assert_eq!(diacritic_number('\u{1d245}'), 0);
		assert_eq!(diacritic_number('\u{1d246}'), 0);
		assert_eq!(diacritic_number('A'), 0);
	}

	#[test]
	fn colors_encode_ids() {
		assert_eq!(color_to_id(Color::Default), 0);
		assert_eq!(color_to_id(Color::Indexed(42)), 42);
		assert_eq!(color_to_id(Color::Indexed(255)), 255);
		assert_eq!(color_to_id(Color::Rgb(Rgb8::new(0, 0, 42))), 42);
		assert_eq!(color_to_id(Color::Rgb(Rgb8::new(42, 43, 44))), (42 << 16) + (43 << 8) + 44);
		assert_eq!(color_to_id(Color::Rgb(Rgb8::new(255, 255, 255))), 0xffffff);
	}

	#[test]
	fn a_row_of_placeholders_decodes_to_runs() {
		// Two contiguous cells, then a cell that restarts the column numbering
		// and a cell showing a column further along: they cannot be merged.
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{30d}"),
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{30e}"),
		];
		let spans = placeholders_in_row(&row(&cells));
		assert_eq!(spans, vec![
			PlaceholderSpan {
				image_id:     42,
				placement_id: 0,
				start_col:    0,
				len:          2,
				src_col:      0,
				src_row:      0,
			},
			PlaceholderSpan {
				image_id:     42,
				placement_id: 0,
				start_col:    2,
				len:          1,
				src_col:      0,
				src_row:      0,
			},
			PlaceholderSpan {
				image_id:     42,
				placement_id: 0,
				start_col:    3,
				len:          1,
				src_col:      2,
				src_row:      0,
			},
		]);
	}

	#[test]
	fn missing_row_and_column_are_inherited() {
		// Only the row diacritic on the first cell, the rest of the row follows.
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}"),
			placeholder(Color::Indexed(42), Color::Default, ""),
			placeholder(Color::Indexed(42), Color::Default, ""),
			placeholder(Color::Indexed(42), Color::Default, ""),
		];
		assert_eq!(placeholders_in_row(&row(&cells)), vec![PlaceholderSpan {
			image_id:     42,
			placement_id: 0,
			start_col:    0,
			len:          4,
			src_col:      0,
			src_row:      0,
		}]);
		// The second row only names its row, all columns are inherited.
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{30d}"),
			placeholder(Color::Indexed(42), Color::Default, ""),
		];
		assert_eq!(placeholders_in_row(&row(&cells)), vec![PlaceholderSpan {
			image_id:     42,
			placement_id: 0,
			start_col:    0,
			len:          2,
			src_col:      0,
			src_row:      1,
		}]);
		// An explicit row and column that continue the run keep it going.
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{30d}"),
		];
		assert_eq!(placeholders_in_row(&row(&cells)), vec![PlaceholderSpan {
			image_id:     42,
			placement_id: 0,
			start_col:    0,
			len:          2,
			src_col:      0,
			src_row:      0,
		}]);
	}

	#[test]
	fn a_row_specification_starts_a_new_run() {
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			placeholder(Color::Indexed(42), Color::Default, "\u{30d}\u{305}"),
		];
		let spans = placeholders_in_row(&row(&cells));
		assert_eq!(spans.len(), 2);
		assert_eq!((spans[0].start_col, spans[0].src_row), (0, 0));
		assert_eq!((spans[1].start_col, spans[1].src_row, spans[1].src_col), (1, 1, 0));
	}

	#[test]
	fn other_colors_break_the_run() {
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			placeholder(Color::Indexed(43), Color::Default, "\u{305}\u{30d}"),
		];
		let spans = placeholders_in_row(&row(&cells));
		assert_eq!(spans.len(), 2);
		assert_eq!(spans[0].image_id, 42);
		assert_eq!(spans[1].image_id, 43);
	}

	#[test]
	fn non_placeholder_cells_break_runs() {
		let blank = (Cell::text('x', Style::DEFAULT, 0), "");
		let cells = [
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}"),
			blank,
			placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{30e}"),
		];
		let spans = placeholders_in_row(&row(&cells));
		assert_eq!(spans.len(), 2);
		assert_eq!((spans[0].start_col, spans[0].len, spans[0].src_col), (0, 1, 0));
		assert_eq!((spans[1].start_col, spans[1].len, spans[1].src_col), (2, 1, 2));
	}

	#[test]
	fn the_third_diacritic_names_the_high_byte() {
		// 2 << 24 + 42, exactly the encoding the protocol documents.
		let cells = [placeholder(Color::Indexed(42), Color::Default, "\u{305}\u{305}\u{30e}")];
		let spans = placeholders_in_row(&row(&cells));
		assert_eq!(spans[0].image_id, 42 + (2 << 24));
		// An explicit zero byte is allowed too.
		let cells =
			[placeholder(Color::Rgb(Rgb8::new(0, 0, 42)), Color::Default, "\u{305}\u{305}\u{305}")];
		assert_eq!(placeholders_in_row(&row(&cells))[0].image_id, 42);
	}

	#[test]
	fn the_underline_color_names_the_placement() {
		let cells = [placeholder(Color::Indexed(42), Color::Indexed(7), "\u{305}\u{305}")];
		assert_eq!(placeholders_in_row(&row(&cells))[0].placement_id, 7);
		let cells = [placeholder(
			Color::Rgb(Rgb8::new(1, 2, 3)),
			Color::Rgb(Rgb8::new(4, 5, 6)),
			"\u{305}\u{305}",
		)];
		let span = placeholders_in_row(&row(&cells))[0];
		assert_eq!(span.image_id, (1 << 16) + (2 << 8) + 3);
		assert_eq!(span.placement_id, (4 << 16) + (5 << 8) + 6);
	}

	#[test]
	fn placeholders_without_diacritics_still_name_the_first_cell() {
		let cells = [placeholder(Color::Indexed(1), Color::Default, "")];
		let span = placeholders_in_row(&row(&cells))[0];
		assert_eq!((span.src_row, span.src_col, span.len), (0, 0, 1));
		// An 8-bit placeholder without the third diacritic names an id below 256.
		let cells = [placeholder(Color::Indexed(200), Color::Default, "")];
		assert_eq!(placeholders_in_row(&row(&cells))[0].image_id, 200);
	}

	#[test]
	fn a_row_without_placeholders_yields_nothing() {
		assert!(placeholders_in_row(&Line::default()).is_empty());
		let cell = (Cell::text('a', Style::DEFAULT, 0), "");
		assert!(placeholders_in_row(&row(&[cell])).is_empty());
	}
}
