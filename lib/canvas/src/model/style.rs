//! How shapes look: colors, strokes, text styles, arrowheads and the
//! document-wide look and paper.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use aiden_color::Rgba8;

/// One of the canvas palette's 16 slots (`@0`–`@f`).
///
/// A slot is resolved to a color per theme at paint time, so ink drawn in the
/// light theme stays legible in the dark one; slot 0 is ink and 15 paper,
/// and they swap with the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Swatch(u8);

impl Swatch {
	/// Every slot, in palette order.
	pub const ALL: [Self; 16] = {
		let mut all = [Self(0); 16];
		let mut i = 0;
		while i < 16 {
			all[i] = Self(i as u8);
			i += 1;
		}
		all
	};
	/// Blue.
	pub const BLUE: Self = Self(8);
	/// Cyan.
	pub const CYAN: Self = Self(6);
	/// Emerald.
	pub const EMERALD: Self = Self(5);
	/// Green.
	pub const GREEN: Self = Self(4);
	/// Indigo.
	pub const INDIGO: Self = Self(11);
	/// Ink: near-black in light themes, near-white in dark ones.
	pub const INK: Self = Self(0);
	/// Light slate.
	pub const LIGHT: Self = Self(13);
	/// Muted slate.
	pub const MUTED: Self = Self(12);
	const NAMES: [(&str, &str); 16] = [
		("Ink", "swatch.ink"),
		("Red", "swatch.red"),
		("Orange", "swatch.orange"),
		("Yellow", "swatch.yellow"),
		("Green", "swatch.green"),
		("Emerald", "swatch.emerald"),
		("Cyan", "swatch.cyan"),
		("Sky", "swatch.sky"),
		("Blue", "swatch.blue"),
		("Violet", "swatch.violet"),
		("Pink", "swatch.pink"),
		("Indigo", "swatch.indigo"),
		("Slate", "swatch.slate"),
		("Light slate", "swatch.light_slate"),
		("Pale slate", "swatch.pale_slate"),
		("Paper", "swatch.paper"),
	];
	/// Orange.
	pub const ORANGE: Self = Self(2);
	/// Pale slate, the default soft fill.
	pub const PALE: Self = Self(14);
	/// Paper: the page's own color.
	pub const PAPER: Self = Self(15);
	/// Pink.
	pub const PINK: Self = Self(10);
	/// Red.
	pub const RED: Self = Self(1);
	/// Sky blue.
	pub const SKY: Self = Self(7);
	/// Violet.
	pub const VIOLET: Self = Self(9);
	/// Yellow.
	pub const YELLOW: Self = Self(3);

	/// Slot `index`, `None` past 15.
	#[must_use]
	pub const fn new(index: u8) -> Option<Self> {
		if index < 16 { Some(Self(index)) } else { None }
	}

	/// The slot's index, `0..16`.
	#[must_use]
	pub const fn index(self) -> u8 {
		self.0
	}

	/// The slot's stable name for scripts (`Ink`, `Red`, …, `Light slate`,
	/// `Paper`).
	#[must_use]
	pub const fn name(self) -> &'static str {
		Self::NAMES[self.0 as usize].0
	}

	/// The localized palette label for this slot.
	#[must_use]
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(Self::NAMES[self.0 as usize].1)
	}
}

/// A shape's color: a palette slot that follows the theme, or a fixed color
/// (Freeform imports, colors picked off the palette).
///
/// Serialized as `"@0"`–`"@f"` for slots and `"#rrggbb"` or `"#rrggbbaa"`
/// for fixed colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
	/// A palette slot.
	Swatch(Swatch),
	/// A fixed sRGB color with straight alpha.
	Rgba(Rgba8),
}

impl Default for Color {
	fn default() -> Self {
		Self::Swatch(Swatch::INK)
	}
}

impl fmt::Display for Color {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match *self {
			Self::Swatch(s) => write!(f, "@{:x}", s.index()),
			Self::Rgba(Rgba8([r, g, b, 255])) => write!(f, "#{r:02x}{g:02x}{b:02x}"),
			Self::Rgba(Rgba8([r, g, b, a])) => write!(f, "#{r:02x}{g:02x}{b:02x}{a:02x}"),
		}
	}
}

impl std::str::FromStr for Color {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		let bad = || format!("bad color {text:?}");
		if let Some(slot) = text.strip_prefix('@') {
			let index = u8::from_str_radix(slot, 16).map_err(|_| bad())?;
			return Swatch::new(index).map(Self::Swatch).ok_or_else(bad);
		}
		let hex = text.strip_prefix('#').ok_or_else(bad)?;
		let byte =
			|i: usize| u8::from_str_radix(hex.get(i..i + 2).ok_or_else(bad)?, 16).map_err(|_| bad());
		match hex.len() {
			6 => Ok(Self::Rgba(Rgba8([byte(0)?, byte(2)?, byte(4)?, 255]))),
			8 => Ok(Self::Rgba(Rgba8([byte(0)?, byte(2)?, byte(4)?, byte(6)?]))),
			_ => Err(bad()),
		}
	}
}

