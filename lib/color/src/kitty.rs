//! Color notation and color math for the kitty protocol.
//!
//! [`parse`] takes every spec the protocol defines (X11 names, `#rgb` …
//! `#rrrrggggbbbb`, `rgb:`, `rgbi:`, `oklch()`, `lab()`, the wide-gamut forms
//! gamut-mapped as CSS Color 4 does); [`serialize_16`] and [`serialize_8`] the
//! `rgb:` replies; [`is_dark`] the dark/light test; [`Lab`] the D65 LAB
//! approximation palette generation interpolates in.
//!
//! The behavior matches the protocol byte for byte, including where it differs
//! from the CSS definitions elsewhere in this crate, except the wide-gamut
//! forms: they clip per channel and encode gray lightness as linear light,
//! where [`parse`] maps them as CSS Color 4 does.

use crate::{ColorSpace, LinearSrgb, Oklab, Oklch, Rgb8, Srgb, linear_to_srgb, srgb_to_linear};

mod names;

/// Whether `color` is dark: BT.601 [`Rgb8::luma`] below one half, which
/// terminals report for `CSI ? 996 n` and mode 2031.
#[must_use]
pub fn is_dark(color: Rgb8) -> bool {
	color.luma() < 0.5
}

/// A CIE LAB color in the protocol's approximation.
///
/// f32, D65 white, the rounded `0.008856`/`7.787` constants and sRGB byte
/// round-tripping. Kept for byte-for-byte parity with the protocol's palette
/// generation; [`crate::Lab`] is the exact CIE Lab (D50) of CSS.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lab(pub [f32; 3]);

impl Lab {
	/// The sRGB color of this LAB value, clamped into gamut and rounded to
	/// bytes.
	#[must_use]
	pub fn to_rgb8(self) -> Rgb8 {
		let [l, a, b] = self.0;
		let y = (l + 16.0) / 116.0;
		let x = a / 500.0 + y;
		let z = y - b / 200.0;
		let inverse = |value: f32| {
			let cubed = value * value * value;
			if cubed > 0.008_856 {
				cubed
			} else {
				(value - 16.0 / 116.0) / 7.787
			}
		};
		let (x, y, z) = (inverse(x) * 0.950_47, inverse(y), inverse(z) * 1.088_83);
		let r = x * 3.240_454_2 - y * 1.537_138_5 - z * 0.498_531_4;
		let g = -x * 0.969_266 + y * 1.876_010_8 + z * 0.041_556;
		let b = x * 0.055_643_4 - y * 0.204_025_9 + z * 1.057_225_2;
		let byte = |value: f32| (linear_to_srgb(value).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
		Rgb8::new(byte(r), byte(g), byte(b))
	}

	/// Linear interpolation from `self` (`t = 0`) to `other` (`t = 1`).
	#[must_use]
	pub fn lerp(self, other: Self, t: f32) -> Self {
		let (a, b) = (self.0, other.0);
		Self([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]), a[2] + t * (b[2] - a[2])])
	}

	/// Lightness `L`.
	#[must_use]
	pub const fn lightness(self) -> f32 {
		self.0[0]
	}
}

impl From<Rgb8> for Lab {
	/// An sRGB color as LAB.
	fn from(color: Rgb8) -> Self {
		let [r, g, b] = color
			.0
			.map(|channel| srgb_to_linear(f32::from(channel) / 255.0));
		let x = (r * 0.412_456_4 + g * 0.357_576_1 + b * 0.180_437_5) / 0.950_47;
		let y = r * 0.212_672_9 + g * 0.715_152_2 + b * 0.072_175;
		let z = (r * 0.019_333_9 + g * 0.119_192 + b * 0.950_304_1) / 1.088_83;
		let f = |value: f32| {
			if value > 0.008_856 {
				value.cbrt()
			} else {
				7.787 * value + 16.0 / 116.0
			}
		};
		let (x, y, z) = (f(x), f(y), f(z));
		Self([116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)])
	}
}

/// A color as the 16-bit `rgb:rrrr/gggg/bbbb` that OSC 4 and OSC 10–19 replies
/// use.
#[must_use]
pub fn serialize_16(color: Rgb8) -> String {
	let [r, g, b] = color.0.map(|value| u16::from(value) * 0x0101);
	format!("rgb:{r:04x}/{g:04x}/{b:04x}")
}

