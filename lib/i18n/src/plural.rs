//! CLDR cardinal and ordinal plural selection.

use crate::Locale;

/// A CLDR plural category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
	/// The `zero` category.
	Zero,
	/// The `one` category.
	One,
	/// The `two` category.
	Two,
	/// The `few` category.
	Few,
	/// The `many` category.
	Many,
	/// Any quantity not covered by another category.
	Other,
}

impl PluralCategory {
	/// Returns the ICU name of this category.
	pub const fn as_str(&self) -> &'static str {
		match self {
			Self::Zero => "zero",
			Self::One => "one",
			Self::Two => "two",
			Self::Few => "few",
			Self::Many => "many",
			Self::Other => "other",
		}
	}

	/// Recognizes an ICU plural category name.
	pub fn parse(name: &str) -> Option<Self> {
		Some(match name {
			"zero" => Self::Zero,
			"one" => Self::One,
			"two" => Self::Two,
			"few" => Self::Few,
			"many" => Self::Many,
			"other" => Self::Other,
			_ => return None,
		})
	}
}

/// The absolute quantity and its visible decimal components used by CLDR.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PluralOperands {
	/// The absolute numeric value.
	pub n: f64,
	/// The integer digits.
	pub i: u64,
	/// The number of visible fractional digits, including trailing zeroes.
	pub v: usize,
	/// The number of visible fractional digits, omitting trailing zeroes.
	pub w: usize,
	/// The visible fractional digits, including trailing zeroes, as an integer.
	pub f: u64,
	/// The visible fractional digits, omitting trailing zeroes, as an integer.
	pub t: u64,
}

impl PluralOperands {
	/// Reads an ordinary decimal number, preserving any trailing fractional
	/// zeroes.
	pub fn parse(input: &str) -> Option<Self> {
		let input = input.trim();
		let input = input.strip_prefix(['-', '+']).unwrap_or(input);
		let (integer, fraction) = input.split_once('.').unwrap_or((input, ""));
		if (integer.is_empty() && fraction.is_empty())
			|| !integer
				.bytes()
				.chain(fraction.bytes())
				.all(|byte| byte.is_ascii_digit())
		{
			return None;
		}
		let no_zeroes = fraction.trim_end_matches('0');
		Some(Self {
			n: input.parse().ok()?,
			i: digits(integer)?,
			v: fraction.len(),
			w: no_zeroes.len(),
			f: digits(fraction)?,
			t: digits(no_zeroes)?,
		})
	}
}

fn digits(value: &str) -> Option<u64> {
	if value.is_empty() {
		Some(0)
	} else {
		value.parse().ok()
	}
}

impl From<u64> for PluralOperands {
	fn from(i: u64) -> Self {
		Self { n: i as f64, i, v: 0, w: 0, f: 0, t: 0 }
	}
}

impl From<i64> for PluralOperands {
	fn from(value: i64) -> Self {
		Self::from(value.unsigned_abs())
	}
}

impl From<i32> for PluralOperands {
	fn from(value: i32) -> Self {
		Self::from(i64::from(value))
	}
}

impl From<u32> for PluralOperands {
	fn from(value: u32) -> Self {
		Self::from(u64::from(value))
	}
}

impl From<usize> for PluralOperands {
	fn from(value: usize) -> Self {
		Self::from(value as u64)
	}
}

impl From<f64> for PluralOperands {
	fn from(value: f64) -> Self {
		let n = value.abs();
		if n.fract() != 0.0
			&& n.is_finite()
			&& let Some(operands) = Self::parse(&n.to_string())
		{
			return operands;
		}
		Self { n, ..Self::from(n as u64) }
	}
}

// Rules from Unicode CLDR 49 (supplemental plurals and ordinals). A relation on
// `n` matches integer values only, irrespective of visible trailing zeroes.
// The operands represent ordinary numbers, so the compact-decimal exponent is
// 0.

