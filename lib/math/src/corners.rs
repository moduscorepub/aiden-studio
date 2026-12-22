//! Per-corner values in CSS order (top-left, top-right, bottom-right,
//! bottom-left): [`Corners`] in `f32` logical px, [`DCorners`] in `f64`.
//! Circular corner radii of rounded boxes; computed as one 4-lane vector.

use std::simd::Simd;

use bytemuck::{Pod, Zeroable};

/// One value per corner of a box in logical px, clockwise from the top-left
/// (CSS `border-radius` order).
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct Corners {
	/// The top-left corner.
	pub top_left:     f32,
	/// The top-right corner.
	pub top_right:    f32,
	/// The bottom-right corner.
	pub bottom_right: f32,
	/// The bottom-left corner.
	pub bottom_left:  f32,
}

/// One value per corner of a box in `f64` units, clockwise from the
/// top-left.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct DCorners {
	/// The top-left corner.
	pub top_left:     f64,
	/// The top-right corner.
	pub top_right:    f64,
	/// The bottom-right corner.
	pub bottom_right: f64,
	/// The bottom-left corner.
	pub bottom_left:  f64,
}

macro_rules! corners {
	($Corners:ident, $T:ident) => {
		impl $Corners {
			/// Zero at every corner.
			pub const ZERO: Self = Self::splat(0.0);

			/// Corners clockwise from the top-left.
			#[inline(always)]
			pub const fn new(top_left: $T, top_right: $T, bottom_right: $T, bottom_left: $T) -> Self {
				Self { top_left, top_right, bottom_right, bottom_left }
			}

			/// The same value at every corner.
			#[inline(always)]
			pub const fn splat(v: $T) -> Self {
				Self::new(v, v, v, v)
			}

			/// Corners from `[top_left, top_right, bottom_right, bottom_left]`.
			#[inline(always)]
			pub const fn from_array([tl, tr, br, bl]: [$T; 4]) -> Self {
				Self::new(tl, tr, br, bl)
			}

			/// `[top_left, top_right, bottom_right, bottom_left]`.
			#[inline(always)]
			pub const fn to_array(&self) -> [$T; 4] {
				[self.top_left, self.top_right, self.bottom_right, self.bottom_left]
			}

			#[inline(always)]
			const fn simd(self) -> Simd<$T, 4> {
				Simd::from_array(self.to_array())
			}

			#[inline(always)]
			const fn of(v: Simd<$T, 4>) -> Self {
				Self::from_array(v.to_array())
			}

			/// Whether every corner is zero (square corners).
			#[inline(always)]
			pub fn is_zero(&self) -> bool {
				*self == Self::ZERO
			}

			/// The largest corner value.
			#[inline(always)]
			pub fn max_element(&self) -> $T {
				use ::std::simd::num::SimdFloat;
				self.simd().reduce_max()
			}

			/// The larger of each pair of corners.
			#[inline(always)]
			pub fn max(self, rhs: Self) -> Self {
				use ::std::simd::{Select, cmp::SimdPartialOrd};
				let (a, b) = (self.simd(), rhs.simd());
				Self::of(a.simd_gt(b).select(a, b))
			}

			/// The smaller of each pair of corners.
			#[inline(always)]
			pub fn min(self, rhs: Self) -> Self {
				use ::std::simd::{Select, cmp::SimdPartialOrd};
				let (a, b) = (self.simd(), rhs.simd());
				Self::of(a.simd_lt(b).select(a, b))
			}

			/// Each corner clamped to `0.0..=max`.
			#[inline(always)]
			pub fn clamp(self, max: $T) -> Self {
				self.max(Self::ZERO).min(Self::splat(max))
			}
		}

		impl PartialEq for $Corners {
			#[inline(always)]
			fn eq(&self, rhs: &Self) -> bool {
				use ::std::simd::cmp::SimdPartialEq;
				self.simd().simd_eq(rhs.simd()).all()
			}
		}

		impl ::std::ops::Mul<$T> for $Corners {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $T) -> Self {
				Self::of(self.simd() * Simd::splat(rhs))
			}
		}

		impl ::std::ops::Add for $Corners {
			type Output = Self;

			#[inline(always)]
			fn add(self, rhs: Self) -> Self {
				Self::of(self.simd() + rhs.simd())
			}
		}

		impl ::std::ops::Sub for $Corners {
			type Output = Self;

			#[inline(always)]
			fn sub(self, rhs: Self) -> Self {
				Self::of(self.simd() - rhs.simd())
			}
		}
	};
}

corners!(Corners, f32);
corners!(DCorners, f64);

impl Corners {
	/// These corners in `f64`.
	#[inline(always)]
	pub fn as_dcorners(self) -> DCorners {
		use std::simd::num::SimdFloat;
		DCorners::of(self.simd().cast())
	}
}

impl DCorners {
	/// These corners in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_corners(self) -> Corners {
		use std::simd::num::SimdFloat;
		Corners::of(self.simd().cast())
	}
}
