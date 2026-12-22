//! Area (box) filtering a frame down to fit a viewer ([`Scaler`]).
//!
//! Each frame pixel averages the display pixels it covers, weighted by how
//! much of each it covers, so non-integer ratios stay sharp and flat areas
//! keep their exact color. Weights are fixed point and add up exactly per
//! pixel; a partial update recomputes every frame pixel the changed display
//! pixels touch ([`Scaler::expand`]), which makes it equal to a full one.

use crate::Rect;

/// Fixed-point one: each frame pixel's weights per axis add up to it.
const ONE: u32 = 1 << 12;

/// Scales `src` display px down to `dst` frame px (each side no larger).
#[derive(Debug)]
pub struct Scaler {
	/// Display size.
	src: [u32; 2],
	/// Frame size.
	dst: [u32; 2],
	/// Columns.
	x:   Axis,
	/// Rows.
	y:   Axis,
}

/// One axis's filter: which source pixels each destination pixel covers and
/// how much.
#[derive(Debug)]
struct Axis {
	/// Source pixels.
	n:       u32,
	/// Destination pixels.
	m:       u32,
	/// Each destination pixel's first source pixel.
	first:   Vec<u32>,
	/// Where each destination pixel's weights start in `weights` (one more
	/// entry than pixels).
	offsets: Vec<u32>,
	/// Weights of consecutive source pixels from `first`, adding up to
	/// [`ONE`] per destination pixel.
	weights: Vec<u16>,
}

impl Axis {
	/// `n` source pixels onto `m` (`0 < m <= n`).
	fn new(n: u32, m: u32) -> Self {
		let (n64, m64) = (u64::from(n), u64::from(m));
		let mut axis = Self {
			n,
			m,
			first: Vec::with_capacity(m as usize),
			offsets: Vec::with_capacity(m as usize + 1),
			weights: Vec::new(),
		};
		axis.offsets.push(0);
		for i in 0..m64 {
			// Destination pixel i covers source [i·n/m, (i+1)·n/m): in units
			// of 1/m source px, [i·n, (i+1)·n), against source j's [j·m,
			// (j+1)·m).
			let (lo, hi) = (i * n64, (i + 1) * n64);
			let (j0, j1) = (lo / m64, hi.div_ceil(m64));
			// Each weight is the step of the rounded running coverage, so
			// they add up to exactly ONE (all n units) and flat colors stay
			// exact.
			let (mut covered, mut rounded) = (0, 0);
			for j in j0..j1 {
				covered += hi.min((j + 1) * m64) - lo.max(j * m64);
				let next = (covered * u64::from(ONE) + n64 / 2) / n64;
				axis.weights.push((next - rounded) as u16);
				rounded = next;
			}
			axis.first.push(j0 as u32);
			axis.offsets.push(axis.weights.len() as u32);
		}
		axis
	}

	/// Destination pixel `i`'s first source pixel and weights.
	fn taps(&self, i: u32) -> (usize, &[u16]) {
		let i = i as usize;
		let weights = &self.weights[self.offsets[i] as usize..self.offsets[i + 1] as usize];
		(self.first[i] as usize, weights)
	}

	/// The destination pixels source `[lo, hi)` contributes to.
	fn expand(&self, lo: u32, hi: u32) -> (u32, u32) {
		let (n, m) = (u64::from(self.n), u64::from(self.m));
		let first = u64::from(lo) * m / n;
		let end = (u64::from(hi) * m).div_ceil(n);
		(first as u32, end.min(m) as u32)
	}
}

impl Scaler {
	/// A filter from `src` to `dst` (each side positive and no larger).
	pub fn new(src: [u32; 2], dst: [u32; 2]) -> Self {
		debug_assert!(dst[0] > 0 && dst[1] > 0 && dst[0] <= src[0] && dst[1] <= src[1]);
		Self { src, dst, x: Axis::new(src[0], dst[0]), y: Axis::new(src[1], dst[1]) }
	}

	/// Whether it scales `src` to `dst`.
	pub fn fits(&self, src: [u32; 2], dst: [u32; 2]) -> bool {
		self.src == src && self.dst == dst
	}

	/// Every frame pixel that display rect `r` touches.
	pub fn expand(&self, r: Rect) -> Rect {
		let (x0, x1) = self.x.expand(r.x, r.x + r.width);
		let (y0, y1) = self.y.expand(r.y, r.y + r.height);
		Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
	}

