//! Polygon triangulation every parser shares: convex polygons (the common
//! case) fan from their first corner, concave ones are ear-clipped in the
//! plane of their Newell normal, so U and L shapes, letters and floor plans
//! fill only their inside.

use aiden_math::{DVec2, DVec3, Vec3};

/// Most point-in-ear tests one polygon may cost before the rest of it fans
/// (self-intersecting or adversarial input).
const MAX_TESTS: usize = 1 << 26;

/// Reusable scratch for [`Triangulator::run`]: one per parse, so polygons
/// cost no allocation once it has grown.
#[derive(Default)]
pub struct Triangulator {
	/// Corners projected onto the polygon's plane.
	flat: Vec<DVec2>,
	/// Corners not clipped yet, in order.
	ring: Vec<u32>,
}

impl Triangulator {
	/// Appends the triangles of the polygon whose corners (in order) sit at
	/// `corners` to `out`, as positions in `corners`, wound like the polygon;
	/// returns how many. 0 (nothing appended): fewer than three corners, a
	/// non-finite corner, or no area at all. A self-intersecting polygon
	/// whose lobes cancel out (a bow tie) still fans.
	///
	/// ```ignore
	/// let mut tri = Triangulator::default();
	/// let mut out = Vec::new();
	/// // An L: the fan from corner 0 would cover the notch.
	/// let l = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [1.0, 1.0, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
	/// assert_eq!(tri.run(&l, &mut out), 4);
	/// ```
	pub fn run(&mut self, corners: &[Vec3], out: &mut Vec<u32>) -> usize {
		let n = corners.len();
		if n < 3 || corners.iter().any(|c| !c.is_finite()) {
			return 0;
		}
		let normal = newell(corners);
		let axis = (0..3)
			.max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))
			.unwrap_or(2);
		if normal[axis] == 0.0 {
			return if (1..n - 1)
				.any(|i| (corners[i] - corners[0]).cross(corners[i + 1] - corners[0]) != Vec3::ZERO)
			{
				fan(n, out)
			} else {
				0
			};
		}
		if n == 3 {
			out.extend([0, 1, 2]);
			return 1;
		}
		// The two other axes, ordered so a polygon wound counterclockwise
		// about +axis is counterclockwise in the plane; `sign` turns the
		// polygon's own winding counterclockwise.
		let (u, v) = match axis {
			0 => (1, 2),
			1 => (2, 0),
			_ => (0, 1),
		};
		let sign = normal[axis].signum();
		self.flat.clear();
		self.flat.extend(
			corners
				.iter()
				.map(|c| DVec2::new(f64::from(c[u]), f64::from(c[v]) * sign)),
		);
		let flat = &self.flat;
		let convex = (0..n).all(|i| turn(flat[(i + n - 1) % n], flat[i], flat[(i + 1) % n]) >= 0.0);
		if convex {
			return fan(n, out);
		}
		self.clip(out)
	}

	/// Ear-clips the polygon in `self.flat` (counterclockwise), fanning
	/// what is left when no ear is found or the test budget runs out.
	fn clip(&mut self, out: &mut Vec<u32>) -> usize {
		let flat = &self.flat;
		let n = flat.len();
		let ring = &mut self.ring;
		ring.clear();
		ring.extend(0..n as u32);
		let budget = n.saturating_mul(n).saturating_mul(4).min(MAX_TESTS);
		let mut tests = 0;
		let mut cursor = 0;
		let mut triangles = 0;
		'clip: while ring.len() > 3 {
			let m = ring.len();
			for step in 0..m {
				let i = (cursor + step) % m;
				let [a, b, c] = [ring[(i + m - 1) % m], ring[i], ring[(i + 1) % m]];
				let [pa, pb, pc] = [a, b, c].map(|k| flat[k as usize]);
				if turn(pa, pb, pc) <= 0.0 {
					continue;
				}
				tests += m;
				if tests > budget {
					break 'clip;
				}
				let blocked = ring.iter().any(|&k| {
					let p = flat[k as usize];
					k != a
						&& k != b
						&& k != c
						&& p != pa
						&& p != pb
						&& p != pc
						&& turn(pa, pb, p) >= 0.0
						&& turn(pb, pc, p) >= 0.0
						&& turn(pc, pa, p) >= 0.0
				});
				if blocked {
					continue;
				}
				out.extend([a, b, c]);
				triangles += 1;
				ring.remove(i);
				// Recheck the corner before the clipped one first: it may
				// have become an ear.
				cursor = (i + m - 2) % (m - 1);
				continue 'clip;
			}
			break;
		}
		// Three corners left, or no ear found (self-intersecting) / budget
		// spent: fan the rest.
		for k in 1..ring.len() - 1 {
			out.extend([ring[0], ring[k], ring[k + 1]]);
			triangles += 1;
		}
		triangles
	}
}