/// A color as the 8-bit `rgb:rr/gg/bb` that OSC 21 uses.
#[must_use]
pub fn serialize_8(Rgb8([r, g, b]): Rgb8) -> String {
	format!("rgb:{r:02x}/{g:02x}/{b:02x}")
}

/// Parse a color specification.
///
/// Accepted, case-insensitively and after stripping an inline `#` comment:
/// X11/CSS color names (also with the spaces removed), `#rgb`, `#rrggbb`,
/// `#rrrgggbbb`, `#rrrrggggbbbb`, `rgb:red/green/blue`, the documented
/// `rgbi:red/green/blue` float form, and the wide-gamut `oklch(…)` and
/// `lab(…)` forms, which are converted to sRGB with CSS Color 4 gamut mapping.
///
/// Channel values with more digits than the target width keep their most
/// significant bits (so `rgb:ff00/0/0` is fully red). An
/// `@alpha` suffix is *not* part of this syntax; the callers that accept one
/// (OSC 21, the transparent background colors) split it off first.
#[must_use]
pub fn parse(spec: &str) -> Option<Rgb8> {
	let lowered = spec.to_lowercase();
	let spec = lowered.trim();
	if spec.len() < 2 {
		return None;
	}
	let spec = match spec.as_bytes()[0] {
		b'#' => &spec[..spec.find(' ').unwrap_or(spec.len())],
		_ => match spec.find('#') {
			Some(end) => spec[..end].trim(),
			None => spec,
		},
	};
	if let Some(color) = color_name(spec) {
		return Some(color);
	}
	if spec.len() < 4 {
		return None;
	}
	let bytes = spec.as_bytes();
	match bytes[0] {
		b'#' => parse_sharp(&spec[1..]),
		b'r' => {
			if bytes[1] != b'g' || bytes[2] != b'b' || spec.len() < 6 {
				return None;
			}
			match bytes[3] {
				b':' => parse_rgb_triple(&spec[4..]),
				b'i' if bytes.get(4) == Some(&b':') => parse_rgbi(&spec[5..]),
				_ => None,
			}
		},
		b'o' => parse_oklch(spec),
		b'l' => parse_lab(spec),
		_ => None,
	}
}

/// Look up a color name (the caller has lowercased and trimmed the spec).
fn color_name(name: &str) -> Option<Rgb8> {
	let index = names::NAMES
		.binary_search_by(|(candidate, _)| (*candidate).cmp(name))
		.ok()?;
	Some(names::NAMES[index].1)
}

/// `#rgb`, `#rrggbb`, `#rrrgggbbb` or `#rrrrggggbbbb`, without the `#`.
fn parse_sharp(spec: &str) -> Option<Rgb8> {
	let bytes = spec.as_bytes();
	match bytes.len() {
		3 => Some(Rgb8::new(nibble_byte(bytes[0])?, nibble_byte(bytes[1])?, nibble_byte(bytes[2])?)),
		6 | 9 | 12 => {
			let width = bytes.len() / 3;
			Some(Rgb8::new(
				hex_pair(bytes)?,
				hex_pair(&bytes[width..])?,
				hex_pair(&bytes[2 * width..])?,
			))
		},
		_ => None,
	}
}

/// `rgb:red/green/blue`: three channels separated by `/`.
fn parse_rgb_triple(spec: &str) -> Option<Rgb8> {
	let mut channels = spec.split('/').filter(|channel| !channel.is_empty());
	let r = hex_channel(channels.next()?)?;
	let g = hex_channel(channels.next()?)?;
	let b = hex_channel(channels.next()?)?;
	Some(Rgb8::new(r, g, b))
}

/// The documented `rgbi:red/green/blue`: three channels as floats in `0..=1`,
/// which are clamped.
///
/// The protocol documents this form, but released terminals reject the
/// spelling (they test for an `i` that a `rgbi:` specification does not have).
/// The documented form is implemented here.
fn parse_rgbi(spec: &str) -> Option<Rgb8> {
	let mut channels = spec.split('/').filter(|channel| !channel.is_empty());
	Some(Rgb8::new(
		byte_from_unit(channels.next()?.parse().ok()?),
		byte_from_unit(channels.next()?.parse().ok()?),
		byte_from_unit(channels.next()?.parse().ok()?),
	))
}

