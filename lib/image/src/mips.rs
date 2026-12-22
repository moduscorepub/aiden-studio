//! Box-filtered mip pyramids over premultiplied pixels.
//!
//! Each level is `⌈w/2⌉ × ⌈h/2⌉` of the one above, never dropping below
//! half resolution. Every output pixel is the exact area average of the
//! source pixels its footprint covers: `2 × 2` pixels for even sides, and
//! fractional weights over up to three pixels per axis for odd ones, so an
//! odd side neither drops a column nor shifts the image. Averaging runs on
//! premultiplied values (so transparent pixels contribute no color) in the
//! stored sRGB encoding, which is what the GPU's linear filtering between
//! levels does too. A color channel never ends up above its alpha.
//!
//! The common case, both sides even, averages four pixels with two packed
//! 32-bit adds per pixel (two channels per add).

use aiden_color::{PremulRgba8, Rgba8, sampling::taps};

use crate::{Bitmap, PremulBitmap};

/// Every mip level below `bitmap`, largest first, down to `1 × 1`; empty
/// when `bitmap` is already `1 × 1`. The input itself is not copied in.
pub fn mips(bitmap: &PremulBitmap) -> Vec<PremulBitmap> {
	let _span = tracing::debug_span!("mips", width = bitmap.width, height = bitmap.height).entered();
	let mut levels: Vec<PremulBitmap> = Vec::new();
	loop {
		let above = levels.last().unwrap_or(bitmap);
		if above.width <= 1 && above.height <= 1 {
			return levels;
		}
		let next = halve(above);
		levels.push(next);
	}
}

/// The next mip level of `bitmap`: `⌈w/2⌉ × ⌈h/2⌉`, box filtered.
pub fn halve(bitmap: &PremulBitmap) -> PremulBitmap {
	halve_with(bitmap, |px| px)
}

/// The first mip level of a straight-alpha `bitmap`, premultiplied: equal
/// to `halve(&bitmap.clone().premultiply())` without the full-size
/// premultiplied copy, for viewers that keep the exact straight pixels.
pub fn halve_premul(bitmap: &Bitmap) -> PremulBitmap {
	halve_with(bitmap, Rgba8::premultiply)
}

/// Fit an upright bitmap in a square without upscaling, filtering only
/// premultiplied samples. After the cheap half steps each final footprint
/// spans at most three source pixels per axis.
pub fn fit(bitmap: Bitmap, side: u32) -> PremulBitmap {
	let (w, h) = (bitmap.width, bitmap.height);
	let long = w.max(h);
	if long <= side {
		return bitmap.premultiply();
	}
	// After k halvings the long edge is ceil(long / 2^k) <= 2 * side.
	// Thus each axis ceil(n / 2^k) <= 2 * ceil(n * side / long), even
	// for a one-pixel short edge: its final filter needs at most three taps.
	let scaled = |n| (u64::from(n) * u64::from(side)).div_ceil(u64::from(long)) as u32;
	let (dw, dh) = (scaled(w), scaled(h));
	if long.div_ceil(2) > side {
		let mut small = halve_premul(&bitmap);
		drop(bitmap);
		while small.width.max(small.height).div_ceil(2) > side {
			small = halve(&small);
		}
		if (small.width, small.height) == (dw, dh) {
			return small;
		}
		let pixels = filter_area(&small.pixels, [small.width, small.height, dw, dh], |px| px);
		return Bitmap { width: dw, height: dh, pixels };
	}
	if (w.div_ceil(2), h.div_ceil(2)) == (dw, dh) {
		return halve_premul(&bitmap);
	}
	let pixels = filter_area(&bitmap.pixels, [w, h, dw, dh], Rgba8::premultiply);
	Bitmap { width: dw, height: dh, pixels }
}

