//! The world tile grid and the raster zoom policy.
//!
//! Tiles are squares of [`TILE`] device px at the raster zoom. A tile's
//! layer-local space is CSS px at the raster zoom measured from the tile's
//! own corner, so what a tile draws (and so its cached raster's key) does
//! not depend on where the camera is.
//!
//! When the raster zoom changes, the old tiles stay on screen (scaled) as
//! a [`Backdrop`] while the new ones replace them a few per frame
//! ([`refresh`]): a busy board re-rasters over several frames instead of
//! stalling one.

use aiden_math::{DSize, DVec2};

use crate::geom::DRect;

/// A tile's edge in device px.
pub const TILE: f64 = 512.0;

/// The raster zoom may lag the camera zoom by this ratio (zooming out)
/// before tiles re-raster during a zoom gesture.
pub const HOLD_OUT: f64 = 0.85;
/// The raster zoom may lag the camera zoom by this ratio (zooming in)
/// before tiles re-raster during a zoom gesture.
pub const HOLD_IN: f64 = 1.18;
/// How long after the last zoom change the raster zoom catches up (ms),
/// when the host does not say a gesture is running.
pub const SETTLE_MS: f64 = 120.0;
/// Shape draws a frame re-rasters at most, past its first tile, while a
/// new raster zoom's tiles replace a backdrop's.
pub const REFRESH_DRAWS: usize = 1200;

/// The tiles of a raster zoom being replaced, drawn (from their cached
/// rasters) under the new raster zoom's tiles until those are all drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
	/// Their grid.
	pub grid: Grid,
	/// The tiles.
	pub span: Span,
}

/// The tiles of `span` (of `grid`) to draw this frame over `backdrop`.
///
/// All of them without a backdrop; else the ones drawn last frame
/// (`ready`: their rasters are cached), the ones whose part of `visible`
/// the backdrop leaves bare, and of the rest the ones nearest the view's
/// center while their shape draws (`draws`) fit [`REFRESH_DRAWS`], at
/// least one.
pub fn refresh(
	grid: Grid,
	span: Span,
	visible: DRect,
	ready: impl Fn(i64, i64) -> bool,
	backdrop: Option<Backdrop>,
	draws: impl Fn(i64, i64) -> usize,
) -> Vec<(i64, i64)> {
	let Some(back) = backdrop else {
		return span.tiles().collect();
	};
	let b = back.span;
	let cover = back
		.grid
		.rect(b.x0, b.y0)
		.union(&back.grid.rect(b.x1, b.y1));
	let (mut chosen, mut waiting) = (Vec::with_capacity(span.len()), Vec::new());
	for (x, y) in span.tiles() {
		let tile = grid.rect(x, y);
		let (lo, hi) = (tile.origin().max(visible.origin()), tile.max().min(visible.max()));
		let shown = DRect::from_origin_size(lo, DSize::from((hi - lo).max(DVec2::ZERO)));
		if ready(x, y) || !cover.contains_rect(&shown) {
			chosen.push((x, y));
		} else {
			waiting.push(((tile.center() - visible.center()).length(), (x, y)));
		}
	}
	waiting.sort_by(|a, b| a.0.total_cmp(&b.0));
	let mut spent = 0;
	for (_, (x, y)) in waiting {
		let cost = draws(x, y).max(1);
		if spent > 0 && spent + cost > REFRESH_DRAWS {
			break;
		}
		spent += cost;
		chosen.push((x, y));
	}
	chosen
}

/// The tile grid at one raster zoom and device scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
	/// Raster zoom: CSS px per page unit the tiles are drawn at.
	pub zoom:  f64,
	/// Device px per CSS px.
	pub scale: f64,
}

/// An inclusive range of tile columns and rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
	/// First column.
	pub x0: i64,
	/// First row.
	pub y0: i64,
	/// Last column.
	pub x1: i64,
	/// Last row.
	pub y1: i64,
}

impl Span {
	/// Columns covered.
	#[must_use]
	pub const fn cols(&self) -> usize {
		(self.x1 - self.x0 + 1) as usize
	}

	/// Rows covered.
	#[must_use]
	pub const fn rows(&self) -> usize {
		(self.y1 - self.y0 + 1) as usize
	}

	/// Tiles covered.
	#[must_use]
	pub const fn len(&self) -> usize {
		self.cols() * self.rows()
	}

