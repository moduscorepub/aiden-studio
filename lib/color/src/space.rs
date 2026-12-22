//! Typed CSS Color 4 color spaces around the XYZ (D65) hub, in `f64`.
//!
//! Each space is a `#[repr(transparent)]` newtype over its `[f64; 3]`
//! components, so a triple is tagged with its space at no cost and a
//! conversion cannot be applied to the wrong one. [`ColorSpace::to`] converts
//! between any two spaces through XYZ (D65); `From` covers the direct edges
//! (sRGB ↔ linear sRGB, HSL/HWB ↔ sRGB, CIE Lab ↔ XYZ D50, polar ↔
//! rectangular) without the round trip. Out-of-range components stay
//! unclipped: gamut mapping is the caller's policy. Matrices come from the
//! CSS Color 4 sample code; Lab is CIE Lab (D50), reached through Bradford
//! adaptation.

use aiden_math::{DMat3, DVec3};

use crate::transfer::{linear_to_srgb, srgb_to_linear};

/// A color space convertible through the XYZ (D65) hub.
pub trait ColorSpace: Copy {
	/// This color in XYZ (D65).
	fn to_xyz(self) -> XyzD65;

	/// The color at `xyz` in this space.
	fn from_xyz(xyz: XyzD65) -> Self;

	/// This color in space `S`, through XYZ (D65).
	#[inline]
	fn to<S: ColorSpace>(self) -> S {
		S::from_xyz(self.to_xyz())
	}
}

