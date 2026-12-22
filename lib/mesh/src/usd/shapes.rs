//! Tessellation of `UsdGeom`'s implicit gprims (Cube, Sphere, Cylinder, Cone,
//! Capsule, their `_1` variants, Plane), cubic curve bases (bezier,
//! b-spline, Catmull-Rom, Hermite) and NURBS curves and patches.

use aiden_math::DVec3;

/// Segments around a round gprim.
const SLICES: usize = 32;

/// Rings from pole to pole of a sphere.
const STACKS: usize = 16;

/// Samples per cubic curve segment.
pub const CURVE_STEPS: usize = 8;

/// Triangles with normals, counterclockwise seen from outside.
#[derive(Default)]
pub struct Soup {
	/// Corner positions.
	pub positions: Vec<DVec3>,
	/// Unit normals, one per position.
	pub normals:   Vec<DVec3>,
	/// Three indices per triangle.
	pub indices:   Vec<u32>,
}

impl Soup {
	/// Adds a vertex; returns its index.
	fn vertex(&mut self, p: DVec3, n: DVec3) -> u32 {
		self.positions.push(p);
		self.normals.push(n.normalize_or_zero());
		(self.positions.len() - 1) as u32
	}

	/// Adds the triangles of a grid of `rows × cols` vertices starting at
	/// `first` (row-major), rows advancing counterclockwise.
	fn grid(&mut self, first: u32, rows: usize, cols: usize) {
		for r in 0..rows.saturating_sub(1) {
			for c in 0..cols.saturating_sub(1) {
				let a = first + (r * cols + c) as u32;
				let b = a + cols as u32;
				self.indices.extend([a, b, b + 1, a, b + 1, a + 1]);
			}
		}
	}
}

/// Maps (u, v, w) to model space with w along `axis` (`X`, `Y`, `Z`),
/// keeping the frame right-handed.
pub fn frame(axis: &str) -> fn(DVec3) -> DVec3 {
	match axis {
		"X" => |p| DVec3::new(p.z, p.x, p.y),
		"Y" => |p| DVec3::new(p.y, p.z, p.x),
		_ => |p| p,
	}
}

/// A cube of edge `size` centered on the origin.
pub fn cube(size: f64) -> Soup {
	let h = size / 2.0;
	let mut soup = Soup::default();
	let faces = [
		(DVec3::X, DVec3::Y, DVec3::Z),
		(DVec3::NEG_X, DVec3::Z, DVec3::Y),
		(DVec3::Y, DVec3::Z, DVec3::X),
		(DVec3::NEG_Y, DVec3::X, DVec3::Z),
		(DVec3::Z, DVec3::X, DVec3::Y),
		(DVec3::NEG_Z, DVec3::Y, DVec3::X),
	];
	for (n, u, v) in faces {
		let first = soup.positions.len() as u32;
		for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
			soup.vertex((n + u * su + v * sv) * h, n);
		}
		soup
			.indices
			.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
	}
	soup
}

/// Rings of a body of revolution about w: (angle from +w, ring center
/// along w, radius) per ring, from the top down; normals point away from
/// the ring centers at the given angle.
fn revolve(rings: &[(f64, f64, f64)], map: fn(DVec3) -> DVec3, soup: &mut Soup) {
	let first = soup.positions.len() as u32;
	for &(theta, center, radius) in rings {
		let (st, ct) = theta.sin_cos();
		for j in 0..=SLICES {
			let phi = std::f64::consts::TAU * j as f64 / SLICES as f64;
			let (sp, cp) = phi.sin_cos();
			let n = DVec3::new(st * cp, st * sp, ct);
			let p = DVec3::new(radius * st * cp, radius * st * sp, center + radius * ct);
			soup.vertex(map(p), map(n));
		}
	}
	soup.grid(first, rings.len(), SLICES + 1);
}

/// A sphere of `radius`.
pub fn sphere(radius: f64) -> Soup {
	let rings: Vec<(f64, f64, f64)> = (0..=STACKS)
		.map(|i| (std::f64::consts::PI * i as f64 / STACKS as f64, 0.0, radius))
		.collect();
	let mut soup = Soup::default();
	revolve(&rings, |p| p, &mut soup);
	soup
}

