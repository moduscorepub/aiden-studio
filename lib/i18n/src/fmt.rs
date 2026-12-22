//! Locale-aware formatting for numbers and lists.

use crate::Locale;

/// Punctuation for localized decimal numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NumberSeparators {
	/// The decimal mark.
	pub decimal: char,
	/// The grouping mark, or `None` to disable digit grouping.
	pub group:   Option<char>,
}

/// Returns the decimal and grouping marks for a locale.
pub fn separators(locale: &Locale) -> NumberSeparators {
	if let Some(separators) = crate::state::separators_for(locale) {
		return separators;
	}
	let (decimal, group) = match (locale.language(), locale.region()) {
		("ar" | "fa" | "ps", _) => ('٫', '٬'),
		("de" | "it" | "fr", Some("CH")) => ('.', '’'),
		("fr", _) => (',', '\u{202f}'),
		(
			"be" | "bg" | "cs" | "et" | "fi" | "hu" | "kk" | "lt" | "lv" | "nb" | "nn" | "no" | "pl"
			| "ru" | "sk" | "sv" | "uk",
			_,
		)
		| ("pt", Some("PT")) => (',', '\u{00a0}'),
		(
			"da" | "de" | "el" | "hr" | "id" | "is" | "it" | "nl" | "pt" | "ro" | "sl" | "sr" | "tr"
			| "vi",
			_,
		)
		| ("es", None | Some("AR" | "BO" | "CL" | "CO" | "EC" | "ES" | "PY" | "UY")) => (',', '.'),
		_ => ('.', ','),
	};
	NumberSeparators { decimal, group: Some(group) }
}

/// Formats a signed integer, including digit grouping.
pub fn format_int(locale: &Locale, n: i64) -> String {
	format_unsigned(locale, n.unsigned_abs(), n < 0)
}

/// Formats an unsigned integer, including digit grouping.
pub fn format_uint(locale: &Locale, n: u64) -> String {
	format_unsigned(locale, n, false)
}

fn format_unsigned(locale: &Locale, mut n: u64, negative: bool) -> String {
	let mut buffer = [0; 20];
	let mut start = buffer.len();
	loop {
		start -= 1;
		buffer[start] = b'0' + (n % 10) as u8;
		n /= 10;
		if n == 0 {
			break;
		}
	}
	localize_number(locale, &buffer[start..], &[], negative)
}

/// Formats a decimal number with the given precision, or its shortest
/// representation.
pub fn format_float(locale: &Locale, n: f64, decimals: Option<usize>) -> String {
	if !n.is_finite() {
		return match n {
			f64::INFINITY => "∞".to_owned(),
			f64::NEG_INFINITY => "−∞".to_owned(),
			_ => "NaN".to_owned(),
		};
	}
	let negative = n.is_sign_negative();
	let n = n.abs();
	let ascii = decimals.map_or_else(|| n.to_string(), |precision| format!("{n:.precision$}"));
	let (integer, fraction) = ascii.split_once('.').unwrap_or((&ascii, ""));
	localize_number(locale, integer.as_bytes(), fraction.as_bytes(), negative)
}

/// Formats a ratio as a percentage, such that `0.5` becomes `50%` in English.
/// With no explicit precision, up to two decimal places are shown.
pub fn format_percent(locale: &Locale, ratio: f64, decimals: Option<usize>) -> String {
	let scaled = ratio * 100.0;
	let mut output = if let Some(precision) = decimals {
		format_float(locale, scaled, Some(precision))
	} else if scaled.is_finite() {
		let ascii = format!("{:.2}", scaled.abs());
		let (integer, fraction) = ascii.split_once('.').unwrap_or((&ascii, ""));
		localize_number(
			locale,
			integer.as_bytes(),
			fraction.trim_end_matches('0').as_bytes(),
			scaled.is_sign_negative(),
		)
	} else {
		format_float(locale, scaled, None)
	};
	match locale.language() {
		"ar" => output.push_str("٪\u{061c}"),
		"fa" | "ps" => output.push('٪'),
		"tr" => output.insert(0, '%'),
		"cs" | "de" | "fi" | "fr" | "nb" | "nn" | "no" | "pl" | "ru" | "sk" | "sv" | "uk" => {
			output.push_str("\u{00a0}%");
		},
		_ => output.push('%'),
	}
	output
}

