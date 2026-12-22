//! Block elements (U+2580–U+259F) and sextants (U+1FB00–U+1FB3B) painted
//! as parts of their cell instead of as font glyphs.
//!
//! A face draws a block to its own ascent and descent, not to the grid's
//! row, and few faces have sextants at all, so a fallback face draws them
//! smaller still: on a row taller than the face (line height 1.42) blocks
//! leave a gap to the next row and sextants leave gaps all round, so a QR
//! code printed with them (`npx expo start`) breaks into stripes a phone
//! cannot scan. Each block is cut from the cell itself (halves, eighths,
//! quadrants and the sextants' thirds) with every edge on device pixels,
//! so neighbours abut without seam or overlap and a sextant's columns meet
//! a half block's.

use aiden_ui::{PaintCx, color::Rgba, gfx};

/// A block element or sextant, as the parts of its cell it fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
	/// Columns `x.0..x.1` and rows `y.0..y.1` of the cell cut in eighths:
	/// the half, eighth and full blocks.
	Part { x: (u8, u8), y: (u8, u8) },
	/// The parts of the cell cut in two columns and `rows` rows that bit
	/// `row * 2 + col` of `bits` sets: quadrants (two rows) and sextants
	/// (three).
	Grid { rows: u8, bits: u8 },
	/// The whole cell in `quarters` fourths of the ink (░ ▒ ▓).
	Shade(u8),
}

/// The quadrants U+2596–U+259F (▖ ▗ ▘ ▙ ▚ ▛ ▜ ▝ ▞ ▟) as [`Shape::Grid`]
/// bits: upper left 1, upper right 2, lower left 4, lower right 8.
const QUADRANTS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];

/// The block `c` draws: a block element (U+2580–U+259F) or sextant
/// (U+1FB00–U+1FB3B), or `None` for any other character.
pub const fn shape(c: char) -> Option<Shape> {
	const fn part(x: (u8, u8), y: (u8, u8)) -> Shape {
		Shape::Part { x, y }
	}
	let n = c as u32;
	Some(match c {
		'\u{2580}' => part((0, 8), (0, 4)),
		// The lower one to eight eighths (▁ … █).
		'\u{2581}'..='\u{2588}' => part((0, 8), (8 - (n - 0x2580) as u8, 8)),
		// The left seven eighths to one eighth (▉ … ▏).
		'\u{2589}'..='\u{258f}' => part((0, (0x2590 - n) as u8), (0, 8)),
		'\u{2590}' => part((4, 8), (0, 8)),
		'\u{2591}'..='\u{2593}' => Shape::Shade((n - 0x2590) as u8),
		'\u{2594}' => part((0, 8), (0, 1)),
		'\u{2595}' => part((7, 8), (0, 8)),
		'\u{2596}'..='\u{259f}' => Shape::Grid { rows: 2, bits: QUADRANTS[(n - 0x2596) as usize] },
		'\u{1fb00}'..='\u{1fb3b}' => Shape::Grid { rows: 3, bits: sextant(n - 0x1fb00) },
		_ => return None,
	})
}

/// The [`Shape::Grid`] bits of sextant U+1FB00 + `i`. Unicode numbers the
/// sextants by these bits, skipping the four patterns that are characters
/// already: blank (space), ▌, ▐ and full (█).
const fn sextant(i: u32) -> u8 {
	let mut bits = i as u8 + 1;
	if bits >= 0b01_0101 {
		bits += 1;
	}
	if bits >= 0b10_1010 {
		bits += 1;
	}
	bits
}

/// Paints block `shape` into `rect` (the character's box on the grid) in
/// `ink`.
pub fn draw(cx: &mut PaintCx<'_>, shape: Shape, rect: gfx::Rect, scale: f32, ink: Rgba) {
	let ink = match shape {
		Shape::Shade(quarters) => ink.fade(f32::from(quarters) / 4.0),
		_ => ink,
	};
	let paint = gfx::Paint::Solid(ink);
	parts(shape, rect, scale, |part| {
		if !part.is_empty() {
			cx.scene.fill(part, gfx::Radii::ZERO, &paint);
		}
	});
}

