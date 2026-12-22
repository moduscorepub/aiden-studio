//! CSS colors: named colors, the `color-mix()` color spaces and
//! interpolation.
//!
//! Implements the parts of CSS Color 4 (named colors, predefined spaces,
//! Oklab/Oklch, CIE Lab/LCH, missing and powerless components, premultiplied
//! interpolation, hue interpolation) and CSS Color 5 §2 (`color-mix()`) that
//! `aiden-css`'s value parser needs. Colors keep their space and `none`
//! components as an [`AbsColor`] until they are resolved to a display
//! [`Rgba`], which gamut maps to sRGB by clipping each channel like Chrome
//! does. The space math is the crate's typed spaces ([`ColorSpace`]).
//!
//! # Example
//! ```
//! use aiden_color::{Rgb8, css};
//!
//! assert_eq!(css::named("rebeccapurple"), Some(Rgb8::from_u32(0x663399)));
//! ```

use crate::{
	ColorSpace, Hsl, Hwb, Lab, Lch, LinearSrgb, Oklab, Oklch, Rgb8, Rgba, Srgb, XyzD50, XyzD65,
};

/// The CSS named color `name` (ASCII case-insensitive); `transparent` and
/// `currentcolor` are not named colors.
pub fn named(name: &str) -> Option<Rgb8> {
	cssparser::color::parse_named_color(&name.to_ascii_lowercase())
		.ok()
		.map(|(r, g, b)| Rgb8::new(r, g, b))
}

/// Parses a standalone `rgb()` / `rgba()` string.
///
/// ASCII case-insensitive; comma, space or `/` separated channels as numbers in
/// `0..=255` or percentages, then an optional alpha as a number or percentage,
/// all clamped. For short color strings outside a stylesheet (computed styles,
/// `\color{rgb(…)}`); stylesheets go through `aiden-css`'s value parser.
pub fn parse_rgb(text: &str) -> Option<Rgba> {
	let text = text.trim();
	let args = ["rgba(", "rgb("].iter().find_map(|prefix| {
		text
			.get(..prefix.len())
			.filter(|head| head.eq_ignore_ascii_case(prefix))
			.map(|_| &text[prefix.len()..])
	})?;
	let parts: Vec<&str> = args
		.strip_suffix(')')?
		.split([',', ' ', '/'])
		.filter(|part| !part.is_empty())
		.collect();
	let value = |part: &str, scale: f32| {
		let value = match part.strip_suffix('%') {
			Some(percent) => percent.parse::<f32>().ok()? / 100.0,
			None => part.parse::<f32>().ok()? / scale,
		};
		value.is_finite().then_some(value)
	};
	let alpha = match parts.as_slice() {
		[_, _, _] => 1.0,
		[_, _, _, alpha] => value(alpha, 1.0)?,
		_ => return None,
	};
	let [r, g, b] = [0, 1, 2].map(|i| value(parts[i], 255.0));
	Some(Rgba::new(r?, g?, b?, alpha).clamp())
}

/// A color space usable by the color functions and `color-mix()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
	/// `srgb`: gamma-encoded sRGB, components in `0..=1`.
	Srgb,
	/// `srgb-linear`: linear-light sRGB, components in `0..=1`.
	SrgbLinear,
	/// `hsl`: hue in degrees, saturation and lightness in `0..=1`.
	Hsl,
	/// `hwb`: hue in degrees, whiteness and blackness in `0..=1`.
	Hwb,
	/// `lab`: CIE Lab (D50), `L` in `0..=100`.
	Lab,
	/// `lch`: CIE LCH (D50), `L` in `0..=100`, hue in degrees.
	Lch,
	/// `oklab`: `L` in `0..=1`.
	Oklab,
	/// `oklch`: `L` in `0..=1`, hue in degrees.
	Oklch,
	/// `xyz-d50`.
	XyzD50,
	/// `xyz` / `xyz-d65`.
	XyzD65,
}