/// Selects the CLDR cardinal plural category for a number.
pub fn cardinal(locale: &Locale, n: impl Into<PluralOperands>) -> PluralCategory {
	use PluralCategory::*;
	let PluralOperands { n, i, v, w, f, t } = n.into();
	if !n.is_finite() {
		return Other;
	}
	let whole = w == 0;
	let million = i != 0 && i.is_multiple_of(1_000_000) && v == 0;
	match locale.language() {
		"pt" if locale.region() == Some("PT") => {
			if i == 1 && v == 0 {
				One
			} else if million {
				Many
			} else {
				Other
			}
		},
		"af" | "an" | "asa" | "az" | "bal" | "bem" | "bez" | "bg" | "brx" | "ce" | "cgg" | "chr"
		| "ckb" | "dv" | "ee" | "el" | "eo" | "eu" | "fo" | "fur" | "gsw" | "ha" | "haw" | "hu"
		| "jgo" | "jmc" | "ka" | "kaj" | "kcg" | "kk" | "kkj" | "kl" | "ks" | "ksb" | "ku" | "ky"
		| "lb" | "lg" | "mas" | "mgo" | "ml" | "mn" | "mr" | "nah" | "nb" | "nd" | "ne" | "nn"
		| "nnh" | "no" | "nr" | "ny" | "nyn" | "om" | "or" | "os" | "pap" | "ps" | "rm" | "rof"
		| "rwk" | "saq" | "sd" | "sdh" | "seh" | "sn" | "so" | "sq" | "ss" | "ssy" | "st" | "syr"
		| "ta" | "te" | "teo" | "tig" | "tk" | "tn" | "tr" | "ts" | "ug" | "uz" | "ve" | "vo"
		| "vun" | "wae" | "xh" | "xog" => {
			if whole && i == 1 {
				One
			} else {
				Other
			}
		},
		"ak" | "bho" | "csw" | "guw" | "ln" | "mg" | "nso" | "pa" | "ti" | "wa" => {
			if whole && matches!(i, 0..=1) {
				One
			} else {
				Other
			}
		},
		"am" | "as" | "bn" | "doi" | "fa" | "gu" | "hi" | "kn" | "kok" | "pcm" | "tg" | "vi"
		| "zu" => {
			if i == 0 || whole && i == 1 {
				One
			} else {
				Other
			}
		},
		"ar" | "ars" => {
			if whole && i == 0 {
				Zero
			} else if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && matches!(i % 100, 3..=10) {
				Few
			} else if whole && matches!(i % 100, 11..=99) {
				Many
			} else {
				Other
			}
		},
		"ast" | "de" | "en" | "et" | "fi" | "fy" | "ia" | "ie" | "io" | "lij" | "nl" | "sc"
		| "sv" | "sw" | "ur" | "yi" => {
			if i == 1 && v == 0 {
				One
			} else {
				Other
			}
		},
		"be" => {
			if whole && i % 10 == 1 && i % 100 != 11 {
				One
			} else if whole && matches!(i % 10, 2..=4) && !matches!(i % 100, 12..=14) {
				Few
			} else if whole && (matches!(i % 10, 0 | 5..=9) || matches!(i % 100, 11..=14)) {
				Many
			} else {
				Other
			}
		},
		"blo" | "cv" | "ksh" => {
			if whole && i == 0 {
				Zero
			} else if whole && i == 1 {
				One
			} else {
				Other
			}
		},
		"br" => {
			if whole && i % 10 == 1 && !matches!(i % 100, 11 | 71 | 91) {
				One
			} else if whole && i % 10 == 2 && !matches!(i % 100, 12 | 72 | 92) {
				Two
			} else if whole
				&& matches!(i % 10, 3..=4 | 9)
				&& !matches!(i % 100, 10..=19 | 70..=79 | 90..=99)
			{
				Few
			} else if whole && i != 0 && i.is_multiple_of(1_000_000) {
				Many
			} else {
				Other
			}
		},
		"bs" | "hr" | "sh" | "sr" => {
			if v == 0 && i % 10 == 1 && i % 100 != 11 || f % 10 == 1 && f % 100 != 11 {
				One
			} else if v == 0 && matches!(i % 10, 2..=4) && !matches!(i % 100, 12..=14)
				|| matches!(f % 10, 2..=4) && !matches!(f % 100, 12..=14)
			{
				Few
			} else {
				Other
			}
		},
		"ca" | "gl" | "it" | "lld" | "scn" | "vec" => {
			if i == 1 && v == 0 {
				One
			} else if million {
				Many
			} else {
				Other
			}
		},
		"ceb" | "fil" | "tl" => {
			let last = if v == 0 { i % 10 } else { f % 10 };
			if matches!(last, 4 | 6 | 9) {
				Other
			} else {
				One
			}
		},
		"cs" | "sk" => {
			if i == 1 && v == 0 {
				One
			} else if matches!(i, 2..=4) && v == 0 {
				Few
			} else if v != 0 {
				Many
			} else {
				Other
			}
		},
		"cy" => {
			if whole && i == 0 {
				Zero
			} else if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && i == 3 {
				Few
			} else if whole && i == 6 {
				Many
			} else {
				Other
			}
		},
		"da" => {
			if whole && i == 1 || t != 0 && matches!(i, 0 | 1) {
				One
			} else {
				Other
			}
		},
		"dsb" | "hsb" => {
			if v == 0 && i % 100 == 1 || f % 100 == 1 {
				One
			} else if v == 0 && i % 100 == 2 || f % 100 == 2 {
				Two
			} else if v == 0 && matches!(i % 100, 3..=4) || matches!(f % 100, 3..=4) {
				Few
			} else {
				Other
			}
		},
		"es" => {
			if whole && i == 1 {
				One
			} else if million {
				Many
			} else {
				Other
			}
		},
		"ff" | "hy" | "kab" => {
			if matches!(i, 0 | 1) {
				One
			} else {
				Other
			}
		},
		"fr" | "pt" => {
			if matches!(i, 0..=1) {
				One
			} else if million {
				Many
			} else {
				Other
			}
		},
		"ga" => {
			if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && matches!(i, 3..=6) {
				Few
			} else if whole && matches!(i, 7..=10) {
				Many
			} else {
				Other
			}
		},
		"gd" => {
			if whole && matches!(i, 1 | 11) {
				One
			} else if whole && matches!(i, 2 | 12) {
				Two
			} else if whole && matches!(i, 3..=10 | 13..=19) {
				Few
			} else {
				Other
			}
		},
		"gv" => {
			if v == 0 && i % 10 == 1 {
				One
			} else if v == 0 && i % 10 == 2 {
				Two
			} else if v == 0 && matches!(i % 100, 0 | 20 | 40 | 60 | 80) {
				Few
			} else if v != 0 {
				Many
			} else {
				Other
			}
		},
		"he" | "iw" => {
			if i == 1 && v == 0 || i == 0 && v != 0 {
				One
			} else if i == 2 && v == 0 {
				Two
			} else {
				Other
			}
		},
		"is" => {
			if t == 0 && i % 10 == 1 && i % 100 != 11 || t % 10 == 1 && t % 100 != 11 {
				One
			} else {
				Other
			}
		},
		"iu" | "naq" | "sat" | "se" | "sma" | "smi" | "smj" | "smn" | "sms" => {
			if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else {
				Other
			}
		},
		"kw" => {
			if whole && i == 0 {
				Zero
			} else if whole && i == 1 {
				One
			} else if whole
				&& (matches!(i % 100, 2 | 22 | 42 | 62 | 82)
					|| i.is_multiple_of(1000)
						&& matches!(i % 100_000, 1000..=20_000 | 40_000 | 60_000 | 80_000)
					|| i % 1_000_000 == 100_000)
			{
				Two
			} else if whole && matches!(i % 100, 3 | 23 | 43 | 63 | 83) {
				Few
			} else if whole && matches!(i % 100, 1 | 21 | 41 | 61 | 81) {
				Many
			} else {
				Other
			}
		},
		"lag" => {
			if whole && i == 0 {
				Zero
			} else if matches!(i, 0 | 1) && (!whole || i != 0) {
				One
			} else {
				Other
			}
		},
		"lt" => {
			if whole && i % 10 == 1 && !matches!(i % 100, 11..=19) {
				One
			} else if whole && matches!(i % 10, 2..=9) && !matches!(i % 100, 11..=19) {
				Few
			} else if f != 0 {
				Many
			} else {
				Other
			}
		},
		"lv" | "prg" => {
			if whole && (i.is_multiple_of(10) || matches!(i % 100, 11..=19))
				|| v == 2 && matches!(f % 100, 11..=19)
			{
				Zero
			} else if whole && i % 10 == 1 && i % 100 != 11 || f % 10 == 1 && (v != 2 || f % 100 != 11)
			{
				One
			} else {
				Other
			}
		},
		"mk" => {
			if v == 0 && i % 10 == 1 && i % 100 != 11 || f % 10 == 1 && f % 100 != 11 {
				One
			} else {
				Other
			}
		},
		"mo" | "ro" => {
			if i == 1 && v == 0 {
				One
			} else if v != 0 || i == 0 || matches!(i % 100, 1..=19) {
				Few
			} else {
				Other
			}
		},
		"mt" => {
			if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && (i == 0 || matches!(i % 100, 3..=10)) {
				Few
			} else if whole && matches!(i % 100, 11..=19) {
				Many
			} else {
				Other
			}
		},
		"pl" => {
			if i == 1 && v == 0 {
				One
			} else if v == 0 && matches!(i % 10, 2..=4) && !matches!(i % 100, 12..=14) {
				Few
			} else if v == 0 && (matches!(i % 10, 0..=1 | 5..=9) || matches!(i % 100, 12..=14)) {
				Many
			} else {
				Other
			}
		},
		"ru" | "uk" => {
			if v == 0 && i % 10 == 1 && i % 100 != 11 {
				One
			} else if v == 0 && matches!(i % 10, 2..=4) && !matches!(i % 100, 12..=14) {
				Few
			} else if v == 0 && (matches!(i % 10, 0 | 5..=9) || matches!(i % 100, 11..=14)) {
				Many
			} else {
				Other
			}
		},
		"sgs" => {
			if whole && i % 10 == 1 && i % 100 != 11 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && matches!(i % 10, 2..=9) && !matches!(i % 100, 11..=19) {
				Few
			} else if f != 0 {
				Many
			} else {
				Other
			}
		},
		"shi" => {
			if i == 0 || whole && i == 1 {
				One
			} else if whole && matches!(i, 2..=10) {
				Few
			} else {
				Other
			}
		},
		"si" => {
			if whole && matches!(i, 0 | 1) || i == 0 && f == 1 {
				One
			} else {
				Other
			}
		},
		"sl" => {
			if v == 0 && i % 100 == 1 {
				One
			} else if v == 0 && i % 100 == 2 {
				Two
			} else if v != 0 || matches!(i % 100, 3..=4) {
				Few
			} else {
				Other
			}
		},
		"tzm" => {
			if whole && matches!(i, 0..=1 | 11..=99) {
				One
			} else {
				Other
			}
		},
		_ => Other,
	}
}

