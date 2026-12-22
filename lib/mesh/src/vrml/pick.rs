//! Rays and spheres against the scene as it is posed now: the triangles of
//! every shape instance ([`Instance`]) in its rig node's current frame,
//! hidden ones left out.
//!
//! Picking ([`World::pick`]) meets what draws (both faces; appearance
//! plays no part, §4.6.7.3); collision ([`World::collide`],
//! [`World::ground`]) meets what collides (§6.8): every shape but `Text`,
//! lines and points, nothing below a `Collision` whose `collide` is FALSE,
//! and a `Collision`'s `proxy` in place of its children.

use aiden_math::{Mat3, Mat4, Vec2, Vec3};

use super::{
	eval::{Instance, rig_frame},
	syntax::Fields,
	time,
	world::{Hit, NodeId, World},
};

/// Where a ray first meets the scene.
#[derive(Clone, Copy, Debug)]
pub(super) struct Probe {
	/// The shape instance (index into the evaluation's instances).
	pub(super) instance: u32,
	/// The point, model space.
	pub(super) point:    Vec3,
	/// The surface normal there, model space, unit length.
	pub(super) normal:   Vec3,
	/// The texture coordinate there (0 0 for untextured shapes).
	pub(super) texcoord: Vec2,
	/// How far along the ray (its direction's lengths).
	pub(super) distance: f32,
}

impl World {
	/// What the model-space ray from `origin` along `direction` (unit
	/// length) meets first among the shapes drawn now: the shape instance
	/// (the nodes from a root down to its `Shape`), point, normal, texture
	/// coordinate and distance, and whether a pointing-device sensor or
	/// `Anchor` would take it (§4.6.7.3) with that `Anchor`'s description.
	pub fn pick(&self, origin: Vec3, direction: Vec3) -> Option<Hit> {
		let probe = self.probe(origin, direction, f32::INFINITY, |i| !i.proxy)?;
		let instance = &self.eval.instances[probe.instance as usize];
		let mut path = self.path(instance.trail);
		path.push(instance.shape);
		let lowest = self.lowest(instance.trail);
		let description = lowest
			.anchors
			.iter()
			.map(|&(anchor, _)| self.node(anchor).strs(b"description"))
			.find_map(|d| d.first().filter(|d| !d.is_empty()).cloned());
		Some(Hit {
			path,
			point: probe.point,
			normal: probe.normal,
			texcoord: probe.texcoord,
			distance: probe.distance,
			sensors: !lowest.is_empty(),
			description,
		})
	}

	/// Moves a sphere of `radius` from `from` toward `to` (model space) at
	/// VRML time `now` against the collidable geometry (§6.8, §4.13.4):
	/// None when nothing is in the way, else where the sphere stops,
	/// touching the first surface it meets. The `Collision` nodes above
	/// what it touches send `collideTime`. A sphere already touching a
	/// surface is stopped only when moving into it.
	pub fn collide(&mut self, now: f64, from: Vec3, to: Vec3, radius: f32) -> Option<Vec3> {
		self.advance(now);
		self.settle();
		let (t, instance) = self.sweep(from, to, radius)?;
		self.collided(instance);
		let motion = to - from;
		let skin = radius.max(f32::EPSILON) * 1e-3 / motion.length().max(f32::MIN_POSITIVE);
		Some(from + motion * (t - skin).max(0.0))
	}

	/// How far below `at` (along [`World::down`]) the first collidable
	/// surface is, within `reach`; None when there is none (terrain
	/// following, §6.29).
	pub fn ground(&self, at: Vec3, reach: f32) -> Option<f32> {
		let down = self.down();
		self
			.probe(at, down, reach, |i| self.collidable(i))
			.map(|p| p.distance)
	}

	/// Which way is down for the avatar (§6.53, §6.29): the bound
	/// `Viewpoint`'s frame's −Y in model space (its orientation does not
	/// count), model −Y when none is bound; unit length.
	pub fn down(&self) -> Vec3 {
		self
			.stacks
			.viewpoint
			.last()
			.and_then(|&id| self.placement(id))
			.and_then(|(m, _)| (Mat3::from_mat4(m) * Vec3::NEG_Y).try_normalize())
			.unwrap_or(Vec3::NEG_Y)
	}

	/// The `Collision` nodes (with `collide` TRUE) above shape instance
	/// `instance` send `collideTime` now.
	fn collided(&mut self, instance: u32) {
		let mut entry = self.eval.instances[instance as usize].trail;
		let now = self.now;
		let mut collisions = Vec::new();
		while entry != 0 {
			let t = self.eval.trail[entry as usize];
			if let Some(id) = t.node.filter(|&id| self.node(id).is(b"Collision")) {
				collisions.push(id);
			}
			entry = t.parent;
		}
		for id in collisions {
			self.out(id, b"collideTime", time::time(now));
		}
		self.cascade();
	}

