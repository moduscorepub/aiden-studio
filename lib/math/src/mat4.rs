//! 4×4 column-major matrices: [`Mat4`] in `f32`, [`DMat4`] in `f64`.

use std::simd::{Simd, simd_swizzle};

use bytemuck::{Pod, Zeroable};

use crate::{DMat3, DQuat, DVec3, DVec4, Mat3, Quat, Vec3, Vec4, mat::impl_mat};

/// A 4×4 column-major matrix in `f32`: a 3D affine or projective map.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Mat4 {
	/// The first column.
	pub x_axis: Vec4,
	/// The second column.
	pub y_axis: Vec4,
	/// The third column.
	pub z_axis: Vec4,
	/// The fourth column (the translation, for an affine map).
	pub w_axis: Vec4,
}

/// A 4×4 column-major matrix in `f64`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct DMat4 {
	/// The first column.
	pub x_axis: DVec4,
	/// The second column.
	pub y_axis: DVec4,
	/// The third column.
	pub z_axis: DVec4,
	/// The fourth column (the translation, for an affine map).
	pub w_axis: DVec4,
}

macro_rules! mat4 {
	($Mat4:ident, $T:ident, $Vec3:ident, $Vec4:ident, $Mat3:ident, $Quat:ident) => {
		impl_mat!($Mat4, $T, $Vec4, 4 x 4 = 16, [x_axis 0, y_axis 1, z_axis 2, w_axis 3]);

		impl $Mat4 {
			/// The identity.
			pub const IDENTITY: Self = Self::from_cols($Vec4::X, $Vec4::Y, $Vec4::Z, $Vec4::W);

			/// A matrix from its elements, column by column.
			#[inline(always)]
			#[expect(clippy::too_many_arguments, reason = "one argument per element")]
			pub const fn new(
				m00: $T, m01: $T, m02: $T, m03: $T, m10: $T, m11: $T, m12: $T, m13: $T,
				m20: $T, m21: $T, m22: $T, m23: $T, m30: $T, m31: $T, m32: $T, m33: $T,
			) -> Self {
				Self::from_cols(
					$Vec4::new(m00, m01, m02, m03),
					$Vec4::new(m10, m11, m12, m13),
					$Vec4::new(m20, m21, m22, m23),
					$Vec4::new(m30, m31, m32, m33),
				)
			}

			/// A scale along the four axes.
			#[inline(always)]
			pub const fn from_diagonal(diagonal: $Vec4) -> Self {
				Self::new(
					diagonal.x, 0.0, 0.0, 0.0, 0.0, diagonal.y, 0.0, 0.0, 0.0, 0.0, diagonal.z, 0.0,
					0.0, 0.0, 0.0, diagonal.w,
				)
			}

			/// The rotation columns of a unit quaternion.
			#[inline]
			fn quat_to_axes(rotation: $Quat) -> ($Vec4, $Vec4, $Vec4) {
				debug_assert!(rotation.is_normalized(), "expected a unit quaternion");
				let (x, y, z, w) = rotation.into();
				let x2 = x + x;
				let y2 = y + y;
				let z2 = z + z;
				let xx = x * x2;
				let xy = x * y2;
				let xz = x * z2;
				let yy = y * y2;
				let yz = y * z2;
				let zz = z * z2;
				let wx = w * x2;
				let wy = w * y2;
				let wz = w * z2;
				(
					$Vec4::new(1.0 - (yy + zz), xy + wz, xz - wy, 0.0),
					$Vec4::new(xy - wz, 1.0 - (xx + zz), yz + wx, 0.0),
					$Vec4::new(xz + wy, yz - wx, 1.0 - (xx + yy), 0.0),
				)
			}

			/// Scale, then the rotation `rotation` (normalized), then
			/// translation.
			#[inline]
			pub fn from_scale_rotation_translation(scale: $Vec3, rotation: $Quat, translation: $Vec3) -> Self {
				let (x_axis, y_axis, z_axis) = Self::quat_to_axes(rotation);
				Self::from_cols(x_axis * scale.x, y_axis * scale.y, z_axis * scale.z, translation.extend(1.0))
			}

			/// The rotation `rotation` (normalized), then translation.
			#[inline]
			pub fn from_rotation_translation(rotation: $Quat, translation: $Vec3) -> Self {
				let (x_axis, y_axis, z_axis) = Self::quat_to_axes(rotation);
				Self::from_cols(x_axis, y_axis, z_axis, translation.extend(1.0))
			}

			/// The scale, rotation and translation this affine matrix composes
			/// (inverse of [`Self::from_scale_rotation_translation`]); a
			/// negative determinant flips the x scale.
			#[inline]
			pub fn to_scale_rotation_translation(&self) -> ($Vec3, $Quat, $Vec3) {
				let r = $Mat3::from_mat4(*self);
				let det = r.determinant();
				debug_assert!(det != 0.0, "to_scale_rotation_translation of a singular matrix");
				let scale = $Vec3::new(
					r.x_axis.length() * det.signum(),
					r.y_axis.length(),
					r.z_axis.length(),
				);
				let inv_scale = scale.recip();
				let rotation = $Quat::from_rotation_axes(
					r.x_axis * inv_scale.x,
					r.y_axis * inv_scale.y,
					r.z_axis * inv_scale.z,
				);
				(scale, rotation, self.w_axis.truncate())
			}

			/// The rotation `rotation` (normalized) describes.
			#[inline]
			pub fn from_quat(rotation: $Quat) -> Self {
				let (x_axis, y_axis, z_axis) = Self::quat_to_axes(rotation);
				Self::from_cols(x_axis, y_axis, z_axis, $Vec4::W)
			}

			/// `m` as the upper-left 3×3 of an otherwise identity matrix.
			#[inline(always)]
			pub const fn from_mat3(m: $Mat3) -> Self {
				Self::from_cols(m.x_axis.extend(0.0), m.y_axis.extend(0.0), m.z_axis.extend(0.0), $Vec4::W)
			}

			/// A translation.
			#[inline(always)]
			pub const fn from_translation(translation: $Vec3) -> Self {
				Self::from_cols($Vec4::X, $Vec4::Y, $Vec4::Z, translation.extend(1.0))
			}

			/// A rotation by `angle` radians around the unit `axis`.
			#[inline]
			pub fn from_axis_angle(axis: $Vec3, angle: $T) -> Self {
				debug_assert!(axis.is_normalized(), "from_axis_angle: expected a unit axis");
				let (sin, cos) = angle.sin_cos();
				let axis_sin = axis * sin;
				let axis_sq = axis * axis;
				let omc = 1.0 - cos;
				let xyomc = axis.x * axis.y * omc;
				let xzomc = axis.x * axis.z * omc;
				let yzomc = axis.y * axis.z * omc;
				Self::from_cols(
					$Vec4::new(axis_sq.x * omc + cos, xyomc + axis_sin.z, xzomc - axis_sin.y, 0.0),
					$Vec4::new(xyomc - axis_sin.z, axis_sq.y * omc + cos, yzomc + axis_sin.x, 0.0),
					$Vec4::new(xzomc + axis_sin.y, yzomc - axis_sin.x, axis_sq.z * omc + cos, 0.0),
					$Vec4::W,
				)
			}

			/// A rotation by `angle` radians around +x.
			#[inline]
			pub fn from_rotation_x(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols(
					$Vec4::X,
					$Vec4::new(0.0, cosa, sina, 0.0),
					$Vec4::new(0.0, -sina, cosa, 0.0),
					$Vec4::W,
				)
			}

			/// A rotation by `angle` radians around +y.
			#[inline]
			pub fn from_rotation_y(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols(
					$Vec4::new(cosa, 0.0, -sina, 0.0),
					$Vec4::Y,
					$Vec4::new(sina, 0.0, cosa, 0.0),
					$Vec4::W,
				)
			}

			/// A rotation by `angle` radians around +z.
			#[inline]
			pub fn from_rotation_z(angle: $T) -> Self {
				let (sina, cosa) = angle.sin_cos();
				Self::from_cols(
					$Vec4::new(cosa, sina, 0.0, 0.0),
					$Vec4::new(-sina, cosa, 0.0, 0.0),
					$Vec4::Z,
					$Vec4::W,
				)
			}

			/// A scale along the three axes.
			#[inline(always)]
			pub fn from_scale(scale: $Vec3) -> Self {
				debug_assert!(scale.cmpne($Vec3::ZERO).any(), "from_scale: all-zero scale");
				Self::from_diagonal(scale.extend(1.0))
			}

			/// Row `index`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub fn row(&self, index: usize) -> $Vec4 {
				$Vec4::new(self.x_axis[index], self.y_axis[index], self.z_axis[index], self.w_axis[index])
			}

			/// The diagonal.
			#[inline(always)]
			pub const fn diagonal(&self) -> $Vec4 {
				$Vec4::new(self.x_axis.x, self.y_axis.y, self.z_axis.z, self.w_axis.w)
			}

			/// The transpose.
			#[inline]
			pub fn transpose(&self) -> Self {
				let (x, y, z, w) = (self.x_axis.simd(), self.y_axis.simd(), self.z_axis.simd(), self.w_axis.simd());
				let tmp0 = simd_swizzle!(x, y, [0, 1, 4, 5]);
				let tmp1 = simd_swizzle!(x, y, [2, 3, 6, 7]);
				let tmp2 = simd_swizzle!(z, w, [0, 1, 4, 5]);
				let tmp3 = simd_swizzle!(z, w, [2, 3, 6, 7]);
				Self::from_cols(
					$Vec4::of(simd_swizzle!(tmp0, tmp2, [0, 2, 4, 6])),
					$Vec4::of(simd_swizzle!(tmp0, tmp2, [1, 3, 5, 7])),
					$Vec4::of(simd_swizzle!(tmp1, tmp3, [0, 2, 4, 6])),
					$Vec4::of(simd_swizzle!(tmp1, tmp3, [1, 3, 5, 7])),
				)
			}

			/// The determinant (glm's `glm_mat4_determinant`).
			#[inline]
			pub fn determinant(&self) -> $T {
				let (y, z, w) = (self.y_axis.simd(), self.z_axis.simd(), self.w_axis.simd());
				let mula = simd_swizzle!(z, [2, 1, 1, 0]) * simd_swizzle!(w, [3, 3, 2, 3]);
				let mulb = simd_swizzle!(z, [3, 3, 2, 3]) * simd_swizzle!(w, [2, 1, 1, 0]);
				let mulc = simd_swizzle!(z, [2, 1, 0, 0]) * simd_swizzle!(w, [0, 0, 2, 1]);
				let sube = mula - mulb;
				let subf = simd_swizzle!(mulc, [2, 3, 2, 3]) - mulc;

				let mulfaca = simd_swizzle!(y, [1, 0, 0, 0]) * simd_swizzle!(sube, [0, 0, 1, 2]);
				let subtmpb = simd_swizzle!(sube, subf, [1, 3, 4, 4]);
				let mulfacb = simd_swizzle!(y, [2, 2, 1, 1]) * simd_swizzle!(subtmpb, [0, 1, 1, 3]);
				let subres = mulfaca - mulfacb;
				let subtmpc = simd_swizzle!(sube, subf, [2, 2, 4, 5]);
				let mulfacc = simd_swizzle!(y, [3, 3, 3, 2]) * simd_swizzle!(subtmpc, [0, 2, 3, 3]);
				let detcof = (subres + mulfacc) * Simd::from_array([1.0, -1.0, 1.0, -1.0]);
				self.x_axis.dot($Vec4::of(detcof))
			}

			/// The inverse (non-finite when the determinant is zero), by glm's
			/// `glm_mat4_inverse`.
			#[inline]
			pub fn inverse(&self) -> Self {
				let (x, y, z, w) = (self.x_axis.simd(), self.y_axis.simd(), self.z_axis.simd(), self.w_axis.simd());
				// The 2×2 minors of the lower two rows' pairs of columns.
				let fac = |a: Simd<$T, 4>, b: Simd<$T, 4>, c: Simd<$T, 4>, d: Simd<$T, 4>| {
					let swp01 = simd_swizzle!(a, [0, 0, 0, 2]);
					let swp02 = simd_swizzle!(b, [0, 0, 0, 2]);
					c * swp01 - swp02 * d
				};
				let fac0 = fac(
					simd_swizzle!(w, z, [3, 3, 7, 7]),
					simd_swizzle!(w, z, [2, 2, 6, 6]),
					simd_swizzle!(z, y, [2, 2, 6, 6]),
					simd_swizzle!(z, y, [3, 3, 7, 7]),
				);
				let fac1 = fac(
					simd_swizzle!(w, z, [3, 3, 7, 7]),
					simd_swizzle!(w, z, [1, 1, 5, 5]),
					simd_swizzle!(z, y, [1, 1, 5, 5]),
					simd_swizzle!(z, y, [3, 3, 7, 7]),
				);
				let fac2 = fac(
					simd_swizzle!(w, z, [2, 2, 6, 6]),
					simd_swizzle!(w, z, [1, 1, 5, 5]),
					simd_swizzle!(z, y, [1, 1, 5, 5]),
					simd_swizzle!(z, y, [2, 2, 6, 6]),
				);
				let fac3 = fac(
					simd_swizzle!(w, z, [3, 3, 7, 7]),
					simd_swizzle!(w, z, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [3, 3, 7, 7]),
				);
				let fac4 = fac(
					simd_swizzle!(w, z, [2, 2, 6, 6]),
					simd_swizzle!(w, z, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [2, 2, 6, 6]),
				);
				let fac5 = fac(
					simd_swizzle!(w, z, [1, 1, 5, 5]),
					simd_swizzle!(w, z, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [0, 0, 4, 4]),
					simd_swizzle!(z, y, [1, 1, 5, 5]),
				);
				let sign_a = Simd::from_array([-1.0, 1.0, -1.0, 1.0]);
				let sign_b = Simd::from_array([1.0, -1.0, 1.0, -1.0]);

				let vec0 = simd_swizzle!(simd_swizzle!(y, x, [0, 0, 4, 4]), [0, 2, 2, 2]);
				let vec1 = simd_swizzle!(simd_swizzle!(y, x, [1, 1, 5, 5]), [0, 2, 2, 2]);
				let vec2 = simd_swizzle!(simd_swizzle!(y, x, [2, 2, 6, 6]), [0, 2, 2, 2]);
				let vec3 = simd_swizzle!(simd_swizzle!(y, x, [3, 3, 7, 7]), [0, 2, 2, 2]);

				let inv0 = sign_b * (vec1 * fac0 - vec2 * fac1 + vec3 * fac2);
				let inv1 = sign_a * (vec0 * fac0 - vec2 * fac3 + vec3 * fac4);
				let inv2 = sign_b * (vec0 * fac1 - vec1 * fac3 + vec3 * fac5);
				let inv3 = sign_a * (vec0 * fac2 - vec1 * fac4 + vec2 * fac5);

				let row0 = simd_swizzle!(inv0, inv1, [0, 0, 4, 4]);
				let row1 = simd_swizzle!(inv2, inv3, [0, 0, 4, 4]);
				let row2 = simd_swizzle!(row0, row1, [0, 2, 4, 6]);
				let rcp = Simd::splat(1.0 / self.x_axis.dot($Vec4::of(row2)));
				let m = Self::from_cols(
					$Vec4::of(inv0 * rcp),
					$Vec4::of(inv1 * rcp),
					$Vec4::of(inv2 * rcp),
					$Vec4::of(inv3 * rcp),
				);
				debug_assert!(m.is_finite(), "inverse of a singular matrix");
				m
			}

			/// This matrix applied to `rhs`.
			#[inline(always)]
			pub fn mul_vec4(&self, rhs: $Vec4) -> $Vec4 {
				self.x_axis * rhs.x + self.y_axis * rhs.y + self.z_axis * rhs.z + self.w_axis * rhs.w
			}

			/// The product `self * rhs`.
			#[inline(always)]
			pub fn mul_mat4(&self, rhs: &Self) -> Self {
				*self * *rhs
			}

			/// This affine matrix applied to the point `rhs` (translation
			/// included, no perspective divide).
			#[inline(always)]
			pub fn transform_point3(&self, rhs: $Vec3) -> $Vec3 {
				(self.x_axis * rhs.x + self.y_axis * rhs.y + self.z_axis * rhs.z + self.w_axis).truncate()
			}

			/// This affine matrix applied to the vector `rhs` (no translation).
			#[inline(always)]
			pub fn transform_vector3(&self, rhs: $Vec3) -> $Vec3 {
				(self.x_axis * rhs.x + self.y_axis * rhs.y + self.z_axis * rhs.z).truncate()
			}

			/// This projective matrix applied to the point `rhs`, divided by the
			/// resulting `w`.
			#[inline(always)]
			pub fn project_point3(&self, rhs: $Vec3) -> $Vec3 {
				let res = self.x_axis * rhs.x + self.y_axis * rhs.y + self.z_axis * rhs.z + self.w_axis;
				(res / res.w).truncate()
			}
		}

		impl ::std::ops::Mul<$Vec4> for $Mat4 {
			type Output = $Vec4;

			#[inline(always)]
			fn mul(self, rhs: $Vec4) -> $Vec4 {
				self.mul_vec4(rhs)
			}
		}

	};
}

mat4!(Mat4, f32, Vec3, Vec4, Mat3, Quat);
mat4!(DMat4, f64, DVec3, DVec4, DMat3, DQuat);

impl Mat4 {
	/// This matrix in `f64`.
	#[inline(always)]
	pub fn as_dmat4(&self) -> DMat4 {
		DMat4::from_cols(
			self.x_axis.as_dvec4(),
			self.y_axis.as_dvec4(),
			self.z_axis.as_dvec4(),
			self.w_axis.as_dvec4(),
		)
	}
}

impl DMat4 {
	/// This matrix in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_mat4(&self) -> Mat4 {
		Mat4::from_cols(
			self.x_axis.as_vec4(),
			self.y_axis.as_vec4(),
			self.z_axis.as_vec4(),
			self.w_axis.as_vec4(),
		)
	}
}
