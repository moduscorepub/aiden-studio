//! Lane rounding for every vector type: `floor`, `ceil`, `trunc` and `round`
//! (half away from zero), each the IEEE result to the bit, signed zeros
//! included.
//!
//! Where the target has the instruction, [`StdFloat`] emits it: aarch64's
//! `frint*`, SSE4.1's `roundps`, wasm's `f32x4.floor`. Where it has none,
//! LLVM calls libm once per lane; those lanes compute in registers instead,
//! as upstream tiny-skia does in its `wide` vector fallback:
//!
//! - x86 below SSE4.1 (the baseline Aiden's Windows and Linux builds target)
//!   rounds nothing. `(|x| + 2^p) - 2^p`, `p` the stored mantissa bits, rounds
//!   `|x|` to the nearest integer (ties to even) in the add, exactly for every
//!   `|x| < 2^p`; larger magnitudes, infinities and NaN are their own rounding
//!   and pass through. Each rounding then steps that integer by one where it
//!   went the wrong way.
//! - wasm32 rounds ties only to even (`f32x4.nearest`): `round` steps a tie
//!   that went down up by one.

use std::simd::{Simd, StdFloat};

/// x86 below SSE4.1 has no rounding instruction.
const COMPUTED: bool =
	cfg!(all(any(target_arch = "x86", target_arch = "x86_64"), not(target_feature = "sse4.1")));

/// Rounding on `Simd` lanes, by instruction where the target has one.
pub trait Rounding {
	/// Each lane rounded toward negative infinity.
	fn floor(self) -> Self;
	/// Each lane rounded toward positive infinity.
	fn ceil(self) -> Self;
	/// Each lane rounded toward zero.
	fn trunc(self) -> Self;
	/// Each lane rounded to the nearest integer, ties away from zero.
	fn round(self) -> Self;
}

/// Implements [`Rounding`] on `Simd<$T, N>` (`$I`: its mask's integer), and
/// the computed roundings in module `$lanes`.
macro_rules! rounding {
	($T:ident, $I:ident, $lanes:ident) => {
		impl<const N: usize> Rounding for Simd<$T, N> {
			#[inline(always)]
			fn floor(self) -> Self {
				if COMPUTED {
					$lanes::floor(self)
				} else {
					StdFloat::floor(self)
				}
			}

			#[inline(always)]
			fn ceil(self) -> Self {
				if COMPUTED {
					$lanes::ceil(self)
				} else {
					StdFloat::ceil(self)
				}
			}

			#[inline(always)]
			fn trunc(self) -> Self {
				if COMPUTED {
					$lanes::trunc(self)
				} else {
					StdFloat::trunc(self)
				}
			}

			#[inline(always)]
			fn round(self) -> Self {
				if COMPUTED {
					$lanes::round(self)
				} else if cfg!(target_arch = "wasm32") {
					$lanes::round_from_even(self)
				} else {
					StdFloat::round(self)
				}
			}
		}

		/// The roundings computed from adds and compares.
		mod $lanes {
			use std::simd::{Mask, Select, Simd, StdFloat, cmp::SimdPartialOrd, num::SimdFloat};

			/// From this magnitude up every value is an integer: the mantissa
			/// has no bits left for a fraction.
			const LIMIT: $T = (1u64 << ($T::MANTISSA_DIGITS - 1)) as $T;

			/// `1.0` in the lanes of `m`, `0.0` in the others.
			#[inline(always)]
			fn one_where<const N: usize>(m: Mask<$I, N>) -> Simd<$T, N> {
				m.select(Simd::splat(1.0), Simd::splat(0.0))
			}

			/// `|x|`; `|x|` rounded to the nearest integer, ties to even, in the
			/// lanes below `LIMIT`; and the mask of those lanes.
			#[inline(always)]
			fn nearest<const N: usize>(x: Simd<$T, N>) -> (Simd<$T, N>, Simd<$T, N>, Mask<$I, N>) {
				let (a, limit) = (x.abs(), Simd::splat(LIMIT));
				(a, (a + limit) - limit, a.simd_lt(limit))
			}

			/// `n`, `a` rounded to the nearest integer with ties to even,
			/// stepped up where a tie went down.
			#[inline(always)]
			fn ties_away<const N: usize>(a: Simd<$T, N>, n: Simd<$T, N>) -> Simd<$T, N> {
				n + one_where((a - n).simd_ge(Simd::splat(0.5)))
			}

			#[inline(always)]
			pub(super) fn floor<const N: usize>(x: Simd<$T, N>) -> Simd<$T, N> {
				let (_, n, small) = nearest(x);
				let n = n.copysign(x);
				small.select(n - one_where(n.simd_gt(x)), x)
			}

			#[inline(always)]
			pub(super) fn ceil<const N: usize>(x: Simd<$T, N>) -> Simd<$T, N> {
				let (_, n, small) = nearest(x);
				let n = n.copysign(x);
				// `-1.0 + 1.0` is `+0.0`, but `ceil(-0.5)` is `-0.0`.
				small.select((n + one_where(n.simd_lt(x))).copysign(x), x)
			}

			#[inline(always)]
			pub(super) fn trunc<const N: usize>(x: Simd<$T, N>) -> Simd<$T, N> {
				let (a, n, small) = nearest(x);
				small.select((n - one_where(n.simd_gt(a))).copysign(x), x)
			}

			#[inline(always)]
			pub(super) fn round<const N: usize>(x: Simd<$T, N>) -> Simd<$T, N> {
				let (a, n, small) = nearest(x);
				small.select(ties_away(a, n).copysign(x), x)
			}

			/// `round` from the target's ties-to-even rounding, exact in every
			/// lane (larger magnitudes, infinities and NaN round to themselves).
			#[inline(always)]
			pub(super) fn round_from_even<const N: usize>(x: Simd<$T, N>) -> Simd<$T, N> {
				let a = x.abs();
				ties_away(a, a.round_ties_even()).copysign(x)
			}
		}
	};
}

