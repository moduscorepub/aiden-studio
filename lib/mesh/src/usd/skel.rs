//! `UsdSkel`: a skinned mesh drawn at its skeleton's pose — the bound
//! `SkelAnimation` at the stage time (its earliest sample when the stage
//! names none), else the rest pose — with linear blend skinning
//! (`primvars:skel:jointIndices`/`jointWeights`, `geomBindTransform`,
//! `skel:joints` order) after the animation's blend shape weights.

use aiden_hash::HashMap;
use aiden_math::{DMat3, DMat4, DQuat, DVec3};

use super::{
	compose::Index,
	geom::{Interp, Scene, matrix},
	layer::Name,
};

impl Scene<'_, '_, '_> {
	/// Matrices of a `matrix4d[]` attribute.
	fn matrices(&self, index: &Index, name: &str) -> Vec<DMat4> {
		self
			.doubles(index, name)
			.unwrap_or_default()
			.as_chunks::<16>()
			.0
			.iter()
			.filter_map(|m| matrix(m))
			.collect()
	}

	/// Poses `points` (the mesh's, flattened) by the skeleton at `skeleton`
	/// and returns the skeleton's world transform (the posed points' space)
	/// and the per-point linear parts of the skinning (for normals). None
	/// when the binding is unusable; the mesh then draws unposed.
	pub(super) fn skin(
		&mut self,
		mesh: &Index,
		points: &mut [f32],
		skeleton: &[Name],
		animation: Option<&[Name]>,
	) -> Option<(DMat4, Vec<DMat3>)> {
		let skel = self.stage.prim_at(skeleton)?;
		let joints = self.tokens(&skel, "joints")?;
		let n = joints.len();
		let bind = self.matrices(&skel, "bindTransforms");
		if bind.len() != n {
			return None;
		}
		let rest = self.matrices(&skel, "restTransforms");
		let by_name: HashMap<&str, usize> =
			joints.iter().enumerate().map(|(i, j)| (&**j, i)).collect();
		let parent = |j: usize| -> Option<usize> {
			joints[j]
				.rsplit_once('/')
				.and_then(|(p, _)| by_name.get(p).copied())
		};
		// Local transforms: rest, else derived from the bind pose.
		let mut local: Vec<DMat4> = (0..n)
			.map(|j| match rest.get(j) {
				Some(&r) if rest.len() == n => r,
				_ => match parent(j) {
					Some(p) => bind[p].inverse() * bind[j],
					None => bind[j],
				},
			})
			.collect();
		let source = self
			.stage
			.targets(&skel, "skel:animationSource", false)
			.into_iter()
			.next()
			.map(|t| t.prim)
			.or_else(|| animation.map(<[Name]>::to_vec));
		let mut shape_weights: HashMap<Box<str>, f32> = HashMap::default();
		if let Some(anim) = source.and_then(|p| self.stage.prim_at(&p)) {
			let names = self.tokens(&anim, "joints").unwrap_or_default();
			let t = self.doubles(&anim, "translations").unwrap_or_default();
			let r = self.doubles(&anim, "rotations").unwrap_or_default();
			let s = self.doubles(&anim, "scales").unwrap_or_default();
			for (k, name) in names.iter().enumerate() {
				let Some(&j) = by_name.get(&**name) else {
					continue;
				};
				let (rs, rr, rt) = local[j].to_scale_rotation_translation();
				let tr = t
					.get(3 * k..3 * k + 3)
					.map_or(rt, |v| DVec3::new(v[0], v[1], v[2]));
				let rot = r
					.get(4 * k..4 * k + 4)
					.map(|v| DQuat::from_xyzw(v[0], v[1], v[2], v[3]))
					.filter(|q| q.length_squared() > 0.0)
					.map_or(rr, DQuat::normalize);
				let sc = s
					.get(3 * k..3 * k + 3)
					.map_or(rs, |v| DVec3::new(v[0], v[1], v[2]));
				local[j] = DMat4::from_scale_rotation_translation(sc, rot, tr);
			}
			let shapes = self.tokens(&anim, "blendShapes").unwrap_or_default();
			let weights = self.floats(&anim, "blendShapeWeights").unwrap_or_default();
			for (name, w) in shapes.into_iter().zip(weights) {
				shape_weights.insert(name, w);
			}
		}
		// Skeleton-space joint transforms (parents first; deeper paths
		// later is the order USD requires).
		let mut posed: Vec<Option<DMat4>> = vec![None; n];
		for j in 0..n {
			let mut chain = vec![j];
			while let Some(p) = parent(*chain.last().unwrap_or(&j)) {
				if posed[p].is_some() || chain.contains(&p) || chain.len() > n {
					break;
				}
				chain.push(p);
			}
			for &c in chain.iter().rev() {
				if posed[c].is_none() {
					let base = parent(c).and_then(|p| posed[p]).unwrap_or(DMat4::IDENTITY);
					posed[c] = Some(base * local[c]);
				}
			}
		}
		let skinning: Vec<DMat4> = (0..n)
			.map(|j| {
				let b = bind[j];
				let inv = if b.determinant() == 0.0 {
					DMat4::IDENTITY
				} else {
					b.inverse()
				};
				posed[j].unwrap_or(b) * inv
			})
			.collect();
		self.blend_shapes(mesh, points, &shape_weights);
		let count = points.len() / 3;
		let element = self
			.stage
			.prop_meta(mesh, "primvars:skel:jointIndices", "elementSize")
			.and_then(super::layer::Value::real)
			.map_or(1, |e| e.max(1.0) as usize);
		let indices = self.elements(mesh, "primvars:skel:jointIndices", 1, Interp::Vertex)?;
		let weights = self.elements(mesh, "primvars:skel:jointWeights", 1, Interp::Vertex)?;
		let order: Option<Vec<Option<usize>>> = self.tokens(mesh, "skel:joints").map(|names| {
			names
				.iter()
				.map(|name| by_name.get(&**name).copied())
				.collect()
		});
		let geom_bind = self
			.doubles(mesh, "primvars:skel:geomBindTransform")
			.and_then(|m| matrix(&m))
			.unwrap_or(DMat4::IDENTITY);
		let rigid = indices.interp == Interp::Constant;
		let mut rotations = Vec::with_capacity(count);
		for p in 0..count {
			let base = if rigid { 0 } else { p * element };
			let mut m = DMat4::ZERO;
			let mut total = 0.0;
			for k in 0..element {
				let (Some(ix), Some(w)) = (indices.get(base + k), weights.get(base + k)) else {
					continue;
				};
				let w = f64::from(w[0]);
				let joint = ix[0] as usize;
				let joint = match &order {
					Some(order) => order.get(joint).copied().flatten(),
					None => Some(joint),
				};
				let Some(skin) = joint.and_then(|j| skinning.get(j)) else {
					continue;
				};
				if w != 0.0 {
					m += *skin * w;
					total += w;
				}
			}
			let m = if total > 0.0 {
				m * (1.0 / total)
			} else {
				DMat4::IDENTITY
			};
			let full = m * geom_bind;
			let at = 3 * p;
			let v =
				DVec3::new(f64::from(points[at]), f64::from(points[at + 1]), f64::from(points[at + 2]));
			let posed = full.transform_point3(v);
			points[at] = posed.x as f32;
			points[at + 1] = posed.y as f32;
			points[at + 2] = posed.z as f32;
			let linear = DMat3::from_mat4(full);
			rotations.push(if linear.determinant() == 0.0 {
				linear
			} else {
				linear.inverse().transpose()
			});
		}
		Some((self.world_of(skeleton), rotations))
	}

	/// Adds the mesh's blend shapes (`skel:blendShapes` with their
	/// `skel:blendShapeTargets`) at the animation's weights.
	fn blend_shapes(&mut self, mesh: &Index, points: &mut [f32], weights: &HashMap<Box<str>, f32>) {
		if weights.is_empty() {
			return;
		}
		let Some(names) = self.tokens(mesh, "skel:blendShapes") else {
			return;
		};
		let targets = self.stage.targets(mesh, "skel:blendShapeTargets", false);
		for (name, target) in names.iter().zip(targets) {
			let Some(&w) = weights.get(name).filter(|w| **w != 0.0) else {
				continue;
			};
			let Some(shape) = self.stage.prim_at(&target.prim) else {
				continue;
			};
			let Some(offsets) = self.floats(&shape, "offsets") else {
				continue;
			};
			let indices = self.ints(&shape, "pointIndices");
			for (k, o) in offsets.as_chunks::<3>().0.iter().enumerate() {
				let point = match &indices {
					Some(ix) => match ix.get(k).and_then(|&i| usize::try_from(i).ok()) {
						Some(i) => i,
						None => continue,
					},
					None => k,
				};
				if let Some(p) = points.get_mut(3 * point..3 * point + 3) {
					p[0] += w * o[0];
					p[1] += w * o[1];
					p[2] += w * o[2];
				}
			}
		}
	}
}
