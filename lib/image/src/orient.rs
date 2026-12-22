//! EXIF orientation: the eight ways a camera may store an image relative to
//! how it should be shown, and the pixel shuffles that undo them.
//!
//! Flips run in place. The four orientations that swap the axes write a new
//! buffer in 64 × 64 blocks, so both the reads and the writes stay within a
//! few cache lines of each other on a 24 MP photo.

use crate::{Bitmap, PixelRect};

/// How the stored pixels map onto the displayed image (EXIF tag 0x0112).
///
/// Each variant names what the viewer does to the stored image to show it
/// upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
	/// Shown as stored (1).
	#[default]
	Normal,
	/// Mirrored left to right (2).
	FlipHorizontal,
	/// Rotated 180° (3).
	Rotate180,
	/// Mirrored top to bottom (4).
	FlipVertical,
	/// Mirrored across the top-left to bottom-right diagonal (5).
	Transpose,
	/// Rotated 90° clockwise (6).
	Rotate90,
	/// Mirrored across the top-right to bottom-left diagonal (7).
	Transverse,
	/// Rotated 90° counterclockwise (8).
	Rotate270,
}

impl Orientation {
	/// The orientation of an EXIF value (`1..=8`); `None` for any other.
	pub const fn from_exif(value: u16) -> Option<Self> {
		Some(match value {
			1 => Self::Normal,
			2 => Self::FlipHorizontal,
			3 => Self::Rotate180,
			4 => Self::FlipVertical,
			5 => Self::Transpose,
			6 => Self::Rotate90,
			7 => Self::Transverse,
			8 => Self::Rotate270,
			_ => return None,
		})
	}

	/// Whether showing the image upright swaps its width and height.
	pub const fn swaps_axes(self) -> bool {
		matches!(self, Self::Transpose | Self::Rotate90 | Self::Transverse | Self::Rotate270)
	}

	/// The displayed size of a stored `width × height` image.
	pub const fn display_size(self, width: u32, height: u32) -> (u32, u32) {
		if self.swaps_axes() {
			(height, width)
		} else {
			(width, height)
		}
	}

	/// A short description for metadata panels.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Normal => "Normal",
			Self::FlipHorizontal => "Mirrored horizontally",
			Self::Rotate180 => "Rotated 180°",
			Self::FlipVertical => "Mirrored vertically",
			Self::Transpose => "Mirrored, rotated 90° counterclockwise",
			Self::Rotate90 => "Rotated 90° clockwise",
			Self::Transverse => "Mirrored, rotated 90° clockwise",
			Self::Rotate270 => "Rotated 90° counterclockwise",
		}
	}

	/// Where the stored pixel `(x, y)` of a `width × height` image lands
	/// when shown upright.
	pub(crate) const fn map(self, x: u32, y: u32, width: u32, height: u32) -> (u32, u32) {
		let (right, bottom) = (width - 1 - x, height - 1 - y);
		match self {
			Self::Normal => (x, y),
			Self::FlipHorizontal => (right, y),
			Self::Rotate180 => (right, bottom),
			Self::FlipVertical => (x, bottom),
			Self::Transpose => (y, x),
			Self::Rotate90 => (bottom, x),
			Self::Transverse => (bottom, right),
			Self::Rotate270 => (y, right),
		}
	}

	/// Where the stored region `rect` of a `width × height` image lands when
	/// shown upright.
	pub(crate) fn map_rect(self, rect: PixelRect, width: u32, height: u32) -> PixelRect {
		if rect.is_empty() {
			return rect;
		}
		let (ax, ay) = self.map(rect.x, rect.y, width, height);
		let (bx, by) = self.map(rect.x + rect.width - 1, rect.y + rect.height - 1, width, height);
		PixelRect::new(ax.min(bx), ay.min(by), ax.abs_diff(bx) + 1, ay.abs_diff(by) + 1)
	}
}

/// `bitmap` shown upright under `orientation`.
pub fn orient<P: Copy>(mut bitmap: Bitmap<P>, orientation: Orientation) -> Bitmap<P> {
	let (w, h) = (bitmap.width as usize, bitmap.height as usize);
	if w == 0 || h == 0 {
		return bitmap;
	}
	match orientation {
		Orientation::Normal => bitmap,
		Orientation::FlipHorizontal => {
			bitmap.pixels.chunks_exact_mut(w).for_each(<[P]>::reverse);
			bitmap
		},
		Orientation::Rotate180 => {
			bitmap.pixels.reverse();
			bitmap
		},
		Orientation::FlipVertical => {
			let (mut top, mut bottom) = (0, h - 1);
			while top < bottom {
				let (upper, lower) = bitmap.pixels.split_at_mut(bottom * w);
				upper[top * w..(top + 1) * w].swap_with_slice(&mut lower[..w]);
				top += 1;
				bottom -= 1;
			}
			bitmap
		},
		Orientation::Transpose
		| Orientation::Rotate90
		| Orientation::Transverse
		| Orientation::Rotate270 => {
			let pixels = swap_axes(&bitmap.pixels, w, h, orientation);
			Bitmap { width: bitmap.height, height: bitmap.width, pixels }
		},
	}
}

