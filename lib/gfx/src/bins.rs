//! Quadtree bins over a paint's local plane, so a fragment of a mesh paint,
//! or of a registered paint binning discs ([`BinDisc`]), reads only the
//! triangles or discs that can reach it (`bin_list` in
//! `shaders/common.wgsl`).
//!
//! Layout at a bin row: `[origin.x, origin.y, cell size, columns]`,
//! `[rows, 0, 0, 0]`, then one node per square top cell in row-major order. A
//! node is a leaf `[list row, length, 0, 0]` or a split
//! `[first child row, -1, 0, 0]` whose four children (left-top, right-top,
//! left-bottom, right-bottom) are consecutive rows, at most
//! [`MAX_PAINT_BIN_DEPTH`] splits below a top cell. A list packs the data rows
//! of its items four per row, in draw order.

use aiden_math::{DVec2, Vec2};

use crate::{
	limits::{MAX_MESH_TRIANGLES, MAX_PAINT_BIN_DEPTH},
	scene::{Mesh, Tile},
};

/// A disc a registered paint's fragments weigh where they fall inside it
/// ([`crate::PaintRecord::push_disc_bins`]).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BinDisc {
	/// Center in the paint's local px (relative to its tile when tiled).
	pub center: Vec2,
	/// Radius in local px.
	pub radius: f32,
	/// Data row the shader reads the disc's item from.
	pub row:    u32,
}

/// Top cells per axis at most.
const MAX_GRID: usize = 64;

/// Items per top cell the grid is sized for before any split.
const TOP_FILL: usize = 16;

/// Relative margin on the planner's reach tests over the shader's f32
/// arithmetic.
const MARGIN: f64 = 1.05;

/// A local axis-aligned box, as its two corners. Keeping the corners rather
/// than a size preserves an item's infinite sentinels exactly.
#[derive(Copy, Clone)]
struct Bounds {
	/// Low corner.
	lo: Vec2,
	/// High corner.
	hi: Vec2,
}

/// One binned item.
struct Item {
	/// Data row the shader reads the item from.
	row:    u32,
	/// Local box outside which the item affects no point.
	bounds: Bounds,
}

/// Signed distance to a line, positive on the inside: `g · p + c`.
#[derive(Copy, Clone)]
struct Line {
	g: DVec2,
	c: f64,
}

impl Line {
	/// The line through `q` along `e`, positive to its left times `sign`.
	fn new(q: DVec2, e: DVec2, sign: f64) -> Self {
		let k = sign / e.length();
		Self { g: e.perp() * k, c: -e.perp_dot(q) * k }
	}

	/// Largest and smallest value over the box between `lo` and `hi`.
	fn range(&self, lo: DVec2, hi: DVec2) -> (f64, f64) {
		let (x_hi, x_lo) = if self.g.x > 0.0 {
			(hi.x, lo.x)
		} else {
			(lo.x, hi.x)
		};
		let (y_hi, y_lo) = if self.g.y > 0.0 {
			(hi.y, lo.y)
		} else {
			(lo.y, hi.y)
		};
		(self.g.x * x_hi + self.g.y * y_hi + self.c, self.g.x * x_lo + self.g.y * y_lo + self.c)
	}
}

/// Builds the quadtree for one set of items.
struct Tree<'a, R, C> {
	data:     &'a mut Vec<[f32; 4]>,
	items:    &'a [Item],
	cap:      usize,
	min_size: f32,
	/// How near item `i` comes to a cell (larger is nearer), `None` when it
	/// affects none of its points.
	reach:    R,
	/// Whether item `i` alone decides every point of a cell, so later items
	/// in draw order are never read there.
	covers:   C,
}