/// Analogous-component categories (CSS Color 4 §12.2), used to carry missing
/// components across a conversion.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
	/// `r`, `x`.
	Red,
	/// `g`, `y`.
	Green,
	/// `b`, `z`.
	Blue,
	/// `L`, `l`.
	Lightness,
	/// `C`, `s`.
	Colorfulness,
	/// `H`, `h`.
	Hue,
	/// Lab-like `a`.
	OpponentA,
	/// Lab-like `b`.
	OpponentB,
	/// Components without analogues (`hwb`'s whiteness and blackness).
	Other,
}

impl Space {
	/// Looks up a `color-mix()` color space by its lowercase name.
	#[must_use]
	pub fn from_name(name: &str) -> Option<Self> {
		Some(match name {
			"srgb" => Self::Srgb,
			"srgb-linear" => Self::SrgbLinear,
			"hsl" => Self::Hsl,
			"hwb" => Self::Hwb,
			"lab" => Self::Lab,
			"lch" => Self::Lch,
			"oklab" => Self::Oklab,
			"oklch" => Self::Oklch,
			"xyz-d50" => Self::XyzD50,
			"xyz" | "xyz-d65" => Self::XyzD65,
			_ => return None,
		})
	}

	/// Index of the hue component in polar spaces.
	#[must_use]
	pub const fn hue_index(self) -> Option<usize> {
		match self {
			Self::Hsl | Self::Hwb => Some(0),
			Self::Lch | Self::Oklch => Some(2),
			_ => None,
		}
	}

	/// Analogous-component category of each component.
	const fn categories(self) -> [Category; 3] {
		use Category::{Blue, Colorfulness, Green, Hue, Lightness, OpponentA, OpponentB, Other, Red};
		match self {
			Self::Srgb | Self::SrgbLinear | Self::XyzD50 | Self::XyzD65 => [Red, Green, Blue],
			Self::Hsl => [Hue, Colorfulness, Lightness],
			Self::Hwb => [Hue, Other, Other],
			Self::Lab | Self::Oklab => [Lightness, OpponentA, OpponentB],
			Self::Lch | Self::Oklch => [Lightness, Colorfulness, Hue],
		}
	}
}

/// A `<hue-interpolation-method>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HueMethod {
	/// `shorter hue` (the default).
	#[default]
	Shorter,
	/// `longer hue`.
	Longer,
	/// `increasing hue`.
	Increasing,
	/// `decreasing hue`.
	Decreasing,
}

/// A color in a specific space; `None` components are missing (`none`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbsColor {
	/// The space `components` are expressed in.
	pub space:      Space,
	/// The three color components in the space's natural ranges.
	pub components: [Option<f32>; 3],
	/// Alpha in `0..=1`.
	pub alpha:      Option<f32>,
}

/// Chroma below which an Oklch hue is powerless.
const OKLCH_EPSILON: f64 = 2e-4;
/// Chroma below which a CIE LCH hue is powerless.
const LCH_EPSILON: f64 = 0.015;
/// Saturation (`0..=1`) below which an HSL hue is powerless; also the
/// whiteness + blackness margin below `1` for HWB.
const HSL_EPSILON: f64 = 1e-5;

impl AbsColor {
	/// Wraps a straight-alpha sRGB color.
	#[must_use]
	pub const fn from_rgba(Rgba([r, g, b, a]): Rgba) -> Self {
		Self { space: Space::Srgb, components: [Some(r), Some(g), Some(b)], alpha: Some(a) }
	}

	/// Resolves to a display color: converts to sRGB, clips each channel to
	/// `0..=1` and treats missing components (and alpha) as zero.
	#[must_use]
	pub fn to_rgba(self) -> Rgba {
		let srgb = self.convert(Space::Srgb);
		let [r, g, b] = srgb.components.map(|c| c.unwrap_or(0.0));
		Rgba::new(r, g, b, self.alpha.unwrap_or(0.0)).clamp()
	}