	/// Recomputes frame rect `r` from `src` (the display's BGRX rows) into
	/// `out`: the frame's BGRX rows from row `r.y` on. `acc` is scratch.
	pub fn scale(&self, src: &[u8], out: &mut [u8], r: Rect, acc: &mut Vec<u32>) {
		if r.width == 0 {
			return;
		}
		let (src_stride, dst_stride) = (self.src[0] as usize * 4, self.dst[0] as usize * 4);
		let (x0, x1) = (r.x, r.x + r.width);
		let sx0 = self.x.first[x0 as usize] as usize;
		let (last, last_taps) = self.x.taps(x1 - 1);
		let sx1 = last + last_taps.len();
		for dy in r.y..r.y + r.height {
			// Columns first: each source column's weighted sum over the
			// rows this frame row covers (at most 255 · ONE).
			acc.clear();
			acc.resize((sx1 - sx0) * 3, 0);
			let (sy, wy) = self.y.taps(dy);
			for (k, &w) in wy.iter().enumerate() {
				let w = u32::from(w);
				let line = &src[(sy + k) * src_stride + sx0 * 4..(sy + k) * src_stride + sx1 * 4];
				for (a, px) in acc
					.as_chunks_mut::<3>()
					.0
					.iter_mut()
					.zip(line.as_chunks::<4>().0)
				{
					a[0] += w * u32::from(px[0]);
					a[1] += w * u32::from(px[1]);
					a[2] += w * u32::from(px[2]);
				}
			}
			// Then across: at most 255 · ONE², which fits a u32 with the
			// rounding half added.
			let row = &mut out[(dy - r.y) as usize * dst_stride..];
			for dx in x0..x1 {
				let (sx, wx) = self.x.taps(dx);
				let mut sum = [1u32 << 23; 3];
				for (k, &w) in wx.iter().enumerate() {
					let a = &acc[(sx - sx0 + k) * 3..][..3];
					let w = u32::from(w);
					sum[0] += w * a[0];
					sum[1] += w * a[1];
					sum[2] += w * a[2];
				}
				let at = dx as usize * 4;
				row[at..at + 4].copy_from_slice(&[
					(sum[0] >> 24) as u8,
					(sum[1] >> 24) as u8,
					(sum[2] >> 24) as u8,
					0xff,
				]);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A deterministic busy BGRX image.
	fn image(w: u32, h: u32, salt: u32) -> Vec<u8> {
		(0..w * h)
			.flat_map(|i| {
				let v = i.wrapping_mul(2_654_435_761).wrapping_add(salt);
				[(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, 0]
			})
			.collect()
	}

	fn scale_all(s: &Scaler, src: &[u8], out: &mut [u8]) {
		let [width, height] = s.dst;
		s.scale(src, out, Rect { x: 0, y: 0, width, height }, &mut vec![]);
	}

	#[test]
	fn weights_add_up_exactly() {
		for (n, m) in [(1280, 640), (1280, 1000), (7, 3), (2560, 1), (100, 99), (5, 5)] {
			let axis = Axis::new(n, m);
			for i in 0..m {
				let (first, w) = axis.taps(i);
				assert_eq!(w.iter().map(|&w| u32::from(w)).sum::<u32>(), ONE, "{n}→{m} at {i}");
				assert!(first + w.len() <= n as usize);
			}
		}
	}

	#[test]
	fn flat_colors_stay_exact() {
		let (sw, sh, dw, dh) = (97, 61, 40, 23);
		let src: Vec<u8> = std::iter::repeat_n([12, 200, 255, 0], (sw * sh) as usize)
			.flatten()
			.collect();
		let mut out = vec![0; (dw * dh * 4) as usize];
		scale_all(&Scaler::new([sw, sh], [dw, dh]), &src, &mut out);
		assert!(
			out.as_chunks::<4>()
				.0
				.iter()
				.all(|px| px == &[12, 200, 255, 0xff])
		);
	}

	#[test]
	fn halving_averages_each_square() {
		let src = [[0, 0, 0, 0], [255, 255, 255, 0], [100, 50, 0, 0], [101, 50, 0, 0]].concat();
		let mut out = vec![0; 4];
		scale_all(&Scaler::new([2, 2], [1, 1]), &src, &mut out);
		// (0 + 255 + 100 + 101) / 4 = 114, (0 + 255 + 50 + 50) / 4 = 88.75.
		assert_eq!(out, [114, 89, 64, 0xff]);
	}

	#[test]
	fn partial_updates_match_full_ones() {
		let (src_size, dst_size) = ([203, 131], [64, 41]);
		let s = Scaler::new(src_size, dst_size);
		let stride = src_size[0] as usize * 4;
		let mut src = image(src_size[0], src_size[1], 1);
		let mut partial = vec![0; (dst_size[0] * dst_size[1] * 4) as usize];
		scale_all(&s, &src, &mut partial);
		// Change a few display rects at awkward offsets, then rescale only
		// what they touch.
		let changes = [
			Rect { x: 0, y: 0, width: 1, height: 1 },
			Rect { x: 37, y: 11, width: 13, height: 29 },
			Rect { x: 202, y: 130, width: 1, height: 1 },
			Rect { x: 100, y: 64, width: 103, height: 2 },
		];
		let fresh = image(src_size[0], src_size[1], 99);
		for r in changes {
			for y in r.y..r.y + r.height {
				let at = y as usize * stride + r.x as usize * 4;
				let n = r.width as usize * 4;
				src[at..at + n].copy_from_slice(&fresh[at..at + n]);
			}
			let d = s.expand(r);
			let dst_stride = dst_size[0] as usize * 4;
			s.scale(&src, &mut partial[d.y as usize * dst_stride..], d, &mut vec![]);
		}
		let mut full = vec![0; partial.len()];
		scale_all(&s, &src, &mut full);
		assert!(partial == full, "a partial rescale differs from a full one");
	}
}
