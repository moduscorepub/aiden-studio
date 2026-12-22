//! Conversions between each type and the arrays it has the layout of.
//!
//! Every type is `#[repr(C)]` without padding and [`bytemuck::Pod`], so these
//! are bit casts checked at compile time ([`bytemuck::must_cast`]): by value,
//! by reference, and as zero-copy views (`AsRef`, `AsMut`). Slices convert
//! the same way with `bytemuck::cast_slice` (`&[Vec2]` ↔ `&[[f32; 2]]`).

/// Implements `From`/`Into` between `$Ty` and the array `$A` by value and by
/// reference, plus `AsRef<$A>` and `AsMut<$A>`. With `borrow`, also views
/// `&$A` as `&$Ty` (only where `$Ty` is no more aligned than `$A`; the cast
/// fails to compile otherwise).
macro_rules! array_conv {
	($Ty:ty, $A:ty) => {
		impl From<$A> for $Ty {
			#[inline(always)]
			fn from(a: $A) -> Self {
				::bytemuck::must_cast(a)
			}
		}

		impl From<$Ty> for $A {
			#[inline(always)]
			fn from(v: $Ty) -> Self {
				::bytemuck::must_cast(v)
			}
		}

		impl From<&$A> for $Ty {
			#[inline(always)]
			fn from(a: &$A) -> Self {
				::bytemuck::must_cast(*a)
			}
		}

		impl From<&$Ty> for $A {
			#[inline(always)]
			fn from(v: &$Ty) -> Self {
				::bytemuck::must_cast(*v)
			}
		}

		impl AsRef<$A> for $Ty {
			#[inline(always)]
			fn as_ref(&self) -> &$A {
				::bytemuck::must_cast_ref(self)
			}
		}

		impl AsMut<$A> for $Ty {
			#[inline(always)]
			fn as_mut(&mut self) -> &mut $A {
				::bytemuck::must_cast_mut(self)
			}
		}
	};
	($Ty:ty, $A:ty,borrow) => {
		$crate::conv::array_conv!($Ty, $A);

		impl<'a> From<&'a $A> for &'a $Ty {
			#[inline(always)]
			fn from(a: &'a $A) -> Self {
				::bytemuck::must_cast_ref(a)
			}
		}

		impl<'a> From<&'a mut $A> for &'a mut $Ty {
			#[inline(always)]
			fn from(a: &'a mut $A) -> Self {
				::bytemuck::must_cast_mut(a)
			}
		}
	};
}

pub(crate) use array_conv;

use crate::{
	Affine2, Corners, DAffine2, DCorners, DInsets, DMat2, DMat3, DMat4, DQuat, DRect, DSize, DVec2,
	DVec3, DVec4, Insets, Mat2, Mat3, Mat4, Quat, Rect, Size, Vec2, Vec3, Vec4,
};

array_conv!(Vec2, [f32; 2], borrow);
array_conv!(Vec3, [f32; 3], borrow);
array_conv!(Vec4, [f32; 4]);
array_conv!(DVec2, [f64; 2], borrow);
array_conv!(DVec3, [f64; 3], borrow);
array_conv!(DVec4, [f64; 4], borrow);

array_conv!(Mat2, [f32; 4], borrow);
array_conv!(Mat2, [[f32; 2]; 2], borrow);
array_conv!(Mat3, [f32; 9], borrow);
array_conv!(Mat3, [[f32; 3]; 3], borrow);
array_conv!(Mat4, [f32; 16]);
array_conv!(Mat4, [[f32; 4]; 4]);
array_conv!(DMat2, [f64; 4], borrow);
array_conv!(DMat2, [[f64; 2]; 2], borrow);
array_conv!(DMat3, [f64; 9], borrow);
array_conv!(DMat3, [[f64; 3]; 3], borrow);
array_conv!(DMat4, [f64; 16], borrow);
array_conv!(DMat4, [[f64; 4]; 4], borrow);

array_conv!(Affine2, [f32; 6], borrow);
array_conv!(Affine2, [[f32; 2]; 3], borrow);
array_conv!(DAffine2, [f64; 6], borrow);
array_conv!(DAffine2, [[f64; 2]; 3], borrow);

array_conv!(Quat, [f32; 4]);
array_conv!(DQuat, [f64; 4], borrow);

array_conv!(Size, [f32; 2], borrow);
array_conv!(DSize, [f64; 2], borrow);
array_conv!(Rect, [f32; 4], borrow);
array_conv!(DRect, [f64; 4], borrow);
array_conv!(Insets, [f32; 4], borrow);
array_conv!(DInsets, [f64; 4], borrow);
array_conv!(Corners, [f32; 4], borrow);
array_conv!(DCorners, [f64; 4], borrow);
