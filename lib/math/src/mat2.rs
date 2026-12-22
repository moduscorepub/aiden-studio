//! 2×2 column-major matrices: [`Mat2`] in `f32`, [`DMat2`] in `f64`.

use bytemuck::{Pod, Zeroable};

use crate::{DMat3, DVec2, Mat3, Vec2, mat::impl_mat};

/// A 2×2 column-major matrix in `f32`: a 2D linear map (rotation, scale,
/// shear).
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Mat2 {
	/// The first column: where the map sends +x.
	pub x_axis: Vec2,
	/// The second column: where the map sends +y.
	pub y_axis: Vec2,
}

/// A 2×2 column-major matrix in `f64`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct DMat2 {
	/// The first column: where the map sends +x.
	pub x_axis: DVec2,
	/// The second column: where the map sends +y.
	pub y_axis: DVec2,
}

macro_rules! mat2 {
	($Mat2:ident, $T:ident, $Vec2:ident, $Mat3:ident) => {
		impl_mat!($Mat2, $T, $Vec2, 2 x 2 = 4, [x_axis 0, y_axis 1]);

		impl $Mat2 {
			/// The identity.
			pub const IDENTITY: Self = Self::from_cols($Vec2::X, $Vec2::Y);

			/// A matrix from its elements, column by column.
			#[inline(always)]
			pub const fn new(m00: $T, m01: $T, m10: $T, m11: $T) -> Self {
				Self::from_cols($Vec2::new(m00, m01), $Vec2::new(m10, m11))
			}

			/// A scale along the axes.
			#[inline(always)]
			pub const fn from_diagonal(diagonal: $Vec2) -> Self {
				Self::new(diagonal.x, 0.0, 0.0, diagonal.y)
			}

			/// A rotation by `angle` radians, then a scale along the axes.
			#[inline]
			pub fn from_scale_angle(scale: $Vec2, angle: $T) -> Self {
				let (sin, cos) = angle.sin_cos();
				Self::new(cos * scale.x, sin * scale.x, -sin * scale.y, cos * scale.y)
			}

			/// A rotation by `angle` radians.
			#[inline]
			pub fn from_angle(angle: $T) -> Self {
				let (sin, cos) = angle.sin_cos();
				Self::new(cos, sin, -sin, cos)
			}

			/// The upper-left 2×2 of `m`.
			#[inline(always)]
			pub const fn from_mat3(m: $Mat3) -> Self {
				Self::from_cols(m.x_axis.truncate(), m.y_axis.truncate())
			}

			/// Row `index`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub fn row(&self, index: usize) -> $Vec2 {
				$Vec2::new(self.x_axis[index], self.y_axis[index])
			}

			/// The diagonal.
			#[inline(always)]
			pub const fn diagonal(&self) -> $Vec2 {
				$Vec2::new(self.x_axis.x, self.y_axis.y)
			}

			/// The transpose.
			#[inline(always)]
			pub const fn transpose(&self) -> Self {
				Self::new(self.x_axis.x, self.y_axis.x, self.x_axis.y, self.y_axis.y)
			}

			/// The determinant.
			#[inline(always)]
			pub fn determinant(&self) -> $T {
				self.x_axis.perp_dot(self.y_axis)
			}

			/// The inverse (non-finite when the determinant is zero).
			#[inline]
			pub fn inverse(&self) -> Self {
				let inv_det = 1.0 / self.determinant();
				let m = Self::from_cols(
					$Vec2::new(self.y_axis.y, -self.x_axis.y) * inv_det,
					$Vec2::new(-self.y_axis.x, self.x_axis.x) * inv_det,
				);
				debug_assert!(m.is_finite(), "inverse of a singular matrix");
				m
			}

			/// This matrix applied to `rhs`.
			#[inline(always)]
			pub fn mul_vec2(&self, rhs: $Vec2) -> $Vec2 {
				self.x_axis * rhs.x + self.y_axis * rhs.y
			}

			/// The product `self * rhs`.
			#[inline(always)]
			pub fn mul_mat2(&self, rhs: &Self) -> Self {
				*self * *rhs
			}
		}

		impl ::std::ops::Mul<$Vec2> for $Mat2 {
			type Output = $Vec2;

			#[inline(always)]
			fn mul(self, rhs: $Vec2) -> $Vec2 {
				self.mul_vec2(rhs)
			}
		}

	};
}

mat2!(Mat2, f32, Vec2, Mat3);
mat2!(DMat2, f64, DVec2, DMat3);

impl Mat2 {
	/// This matrix in `f64`.
	#[inline(always)]
	pub fn as_dmat2(&self) -> DMat2 {
		DMat2::from_cols(self.x_axis.as_dvec2(), self.y_axis.as_dvec2())
	}
}

impl DMat2 {
	/// This matrix in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_mat2(&self) -> Mat2 {
		Mat2::from_cols(self.x_axis.as_vec2(), self.y_axis.as_vec2())
	}
}
