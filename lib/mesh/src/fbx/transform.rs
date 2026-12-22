//! Model transforms as the FBX SDK evaluates them:
//!
//! `Local = T · Roff · Rp · Rpre · R · Rpost⁻¹ · Rp⁻¹ · Soff · Sp · S · Sp⁻¹`
//!
//! composed into the parent's global transform per `InheritType` (`RrSs`,
//! `RSrs`, `Rrs`, as the SDK's `ComputeWorldTransform` sample does), with
//! `GeometricTranslation/Rotation/Scaling` applied to a model's geometry
//! only. `PreRotation`, `PostRotation` and `RotationOrder` count unless
//! `RotationActive` is off or `RotationSpaceForLimitOnly` on (the SDK
//! rotates in XYZ order without them then).

use aiden_math::{DMat3, DMat4, DVec3};

use super::scene::Scene;

/// A model's local transform and the pieces the inherit types reuse.
struct Local {
	/// The whole local matrix.
	matrix:   DMat4,
	/// `Rpre · R · Rpost⁻¹`.
	rotation: DMat3,
	/// `Lcl Scaling`.
	scaling:  DVec3,
	/// `InheritType`: 0 `RrSs`, 1 `RSrs`, 2 `Rrs`.
	inherit:  i64,
}

/// Every model's global transform (file axes) and visibility, by object
/// index (other objects: identity, visible).
pub struct Placement {
	/// Global transforms.
	pub global: Vec<DMat4>,
	/// `Lcl Scaling` of each model, for children inheriting `Rrs`.
	scaling:    Vec<DVec3>,
	/// Hidden: `Visibility` 0 or `Show` false, on the model or (with
	/// `Visibility Inheritance`) an ancestor.
	pub hidden: Vec<bool>,
}

/// The rotation for Euler angles in degrees applied in FBX `order`
/// (`eEulerXYZ` 0 … `eEulerZYX` 5; `eSphericXYZ` 6 as XYZ): XYZ rotates
/// about X first, so its matrix is `Rz · Ry · Rx`.
pub fn euler(degrees: DVec3, order: i64) -> DMat3 {
	let (x, y, z) = (degrees.x.to_radians(), degrees.y.to_radians(), degrees.z.to_radians());
	let (rx, ry, rz) =
		(DMat3::from_rotation_x(x), DMat3::from_rotation_y(y), DMat3::from_rotation_z(z));
	match order {
		1 => ry * rz * rx,
		2 => rx * rz * ry,
		3 => rz * rx * ry,
		4 => ry * rx * rz,
		5 => rx * ry * rz,
		_ => rz * ry * rx,
	}
}

/// Model `i`'s local transform.
fn local(scene: &Scene, i: u32) -> Local {
	let v = |name: &[u8], default: DVec3| scene.vec3(i, name, default);
	// The rotation space (pre/post rotation, rotation order) counts unless
	// `RotationActive` is off or `RotationSpaceForLimitOnly` on.
	let active = scene.number(i, b"RotationActive", 1.0) != 0.0
		&& scene.number(i, b"RotationSpaceForLimitOnly", 0.0) == 0.0;
	let (pre, post, order) = if active {
		let order = scene
			.prop(i, b"RotationOrder")
			.and_then(|p| p.int())
			.unwrap_or(0);
		(v(b"PreRotation", DVec3::ZERO), v(b"PostRotation", DVec3::ZERO), order)
	} else {
		(DVec3::ZERO, DVec3::ZERO, 0)
	};
	let rotation =
		euler(pre, 0) * euler(v(b"Lcl Rotation", DVec3::ZERO), order) * euler(post, 0).transpose();
	let scaling = v(b"Lcl Scaling", DVec3::ONE);
	let rotation_pivot = v(b"RotationPivot", DVec3::ZERO);
	let scaling_pivot = v(b"ScalingPivot", DVec3::ZERO);
	let matrix = DMat4::from_translation(v(b"Lcl Translation", DVec3::ZERO))
		* DMat4::from_translation(v(b"RotationOffset", DVec3::ZERO))
		* DMat4::from_translation(rotation_pivot)
		* DMat4::from_mat3(rotation)
		* DMat4::from_translation(-rotation_pivot)
		* DMat4::from_translation(v(b"ScalingOffset", DVec3::ZERO))
		* DMat4::from_translation(scaling_pivot)
		* DMat4::from_scale(scaling)
		* DMat4::from_translation(-scaling_pivot);
	let inherit = scene
		.prop(i, b"InheritType")
		.and_then(|p| p.int())
		.unwrap_or(0);
	Local { matrix, rotation, scaling, inherit }
}