/// One `rgb:` channel: a single hex digit counts as a nibble, anything longer
/// contributes its first two digits.
fn hex_channel(channel: &str) -> Option<u8> {
	match channel.as_bytes() {
		[byte] => nibble_byte(*byte),
		bytes => hex_pair(bytes),
	}
}

/// A 4-bit hex digit doubled into a byte, so `#3a7` is `#33aa77`.
fn nibble_byte(byte: u8) -> Option<u8> {
	Some(hex_digit(byte)? * 0x11)
}

/// The first two hex digits of a channel, ignoring any further digits.
fn hex_pair(bytes: &[u8]) -> Option<u8> {
	Some((hex_digit(*bytes.first()?)? << 4) | hex_digit(*bytes.get(1)?)?)
}

/// The value of a lowercase hex digit (the spec has been lowercased).
const fn hex_digit(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		_ => None,
	}
}

/// A float in `0..=1` scaled to 8 bits, rounding halves away from zero as C's
/// `round` does.
fn byte_from_unit(value: f64) -> u8 {
	(value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `oklch(L C H)`, with `,` or spaces between the fields and an optional `%`
/// on any of them.
fn parse_oklch(spec: &str) -> Option<Rgb8> {
	let inner = spec.strip_circumfix("oklch(", ')')?;
	let mut fields = inner.split([' ', ',']).filter(|field| !field.is_empty());
	let lightness = scaled_float(fields.next()?, 100.0)?;
	let chroma = scaled_float(fields.next()?, 100.0)?;
	let hue = scaled_float(fields.next()?, 100.0)?;
	Some(oklch_to_rgb8(Oklch([lightness, chroma, hue])))
}

/// `lab(L a b)`, with `,` or spaces between the fields and an optional `%` on
/// any of them.
fn parse_lab(spec: &str) -> Option<Rgb8> {
	let inner = spec.strip_circumfix("lab(", ')')?;
	let mut fields = inner.split([' ', ',']).filter(|field| !field.is_empty());
	let lightness = scaled_float(fields.next()?, 1.0)?;
	let a = scaled_float(fields.next()?, 1.0)?;
	let b = scaled_float(fields.next()?, 1.0)?;
	Some(oklch_to_rgb8(lab_to_oklch([lightness.clamp(0.0, 100.0), a, b])))
}

/// An `Oklch` color as sRGB bytes, gamut-mapped by [`gamut_map`] (backs
/// [`Rgb8::from_oklch`] and the `oklch(…)` and `lab(…)` forms of [`parse`]).
pub(crate) fn oklch_to_rgb8(color: Oklch) -> Rgb8 {
	rgb_from_unit(gamut_map(color))
}

/// An sRGB color in `0..=1` as bytes.
fn rgb_from_unit(Srgb([r, g, b]): Srgb) -> Rgb8 {
	Rgb8::new(byte_from_unit(r), byte_from_unit(g), byte_from_unit(b))
}

/// A float that may carry a `%` suffix, divided by `divider` when it does.
fn scaled_float(field: &str, divider: f64) -> Option<f64> {
	match field.strip_suffix('%') {
		Some(number) => Some(number.parse::<f64>().ok()? / divider),
		None => field.parse().ok(),
	}
}

/// Chroma below which an `OKLCH` color counts as achromatic.
const ACHROMATIC: f64 = 0.00001;

/// Convert an `OKLCH` color to sRGB, reducing the chroma until the result fits
/// in the sRGB gamut (the CSS Color 4 gamut-mapping algorithm).
///
/// Lightness at or past either end is black or white; non-finite components
/// are black; chroma below [`ACHROMATIC`] (negative included) is gray.
fn gamut_map(color @ Oklch([lightness, chroma, hue]): Oklch) -> Srgb {
	/// Perceptually just-noticeable deltaEOK.
	const JND: f64 = 0.02;
	/// Chroma precision of the search.
	const CONVERGENCE: f64 = 0.0001;
	if !lightness.is_finite() || !chroma.is_finite() || !hue.is_finite() || lightness <= 0.0 {
		return Srgb([0.0; 3]);
	}
	if lightness >= 1.0 {
		return Srgb([1.0; 3]);
	}
	if chroma < ACHROMATIC {
		return clip(Oklch([lightness, 0.0, 0.0]).to());
	}
	let original = color.to();
	if in_gamut(original) {
		return original;
	}
	// Binary-search the largest in-gamut chroma, accepting a clipped color
	// when the clip is imperceptible.
	let mut low = 0.0;
	let mut high = chroma;
	loop {
		if high - low <= CONVERGENCE {
			break;
		}
		let middle = high.midpoint(low);
		let candidate = Oklch([lightness, middle, hue]).to();
		if in_gamut(candidate) {
			low = middle;
			continue;
		}
		let clipped = clip(candidate);
		if oklab_distance(candidate.to(), clipped.to()) < JND {
			low = middle;
		} else {
			high = middle;
		}
	}
	clip(Oklch([lightness, low, hue]).to())
}

/// Whether every channel of an sRGB color is inside `0..=1`.
fn in_gamut(rgb: Srgb) -> bool {
	rgb.0.iter().all(|c| (0.0..=1.0).contains(c))
}

/// An sRGB color with every channel clipped into `0..=1`.
fn clip(rgb: Srgb) -> Srgb {
	Srgb(rgb.0.map(|c| c.clamp(0.0, 1.0)))
}

/// The Euclidean distance between two `OKLab` colors (deltaEOK).
fn oklab_distance(Oklab(left): Oklab, Oklab(right): Oklab) -> f64 {
	left
		.iter()
		.zip(right)
		.map(|(l, r)| (l - r).powi(2))
		.sum::<f64>()
		.sqrt()
}

/// A `lab(…)` value (CIE LAB relative to the D65 white) to `OKLCH`.
///
/// The XYZ → linear sRGB matrix is Lindbloom's, not [`crate::XyzD65`]'s: it
/// maps D65 exactly onto sRGB white, so grays stay achromatic and take the
/// gray path in [`gamut_map`].
fn lab_to_oklch([lightness, a, b]: [f64; 3]) -> Oklch {
	let y = (lightness + 16.0) / 116.0;
	let x = 0.95047 * lab_inverse(a / 500.0 + y);
	let z = 1.08883 * lab_inverse(y - b / 200.0);
	let y = lab_inverse(y);
	let rgb = [
		3.2404542 * x - 1.5371385 * y - 0.4985314 * z,
		-0.9692660 * x + 1.8760108 * y + 0.0415560 * z,
		0.0556434 * x - 0.2040259 * y + 1.0572252 * z,
	];
	LinearSrgb(rgb).to()
}

/// CIE LAB's `f⁻¹`.
fn lab_inverse(t: f64) -> f64 {
	const DELTA: f64 = 6.0 / 29.0;
	if t > DELTA {
		t.powi(3)
	} else {
		3.0 * DELTA * DELTA * (t - 4.0 / 29.0)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const fn rgb(value: u32) -> Rgb8 {
		Rgb8::from_u32(value)
	}

	#[test]
	fn sharp_colors_use_the_most_significant_bits() {
		assert_eq!(parse("#abc"), Some(rgb(0xaabbcc)));
		assert_eq!(parse("#ABCDEF"), Some(rgb(0xabcdef)));
		assert_eq!(parse("#abCabcdef"), Some(rgb(0xababde)));
		assert_eq!(parse("#abcdefabc"), Some(rgb(0xabdeab)));
		assert_eq!(parse("#abcdefabcdef"), Some(rgb(0xabefcd)));
		assert_eq!(parse("#12"), None);
		assert_eq!(parse("#12345"), None);
		assert_eq!(parse("#zzz"), None);
	}

	#[test]
	fn rgb_colors_accept_one_to_four_digits_per_channel() {
		assert_eq!(parse("rgb:f/0/0"), Some(rgb(0xff0000)));
		assert_eq!(parse("rgb:ffff/8000/0"), Some(rgb(0xff8000)));
		assert_eq!(parse("rgB:23/45/67"), Some(rgb(0x234567)));
		assert_eq!(parse("rgb:abc/abc/def"), Some(rgb(0xababde)));
		assert_eq!(parse("rgb:ff00/0/0"), Some(rgb(0xff0000)));
		assert_eq!(parse("rgb:e/e/e # comment"), Some(rgb(0xeeeeee)));
		assert_eq!(parse("rgb:a/b"), None);
		assert_eq!(parse("rgb:ff//00"), None);
		assert_eq!(parse("rgb:zz/0/0"), None);
		assert_eq!(parse("rgb:ff/00/00/ff"), Some(rgb(0xff0000)));
	}

	#[test]
	fn rgbi_colors_are_clamped_floats() {
		assert_eq!(parse("rgbi:0.5/0.5/0.5"), Some(rgb(0x808080)));
		assert_eq!(parse("rgbi:0/1/0.25"), Some(rgb(0x00ff40)));
		assert_eq!(parse("rgbi:2/-1/0"), Some(rgb(0xff0000)));
		assert_eq!(parse("rgbi:a/0/0"), None);
	}

	#[test]
	fn names_are_case_insensitive_and_may_contain_spaces() {
		assert_eq!(parse("DarkSlateGray"), Some(rgb(0x2f4f4f)));
		assert_eq!(parse("dark slate gray"), Some(rgb(0x2f4f4f)));
		assert_eq!(parse("  alice BLUE  # comment"), Some(rgb(0xf0f8ff)));
		assert_eq!(parse("darkslategray1"), Some(rgb(0x97ffff)));
		assert_eq!(parse("red#comment"), Some(rgb(0xff0000)));
		// A comment after a spec that does not start with `#`.
		assert_eq!(parse("red # comment"), Some(rgb(0xff0000)));
		assert_eq!(parse("nosuchcolor"), None);
		assert_eq!(parse(""), None);
		assert_eq!(parse("x"), None);
		assert_eq!(parse("rgb"), None);
	}

	#[test]
	fn wide_gamut_colors_follow_css_color_4() {
		assert_eq!(parse("oklch(0.5,0.1,180)"), Some(rgb(0x007565)));
		assert_eq!(parse("oklch(0.5 0.1 180)"), Some(rgb(0x007565)));
		assert_eq!(parse("oklcH(0.7 0.15 140) # comment"), Some(rgb(0x68b457)));
		assert_eq!(parse("oklch(0.9 0.05 265)"), Some(rgb(0xcedeff)));
		assert_eq!(parse("oklch(50% 0.1 180)"), Some(rgb(0x007565)));
		assert_eq!(parse("oklch(0 0 0)"), Some(rgb(0x000000)));
		assert_eq!(parse("oklch(1 0 0)"), Some(rgb(0xffffff)));
		// Gray lightness is Oklab's, cubed into linear light.
		assert_eq!(parse("oklch(0.5 0 180)"), Some(rgb(0x636363)));
		assert_eq!(parse("oklch(0.25 0 90)"), Some(rgb(0x222222)));
		assert_eq!(parse("lab(70 50 -30)"), Some(rgb(0xea88e2)));
		assert_eq!(parse("lab(50,0,0)"), Some(rgb(0x777777)));
		assert_eq!(parse("lab(100,0,0)"), Some(rgb(0xffffff)));
		assert_eq!(parse("lab(0,0,0)"), Some(rgb(0x000000)));
		// Out of gamut, chroma is reduced: clipping per channel gives #ff0000.
		assert_eq!(parse("oklch(0.7 0.35 25)"), Some(rgb(0xff5655)));
		for spec in ["oklch()", "oklch(0.5)", "oklch(0.5 0.1)", "oklch(a b c)", "oklch(0.5 0.1 180"] {
			assert_eq!(parse(spec), None, "{spec}");
		}
	}

	#[test]
	fn is_dark_uses_kitty_luma() {
		let gray = |value| Rgb8([value; 3]);
		assert!(is_dark(gray(0x7f)));
		assert!(!is_dark(gray(0x80)));
		assert!(is_dark(Rgb8::new(0x00, 0x80, 0xff)));
		assert!(!is_dark(Rgb8::new(0xff, 0x80, 0x00)));
	}
}
