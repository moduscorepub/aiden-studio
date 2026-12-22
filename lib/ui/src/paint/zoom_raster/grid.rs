use std::ops::Range;

use crate::gfx::Rect;

const OVERVIEW_LIMIT: u32 = 1536;
// Bound each submission even on devices where tile and display work share a
// queue.
const TILE_CORE: u32 = 256;
// Even the largest full-image raster coordinates still have subpixel precision
// in f32.
const LAST_LEVEL: u8 = 12;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Tile {
	pub(super) level: u8,
	pub(super) x:     u32,
	pub(super) y:     u32,
}

impl Tile {
	pub(super) const BASE: Self = Self { level: 0, x: 0, y: 0 };

	pub(super) const fn parent(self) -> Option<Self> {
		match self.level {
			0 => None,
			1 => Some(Self::BASE),
			level => Some(Self { level: level - 1, x: self.x / 2, y: self.y / 2 }),
		}
	}
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Grid {
	base:   [u32; 2],
	core:   u32,
	gutter: u32,
}

fn usable(r: Rect) -> bool {
	let (right, bottom) = (r.right(), r.bottom());
	right.is_finite() && bottom.is_finite() && right > r.x && bottom > r.y
}

fn edge(origin: f32, size: f32, pixel: u32, full: u32) -> f32 {
	(f64::from(origin) + f64::from(size) * (f64::from(pixel) / f64::from(full))) as f32
}

impl Grid {
	pub(super) fn new(dest: Rect, device_scale: f32, limit: u32) -> Option<Self> {
		if !usable(dest) || !device_scale.is_finite() || device_scale <= 0.0 || limit == 0 {
			return None;
		}
		let cap = f64::from(limit.min(OVERVIEW_LIMIT));
		let density = (2.0 * f64::from(device_scale)).min(cap / f64::from(dest.w.max(dest.h)));
		let base = [dest.w, dest.h].map(|d| (f64::from(d) * density).ceil().clamp(1.0, cap) as u32);
		let gutter = u32::from(limit >= 3);
		Some(Self { base, core: TILE_CORE.min(limit - 2 * gutter), gutter })
	}

	pub(super) fn level(&self, dest: Rect, scale: f32) -> u8 {
		if !usable(dest) || !scale.is_finite() || scale <= 0.0 {
			return 0;
		}
		// Request the next level at 80% of the current level's native density,
		// leaving a little zoom travel to raster it before it is actually needed.
		let demand = (f64::from(dest.w) / f64::from(self.base[0]))
			.max(f64::from(dest.h) / f64::from(self.base[1]))
			* f64::from(scale);
		let mut level = 0;
		while level < LAST_LEVEL && demand > 0.8 * f64::from(1u32 << level) {
			level += 1;
		}
		level
	}

	pub(super) fn tiles(
		&self,
		level: u8,
		dest: Rect,
		visible: Rect,
	) -> impl ExactSizeIterator<Item = Tile> + use<> {
		let level = level.min(LAST_LEVEL);
		let range = |axis: usize, d: f32, size: f32, v: f32, extent: f32| -> Range<u32> {
			if v >= d + size || v + extent <= d {
				return 0..0;
			}
			if level == 0 {
				return 0..1;
			}
			let full = self.base[axis] << level;
			let n = full.div_ceil(self.core);
			// Compare the very same rounded edges that placement emits. Inverting
			// the transform can lose the entire viewport at huge zoom, or pick a
			// neighbor when a fractional tile edge lies exactly on a viewport
			// boundary.
			let boundary = |i: u32| edge(d, size, (i * self.core).min(full), full);
			let first = |at: f32, right_edge: bool| {
				let (mut lo, mut hi) = (0, n);
				while lo < hi {
					let mid = lo + (hi - lo) / 2;
					let before = if right_edge {
						boundary(mid + 1) <= at
					} else {
						boundary(mid) < at
					};
					if before {
						lo = mid + 1;
					} else {
						hi = mid;
					}
				}
				lo
			};
			let start = if v <= d { 0 } else { first(v, true) };
			let end = if v + extent >= d + size {
				n
			} else {
				first(v + extent, false)
			};
			start..end
		};
		let (xs, ys) = if usable(dest) && usable(visible) {
			(
				range(0, dest.x, dest.w, visible.x, visible.w),
				range(1, dest.y, dest.h, visible.y, visible.h),
			)
		} else {
			(0..0, 0..0)
		};
		let columns = xs.end - xs.start;
		let count = columns * (ys.end - ys.start);
		(0..count).map(move |i| Tile { level, x: xs.start + i % columns, y: ys.start + i / columns })
	}

	// Integer, half-open pixel spans in the full level, not local tile pixels.
	// Clip the gutter to the SVG: no artificial transparent edge on outer tiles.
	fn spans(&self, tile: Tile, padded: bool) -> [Range<u32>; 2] {
		let gutter = if padded { self.gutter } else { 0 };
		std::array::from_fn(|axis| {
			let full = self.base[axis] << tile.level;
			if tile.level == 0 {
				return 0..full;
			}
			let start = [tile.x, tile.y][axis] * self.core;
			start.saturating_sub(gutter)..(start + self.core + gutter).min(full)
		})
	}

	pub(super) fn raster(&self, tile: Tile) -> ([u32; 2], Rect) {
		let [x, y] = self.spans(tile, true);
		let [w, h] = self.base.map(|d| (d << tile.level) as f32);
		([x.end - x.start, y.end - y.start], Rect::new(-(x.start as f32), -(y.start as f32), w, h))
	}

