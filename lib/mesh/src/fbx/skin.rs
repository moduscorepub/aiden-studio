//! Skinning at the pose the file stores: each cluster moves its control
//! points by its bone's displacement from the bind pose, expressed in the
//! mesh's bind space; the displacements are blended linearly or as dual
//! quaternions (`SkinningType`), or mixed per point (`Blend`).

use aiden_math::{DMat3, DMat4, DQuat, DVec3, DVec4};

/// The blended displacement of one control point.
#[derive(Clone, Copy)]
pub struct Blend {
	/// Weighted sum of the matrices.
	linear: DMat4,
	/// Sum of the weights.
	weight: f64,
	/// Weighted sum of the rotations (the dual quaternion's real part), sign
	/// aligned with the first.
	real:   DVec4,
	/// Weighted sum of the dual parts.
	dual:   DVec4,
	/// Weighted sum of the scales.
	scale:  DVec3,
}

impl Default for Blend {
	fn default() -> Self {
		Self {
			linear: DMat4::ZERO,
			weight: 0.0,
			real:   DVec4::ZERO,
			dual:   DVec4::ZERO,
			scale:  DVec3::ZERO,
		}
	}
}

impl Blend {
	/// Adds `displacement` (its decomposition `parts`) with weight `w`.
	pub fn add(&mut self, displacement: DMat4, parts: (DVec3, DQuat, DVec3), w: f64) {
		let (scale, rotation, translation) = parts;
		self.linear += displacement * w;
		self.weight += w;
		let real = DVec4::from(rotation);
		let sign = if self.real.dot(real) < 0.0 { -1.0 } else { 1.0 };
		let dual =
			DQuat::from_xyzw(translation.x, translation.y, translation.z, 0.0) * rotation * 0.5;
		self.real += real * (w * sign);
		self.dual += DVec4::from(dual) * (w * sign);
		self.scale += scale * w;
	}

	/// The blended displacement, `dual` (0..=1) of it by dual quaternions;
	/// None when no weight reached the point.
	pub fn finish(&self, dual: f64) -> Option<DMat4> {
		if self.weight == 0.0 {
			return None;
		}
		let linear = self.linear * self.weight.recip();
		if dual <= 0.0 {
			return Some(linear);
		}
		let length = self.real.length();
		if length == 0.0 {
			return Some(linear);
		}
		let real = DQuat::from_vec4(self.real / length);
		let d = DQuat::from_vec4(self.dual / length);
		let t = d * real.conjugate() * 2.0;
		let scale = self.scale * self.weight.recip();
		let quaternion = DMat4::from_scale_rotation_translation(scale, real, t.xyz());
		Some(if dual >= 1.0 {
			quaternion
		} else {
			linear * (1.0 - dual) + quaternion * dual
		})
	}
}

/// The displacement a bone at `bone` (global) gives the points of a mesh
/// bound with cluster matrices `transform` (`TransformLink⁻¹ · mesh bind`,
/// as the SDK writes it) and `link` (the bone's bind global), in the
/// mesh's bind space, with its decomposition; None when singular.
pub fn displacement(
	bone: DMat4,
	transform: DMat4,
	link: DMat4,
) -> Option<(DMat4, (DVec3, DQuat, DVec3))> {
	if transform.determinant() == 0.0 || link.determinant() == 0.0 {
		return None;
	}
	let m = transform.inverse() * link.inverse() * bone * transform;
	if !m.is_finite() {
		return None;
	}
	let linear = DMat3::from_mat4(m);
	let parts = if linear.determinant() == 0.0 {
		(DVec3::ONE, DQuat::IDENTITY, m.w_axis.truncate())
	} else {
		m.to_scale_rotation_translation()
	};
	Some((m, parts))
}