impl<R, C> Tree<'_, R, C>
where
	R: Fn(usize, DVec2, DVec2) -> Option<f64>,
	C: Fn(usize, DVec2, DVec2) -> bool,
{
	/// The items of `candidates` affecting the cell at `lo` of side `size`,
	/// with their nearness. The cell is judged slightly outset: the shader's
	/// rounding may file a point just outside it here.
	fn filter(&self, lo: Vec2, size: f32, candidates: &[usize]) -> Vec<(usize, f64)> {
		let pad = (f64::from(size) + f64::from(lo.x.abs().max(lo.y.abs()))) * 1e-4;
		let cell_lo = lo.as_dvec2() - pad;
		let cell_hi = (lo + size).as_dvec2() + pad;
		let mut list: Vec<(usize, f64)> = candidates
			.iter()
			.filter_map(|&i| (self.reach)(i, cell_lo, cell_hi).map(|near| (i, near)))
			.collect();
		if let Some(k) = list
			.iter()
			.position(|&(i, _)| (self.covers)(i, cell_lo, cell_hi))
		{
			list.truncate(k + 1);
		}
		list
	}

	/// Fills node row `at` for the cell at `lo` of side `size` and its
	/// items. A cell over the cap splits while a quadrant would list fewer
	/// items and neither the depth nor the minimum size stops it; otherwise
	/// it keeps the `cap` nearest items.
	fn node(&mut self, at: usize, lo: Vec2, size: f32, mut list: Vec<(usize, f64)>, depth: u32) {
		let half = size * 0.5;
		if list.len() > self.cap && depth < MAX_PAINT_BIN_DEPTH && half >= self.min_size {
			let ids: Vec<usize> = list.iter().map(|&(i, _)| i).collect();
			let quadrant = |q: usize| {
				Vec2::new(
					if q & 1 == 1 { lo.x + half } else { lo.x },
					if q & 2 == 2 { lo.y + half } else { lo.y },
				)
			};
			let children: [Vec<(usize, f64)>; 4] =
				std::array::from_fn(|q| self.filter(quadrant(q), half, &ids));
			if children.iter().any(|c| c.len() < list.len()) {
				let first = self.data.len();
				self.data.resize(first + 4, [0.0; 4]);
				self.data[at] = [first as f32, -1.0, 0.0, 0.0];
				for (q, child) in children.into_iter().enumerate() {
					self.node(first + q, quadrant(q), half, child, depth + 1);
				}
				return;
			}
		}
		if list.len() > self.cap {
			list.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
			list.truncate(self.cap);
			list.sort_unstable_by_key(|&(i, _)| i);
		}
		let start = self.data.len();
		for chunk in list.chunks(4) {
			let mut row = [0.0; 4];
			for (slot, &(i, _)) in row.iter_mut().zip(chunk) {
				*slot = self.items[i].row as f32;
			}
			self.data.push(row);
		}
		self.data[at] = [start as f32, list.len() as f32, 0.0, 0.0];
	}
}

/// Appends bins of `items` over `domain` and returns
/// their row; `None` (nothing appended) for an empty or nonfinite domain.
/// Leaves list at most `cap` items, halving cells down to `min_size`.
fn push<R, C>(
	data: &mut Vec<[f32; 4]>,
	domain: Bounds,
	items: &[Item],
	cap: u32,
	min_size: f32,
	reach: R,
	covers: C,
) -> Option<u32>
where
	R: Fn(usize, DVec2, DVec2) -> Option<f64>,
	C: Fn(usize, DVec2, DVec2) -> bool,
{
	let (x0, y0, x1, y1) = (domain.lo.x, domain.lo.y, domain.hi.x, domain.hi.y);
	let (w, h) = (x1 - x0, y1 - y0);
	if items.is_empty() || !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
		return None;
	}
	let target = (items.len() / TOP_FILL).clamp(1, MAX_GRID * MAX_GRID) as f32;
	let side = (w * h / target).sqrt();
	let size = (w / ((w / side).ceil().clamp(1.0, MAX_GRID as f32)))
		.max(h / (h / side).ceil().clamp(1.0, MAX_GRID as f32));
	let cols = ((w / size).ceil() as usize).clamp(1, MAX_GRID);
	let rows = ((h / size).ceil() as usize).clamp(1, MAX_GRID);
	let mut buckets = vec![Vec::new(); cols * rows];
	let cell = |v: f32, origin: f32, n: usize| {
		(((v - origin) / size).floor() as isize).clamp(0, n as isize - 1) as usize
	};
	for (i, item) in items.iter().enumerate() {
		let b = item.bounds;
		if b.hi.x < x0 || b.hi.y < y0 || b.lo.x > x1 || b.lo.y > y1 {
			continue;
		}
		// One more cell each way: the cells' reach tests are outset.
		let (cx0, cx1) = (cell(b.lo.x, x0, cols).saturating_sub(1), cell(b.hi.x, x0, cols) + 1);
		let (cy0, cy1) = (cell(b.lo.y, y0, rows).saturating_sub(1), cell(b.hi.y, y0, rows) + 1);
		for y in cy0..=cy1.min(rows - 1) {
			for x in cx0..=cx1.min(cols - 1) {
				buckets[y * cols + x].push(i);
			}
		}
	}
	let at = data.len();
	data.push([x0, y0, size, cols as f32]);
	data.push([rows as f32, 0.0, 0.0, 0.0]);
	data.resize(at + 2 + cols * rows, [0.0; 4]);
	let mut tree = Tree { data, items, cap: cap as usize, min_size, reach, covers };
	for (index, candidates) in buckets.iter().enumerate() {
		let lo = Vec2::new(x0 + (index % cols) as f32 * size, y0 + (index / cols) as f32 * size);
		let list = tree.filter(lo, size, candidates);
		tree.node(at + 2 + index, lo, size, list, 0);
	}
	Some(at as u32)
}