	/// Converts to `space`, carrying missing components to analogous
	/// components and marking powerless hues (near-zero chroma or
	/// saturation) as missing.
	#[must_use]
	pub fn convert(self, space: Space) -> Self {
		if self.space == space {
			return self;
		}
		let values = self.components.map(|c| f64::from(c.unwrap_or(0.0)));
		let converted = from_xyz_d65(space, to_xyz_d65(self.space, values));
		#[allow(clippy::cast_possible_truncation, reason = "f32 is the storage precision")]
		let mut components = converted.map(|v| Some(v as f32));
		let source = self.space.categories();
		let target = space.categories();
		for (value, category) in self.components.iter().zip(source) {
			if value.is_some() || category == Category::Other {
				continue;
			}
			if let Some(index) = target.iter().position(|&c| c == category) {
				components[index] = None;
			}
		}
		if let Some(hue) = space.hue_index()
			&& hue_is_powerless(space, converted)
		{
			components[hue] = None;
		}
		Self { space, components, alpha: self.alpha }
	}
}

/// Whether the hue of polar `values` in `space` carries no information.
fn hue_is_powerless(space: Space, values: [f64; 3]) -> bool {
	match space {
		Space::Oklch => values[1] < OKLCH_EPSILON,
		Space::Lch => values[1] < LCH_EPSILON,
		Space::Hsl => values[1] < HSL_EPSILON,
		Space::Hwb => values[1] + values[2] >= 1.0 - HSL_EPSILON,
		_ => false,
	}
}

/// Mixes two colors per CSS Color 5 `color-mix()`.
///
/// `p1`/`p2` are the optional operand percentages as fractions in `0..=1`.
/// Returns `None` when both percentages are zero (an invalid mix).
#[must_use]
pub fn mix(
	space: Space,
	hue_method: HueMethod,
	first: AbsColor,
	p1: Option<f32>,
	second: AbsColor,
	p2: Option<f32>,
) -> Option<AbsColor> {
	let (p1, p2) = match (p1, p2) {
		(None, None) => (0.5, 0.5),
		(Some(p1), None) => (p1, 1.0 - p1),
		(None, Some(p2)) => (1.0 - p2, p2),
		(Some(p1), Some(p2)) => (p1, p2),
	};
	let sum = p1 + p2;
	if sum <= 0.0 {
		return None;
	}
	let alpha_multiplier = sum.min(1.0);
	let mut mixed = interpolate(space, hue_method, first, second, p2 / sum);
	mixed.alpha = mixed.alpha.map(|a| a * alpha_multiplier);
	Some(mixed)
}

/// Premultiplied interpolation of `first`→`second` at `t` in `space`
/// (CSS Color 4 §12).
fn interpolate(
	space: Space,
	hue_method: HueMethod,
	first: AbsColor,
	second: AbsColor,
	t: f32,
) -> AbsColor {
	let mut a = first.convert(space);
	let mut b = second.convert(space);
	for (x, y) in a.components.iter_mut().zip(&mut b.components) {
		fill_missing(x, y);
	}
	fill_missing(&mut a.alpha, &mut b.alpha);
	let hue = space.hue_index();
	if let Some(h) = hue
		&& let (Some(h1), Some(h2)) = (a.components[h], b.components[h])
	{
		let (h1, h2) = fix_hues(hue_method, h1.rem_euclid(360.0), h2.rem_euclid(360.0));
		a.components[h] = Some(h1);
		b.components[h] = Some(h2);
	}
	let premultiply = |c: &mut AbsColor| {
		if let Some(alpha) = c.alpha {
			for (i, v) in c.components.iter_mut().enumerate() {
				if Some(i) != hue {
					*v = v.map(|v| v * alpha);
				}
			}
		}
	};
	premultiply(&mut a);
	premultiply(&mut b);
	let lerp = |x: Option<f32>, y: Option<f32>| Some(x? + (y? - x?) * t);
	let alpha = lerp(a.alpha, b.alpha);
	let mut components = [0, 1, 2].map(|i| lerp(a.components[i], b.components[i]));
	for (i, v) in components.iter_mut().enumerate() {
		if Some(i) == hue {
			*v = v.map(|h| h.rem_euclid(360.0));
		} else if let Some(alpha) = alpha
			&& alpha > 0.0
		{
			*v = v.map(|v| v / alpha);
		}
	}
	AbsColor { space, components, alpha }
}

