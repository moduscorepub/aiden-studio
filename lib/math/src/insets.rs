//! Per-side distances in CSS order (top, right, bottom, left): [`Insets`] in
//! `f32` logical px, [`DInsets`] in `f64`. Margins, padding, border widths
//! and safe areas; computed as one 4-lane vector.

use std::simd::Simd;

use bytemuck::{Pod, Zeroable};

use crate::{DRect, DSize, Rect, Size};

/// Distances in from each side of a box in logical px, CSS order.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct Insets {
	/// From the top edge.
	pub top:    f32,
	/// From the right edge.
	pub right:  f32,
	/// From the bottom edge.
	pub bottom: f32,
	/// From the left edge.
	pub left:   f32,
}

/// Distances in from each side of a box in `f64` units, CSS order.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct DInsets {
	/// From the top edge.
	pub top:    f64,
	/// From the right edge.
	pub right:  f64,
	/// From the bottom edge.
	pub bottom: f64,
	/// From the left edge.
	pub left:   f64,
}

macro_rules! insets {
	($Insets:ident, $T:ident, $Rect:ident, $Size:ident) => {
		impl $Insets {
			/// Zero on every side.
			pub const ZERO: Self = Self::splat(0.0);

			/// Insets from the four sides, CSS order.
			#[inline(always)]
			pub const fn new(top: $T, right: $T, bottom: $T, left: $T) -> Self {
				Self { top, right, bottom, left }
			}

			/// Insets from `[top, right, bottom, left]`.
			#[inline(always)]
			pub const fn from_array([top, right, bottom, left]: [$T; 4]) -> Self {
				Self { top, right, bottom, left }
			}

			/// `[top, right, bottom, left]`.
			#[inline(always)]
			pub const fn to_array(&self) -> [$T; 4] {
				[self.top, self.right, self.bottom, self.left]
			}

			/// The same distance on every side.
			#[inline(always)]
			pub const fn splat(v: $T) -> Self {
				Self::new(v, v, v, v)
			}

			/// `vertical` on top and bottom, `horizontal` on left and right
			/// (CSS's two-value form).
			#[inline(always)]
			pub const fn symmetric(vertical: $T, horizontal: $T) -> Self {
				Self::new(vertical, horizontal, vertical, horizontal)
			}

			#[inline(always)]
			const fn simd(self) -> Simd<$T, 4> {
				Simd::from_array([self.top, self.right, self.bottom, self.left])
			}

			#[inline(always)]
			const fn of(v: Simd<$T, 4>) -> Self {
				let [top, right, bottom, left] = v.to_array();
				Self { top, right, bottom, left }
			}

			/// `left + right`.
			#[inline(always)]
			pub fn horizontal(&self) -> $T {
				self.left + self.right
			}

			/// `top + bottom`.
			#[inline(always)]
			pub fn vertical(&self) -> $T {
				self.top + self.bottom
			}

			/// The space the insets take: `horizontal()` by `vertical()`.
			#[inline(always)]
			pub fn size(&self) -> $Size {
				$Size::new(self.horizontal(), self.vertical())
			}

			/// The larger of each pair of sides.
			#[inline(always)]
			pub fn max(self, rhs: Self) -> Self {
				use ::std::simd::{Select, cmp::SimdPartialOrd};
				let (a, b) = (self.simd(), rhs.simd());
				Self::of(a.simd_gt(b).select(a, b))
			}

			/// The smaller of each pair of sides.
			#[inline(always)]
			pub fn min(self, rhs: Self) -> Self {
				use ::std::simd::{Select, cmp::SimdPartialOrd};
				let (a, b) = (self.simd(), rhs.simd());
				Self::of(a.simd_lt(b).select(a, b))
			}
		}

		impl PartialEq for $Insets {
			#[inline(always)]
			fn eq(&self, rhs: &Self) -> bool {
				use ::std::simd::cmp::SimdPartialEq;
				self.simd().simd_eq(rhs.simd()).all()
			}
		}

		impl ::std::ops::Add for $Insets {
			type Output = Self;

			#[inline(always)]
			fn add(self, rhs: Self) -> Self {
				Self::of(self.simd() + rhs.simd())
			}
		}

		impl ::std::ops::Sub for $Insets {
			type Output = Self;

			#[inline(always)]
			fn sub(self, rhs: Self) -> Self {
				Self::of(self.simd() - rhs.simd())
			}
		}

		impl ::std::ops::Mul<$T> for $Insets {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $T) -> Self {
				Self::of(self.simd() * Simd::splat(rhs))
			}
		}

		impl ::std::ops::Neg for $Insets {
			type Output = Self;

			#[inline(always)]
			fn neg(self) -> Self {
				Self::of(-self.simd())
			}
		}

		impl ::std::ops::AddAssign for $Insets {
			#[inline(always)]
			fn add_assign(&mut self, rhs: Self) {
				*self = *self + rhs;
			}
		}

		impl ::std::ops::SubAssign for $Insets {
			#[inline(always)]
			fn sub_assign(&mut self, rhs: Self) {
				*self = *self - rhs;
			}
		}

		impl $Rect {
			/// This rectangle with each side moved in by `insets` (out for
			/// negative ones); the size can go negative.
			#[inline(always)]
			pub fn inset(&self, insets: &$Insets) -> Self {
				Self::new(
					self.x + insets.left,
					self.y + insets.top,
					self.w - insets.horizontal(),
					self.h - insets.vertical(),
				)
			}

			/// This rectangle with each side moved out by `insets`.
			#[inline(always)]
			pub fn outset_by(&self, insets: &$Insets) -> Self {
				self.inset(&-*insets)
			}
		}
	};
}

insets!(Insets, f32, Rect, Size);
insets!(DInsets, f64, DRect, DSize);