/// Model `i`'s geometric transform: `T · R(XYZ) · S` of its
/// `GeometricTranslation/Rotation/Scaling`, applied to its geometry only.
pub fn geometric(scene: &Scene, i: u32) -> DMat4 {
	let t = scene.vec3(i, b"GeometricTranslation", DVec3::ZERO);
	let r = scene.vec3(i, b"GeometricRotation", DVec3::ZERO);
	let s = scene.vec3(i, b"GeometricScaling", DVec3::ONE);
	DMat4::from_translation(t) * DMat4::from_mat3(euler(r, 0)) * DMat4::from_scale(s)
}

/// `local` under a parent whose global transform is `parent` and local
/// scaling `parent_scaling`, per the inherit type.
fn compose(parent: DMat4, parent_scaling: DVec3, local: &Local) -> DMat4 {
	let m = DMat3::from_mat4(parent);
	let grm = rotation_of(m);
	let gsm = grm.transpose() * m;
	let s = DMat3::from_diagonal(local.scaling);
	let rs = match local.inherit {
		0 => grm * local.rotation * gsm * s,
		2 => {
			let inv = parent_scaling.map(|c| if c == 0.0 { 0.0 } else { c.recip() });
			grm * local.rotation * gsm * DMat3::from_diagonal(inv) * s
		},
		_ => m * local.rotation * s,
	};
	let t = parent.transform_point3(local.matrix.w_axis.truncate());
	DMat4::from_cols(
		rs.x_axis.extend(0.0),
		rs.y_axis.extend(0.0),
		rs.z_axis.extend(0.0),
		t.extend(1.0),
	)
}

/// The rotation part of `m` (Gram–Schmidt on its columns); identity when
/// degenerate.
fn rotation_of(m: DMat3) -> DMat3 {
	let x = m.x_axis.normalize_or_zero();
	let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
	if x == DVec3::ZERO || y == DVec3::ZERO {
		return DMat3::IDENTITY;
	}
	DMat3::from_cols(x, y, x.cross(y))
}

/// The parent model of object `i`.
pub fn parent(scene: &Scene, i: u32) -> Option<u32> {
	scene
		.targets(i)
		.iter()
		.find(|l| l.prop.is_none() && scene.object(l.object).is_some_and(|o| o.kind == b"Model"))
		.map(|l| l.object)
}

/// Whether model `i` hides itself.
fn hides(scene: &Scene, i: u32) -> bool {
	scene.number(i, b"Visibility", 1.0) == 0.0
		|| scene
			.prop(i, b"Show")
			.and_then(|p| p.number())
			.is_some_and(|v| v == 0.0)
}

/// Every model's global transform and visibility.
pub fn place(scene: &Scene) -> Placement {
	let n = scene.objects.len();
	let mut placement = Placement {
		global:  vec![DMat4::IDENTITY; n],
		scaling: vec![DVec3::ONE; n],
		hidden:  vec![false; n],
	};
	// 0 pending, 1 on the current chain, 2 done.
	let mut state = vec![0u8; n];
	let mut chain = Vec::new();
	for start in 0..n as u32 {
		let mut at = Some(start);
		while let Some(i) = at {
			let is_model = scene.object(i).is_some_and(|o| o.kind == b"Model");
			if state[i as usize] != 0 || !is_model {
				break;
			}
			state[i as usize] = 1;
			chain.push(i);
			at = parent(scene, i);
		}
		while let Some(i) = chain.pop() {
			let local = local(scene, i);
			let up = parent(scene, i).filter(|&p| state[p as usize] == 2);
			let (global, inherited_hidden) = match up {
				Some(p) => {
					let p = p as usize;
					let inherit = scene.number(i, b"Visibility Inheritance", 1.0) != 0.0;
					(
						compose(placement.global[p], placement.scaling[p], &local),
						inherit && placement.hidden[p],
					)
				},
				None => (compose(DMat4::IDENTITY, DVec3::ONE, &local), false),
			};
			placement.global[i as usize] = global;
			placement.scaling[i as usize] = local.scaling;
			placement.hidden[i as usize] = inherited_hidden || hides(scene, i);
			state[i as usize] = 2;
		}
	}
	placement
}
