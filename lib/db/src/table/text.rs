//! The text SQLite gets for values it has no type for: dates and times in
//! the ISO 8601 forms SQLite's date functions read, UUIDs, and JSON for
//! nested values (lists, structs, maps, unions, intervals) that the `json_*`
//! functions take apart.
//!
//! Dates and timestamps keep a fixed width while the year is 0 to 9999, so
//! within one column their text sorts in time order (what pruning and
//! served sorts rely on, see [`crate::table::cell::Order::Years`]); other
//! years get a sign (`-0044-03-15`, `+10000-01-01`).

use std::fmt::NumBuffer;

use arrow_array::{Array, cast::AsArray, types::*};
use arrow_schema::{DataType, IntervalUnit, TimeUnit};

/// Appends `days` since 1970-01-01 as `YYYY-MM-DD`.
pub fn date(days: i64, out: &mut String) {
	let (year, month, day) = civil(days);
	if (0..=9999).contains(&year) {
		digits(out, year as u64, 4);
	} else {
		out.push(if year < 0 { '-' } else { '+' });
		digits(out, year.unsigned_abs(), 4);
	}
	out.push('-');
	digits(out, month, 2);
	out.push('-');
	digits(out, day, 2);
}

/// Appends a timestamp as `YYYY-MM-DD HH:MM:SS`, with as many fraction
/// digits as `unit` has and `Z` when it is an instant (`zoned`, stored as
/// UTC).
pub fn timestamp(value: i64, unit: TimeUnit, zoned: bool, out: &mut String) {
	let (per_second, places) = scale(unit);
	let seconds = value.div_euclid(per_second);
	date(seconds.div_euclid(86_400), out);
	out.push(' ');
	clock(seconds.rem_euclid(86_400) as u64, value.rem_euclid(per_second) as u64, places, out);
	if zoned {
		out.push('Z');
	}
}

/// Appends a time of day as `HH:MM:SS`, with as many fraction digits as
/// `unit` has.
pub fn time(value: i64, unit: TimeUnit, out: &mut String) {
	let (per_second, places) = scale(unit);
	let value = value.max(0);
	clock((value / per_second) as u64, (value % per_second) as u64, places, out);
}

/// Appends 16 bytes as a lowercase hyphenated UUID.
pub fn uuid(bytes: &[u8], out: &mut String) {
	for (i, byte) in bytes.iter().enumerate() {
		if matches!(i, 4 | 6 | 8 | 10) {
			out.push('-');
		}
		hex(*byte, out);
	}
}

/// Appends `unscaled × 10^-scale` exactly, as a JSON number.
pub fn decimal(unscaled: &str, scale: i8, out: &mut String) {
	let (sign, magnitude) = unscaled
		.strip_prefix('-')
		.map_or(("", unscaled), |m| ("-", m));
	out.push_str(sign);
	if scale <= 0 {
		out.push_str(magnitude);
		if magnitude != "0" {
			out.extend(std::iter::repeat_n('0', usize::from(scale.unsigned_abs())));
		}
		return;
	}
	let scale = usize::from(scale.unsigned_abs());
	if magnitude.len() <= scale {
		out.push_str("0.");
		out.extend(std::iter::repeat_n('0', scale - magnitude.len()));
		out.push_str(magnitude);
	} else {
		let (whole, fraction) = magnitude.split_at(magnitude.len() - scale);
		out.push_str(whole);
		out.push('.');
		out.push_str(fraction);
	}
}