	/// At the first sensing: the `Collision` nodes above what an avatar of
	/// the bound navigation's size at `position` already touches send
	/// `collideTime` (§6.8).
	pub(super) fn collide_at_load(&mut self, position: Vec3) {
		let radius = self.pose.navigation.as_ref().map_or(0.25, |n| n.avatar[0]);
		if let Some(instance) = self.touching(position, radius) {
			self.collided(instance);
		}
	}

	/// The nodes from a root down to trail entry `entry`'s group.
	pub(super) fn path(&self, mut entry: u32) -> Vec<NodeId> {
		let mut path = Vec::new();
		while entry != 0 {
			let t = self.eval.trail[entry as usize];
			path.extend(t.node);
			entry = t.parent;
		}
		path.reverse();
		path
	}

	/// Whether shape instance `i` collides now: collidable, and no
	/// `Collision` above it has `collide` FALSE (§6.8).
	fn collidable(&self, i: &Instance) -> bool {
		if !i.collidable {
			return false;
		}
		let mut entry = i.trail;
		while entry != 0 {
			let t = self.eval.trail[entry as usize];
			if let Some(id) = t.node {
				let node = self.node(id);
				if node.is(b"Collision") && !node.flag(b"collide", true) {
					return false;
				}
			}
			entry = t.parent;
		}
		true
	}

	/// Shape instance `i`'s positions and triangle corners.
	fn triangles(&self, i: &Instance) -> (&[Vec3], &[u32]) {
		let (positions, indices) = if i.proxy {
			(&self.eval.proxy.positions, &self.eval.proxy.indices)
		} else {
			(&self.eval.mesh.positions, &self.eval.mesh.indices)
		};
		let run = i.indices.start as usize..i.indices.end as usize;
		(positions, indices.get(run).unwrap_or_default())
	}

	/// The first hit of the ray from `origin` along `direction` within
	/// `reach` (lengths of `direction`) among the instances `keep` takes.
	pub(super) fn probe(
		&self,
		origin: Vec3,
		direction: Vec3,
		reach: f32,
		keep: impl Fn(&Instance) -> bool,
	) -> Option<Probe> {
		if !origin.is_finite() || !direction.is_finite() || direction == Vec3::ZERO {
			return None;
		}
		let mut best: Option<(f32, u32, usize, f32, f32, Mat4)> = None;
		let mut limit = reach;
		for (k, instance) in self.eval.instances.iter().enumerate() {
			if !keep(instance) {
				continue;
			}
			let Some(m) = rig_frame(&self.pose.nodes, instance.rig) else {
				continue;
			};
			let inverse = m.inverse();
			if !inverse.is_finite() {
				continue;
			}
			let o = inverse.transform_point3(origin);
			let d = inverse.transform_vector3(direction);
			if let Some((lo, hi)) = instance.bounds
				&& !ray_box(o, d, lo, hi, limit)
			{
				continue;
			}
			let (positions, indices) = self.triangles(instance);
			for (c, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
				let [a, b, cc] = tri.map(|j| positions[j as usize]);
				if let Some((t, u, v)) = ray_triangle(o, d, a, b, cc)
					&& t < limit
				{
					limit = t;
					best = Some((t, k as u32, c, u, v, m));
				}
			}
		}
		let (t, k, c, u, v, m) = best?;
		let instance = &self.eval.instances[k as usize];
		let (positions, indices) = self.triangles(instance);
		let tri = &indices[c * 3..c * 3 + 3];
		let w = 1.0 - u - v;
		let weigh = |x: Vec3, y: Vec3, z: Vec3| x * w + y * u + z * v;
		let corner = |j: usize| tri[j] as usize;
		let to_model = normal_matrix(Mat3::from_mat4(m));
		let face = {
			let [a, b, cc] = [0, 1, 2].map(|j| positions[corner(j)]);
			(b - a).cross(cc - a)
		};
		let smooth = if instance.proxy {
			Vec3::ZERO
		} else {
			let n = &self.eval.mesh.normals;
			weigh(n[corner(0)], n[corner(1)], n[corner(2)])
		};
		let local = if smooth.length_squared() > 1e-12 {
			smooth
		} else {
			face
		};
		let normal = (to_model * local).normalize_or_zero();
		let texcoord = match (&self.eval.mesh.uvs, instance.proxy) {
			(Some(uvs), false) => {
				let [a, b, cc] = [0, 1, 2].map(|j| uvs[corner(j)]);
				a * w + b * u + cc * v
			},
			_ => Vec2::ZERO,
		};
		Some(Probe {
			instance: k,
			point: origin + direction * t,
			normal,
			texcoord,
			distance: t * direction.length(),
		})
	}

