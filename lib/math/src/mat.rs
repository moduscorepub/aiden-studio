//! The API every column-major matrix shares, defined once: [`impl_mat!`]
//! adds element-wise arithmetic, column access, comparisons and formatting
//! over a matrix's column vectors, so each operation runs on SIMD lanes a
//! column at a time; whole-matrix tests (`==`, `is_finite`) combine the
//! columns' masks and reduce once, without a branch per column. Each
//! matrix's own file adds its constructors, products, determinant and
//! inverse.

/// Implements the shared matrix API on `$Mat`: `$C` columns of `$R`-element
/// `$Col` vectors, named in `[field index, …]` order; `$LEN` is `$R * $C`.
macro_rules! impl_mat {
	($Mat:ident, $T:ident, $Col:ident, $R:literal x $C:literal = $LEN:literal, [$($c:ident $i:literal),+]) => {
		impl $Mat {
			/// All zeroes.
			pub const ZERO: Self = Self { $($c: $Col::ZERO),+ };
			/// All NaN.
			pub const NAN: Self = Self { $($c: $Col::NAN),+ };

			/// A matrix from its columns.
			#[inline(always)]
			pub const fn from_cols($($c: $Col),+) -> Self {
				Self { $($c),+ }
			}

			/// The elements, column by column.
			#[inline(always)]
			pub fn to_cols_array(&self) -> [$T; $LEN] {
				let mut out = [0.0; $LEN];
				for (dst, col) in out.as_chunks_mut().0.iter_mut().zip([$(self.$c),+]) {
					*dst = col.to_array();
				}
				out
			}

			/// A matrix from its elements, column by column.
			#[inline(always)]
			pub const fn from_cols_array(m: &[$T; $LEN]) -> Self {
				let (cols, _) = m.as_chunks();
				Self { $($c: $Col::from_array(cols[$i])),+ }
			}

			/// The columns as arrays.
			#[inline(always)]
			pub const fn to_cols_array_2d(&self) -> [[$T; $R]; $C] {
				[$(self.$c.to_array()),+]
			}

			/// A matrix from its columns as arrays.
			#[inline(always)]
			pub const fn from_cols_array_2d(m: &[[$T; $R]; $C]) -> Self {
				Self { $($c: $Col::from_array(m[$i])),+ }
			}

			/// A matrix from the first elements of `slice`, column by column.
			///
			/// # Panics
			/// When `slice` is shorter than the matrix.
			#[inline]
			pub const fn from_cols_slice(slice: &[$T]) -> Self {
				Self::from_cols_array(slice.first_chunk().expect("slice shorter than the matrix"))
			}

			/// Column `index`.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub fn col(&self, index: usize) -> $Col {
				match index {
					$($i => self.$c,)+
					_ => panic!("index out of bounds"),
				}
			}

			/// Column `index`, mutable.
			///
			/// # Panics
			/// When `index` is out of range.
			#[inline]
			pub fn col_mut(&mut self, index: usize) -> &mut $Col {
				match index {
					$($i => &mut self.$c,)+
					_ => panic!("index out of bounds"),
				}
			}

			/// Whether every element is finite.
			#[inline]
			pub fn is_finite(&self) -> bool {
				use ::std::simd::num::SimdFloat;

				use $crate::bvec::Reduce;
				($(self.$c.simd().is_finite())&+).reduce_all()
			}

			/// Whether any element is NaN.
			#[inline]
			pub fn is_nan(&self) -> bool {
				use ::std::simd::num::SimdFloat;

				use $crate::bvec::Reduce;
				($(self.$c.simd().is_nan())|+).reduce_any()
			}

			/// The absolute value of each element.
			#[inline]
			pub fn abs(&self) -> Self {
				Self { $($c: self.$c.abs()),+ }
			}

			/// Whether every element differs from `rhs`'s by at most
			/// `max_abs_diff`.
			#[inline]
			pub fn abs_diff_eq(&self, rhs: Self, max_abs_diff: $T) -> bool {
				use ::std::simd::{cmp::SimdPartialOrd, num::SimdFloat};

				use $crate::bvec::Reduce;
				let max = ::std::simd::Simd::splat(max_abs_diff);
				($((self.$c.simd() - rhs.$c.simd()).abs().simd_le(max))&+).reduce_all()
			}

			/// The element-wise sum.
			#[inline]
			pub fn add_mat(&self, rhs: &Self) -> Self {
				Self { $($c: self.$c + rhs.$c),+ }
			}

			/// The element-wise difference.
			#[inline]
			pub fn sub_mat(&self, rhs: &Self) -> Self {
				Self { $($c: self.$c - rhs.$c),+ }
			}

			/// Every element multiplied by `rhs`.
			#[inline]
			pub fn mul_scalar(&self, rhs: $T) -> Self {
				Self { $($c: self.$c * rhs),+ }
			}

			/// Every element divided by `rhs`.
			#[inline]
			pub fn div_scalar(&self, rhs: $T) -> Self {
				Self { $($c: self.$c / rhs),+ }
			}
		}

		impl Default for $Mat {
			#[inline(always)]
			fn default() -> Self {
				Self::IDENTITY
			}
		}

		impl PartialEq for $Mat {
			#[inline]
			fn eq(&self, rhs: &Self) -> bool {
				use ::std::simd::cmp::SimdPartialEq;

				use $crate::bvec::Reduce;
				($(self.$c.simd().simd_eq(rhs.$c.simd()))&+).reduce_all()
			}
		}

		impl ::std::fmt::Debug for $Mat {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.debug_struct(stringify!($Mat))$(.field(stringify!($c), &self.$c))+.finish()
			}
		}

		impl ::std::fmt::Display for $Mat {
			fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
				f.write_str("[")?;
				$(
					if $i > 0 {
						f.write_str(", ")?;
					}
					match f.precision() {
						Some(p) => write!(f, "{:.p$}", self.$c)?,
						None => write!(f, "{}", self.$c)?,
					}
				)+
				f.write_str("]")
			}
		}

		impl ::std::ops::Add for $Mat {
			type Output = Self;

			#[inline(always)]
			fn add(self, rhs: Self) -> Self {
				self.add_mat(&rhs)
			}
		}

		impl ::std::ops::Sub for $Mat {
			type Output = Self;

			#[inline(always)]
			fn sub(self, rhs: Self) -> Self {
				self.sub_mat(&rhs)
			}
		}

		impl ::std::ops::Neg for $Mat {
			type Output = Self;

			#[inline(always)]
			fn neg(self) -> Self {
				Self { $($c: -self.$c),+ }
			}
		}

		impl ::std::ops::Mul<$T> for $Mat {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $T) -> Self {
				self.mul_scalar(rhs)
			}
		}

		impl ::std::ops::Mul<$Mat> for $T {
			type Output = $Mat;

			#[inline(always)]
			fn mul(self, rhs: $Mat) -> $Mat {
				rhs.mul_scalar(self)
			}
		}

		impl ::std::ops::Div<$T> for $Mat {
			type Output = Self;

			#[inline(always)]
			fn div(self, rhs: $T) -> Self {
				self.div_scalar(rhs)
			}
		}

		impl ::std::ops::Mul for $Mat {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: Self) -> Self {
				Self { $($c: self * rhs.$c),+ }
			}
		}

		impl ::std::ops::Mul<&$Mat> for $Mat {
			type Output = $Mat;

			#[inline(always)]
			fn mul(self, rhs: &$Mat) -> $Mat {
				self * *rhs
			}
		}

		impl ::std::ops::Mul<$Mat> for &$Mat {
			type Output = $Mat;

			#[inline(always)]
			fn mul(self, rhs: $Mat) -> $Mat {
				*self * rhs
			}
		}

		impl ::std::ops::Mul<&$Mat> for &$Mat {
			type Output = $Mat;

			#[inline(always)]
			fn mul(self, rhs: &$Mat) -> $Mat {
				*self * *rhs
			}
		}

		impl ::std::ops::Mul<$Col> for &$Mat {
			type Output = $Col;

			#[inline(always)]
			fn mul(self, rhs: $Col) -> $Col {
				*self * rhs
			}
		}

		impl ::std::ops::AddAssign for $Mat {
			#[inline(always)]
			fn add_assign(&mut self, rhs: Self) {
				*self = *self + rhs;
			}
		}

		impl ::std::ops::SubAssign for $Mat {
			#[inline(always)]
			fn sub_assign(&mut self, rhs: Self) {
				*self = *self - rhs;
			}
		}

		impl ::std::ops::MulAssign for $Mat {
			#[inline(always)]
			fn mul_assign(&mut self, rhs: Self) {
				*self = *self * rhs;
			}
		}

		impl ::std::ops::MulAssign<$T> for $Mat {
			#[inline(always)]
			fn mul_assign(&mut self, rhs: $T) {
				*self = *self * rhs;
			}
		}

		impl ::std::ops::DivAssign<$T> for $Mat {
			#[inline(always)]
			fn div_assign(&mut self, rhs: $T) {
				*self = *self / rhs;
			}
		}

		impl ::std::iter::Product for $Mat {
			fn product<I: Iterator<Item = Self>>(iter: I) -> Self {
				iter.fold(Self::IDENTITY, |a, b| a * b)
			}
		}

		impl<'a> ::std::iter::Product<&'a $Mat> for $Mat {
			fn product<I: Iterator<Item = &'a Self>>(iter: I) -> Self {
				iter.fold(Self::IDENTITY, |a, b| a * *b)
			}
		}

		impl ::std::iter::Sum for $Mat {
			fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
				iter.fold(Self::ZERO, |a, b| a + b)
			}
		}
	};
}

pub(crate) use impl_mat;