/// Appends row `row` of `array` as JSON.
///
/// Dates, times and timestamps are strings in the forms above, binary
/// values lowercase hex strings, decimals exact numbers, non-finite floats
/// `null`; map keys become strings.
pub fn json(array: &dyn Array, row: usize, out: &mut String) {
	use DataType as T;
	if array.is_null(row) {
		out.push_str("null");
		return;
	}
	match array.data_type() {
		T::Null => out.push_str("null"),
		T::Boolean => out.push_str(if array.as_boolean().value(row) {
			"true"
		} else {
			"false"
		}),
		T::Int8 => int(out, array.as_primitive::<Int8Type>().value(row)),
		T::Int16 => int(out, array.as_primitive::<Int16Type>().value(row)),
		T::Int32 => int(out, array.as_primitive::<Int32Type>().value(row)),
		T::Int64 => int(out, array.as_primitive::<Int64Type>().value(row)),
		T::UInt8 => int(out, array.as_primitive::<UInt8Type>().value(row)),
		T::UInt16 => int(out, array.as_primitive::<UInt16Type>().value(row)),
		T::UInt32 => int(out, array.as_primitive::<UInt32Type>().value(row)),
		T::UInt64 => uint(out, array.as_primitive::<UInt64Type>().value(row)),
		T::Float16 => float(out, array.as_primitive::<Float16Type>().value(row).to_f64()),
		T::Float32 => float(out, f64::from(array.as_primitive::<Float32Type>().value(row))),
		T::Float64 => float(out, array.as_primitive::<Float64Type>().value(row)),
		T::Decimal32(_, s) => {
			decimal(&array.as_primitive::<Decimal32Type>().value(row).to_string(), *s, out);
		},
		T::Decimal64(_, s) => {
			decimal(&array.as_primitive::<Decimal64Type>().value(row).to_string(), *s, out);
		},
		T::Decimal128(_, s) => {
			decimal(
				&array
					.as_primitive::<Decimal128Type>()
					.value(row)
					.to_string(),
				*s,
				out,
			);
		},
		T::Decimal256(_, s) => {
			decimal(
				&array
					.as_primitive::<Decimal256Type>()
					.value(row)
					.to_string(),
				*s,
				out,
			);
		},
		T::Utf8 => string(out, array.as_string::<i32>().value(row)),
		T::LargeUtf8 => string(out, array.as_string::<i64>().value(row)),
		T::Utf8View => string(out, array.as_string_view().value(row)),
		T::Binary => bytes(out, array.as_binary::<i32>().value(row)),
		T::LargeBinary => bytes(out, array.as_binary::<i64>().value(row)),
		T::BinaryView => bytes(out, array.as_binary_view().value(row)),
		T::FixedSizeBinary(_) => bytes(out, array.as_fixed_size_binary().value(row)),
		T::Date32 => {
			quoted(out, |o| date(i64::from(array.as_primitive::<Date32Type>().value(row)), o));
		},
		T::Date64 => quoted(out, |o| {
			date(
				array
					.as_primitive::<Date64Type>()
					.value(row)
					.div_euclid(86_400_000),
				o,
			);
		}),
		T::Timestamp(unit, zone) => {
			let value = timestamp_value(array, *unit, row);
			quoted(out, |o| timestamp(value, *unit, zone.is_some(), o));
		},
		T::Time32(unit) | T::Time64(unit) => {
			let value = time_value(array, *unit, row);
			quoted(out, |o| time(value, *unit, o));
		},
		T::Duration(unit) => int(out, duration_value(array, *unit, row)),
		T::Interval(unit) => interval(array, *unit, row, out),
		T::List(_) => {
			let list = array.as_list::<i32>();
			let offsets = list.value_offsets();
			items(list.values().as_ref(), offsets[row] as usize..offsets[row + 1] as usize, out);
		},
		T::LargeList(_) => {
			let list = array.as_list::<i64>();
			let offsets = list.value_offsets();
			items(list.values().as_ref(), offsets[row] as usize..offsets[row + 1] as usize, out);
		},
		T::FixedSizeList(_, len) => {
			let len = *len as usize;
			items(array.as_fixed_size_list().values().as_ref(), row * len..(row + 1) * len, out);
		},
		T::Struct(fields) => {
			let columns = array.as_struct().columns();
			out.push('{');
			for (i, (field, column)) in fields.iter().zip(columns).enumerate() {
				if i > 0 {
					out.push(',');
				}
				string(out, field.name());
				out.push(':');
				json(column.as_ref(), row, out);
			}
			out.push('}');
		},
		T::Map(..) => {
			let map = array.as_map();
			let offsets = map.value_offsets();
			let (keys, values) = (map.keys(), map.values());
			out.push('{');
			for (n, i) in (offsets[row] as usize..offsets[row + 1] as usize).enumerate() {
				if n > 0 {
					out.push(',');
				}
				key(keys.as_ref(), i, out);
				out.push(':');
				json(values.as_ref(), i, out);
			}
			out.push('}');
		},
		T::Dictionary(..) => match crate::table::cell::dictionary_key(array, row) {
			Some((values, key)) => json(values, key, out),
			None => out.push_str("null"),
		},
		// Types a Parquet file doesn't decode to (unions, list views,
		// run-end encoding).
		_ => out.push_str("null"),
	}
}