/// `domain` limited to one tile's local plane `[0, size)` when tiled.
fn tile_domain(domain: Bounds, tile: Option<Tile>) -> Bounds {
	tile.map_or(domain, |t| Bounds {
		lo: domain.lo.max(Vec2::ZERO),
		hi: domain.hi.min(Vec2::from(t.size)),
	})
}

/// Appends `mesh`'s triangles that can cover a pixel (rows: position a,
/// premultiplied color a, then b and c alike) and their bins for fragments
/// at `scale` device px per local px. Returns the triangle count and the
/// bins' row; `None`, with nothing appended, when no triangle can show.
///
/// A triangle reaches the points within half a device px of all three of
/// its edge lines, where `mesh_paint` gives it coverage, and covers a cell
/// whose points all lie half a device px inside it. Bins span the
/// triangles' vertices outset by half a device px, so the antialiased
/// fringe past a needle-sharp vertex beyond that is dropped.
pub fn push_mesh(data: &mut Vec<[f32; 4]>, mesh: &Mesh, scale: f32) -> Option<(u32, u32)> {
	let start = data.len();
	let reach = 0.5 / f64::from(scale) * MARGIN;
	let mut items = Vec::new();
	let mut lines: Vec<[Line; 3]> = Vec::new();
	let mut domain = Bounds { lo: Vec2::splat(f32::INFINITY), hi: Vec2::splat(f32::NEG_INFINITY) };
	for triangle in mesh.triangles.iter() {
		let [Some(a), Some(b), Some(c)] = triangle.map(|i| mesh.vertices.get(i as usize)) else {
			continue;
		};
		let [pa, pb, pc] = [a, b, c].map(|v| v.position);
		// The shader skips the same triangles, from the same f32 values.
		let drawable = pa.is_finite()
			&& pb.is_finite()
			&& pc.is_finite()
			&& (pb - pa).perp_dot(pc - pa).abs() > 1e-8;
		if !drawable {
			continue;
		}
		let [da, db, dc] = [pa, pb, pc].map(|p| p.as_dvec2());
		let sign = (db - da).perp_dot(dc - da).signum();
		lines.push([
			Line::new(db, dc - db, sign),
			Line::new(da, dc - da, -sign),
			Line::new(da, db - da, sign),
		]);
		// The points within `reach` of all three edge lines form the
		// triangle scaled about its incenter.
		let sides = [(dc - db).length(), (da - dc).length(), (db - da).length()];
		let perimeter = sides[0] + sides[1] + sides[2];
		let incenter = (da * sides[0] + db * sides[1] + dc * sides[2]) / perimeter;
		let grow = 1.0 + reach * perimeter / (db - da).perp_dot(dc - da).abs();
		let mut blo = Vec2::splat(f32::INFINITY);
		let mut bhi = Vec2::splat(f32::NEG_INFINITY);
		for p in [da, db, dc] {
			let q = incenter + (p - incenter) * grow;
			let q = q.as_vec2();
			blo = blo.min(q);
			bhi = bhi.max(q);
		}
		let bounds = if blo.is_finite() && bhi.is_finite() {
			Bounds { lo: blo, hi: bhi }
		} else {
			Bounds { lo: Vec2::splat(f32::MIN), hi: Vec2::splat(f32::MAX) }
		};
		for p in [pa, pb, pc] {
			domain = Bounds { lo: domain.lo.min(p), hi: domain.hi.max(p) };
		}
		items.push(Item { row: data.len() as u32, bounds });
		for v in [a, b, c] {
			data.push([v.position[0], v.position[1], 0.0, 0.0]);
			data.push(v.color.clamp().premultiply().0);
		}
	}
	let pad = reach as f32;
	let domain = tile_domain(
		Bounds { lo: domain.lo - Vec2::splat(pad), hi: domain.hi + Vec2::splat(pad) },
		mesh.tile,
	);
	let bins = push(
		data,
		domain,
		&items,
		MAX_MESH_TRIANGLES,
		0.5 / scale,
		|i, lo, hi| {
			let near = lines[i]
				.iter()
				.map(|l| l.range(lo, hi).0)
				.fold(f64::INFINITY, f64::min);
			(near > -reach).then_some(near)
		},
		|i, lo, hi| lines[i].iter().all(|l| l.range(lo, hi).1 >= reach),
	);
	let Some(bins) = bins else {
		data.truncate(start);
		return None;
	};
	Some((items.len() as u32, bins))
}