/// A capsule: a tube of `height` between hemispheres of `bottom` and `top`
/// radius, along `axis`.
pub fn capsule(bottom: f64, top: f64, height: f64, axis: &str) -> Soup {
	let half = STACKS / 2;
	let mut rings = Vec::with_capacity(STACKS + 2);
	for i in 0..=half {
		rings.push((std::f64::consts::PI * i as f64 / STACKS as f64, height / 2.0, top));
	}
	for i in half..=STACKS {
		rings.push((std::f64::consts::PI * i as f64 / STACKS as f64, -height / 2.0, bottom));
	}
	let mut soup = Soup::default();
	revolve(&rings, frame(axis), &mut soup);
	soup
}

/// A cylinder (or cone, `top` 0) of `height` along `axis`, capped.
pub fn cylinder(bottom: f64, top: f64, height: f64, axis: &str) -> Soup {
	let map = frame(axis);
	let mut soup = Soup::default();
	let h = height / 2.0;
	let first = soup.positions.len() as u32;
	for (w, r) in [(h, top), (-h, bottom)] {
		for j in 0..=SLICES {
			let phi = std::f64::consts::TAU * j as f64 / SLICES as f64;
			let (sp, cp) = phi.sin_cos();
			let radial = DVec3::new(cp, sp, 0.0);
			let n = radial * height + DVec3::Z * (bottom - top);
			soup.vertex(map(radial * r + DVec3::Z * w), map(n));
		}
	}
	soup.grid(first, 2, SLICES + 1);
	for (w, r, up) in [(h, top, true), (-h, bottom, false)] {
		if r <= 0.0 {
			continue;
		}
		let n = if up { DVec3::Z } else { DVec3::NEG_Z };
		let center = soup.vertex(map(DVec3::Z * w), map(n));
		for j in 0..=SLICES {
			let phi = std::f64::consts::TAU * j as f64 / SLICES as f64;
			let (sp, cp) = phi.sin_cos();
			soup.vertex(map(DVec3::new(cp * r, sp * r, w)), map(n));
		}
		for j in 0..SLICES as u32 {
			let (a, b) = (center + 1 + j, center + 2 + j);
			if up {
				soup.indices.extend([center, a, b]);
			} else {
				soup.indices.extend([center, b, a]);
			}
		}
	}
	soup
}

/// A plane of `width` (along the first axis across `axis`) by `length`,
/// facing +`axis`.
pub fn plane(width: f64, length: f64, axis: &str) -> Soup {
	let map = frame(axis);
	let mut soup = Soup::default();
	let (w, l) = (width / 2.0, length / 2.0);
	for (u, v) in [(-w, -l), (w, -l), (w, l), (-w, l)] {
		soup.vertex(map(DVec3::new(u, v, 0.0)), map(DVec3::Z));
	}
	soup.indices.extend([0, 1, 2, 0, 2, 3]);
	soup
}

/// A cubic basis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
	/// Bezier: segments of four, sharing ends.
	Bezier,
	/// Uniform b-spline.
	Bspline,
	/// Catmull-Rom.
	CatmullRom,
}