/// A timestamp array's raw value at `row`.
pub fn timestamp_value(array: &dyn Array, unit: TimeUnit, row: usize) -> i64 {
	match unit {
		TimeUnit::Second => array.as_primitive::<TimestampSecondType>().value(row),
		TimeUnit::Millisecond => array.as_primitive::<TimestampMillisecondType>().value(row),
		TimeUnit::Microsecond => array.as_primitive::<TimestampMicrosecondType>().value(row),
		TimeUnit::Nanosecond => array.as_primitive::<TimestampNanosecondType>().value(row),
	}
}

/// A `Time32`/`Time64` array's raw value at `row`.
pub fn time_value(array: &dyn Array, unit: TimeUnit, row: usize) -> i64 {
	match unit {
		TimeUnit::Second => i64::from(array.as_primitive::<Time32SecondType>().value(row)),
		TimeUnit::Millisecond => i64::from(array.as_primitive::<Time32MillisecondType>().value(row)),
		TimeUnit::Microsecond => array.as_primitive::<Time64MicrosecondType>().value(row),
		TimeUnit::Nanosecond => array.as_primitive::<Time64NanosecondType>().value(row),
	}
}

/// A duration array's raw value at `row`.
pub fn duration_value(array: &dyn Array, unit: TimeUnit, row: usize) -> i64 {
	match unit {
		TimeUnit::Second => array.as_primitive::<DurationSecondType>().value(row),
		TimeUnit::Millisecond => array.as_primitive::<DurationMillisecondType>().value(row),
		TimeUnit::Microsecond => array.as_primitive::<DurationMicrosecondType>().value(row),
		TimeUnit::Nanosecond => array.as_primitive::<DurationNanosecondType>().value(row),
	}
}

/// Ticks per second and fraction digits of `unit`.
const fn scale(unit: TimeUnit) -> (i64, usize) {
	match unit {
		TimeUnit::Second => (1, 0),
		TimeUnit::Millisecond => (1_000, 3),
		TimeUnit::Microsecond => (1_000_000, 6),
		TimeUnit::Nanosecond => (1_000_000_000, 9),
	}
}

/// `HH:MM:SS` from seconds, then `fraction` in `places` digits after a dot.
fn clock(seconds: u64, fraction: u64, places: usize, out: &mut String) {
	digits(out, seconds / 3600, 2);
	out.push(':');
	digits(out, seconds / 60 % 60, 2);
	out.push(':');
	digits(out, seconds % 60, 2);
	if places > 0 {
		out.push('.');
		digits(out, fraction, places);
	}
}

/// The proleptic Gregorian `(year, month, day)` of `days` since 1970-01-01
/// (Howard Hinnant's `civil_from_days`).
const fn civil(days: i64) -> (i64, u64, u64) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = (doy - (153 * mp + 2) / 5 + 1) as u64;
	let month = if mp < 10 { mp + 3 } else { mp - 9 } as u64;
	(yoe + era * 400 + (month <= 2) as i64, month, day)
}

/// Appends `value` in decimal, zero-padded to `width` digits.
fn digits(out: &mut String, value: u64, width: usize) {
	let mut buf = NumBuffer::new();
	let text = value.format_into(&mut buf);
	out.extend(std::iter::repeat_n('0', width.saturating_sub(text.len())));
	out.push_str(text);
}

fn hex(byte: u8, out: &mut String) {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	out.push(char::from(HEX[usize::from(byte >> 4)]));
	out.push(char::from(HEX[usize::from(byte & 0xf)]));
}

fn int(out: &mut String, value: impl Into<i64>) {
	let value: i64 = value.into();
	out.push_str(value.format_into(&mut NumBuffer::new()));
}

fn uint(out: &mut String, value: u64) {
	out.push_str(value.format_into(&mut NumBuffer::new()));
}

