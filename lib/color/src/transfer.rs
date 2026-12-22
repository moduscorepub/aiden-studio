//! The sRGB transfer curve (IEC 61966-2-1), extended to all reals by odd
//! symmetry as CSS Color 4 does for out-of-gamut components.

/// The float types the transfer functions run in: `f32` and `f64`.
pub trait Float: sealed::Curve {}

mod sealed {
	/// The curve itself, per float type; sealed so only `f32` and `f64`
	/// implement [`super::Float`].
	pub trait Curve: Copy {
		/// Gamma-encoded → linear light.
		fn decode(self) -> Self;
		/// Linear light → gamma-encoded.
		fn encode(self) -> Self;
	}
}

/// Implements the curve for each float type, so `f32` callers keep `f32`
/// precision instead of widening.
macro_rules! curve {
	($($float:ty),*) => {$(
		impl sealed::Curve for $float {
			#[inline]
			fn decode(self) -> Self {
				let abs = self.abs();
				if abs <= 0.040_45 {
					self / 12.92
				} else {
					((abs + 0.055) / 1.055).powf(2.4).copysign(self)
				}
			}

			#[inline]
			fn encode(self) -> Self {
				let abs = self.abs();
				if abs <= 0.003_130_8 {
					self * 12.92
				} else {
					(1.055 * abs.powf(1.0 / 2.4) - 0.055).copysign(self)
				}
			}
		}

		impl Float for $float {}
	)*};
}

curve!(f32, f64);

/// Gamma-encoded sRGB channel → linear light (`0..=1` maps onto `0..=1`;
/// negative values mirror the curve).
#[inline]
pub fn srgb_to_linear<F: Float>(channel: F) -> F {
	channel.decode()
}

/// Linear-light channel → gamma-encoded sRGB, the inverse of
/// [`srgb_to_linear`].
#[inline]
pub fn linear_to_srgb<F: Float>(channel: F) -> F {
	channel.encode()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn curve_round_trips_and_mirrors_negatives() {
		for i in -300..=300 {
			let c = f64::from(i) / 200.0;
			assert!((linear_to_srgb(srgb_to_linear(c)) - c).abs() < 1e-12, "{c}");
			assert_eq!(srgb_to_linear(-c), -srgb_to_linear(c));
		}
		// Both pieces: the linear toe and the power segment.
		assert_eq!(srgb_to_linear(0.04f32), 0.04 / 12.92);
		assert!((srgb_to_linear(0.5f64) - 0.214_041_140_482_232_5).abs() < 1e-15);
		assert_eq!((srgb_to_linear(0.0f32), srgb_to_linear(1.0f32)), (0.0, 1.0));
	}
}
