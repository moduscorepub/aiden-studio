//! 3×3 column-major matrices: [`Mat3`] in `f32`, [`DMat3`] in `f64`.

use bytemuck::{Pod, Zeroable};

use crate::{
	Affine2, DAffine2, DMat2, DMat4, DQuat, DVec2, DVec3, Mat2, Mat4, Quat, Vec2, Vec3,
	mat::impl_mat,
};

/// A 3×3 column-major matrix in `f32`: a 3D linear map, or a 2D affine map in
/// homogeneous coordinates.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Mat3 {
	/// The first column.
	pub x_axis: Vec3,
	/// The second column.
	pub y_axis: Vec3,
	/// The third column.
	pub z_axis: Vec3,
}

/// A 3×3 column-major matrix in `f64`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct DMat3 {
	/// The first column.
	pub x_axis: DVec3,
	/// The second column.
	pub y_axis: DVec3,
	/// The third column.
	pub z_axis: DVec3,
}

macro_rules! mat3 {
	(
		$Mat3:ident, $T:ident, $Vec2:ident, $Vec3:ident, $Mat2:ident, $Mat4:ident, $Quat:ident,
		$Affine2:ident
	) => {
		impl_mat!($Mat3, $T, $Vec3, 3 x 3 = 9, [x_axis 0, y_axis 1, z_axis 2]);

		impl $Mat3 {
			/// The identity.
			pub const IDENTITY: Self = Self::from_cols($Vec3::X, $Vec3::Y, $Vec3::Z);

			/// A matrix from its elements, column by column.
			#[inline(always)]
			#[expect(clippy::too_many_arguments, reason = "one argument per element")]
			pub const fn new(
				m00: $T, m01: $T, m02: $T, m10: $T, m11: $T, m12: $T, m20: $T, m21: $T, m22: $T,
			) -> Self {
				Self::from_cols(
					$Vec3::new(m00, m01, m02),
					$Vec3::new(m10, m11, m12),
					$Vec3::new(m20, m21, m22),
				)
			}

			/// A scale along the axes.
			#[inline(always)]
			pub const fn from_diagonal(diagonal: $Vec3) -> Self {
				Self::new(diagonal.x, 0.0, 0.0, 0.0, diagonal.y, 0.0, 0.0, 0.0, diagonal.z)
			}

			/// The upper-left 3×3 of `m`.
			#[inline(always)]
			pub const fn from_mat4(m: $Mat4) -> Self {
				Self::from_cols(m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate())
			}

			/// `m` as the upper-left 2×2 of an otherwise identity matrix.
			#[inline(always)]
			pub const fn from_mat2(m: $Mat2) -> Self {
				Self::from_cols(m.x_axis.extend(0.0), m.y_axis.extend(0.0), $Vec3::Z)
			}

			/// The rotation `rotation` (normalized) describes.
			#[inline]
			pub fn from_quat(rotation: $Quat) -> Self {
				debug_assert!(rotation.is_normalized(), "from_quat: expected a unit quaternion");
				let x2 = rotation.x + rotation.x;
				let y2 = rotation.y + rotation.y;
				let z2 = rotation.z + rotation.z;
				let xx = rotation.x * x2;
				let xy = rotation.x * y2;
				let xz = rotation.x * z2;
				let yy = rotation.y * y2;
				let yz = rotation.y * z2;
				let zz = rotation.z * z2;
				let wx = rotation.w * x2;
				let wy = rotation.w * y2;
				let wz = rotation.w * z2;
				Self::from_cols(
					$Vec3::new(1.0 - (yy + zz), xy + wz, xz - wy),
					$Vec3::new(xy - wz, 1.0 - (xx + zz), yz + wx),
					$Vec3::new(xz + wy, yz - wx, 1.0 - (xx + yy)),
				)
			}

			/// A rotation by `angle` radians around the unit `axis`.
			#[inline]
			pub fn from_axis_angle(axis: $Vec3, angle: $T) -> Self {
				debug_assert!(axis.is_normalized(), "from_axis_angle: expected a unit axis");
				let (sin, cos) = angle.sin_cos();
				let (xsin, ysin, zsin) = (axis * sin).into();
				let (x, y, z) = axis.into();
				let (x2, y2, z2) = (axis * axis).into();
				let omc = 1.0 - cos;
				let xyomc = x * y * omc;
				let xzomc = x * z * omc;
				let yzomc = y * z * omc;
				Self::from_cols(
					$Vec3::new(x2 * omc + cos, xyomc + zsin, xzomc - ysin),
					$Vec3::new(xyomc - zsin, y2 * omc + cos, yzomc + xsin),
					$Vec3::new(xzomc + ysin, yzomc - xsin, z2 * omc + cos),
				)
			}

			/// A rotation by `angle` radians around +x.
			#[inline]
			pub fn from_rotation_x(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols($Vec3::X, $Vec3::new(0.0, cosa, sina), $Vec3::new(0.0, -sina, cosa))
			}

			/// A rotation by `angle` radians around +y.
			#[inline]
			pub fn from_rotation_y(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols($Vec3::new(cosa, 0.0, -sina), $Vec3::Y, $Vec3::new(sina, 0.0, cosa))
			}

			/// A rotation by `angle` radians around +z.
			#[inline]
			pub fn from_rotation_z(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols($Vec3::new(cosa, sina, 0.0), $Vec3::new(-sina, cosa, 0.0), $Vec3::Z)
			}

			/// A 2D translation in homogeneous coordinates.
			#[inline(always)]
			pub const fn from_translation(translation: $Vec2) -> Self {
				Self::from_cols($Vec3::X, $Vec3::Y, $Vec3::new(translation.x, translation.y, 1.0))
			}

			/// A 2D rotation by `angle` radians in homogeneous coordinates.
			#[inline]
			pub fn from_angle(angle: $T) -> Self {
				let (sin, cos) = angle.sin_cos();
				Self::from_cols($Vec3::new(cos, sin, 0.0), $Vec3::new(-sin, cos, 0.0), $Vec3::Z)
			}

			/// A 2D scale, then rotation by `angle` radians, then translation, in
			/// homogeneous coordinates.
			#[inline]
			pub fn from_scale_angle_translation(scale: $Vec2, angle: $T, translation: $Vec2) -> Self {
				let (sin, cos) = angle.sin_cos();
				Self::from_cols(
					$Vec3::new(cos * scale.x, sin * scale.x, 0.0),
					$Vec3::new(-sin * scale.y, cos * scale.y, 0.0),
					$Vec3::new(translation.x, translation.y, 1.0),
				)
			}

			/// A 2D scale along the axes in homogeneous coordinates.
			#[inline(always)]
			pub fn from_scale(scale: $Vec2) -> Self {
				debug_assert!(scale.cmpne($Vec2::ZERO).any(), "from_scale: all-zero scale");
				Self::from_cols($Vec3::new(scale.x, 0.0, 0.0), $Vec3::new(0.0, scale.y, 0.0), $Vec3::Z)
			}

			/// Row `index`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub fn row(&self, index: usize) -> $Vec3 {
				$Vec3::new(self.x_axis[index], self.y_axis[index], self.z_axis[index])
			}

			/// The diagonal.
			#[inline(always)]
			pub const fn diagonal(&self) -> $Vec3 {
				$Vec3::new(self.x_axis.x, self.y_axis.y, self.z_axis.z)
			}

			/// The transpose.
			#[inline]
			pub fn transpose(&self) -> Self {
				Self::from_cols(self.row(0), self.row(1), self.row(2))
			}

			/// The determinant.
			#[inline(always)]
			pub fn determinant(&self) -> $T {
				self.x_axis.dot(self.y_axis.cross(self.z_axis))
			}

			/// The inverse (non-finite when the determinant is zero).
			#[inline]
			pub fn inverse(&self) -> Self {
				let tmp0 = self.y_axis.cross(self.z_axis);
				let tmp1 = self.z_axis.cross(self.x_axis);
				let tmp2 = self.x_axis.cross(self.y_axis);
				let inv_det = $Vec3::splat(1.0 / self.x_axis.dot(tmp0));
				let m = Self::from_cols(tmp0 * inv_det, tmp1 * inv_det, tmp2 * inv_det).transpose();
				debug_assert!(m.is_finite(), "inverse of a singular matrix");
				m
			}

			/// This matrix, read as a 2D affine map, applied to the point `rhs`.
			#[inline(always)]
			pub fn transform_point2(&self, rhs: $Vec2) -> $Vec2 {
				self.transform_vector2(rhs) + self.z_axis.truncate()
			}

			/// This matrix, read as a 2D affine map, applied to the vector `rhs`
			/// (no translation).
			#[inline(always)]
			pub fn transform_vector2(&self, rhs: $Vec2) -> $Vec2 {
				$Mat2::from_cols(self.x_axis.truncate(), self.y_axis.truncate()) * rhs
			}

			/// This matrix applied to `rhs`.
			#[inline(always)]
			pub fn mul_vec3(&self, rhs: $Vec3) -> $Vec3 {
				self.x_axis * rhs.x + self.y_axis * rhs.y + self.z_axis * rhs.z
			}

			/// The product `self * rhs`.
			#[inline(always)]
			pub fn mul_mat3(&self, rhs: &Self) -> Self {
				*self * *rhs
			}
		}

		impl ::std::ops::Mul<$Vec3> for $Mat3 {
			type Output = $Vec3;

			#[inline(always)]
			fn mul(self, rhs: $Vec3) -> $Vec3 {
				self.mul_vec3(rhs)
			}
		}

		impl ::std::ops::Mul<$Affine2> for $Mat3 {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $Affine2) -> Self {
				self * Self::from(rhs)
			}
		}

		impl From<$Affine2> for $Mat3 {
			#[inline(always)]
			fn from(m: $Affine2) -> Self {
				Self::from_cols(
					m.matrix2.x_axis.extend(0.0),
					m.matrix2.y_axis.extend(0.0),
					m.translation.extend(1.0),
				)
			}
		}

	};
}

mat3!(Mat3, f32, Vec2, Vec3, Mat2, Mat4, Quat, Affine2);
mat3!(DMat3, f64, DVec2, DVec3, DMat2, DMat4, DQuat, DAffine2);

impl Mat3 {
	/// This matrix in `f64`.
	#[inline(always)]
	pub fn as_dmat3(&self) -> DMat3 {
		DMat3::from_cols(self.x_axis.as_dvec3(), self.y_axis.as_dvec3(), self.z_axis.as_dvec3())
	}
}

impl DMat3 {
	/// This matrix in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_mat3(&self) -> Mat3 {
		Mat3::from_cols(self.x_axis.as_vec3(), self.y_axis.as_vec3(), self.z_axis.as_vec3())
	}
}