/// The polyline of one cubic curve over `cv` control vertices: `periodic`
/// closes it, `pinned` makes b-spline and Catmull-Rom curves reach their
/// end points.
pub fn cubic(cv: &[DVec3], basis: Basis, periodic: bool, pinned: bool) -> Vec<DVec3> {
	let n = cv.len();
	let mut out = Vec::new();
	let at = |i: usize| cv[i % n];
	match basis {
		Basis::Bezier => {
			let segments = if periodic {
				n / 3
			} else {
				n.saturating_sub(1) / 3
			};
			for s in 0..segments {
				let p = [at(3 * s), at(3 * s + 1), at(3 * s + 2), at(3 * s + 3)];
				sample(&mut out, s == 0, |t| {
					let u = 1.0 - t;
					p[0] * (u * u * u)
						+ p[1] * (3.0 * u * u * t)
						+ p[2] * (3.0 * u * t * t)
						+ p[3] * (t * t * t)
				});
			}
		},
		Basis::Bspline | Basis::CatmullRom => {
			let mut pts: Vec<DVec3> = cv.to_vec();
			if pinned && !periodic && n >= 2 {
				pts.insert(0, cv[0] * 2.0 - cv[1]);
				pts.push(cv[n - 1] * 2.0 - cv[n - 2]);
			}
			let m = pts.len();
			let segments = if periodic { m } else { m.saturating_sub(3) };
			for s in 0..segments {
				let p = [pts[s % m], pts[(s + 1) % m], pts[(s + 2) % m], pts[(s + 3) % m]];
				if basis == Basis::Bspline {
					sample(&mut out, s == 0, |t| {
						let (t2, t3) = (t * t, t * t * t);
						(p[0] * (1.0 - t).powi(3)
							+ p[1] * (3.0 * t3 - 6.0 * t2 + 4.0)
							+ p[2] * (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0)
							+ p[3] * t3)
							/ 6.0
					});
				} else {
					sample(&mut out, s == 0, |t| {
						let (t2, t3) = (t * t, t * t * t);
						(p[1] * 2.0
							+ (p[2] - p[0]) * t
							+ (p[0] * 2.0 - p[1] * 5.0 + p[2] * 4.0 - p[3]) * t2
							+ (p[1] * 3.0 - p[0] - p[2] * 3.0 + p[3]) * t3)
							* 0.5
					});
				}
			}
		},
	}
	out
}

/// The polyline of a Hermite curve: positions and tangents per point.
pub fn hermite(points: &[DVec3], tangents: &[DVec3]) -> Vec<DVec3> {
	let mut out = Vec::new();
	for s in 0..points.len().saturating_sub(1) {
		let (p0, p1) = (points[s], points[s + 1]);
		let m0 = tangents.get(s).copied().unwrap_or(DVec3::ZERO);
		let m1 = tangents.get(s + 1).copied().unwrap_or(DVec3::ZERO);
		sample(&mut out, s == 0, |t| {
			let (t2, t3) = (t * t, t * t * t);
			p0 * (2.0 * t3 - 3.0 * t2 + 1.0)
				+ m0 * (t3 - 2.0 * t2 + t)
				+ p1 * (-2.0 * t3 + 3.0 * t2)
				+ m1 * (t3 - t2)
		});
	}
	out
}

/// Appends samples of `f` over 0..=1 (skipping t = 0 unless `first`).
fn sample(out: &mut Vec<DVec3>, first: bool, f: impl Fn(f64) -> DVec3) {
	for k in usize::from(!first)..=CURVE_STEPS {
		out.push(f(k as f64 / CURVE_STEPS as f64));
	}
}

/// The knot span holding `t` for degree `p` over `n` control points.
fn span(knots: &[f64], n: usize, p: usize, t: f64) -> usize {
	if t >= knots[n] {
		return n - 1;
	}
	let mut s = p;
	while s + 1 < n && knots[s + 1] <= t {
		s += 1;
	}
	s
}

/// The `p + 1` nonzero B-spline basis values at `t` in span `s` (The NURBS
/// Book, A2.2).
fn basis(knots: &[f64], s: usize, p: usize, t: f64, out: &mut Vec<f64>) {
	out.clear();
	out.resize(p + 1, 0.0);
	out[0] = 1.0;
	let mut left = vec![0.0; p + 1];
	let mut right = vec![0.0; p + 1];
	for j in 1..=p {
		left[j] = t - knots[s + 1 - j];
		right[j] = knots[s + j] - t;
		let mut saved = 0.0;
		for r in 0..j {
			let denom = right[r + 1] + left[j - r];
			let temp = if denom == 0.0 { 0.0 } else { out[r] / denom };
			out[r] = saved + right[r + 1] * temp;
			saved = left[j - r] * temp;
		}
		out[j] = saved;
	}
}