/// [`halve`] over pixels premultiplied by `load` as they are read.
fn halve_with<P: Copy>(bitmap: &Bitmap<P>, load: impl Fn(P) -> PremulRgba8 + Copy) -> PremulBitmap {
	let (w, h) = (bitmap.width, bitmap.height);
	if w == 0 || h == 0 {
		return Bitmap::default();
	}
	let (dw, dh) = (w.div_ceil(2), h.div_ceil(2));
	let pixels = if w.is_multiple_of(2) && h.is_multiple_of(2) {
		halve_even(&bitmap.pixels, w as usize, load)
	} else {
		filter_area(&bitmap.pixels, [w, h, dw, dh], load)
	};
	Bitmap { width: dw, height: dh, pixels }
}

/// Both sides even: each output is the rounded mean of a `2 × 2` block.
fn halve_even<P: Copy>(src: &[P], w: usize, load: impl Fn(P) -> PremulRgba8) -> Vec<PremulRgba8> {
	const LANES: u32 = 0x00ff_00ff;
	let mut out = Vec::with_capacity(src.len() / 4);
	for rows in src.chunks_exact(2 * w) {
		let (top, bottom) = rows.split_at(w);
		for (&[t0, t1], &[b0, b1]) in top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0) {
			let px = [t0, t1, b0, b1].map(|p| u32::from_le_bytes(load(p).0));
			// Channels 0 and 2 in one word, 1 and 3 in another: each 16-bit
			// lane sums four bytes (≤ 1020) with room to spare.
			let even = px.iter().map(|v| v & LANES).sum::<u32>() + 0x0002_0002;
			let odd = px.iter().map(|v| v >> 8 & LANES).sum::<u32>() + 0x0002_0002;
			let mean = (even >> 2 & LANES) | (odd >> 2 & LANES) << 8;
			out.push(PremulRgba8(mean.to_le_bytes()));
		}
	}
	out
}