/// A JSON number, `null` when not finite. `Debug` keeps exponents short
/// (`1e300`) and is shortest round-trip, like `Display`.
fn float(out: &mut String, value: f64) {
	use std::fmt::Write as _;
	if value.is_finite() {
		let _ = write!(out, "{value:?}");
	} else {
		out.push_str("null");
	}
}

/// A JSON string.
pub fn string(out: &mut String, text: &str) {
	out.push('"');
	for c in text.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			'\u{08}' => out.push_str("\\b"),
			'\u{0c}' => out.push_str("\\f"),
			c if c < ' ' => {
				out.push_str("\\u00");
				hex(c as u8, out);
			},
			c => out.push(c),
		}
	}
	out.push('"');
}

fn bytes(out: &mut String, bytes: &[u8]) {
	out.push('"');
	for byte in bytes {
		hex(*byte, out);
	}
	out.push('"');
}

fn quoted(out: &mut String, write: impl FnOnce(&mut String)) {
	out.push('"');
	write(out);
	out.push('"');
}

fn items(values: &dyn Array, range: std::ops::Range<usize>, out: &mut String) {
	out.push('[');
	for (n, i) in range.enumerate() {
		if n > 0 {
			out.push(',');
		}
		json(values, i, out);
	}
	out.push(']');
}

/// A map key as a JSON string: keys that are strings as they are, others
/// as the string of their JSON.
fn key(keys: &dyn Array, i: usize, out: &mut String) {
	let mut text = String::new();
	json(keys, i, &mut text);
	if text.starts_with('"') {
		out.push_str(&text);
	} else {
		string(out, &text);
	}
}

fn interval(array: &dyn Array, unit: IntervalUnit, row: usize, out: &mut String) {
	use std::fmt::Write as _;
	let _ = match unit {
		IntervalUnit::YearMonth => {
			write!(out, r#"{{"months":{}}}"#, array.as_primitive::<IntervalYearMonthType>().value(row))
		},
		IntervalUnit::DayTime => {
			let v = array.as_primitive::<IntervalDayTimeType>().value(row);
			write!(out, r#"{{"days":{},"milliseconds":{}}}"#, v.days, v.milliseconds)
		},
		IntervalUnit::MonthDayNano => {
			let v = array.as_primitive::<IntervalMonthDayNanoType>().value(row);
			write!(
				out,
				r#"{{"months":{},"days":{},"nanoseconds":{}}}"#,
				v.months, v.days, v.nanoseconds
			)
		},
	};
}

#[cfg(test)]
mod tests {
	use super::*;

	fn with(f: impl FnOnce(&mut String)) -> String {
		let mut s = String::new();
		f(&mut s);
		s
	}

	#[test]
	fn dates_cross_eras_and_leap_days() {
		assert_eq!(with(|o| date(0, o)), "1970-01-01");
		assert_eq!(with(|o| date(-1, o)), "1969-12-31");
		assert_eq!(with(|o| date(11_016, o)), "2000-02-29");
		assert_eq!(with(|o| date(-719_528, o)), "0000-01-01");
		assert_eq!(with(|o| date(-719_529, o)), "-0001-12-31");
		assert_eq!(with(|o| date(2_932_897, o)), "+10000-01-01");
	}

	#[test]
	fn timestamps_keep_their_unit_width_before_the_epoch() {
		let ms = TimeUnit::Millisecond;
		assert_eq!(with(|o| timestamp(-1, ms, false, o)), "1969-12-31 23:59:59.999");
		assert_eq!(
			with(|o| timestamp(1_700_000_000_000_001, TimeUnit::Microsecond, true, o)),
			"2023-11-14 22:13:20.000001Z"
		);
		assert_eq!(with(|o| time(45_296_789, ms, o)), "12:34:56.789");
	}

	#[test]
	fn decimals_place_the_point_exactly() {
		assert_eq!(with(|o| decimal("12345", 2, o)), "123.45");
		assert_eq!(with(|o| decimal("-5", 3, o)), "-0.005");
		assert_eq!(with(|o| decimal("7", -2, o)), "700");
		assert_eq!(with(|o| decimal("0", -2, o)), "0");
	}

	#[test]
	fn json_strings_escape_controls() {
		assert_eq!(with(|o| string(o, "a\"b\\\n\u{1}")), r#""a\"b\\\n\u0001""#);
	}
}