/// Whether `order` and `knots` describe a curve over `n` points.
fn valid(n: usize, order: usize, knots: &[f64]) -> bool {
	order >= 2 && n >= order && knots.len() == n + order && knots.is_sorted()
}

/// The polyline of a rational B-spline curve; empty when malformed.
pub fn nurbs_curve(
	points: &[DVec3],
	weights: Option<&[f64]>,
	order: usize,
	knots: &[f64],
) -> Vec<DVec3> {
	let n = points.len();
	if !valid(n, order, knots) {
		return Vec::new();
	}
	let p = order - 1;
	let (t0, t1) = (knots[p], knots[n]);
	let samples = ((n - p) * CURVE_STEPS).clamp(2, 4096);
	let mut out = Vec::with_capacity(samples + 1);
	let mut b = Vec::new();
	for k in 0..=samples {
		let t = t0 + (t1 - t0) * k as f64 / samples as f64;
		let s = span(knots, n, p, t);
		basis(knots, s, p, t, &mut b);
		let (mut sum, mut w) = (DVec3::ZERO, 0.0);
		for (j, &bj) in b.iter().enumerate() {
			let i = s - p + j;
			let wi = weights.and_then(|ws| ws.get(i).copied()).unwrap_or(1.0);
			sum += points[i] * (bj * wi);
			w += bj * wi;
		}
		if w != 0.0 {
			out.push(sum / w);
		}
	}
	out
}

/// A NURBS patch's control net: `nu × nv` points, u varying fastest.
pub struct Patch<'a> {
	/// Control points.
	pub points:  &'a [DVec3],
	/// Optional weights.
	pub weights: Option<&'a [f64]>,
	/// Points along u and v.
	pub count:   [usize; 2],
	/// Orders along u and v.
	pub order:   [usize; 2],
	/// Knots along u and v.
	pub knots:   [&'a [f64]; 2],
}

/// Samples a NURBS patch: a grid of positions (u fastest) and its size;
/// None when malformed.
pub fn nurbs_patch(patch: &Patch<'_>) -> Option<(Vec<DVec3>, [usize; 2])> {
	let [nu, nv] = patch.count;
	if patch.points.len() != nu.checked_mul(nv)? {
		return None;
	}
	for k in 0..2 {
		if !valid(patch.count[k], patch.order[k], patch.knots[k]) {
			return None;
		}
	}
	let samples: [usize; 2] =
		std::array::from_fn(|k| ((patch.count[k] - patch.order[k] + 1) * 4 + 1).clamp(2, 129));
	let mut grid = Vec::with_capacity(samples[0] * samples[1]);
	let (mut bu, mut bv) = (Vec::new(), Vec::new());
	let p = [patch.order[0] - 1, patch.order[1] - 1];
	let range = |k: usize| (patch.knots[k][p[k]], patch.knots[k][patch.count[k]]);
	let (u0, u1) = range(0);
	let (v0, v1) = range(1);
	for j in 0..samples[1] {
		let v = v0 + (v1 - v0) * j as f64 / (samples[1] - 1) as f64;
		let sv = span(patch.knots[1], nv, p[1], v);
		basis(patch.knots[1], sv, p[1], v, &mut bv);
		for i in 0..samples[0] {
			let u = u0 + (u1 - u0) * i as f64 / (samples[0] - 1) as f64;
			let su = span(patch.knots[0], nu, p[0], u);
			basis(patch.knots[0], su, p[0], u, &mut bu);
			let (mut sum, mut w) = (DVec3::ZERO, 0.0);
			for (b, &nb) in bv.iter().enumerate() {
				for (a, &na) in bu.iter().enumerate() {
					let index = (sv - p[1] + b) * nu + (su - p[0] + a);
					let wi = patch
						.weights
						.and_then(|ws| ws.get(index).copied())
						.unwrap_or(1.0);
					let k = na * nb * wi;
					sum += patch.points[index] * k;
					w += k;
				}
			}
			grid.push(if w == 0.0 { sum } else { sum / w });
		}
	}
	Some((grid, samples))
}