/// The `h × w` output of an axis-swapping `orientation` over the `w × h`
/// `src`, written in square blocks.
fn swap_axes<P: Copy>(src: &[P], w: usize, h: usize, orientation: Orientation) -> Vec<P> {
	const BLOCK: usize = 64;
	// Output is `h` wide and `w` tall; output (x, y) reads stored (sx, sy).
	let source = |x: usize, y: usize| -> usize {
		let (sx, sy) = match orientation {
			Orientation::Transpose => (y, x),
			Orientation::Rotate90 => (y, h - 1 - x),
			Orientation::Transverse => (w - 1 - y, h - 1 - x),
			_ => (w - 1 - y, x),
		};
		sy * w + sx
	};
	let (ow, oh) = (h, w);
	let mut out = Vec::with_capacity(ow * oh);
	let spare = out.spare_capacity_mut();
	for by in (0..oh).step_by(BLOCK) {
		for bx in (0..ow).step_by(BLOCK) {
			for y in by..(by + BLOCK).min(oh) {
				for x in bx..(bx + BLOCK).min(ow) {
					spare[y * ow + x].write(src[source(x, y)]);
				}
			}
		}
	}
	// SAFETY: the blocks tile `0..ow × 0..oh`, so every slot was written.
	unsafe { out.set_len(ow * oh) };
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	const ALL: [Orientation; 8] = [
		Orientation::Normal,
		Orientation::FlipHorizontal,
		Orientation::Rotate180,
		Orientation::FlipVertical,
		Orientation::Transpose,
		Orientation::Rotate90,
		Orientation::Transverse,
		Orientation::Rotate270,
	];

	/// A `w × h` bitmap whose pixels are their stored `(x, y)`.
	fn coords(w: u32, h: u32) -> Bitmap<(u32, u32)> {
		let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).collect();
		Bitmap { width: w, height: h, pixels }
	}

	#[test]
	fn every_orientation_moves_each_pixel_where_exif_says() {
		// Sizes both sides of the 64 px block, odd and even.
		for (w, h) in [(1, 1), (2, 3), (5, 4), (70, 3), (3, 130)] {
			for o in ALL {
				let shown = orient(coords(w, h), o);
				assert_eq!((shown.width, shown.height), o.display_size(w, h), "{o:?}");
				for y in 0..h {
					for x in 0..w {
						let (dx, dy) = o.map(x, y, w, h);
						assert_eq!(shown.pixel(dx, dy), (x, y), "{o:?} {w}×{h}");
					}
				}
			}
		}
	}

	#[test]
	fn rotation_six_turns_the_top_row_into_the_right_column() {
		// Stored 2×1 [A B] shown rotated 90° clockwise: A above B, 1 wide.
		let shown =
			orient(Bitmap { width: 2, height: 1, pixels: vec!['A', 'B'] }, Orientation::Rotate90);
		assert_eq!((shown.width, shown.height, shown.pixels), (1, 2, vec!['A', 'B']));
		let shown =
			orient(Bitmap { width: 2, height: 1, pixels: vec!['A', 'B'] }, Orientation::Rotate270);
		assert_eq!(shown.pixels, ['B', 'A']);
	}

	#[test]
	fn mapped_rects_cover_the_mapped_pixels() {
		let (w, h) = (7, 5);
		let rect = PixelRect::new(1, 2, 3, 2);
		for o in ALL {
			let mapped = o.map_rect(rect, w, h);
			assert_eq!(mapped.width * mapped.height, rect.width * rect.height);
			for y in rect.y..rect.y + rect.height {
				for x in rect.x..rect.x + rect.width {
					let (dx, dy) = o.map(x, y, w, h);
					assert!(dx >= mapped.x && dx < mapped.x + mapped.width, "{o:?}");
					assert!(dy >= mapped.y && dy < mapped.y + mapped.height, "{o:?}");
				}
			}
		}
	}

	#[test]
	fn exif_values_outside_one_to_eight_are_rejected() {
		assert_eq!(Orientation::from_exif(0), None);
		assert_eq!(Orientation::from_exif(9), None);
		assert_eq!(Orientation::from_exif(6), Some(Orientation::Rotate90));
	}
}