/// Any sides: each output pixel is the weighted sum over its `≤ 3 × 3`
/// footprint.
#[expect(clippy::cast_possible_truncation, reason = "weighted means of bytes are bytes")]
fn filter_area<P: Copy>(
	src: &[P],
	[w, h, dw, dh]: [u32; 4],
	load: impl Fn(P) -> PremulRgba8,
) -> Vec<PremulRgba8> {
	let (columns, rows) = (taps(w, dw), taps(h, dh));
	let (w, last_x, last_y) = (w as usize, w as usize - 1, h as usize - 1);
	let mut out = Vec::with_capacity(dw as usize * dh as usize);
	for row in &rows {
		for column in &columns {
			let mut sum = [0u32; 4];
			for (dy, &wy) in row.weights.iter().enumerate().filter(|(_, wy)| **wy != 0) {
				let line = &src[(row.first + dy).min(last_y) * w..];
				for (dx, &wx) in column
					.weights
					.iter()
					.enumerate()
					.filter(|(_, wx)| **wx != 0)
				{
					let px = load(line[(column.first + dx).min(last_x)]).0;
					let weight = wx * wy;
					for (acc, channel) in sum.iter_mut().zip(px) {
						*acc += u32::from(channel) * weight;
					}
				}
			}
			out.push(PremulRgba8(sum.map(|acc| ((acc + 32_768) >> 16) as u8)));
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::exif::tests::Rng;

	fn bitmap(w: u32, h: u32, mut f: impl FnMut(u32, u32) -> [u8; 4]) -> PremulBitmap {
		let pixels = (0..h)
			.flat_map(|y| (0..w).map(move |x| (x, y)))
			.map(|(x, y)| PremulRgba8(f(x, y)))
			.collect();
		Bitmap { width: w, height: h, pixels }
	}

	#[test]
	fn levels_halve_rounding_up_down_to_one_pixel() {
		let sizes = |w, h| -> Vec<(u32, u32)> {
			mips(&bitmap(w, h, |_, _| [0; 4]))
				.iter()
				.map(|l| (l.width, l.height))
				.collect()
		};
		assert_eq!(sizes(8, 4), [(4, 2), (2, 1), (1, 1)]);
		assert_eq!(sizes(5, 3), [(3, 2), (2, 1), (1, 1)]);
		assert_eq!(sizes(1, 6), [(1, 3), (1, 2), (1, 1)]);
		assert!(sizes(1, 1).is_empty());
		for level in mips(&bitmap(37, 11, |_, _| [0; 4])) {
			assert_eq!(level.pixels.len(), (level.width * level.height) as usize);
		}
	}

	#[test]
	fn even_blocks_average_their_four_pixels() {
		let level = halve(&bitmap(2, 2, |x, y| {
			let v = [0, 100, 200, 255][(y * 2 + x) as usize];
			[v, v / 2, 0, 255]
		}));
		// (0 + 100 + 200 + 255) / 4 = 138.75, rounded.
		assert_eq!(level.pixels, [PremulRgba8([139, 69, 0, 255])]);
	}

	#[test]
	fn odd_sides_weigh_pixels_by_covered_area() {
		// Three columns into two: each output covers 1.5 source pixels.
		let level = halve(&bitmap(3, 1, |x, _| [[0, 90, 255][x as usize], 0, 0, 255]));
		assert_eq!((level.width, level.height), (2, 1));
		// ⅔·0 + ⅓·90 = 30; ⅓·90 + ⅔·255 = 200.
		assert_eq!(level.pixels.iter().map(|p| p.0[0]).collect::<Vec<_>>(), [30, 200]);
	}

	#[test]
	fn transparent_pixels_add_no_color() {
		let level = halve(&bitmap(2, 1, |x, _| if x == 0 { [200, 0, 0, 200] } else { [0; 4] }));
		assert_eq!(level.pixels, [PremulRgba8([100, 0, 0, 100])]);
	}

	#[test]
	fn random_images_keep_flat_areas_exact_and_color_under_alpha() {
		let mut rng = Rng(3);
		for _ in 0..200 {
			let (w, h) = (1 + rng.below(19) as u32, 1 + rng.below(19) as u32);
			let noise: Vec<PremulRgba8> = (0..w * h)
				.map(|_| {
					let a = rng.next() as u8;
					let c = |rng: &mut Rng| (rng.next() as u8).min(a);
					PremulRgba8([c(&mut rng), c(&mut rng), c(&mut rng), a])
				})
				.collect();
			for level in mips(&Bitmap { width: w, height: h, pixels: noise }) {
				assert!(
					level
						.pixels
						.iter()
						.all(|p| p.0[..3].iter().all(|&c| c <= p.0[3]))
				);
			}
			let flat = PremulRgba8([rng.next() as u8 / 2, 7, 0, 200]);
			for level in mips(&Bitmap { width: w, height: h, pixels: vec![flat; (w * h) as usize] }) {
				assert!(level.pixels.iter().all(|&p| p == flat), "{w}×{h}");
			}
		}
	}

	#[test]
	fn texture_mips_preserve_an_odd_premultiplied_edge() {
		use aiden_color::sampling::next_mip;

		let white = [255; 4];
		let transparent = [0; 4];
		let src = [transparent, transparent, white];
		let (size, level) = next_mip(&src, [3, 1]).unwrap();
		assert_eq!(size, [1, 1]);
		let [r, g, b, a] = level[0];
		assert!((84..=86).contains(&a));
		assert_eq!([r, g, b], [a; 3]);
	}

	#[test]
	fn even_fast_path_matches_the_general_filter() {
		let mut rng = Rng(11);
		let src = bitmap(6, 4, |_, _| {
			let a = rng.next() as u8;
			[a / 3, a / 2, a, a]
		});
		let general = filter_area(&src.pixels, [6, 4, 3, 2], |px| px);
		assert_eq!(halve(&src).pixels, general);
	}

	#[test]
	fn straight_input_halves_like_premultiplying_first() {
		let mut rng = Rng(5);
		for (w, h) in [(6, 4), (5, 3), (1, 7)] {
			let straight = Bitmap {
				width:  w,
				height: h,
				pixels: (0..w * h)
					.map(|_| Rgba8((rng.next() as u32).to_le_bytes()))
					.collect(),
			};
			assert_eq!(halve_premul(&straight), halve(&straight.clone().premultiply()));
		}
	}
}