	/// Whether no tile is covered (never: a span holds at least one).
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		false
	}

	/// The tiles of both spans; `None` when they do not overlap.
	#[must_use]
	pub fn intersect(&self, other: &Self) -> Option<Self> {
		let s = Self {
			x0: self.x0.max(other.x0),
			y0: self.y0.max(other.y0),
			x1: self.x1.min(other.x1),
			y1: self.y1.min(other.y1),
		};
		(s.x0 <= s.x1 && s.y0 <= s.y1).then_some(s)
	}

	/// The index of tile `(x, y)` in row-major order within the span.
	#[must_use]
	pub const fn index(&self, x: i64, y: i64) -> usize {
		(y - self.y0) as usize * self.cols() + (x - self.x0) as usize
	}

	/// Every tile, row-major.
	pub fn tiles(self) -> impl Iterator<Item = (i64, i64)> {
		(self.y0..=self.y1).flat_map(move |y| (self.x0..=self.x1).map(move |x| (x, y)))
	}
}

impl Grid {
	/// A tile's edge in its layer-local units (CSS px at the raster zoom).
	#[must_use]
	pub fn local(&self) -> f64 {
		TILE / self.scale
	}

	/// A tile's edge in page units.
	#[must_use]
	pub fn page(&self) -> f64 {
		self.local() / self.zoom
	}

	/// The tiles a page area meets (touching edges count, so nothing on a
	/// tile boundary is lost).
	#[must_use]
	pub fn span(&self, area: DRect) -> Span {
		let page = self.page();
		let lo = |v: f64| (v / page).floor() as i64;
		Span { x0: lo(area.x), y0: lo(area.y), x1: lo(area.x + area.w), y1: lo(area.y + area.h) }
	}

	/// Tile `(x, y)`'s corner in raster space (page × raster zoom).
	#[must_use]
	pub fn origin(&self, x: i64, y: i64) -> DVec2 {
		DVec2::new(x as f64, y as f64) * self.local()
	}

	/// Tile `(x, y)`'s page area.
	#[must_use]
	pub fn rect(&self, x: i64, y: i64) -> DRect {
		let page = self.page();
		DRect::from_origin_size(DVec2::new(x as f64, y as f64) * page, DSize::new(page, page))
	}
}

/// The zoom tiles are rastered at: the camera's at rest, held through a
/// zoom gesture (the layers scale the cached rasters) until the camera has
/// drifted past [`HOLD_OUT`]/[`HOLD_IN`] of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RasterZoom {
	/// The current raster zoom; `None` before the first frame.
	zoom:    Option<f64>,
	/// The camera zoom last frame.
	last:    f64,
	/// When the camera zoom last changed (document ms).
	changed: f64,
}

impl RasterZoom {
	/// The raster zoom for a frame at document time `now` whose camera is
	/// at `zoom`; `moving` while the host animates the camera or a zoom
	/// gesture runs. The second value is when to repaint so the held zoom
	/// settles (`None`: settled).
	pub fn update(&mut self, zoom: f64, moving: bool, now: f64) -> (f64, Option<f64>) {
		if zoom != self.last {
			self.last = zoom;
			self.changed = now;
		}
		let recent = now - self.changed < SETTLE_MS;
		let held = moving || recent;
		let rz = next(self.zoom, zoom, held);
		self.zoom = Some(rz);
		let settle = (rz != zoom && !moving).then_some(self.changed + SETTLE_MS);
		(rz, settle)
	}
}