	/// The first contact of a sphere of `radius` moving from `from` to `to`
	/// with collidable geometry: the fraction of the way, and the instance
	/// touched.
	fn sweep(&self, from: Vec3, to: Vec3, radius: f32) -> Option<(f32, u32)> {
		let motion = to - from;
		if !from.is_finite() || !motion.is_finite() || motion == Vec3::ZERO || radius.is_nan() {
			return None;
		}
		let radius = radius.max(0.0);
		let reach = (from.min(to) - radius, from.max(to) + radius);
		let mut best: Option<(f32, u32)> = None;
		for (k, instance) in self.eval.instances.iter().enumerate() {
			if !self.collidable(instance) {
				continue;
			}
			let Some(m) = rig_frame(&self.pose.nodes, instance.rig) else {
				continue;
			};
			if let Some((lo, hi)) = instance.bounds {
				let (lo, hi) = transform_box(m, lo, hi);
				if lo.cmpgt(reach.1).any() || hi.cmplt(reach.0).any() {
					continue;
				}
			}
			let (positions, indices) = self.triangles(instance);
			for tri in indices.as_chunks::<3>().0 {
				let [a, b, c] = tri.map(|j| m.transform_point3(positions[j as usize]));
				if let Some(t) = sweep_triangle(from, motion, radius, a, b, c)
					&& best.is_none_or(|(b, _)| t < b)
				{
					best = Some((t, k as u32));
				}
			}
		}
		best
	}

	/// The collidable instance nearest a sphere at `center` of `radius`
	/// that touches it.
	fn touching(&self, center: Vec3, radius: f32) -> Option<u32> {
		let mut best: Option<(f32, u32)> = None;
		for (k, instance) in self.eval.instances.iter().enumerate() {
			if !self.collidable(instance) {
				continue;
			}
			let Some(m) = rig_frame(&self.pose.nodes, instance.rig) else {
				continue;
			};
			let (positions, indices) = self.triangles(instance);
			for tri in indices.as_chunks::<3>().0 {
				let [a, b, c] = tri.map(|j| m.transform_point3(positions[j as usize]));
				let d = closest_on_triangle(center, a, b, c).distance(center);
				if d < radius && best.is_none_or(|(b, _)| d < b) {
					best = Some((d, k as u32));
				}
			}
		}
		best.map(|(_, k)| k)
	}
}

/// The inverse transpose of `linear` (itself when singular): how normals
/// transform.
fn normal_matrix(linear: Mat3) -> Mat3 {
	let det = linear.determinant();
	if det.is_finite() && det.abs() > f32::MIN_POSITIVE {
		linear.inverse().transpose()
	} else {
		linear
	}
}

/// The box around `lo`..`hi` moved by `m`.
fn transform_box(m: Mat4, lo: Vec3, hi: Vec3) -> (Vec3, Vec3) {
	let center = m.transform_point3((lo + hi) * 0.5);
	let half = (hi - lo) * 0.5;
	let linear = Mat3::from_mat4(m);
	let extent =
		linear.x_axis.abs() * half.x + linear.y_axis.abs() * half.y + linear.z_axis.abs() * half.z;
	(center - extent, center + extent)
}

/// Whether the ray `o + t·d`, 0 ≤ t ≤ `limit`, crosses the box `lo`..`hi`.
fn ray_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3, limit: f32) -> bool {
	let (mut near, mut far) = (0.0f32, limit);
	for axis in 0..3 {
		if d[axis] == 0.0 {
			if o[axis] < lo[axis] || o[axis] > hi[axis] {
				return false;
			}
			continue;
		}
		let (a, b) = ((lo[axis] - o[axis]) / d[axis], (hi[axis] - o[axis]) / d[axis]);
		near = near.max(a.min(b));
		far = far.min(a.max(b));
		if near > far {
			return false;
		}
	}
	true
}

