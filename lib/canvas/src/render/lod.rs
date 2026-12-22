//! Thinned geometry for dense parts: a path whose segments are shorter
//! than [`DENSE_PX`] device px where it is drawn draws a copy with its
//! curves flattened and its straight runs thinned to within [`TOL_PX`]
//! device px, built once per power-of-two scale bucket. Rasterizing
//! hundreds of sub-pixel edges per bin is what makes dense ink slow when
//! zoomed out; the thinned copy looks the same.

use aiden_math::DVec2;
use aiden_path::Path;

use super::entry::to_gfx;
use crate::{
	geom::{self, El, flatten},
	ink,
	model::Ink,
};

/// How far (device px) a thinned path may stray from the full one.
pub const TOL_PX: f64 = 0.3;
/// A part whose mean segment is shorter than this many device px draws
/// thinned.
pub const DENSE_PX: f64 = 3.0;
/// Paths with fewer segments always draw in full.
const MIN_SEGMENTS: usize = 32;
/// A thinned copy is drawn only when it keeps at most this share of the
/// full path's segments.
const KEEP: f64 = 0.6;
/// Thinned copies kept per path (the buckets drawn last).
const MAX_LEVELS: usize = 3;
/// The share of the tolerance spent flattening curves; the rest thins.
const FLATTEN_SHARE: f64 = 0.25;

/// The power-of-two scale bucket of `dpp` device px per local unit: the
/// smallest `b` with `dpp <= 2^b`.
pub fn bucket(dpp: f64) -> i32 {
	dpp.log2().ceil().clamp(-64.0, 64.0) as i32
}

/// The thinning tolerance (local units) of `bucket`: [`TOL_PX`] device px
/// at the bucket's largest scale, so within it at every scale it covers.
pub fn tolerance(bucket: i32) -> f64 {
	TOL_PX * (-f64::from(bucket)).exp2()
}

/// Thinned copies of one path by scale bucket, built on first use; only
/// the [`MAX_LEVELS`] buckets built last are kept.
#[derive(Clone, Debug, Default)]
pub(super) struct Levels(Vec<(i32, Option<Path>)>);

impl Levels {
	/// The copy for `bucket`, built by `build` the first time (`None`:
	/// draw the full path).
	pub fn get(&mut self, bucket: i32, build: impl FnOnce() -> Option<Path>) -> Option<&Path> {
		let i = self
			.0
			.iter()
			.position(|(b, _)| *b == bucket)
			.unwrap_or_else(|| {
				if self.0.len() == MAX_LEVELS {
					self.0.remove(0);
				}
				self.0.push((bucket, build()));
				self.0.len() - 1
			});
		self.0[i].1.as_ref()
	}
}

/// What a part with many segments keeps to draw thinned when dense.
#[derive(Clone, Debug)]
pub(super) struct Thin {
	/// The geometry to thin; `None` for an ink outline, rebuilt from the
	/// entry's ink when a copy is needed.
	source:   Option<geom::Path>,
	/// Segments of the full path.
	segments: usize,
	/// Their mean length, local units.
	mean:     f64,
	/// Copies built so far.
	levels:   Levels,
}

impl Thin {
	/// The thinning state of `path` when it has enough segments to thin
	/// (`None` otherwise); `keep` keeps it as the source, else it is rebuilt
	/// from the entry's ink.
	pub fn of(path: &geom::Path, keep: bool) -> Option<Box<Self>> {
		let (segments, mean) = measure(path);
		(segments >= MIN_SEGMENTS).then(|| {
			Box::new(Self {
				source: keep.then(|| path.clone()),
				segments,
				mean,
				levels: Levels::default(),
			})
		})
	}

	/// The thinned copy to draw at `dpp` device px per local unit, `None`
	/// to draw the full path; `ink` is the entry's ink (an ink outline's
	/// source).
	pub fn at(&mut self, dpp: f64, ink: Option<&Ink>) -> Option<&Path> {
		if self.mean * dpp >= DENSE_PX {
			return None;
		}
		let b = bucket(dpp);
		let Self { source, segments, levels, .. } = self;
		levels.get(b, || {
			let tol = tolerance(b);
			let thinned = match (source.as_ref(), ink) {
				(Some(path), _) => thin(path, tol, *segments),
				(None, Some(ink)) => thin(&ink::outline(ink), tol, *segments),
				(None, None) => None,
			};
			to_gfx(&thinned?)
		})
	}
}

/// The center line of `ink` thinned to within `tol` local units (`None`
/// for fewer than two points).
pub(super) fn centerline(ink: &Ink, tol: f64) -> Option<Path> {
	let points = flatten::simplify(&ink::centerline(ink), tol, false);
	(points.len() >= 2)
		.then(|| to_gfx(&geom::Path::polyline(&points, false)))
		.flatten()
}