/// Formats bytes using IEC binary units (`KiB`, `MiB`, and so on).
pub fn format_bytes(locale: &Locale, bytes: u64) -> String {
	const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
	let mut factor = 1_u64;
	let mut unit = 0;
	while unit + 1 < UNITS.len() && bytes / factor >= 1024 {
		factor *= 1024;
		unit += 1;
	}
	let mut output = if unit == 0 {
		format_uint(locale, bytes)
	} else {
		let mut tenths =
			((u128::from(bytes) * 10 + u128::from(factor / 2)) / u128::from(factor)) as u64;
		if tenths == 10_240 && unit + 1 < UNITS.len() {
			tenths = 10;
			unit += 1;
		}
		if tenths.is_multiple_of(10) {
			format_uint(locale, tenths / 10)
		} else {
			format_float(locale, tenths as f64 / 10.0, Some(1))
		}
	};
	output.push(' ');
	output.push_str(UNITS[unit]);
	output
}

fn localize_number(locale: &Locale, integer: &[u8], fraction: &[u8], negative: bool) -> String {
	let NumberSeparators { decimal, group } = separators(locale);
	let digits = match locale.language() {
		"ar" => '٠',
		"fa" | "ps" => '۰',
		"bn" => '০',
		_ => '0',
	};
	let secondary =
		if locale.region() == Some("IN") || matches!(locale.language(), "as" | "bn" | "hi") {
			2
		} else {
			3
		};
	let group_count = group.map_or(0, |_| {
		(integer.len().saturating_sub(4) / secondary) + usize::from(integer.len() > 3)
	});
	let mut output = String::with_capacity(
		(integer.len() + fraction.len()) * digits.len_utf8()
			+ group_count * group.map_or(0, char::len_utf8)
			+ usize::from(!fraction.is_empty()) * decimal.len_utf8()
			+ usize::from(negative),
	);
	if negative {
		output.push('-');
	}
	let digit =
		|byte: u8| char::from_u32(u32::from(digits) + u32::from(byte - b'0')).unwrap_or(digits);
	for (index, &byte) in integer.iter().enumerate() {
		let remaining = integer.len() - index;
		if index > 0
			&& remaining >= 3
			&& (remaining - 3).is_multiple_of(secondary)
			&& let Some(group) = group
		{
			output.push(group);
		}
		output.push(digit(byte));
	}
	if !fraction.is_empty() {
		output.push(decimal);
		output.extend(fraction.iter().copied().map(digit));
	}
	output
}

/// The relationship between items in a localized list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListStyle {
	/// A conjunction such as `a and b`.
	And,
	/// A disjunction such as `a or b`.
	Or,
	/// A list of quantities or units, without a conjunction.
	Unit,
}

