//! LaTeX color specifications, as `\color`, `\textcolor`, `\colorbox` and
//! `\fcolorbox` take them.
//!
//! xcolor base names (with the values `KaTeX` and pi
//! use), then CSS names, `#hex` and `rgb()` / `rgba()`, the xcolor models
//! (`HTML`, `RGB`, `rgb`, `gray`, `Gray`, `cmyk`, `hsb`, `HSB`, `Hsb`,
//! `wave`) and xcolor mixes (`red!50!blue`, `red!30` tinted with white).
//!
//! # Example
//! ```
//! use aiden_color::{Rgb8, xcolor};
//!
//! assert_eq!(xcolor::parse(None, "red!50!blue"), Some(Rgb8::new(128, 0, 128).opaque()));
//! assert_eq!(xcolor::parse(Some("cmyk"), "0,1,1,0"), Some(Rgb8::new(255, 0, 0).opaque()));
//! ```

use crate::{Hsv, Rgb8, Rgba, Rgba8, Srgb, css};

/// A color being mixed, channels in `0..=255`.
#[derive(Clone, Copy)]
struct Mix([f32; 3]);

impl Mix {
	fn from_rgb8(rgb: Rgb8) -> Self {
		Self(rgb.0.map(f32::from))
	}

	fn from_unit(rgb: [f32; 3]) -> Self {
		Self(rgb.map(|c| c.clamp(0.0, 1.0) * 255.0))
	}

	#[expect(clippy::cast_possible_truncation, reason = "a unit channel in f32")]
	fn from_srgb(Srgb(rgb): Srgb) -> Self {
		Self::from_unit(rgb.map(|c| c as f32))
	}

	fn rgb8(self) -> Rgb8 {
		Rgb8(self.0.map(byte))
	}
}

/// Resolves a color written with an optional xcolor model (`\color[rgb]{…}`)
/// to an sRGB color; `None` when the specification is invalid or the model
/// unknown.
pub fn parse(model: Option<&str>, spec: &str) -> Option<Rgba8> {
	let spec = spec.trim();
	if spec.is_empty() {
		return None;
	}
	let mix = match model.map(str::trim) {
		None | Some("" | "named") => return named_or_mixed(spec),
		Some("HTML" | "Html" | "html") => return html(spec.strip_prefix('#').unwrap_or(spec)),
		Some("RGB") => Mix(components(spec)?),
		Some("rgb") => Mix::from_unit(components(spec)?),
		Some("gray" | "grey") => {
			let [v] = components(spec)?;
			Mix::from_unit([v; 3])
		},
		Some("Gray" | "Grey") => {
			let [v] = components(spec)?;
			Mix::from_unit([v / 15.0; 3])
		},
		Some("cmyk" | "CMYK") => {
			let [c, m, y, k] = components(spec)?.map(|v| v.clamp(0.0, 1.0));
			Mix::from_unit([c, m, y].map(|ink| (1.0 - ink) * (1.0 - k)))
		},
		Some("hsb" | "hsv") => {
			let [h, s, v] = components(spec)?;
			hsv(h * 360.0, s, v)
		},
		Some("Hsb" | "HSV") => {
			let [h, s, v] = components(spec)?;
			hsv(h, s, v)
		},
		Some("HSB") => {
			let [h, s, v] = components(spec)?;
			hsv(h * 360.0 / 240.0, s / 240.0, v / 240.0)
		},
		Some("wave") => wave(number(spec)?)?,
		Some(_) => return None,
	};
	Some(mix.rgb8().opaque())
}

/// A name, CSS color or xcolor mix expression.
fn named_or_mixed(spec: &str) -> Option<Rgba8> {
	if spec.contains('!') {
		return mixed(spec).map(Rgb8::opaque);
	}
	plain(spec)
}

/// A name or CSS color, without mixing.
fn plain(spec: &str) -> Option<Rgba8> {
	if let Some(hex) = spec.strip_prefix('#') {
		return html(hex);
	}
	css::parse_rgb(spec)
		.map(Rgba::to_rgba8)
		.or_else(|| named(spec).map(Rgb8::opaque))
}