	fn mapped(&self, tile: Tile, dest: Rect, padded: bool) -> Rect {
		if tile.level == 0 {
			return dest;
		}
		let [x, y] = self.spans(tile, padded);
		let [w, h] = self.base.map(|d| d << tile.level);
		let left = edge(dest.x, dest.w, x.start, w);
		let top = edge(dest.y, dest.h, y.start, h);
		Rect::new(
			left,
			top,
			edge(dest.x, dest.w, x.end, w) - left,
			edge(dest.y, dest.h, y.end, h) - top,
		)
	}

	pub(super) fn placement(&self, tile: Tile, dest: Rect) -> Rect {
		self.mapped(tile, dest, false)
	}

	pub(super) fn texture_rect(&self, tile: Tile, dest: Rect) -> Rect {
		self.mapped(tile, dest, true)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn overview_preserves_size_under_cap_and_scales_both_axes_at_cap() {
		let base_size = |w, h, limit| {
			Grid::new(Rect::new(0.0, 0.0, w, h), 1.5, limit)
				.unwrap()
				.raster(Tile::BASE)
				.0
		};
		assert_eq!(base_size(10.0, 6.0, 4096), [30, 18]);
		assert_eq!(base_size(2048.0, 512.0, 4096), [1536, 384]);
		assert_eq!(base_size(2048.0, 512.0, 128), [128, 32]);
		assert_eq!(base_size(0.01, 1024.0, 4096), [1, 1536]);
	}

	#[test]
	fn levels_prepare_before_undersampling_and_zoom_out_reuses_original_overview() {
		let pose = |zoom: f32| Rect::new(30.0, -20.0, 200.0 * zoom, 120.0 * zoom);
		let grid = Grid::new(pose(1.0), 2.0, 4096).unwrap();
		for (zoom, level) in [(1.0, 0), (1.5, 0), (1.75, 1), (2.0, 1), (3.5, 2), (0.25, 0)] {
			assert_eq!(grid.level(pose(zoom), 2.0), level);
		}
		let small = pose(0.25);
		assert_eq!(grid.tiles(0, small, small).collect::<Vec<_>>(), [Tile::BASE]);
		assert_eq!(grid.texture_rect(Tile::BASE, small), small);
		assert_eq!(grid.raster(Tile::BASE).0, [800, 480]);
	}

	#[test]
	fn selects_only_half_open_cores_touching_viewport() {
		let dest = Rect::new(-256.0, -128.0, 1024.0, 512.0);
		let grid = Grid::new(Rect::new(0.0, 0.0, 256.0, 128.0), 1.0, 4096).unwrap();
		let tile = |x, y| Tile { level: 1, x, y };
		let select = |visible| grid.tiles(1, dest, visible).collect::<Vec<_>>();
		assert_eq!(select(Rect::new(0.0, 128.0, 256.0, 256.0)), [tile(1, 1)]);
		assert_eq!(select(Rect::new(-1.0, 127.0, 2.0, 2.0)), [
			tile(0, 0),
			tile(1, 0),
			tile(0, 1),
			tile(1, 1)
		]);
		assert!(select(Rect::new(dest.right(), 0.0, 10.0, 10.0)).is_empty());
	}

	#[test]
	fn tiny_visible_region_crossing_a_seam_at_extreme_zoom_selects_both_sides() {
		let grid = Grid::new(Rect::new(0.0, 0.0, 384.0, 384.0), 1.0, 4096).unwrap();
		let dest = Rect::new(-1.0e30, -1.0e30, 2.0e30, 2.0e30);
		let visible = Rect::new(-10.0, -10.0, 20.0, 20.0);
		let level = grid.level(dest, 1.0);
		assert_eq!(grid.tiles(level, dest, visible).len(), 4);
	}

	#[test]
	fn partial_corner_tile_maps_its_gutter_and_core_to_the_same_svg_texels() {
		let grid = Grid::new(Rect::new(0.0, 0.0, 160.0, 70.0), 1.0, 4096).unwrap();
		let dest = Rect::new(-50.0, 20.0, 320.0, 140.0); // level 1 has two texels per unit
		let corner = Tile { level: 1, x: 2, y: 1 };
		let (dims, svg) = grid.raster(corner);
		assert_eq!(dims, [129, 25]);
		assert_eq!(svg, Rect::new(-511.0, -255.0, 640.0, 280.0));
		let texture = grid.texture_rect(corner, dest);
		assert_eq!(texture, Rect::new(205.5, 147.5, 64.5, 12.5));
		assert_eq!(texture.x + svg.x * 0.5, dest.x);
		assert_eq!(texture.y + svg.y * 0.5, dest.y);
		let core = grid.placement(corner, dest);
		assert_eq!(core, Rect::new(206.0, 148.0, 64.0, 12.0));
		assert_eq!(corner.parent(), Some(Tile::BASE));
		assert_eq!(Tile::BASE.parent(), None);
		let children = grid.tiles(2, dest, core);
		assert_eq!(children.len(), 1);
		for child in children {
			assert_eq!(child.parent(), Some(corner));
		}
		let left = Tile { x: 1, ..corner };
		assert_eq!(grid.placement(left, dest).right(), core.x);
		assert_eq!(grid.texture_rect(left, dest).right(), core.x + 0.5);
		assert_eq!(core.right(), dest.right());
		assert_eq!(core.bottom(), dest.bottom());
	}
}