/// Joins display strings using the locale's list punctuation and conjunctions.
pub fn format_list<S: AsRef<str>>(locale: &Locale, items: &[S], style: ListStyle) -> String {
	let Some((first, rest)) = items.split_first() else {
		return String::new();
	};
	let Some((last, middle)) = rest.split_last() else {
		return first.as_ref().to_owned();
	};
	let (separator, and, or, serial_comma) = match locale.language() {
		"ar" => ("، ", " و", " أو ", false),
		"bg" => (", ", " и ", " или ", false),
		"bn" => (", ", " এবং ", " অথবা ", false),
		"cs" => (", ", " a ", " nebo ", false),
		"da" | "nb" | "nn" | "no" => (", ", " og ", " eller ", false),
		"de" => (", ", " und ", " oder ", false),
		"el" => (", ", " και ", " ή ", false),
		"es" => (", ", " y ", " o ", false),
		"et" => (", ", " ja ", " või ", false),
		"fa" => ("، ", " و ", " یا ", false),
		"fi" => (", ", " ja ", " tai ", false),
		"fil" => (", ", " at ", " o ", false),
		"fr" => (", ", " et ", " ou ", false),
		"he" => (", ", " ו", " או ", false),
		"hi" => (", ", " और ", " या ", false),
		"hr" => (", ", " i ", " ili ", false),
		"hu" => (", ", " és ", " vagy ", false),
		"id" => (", ", " dan ", " atau ", true),
		"it" => (", ", " e ", " o ", false),
		"ja" => ("、", "、", "、または", false),
		"kk" => (", ", " және ", " немесе ", false),
		"ko" => (", ", " 및 ", " 또는 ", false),
		"lt" => (", ", " ir ", " arba ", false),
		"ms" => (", ", " dan ", " atau ", false),
		"nl" => (", ", " en ", " of ", false),
		"pl" => (", ", " i ", " lub ", false),
		"pt" => (", ", " e ", " ou ", false),
		"ro" => (", ", " și ", " sau ", false),
		"ru" => (", ", " и ", " или ", false),
		"si" => (", ", " සහ ", " හෝ ", false),
		"sk" => (", ", " a ", " alebo ", false),
		"sr" => (", ", " и ", " или ", false),
		"sv" => (", ", " och ", " eller ", false),
		"th" => (" ", "และ", " หรือ ", false),
		"tr" => (", ", " ve ", " veya ", false),
		"uk" => (", ", " і ", " або ", false),
		"ur" => ("، ", " اور ", " یا ", false),
		"vi" => (", ", " và ", " hoặc ", false),
		"zh" => ("、", "和", "或", false),
		_ => (", ", " and ", " or ", locale.region() != Some("GB")),
	};
	let end = match style {
		ListStyle::And => and,
		ListStyle::Or => or,
		ListStyle::Unit => separator,
	};
	let comma = serial_comma && !middle.is_empty() && style != ListStyle::Unit;
	let mut output = String::with_capacity(
		items.iter().map(|item| item.as_ref().len()).sum::<usize>()
			+ middle.len() * separator.len()
			+ end.len()
			+ usize::from(comma),
	);
	output.push_str(first.as_ref());
	for item in middle {
		output.push_str(separator);
		output.push_str(item.as_ref());
	}
	if comma {
		output.push(',');
	}
	output.push_str(end);
	output.push_str(last.as_ref());
	output
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn localizes_numbers_and_units() {
		for (tag, integer, decimal, percent, bytes) in [
			("en", "1,234,567", "-1,234.50", "12.5%", "1.5 KiB"),
			("de", "1.234.567", "-1.234,50", "12,5\u{a0}%", "1,5 KiB"),
			("fr", "1\u{202f}234\u{202f}567", "-1\u{202f}234,50", "12,5\u{a0}%", "1,5 KiB"),
			("ja", "1,234,567", "-1,234.50", "12.5%", "1.5 KiB"),
			("ar", "١٬٢٣٤٬٥٦٧", "-١٬٢٣٤٫٥٠", "١٢٫٥٪\u{61c}", "١٫٥ KiB"),
		] {
			let locale = Locale::parse(tag).unwrap();
			assert_eq!(format_uint(&locale, 1_234_567), integer);
			assert_eq!(format_float(&locale, -1_234.5, Some(2)), decimal);
			assert_eq!(format_percent(&locale, 0.125, None), percent);
			assert_eq!(format_bytes(&locale, 1536), bytes);
		}
		assert_eq!(format_int(&Locale::EN, i64::MIN), "-9,223,372,036,854,775,808");
		assert_eq!(format_uint(&Locale::EN, u64::MAX), "18,446,744,073,709,551,615");
		assert_eq!(format_uint(&Locale::parse("hi-IN").unwrap(), 1_234_567), "12,34,567");
		assert_eq!(format_bytes(&Locale::EN, 1024 * 1024 - 1), "1 MiB");
	}

	#[test]
	fn joins_localized_lists() {
		for (tag, and, or) in [
			("en", "a, b, and c", "a or b"),
			("de", "a, b und c", "a oder b"),
			("fr", "a, b et c", "a ou b"),
			("ja", "a、b、c", "a、またはb"),
			("ar", "a، b وc", "a أو b"),
			("bn", "a, b এবং c", "a অথবা b"),
			("sr", "a, b и c", "a или b"),
			("ur", "a، b اور c", "a یا b"),
		] {
			let locale = Locale::parse(tag).unwrap();
			assert_eq!(format_list(&locale, &["a", "b", "c"], ListStyle::And), and);
			assert_eq!(format_list(&locale, &["a", "b"], ListStyle::Or), or);
		}
		assert_eq!(format_list(&Locale::EN, &["a", "b", "c"], ListStyle::Unit), "a, b, c");
		assert_eq!(format_list(&Locale::EN, &["a"], ListStyle::And), "a");
		assert_eq!(format_list::<&str>(&Locale::EN, &[], ListStyle::Or), "");
	}
}
