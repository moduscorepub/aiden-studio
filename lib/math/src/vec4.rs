//! 4D vectors: [`Vec4`] in `f32` (16-byte aligned, one SIMD register),
//! [`DVec4`] in `f64`.

use std::simd::Simd;

use bytemuck::{Pod, Zeroable};

use crate::{BVec4, DVec2, DVec3, Vec2, Vec3, vec::impl_vec};

/// A 4D vector in `f32`, 16-byte aligned: homogeneous coordinates, matrix
/// columns.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C, align(16))]
pub struct Vec4 {
	/// The x component.
	pub x: f32,
	/// The y component.
	pub y: f32,
	/// The z component.
	pub z: f32,
	/// The w component.
	pub w: f32,
}

/// A 4D vector in `f64`.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct DVec4 {
	/// The x component.
	pub x: f64,
	/// The y component.
	pub y: f64,
	/// The z component.
	pub z: f64,
	/// The w component.
	pub w: f64,
}

macro_rules! vec4 {
	($Vec4:ident, $T:ident, $M:ident, $Vec2:ident, $Vec3:ident, sum = $sum:expr) => {
		impl_vec!(
			$Vec4, $T, 4, $M, BVec4, [x 0 with_x, y 1 with_y, z 2 with_z, w 3 with_w],
			sum = $sum
		);

		impl $Vec4 {
			/// The unit vector along +x.
			pub const X: Self = Self::new(1.0, 0.0, 0.0, 0.0);
			/// The unit vector along +y.
			pub const Y: Self = Self::new(0.0, 1.0, 0.0, 0.0);
			/// The unit vector along +z.
			pub const Z: Self = Self::new(0.0, 0.0, 1.0, 0.0);
			/// The unit vector along +w.
			pub const W: Self = Self::new(0.0, 0.0, 0.0, 1.0);
			/// The unit vector along -x.
			pub const NEG_X: Self = Self::new(-1.0, 0.0, 0.0, 0.0);
			/// The unit vector along -y.
			pub const NEG_Y: Self = Self::new(0.0, -1.0, 0.0, 0.0);
			/// The unit vector along -z.
			pub const NEG_Z: Self = Self::new(0.0, 0.0, -1.0, 0.0);
			/// The unit vector along -w.
			pub const NEG_W: Self = Self::new(0.0, 0.0, 0.0, -1.0);
			/// The unit axes.
			pub const AXES: [Self; 4] = [Self::X, Self::Y, Self::Z, Self::W];

			/// The `x`, `y` and `z` components.
			#[inline(always)]
			pub const fn truncate(self) -> $Vec3 {
				$Vec3::new(self.x, self.y, self.z)
			}

			/// The `x`, `y` and `z` components (glam's swizzle; same as
			/// [`Self::truncate`]).
			#[inline(always)]
			pub const fn xyz(self) -> $Vec3 {
				self.truncate()
			}

			/// The 3D point these homogeneous coordinates name: `xyz / w`
			/// (`w` non-zero).
			#[inline(always)]
			pub fn project(self) -> $Vec3 {
				debug_assert!(self.w != 0.0, "project: w must be non-zero");
				self.truncate() / self.w
			}
		}

		impl From<($T, $T, $T, $T)> for $Vec4 {
			#[inline(always)]
			fn from((x, y, z, w): ($T, $T, $T, $T)) -> Self {
				Self::new(x, y, z, w)
			}
		}

		impl From<$Vec4> for ($T, $T, $T, $T) {
			#[inline(always)]
			fn from(v: $Vec4) -> Self {
				(v.x, v.y, v.z, v.w)
			}
		}

		impl From<($Vec3, $T)> for $Vec4 {
			#[inline(always)]
			fn from((v, w): ($Vec3, $T)) -> Self {
				Self::new(v.x, v.y, v.z, w)
			}
		}

		impl From<($Vec2, $T, $T)> for $Vec4 {
			#[inline(always)]
			fn from((v, z, w): ($Vec2, $T, $T)) -> Self {
				Self::new(v.x, v.y, z, w)
			}
		}

		impl From<($Vec2, $Vec2)> for $Vec4 {
			#[inline(always)]
			fn from((a, b): ($Vec2, $Vec2)) -> Self {
				Self::new(a.x, a.y, b.x, b.y)
			}
		}
	};
}

// Pairwise, as NEON's horizontal add (glam's `Vec4` there) sums.
vec4!(Vec4, f32, i32, Vec2, Vec3, sum = |v: Simd<f32, 4>| (v[0] + v[1]) + (v[2] + v[3]));
vec4!(DVec4, f64, i64, DVec2, DVec3, sum = |v: Simd<f64, 4>| v[0] + v[1] + v[2] + v[3]);

impl Vec4 {
	/// This vector in `f64`.
	#[inline(always)]
	pub fn as_dvec4(self) -> DVec4 {
		use std::simd::num::SimdFloat;
		DVec4::of(self.simd().cast())
	}
}

impl DVec4 {
	/// This vector in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_vec4(self) -> Vec4 {
		use std::simd::num::SimdFloat;
		Vec4::of(self.simd().cast())
	}
}

impl From<Vec4> for DVec4 {
	#[inline(always)]
	fn from(v: Vec4) -> Self {
		v.as_dvec4()
	}
}