/// An xcolor mix: `c!p!d` is `p`% of `c` and the rest `d`; a missing last
/// color is white, and mixes chain left to right (`c!p!d!q!e`). Alpha is
/// dropped.
fn mixed(spec: &str) -> Option<Rgb8> {
	let mut parts = spec.split('!');
	let mut current = Mix::from_rgb8(plain(parts.next()?.trim())?.rgb());
	while let Some(percent) = parts.next() {
		let t = (number(percent)? / 100.0).clamp(0.0, 1.0);
		let next = match parts.next() {
			Some(name) => plain(name.trim())?.rgb(),
			None => Rgb8::WHITE,
		};
		let Mix(next) = Mix::from_rgb8(next);
		let Mix(mut channels) = current;
		for (c, n) in channels.iter_mut().zip(next) {
			*c = *c * t + n * (1.0 - t);
		}
		current = Mix(channels);
	}
	Some(current.rgb8())
}

/// Hex digits without `#`: `RGB`, `RGBA`, `RRGGBB` or `RRGGBBAA`.
fn html(hex: &str) -> Option<Rgba8> {
	if hex.starts_with('#') {
		return None;
	}
	Rgba8::parse_hex(hex)
}

/// A `0..=255` channel rounded to a byte.
const fn byte(channel: f32) -> u8 {
	channel.round().clamp(0.0, 255.0) as u8
}

/// Exactly `N` numbers separated by commas and/or spaces.
fn components<const N: usize>(spec: &str) -> Option<[f32; N]> {
	let mut values = [0.0; N];
	let mut parts = spec.split([',', ' ', '\t']).filter(|part| !part.is_empty());
	for value in &mut values {
		*value = number(parts.next()?)?;
	}
	parts.next().is_none().then_some(values)
}

/// A number, `%` meaning hundredths.
fn number(text: &str) -> Option<f32> {
	let text = text.trim();
	let value = match text.strip_suffix('%') {
		Some(percent) => percent.trim().parse::<f32>().ok()? / 100.0,
		None => text.parse::<f32>().ok()?,
	};
	value.is_finite().then_some(value)
}

/// HSV with the hue in degrees and saturation and value clamped to `0..=1`.
fn hsv(hue: f32, saturation: f32, value: f32) -> Mix {
	let [s, v] = [saturation, value].map(|c| f64::from(c.clamp(0.0, 1.0)));
	Mix::from_srgb(Srgb::from(Hsv([f64::from(hue), s, v])))
}

/// xcolor's `wave` model: a visible wavelength in nanometers (380..=780).
fn wave(nm: f32) -> Option<Mix> {
	if !(380.0..=780.0).contains(&nm) {
		return None;
	}
	let rgb = if nm < 440.0 {
		[(440.0 - nm) / 60.0, 0.0, 1.0]
	} else if nm < 490.0 {
		[0.0, (nm - 440.0) / 50.0, 1.0]
	} else if nm < 510.0 {
		[0.0, 1.0, (510.0 - nm) / 20.0]
	} else if nm < 580.0 {
		[(nm - 510.0) / 70.0, 1.0, 0.0]
	} else if nm < 645.0 {
		[1.0, (645.0 - nm) / 65.0, 0.0]
	} else {
		[1.0, 0.0, 0.0]
	};
	let factor = if nm < 420.0 {
		0.3 + 0.7 * (nm - 380.0) / 40.0
	} else if nm > 700.0 {
		0.3 + 0.7 * (780.0 - nm) / 80.0
	} else {
		1.0
	};
	Some(Mix::from_unit(rgb.map(|c| c * factor)))
}

/// A color name: the LaTeX base names first (`green` is `#00ff00`), then
/// the CSS named colors, case-insensitively.
fn named(name: &str) -> Option<Rgb8> {
	LATEX_NAMES
		.iter()
		.find(|(known, _)| known.eq_ignore_ascii_case(name))
		.map(|&(_, rgb)| rgb)
		.or_else(|| css::named(name))
}

/// The xcolor base names with the values pi and `KaTeX` render.
const LATEX_NAMES: &[(&str, Rgb8)] = &[
	("black", Rgb8::from_u32(0x000000)),
	("blue", Rgb8::from_u32(0x0000ff)),
	("brown", Rgb8::from_u32(0xa52a2a)),
	("cyan", Rgb8::from_u32(0x00ffff)),
	("darkgray", Rgb8::from_u32(0x404040)),
	("darkgrey", Rgb8::from_u32(0x404040)),
	("gray", Rgb8::from_u32(0x808080)),
	("green", Rgb8::from_u32(0x00ff00)),
	("grey", Rgb8::from_u32(0x808080)),
	("lightgray", Rgb8::from_u32(0xc0c0c0)),
	("lightgrey", Rgb8::from_u32(0xc0c0c0)),
	("lime", Rgb8::from_u32(0x00ff00)),
	("magenta", Rgb8::from_u32(0xff00ff)),
	("olive", Rgb8::from_u32(0x808000)),
	("orange", Rgb8::from_u32(0xffa500)),
	("pink", Rgb8::from_u32(0xffc0cb)),
	("purple", Rgb8::from_u32(0x800080)),
	("red", Rgb8::from_u32(0xff0000)),
	("teal", Rgb8::from_u32(0x008080)),
	("violet", Rgb8::from_u32(0xee82ee)),
	("white", Rgb8::from_u32(0xffffff)),
	("yellow", Rgb8::from_u32(0xffff00)),
];

