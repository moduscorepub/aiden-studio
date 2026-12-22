//! Floating-point sRGB with alpha: straight [`Rgba`] and premultiplied
//! [`PremulRgba`], the colors styles resolve to and the renderer draws with.

use bytemuck::{Pod, Zeroable};

use crate::{PremulRgba8, Rgb8, Rgba8, Srgb};

/// A straight-alpha sRGB color `[r, g, b, a]`, components in `0..=1`
/// (unclamped until [`Rgba::clamp`]).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Rgba(pub [f32; 4]);

/// A premultiplied-alpha sRGB color `[r·a, g·a, b·a, a]`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct PremulRgba(pub [f32; 4]);

impl Rgba {
	/// Opaque black.
	pub const BLACK: Self = Self([0.0, 0.0, 0.0, 1.0]);
	/// Transparent black (CSS `transparent`).
	pub const TRANSPARENT: Self = Self([0.0; 4]);
	/// Opaque white.
	pub const WHITE: Self = Self([1.0; 4]);

	/// The color with straight components `r`, `g`, `b`, `a`.
	#[inline]
	pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
		Self([r, g, b, a])
	}

	/// The opaque color of a `0xRRGGBB` literal.
	#[inline]
	pub fn from_u32(rgb: u32) -> Self {
		Rgb8::from_u32(rgb).into()
	}

	/// Red.
	#[inline]
	pub const fn r(self) -> f32 {
		self.0[0]
	}

	/// Green.
	#[inline]
	pub const fn g(self) -> f32 {
		self.0[1]
	}

	/// Blue.
	#[inline]
	pub const fn b(self) -> f32 {
		self.0[2]
	}

	/// Alpha.
	#[inline]
	pub const fn a(self) -> f32 {
		self.0[3]
	}

	/// The same color with alpha `a`.
	#[inline]
	pub const fn with_alpha(self, a: f32) -> Self {
		let [r, g, b, _] = self.0;
		Self([r, g, b, a])
	}

	/// The same color with its alpha multiplied by `k` (fading).
	#[inline]
	pub const fn fade(self, k: f32) -> Self {
		self.with_alpha(self.0[3] * k)
	}

	/// Every component clamped to `0..=1`.
	#[inline]
	pub const fn clamp(self) -> Self {
		let [r, g, b, a] = self.0;
		Self([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0), a.clamp(0.0, 1.0)])
	}

	/// The color channels as an [`Srgb`] triple (alpha dropped).
	#[inline]
	pub fn srgb(self) -> Srgb {
		let [r, g, b, _] = self.0;
		Srgb([r, g, b].map(f64::from))
	}

	/// The color of an [`Srgb`] triple with alpha `a`.
	#[inline]
	#[expect(clippy::cast_possible_truncation, reason = "f32 is the storage precision")]
	pub const fn from_srgb(Srgb([r, g, b]): Srgb, a: f32) -> Self {
		Self([r as f32, g as f32, b as f32, a])
	}

	/// Premultiplies the color channels by alpha (unclamped).
	#[inline]
	pub const fn premultiply(self) -> PremulRgba {
		let [r, g, b, a] = self.0;
		PremulRgba([r * a, g * a, b * a, a])
	}

	/// The color in 8 bits per channel, clamped and rounded.
	#[inline]
	pub fn to_rgba8(self) -> Rgba8 {
		Rgba8(self.clamp().0.map(|c| (c * 255.0).round() as u8))
	}
}

impl From<Rgba8> for Rgba {
	#[inline]
	fn from(Rgba8(c): Rgba8) -> Self {
		Self(c.map(|c| f32::from(c) / 255.0))
	}
}

impl From<Rgb8> for Rgba {
	#[inline]
	fn from(rgb: Rgb8) -> Self {
		rgb.opaque().into()
	}
}

impl From<PremulRgba8> for PremulRgba {
	#[inline]
	fn from(PremulRgba8(c): PremulRgba8) -> Self {
		Self(c.map(|c| f32::from(c) / 255.0))
	}
}

impl PremulRgba {
	/// The color in 8 bits per channel, clamped and rounded (8-bit
	/// premultiplied storage, as filter pipelines keep intermediate results).
	#[inline]
	pub fn to_premul_rgba8(self) -> PremulRgba8 {
		let [r, g, b, a] = self.0.map(|c| c.clamp(0.0, 1.0));
		PremulRgba8([r, g, b, a].map(|c| (c * 255.0).round() as u8))
	}

	/// Divides the color channels by alpha; zero alpha yields
	/// [`Rgba::TRANSPARENT`] and alpha is capped at 1.
	#[inline]
	pub fn unpremultiply(self) -> Rgba {
		let [r, g, b, a] = self.0;
		if a <= 0.0 {
			return Rgba::TRANSPARENT;
		}
		Rgba([r / a, g / a, b / a, a.min(1.0)])
	}

	/// Componentwise `self + (other - self) × t`.
	#[inline]
	pub fn lerp(self, other: Self, t: f32) -> Self {
		let (a, b) = (self.0, other.0);
		Self([0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t))
	}
}
