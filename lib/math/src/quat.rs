//! Rotation quaternions: [`Quat`] in `f32` (16-byte aligned), [`DQuat`] in
//! `f64`. Arithmetic runs on the components as one 4-lane vector.

use std::simd::{Simd, simd_swizzle};

use bytemuck::{Pod, Zeroable};

use crate::{DMat3, DMat4, DVec3, DVec4, Mat3, Mat4, Vec3, Vec4, float::AcosApprox};

/// A rotation quaternion in `f32`; rotations expect it normalized.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C, align(16))]
pub struct Quat {
	/// The x component of the vector part.
	pub x: f32,
	/// The y component of the vector part.
	pub y: f32,
	/// The z component of the vector part.
	pub z: f32,
	/// The scalar part.
	pub w: f32,
}

/// A rotation quaternion in `f64`; rotations expect it normalized.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct DQuat {
	/// The x component of the vector part.
	pub x: f64,
	/// The y component of the vector part.
	pub y: f64,
	/// The z component of the vector part.
	pub z: f64,
	/// The scalar part.
	pub w: f64,
}

macro_rules! quat {
	(
		$Quat:ident, $T:ident, $Vec3:ident, $Vec4:ident, $Mat3:ident, $Mat4:ident,near = $near:expr
	) => {
		impl $Quat {
			/// No rotation.
			pub const IDENTITY: Self = Self::from_xyzw(0.0, 0.0, 0.0, 1.0);
			/// All NaN.
			pub const NAN: Self = Self::from_xyzw($T::NAN, $T::NAN, $T::NAN, $T::NAN);

			/// A quaternion from its components, as given (not normalized).
			#[inline(always)]
			pub const fn from_xyzw(x: $T, y: $T, z: $T, w: $T) -> Self {
				Self { x, y, z, w }
			}

			/// A quaternion from `[x, y, z, w]`, as given.
			#[inline(always)]
			pub const fn from_array(a: [$T; 4]) -> Self {
				let [x, y, z, w] = a;
				Self { x, y, z, w }
			}

			/// A quaternion from a 4D vector's components, as given.
			#[inline(always)]
			pub const fn from_vec4(v: $Vec4) -> Self {
				Self::from_xyzw(v.x, v.y, v.z, v.w)
			}

			/// A quaternion from the first four elements of `slice`, as given.
			///
			/// # Panics
			/// When `slice` has fewer than four elements.
			#[inline]
			pub const fn from_slice(slice: &[$T]) -> Self {
				Self::from_array(
					*slice
						.first_chunk()
						.expect("slice shorter than a quaternion"),
				)
			}

			/// `[x, y, z, w]`.
			#[inline(always)]
			pub const fn to_array(&self) -> [$T; 4] {
				[self.x, self.y, self.z, self.w]
			}

			/// The vector part.
			#[inline(always)]
			pub const fn xyz(self) -> $Vec3 {
				$Vec3::new(self.x, self.y, self.z)
			}

			#[inline(always)]
			const fn v(self) -> $Vec4 {
				$Vec4::new(self.x, self.y, self.z, self.w)
			}

			/// A rotation by `angle` radians around the unit `axis`.
			#[inline]
			pub fn from_axis_angle(axis: $Vec3, angle: $T) -> Self {
				debug_assert!(axis.is_normalized(), "from_axis_angle: expected a unit axis");
				let (s, c) = (angle * 0.5).sin_cos();
				let v = axis * s;
				Self::from_xyzw(v.x, v.y, v.z, c)
			}

			/// A rotation around `v`'s direction by its length in radians.
			#[inline]
			pub fn from_scaled_axis(v: $Vec3) -> Self {
				let length = v.length();
				if length == 0.0 {
					Self::IDENTITY
				} else {
					Self::from_axis_angle(v / length, length)
				}
			}

			/// A rotation by `angle` radians around +x.
			#[inline]
			pub fn from_rotation_x(angle: $T) -> Self {
				let (s, c) = (angle * 0.5).sin_cos();
				Self::from_xyzw(s, 0.0, 0.0, c)
			}

			/// A rotation by `angle` radians around +y.
			#[inline]
			pub fn from_rotation_y(angle: $T) -> Self {
				let (s, c) = (angle * 0.5).sin_cos();
				Self::from_xyzw(0.0, s, 0.0, c)
			}

			/// A rotation by `angle` radians around +z.
			#[inline]
			pub fn from_rotation_z(angle: $T) -> Self {
				let (s, c) = (angle * 0.5).sin_cos();
				Self::from_xyzw(0.0, 0.0, s, c)
			}

			/// The rotation sending +x, +y, +z to the given orthonormal axes
			/// (`DirectXMath`'s `XMQuaternionRotationMatrix`).
			#[inline]
			pub fn from_rotation_axes(x_axis: $Vec3, y_axis: $Vec3, z_axis: $Vec3) -> Self {
				let (m00, m01, m02) = x_axis.into();
				let (m10, m11, m12) = y_axis.into();
				let (m20, m21, m22) = z_axis.into();
				if m22 <= 0.0 {
					let dif10 = m11 - m00;
					let omm22 = 1.0 - m22;
					if dif10 <= 0.0 {
						let four_xsq = omm22 - dif10;
						let inv4x = 0.5 / four_xsq.sqrt();
						Self::from_xyzw(
							four_xsq * inv4x,
							(m01 + m10) * inv4x,
							(m02 + m20) * inv4x,
							(m12 - m21) * inv4x,
						)
					} else {
						let four_ysq = omm22 + dif10;
						let inv4y = 0.5 / four_ysq.sqrt();
						Self::from_xyzw(
							(m01 + m10) * inv4y,
							four_ysq * inv4y,
							(m12 + m21) * inv4y,
							(m20 - m02) * inv4y,
						)
					}
				} else {
					let sum10 = m11 + m00;
					let opm22 = 1.0 + m22;
					if sum10 <= 0.0 {
						let four_zsq = opm22 - sum10;
						let inv4z = 0.5 / four_zsq.sqrt();
						Self::from_xyzw(
							(m02 + m20) * inv4z,
							(m12 + m21) * inv4z,
							four_zsq * inv4z,
							(m01 - m10) * inv4z,
						)
					} else {
						let four_wsq = opm22 + sum10;
						let inv4w = 0.5 / four_wsq.sqrt();
						Self::from_xyzw(
							(m12 - m21) * inv4w,
							(m20 - m02) * inv4w,
							(m01 - m10) * inv4w,
							four_wsq * inv4w,
						)
					}
				}
			}

			/// The rotation of a pure-rotation 3×3 matrix.
			#[inline]
			pub fn from_mat3(mat: &$Mat3) -> Self {
				Self::from_rotation_axes(mat.x_axis, mat.y_axis, mat.z_axis)
			}

			/// The rotation of a 4×4 matrix's upper-left 3×3 (pure rotation).
			#[inline]
			pub fn from_mat4(mat: &$Mat4) -> Self {
				Self::from_rotation_axes(
					mat.x_axis.truncate(),
					mat.y_axis.truncate(),
					mat.z_axis.truncate(),
				)
			}

			/// The shortest rotation turning unit `from` into unit `to`.
			#[inline]
			pub fn from_rotation_arc(from: $Vec3, to: $Vec3) -> Self {
				debug_assert!(
					from.is_normalized() && to.is_normalized(),
					"from_rotation_arc: expected unit vectors"
				);
				let one_minus_eps = 1.0 - 2.0 * $T::EPSILON;
				let dot = from.dot(to);
				if dot > one_minus_eps {
					Self::IDENTITY
				} else if dot < -one_minus_eps {
					Self::from_axis_angle(from.any_orthonormal_vector(), ::std::f64::consts::PI as $T)
				} else {
					let c = from.cross(to);
					Self::from_xyzw(c.x, c.y, c.z, 1.0 + dot).normalize()
				}
			}

			/// The shortest rotation turning unit `from` into unit `to` or into
			/// `-to`, whichever is closer.
			#[inline]
			pub fn from_rotation_arc_colinear(from: $Vec3, to: $Vec3) -> Self {
				if from.dot(to) < 0.0 {
					Self::from_rotation_arc(from, -to)
				} else {
					Self::from_rotation_arc(from, to)
				}
			}

			/// The unit axis and the angle in radians of this rotation (`+x` and
			/// zero for none).
			#[inline]
			pub fn to_axis_angle(self) -> ($Vec3, $T) {
				let v = self.xyz();
				let length = v.length();
				if length >= 1.0e-8 {
					(v / length, 2.0 * length.atan2(self.w))
				} else {
					($Vec3::X, 0.0)
				}
			}

			/// The rotation axis scaled by its angle in radians.
			#[inline]
			pub fn to_scaled_axis(self) -> $Vec3 {
				let (axis, angle) = self.to_axis_angle();
				axis * angle
			}

			/// The conjugate: the inverse of a unit quaternion.
			#[inline(always)]
			pub fn conjugate(self) -> Self {
				Self::from_vec4(self.v() * $Vec4::new(-1.0, -1.0, -1.0, 1.0))
			}

			/// The inverse rotation (this must be normalized).
			#[inline(always)]
			pub fn inverse(self) -> Self {
				debug_assert!(self.is_normalized(), "inverse: expected a unit quaternion");
				self.conjugate()
			}

			/// The 4D dot product.
			#[inline(always)]
			pub fn dot(self, rhs: Self) -> $T {
				self.v().dot(rhs.v())
			}

			/// The length.
			#[inline(always)]
			pub fn length(self) -> $T {
				self.v().length()
			}

			/// The squared length.
			#[inline(always)]
			pub fn length_squared(self) -> $T {
				self.v().length_squared()
			}

			/// `1.0 / length()`.
			#[inline(always)]
			pub fn length_recip(self) -> $T {
				self.v().length_recip()
			}

			/// This quaternion scaled to length one.
			#[inline(always)]
			pub fn normalize(self) -> Self {
				Self::from_vec4(self.v().normalize())
			}

			/// Whether every component is finite.
			#[inline(always)]
			pub fn is_finite(self) -> bool {
				self.v().is_finite()
			}

			/// Whether any component is NaN.
			#[inline(always)]
			pub fn is_nan(self) -> bool {
				self.v().is_nan()
			}

			/// Whether the length is one, within `2e-4` of its square.
			#[inline(always)]
			pub fn is_normalized(self) -> bool {
				self.v().is_normalized()
			}

			/// Whether this rotation is within a hair of none: `|w|` above
			/// `1 - 1e-6` (`1 - 1e-14` in `f64`).
			#[inline(always)]
			pub fn is_near_identity(self) -> bool {
				self.w.abs() > $near
			}

			/// The angle in radians of the smallest rotation between this and
			/// `rhs` (both normalized).
			#[inline]
			pub fn angle_between(self, rhs: Self) -> $T {
				debug_assert!(
					self.is_normalized() && rhs.is_normalized(),
					"angle_between: expected unit quaternions"
				);
				self.dot(rhs).abs().acos_approx() * 2.0
			}

			/// This rotation turned toward `rhs` by at most `max_angle` radians.
			#[inline]
			pub fn rotate_towards(self, rhs: Self, max_angle: $T) -> Self {
				let angle = self.angle_between(rhs);
				if angle <= 1e-4 {
					return rhs;
				}
				self.slerp(rhs, (max_angle / angle).clamp(-1.0, 1.0))
			}

			/// Whether every component differs from `rhs`'s by at most
			/// `max_abs_diff`.
			#[inline(always)]
			pub fn abs_diff_eq(self, rhs: Self, max_abs_diff: $T) -> bool {
				self.v().abs_diff_eq(rhs.v(), max_abs_diff)
			}

			#[inline(always)]
			fn lerp_impl(self, end: Self, s: $T) -> Self {
				(self * (1.0 - s) + end * s).normalize()
			}

			/// Normalized linear interpolation along the shorter arc (both
			/// normalized).
			#[inline]
			pub fn lerp(self, end: Self, s: $T) -> Self {
				let bias = if self.dot(end) >= 0.0 { 1.0 } else { -1.0 };
				self.lerp_impl(end * bias, s)
			}

			/// Spherical linear interpolation along the shorter arc (both
			/// normalized).
			#[inline]
			pub fn slerp(self, mut end: Self, s: $T) -> Self {
				let mut dot = self.dot(end);
				if dot < 0.0 {
					end = -end;
					dot = -dot;
				}
				if dot > 1.0 - $T::EPSILON {
					return self.lerp_impl(end, s);
				}
				let theta = dot.acos_approx();
				let scale1 = (theta * (1.0 - s)).sin();
				let scale2 = (theta * s).sin();
				let theta_sin = theta.sin();
				((self * scale1) + (end * scale2)) * (1.0 / theta_sin)
			}

			/// `rhs` rotated by this unit quaternion.
			#[inline(always)]
			pub fn mul_vec3(self, rhs: $Vec3) -> $Vec3 {
				debug_assert!(self.is_normalized(), "mul_vec3: expected a unit quaternion");
				let w = self.w;
				let b = self.xyz();
				let b2 = b.dot(b);
				rhs * (w * w - b2) + b * (rhs.dot(b) * 2.0) + b.cross(rhs) * (w * 2.0)
			}

			/// The Hamilton product: `rhs`'s rotation, then this one.
			#[inline(always)]
			pub fn mul_quat(self, rhs: Self) -> Self {
				let r = rhs.v().simd();
				let t1 = Simd::splat(self.w) * r;
				let t2 = Simd::splat(self.x)
					* simd_swizzle!(r, [3, 2, 1, 0])
					* Simd::from_array([1.0, -1.0, 1.0, -1.0]);
				let t3 = Simd::splat(self.y)
					* simd_swizzle!(r, [2, 3, 0, 1])
					* Simd::from_array([1.0, 1.0, -1.0, -1.0]);
				let t4 = Simd::splat(self.z)
					* simd_swizzle!(r, [1, 0, 3, 2])
					* Simd::from_array([-1.0, 1.0, 1.0, -1.0]);
				Self::from_vec4($Vec4::of(t1 + t2 + t3 + t4))
			}
		}

		impl Default for $Quat {
			#[inline(always)]
			fn default() -> Self {
				Self::IDENTITY
			}
		}

		impl PartialEq for $Quat {
			#[inline(always)]
			fn eq(&self, rhs: &Self) -> bool {
				self.v() == rhs.v()
			}
		}

		impl ::std::fmt::Debug for $Quat {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.debug_tuple(stringify!($Quat))
					.field(&self.x)
					.field(&self.y)
					.field(&self.z)
					.field(&self.w)
					.finish()
			}
		}

		impl ::std::fmt::Display for $Quat {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				::std::fmt::Display::fmt(&self.v(), f)
			}
		}

		impl ::std::ops::Mul for $Quat {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: Self) -> Self {
				self.mul_quat(rhs)
			}
		}

		impl ::std::ops::MulAssign for $Quat {
			#[inline(always)]
			fn mul_assign(&mut self, rhs: Self) {
				*self = self.mul_quat(rhs);
			}
		}

		impl ::std::ops::Mul<$Vec3> for $Quat {
			type Output = $Vec3;

			#[inline(always)]
			fn mul(self, rhs: $Vec3) -> $Vec3 {
				self.mul_vec3(rhs)
			}
		}

		impl ::std::ops::Mul<$T> for $Quat {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $T) -> Self {
				Self::from_vec4(self.v() * rhs)
			}
		}

		impl ::std::ops::Div<$T> for $Quat {
			type Output = Self;

			#[inline(always)]
			fn div(self, rhs: $T) -> Self {
				Self::from_vec4(self.v() / rhs)
			}
		}

		impl ::std::ops::Add for $Quat {
			type Output = Self;

			#[inline(always)]
			fn add(self, rhs: Self) -> Self {
				Self::from_vec4(self.v() + rhs.v())
			}
		}

		impl ::std::ops::Sub for $Quat {
			type Output = Self;

			#[inline(always)]
			fn sub(self, rhs: Self) -> Self {
				Self::from_vec4(self.v() - rhs.v())
			}
		}

		impl ::std::ops::Neg for $Quat {
			type Output = Self;

			#[inline(always)]
			fn neg(self) -> Self {
				self * -1.0
			}
		}

		impl ::std::iter::Product for $Quat {
			fn product<I: Iterator<Item = Self>>(iter: I) -> Self {
				iter.fold(Self::IDENTITY, |a, b| a * b)
			}
		}

		impl From<$Quat> for $Vec4 {
			#[inline(always)]
			fn from(q: $Quat) -> Self {
				q.v()
			}
		}

		impl From<$Quat> for ($T, $T, $T, $T) {
			#[inline(always)]
			fn from(q: $Quat) -> Self {
				(q.x, q.y, q.z, q.w)
			}
		}
	};
}

quat!(Quat, f32, Vec3, Vec4, Mat3, Mat4, near = 1.0 - 1e-6);
quat!(DQuat, f64, DVec3, DVec4, DMat3, DMat4, near = 1.0 - 1e-14);

impl Quat {
	/// This quaternion in `f64`.
	#[inline(always)]
	pub fn as_dquat(self) -> DQuat {
		DQuat::from_vec4(self.v().as_dvec4())
	}
}

impl DQuat {
	/// This quaternion in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_quat(self) -> Quat {
		Quat::from_vec4(self.v().as_vec4())
	}
}
