//! Scalar helpers the vector types share.

/// `acos` as glam computed it: `DirectXMath`'s 7-degree minimax polynomial in
/// `f32` (within about 1e-7 of `f32::acos`, and the same bits glam gave),
/// the clamped libm `acos` in `f64`.
pub trait AcosApprox {
	/// The arc cosine of `self` clamped to `-1.0..=1.0`.
	fn acos_approx(self) -> Self;
}

impl AcosApprox for f32 {
	#[inline]
	fn acos_approx(self) -> Self {
		let x = self.abs();
		let root = (1.0 - x).max(0.0).sqrt();
		#[expect(clippy::approx_constant, reason = "the polynomial's own coefficient, not π/2")]
		let result =
			((((((-0.001_262_491_1 * x + 0.006_670_09) * x - 0.017_088_126) * x + 0.030_891_88) * x
				- 0.050_174_303)
				* x
				+ 0.088_978_99)
				* x
				- 0.214_598_8)
				* x
				+ 1.570_796_3;
		let result = result * root;
		if self >= 0.0 {
			result
		} else {
			std::f32::consts::PI - result
		}
	}
}

impl AcosApprox for f64 {
	#[inline(always)]
	fn acos_approx(self) -> Self {
		self.clamp(-1.0, 1.0).acos()
	}
}