/// Declares the space newtypes.
macro_rules! spaces {
	($($(#[$doc:meta])* $name:ident;)*) => {$(
		$(#[$doc])*
		#[repr(transparent)]
		#[derive(Clone, Copy, Debug, Default, PartialEq)]
		pub struct $name(pub [f64; 3]);
	)*};
}

spaces! {
	/// Gamma-encoded sRGB `[r, g, b]`, `0..=1` in gamut.
	Srgb;
	/// Linear-light sRGB `[r, g, b]`, `0..=1` in gamut.
	LinearSrgb;
	/// Gamma-encoded Display P3 `[r, g, b]` (sRGB's curve and white, wider
	/// primaries), `0..=1` in gamut.
	DisplayP3;
	/// CIE XYZ `[x, y, z]` relative to the D65 white (`Y` of white is 1).
	XyzD65;
	/// CIE XYZ `[x, y, z]` relative to the D50 white.
	XyzD50;
	/// CIE Lab (D50) `[L, a, b]`, `L` in `0..=100`.
	Lab;
	/// CIE LCH (D50) `[L, C, H]`, `L` in `0..=100`, hue in degrees.
	Lch;
	/// Oklab `[L, a, b]`, `L` in `0..=1`.
	Oklab;
	/// Oklch `[L, C, H]`, `L` in `0..=1`, hue in degrees.
	Oklch;
	/// HSL `[h, s, l]` over sRGB: hue in degrees, saturation and lightness in
	/// `0..=1`.
	Hsl;
	/// HWB `[h, w, b]` over sRGB: hue in degrees, whiteness and blackness in
	/// `0..=1`.
	Hwb;
	/// HSV (HSB) `[h, s, v]` over sRGB: hue in degrees, saturation and value
	/// in `0..=1`.
	Hsv;
}

/// A 3×3 matrix from its rows, stored column-major.
const fn mat3(rows: [DVec3; 3]) -> DMat3 {
	DMat3::from_cols(
		DVec3::new(rows[0].x, rows[1].x, rows[2].x),
		DVec3::new(rows[0].y, rows[1].y, rows[2].y),
		DVec3::new(rows[0].z, rows[1].z, rows[2].z),
	)
}

/// Linear sRGB → XYZ (D65).
const LINEAR_SRGB_TO_XYZ: DMat3 = mat3([
	DVec3::new(0.412_390_799_265_959_34, 0.357_584_339_383_878, 0.180_480_788_401_834_3),
	DVec3::new(0.212_639_005_871_510_27, 0.715_168_678_767_756, 0.072_192_315_360_733_71),
	DVec3::new(0.019_330_818_715_591_82, 0.119_194_779_794_625_98, 0.950_532_152_249_660_7),
]);

/// XYZ (D65) → linear sRGB.
const XYZ_TO_LINEAR_SRGB: DMat3 = mat3([
	DVec3::new(3.240_969_941_904_522_6, -1.537_383_177_570_094, -0.498_610_760_293_003_4),
	DVec3::new(-0.969_243_636_280_879_6, 1.875_967_501_507_720_2, 0.041_555_057_407_175_59),
	DVec3::new(0.055_630_079_696_993_66, -0.203_976_958_888_976_52, 1.056_971_514_242_878_6),
]);

/// Linear Display P3 → XYZ (D65).
const LINEAR_P3_TO_XYZ: DMat3 = mat3([
	DVec3::new(0.486_570_948_648_216_26, 0.265_667_693_169_092_94, 0.198_217_285_234_362_5),
	DVec3::new(0.228_974_564_069_748_84, 0.691_738_521_836_506_2, 0.079_286_914_093_745),
	DVec3::new(0.0, 0.045_113_381_858_902_575, 1.043_944_368_900_975_7),
]);

/// XYZ (D65) → linear Display P3.
const XYZ_TO_LINEAR_P3: DMat3 = mat3([
	DVec3::new(2.493_496_911_941_424_5, -0.931_383_617_919_123_6, -0.402_710_784_450_716_84),
	DVec3::new(-0.829_488_969_561_575, 1.762_664_060_318_346_8, 0.023_624_685_841_943_59),
	DVec3::new(0.035_845_830_243_784_335, -0.076_172_389_268_041_71, 0.956_884_524_007_687_3),
]);

/// XYZ (D65) → Oklab LMS.
const XYZ_TO_LMS: DMat3 = mat3([
	DVec3::new(0.819_022_437_996_703, 0.361_906_260_052_890_4, -0.128_873_781_520_987_9),
	DVec3::new(0.032_983_653_932_388_5, 0.929_286_861_586_343_4, 0.036_144_666_350_642_4),
	DVec3::new(0.048_177_189_359_624_2, 0.264_239_531_752_730_8, 0.633_547_828_469_430_9),
]);

/// Oklab LMS → XYZ (D65).
const LMS_TO_XYZ: DMat3 = mat3([
	DVec3::new(1.226_879_875_845_924_3, -0.557_814_994_460_217_1, 0.281_391_045_665_964_7),
	DVec3::new(-0.040_575_745_214_800_8, 1.112_286_803_280_317, -0.071_711_058_065_516_4),
	DVec3::new(-0.076_372_936_674_660_1, -0.421_493_332_402_243_2, 1.586_924_019_836_781_6),
]);

/// Non-linear LMS → Oklab.
const LMS_TO_OKLAB: DMat3 = mat3([
	DVec3::new(0.210_454_268_309_314, 0.793_617_774_702_305_4, -0.004_072_043_011_619_3),
	DVec3::new(1.977_998_532_431_168_4, -2.428_592_242_048_58, 0.450_593_709_617_411),
	DVec3::new(0.025_904_042_465_547_8, 0.782_771_712_457_529_6, -0.808_675_754_923_077_4),
]);

/// Oklab → non-linear LMS.
const OKLAB_TO_LMS: DMat3 = mat3([
	DVec3::new(1.0, 0.396_337_777_376_174_9, 0.215_803_757_309_913_6),
	DVec3::new(1.0, -0.105_561_345_815_658_6, -0.063_854_172_825_813_3),
	DVec3::new(1.0, -0.089_484_177_529_811_9, -1.291_485_548_019_409_2),
]);

/// Bradford chromatic adaptation D65 → D50.
const D65_TO_D50: DMat3 = mat3([
	DVec3::new(1.047_929_792_544_996_9, 0.022_946_870_601_609_652, -0.050_192_266_289_205_24),
	DVec3::new(0.029_627_808_770_055_99, 0.990_434_426_753_879_9, -0.017_073_799_063_418_826),
	DVec3::new(-0.009_243_040_646_204_504, 0.015_055_191_490_298_152, 0.751_874_281_428_137_1),
]);

/// Bradford chromatic adaptation D50 → D65.
const D50_TO_D65: DMat3 = mat3([
	DVec3::new(0.955_473_421_488_075, -0.023_098_454_948_764_71, 0.063_259_243_200_570_72),
	DVec3::new(-0.028_369_709_333_863_7, 1.009_995_398_081_304_1, 0.021_041_441_191_917_323),
	DVec3::new(0.012_314_014_864_481_998, -0.020_507_649_298_898_964, 1.330_365_926_242_124),
]);

/// D50 reference white.
const D50_WHITE: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];

/// CIE Lab `κ`.
const LAB_KAPPA: f64 = 24389.0 / 27.0;
/// CIE Lab `ε`.
const LAB_EPSILON: f64 = 216.0 / 24389.0;

/// Polar `[L, C, H]` (hue in degrees) → rectangular `[L, a, b]`.
fn polar_to_rect([l, c, h]: [f64; 3]) -> [f64; 3] {
	let (sin, cos) = h.to_radians().sin_cos();
	[l, c * cos, c * sin]
}

/// Rectangular `[L, a, b]` → polar `[L, C, H]`, hue in `0..360` degrees.
fn rect_to_polar([l, a, b]: [f64; 3]) -> [f64; 3] {
	[l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

impl ColorSpace for XyzD65 {
	#[inline]
	fn to_xyz(self) -> XyzD65 {
		self
	}

	#[inline]
	fn from_xyz(xyz: XyzD65) -> Self {
		xyz
	}
}

impl ColorSpace for XyzD50 {
	fn to_xyz(self) -> XyzD65 {
		XyzD65((D50_TO_D65 * DVec3::from(self.0)).to_array())
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Self((D65_TO_D50 * DVec3::from(xyz.0)).to_array())
	}
}

impl ColorSpace for LinearSrgb {
	fn to_xyz(self) -> XyzD65 {
		XyzD65((LINEAR_SRGB_TO_XYZ * DVec3::from(self.0)).to_array())
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Self((XYZ_TO_LINEAR_SRGB * DVec3::from(xyz.0)).to_array())
	}
}

impl From<Srgb> for LinearSrgb {
	/// Decodes with the sRGB curve (odd-extended past `0..=1`).
	fn from(srgb: Srgb) -> Self {
		Self(srgb.0.map(srgb_to_linear))
	}
}

impl From<LinearSrgb> for Srgb {
	/// Encodes with the sRGB curve (odd-extended past `0..=1`).
	fn from(linear: LinearSrgb) -> Self {
		Self(linear.0.map(linear_to_srgb))
	}
}

impl ColorSpace for Srgb {
	fn to_xyz(self) -> XyzD65 {
		LinearSrgb::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		LinearSrgb::from_xyz(xyz).into()
	}
}

impl ColorSpace for DisplayP3 {
	fn to_xyz(self) -> XyzD65 {
		XyzD65((LINEAR_P3_TO_XYZ * DVec3::from(self.0.map(srgb_to_linear))).to_array())
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Self(
			(XYZ_TO_LINEAR_P3 * DVec3::from(xyz.0))
				.to_array()
				.map(linear_to_srgb),
		)
	}
}

impl From<Hsl> for Srgb {
	fn from(Hsl([h, s, l]): Hsl) -> Self {
		let h = h.rem_euclid(360.0) / 30.0;
		let chroma = s * l.min(1.0 - l);
		let f = |n: f64| {
			let k = (n + h) % 12.0;
			chroma.mul_add(-(k - 3.0).min(9.0 - k).clamp(-1.0, 1.0), l)
		};
		Self([f(0.0), f(8.0), f(4.0)])
	}
}

impl From<Srgb> for Hsl {
	/// Achromatic colors get hue `0`.
	fn from(Srgb([r, g, b]): Srgb) -> Self {
		let max = r.max(g).max(b);
		let min = r.min(g).min(b);
		let l = f64::midpoint(min, max);
		let d = max - min;
		let (mut h, mut s) = (0.0, 0.0);
		if d != 0.0 {
			s = if l == 0.0 || l == 1.0 {
				0.0
			} else {
				(max - l) / l.min(1.0 - l)
			};
			h = if max == r {
				(g - b) / d + if g < b { 6.0 } else { 0.0 }
			} else if max == g {
				(b - r) / d + 2.0
			} else {
				(r - g) / d + 4.0
			} * 60.0;
		}
		if s < 0.0 {
			h += 180.0;
			s = -s;
		}
		Self([h.rem_euclid(360.0), s, l])
	}
}

impl ColorSpace for Hsl {
	fn to_xyz(self) -> XyzD65 {
		Srgb::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Srgb::from_xyz(xyz).into()
	}
}

impl From<Hwb> for Srgb {
	/// Whiteness and blackness summing past 1 normalize to a gray.
	fn from(Hwb([h, w, b]): Hwb) -> Self {
		if w + b >= 1.0 {
			return Self([w / (w + b); 3]);
		}
		Self(
			Self::from(Hsl([h, 1.0, 0.5]))
				.0
				.map(|c| c.mul_add(1.0 - w - b, w)),
		)
	}
}

impl From<Srgb> for Hwb {
	fn from(srgb: Srgb) -> Self {
		let Hsl([h, ..]) = srgb.into();
		let [r, g, b] = srgb.0;
		Self([h, r.min(g).min(b), 1.0 - r.max(g).max(b)])
	}
}

impl ColorSpace for Hwb {
	fn to_xyz(self) -> XyzD65 {
		Srgb::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Srgb::from_xyz(xyz).into()
	}
}

impl From<Hsv> for Srgb {
	fn from(Hsv([h, s, v]): Hsv) -> Self {
		// HWB with whiteness v·(1 − s) and blackness 1 − v.
		Self::from(Hwb([h, v * (1.0 - s), 1.0 - v]))
	}
}

impl From<Srgb> for Hsv {
	/// Achromatic colors get hue `0`.
	fn from(srgb: Srgb) -> Self {
		let Hwb([h, w, b]) = srgb.into();
		let v = 1.0 - b;
		Self([h, if v > 0.0 { 1.0 - w / v } else { 0.0 }, v])
	}
}

impl ColorSpace for Hsv {
	fn to_xyz(self) -> XyzD65 {
		Srgb::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Srgb::from_xyz(xyz).into()
	}
}

impl From<Lab> for XyzD50 {
	fn from(Lab([l, a, b]): Lab) -> Self {
		let f1 = (l + 16.0) / 116.0;
		let f0 = a / 500.0 + f1;
		let f2 = f1 - b / 200.0;
		let cube_or_linear = |f: f64| {
			if f.powi(3) > LAB_EPSILON {
				f.powi(3)
			} else {
				116.0_f64.mul_add(f, -16.0) / LAB_KAPPA
			}
		};
		let y = if l > LAB_KAPPA * LAB_EPSILON {
			f1.powi(3)
		} else {
			l / LAB_KAPPA
		};
		let xyz = [cube_or_linear(f0), y, cube_or_linear(f2)];
		Self([0, 1, 2].map(|i| xyz[i] * D50_WHITE[i]))
	}
}

impl From<XyzD50> for Lab {
	fn from(XyzD50(xyz): XyzD50) -> Self {
		let f = [0, 1, 2].map(|i| {
			let v = xyz[i] / D50_WHITE[i];
			if v > LAB_EPSILON {
				v.cbrt()
			} else {
				LAB_KAPPA.mul_add(v, 16.0) / 116.0
			}
		});
		Self([116.0_f64.mul_add(f[1], -16.0), 500.0 * (f[0] - f[1]), 200.0 * (f[1] - f[2])])
	}
}

impl ColorSpace for Lab {
	fn to_xyz(self) -> XyzD65 {
		XyzD50::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		XyzD50::from_xyz(xyz).into()
	}
}

impl From<Lch> for Lab {
	fn from(lch: Lch) -> Self {
		Self(polar_to_rect(lch.0))
	}
}

impl From<Lab> for Lch {
	fn from(lab: Lab) -> Self {
		Self(rect_to_polar(lab.0))
	}
}

impl ColorSpace for Lch {
	fn to_xyz(self) -> XyzD65 {
		Lab::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Lab::from_xyz(xyz).into()
	}
}

impl ColorSpace for Oklab {
	fn to_xyz(self) -> XyzD65 {
		let lms = (OKLAB_TO_LMS * DVec3::from(self.0))
			.to_array()
			.map(|c| c.powi(3));
		XyzD65((LMS_TO_XYZ * DVec3::from(lms)).to_array())
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		let lms = (XYZ_TO_LMS * DVec3::from(xyz.0)).to_array().map(f64::cbrt);
		Self((LMS_TO_OKLAB * DVec3::from(lms)).to_array())
	}
}

impl From<Oklch> for Oklab {
	fn from(lch: Oklch) -> Self {
		Self(polar_to_rect(lch.0))
	}
}

impl From<Oklab> for Oklch {
	fn from(lab: Oklab) -> Self {
		Self(rect_to_polar(lab.0))
	}
}

impl ColorSpace for Oklch {
	fn to_xyz(self) -> XyzD65 {
		Oklab::from(self).to_xyz()
	}

	fn from_xyz(xyz: XyzD65) -> Self {
		Oklab::from_xyz(xyz).into()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn close(a: [f64; 3], b: [f64; 3], eps: f64) -> bool {
		a.iter().zip(b).all(|(x, y)| (x - y).abs() < eps)
	}

	/// `color` survives a round trip through every space.
	fn round_trips<S: ColorSpace>(color: S, components: fn(S) -> [f64; 3], eps: f64) {
		let xyz = color.to_xyz();
		for back in [
			xyz.to::<Srgb>().to_xyz(),
			xyz.to::<LinearSrgb>().to_xyz(),
			xyz.to::<DisplayP3>().to_xyz(),
			xyz.to::<XyzD50>().to_xyz(),
			xyz.to::<Lab>().to_xyz(),
			xyz.to::<Lch>().to_xyz(),
			xyz.to::<Oklab>().to_xyz(),
			xyz.to::<Oklch>().to_xyz(),
			xyz.to::<Hsl>().to_xyz(),
			xyz.to::<Hwb>().to_xyz(),
			xyz.to::<Hsv>().to_xyz(),
		] {
			assert!(close(components(S::from_xyz(back)), components(color), eps));
		}
	}

	#[test]
	fn every_space_round_trips_through_the_hub() {
		round_trips(Srgb([0.8, 0.2, 0.05]), |c| c.0, 1e-9);
		round_trips(Oklch([0.5, 0.1, 270.0]), |c| c.0, 1e-9);
		round_trips(Hsl([200.0, 0.5, 0.25]), |c| c.0, 1e-9);
		round_trips(Hwb([40.0, 0.2, 0.3]), |c| c.0, 1e-9);
		round_trips(Hsv([300.0, 0.6, 0.7]), |c| c.0, 1e-9);
		round_trips(Lab([50.0, 20.0, -30.0]), |c| c.0, 1e-7);
	}

	#[test]
	fn display_p3_red_lies_outside_srgb() {
		let red = DisplayP3([1.0, 0.0, 0.0]).to::<Srgb>();
		assert!(close(red.0, [1.093_066_362, -0.226_741_974, -0.150_134_581], 1e-6), "{red:?}");
		assert!(close(DisplayP3([1.0; 3]).to::<Srgb>().0, [1.0; 3], 1e-9));
	}

	#[test]
	fn white_is_neutral_everywhere() {
		let white = LinearSrgb([1.0; 3]);
		assert!(close(white.to::<Oklab>().0, [1.0, 0.0, 0.0], 1e-6));
		assert!(close(white.to::<Lab>().0, [100.0, 0.0, 0.0], 1e-4));
		// Whiteness and blackness overflowing 1 normalize to gray.
		assert_eq!(Srgb::from(Hwb([0.0, 0.6, 0.6])), Srgb([0.5; 3]));
	}
}