rounding!(f32, i32, lanes32);
rounding!(f64, i64, lanes64);

#[cfg(test)]
mod tests {
	//! Every rounding against `f32`'s and `f64`'s own, bit for bit: the
	//! computed lanes on every target, and the ones the target picked.

	use std::simd::Simd;

	use super::{Rounding, lanes32, lanes64};

	/// A rounding's name, its scalar and its lanes.
	type Op<T> = (&'static str, fn(T) -> T, fn(Simd<T, 4>) -> Simd<T, 4>);

	/// Checks each rounding of `values` against its scalar, four lanes at a
	/// time.
	fn check<T: Copy + std::fmt::LowerExp + Into<f64> + std::simd::SimdElement>(
		values: &[T],
		ops: &[Op<T>],
	) {
		for chunk in values.as_chunks::<4>().0 {
			for &(name, scalar, lanes) in ops {
				let got = lanes(Simd::from_array(*chunk)).to_array();
				for (&v, g) in chunk.iter().zip(got) {
					let (g, w) = (g.into(), scalar(v).into());
					assert!(
						g.to_bits() == w.to_bits() || (g.is_nan() && w.is_nan()),
						"{name}({v:e}): {g:e}, expected {w:e}"
					);
				}
			}
		}
	}

	/// Signed zeros, ties, both sides of every integer and of `2^p`, the
	/// extremes, infinities and NaN, then a sweep of the bit patterns.
	macro_rules! values {
		($T:ident, $Bits:ident, $limit:expr, $step:expr) => {{
			let edges = [
				0.0,
				0.3,
				0.5,
				0.7,
				1.0,
				1.5,
				2.5,
				1e-30,
				$T::MIN_POSITIVE,
				$T::EPSILON,
				$limit - 0.5,
				$limit,
				$limit + 1.0,
				$limit * 2.0,
				3e9,
				$T::MAX,
				$T::INFINITY,
				$T::NAN,
			];
			let ladder = (-64..=64).map(|i| i as $T * 0.125);
			edges
				.into_iter()
				.chain(ladder)
				.flat_map(|v| [v, v.next_up(), v.next_down()])
				.flat_map(|v| [v, -v])
				.chain((0..=$Bits::MAX).step_by($step).map($T::from_bits))
				.collect::<Vec<$T>>()
		}};
	}

	#[test]
	fn f32_lanes_round_like_f32() {
		let values = values!(f32, u32, 8_388_608.0, 65_521);
		check(&values, &[
			("computed floor", f32::floor, lanes32::floor::<4>),
			("computed ceil", f32::ceil, lanes32::ceil::<4>),
			("computed trunc", f32::trunc, lanes32::trunc::<4>),
			("computed round", f32::round, lanes32::round::<4>),
			("from even round", f32::round, lanes32::round_from_even::<4>),
			("floor", f32::floor, Rounding::floor),
			("ceil", f32::ceil, Rounding::ceil),
			("trunc", f32::trunc, Rounding::trunc),
			("round", f32::round, Rounding::round),
		]);
	}

	#[test]
	fn f64_lanes_round_like_f64() {
		let values = values!(f64, u64, 4_503_599_627_370_496.0, (1 << 48) + 3);
		check(&values, &[
			("computed floor", f64::floor, lanes64::floor::<4>),
			("computed ceil", f64::ceil, lanes64::ceil::<4>),
			("computed trunc", f64::trunc, lanes64::trunc::<4>),
			("computed round", f64::round, lanes64::round::<4>),
			("from even round", f64::round, lanes64::round_from_even::<4>),
			("floor", f64::floor, Rounding::floor),
			("ceil", f64::ceil, Rounding::ceil),
			("trunc", f64::trunc, Rounding::trunc),
			("round", f64::round, Rounding::round),
		]);
	}
}