/// Appends bins of `discs` (those with a finite center and a positive finite
/// radius) for fragments at `scale` device px per local px over one tile's
/// plane when `tile` is set, and returns their row; `None`, with nothing
/// appended, when no disc counts. A disc reaches the points inside it; a
/// bin cell over `cap` keeps the discs nearest it relative to their radius.
pub fn push_discs(
	data: &mut Vec<[f32; 4]>,
	discs: &[BinDisc],
	tile: Option<Tile>,
	cap: u32,
	scale: f32,
) -> Option<u32> {
	let mut items = Vec::with_capacity(discs.len());
	let mut reach: Vec<(DVec2, f64)> = Vec::with_capacity(discs.len());
	let mut domain = Bounds { lo: Vec2::splat(f32::INFINITY), hi: Vec2::splat(f32::NEG_INFINITY) };
	for disc in discs {
		let Vec2 { x, y } = disc.center;
		let r = disc.radius;
		if !(x.is_finite() && y.is_finite() && r > 0.0 && r.is_finite()) {
			continue;
		}
		let bounds = Bounds { lo: Vec2::new(x - r, y - r), hi: Vec2::new(x + r, y + r) };
		domain = Bounds { lo: domain.lo.min(bounds.lo), hi: domain.hi.max(bounds.hi) };
		reach.push((DVec2::new(f64::from(x), f64::from(y)), f64::from(r)));
		items.push(Item { row: disc.row, bounds });
	}
	let discs = reach;
	push(
		data,
		tile_domain(domain, tile),
		&items,
		cap,
		0.5 / scale,
		|i, lo, hi| {
			let (center, radius) = discs[i];
			let nearest = center.clamp(lo, hi);
			let near = 1.0 - center.distance(nearest) / radius;
			(near > 1.0 - MARGIN).then_some(near)
		},
		|_, _, _| false,
	)
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use aiden_color::Rgba;

	use super::*;
	use crate::scene::MeshVertex;

	/// Every leaf of the bins at `at`, as (list row, length).
	fn leaves(data: &[[f32; 4]], at: usize) -> Vec<(usize, usize)> {
		let cells = data[at][3] as usize * data[at + 1][0] as usize;
		let mut stack: Vec<usize> = (at + 2..at + 2 + cells).collect();
		let mut out = Vec::new();
		while let Some(node) = stack.pop() {
			let [x, y, ..] = data[node];
			if y < 0.0 {
				stack.extend(x as usize..x as usize + 4);
			} else {
				out.push((x as usize, y as usize));
			}
		}
		out
	}

	fn vertex(x: f32, y: f32) -> MeshVertex {
		MeshVertex { position: Vec2::new(x, y), color: Rgba::new(x / 64.0, y / 48.0, 0.5, 1.0) }
	}

	#[test]
	fn dense_mesh_cells_stay_within_the_triangle_cap() {
		let (cols, rows) = (64u32, 48u32);
		let vertices: Arc<[MeshVertex]> = (0..=rows)
			.flat_map(|y| (0..=cols).map(move |x| vertex(x as f32, y as f32)))
			.collect();
		let at = |x: u32, y: u32| y * (cols + 1) + x;
		let triangles: Arc<[[u32; 3]]> = (0..rows)
			.flat_map(|y| (0..cols).map(move |x| (x, y)))
			.flat_map(|(x, y)| {
				[[at(x, y), at(x + 1, y), at(x + 1, y + 1)], [at(x, y), at(x + 1, y + 1), at(x, y + 1)]]
			})
			.collect();
		let mut data = Vec::new();
		let mesh = Mesh { vertices, triangles, tile: None };
		let (count, bins) = push_mesh(&mut data, &mesh, 1.0).unwrap();
		assert_eq!(count, cols * rows * 2);
		let leaves = leaves(&data, bins as usize);
		let fullest = leaves.iter().map(|l| l.1).max().unwrap();
		assert!(fullest <= MAX_MESH_TRIANGLES as usize, "{fullest} triangles in one cell");
		assert!(fullest > 0);
	}

	#[test]
	fn fan_past_the_cap_keeps_the_nearest_triangles_at_its_hub() {
		let n = MAX_MESH_TRIANGLES * 3;
		let mut vertices = vec![vertex(32.0, 24.0)];
		vertices.extend((0..n).map(|i| {
			let angle = i as f32 / n as f32 * std::f32::consts::TAU;
			vertex(32.0 + 20.0 * angle.cos(), 24.0 + 20.0 * angle.sin())
		}));
		let triangles: Arc<[[u32; 3]]> = (0..n).map(|i| [0, 1 + i, 1 + (i + 1) % n]).collect();
		let mut data = Vec::new();
		let mesh = Mesh { vertices: vertices.into(), triangles, tile: None };
		let (_, bins) = push_mesh(&mut data, &mesh, 2.0).unwrap();
		let leaves = leaves(&data, bins as usize);
		assert!(leaves.iter().all(|l| l.1 <= MAX_MESH_TRIANGLES as usize));
		assert!(leaves.iter().any(|l| l.1 == MAX_MESH_TRIANGLES as usize), "the hub is capped");
	}
}