/// Where the ray `o + t·d` meets triangle `a b c` (either face): `t > 0`
/// and the barycentric weights of `b` and `c` (Möller–Trumbore).
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, f32, f32)> {
	let (e1, e2) = (b - a, c - a);
	let p = d.cross(e2);
	let det = e1.dot(p);
	if det == 0.0 || !det.is_finite() {
		return None;
	}
	let inv = 1.0 / det;
	let s = o - a;
	let u = s.dot(p) * inv;
	if !(0.0..=1.0).contains(&u) {
		return None;
	}
	let q = s.cross(e1);
	let v = d.dot(q) * inv;
	if v < 0.0 || u + v > 1.0 {
		return None;
	}
	let t = e2.dot(q) * inv;
	(t > 0.0).then_some((t, u, v))
}

/// The point of triangle `a b c` nearest `p` (Ericson, Real-Time Collision
/// Detection 5.1.5).
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
	let (ab, ac, ap) = (b - a, c - a, p - a);
	let (d1, d2) = (ab.dot(ap), ac.dot(ap));
	if d1 <= 0.0 && d2 <= 0.0 {
		return a;
	}
	let bp = p - b;
	let (d3, d4) = (ab.dot(bp), ac.dot(bp));
	if d3 >= 0.0 && d4 <= d3 {
		return b;
	}
	let vc = d1 * d4 - d3 * d2;
	if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
		return a + ab * (d1 / (d1 - d3));
	}
	let cp = p - c;
	let (d5, d6) = (ab.dot(cp), ac.dot(cp));
	if d6 >= 0.0 && d5 <= d6 {
		return c;
	}
	let vb = d5 * d2 - d1 * d6;
	if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
		return a + ac * (d2 / (d2 - d6));
	}
	let va = d3 * d6 - d5 * d4;
	if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
		return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
	}
	let denom = 1.0 / (va + vb + vc);
	a + ab * (vb * denom) + ac * (vc * denom)
}

/// The smallest root of `a·t² + b·t + c` in 0..=1.
fn first_root(a: f32, b: f32, c: f32) -> Option<f32> {
	if a.abs() < f32::MIN_POSITIVE {
		return None;
	}
	let disc = b * b - 4.0 * a * c;
	if disc < 0.0 {
		return None;
	}
	let root = disc.sqrt();
	let (r1, r2) = ((-b - root) / (2.0 * a), (-b + root) / (2.0 * a));
	let (r1, r2) = (r1.min(r2), r1.max(r2));
	[r1, r2].into_iter().find(|r| (0.0..=1.0).contains(r))
}

/// When (the fraction of `v`) a sphere of radius `r` moving from `p` by `v`
/// first touches triangle `a b c`: its face, an edge or a corner (after
/// Fauerby, "Improved Collision detection and Response"). A sphere already
/// touching it counts at 0 when moving into it, else not at all.
fn sweep_triangle(p: Vec3, v: Vec3, r: f32, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
	let n = (b - a).cross(c - a).try_normalize()?;
	let dist = n.dot(p - a);
	if dist.abs() < r {
		let q = closest_on_triangle(p, a, b, c);
		if q.distance_squared(p) < r * r {
			return (v.dot(q - p) > 0.0).then_some(0.0);
		}
	} else {
		let side = dist.signum();
		let approach = n.dot(v) * side;
		if approach < 0.0 {
			let t = (dist.abs() - r) / -approach;
			if t <= 1.0 {
				let contact = p + v * t - n * (side * r);
				let inside = [(a, b), (b, c), (c, a)]
					.iter()
					.all(|&(x, y)| (y - x).cross(contact - x).dot(n) >= 0.0);
				if inside {
					return Some(t);
				}
			}
		}
	}
	let mut best: Option<f32> = None;
	let mut keep = |t: Option<f32>| {
		if let Some(t) = t
			&& best.is_none_or(|b| t < b)
		{
			best = Some(t);
		}
	};
	let vv = v.length_squared();
	for x in [a, b, c] {
		keep(first_root(vv, 2.0 * v.dot(p - x), (x - p).length_squared() - r * r));
	}
	for (x, y) in [(a, b), (b, c), (c, a)] {
		let edge = y - x;
		let base = x - p;
		let (ee, ev, eb) = (edge.length_squared(), edge.dot(v), edge.dot(base));
		// Fauerby's edge quadratic: a = (edge·v)² − |edge|²·|v|².
		let a2 = ev.mul_add(ev, -(ee * vv));
		let t = first_root(
			a2,
			ee * 2.0 * v.dot(base) - 2.0 * ev * eb,
			ee * (r * r - base.length_squared()) + eb * eb,
		);
		if let Some(t) = t {
			let f = (ev * t - eb) / ee;
			if (0.0..=1.0).contains(&f) {
				keep(Some(t));
			}
		}
	}
	best
}
