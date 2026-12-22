//! Terminal cell metric modifiers ([`CellAdjust`]).

use std::{fmt, str::FromStr};

#[cfg(feature = "serde")]
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// A metric modifier (`adjust-cell-width = -7%`,
/// `adjust-cell-height = 2`): whole px added to a side of the cell, or a
/// percentage of it.
///
/// Stored as an integer (px) or a `"20%"` string; `"2"` reads too, and `""`
/// is no change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CellAdjust {
	/// Whole px added (negative: taken away).
	Px(i16),
	/// Percent of the size added (negative: taken away).
	Percent(f32),
}

impl Default for CellAdjust {
	fn default() -> Self {
		Self::NONE
	}
}

impl CellAdjust {
	/// No change.
	pub const NONE: Self = Self::Px(0);

	/// Reads the modifier syntax: `2`, `-1`, `+3` (px), `20%`, `-12.5%`; blank
	/// is no change. `None` for anything else.
	pub fn parse(text: &str) -> Option<Self> {
		let text = text.trim();
		if text.is_empty() {
			return Some(Self::NONE);
		}
		match text.strip_suffix('%') {
			Some(percent) => percent
				.parse()
				.ok()
				.filter(|p: &f32| p.is_finite())
				.map(Self::Percent),
			None => text.parse().ok().map(Self::Px),
		}
	}

	/// `size` px adjusted, on whole device pixels at device `scale` and kept
	/// within half to three times `size`, so no value leaves the text
	/// unreadable. No change keeps `size` as it is, a fraction of a pixel
	/// included.
	pub fn apply(self, size: f32, scale: f32) -> f32 {
		let adjusted = match self {
			Self::Px(0) | Self::Percent(0.0) => return size,
			Self::Px(px) => size + f32::from(px),
			Self::Percent(p) => size * (1.0 + p / 100.0),
		};
		let device = size * scale;
		let (least, most) = ((device / 2.0).ceil() / scale, (device * 3.0).floor() / scale);
		((adjusted * scale).round() / scale).clamp(least, most)
	}
}

impl fmt::Display for CellAdjust {
	/// The modifier syntax, as [`CellAdjust::parse`] reads it.
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Px(px) => write!(f, "{px}"),
			Self::Percent(p) => write!(f, "{p}%"),
		}
	}
}

/// The config syntax ([`CellAdjust::parse`]).
impl FromStr for CellAdjust {
	type Err = std::borrow::Cow<'static, str>;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		Self::parse(text).ok_or_else(|| aiden_i18n::tr!("cell.invalid"))
	}
}

#[cfg(feature = "serde")]
impl Serialize for CellAdjust {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		match self {
			Self::Px(px) => s.serialize_i16(*px),
			Self::Percent(_) => s.collect_str(self),
		}
	}
}

#[cfg(feature = "serde")]
impl<'de> Deserialize<'de> for CellAdjust {
	/// An integer (px) or a string [`CellAdjust::parse`] reads; anything else
	/// fails.
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		d.deserialize_any(Visitor)
	}
}

/// Reads a [`CellAdjust`] from an integer or a string.
#[cfg(feature = "serde")]
struct Visitor;

#[cfg(feature = "serde")]
impl de::Visitor<'_> for Visitor {
	type Value = CellAdjust;

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&aiden_i18n::tr!("cell.expected"))
	}

	fn visit_i64<E: de::Error>(self, v: i64) -> Result<CellAdjust, E> {
		i16::try_from(v)
			.map(CellAdjust::Px)
			.map_err(|_| E::invalid_value(de::Unexpected::Signed(v), &self))
	}

	fn visit_u64<E: de::Error>(self, v: u64) -> Result<CellAdjust, E> {
		i16::try_from(v)
			.map(CellAdjust::Px)
			.map_err(|_| E::invalid_value(de::Unexpected::Unsigned(v), &self))
	}

	fn visit_str<E: de::Error>(self, v: &str) -> Result<CellAdjust, E> {
		CellAdjust::parse(v).ok_or_else(|| E::invalid_value(de::Unexpected::Str(v), &self))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_the_modifier_syntax() {
		for (text, adjust) in [
			("2", Some(CellAdjust::Px(2))),
			(" -1 ", Some(CellAdjust::Px(-1))),
			("+3", Some(CellAdjust::Px(3))),
			("20%", Some(CellAdjust::Percent(20.0))),
			("-12.5%", Some(CellAdjust::Percent(-12.5))),
			("", Some(CellAdjust::NONE)),
			("1.5", None),
			("2px", None),
			("%", None),
			("NaN%", None),
			("inf%", None),
			("tall", None),
		] {
			assert_eq!(CellAdjust::parse(text), adjust, "{text:?}");
		}
	}

	#[test]
	fn adjusts_on_device_pixels_within_bounds() {
		assert_eq!(CellAdjust::Px(2).apply(16.0, 1.0), 18.0);
		assert_eq!(CellAdjust::Px(-3).apply(16.0, 1.0), 13.0);
		assert_eq!(CellAdjust::Percent(20.0).apply(16.0, 1.0), 19.0);
		assert_eq!(CellAdjust::Percent(-10.0).apply(16.0, 1.0), 14.0);
		assert_eq!(CellAdjust::Px(-100).apply(15.0, 1.0), 8.0);
		assert_eq!(CellAdjust::Percent(-100.0).apply(16.0, 1.0), 8.0);
		assert_eq!(CellAdjust::Px(i16::MAX).apply(16.0, 1.0), 48.0);
		assert_eq!(CellAdjust::Percent(1e30).apply(16.0, 1.0), 48.0);
		// Half pixels on a 2× display: JetBrains Mono's 8.4 px advance at
		// 14 px, 7 % narrower, is 16 device px.
		assert_eq!(CellAdjust::Percent(-7.0).apply(8.4, 2.0), 8.0);
		assert_eq!(CellAdjust::Percent(10.0).apply(18.5, 2.0), 20.5);
		assert_eq!(CellAdjust::Px(-100).apply(15.5, 2.0), 8.0);
		// No change keeps a fractional advance.
		assert_eq!(CellAdjust::NONE.apply(8.4, 2.0), 8.4);
		assert_eq!(CellAdjust::Percent(0.0).apply(8.4, 1.0), 8.4);
	}

	#[cfg(feature = "serde")]
	#[test]
	fn serializes_as_px_or_a_percentage_string() {
		for (adjust, json) in [(CellAdjust::Px(-2), "-2"), (CellAdjust::Percent(12.5), r#""12.5%""#)]
		{
			assert_eq!(serde_json::to_string(&adjust).expect("serialize"), json);
			assert_eq!(serde_json::from_str::<CellAdjust>(json).expect("parse"), adjust);
		}
		assert_eq!(serde_json::from_str::<CellAdjust>(r#""3""#).expect("parse"), CellAdjust::Px(3));
		for bad in [r#""tall""#, "2.5", "40000", "null", "true"] {
			assert!(serde_json::from_str::<CellAdjust>(bad).is_err(), "{bad}");
		}
	}
}