/// Appends the fan of an `n`-gon from corner 0; returns its `n − 2`
/// triangles.
fn fan(n: usize, out: &mut Vec<u32>) -> usize {
	for i in 1..n as u32 - 1 {
		out.extend([0, i, i + 1]);
	}
	n - 2
}

/// The polygon's Newell normal (its area vector, twice the area long),
/// relative to its first corner for precision.
fn newell(corners: &[Vec3]) -> DVec3 {
	let o = corners[0].as_dvec3();
	let rel = |c: Vec3| c.as_dvec3() - o;
	let mut n = DVec3::ZERO;
	for (i, &c) in corners.iter().enumerate() {
		let (a, b) = (rel(c), rel(corners[(i + 1) % corners.len()]));
		let (d, s) = (a - b, a + b);
		n += DVec3::new(d.y * s.z, d.z * s.x, d.x * s.y);
	}
	n
}

/// Twice the signed area of `a b c`: positive when it turns left.
fn turn(a: DVec2, b: DVec2, c: DVec2) -> f64 {
	(b - a).perp_dot(c - a)
}

#[cfg(test)]
mod tests {
	use aiden_math::Vec2;

	use super::*;

	/// Triangles of `corners` (in the z = 0 plane): each triangle's signed
	/// area (counterclockwise positive) and their summed absolute area.
	fn triangulate(corners: &[Vec3]) -> (Vec<f64>, f64) {
		let mut out = Vec::new();
		let count = Triangulator::default().run(corners, &mut out);
		assert_eq!(out.len(), count * 3);
		let flat = |k: u32| {
			let c = corners[k as usize];
			DVec2::new(f64::from(c[0]), f64::from(c[1]))
		};
		let areas: Vec<f64> = out
			.as_chunks::<3>()
			.0
			.iter()
			.map(|t| {
				let [a, b, c] = t.map(flat);
				turn(a, b, c) / 2.0
			})
			.collect();
		let total = areas.iter().map(|a| a.abs()).sum();
		(areas, total)
	}

	fn xy(points: &[Vec2]) -> Vec<Vec3> {
		points.iter().map(|&p| p.extend(0.0)).collect()
	}

	/// A U, area 7: the fan from its first corner spills over the notch.
	const U: [Vec2; 8] = [
		Vec2::new(0.0, 0.0),
		Vec2::new(3.0, 0.0),
		Vec2::new(3.0, 3.0),
		Vec2::new(2.0, 3.0),
		Vec2::new(2.0, 1.0),
		Vec2::new(1.0, 1.0),
		Vec2::new(1.0, 3.0),
		Vec2::new(0.0, 3.0),
	];

	#[test]
	fn concave_polygons_fill_only_their_inside() {
		for start in 0..U.len() {
			let mut ring = U.to_vec();
			ring.rotate_left(start);
			let (areas, total) = triangulate(&xy(&ring));
			assert_eq!(areas.len(), 6, "from corner {start}");
			assert!((total - 7.0).abs() < 1e-9, "from corner {start}: {total}");
			assert!(areas.iter().all(|&a| a > 0.0), "wound like the polygon");
			ring.reverse();
			let (areas, total) = triangulate(&xy(&ring));
			assert!((total - 7.0).abs() < 1e-9, "clockwise from corner {start}: {total}");
			assert!(areas.iter().all(|&a| a < 0.0), "wound like the clockwise polygon");
		}
	}