/// Replaces a missing component with the other color's value.
const fn fill_missing(a: &mut Option<f32>, b: &mut Option<f32>) {
	match (*a, *b) {
		(None, Some(v)) => *a = Some(v),
		(Some(v), None) => *b = Some(v),
		_ => {},
	}
}

/// Adjusts two hues in `0..360` for `method` (CSS Color 4 §12.4).
fn fix_hues(method: HueMethod, mut h1: f32, mut h2: f32) -> (f32, f32) {
	let delta = h2 - h1;
	match method {
		HueMethod::Shorter => {
			if delta > 180.0 {
				h1 += 360.0;
			} else if delta < -180.0 {
				h2 += 360.0;
			}
		},
		HueMethod::Longer => {
			if 0.0 < delta && delta < 180.0 {
				h1 += 360.0;
			} else if -180.0 < delta && delta <= 0.0 {
				h2 += 360.0;
			}
		},
		HueMethod::Increasing => {
			if delta < 0.0 {
				h2 += 360.0;
			}
		},
		HueMethod::Decreasing => {
			if delta > 0.0 {
				h1 += 360.0;
			}
		},
	}
	(h1, h2)
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

/// Components in `space` → XYZ (D65).
fn to_xyz_d65(space: Space, v: [f64; 3]) -> XyzD65 {
	match space {
		Space::Srgb => Srgb(v).to_xyz(),
		Space::SrgbLinear => LinearSrgb(v).to_xyz(),
		Space::Hsl => Hsl(v).to_xyz(),
		Space::Hwb => Hwb(v).to_xyz(),
		Space::Lab => Lab(v).to_xyz(),
		Space::Lch => Lch(v).to_xyz(),
		Space::Oklab => Oklab(v).to_xyz(),
		Space::Oklch => Oklch(v).to_xyz(),
		Space::XyzD50 => XyzD50(v).to_xyz(),
		Space::XyzD65 => XyzD65(v),
	}
}

/// XYZ (D65) → components in `space`.
fn from_xyz_d65(space: Space, xyz: XyzD65) -> [f64; 3] {
	match space {
		Space::Srgb => Srgb::from_xyz(xyz).0,
		Space::SrgbLinear => LinearSrgb::from_xyz(xyz).0,
		Space::Hsl => Hsl::from_xyz(xyz).0,
		Space::Hwb => Hwb::from_xyz(xyz).0,
		Space::Lab => Lab::from_xyz(xyz).0,
		Space::Lch => Lch::from_xyz(xyz).0,
		Space::Oklab => Oklab::from_xyz(xyz).0,
		Space::Oklch => Oklch::from_xyz(xyz).0,
		Space::XyzD50 => XyzD50::from_xyz(xyz).0,
		Space::XyzD65 => xyz.0,
	}
}

#[cfg(test)]
mod tests {
	use super::parse_rgb;
	use crate::{Rgba, Rgba8};

	#[test]
	fn rgb_strings_take_every_separator_and_unit() {
		assert_eq!(parse_rgb("rgb(0, 102, 255)"), Some(Rgba::from(Rgba8::from_u32(0x0066_ffff))));
		assert_eq!(parse_rgb("rgba(255, 0, 0, 0.5)"), Some(Rgba::new(1.0, 0.0, 0.0, 0.5)));
		assert_eq!(parse_rgb("RGB(255 0 0 / 25%)"), Some(Rgba::new(1.0, 0.0, 0.0, 0.25)));
		assert_eq!(parse_rgb("rgb(100%, 50%, 0%)"), Some(Rgba::new(1.0, 0.5, 0.0, 1.0)));
		assert_eq!(parse_rgb("rgb(300, 0, 0)"), Some(Rgba::new(1.0, 0.0, 0.0, 1.0)));
		for bad in
			["color(srgb 1 0 0)", "rgb(1, 2)", "rgb(1, 2, 3, 4, 5)", "rgb(a, 0, 0)", "rgb(1 2 3"]
		{
			assert_eq!(parse_rgb(bad), None, "{bad}");
		}
	}
}
