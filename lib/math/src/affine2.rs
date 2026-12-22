//! 2D affine transforms: [`Affine2`] in `f32`, [`DAffine2`] in `f64`, a 2×2
//! linear part and a translation.

use bytemuck::{Pod, Zeroable};

use crate::{DMat2, DMat3, DVec2, Mat2, Mat3, Vec2};

/// A 2D affine transform in `f32`: `matrix2 * p + translation`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Affine2 {
	/// The linear part (rotation, scale, shear).
	pub matrix2:     Mat2,
	/// The translation, applied after the linear part.
	pub translation: Vec2,
}

/// A 2D affine transform in `f64`: `matrix2 * p + translation`.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct DAffine2 {
	/// The linear part (rotation, scale, shear).
	pub matrix2:     DMat2,
	/// The translation, applied after the linear part.
	pub translation: DVec2,
}

macro_rules! affine2 {
	($Affine2:ident, $T:ident, $Vec2:ident, $Mat2:ident, $Mat3:ident) => {
		impl $Affine2 {
			/// No change.
			pub const IDENTITY: Self = Self { matrix2: $Mat2::IDENTITY, translation: $Vec2::ZERO };
			/// All NaN.
			pub const NAN: Self = Self { matrix2: $Mat2::NAN, translation: $Vec2::NAN };
			/// Maps everything to the origin.
			pub const ZERO: Self = Self { matrix2: $Mat2::ZERO, translation: $Vec2::ZERO };

			/// A transform from the images of +x and +y and the translation.
			#[inline(always)]
			pub const fn from_cols(x_axis: $Vec2, y_axis: $Vec2, z_axis: $Vec2) -> Self {
				Self { matrix2: $Mat2::from_cols(x_axis, y_axis), translation: z_axis }
			}

			/// A transform from `[x_axis, y_axis, translation]` flattened.
			#[inline(always)]
			pub const fn from_cols_array(m: &[$T; 6]) -> Self {
				let [a, b, c, d, e, f] = *m;
				Self::from_cols($Vec2::new(a, b), $Vec2::new(c, d), $Vec2::new(e, f))
			}

			/// `[x_axis, y_axis, translation]` flattened.
			#[inline(always)]
			pub const fn to_cols_array(&self) -> [$T; 6] {
				let (x, y, z) = (self.matrix2.x_axis, self.matrix2.y_axis, self.translation);
				[x.x, x.y, y.x, y.y, z.x, z.y]
			}

			/// A transform from `[x_axis, y_axis, translation]` as arrays.
			#[inline(always)]
			pub fn from_cols_array_2d(m: &[[$T; 2]; 3]) -> Self {
				Self::from_cols(m[0].into(), m[1].into(), m[2].into())
			}

			/// `[x_axis, y_axis, translation]` as arrays.
			#[inline(always)]
			pub const fn to_cols_array_2d(&self) -> [[$T; 2]; 3] {
				[
					self.matrix2.x_axis.to_array(),
					self.matrix2.y_axis.to_array(),
					self.translation.to_array(),
				]
			}

			/// A scale along the axes.
			#[inline(always)]
			pub const fn from_scale(scale: $Vec2) -> Self {
				Self { matrix2: $Mat2::from_diagonal(scale), translation: $Vec2::ZERO }
			}

			/// A rotation by `angle` radians.
			#[inline]
			pub fn from_angle(angle: $T) -> Self {
				Self { matrix2: $Mat2::from_angle(angle), translation: $Vec2::ZERO }
			}

			/// A translation.
			#[inline(always)]
			pub const fn from_translation(translation: $Vec2) -> Self {
				Self { matrix2: $Mat2::IDENTITY, translation }
			}

			/// A linear map without translation.
			#[inline(always)]
			pub const fn from_mat2(matrix2: $Mat2) -> Self {
				Self { matrix2, translation: $Vec2::ZERO }
			}

			/// A linear map, then a translation.
			#[inline(always)]
			pub const fn from_mat2_translation(matrix2: $Mat2, translation: $Vec2) -> Self {
				Self { matrix2, translation }
			}

			/// A scale, then a rotation by `angle` radians, then a translation.
			#[inline]
			pub fn from_scale_angle_translation(scale: $Vec2, angle: $T, translation: $Vec2) -> Self {
				let rotation = $Mat2::from_angle(angle);
				Self {
					matrix2: $Mat2::from_cols(rotation.x_axis * scale.x, rotation.y_axis * scale.y),
					translation,
				}
			}

			/// A rotation by `angle` radians, then a translation.
			#[inline]
			pub fn from_angle_translation(angle: $T, translation: $Vec2) -> Self {
				Self { matrix2: $Mat2::from_angle(angle), translation }
			}

			/// The affine part of a homogeneous 3×3 matrix (its last row
			/// ignored).
			#[inline(always)]
			pub const fn from_mat3(m: $Mat3) -> Self {
				Self::from_cols(m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate())
			}

			/// The scale, rotation angle and translation this transform
			/// composes (inverse of [`Self::from_scale_angle_translation`]); a
			/// negative determinant flips the x scale.
			#[inline]
			pub fn to_scale_angle_translation(&self) -> ($Vec2, $T, $Vec2) {
				let det = self.matrix2.determinant();
				debug_assert!(det != 0.0, "to_scale_angle_translation of a singular transform");
				let scale = $Vec2::new(
					self.matrix2.x_axis.length() * det.signum(),
					self.matrix2.y_axis.length(),
				);
				let angle = (-self.matrix2.y_axis.x).atan2(self.matrix2.y_axis.y);
				(scale, angle, self.translation)
			}

			/// The point `rhs` transformed.
			#[inline(always)]
			pub fn transform_point2(&self, rhs: $Vec2) -> $Vec2 {
				self.matrix2 * rhs + self.translation
			}

			/// The vector `rhs` transformed (no translation).
			#[inline(always)]
			pub fn transform_vector2(&self, rhs: $Vec2) -> $Vec2 {
				self.matrix2 * rhs
			}

			/// The columns' lanes: `x_axis`, `y_axis`, `translation`.
			#[inline(always)]
			const fn simd(&self) -> [::std::simd::Simd<$T, 2>; 3] {
				[self.matrix2.x_axis.simd(), self.matrix2.y_axis.simd(), self.translation.simd()]
			}

			/// Whether every element is finite.
			#[inline]
			pub fn is_finite(&self) -> bool {
				use ::std::simd::num::SimdFloat;
				let [x, y, z] = self.simd();
				(x.is_finite() & y.is_finite() & z.is_finite()).all()
			}

			/// Whether any element is NaN.
			#[inline]
			pub fn is_nan(&self) -> bool {
				use ::std::simd::num::SimdFloat;
				let [x, y, z] = self.simd();
				(x.is_nan() | y.is_nan() | z.is_nan()).any()
			}

			/// The inverse transform (non-finite when the linear part is
			/// singular).
			#[inline]
			pub fn inverse(&self) -> Self {
				let matrix2 = self.matrix2.inverse();
				Self { matrix2, translation: -(matrix2 * self.translation) }
			}

			/// Whether every element differs from `rhs`'s by at most
			/// `max_abs_diff`.
			#[inline]
			pub fn abs_diff_eq(&self, rhs: Self, max_abs_diff: $T) -> bool {
				use ::std::simd::{cmp::SimdPartialOrd, num::SimdFloat};
				let ([a, b, c], [d, e, f]) = (self.simd(), rhs.simd());
				let max = ::std::simd::Simd::splat(max_abs_diff);
				((a - d).abs().simd_le(max) & (b - e).abs().simd_le(max) & (c - f).abs().simd_le(max))
					.all()
			}
		}

		impl Default for $Affine2 {
			#[inline(always)]
			fn default() -> Self {
				Self::IDENTITY
			}
		}

		impl PartialEq for $Affine2 {
			#[inline]
			fn eq(&self, rhs: &Self) -> bool {
				use ::std::simd::cmp::SimdPartialEq;
				let ([a, b, c], [d, e, f]) = (self.simd(), rhs.simd());
				(a.simd_eq(d) & b.simd_eq(e) & c.simd_eq(f)).all()
			}
		}

		impl ::std::fmt::Debug for $Affine2 {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.debug_struct(stringify!($Affine2))
					.field("matrix2", &self.matrix2)
					.field("translation", &self.translation)
					.finish()
			}
		}

		impl ::std::fmt::Display for $Affine2 {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				let (x, y, z) = (self.matrix2.x_axis, self.matrix2.y_axis, self.translation);
				match f.precision() {
					Some(p) => write!(f, "[{x:.p$}, {y:.p$}, {z:.p$}]"),
					None => write!(f, "[{x}, {y}, {z}]"),
				}
			}
		}

		impl ::std::ops::Mul for $Affine2 {
			type Output = Self;

			/// `rhs`, then `self`.
			#[inline(always)]
			fn mul(self, rhs: Self) -> Self {
				Self {
					matrix2:     self.matrix2 * rhs.matrix2,
					translation: self.matrix2 * rhs.translation + self.translation,
				}
			}
		}

		impl ::std::ops::MulAssign for $Affine2 {
			#[inline(always)]
			fn mul_assign(&mut self, rhs: Self) {
				*self = *self * rhs;
			}
		}

		impl ::std::ops::Mul<$Mat3> for $Affine2 {
			type Output = $Mat3;

			#[inline(always)]
			fn mul(self, rhs: $Mat3) -> $Mat3 {
				$Mat3::from(self) * rhs
			}
		}

		impl ::std::iter::Product for $Affine2 {
			fn product<I: Iterator<Item = Self>>(iter: I) -> Self {
				iter.fold(Self::IDENTITY, |a, b| a * b)
			}
		}

		impl<'a> ::std::iter::Product<&'a $Affine2> for $Affine2 {
			fn product<I: Iterator<Item = &'a Self>>(iter: I) -> Self {
				iter.fold(Self::IDENTITY, |a, b| a * *b)
			}
		}
	};
}

affine2!(Affine2, f32, Vec2, Mat2, Mat3);
affine2!(DAffine2, f64, DVec2, DMat2, DMat3);

impl Affine2 {
	/// This transform in `f64`.
	#[inline(always)]
	pub fn as_daffine2(&self) -> DAffine2 {
		DAffine2 { matrix2: self.matrix2.as_dmat2(), translation: self.translation.as_dvec2() }
	}
}

impl DAffine2 {
	/// This transform in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_affine2(&self) -> Affine2 {
		Affine2 { matrix2: self.matrix2.as_mat2(), translation: self.translation.as_vec2() }
	}
}