/// Selects the CLDR ordinal plural category for a number.
pub fn ordinal(locale: &Locale, n: impl Into<PluralOperands>) -> PluralCategory {
	use PluralCategory::*;
	let PluralOperands { n, i, w, .. } = n.into();
	if !n.is_finite() {
		return Other;
	}
	let whole = w == 0;
	match locale.language() {
		"af" => {
			if matches!(i % 100, 2..=19) {
				Few
			} else {
				Other
			}
		},
		"as" | "bn" => {
			if whole && matches!(i, 1 | 5 | 7 | 8 | 9 | 10) {
				One
			} else if whole && matches!(i, 2 | 3) {
				Two
			} else if whole && i == 4 {
				Few
			} else if whole && i == 6 {
				Many
			} else {
				Other
			}
		},
		"az" => {
			if matches!(i % 10, 1 | 2 | 5 | 7 | 8) || matches!(i % 100, 20 | 50 | 70 | 80) {
				One
			} else if matches!(i % 10, 3 | 4)
				|| matches!(i % 1000, 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900)
			{
				Few
			} else if i == 0 || i % 10 == 6 || matches!(i % 100, 40 | 60 | 90) {
				Many
			} else {
				Other
			}
		},
		"bal" | "fil" | "fr" | "ga" | "hy" | "lo" | "mo" | "ms" | "ro" | "tl" | "vi" => {
			if whole && i == 1 { One } else { Other }
		},
		"be" => {
			if whole && matches!(i % 10, 2 | 3) && !matches!(i % 100, 12 | 13) {
				Few
			} else {
				Other
			}
		},
		"bg" => {
			if i % 10 == 1 && i % 100 != 11 {
				One
			} else if i % 10 == 2 && i % 100 != 12 {
				Two
			} else if matches!(i % 10, 3 | 4) && !matches!(i % 100, 13 | 14) {
				Few
			} else {
				Other
			}
		},
		"blo" => {
			if i == 0 {
				Zero
			} else if i == 1 {
				One
			} else if matches!(i, 2..=6) {
				Few
			} else {
				Other
			}
		},
		"ca" => {
			if whole && matches!(i, 1 | 3) {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && i == 4 {
				Few
			} else {
				Other
			}
		},
		"cy" => {
			if whole && matches!(i, 0 | 7 | 8 | 9) {
				Zero
			} else if whole && i == 1 {
				One
			} else if whole && i == 2 {
				Two
			} else if whole && matches!(i, 3 | 4) {
				Few
			} else if whole && matches!(i, 5 | 6) {
				Many
			} else {
				Other
			}
		},
		"en" => {
			if whole && i % 10 == 1 && i % 100 != 11 {
				One
			} else if whole && i % 10 == 2 && i % 100 != 12 {
				Two
			} else if whole && i % 10 == 3 && i % 100 != 13 {
				Few
			} else {
				Other
			}
		},
		"es" => {
			if whole && matches!(i % 10, 1 | 3) && i % 100 != 11 {
				One
			} else {
				Other
			}
		},
		"gd" => {
			if whole && matches!(i, 1 | 11) {
				One
			} else if whole && matches!(i, 2 | 12) {
				Two
			} else if whole && matches!(i, 3 | 13) {
				Few
			} else {
				Other
			}
		},
		"gu" | "hi" => {
			if whole && i == 1 {
				One
			} else if whole && matches!(i, 2 | 3) {
				Two
			} else if whole && i == 4 {
				Few
			} else if whole && i == 6 {
				Many
			} else {
				Other
			}
		},
		"hu" => {
			if whole && matches!(i, 1 | 5) {
				One
			} else {
				Other
			}
		},
		"it" | "lld" | "sc" | "vec" => {
			if whole && matches!(i, 11 | 8 | 80 | 800) {
				Many
			} else {
				Other
			}
		},
		"ka" => {
			if i == 1 {
				One
			} else if i == 0 || matches!(i % 100, 2..=20 | 40 | 60 | 80) {
				Many
			} else {
				Other
			}
		},
		"kk" => {
			if whole && (matches!(i % 10, 6 | 9) || i != 0 && i.is_multiple_of(10)) {
				Many
			} else {
				Other
			}
		},
		"kok" | "mr" => {
			if whole && i == 1 {
				One
			} else if whole && matches!(i, 2 | 3) {
				Two
			} else if whole && i == 4 {
				Few
			} else {
				Other
			}
		},
		"kw" => {
			if whole && matches!(i % 100, 1..=4 | 21..=24 | 41..=44 | 61..=64 | 81..=84) {
				One
			} else if whole && i % 100 == 5 {
				Many
			} else {
				Other
			}
		},
		"lij" | "scn" => {
			if whole && matches!(i, 11 | 8 | 80..=89 | 800..=899) {
				Many
			} else {
				Other
			}
		},
		"mk" => {
			if i % 10 == 1 && i % 100 != 11 {
				One
			} else if i % 10 == 2 && i % 100 != 12 {
				Two
			} else if matches!(i % 10, 7 | 8) && !matches!(i % 100, 17 | 18) {
				Many
			} else {
				Other
			}
		},
		"ne" => {
			if whole && matches!(i, 1..=4) {
				One
			} else {
				Other
			}
		},
		"or" => {
			if whole && matches!(i, 1 | 5 | 7..=9) {
				One
			} else if whole && matches!(i, 2 | 3) {
				Two
			} else if whole && i == 4 {
				Few
			} else if whole && i == 6 {
				Many
			} else {
				Other
			}
		},
		"sq" => {
			if whole && i == 1 {
				One
			} else if whole && i % 10 == 4 && i % 100 != 14 {
				Many
			} else {
				Other
			}
		},
		"sv" => {
			if whole && matches!(i % 10, 1 | 2) && !matches!(i % 100, 11 | 12) {
				One
			} else {
				Other
			}
		},
		"tk" => {
			if whole && (matches!(i % 10, 6 | 9) || i == 10) {
				Few
			} else {
				Other
			}
		},
		"uk" => {
			if whole && i % 10 == 3 && i % 100 != 13 {
				Few
			} else {
				Other
			}
		},
		_ => Other,
	}
}

#[cfg(test)]
mod tests {
	use super::{PluralCategory::*, *};

	#[test]
	fn preserves_visible_fraction_digits_and_min_integer() {
		let o = PluralOperands::parse("-123.04500").unwrap();
		assert_eq!(o, PluralOperands { n: 123.045, i: 123, v: 5, w: 3, f: 4500, t: 45 });
		assert_eq!(PluralOperands::from(i64::MIN).i, 1 << 63);
		assert_eq!(PluralOperands::from(1.5).v, 1);
		assert!(PluralOperands::parse("1.2.3").is_none());
	}

	#[test]
	fn cardinal_categories_include_decimal_and_regional_rules() {
		for (tag, samples) in [
			("en", &[("1", One), ("1.0", Other), ("2", Other)][..]),
			("fr", &[("0", One), ("1.8", One), ("2", Other), ("1000000", Many)]),
			("pt-PT", &[("0", Other), ("1", One), ("1.0", Other)]),
			("ru", &[("1", One), ("22", Few), ("11", Many), ("0", Many), ("1.0", Other)]),
			("pl", &[("1", One), ("22", Few), ("21", Many), ("12", Many), ("1.1", Other)]),
			("ar", &[("0", Zero), ("1", One), ("2", Two), ("3", Few), ("11", Many), ("2.1", Other)]),
			("ja", &[("0", Other), ("1", Other), ("1000000", Other)]),
			("cs", &[("1", One), ("4", Few), ("1.0", Many), ("5", Other)]),
			("he", &[("1", One), ("2", Two), ("0.1", One), ("10", Other)]),
			("sl", &[("101", One), ("2", Two), ("104", Few), ("1.0", Few), ("10", Other)]),
			("sr", &[("1.1", One), ("1.2", Few), ("1.0", Other)]),
			("lv", &[("11", Zero), ("1", One), ("0.11", Zero), ("0.1", One)]),
		] {
			let locale = Locale::parse(tag).unwrap();
			for &(value, category) in samples {
				assert_eq!(
					cardinal(&locale, PluralOperands::parse(value).unwrap()),
					category,
					"{tag}, {value}"
				);
			}
		}
		assert_eq!(cardinal(&Locale::EN, f64::INFINITY), Other);
	}

	#[test]
	fn ordinal_categories_follow_locale_specific_rules() {
		for (tag, samples) in [
			(
				"en",
				&[(1, One), (2, Two), (3, Few), (4, Other), (11, Other), (22, Two), (113, Other)][..],
			),
			("fr", &[(1, One), (2, Other)]),
			("es", &[(1, One), (3, One), (11, Other)]),
			("it", &[(8, Many), (11, Many), (800, Many), (1, Other)]),
			("cy", &[(0, Zero), (5, Many), (2, Two), (4, Few), (10, Other)]),
			("uk", &[(3, Few), (13, Other)]),
			("de", &[(1, Other)]),
			("ru", &[(1, Other)]),
			("pl", &[(1, Other)]),
			("ar", &[(1, Other)]),
			("ja", &[(1, Other)]),
		] {
			let locale = Locale::parse(tag).unwrap();
			for &(value, category) in samples {
				assert_eq!(ordinal(&locale, value), category, "{tag}, {value}");
			}
		}
		assert_eq!(ordinal(&Locale::EN, 1.1), Other);
	}
}