/// The raster zoom after `current` for camera zoom `zoom`, `held` while the
/// zoom is changing.
#[must_use]
pub fn next(current: Option<f64>, zoom: f64, held: bool) -> f64 {
	match current {
		Some(rz) if held => {
			let ratio = zoom / rz;
			if (HOLD_OUT..=HOLD_IN).contains(&ratio) {
				rz
			} else {
				zoom
			}
		},
		_ => zoom,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn spans_cover_touching_tiles() {
		let grid = Grid { zoom: 2.0, scale: 2.0 };
		// 512 device px = 256 CSS px = 128 page units.
		assert!((grid.page() - 128.0).abs() < 1e-12);
		let s = grid.span(DRect::new(0.0, 0.0, 128.0, 10.0));
		assert_eq!(s, Span { x0: 0, y0: 0, x1: 1, y1: 0 }, "the right edge touches tile 1");
		let s = grid.span(DRect::new(-1.0, -129.0, 2.0, 1.0));
		assert_eq!((s.x0, s.y0, s.x1, s.y1), (-1, -2, 0, -1));
		assert_eq!(grid.rect(-1, -2), DRect::new(-128.0, -256.0, 128.0, 128.0));
		assert_eq!(grid.origin(3, -1), DVec2::new(768.0, -256.0));
	}

	#[test]
	fn far_from_the_origin_tiles_stay_exact() {
		let grid = Grid { zoom: 16.0, scale: 2.0 };
		let far = 1.0e7;
		let s = grid.span(DRect::new(far, far, 1.0, 1.0));
		let tile = grid.rect(s.x0, s.y0);
		assert!(tile.contains_inclusive(DVec2::new(far, far)));
		// The tile-local position of a page point is small and exact.
		let local = DVec2::splat(far) * grid.zoom - grid.origin(s.x0, s.y0);
		assert!(local.x >= 0.0 && local.x < grid.local());
	}

	#[test]
	fn span_indexing_and_intersection() {
		let a = Span { x0: -2, y0: 1, x1: 1, y1: 3 };
		assert_eq!((a.cols(), a.rows(), a.len()), (4, 3, 12));
		assert_eq!(a.index(-2, 1), 0);
		assert_eq!(a.index(1, 3), 11);
		assert_eq!(a.tiles().count(), 12);
		let b = Span { x0: 0, y0: 3, x1: 5, y1: 9 };
		assert_eq!(a.intersect(&b), Some(Span { x0: 0, y0: 3, x1: 1, y1: 3 }));
		assert_eq!(a.intersect(&Span { x0: 2, y0: 0, x1: 4, y1: 0 }), None);
	}

	#[test]
	fn a_new_raster_zoom_replaces_the_backdrop_center_first_within_the_budget() {
		// Tiles of 512 units over a 1024² view: 3×3 touch it.
		let grid = Grid { zoom: 1.0, scale: 1.0 };
		let visible = DRect::new(0.0, 0.0, 1024.0, 1024.0);
		let span = grid.span(visible);
		let none = |_: i64, _: i64| false;
		let heavy = |_: i64, _: i64| REFRESH_DRAWS * 2 / 3;
		assert_eq!(refresh(grid, span, visible, none, None, heavy).len(), 9, "no backdrop: all");
		// The old raster zoom's one tile covers the view.
		let old = Grid { zoom: 0.5, scale: 1.0 };
		let back = Some(Backdrop { grid: old, span: old.span(DRect::new(0.0, 0.0, 1.0, 1.0)) });
		let first = refresh(grid, span, visible, none, back, heavy);
		assert_eq!(first, [(0, 0)], "one heavy tile a frame, nearest the center first");
		let ready = |x: i64, y: i64| first.contains(&(x, y));
		let second = refresh(grid, span, visible, ready, back, heavy);
		assert_eq!(second.len(), 2, "the drawn one stays, one more comes: {second:?}");
		let light = |_: i64, _: i64| 10;
		assert_eq!(refresh(grid, span, visible, ready, back, light).len(), 9, "light tiles at once");
		// Panned right past the backdrop: the bare column comes at once.
		let panned = DRect::new(300.0, 0.0, 1024.0, 1024.0);
		let tiles = refresh(grid, grid.span(panned), panned, none, back, heavy);
		let bare = tiles.iter().filter(|(x, _)| *x == 2).count();
		assert_eq!(bare, 3, "{tiles:?}");
		assert_eq!(tiles.len(), 4, "plus one covered tile: {tiles:?}");
	}

	#[test]
	fn raster_zoom_holds_within_the_band_and_settles() {
		assert_eq!(next(None, 1.3, true), 1.3);
		assert_eq!(next(Some(1.0), 1.15, true), 1.0);
		assert_eq!(next(Some(1.0), 0.86, true), 1.0);
		assert_eq!(next(Some(1.0), 1.2, true), 1.2, "past the band it re-rasters");
		assert_eq!(next(Some(1.0), 0.8, true), 0.8);
		assert_eq!(next(Some(1.0), 1.1, false), 1.1, "at rest it follows");

		let mut rz = RasterZoom::default();
		assert_eq!(rz.update(1.0, false, 0.0), (1.0, None));
		// A wheel tick without a gesture: held, with a settle time.
		assert_eq!(rz.update(1.1, false, 10.0), (1.0, Some(10.0 + SETTLE_MS)));
		assert_eq!(rz.update(1.1, false, 50.0), (1.0, Some(10.0 + SETTLE_MS)));
		assert_eq!(rz.update(1.1, false, 10.0 + SETTLE_MS), (1.1, None));
		// During a gesture there is no settle until the host stops moving.
		assert_eq!(rz.update(1.2, true, 400.0), (1.1, None));
		assert_eq!(rz.update(1.2, true, 900.0), (1.1, None));
		assert_eq!(rz.update(1.2, false, 901.0), (1.2, None));
	}
}