#[cfg(test)]
mod tests {
	use super::parse;
	use crate::{Rgb8, Rgba8};

	#[expect(clippy::unnecessary_wraps, reason = "compared against `parse` results")]
	const fn rgb(r: u8, g: u8, b: u8) -> Option<Rgba8> {
		Some(Rgb8::new(r, g, b).opaque())
	}

	#[test]
	fn names_prefer_latex_values_over_css_and_ignore_case() {
		assert_eq!(parse(None, "green"), rgb(0, 255, 0));
		assert_eq!(parse(None, "Red"), rgb(255, 0, 0));
		assert_eq!(parse(None, "rebeccapurple"), rgb(0x66, 0x33, 0x99));
		assert_eq!(parse(Some("named"), " blue "), rgb(0, 0, 255));
	}

	#[test]
	fn css_hex_and_rgb_functions() {
		assert_eq!(parse(None, "#f80"), rgb(255, 0x88, 0));
		assert_eq!(parse(None, "#C5FFD6"), rgb(0xc5, 0xff, 0xd6));
		assert_eq!(parse(None, "#11223380"), Some(Rgba8::new(0x11, 0x22, 0x33, 0x80)));
		assert_eq!(parse(None, "rgb(128, 64, 32)"), rgb(128, 64, 32));
		assert_eq!(parse(None, "RGBA(100%, 0%, 0%, 0.5)"), Some(Rgba8::new(255, 0, 0, 128)));
		assert_eq!(parse(None, "#12345"), None);
		assert_eq!(parse(None, "rgb(1, 2)"), None);
	}

	#[test]
	fn xcolor_models() {
		assert_eq!(parse(Some("HTML"), "C5FFD6"), rgb(0xc5, 0xff, 0xd6));
		assert_eq!(parse(Some("RGB"), "128,64,32"), rgb(128, 64, 32));
		assert_eq!(parse(Some("rgb"), "1, 0.5, 0"), rgb(255, 128, 0));
		assert_eq!(parse(Some("rgb"), "2 0 0"), rgb(255, 0, 0));
		assert_eq!(parse(Some("gray"), "0.5"), rgb(128, 128, 128));
		assert_eq!(parse(Some("Gray"), "15"), rgb(255, 255, 255));
		assert_eq!(parse(Some("cmyk"), "0,1,1,0"), rgb(255, 0, 0));
		assert_eq!(parse(Some("cmyk"), "0,0,0,0.5"), rgb(128, 128, 128));
		assert_eq!(parse(Some("hsb"), "0.5,1,1"), rgb(0, 255, 255));
		assert_eq!(parse(Some("Hsb"), "240,1,1"), rgb(0, 0, 255));
		assert_eq!(parse(Some("HSB"), "80,240,240"), rgb(0, 255, 0));
		assert_eq!(parse(Some("wave"), "700"), rgb(255, 0, 0));
	}

	#[test]
	fn invalid_model_specs() {
		assert_eq!(parse(Some("HTML"), "GG0000"), None);
		assert_eq!(parse(Some("RGB"), "1,2"), None);
		assert_eq!(parse(Some("rgb"), "1,2,3,4"), None);
		assert_eq!(parse(Some("cmyk"), "0,0,x,0"), None);
		assert_eq!(parse(Some("wave"), "300"), None);
		assert_eq!(parse(Some("pantone"), "red"), None);
		assert_eq!(parse(None, "notacolor"), None);
		assert_eq!(parse(None, ""), None);
	}

	#[test]
	fn mixes_chain_left_to_right_and_default_to_white() {
		assert_eq!(parse(None, "red!50!blue"), rgb(128, 0, 128));
		assert_eq!(parse(None, "red!30"), rgb(255, 179, 179));
		assert_eq!(parse(None, "red!100!blue"), rgb(255, 0, 0));
		assert_eq!(parse(None, "black!50!white!50"), rgb(191, 191, 191));
		assert_eq!(parse(None, "red!x!blue"), None);
		assert_eq!(parse(None, "red!50!nope"), None);
	}
}