impl Serialize for Color {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for Color {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
		text.parse().map_err(D::Error::custom)
	}
}

/// A stroke's dash pattern, scaled by its width at paint time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Dash {
	/// Unbroken.
	#[default]
	Solid,
	/// Dashes `4w` long, `2w` apart.
	Dashed,
	/// Dots `w` long, `2w` apart.
	Dotted,
}

/// How a filled shape paints its inside with its fill color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FillStyle {
	/// The fill color itself (a dark tint of it in the dark theme).
	#[default]
	Solid,
	/// The paper's own color, whatever the fill color: the shape covers
	/// what is behind it without a tint.
	Semi,
	/// Hatching in the color over a faint tint of it.
	Pattern,
}

/// An outline's color, width and dash.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
	/// Color.
	pub color: Color,
	/// Width in page units, `0.5..=32`.
	pub width: f32,
	/// Dash pattern.
	#[serde(default, skip_serializing_if = "is_default")]
	pub dash:  Dash,
}

impl Default for Stroke {
	fn default() -> Self {
		Self { color: Color::default(), width: 2.0, dash: Dash::Solid }
	}
}

/// Horizontal text alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
	/// Flush left.
	#[serde(rename = "left")]
	Start,
	/// Centered.
	#[default]
	Center,
	/// Flush right.
	#[serde(rename = "right")]
	End,
}

/// Vertical text alignment inside a box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VAlign {
	/// Against the top.
	Top,
	/// Centered.
	#[default]
	Middle,
	/// Against the bottom.
	Bottom,
}

/// How a shape's text looks. The face comes from the document's [`Look`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
	/// Color.
	pub color:     Color,
	/// Font size in page units.
	pub size:      f32,
	/// Horizontal alignment.
	#[serde(default)]
	pub align:     Align,
	/// Vertical alignment.
	#[serde(default)]
	pub valign:    VAlign,
	/// Bold.
	#[serde(default, skip_serializing_if = "is_default")]
	pub bold:      bool,
	/// Italic.
	#[serde(default, skip_serializing_if = "is_default")]
	pub italic:    bool,
	/// Underlined.
	#[serde(default, skip_serializing_if = "is_default")]
	pub underline: bool,
}

impl Default for TextStyle {
	fn default() -> Self {
		Self {
			color:     Color::default(),
			size:      18.0,
			align:     Align::Center,
			valign:    VAlign::Middle,
			bold:      false,
			italic:    false,
			underline: false,
		}
	}
}

/// An arrowhead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Head {
	/// No head.
	#[default]
	None,
	/// Two open wings.
	Open,
	/// A filled triangle.
	Filled,
	/// A bar across the tip.
	Bar,
	/// A filled dot.
	Dot,
	/// A filled diamond.
	Diamond,
}

/// Both ends' heads and their size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Heads {
	/// The head at the start.
	#[serde(default, skip_serializing_if = "is_default")]
	pub start: Head,
	/// The head at the end.
	#[serde(default, skip_serializing_if = "is_default")]
	pub end:   Head,
	/// Head size in page units; `None` follows the stroke (`max(8, 4w)`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub size:  Option<f32>,
}

/// How an arrow travels between its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Route {
	/// A straight segment (or straight segments through waypoints).
	#[default]
	Straight,
	/// A bow through the bend point, or a smooth curve through waypoints.
	Curve,
	/// Right angles, the middle leg at the bend.
	Elbow,
}

/// The document's look: the shapes' faces and whether outlines are drawn
/// clean or by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Look {
	/// Clean geometry, Geist text.
	Clean,
	/// Clean geometry, Ioskeley Mono text.
	Mono,
	/// Seeded hand-drawn outlines and pattern hachure, Excalifont text: the
	/// look new canvases start in. Stored documents always name their look,
	/// so ones made before keep theirs.
	#[default]
	Sketch,
}

/// The page under the shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Paper {
	/// A dot grid.
	#[default]
	Dots,
	/// A square grid.
	Grid,
	/// Ruled lines.
	Lines,
	/// Blank.
	None,
}

pub(super) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
	*value == T::default()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn colors_round_trip_as_tokens() {
		for (text, color) in [
			("@0", Color::Swatch(Swatch::INK)),
			("@f", Color::Swatch(Swatch::PAPER)),
			("#ff8800", Color::Rgba(Rgba8([255, 136, 0, 255]))),
			("#ff880080", Color::Rgba(Rgba8([255, 136, 0, 128]))),
		] {
			assert_eq!(text.parse::<Color>().unwrap(), color);
			assert_eq!(color.to_string(), text);
		}
		for bad in ["@g", "@10", "ff8800", "#ff88", "#ff88zz"] {
			assert!(bad.parse::<Color>().is_err(), "{bad}");
		}
	}
}
