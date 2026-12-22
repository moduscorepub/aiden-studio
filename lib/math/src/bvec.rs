//! Boolean vectors: per-component results of vector comparisons
//! ([`Vec2::cmplt`](crate::Vec2::cmplt), …) and masks for
//! [`Vec2::select`](crate::Vec2::select).
//!
//! `any` and `all` reduce the components as a SIMD mask ([`Reduce`]): on a
//! comparison's result (`a.cmplt(b).all()`) the bools fold away and the
//! compare's lanes reduce in their register (`addp` on NEON, `movmskps` on
//! SSE); an `&&` chain over the bools spilled them to the stack instead.

use std::simd::{Mask, MaskElement};

/// `all` and `any` over a mask of any vector's lane count, the reductions
/// every type's `==`, `is_finite` and [`BVec3::all`] end in. Three lanes pad
/// to four (with the reduction's identity): LLVM reduces a 3-lane mask lane
/// by lane, through the stack on x86.
pub trait Reduce {
	/// Whether every lane is set.
	fn reduce_all(self) -> bool;
	/// Whether any lane is set.
	fn reduce_any(self) -> bool;
}

macro_rules! reduce {
	($($N:literal => $padded:literal),+) => {$(
		impl<T: MaskElement> Reduce for Mask<T, $N> {
			#[inline(always)]
			fn reduce_all(self) -> bool {
				self.resize::<$padded>(true).all()
			}

			#[inline(always)]
			fn reduce_any(self) -> bool {
				self.resize::<$padded>(false).any()
			}
		}
	)+};
}

reduce!(2 => 2, 3 => 4, 4 => 4);

macro_rules! bvec {
	($(#[$doc:meta])* $BVec:ident, $N:literal, [$($f:ident $i:literal),+]) => {
		$(#[$doc])*
		#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, ::bytemuck::Zeroable)]
		#[repr(C)]
		pub struct $BVec {
			$(
				#[doc = concat!("The `", stringify!($f), "` component.")]
				pub $f: bool,
			)+
		}

		impl $BVec {
			/// All false.
			pub const FALSE: Self = Self::splat(false);
			/// All true.
			pub const TRUE: Self = Self::splat(true);

			/// A mask from its components.
			#[inline(always)]
			pub const fn new($($f: bool),+) -> Self {
				Self { $($f),+ }
			}

			/// Every component set to `v`.
			#[inline(always)]
			pub const fn splat(v: bool) -> Self {
				Self { $($f: v),+ }
			}

			/// A mask from its components in an array.
			#[inline(always)]
			pub const fn from_array(a: [bool; $N]) -> Self {
				let [$($f),+] = a;
				Self { $($f),+ }
			}

			/// One bit per component, `x` lowest.
			#[inline(always)]
			pub const fn bitmask(self) -> u32 {
				0 $(| ((self.$f as u32) << $i))+
			}

			/// Whether any component is true.
			#[inline(always)]
			pub fn any(self) -> bool {
				Mask::<i32, $N>::from_array(self.into()).reduce_any()
			}

			/// Whether every component is true.
			#[inline(always)]
			pub fn all(self) -> bool {
				Mask::<i32, $N>::from_array(self.into()).reduce_all()
			}

			/// Component `index`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub const fn test(&self, index: usize) -> bool {
				match index {
					$($i => self.$f,)+
					_ => panic!("index out of bounds"),
				}
			}

			/// Sets component `index` to `value`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub const fn set(&mut self, index: usize, value: bool) {
				match index {
					$($i => self.$f = value,)+
					_ => panic!("index out of bounds"),
				}
			}
		}

		impl From<[bool; $N]> for $BVec {
			#[inline(always)]
			fn from(a: [bool; $N]) -> Self {
				Self::from_array(a)
			}
		}

		impl From<$BVec> for [bool; $N] {
			#[inline(always)]
			fn from(m: $BVec) -> Self {
				[$(m.$f),+]
			}
		}

		impl ::std::ops::BitAnd for $BVec {
			type Output = Self;

			#[inline(always)]
			fn bitand(self, rhs: Self) -> Self {
				Self { $($f: self.$f & rhs.$f),+ }
			}
		}

		impl ::std::ops::BitOr for $BVec {
			type Output = Self;

			#[inline(always)]
			fn bitor(self, rhs: Self) -> Self {
				Self { $($f: self.$f | rhs.$f),+ }
			}
		}

		impl ::std::ops::BitXor for $BVec {
			type Output = Self;

			#[inline(always)]
			fn bitxor(self, rhs: Self) -> Self {
				Self { $($f: self.$f ^ rhs.$f),+ }
			}
		}

		impl ::std::ops::Not for $BVec {
			type Output = Self;

			#[inline(always)]
			fn not(self) -> Self {
				Self { $($f: !self.$f),+ }
			}
		}

		impl ::std::ops::BitAndAssign for $BVec {
			#[inline(always)]
			fn bitand_assign(&mut self, rhs: Self) {
				*self = *self & rhs;
			}
		}

		impl ::std::ops::BitOrAssign for $BVec {
			#[inline(always)]
			fn bitor_assign(&mut self, rhs: Self) {
				*self = *self | rhs;
			}
		}

		impl ::std::ops::BitXorAssign for $BVec {
			#[inline(always)]
			fn bitxor_assign(&mut self, rhs: Self) {
				*self = *self ^ rhs;
			}
		}

		impl ::std::fmt::Debug for $BVec {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.write_str(concat!(stringify!($BVec), "("))?;
				$(
					if $i > 0 {
						f.write_str(", ")?;
					}
					write!(f, "{:#x}", if self.$f { u32::MAX } else { 0 })?;
				)+
				f.write_str(")")
			}
		}

		impl ::std::fmt::Display for $BVec {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.write_str("[")?;
				$(
					if $i > 0 {
						f.write_str(", ")?;
					}
					write!(f, "{}", self.$f)?;
				)+
				f.write_str("]")
			}
		}
	};
}

bvec!(
	/// Two booleans: the per-component result of a 2D comparison.
	BVec2, 2, [x 0, y 1]
);
bvec!(
	/// Three booleans: the per-component result of a 3D comparison.
	BVec3, 3, [x 0, y 1, z 2]
);
bvec!(
	/// Four booleans: the per-component result of a 4D comparison.
	BVec4, 4, [x 0, y 1, z 2, w 3]
);
