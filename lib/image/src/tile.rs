//! Splitting images larger than a GPU texture into tiles.
//!
//! Tiles abut without overlap. With nearest sampling (zoom ≥ 100%) the
//! seams are invisible; with linear sampling a tile's edge texels clamp
//! instead of blending into the neighbor, a sub-pixel difference only at
//! minified zooms, where viewers draw a mip level (usually one texture)
//! instead.

use crate::{Bitmap, PixelRect};

/// One tile of a larger image.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tile<P = aiden_color::Rgba8> {
	/// Left edge in the full image, in px.
	pub x:      u32,
	/// Top edge in the full image, in px.
	pub y:      u32,
	/// The tile's pixels.
	pub bitmap: Bitmap<P>,
}

/// `bitmap` cut into tiles of at most `max × max` px (`max` of at least 1),
/// row by row. An image that already fits comes back as its only tile,
/// moved, not copied.
pub fn tile<P: Copy>(bitmap: Bitmap<P>, max: u32) -> Vec<Tile<P>> {
	let max = max.max(1);
	if bitmap.width <= max && bitmap.height <= max {
		return vec![Tile { x: 0, y: 0, bitmap }];
	}
	let mut tiles = Vec::with_capacity(
		bitmap.width.div_ceil(max) as usize * bitmap.height.div_ceil(max) as usize,
	);
	for y in (0..bitmap.height).step_by(max as usize) {
		for x in (0..bitmap.width).step_by(max as usize) {
			tiles.push(Tile { x, y, bitmap: bitmap.crop(PixelRect::new(x, y, max, max)) });
		}
	}
	tiles
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tiles_cover_the_image_exactly_once() {
		let (w, h) = (10, 7);
		let image = Bitmap { width: w, height: h, pixels: (0..w * h).collect::<Vec<u32>>() };
		let tiles = tile(image.clone(), 4);
		let origins: Vec<_> = tiles
			.iter()
			.map(|t| (t.x, t.y, t.bitmap.width, t.bitmap.height))
			.collect();
		assert_eq!(origins, [
			(0, 0, 4, 4),
			(4, 0, 4, 4),
			(8, 0, 2, 4),
			(0, 4, 4, 3),
			(4, 4, 4, 3),
			(8, 4, 2, 3)
		]);
		let mut seen = vec![0; (w * h) as usize];
		for t in &tiles {
			for y in 0..t.bitmap.height {
				for x in 0..t.bitmap.width {
					let value = t.bitmap.pixel(x, y);
					assert_eq!(value, image.pixel(t.x + x, t.y + y));
					seen[value as usize] += 1;
				}
			}
		}
		assert!(seen.iter().all(|&n| n == 1));
	}

	#[test]
	fn an_image_that_fits_is_moved_whole() {
		let image = Bitmap { width: 4, height: 4, pixels: vec![1u8; 16] };
		let buffer = image.pixels.as_ptr();
		let tiles = tile(image, 4);
		assert_eq!(tiles.len(), 1);
		assert_eq!(tiles[0].bitmap.pixels.as_ptr(), buffer);
	}
}