	#[test]
	fn concave_polygons_in_any_plane() {
		// The U standing in the y-z plane, facing −x.
		let corners: Vec<Vec3> = U.iter().map(|&p| Vec3::new(5.0, p.y, p.x)).collect();
		let mut out = Vec::new();
		assert_eq!(Triangulator::default().run(&corners, &mut out), 6);
		let flat: Vec<Vec3> = U.iter().map(|&p| p.extend(0.0)).collect();
		let mut same = Vec::new();
		Triangulator::default().run(&flat, &mut same);
		let area = |o: &[u32]| -> f64 {
			o.as_chunks::<3>()
				.0
				.iter()
				.map(|t| {
					let [a, b, c] = t.map(|k| DVec2::from(U[k as usize]));
					turn(a, b, c).abs() / 2.0
				})
				.sum()
		};
		assert!((area(&out) - 7.0).abs() < 1e-9);
	}

	#[test]
	fn convex_polygons_fan() {
		let mut out = Vec::new();
		let square =
			xy(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]);
		assert_eq!(Triangulator::default().run(&square, &mut out), 2);
		assert_eq!(out, [0, 1, 2, 0, 2, 3]);
		// A collinear corner keeps the fan.
		out.clear();
		let flat_edge =
			xy(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 1.0)]);
		assert_eq!(Triangulator::default().run(&flat_edge, &mut out), 2);
		// Non-planar quads fan too.
		out.clear();
		let bent = [
			Vec3::new(0.0, 0.0, 0.0),
			Vec3::new(1.0, 0.0, 0.0),
			Vec3::new(1.0, 1.0, 0.5),
			Vec3::new(0.0, 1.0, 0.0),
		];
		assert_eq!(Triangulator::default().run(&bent, &mut out), 2);
	}

	#[test]
	fn degenerate_polygons_give_nothing() {
		let mut out = Vec::new();
		let mut tri = Triangulator::default();
		assert_eq!(tri.run(&xy(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)]), &mut out), 0);
		assert_eq!(
			tri.run(
				&xy(&[
					Vec2::new(0.0, 0.0),
					Vec2::new(1.0, 0.0),
					Vec2::new(2.0, 0.0),
					Vec2::new(3.0, 0.0)
				]),
				&mut out
			),
			0
		);
		assert_eq!(tri.run(&[Vec3::ZERO; 3], &mut out), 0);
		assert_eq!(
			tri.run(
				&xy(&[Vec2::new(0.0, 0.0), Vec2::new(f32::NAN, 0.0), Vec2::new(0.0, 1.0)]),
				&mut out
			),
			0
		);
		assert!(out.is_empty());
		// A bow tie's lobes cancel out, but it has area to draw.
		assert_eq!(
			tri.run(
				&xy(&[
					Vec2::new(0.0, 0.0),
					Vec2::new(1.0, 1.0),
					Vec2::new(1.0, 0.0),
					Vec2::new(0.0, 1.0)
				]),
				&mut out
			),
			2
		);
	}

	#[test]
	fn huge_concave_polygons_stay_bounded() {
		// A comb: 2,000 teeth along the x axis, every valley reflex.
		let mut comb = Vec::new();
		for t in 0..2_000 {
			let x = t as f32 * 2.0;
			comb.extend([Vec2::new(x, 1.0), Vec2::new(x + 1.0, 11.0)]);
		}
		comb.extend([Vec2::new(4_000.0, 1.0), Vec2::new(4_000.0, 0.0), Vec2::new(0.0, 0.0)]);
		let (areas, total) = triangulate(&xy(&comb));
		assert_eq!(areas.len(), comb.len() - 2);
		assert!((total - 24_000.0).abs() < 1e-6, "teeth 20,000 + base 4,000: {total}");
	}
}