/// Calls `fill` with the disjoint rects on device pixels that `shape`
/// covers of the cell `rect`; each run of grid rows with the same columns
/// set is one rect.
fn parts(shape: Shape, rect: gfx::Rect, scale: f32, mut fill: impl FnMut(gfx::Rect)) {
	// Fraction first, so ½ and 4⁄8 land on the same edge.
	let at = |start: f32, len: f32, i: u8, n: u8| {
		((start + len * (f32::from(i) / f32::from(n))) * scale).round() / scale
	};
	let between = |x0: f32, x1: f32, y0: f32, y1: f32| gfx::Rect::new(x0, y0, x1 - x0, y1 - y0);
	match shape {
		Shape::Part { x, y } => {
			// At least one device pixel, so ▁ or ▏ stays visible on a small
			// cell, growing away from the cell edge it sits on.
			let span = |start: f32, len: f32, (a, b): (u8, u8)| {
				let (lo, hi) = (at(start, len, a, 8), at(start, len, b, 8));
				let px = 1.0 / scale;
				if hi - lo >= px {
					(lo, hi)
				} else if a == 0 {
					(lo, lo + px)
				} else {
					(hi - px, hi)
				}
			};
			let ((x0, x1), (y0, y1)) = (span(rect.x, rect.w, x), span(rect.y, rect.h, y));
			fill(between(x0, x1, y0, y1));
		},
		Shape::Grid { rows, bits } => {
			let cols = [at(rect.x, rect.w, 0, 2), at(rect.x, rect.w, 1, 2), at(rect.x, rect.w, 2, 2)];
			let set = |row: u8| (bits >> (row * 2)) & 0b11;
			let mut row = 0;
			while row < rows {
				let mut end = row + 1;
				while end < rows && set(end) == set(row) {
					end += 1;
				}
				let (y0, y1) = (at(rect.y, rect.h, row, rows), at(rect.y, rect.h, end, rows));
				let (x0, x1) = match set(row) {
					0b01 => (cols[0], cols[1]),
					0b10 => (cols[1], cols[2]),
					0b11 => (cols[0], cols[2]),
					_ => (0.0, 0.0),
				};
				if x1 > x0 {
					fill(between(x0, x1, y0, y1));
				}
				row = end;
			}
		},
		Shape::Shade(_) => {
			let (x0, x1) = (at(rect.x, rect.w, 0, 1), at(rect.x, rect.w, 1, 1));
			let (y0, y1) = (at(rect.y, rect.h, 0, 1), at(rect.y, rect.h, 1, 1));
			fill(between(x0, x1, y0, y1));
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A cell off the device grid at scale 2, as a 14 px face at line
	/// height 1.42 lays it out.
	const CELL: gfx::Rect = gfx::Rect::new(3.3, 1.7, 8.4, 17.3);
	const SCALE: f32 = 2.0;

	/// How many times each device pixel of a 64×128 canvas is inked by
	/// `cells` (shapes over their rects).
	fn coverage(cells: &[(Shape, gfx::Rect)]) -> Vec<Vec<u8>> {
		let mut hits = vec![vec![0; 64]; 128];
		for &(shape, rect) in cells {
			parts(shape, rect, SCALE, |r| {
				for (y, row) in hits.iter_mut().enumerate() {
					for (x, n) in row.iter_mut().enumerate() {
						let (px, py) = ((x as f32 + 0.5) / SCALE, (y as f32 + 0.5) / SCALE);
						if r.x <= px && px < r.right() && r.y <= py && py < r.bottom() {
							*n += 1;
						}
					}
				}
			});
		}
		hits
	}

	/// Whether `c` inks the middle of sixth (`col`, `row`) of [`CELL`].
	fn inks(c: char, col: u8, row: u8) -> bool {
		let x = CELL.x + CELL.w * (f32::from(col) + 0.5) / 2.0;
		let y = CELL.y + CELL.h * (f32::from(row) + 0.5) / 3.0;
		coverage(&[(shape(c).unwrap(), CELL)])[(y * SCALE) as usize][(x * SCALE) as usize] > 0
	}

	/// The sixths `c` inks, numbered as Unicode names them (1 2 / 3 4 /
	/// 5 6).
	fn sixths(c: char) -> String {
		(0..6)
			.filter(|&i| inks(c, i % 2, i / 2))
			.map(|i| char::from(b'1' + i))
			.collect()
	}

	/// The table skips the patterns that are other characters; an
	/// off-by-one there shifts every sextant after it into its neighbour's
	/// pattern, which garbles a QR code without leaving a visible gap.
	#[test]
	fn sextants_fill_the_sixths_unicode_names() {
		assert_eq!(sixths('\u{1fb00}'), "1");
		assert_eq!(sixths('\u{1fb13}'), "35");
		assert_eq!(sixths('\u{1fb14}'), "235");
		assert_eq!(sixths('\u{1fb27}'), "146");
		assert_eq!(sixths('\u{1fb28}'), "1246");
		assert_eq!(sixths('\u{1fb3b}'), "23456");
		let mut seen: Vec<u8> = (0x1fb00..=0x1fb3b)
			.map(|cp| match shape(char::from_u32(cp).unwrap()) {
				Some(Shape::Grid { rows: 3, bits }) => bits,
				other => panic!("U+{cp:X}: {other:?}"),
			})
			.collect();
		seen.sort_unstable();
		seen.dedup();
		assert_eq!(seen.len(), 60);
		assert!(seen.iter().all(|&b| !matches!(b, 0 | 21 | 42 | 63)));
	}

	/// A block beside its complement fills its cell exactly once on a cell
	/// off the device grid: no gap between the sixths (the stripes a
	/// fallback face leaves) and no double-inked seam under a dim pen.
	#[test]
	fn a_block_and_its_complement_fill_the_cell_once() {
		let mut pairs: Vec<(Shape, Shape)> = [('▀', '▄'), ('▌', '▐'), ('▔', '▇'), ('▉', '▕')]
			.iter()
			.map(|&(a, b)| (shape(a).unwrap(), shape(b).unwrap()))
			.collect();
		for (rows, all) in [(2, 0b1111), (3, 0b11_1111)] {
			for bits in 0..=all {
				pairs.push((Shape::Grid { rows, bits }, Shape::Grid { rows, bits: all ^ bits }));
			}
		}
		let whole = coverage(&[(shape('█').unwrap(), CELL)]);
		for (a, b) in pairs {
			assert_eq!(coverage(&[(a, CELL), (b, CELL)]), whole, "{a:?} + {b:?}");
		}
		assert!(whole.iter().flatten().all(|&n| n <= 1));
	}

	/// The bug: a face's █ stops short of a row taller than it, so a QR
	/// code striped. Full blocks on a grid of such cells cover it whole.
	#[test]
	fn full_blocks_tile_the_grid_without_gaps() {
		let full = shape('█').unwrap();
		let cells: Vec<_> = (0..3)
			.flat_map(|row| {
				(0..3).map(move |col| {
					let at = CELL.origin()
						+ gfx::Vec2::new(col as f32, row as f32) * gfx::Vec2::from(CELL.size());
					(full, gfx::Rect::from_origin_size(at, CELL.size()))
				})
			})
			.collect();
		let hits = coverage(&cells);
		let px = |v: f32| (v * SCALE).round() as usize;
		let (x0, x1) = (px(CELL.x), px(CELL.x + 3.0 * CELL.w));
		let (y0, y1) = (px(CELL.y), px(CELL.y + 3.0 * CELL.h));
		for (y, row) in hits.iter().enumerate() {
			for (x, &n) in row.iter().enumerate() {
				let inside = (x0..x1).contains(&x) && (y0..y1).contains(&y);
				assert_eq!(n, u8::from(inside), "pixel ({x}, {y})");
			}
		}
	}
}