/// `path`'s segments (curves count as one) and their mean chord length.
fn measure(path: &geom::Path) -> (usize, f64) {
	let (mut count, mut length) = (0_usize, 0.0);
	let (mut pen, mut start) = (DVec2::ZERO, DVec2::ZERO);
	for el in &path.els {
		let to = match *el {
			El::Move(p) => {
				(pen, start) = (p, p);
				continue;
			},
			El::Line(p) | El::Quad(_, p) | El::Cubic(_, _, p) => p,
			El::Close => start,
		};
		count += 1;
		length += pen.distance(to);
		pen = to;
	}
	(
		count,
		if count == 0 {
			0.0
		} else {
			length / count as f64
		},
	)
}

/// `path` with its curves flattened and its contours thinned to within
/// `tol` local units, or `None` when that keeps more than [`KEEP`] of its
/// `segments`. A ring that would thin to nothing keeps its flattened
/// points, so a dot still covers its pixels.
fn thin(path: &geom::Path, tol: f64, segments: usize) -> Option<geom::Path> {
	let limit = KEEP * segments as f64;
	let mut kept = 0;
	let mut out = geom::Path::default();
	for line in flatten::flatten(path, tol * FLATTEN_SHARE) {
		let mut points = flatten::simplify(&line.points, tol * (1.0 - FLATTEN_SHARE), line.closed);
		if line.closed && points.len() < 3 {
			points = line.points;
		}
		kept += points.len() - usize::from(!line.closed);
		if kept as f64 > limit {
			return None;
		}
		out.els
			.extend(geom::Path::polyline(&points, line.closed).els);
	}
	Some(out)
}

#[cfg(test)]
mod tests {
	use std::f64::consts::TAU;

	use super::*;

	#[test]
	fn buckets_keep_the_error_within_the_tolerance() {
		for dpp in [0.013, 0.1, 0.13, 0.2, 0.25, 0.3, 0.5, 0.51, 1.0, 1.5, 2.0, 7.0] {
			let px = tolerance(bucket(dpp)) * dpp;
			assert!(px <= TOL_PX + 1e-12, "{dpp}: {px} device px");
			assert!(px > TOL_PX * 0.5, "{dpp}: {px} device px is needlessly fine");
		}
		assert_eq!(bucket(0.25), -2, "a power of two is its own bucket's top");
		assert_eq!(bucket(0.26), -1);
	}

	/// A ring of `n` points of radius `r`, every other point `wobble` out
	/// and the rest `wobble` in.
	fn ring(n: usize, r: f64, wobble: f64) -> geom::Path {
		let points: Vec<DVec2> = (0..n)
			.map(|i| {
				let a = i as f64 / n as f64 * TAU;
				let w = if i % 2 == 0 { wobble } else { -wobble };
				DVec2::from_angle(a) * (r + w)
			})
			.collect();
		geom::Path::polyline(&points, true)
	}

	#[test]
	fn dense_paths_thin_and_detailed_ones_stay_whole() {
		// 400 points on a ring of radius 10 thinned at 0.5: most go, and
		// what is left stays within the tolerance of every dropped point.
		let dense = ring(400, 10.0, 0.05);
		let (segments, _) = measure(&dense);
		assert_eq!(segments, 400);
		let thinned = thin(&dense, 0.5, segments).expect("a dense ring thins");
		let kept = flatten::flatten(&thinned, 0.1).remove(0);
		assert!(kept.closed && kept.points.len() < 40, "{} points", kept.points.len());
		for line in flatten::flatten(&dense, 0.1) {
			for p in line.points {
				assert!(kept.distance(p) <= 0.5 + 1e-9);
			}
		}
		// Wobbles larger than the tolerance are detail: the path stays whole.
		let detailed = ring(400, 10.0, 2.0);
		assert_eq!(thin(&detailed, 0.5, measure(&detailed).0), None);
	}

	#[test]
	fn a_ring_under_the_tolerance_keeps_its_area() {
		let dot = ring(64, 0.2, 0.0);
		let thinned = thin(&dot, 1.0, 1000).expect("small enough to keep");
		let kept = flatten::flatten(&thinned, 0.1).remove(0);
		assert_eq!(kept.points.len(), 64, "a dot thinner than the tolerance keeps its points");
	}

	#[test]
	fn short_paths_never_thin_and_coarse_scales_draw_in_full() {
		assert!(Thin::of(&ring(MIN_SEGMENTS - 1, 10.0, 0.0), true).is_none());
		let mut lod = Thin::of(&ring(400, 10.0, 0.05), true).expect("enough segments");
		// Segments of about 0.19 units: dense below 3 / 0.19 ≈ 16 device px
		// per unit.
		assert!(lod.at(25.0, None).is_none());
		assert!(lod.at(0.5, None).is_some());
	}
}
