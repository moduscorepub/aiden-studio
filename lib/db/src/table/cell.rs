//! What a Parquet column becomes in SQLite: each cell's value, the column's
//! declared type, and whether Arrow's order of its values is SQLite's.
//!
//! | Arrow type | SQLite value | Declared type |
//! |---|---|---|
//! | Boolean | 0 or 1 | `BOOLEAN` |
//! | `Int8` … `Int64`, `UInt8` … `UInt32` | integer | `TINYINT` … `BIGINT`, `UTINYINT` … `UINTEGER` |
//! | `UInt64` | integer, real above `i64::MAX` | `UBIGINT` |
//! | `Float16`, `Float32`, `Float64` | real | `FLOAT16`, `FLOAT`, `DOUBLE` |
//! | Decimal | integer for whole numbers that fit, else real | `DECIMAL(p,s)` |
//! | `Utf8` (any layout) | text | `TEXT` |
//! | Binary, `FixedSizeBinary` | blob | `BLOB` |
//! | `FixedSizeBinary(16)` marked `arrow.uuid` | text | `UUID` |
//! | `Date32`, `Date64` | text `YYYY-MM-DD` | `DATE` |
//! | Timestamp | text `YYYY-MM-DD HH:MM:SS[.fff…][Z]` | `TIMESTAMP`, `TIMESTAMPTZ` |
//! | `Time32`, `Time64` | text `HH:MM:SS[.fff…]` | `TIME` |
//! | Duration | integer in its unit | `DURATION_S` … `DURATION_NS` |
//! | Dictionary | as its values | as its values |
//! | List, Struct, Map, Interval | JSON text | `JSON` |
//!
//! Dates and times are text in the forms SQLite's date functions read
//! ([`crate::table::text`]); a timestamp with a time zone is the instant in
//! UTC.

use arrow_array::{Array, DictionaryArray, cast::AsArray, types::*};
use arrow_buffer::ArrowNativeType as _;
use arrow_schema::{DataType, Field, TimeUnit};
use rusqlite::types::ValueRef;

use crate::table::{compare::Affinity, text};

/// How one column's Arrow type maps to SQLite.
#[derive(Clone, Debug)]
pub struct Kind {
	/// The type the table declares for the column.
	pub decl:     String,
	/// The affinity SQLite derives from [`Kind::decl`].
	pub affinity: Affinity,
	/// Whether Arrow's order of the values is the order SQLite gives
	/// the values they become.
	pub order:    Order,
	/// 16-byte values the field marks as UUIDs (`arrow.uuid`), shown as text.
	pub uuid:     bool,
}

/// How Arrow's order of a column's values relates to SQLite's order of
/// what [`value`] makes of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
	/// The same order (numbers, text, blobs, times of day).
	Same,
	/// The same order while every year is 0 to 9999 (dates and timestamps,
	/// whose text gains a sign outside them).
	Years,
	/// No relation (JSON).
	None,
}

impl Kind {
	/// The mapping for `field`.
	pub fn of(field: &Field) -> Self {
		let uuid = field.extension_type_name() == Some("arrow.uuid");
		let (decl, order) = describe(field.data_type(), uuid);
		Self { affinity: Affinity::of(&decl), decl, order, uuid }
	}
}

fn describe(data_type: &DataType, uuid: bool) -> (String, Order) {
	use DataType as T;
	let same = |decl: &str| (decl.to_owned(), Order::Same);
	match data_type {
		T::Null => same(""),
		T::Boolean => same("BOOLEAN"),
		T::Int8 => same("TINYINT"),
		T::Int16 => same("SMALLINT"),
		T::Int32 => same("INTEGER"),
		T::Int64 => same("BIGINT"),
		T::UInt8 => same("UTINYINT"),
		T::UInt16 => same("USMALLINT"),
		T::UInt32 => same("UINTEGER"),
		T::UInt64 => same("UBIGINT"),
		T::Float16 => same("FLOAT16"),
		T::Float32 => same("FLOAT"),
		T::Float64 => same("DOUBLE"),
		T::Decimal32(p, s) | T::Decimal64(p, s) | T::Decimal128(p, s) | T::Decimal256(p, s) => {
			(format!("DECIMAL({p},{s})"), Order::Same)
		},
		T::Utf8 | T::LargeUtf8 | T::Utf8View => same("TEXT"),
		T::FixedSizeBinary(16) if uuid => same("UUID"),
		T::Binary | T::LargeBinary | T::BinaryView | T::FixedSizeBinary(_) => same("BLOB"),
		T::Date32 | T::Date64 => (String::from("DATE"), Order::Years),
		T::Timestamp(_, None) => (String::from("TIMESTAMP"), Order::Years),
		T::Timestamp(_, Some(_)) => (String::from("TIMESTAMPTZ"), Order::Years),
		T::Time32(_) | T::Time64(_) => same("TIME"),
		T::Duration(unit) => same(match unit {
			TimeUnit::Second => "DURATION_S",
			TimeUnit::Millisecond => "DURATION_MS",
			TimeUnit::Microsecond => "DURATION_US",
			TimeUnit::Nanosecond => "DURATION_NS",
		}),
		T::Dictionary(_, values) => describe(values, uuid),
		_ => (String::from("JSON"), Order::None),
	}
}

/// Row `row` of `array` as SQLite gets it. Text SQLite has no type for
/// (dates, times, UUIDs, JSON) is built in `scratch`.
pub fn value<'a>(
	array: &'a dyn Array,
	row: usize,
	uuid: bool,
	scratch: &'a mut String,
) -> ValueRef<'a> {
	use DataType as T;
	if array.is_null(row) {
		return ValueRef::Null;
	}
	match array.data_type() {
		T::Null => ValueRef::Null,
		T::Boolean => ValueRef::Integer(array.as_boolean().value(row).into()),
		T::Int8 => ValueRef::Integer(array.as_primitive::<Int8Type>().value(row).into()),
		T::Int16 => ValueRef::Integer(array.as_primitive::<Int16Type>().value(row).into()),
		T::Int32 => ValueRef::Integer(array.as_primitive::<Int32Type>().value(row).into()),
		T::Int64 => ValueRef::Integer(array.as_primitive::<Int64Type>().value(row)),
		T::UInt8 => ValueRef::Integer(array.as_primitive::<UInt8Type>().value(row).into()),
		T::UInt16 => ValueRef::Integer(array.as_primitive::<UInt16Type>().value(row).into()),
		T::UInt32 => ValueRef::Integer(array.as_primitive::<UInt32Type>().value(row).into()),
		T::UInt64 => {
			let v = array.as_primitive::<UInt64Type>().value(row);
			i64::try_from(v).map_or(ValueRef::Real(v as f64), ValueRef::Integer)
		},
		T::Float16 => ValueRef::Real(array.as_primitive::<Float16Type>().value(row).to_f64()),
		T::Float32 => ValueRef::Real(array.as_primitive::<Float32Type>().value(row).into()),
		T::Float64 => ValueRef::Real(array.as_primitive::<Float64Type>().value(row)),
		T::Decimal32(_, s) => decimal(array.as_primitive::<Decimal32Type>().value(row).into(), *s),
		T::Decimal64(_, s) => decimal(array.as_primitive::<Decimal64Type>().value(row).into(), *s),
		T::Decimal128(_, s) => decimal(array.as_primitive::<Decimal128Type>().value(row), *s),
		T::Decimal256(_, s) => {
			let v = array.as_primitive::<Decimal256Type>().value(row);
			if let Some(v) = v.to_i128() {
				decimal(v, *s)
			} else {
				// Rounded once from the exact digits, so order holds.
				scratch.clear();
				text::decimal(&v.to_string(), *s, scratch);
				scratch.parse().map_or(ValueRef::Null, ValueRef::Real)
			}
		},
		T::Utf8 => ValueRef::Text(array.as_string::<i32>().value(row).as_bytes()),
		T::LargeUtf8 => ValueRef::Text(array.as_string::<i64>().value(row).as_bytes()),
		T::Utf8View => ValueRef::Text(array.as_string_view().value(row).as_bytes()),
		T::Binary => ValueRef::Blob(array.as_binary::<i32>().value(row)),
		T::LargeBinary => ValueRef::Blob(array.as_binary::<i64>().value(row)),
		T::BinaryView => ValueRef::Blob(array.as_binary_view().value(row)),
		T::FixedSizeBinary(16) if uuid => {
			scratch.clear();
			text::uuid(array.as_fixed_size_binary().value(row), scratch);
			ValueRef::Text(scratch.as_bytes())
		},
		T::FixedSizeBinary(_) => ValueRef::Blob(array.as_fixed_size_binary().value(row)),
		T::Date32 => {
			scratch.clear();
			text::date(array.as_primitive::<Date32Type>().value(row).into(), scratch);
			ValueRef::Text(scratch.as_bytes())
		},
		T::Date64 => {
			scratch.clear();
			text::date(
				array
					.as_primitive::<Date64Type>()
					.value(row)
					.div_euclid(86_400_000),
				scratch,
			);
			ValueRef::Text(scratch.as_bytes())
		},
		T::Timestamp(unit, zone) => {
			scratch.clear();
			text::timestamp(text::timestamp_value(array, *unit, row), *unit, zone.is_some(), scratch);
			ValueRef::Text(scratch.as_bytes())
		},
		T::Time32(unit) | T::Time64(unit) => {
			scratch.clear();
			text::time(text::time_value(array, *unit, row), *unit, scratch);
			ValueRef::Text(scratch.as_bytes())
		},
		T::Duration(unit) => ValueRef::Integer(text::duration_value(array, *unit, row)),
		T::Dictionary(..) => match dictionary_key(array, row) {
			Some((values, key)) => value(values, key, uuid, scratch),
			None => ValueRef::Null,
		},
		_ => {
			scratch.clear();
			text::json(array, row, scratch);
			ValueRef::Text(scratch.as_bytes())
		},
	}
}

/// A decimal's value: an integer when whole and in range (as a column of
/// `NUMERIC` affinity stores it), else the nearest real (one rounding of
/// the exact quotient for the usual precisions, and never out of order).
fn decimal(unscaled: i128, scale: i8) -> ValueRef<'static> {
	let power = 10_i128.checked_pow(u32::from(scale.unsigned_abs()));
	let whole = if scale <= 0 {
		power.and_then(|p| unscaled.checked_mul(p))
	} else {
		power.filter(|p| unscaled % p == 0).map(|p| unscaled / p)
	};
	whole.and_then(|v| i64::try_from(v).ok()).map_or_else(
		|| ValueRef::Real(unscaled as f64 / 10_f64.powi(i32::from(scale))),
		ValueRef::Integer,
	)
}

/// A dictionary array's values and the index row `row`'s key points at;
/// `None` for a null key.
pub fn dictionary_key(array: &dyn Array, row: usize) -> Option<(&dyn Array, usize)> {
	fn key<K: ArrowDictionaryKeyType>(
		array: &DictionaryArray<K>,
		row: usize,
	) -> Option<(&dyn Array, usize)> {
		array
			.keys()
			.is_valid(row)
			.then(|| (array.values().as_ref(), array.keys().value(row).as_usize()))
	}
	let DataType::Dictionary(key_type, _) = array.data_type() else {
		return None;
	};
	match key_type.as_ref() {
		DataType::Int8 => key(array.as_dictionary::<Int8Type>(), row),
		DataType::Int16 => key(array.as_dictionary::<Int16Type>(), row),
		DataType::Int32 => key(array.as_dictionary::<Int32Type>(), row),
		DataType::Int64 => key(array.as_dictionary::<Int64Type>(), row),
		DataType::UInt8 => key(array.as_dictionary::<UInt8Type>(), row),
		DataType::UInt16 => key(array.as_dictionary::<UInt16Type>(), row),
		DataType::UInt32 => key(array.as_dictionary::<UInt32Type>(), row),
		DataType::UInt64 => key(array.as_dictionary::<UInt64Type>(), row),
		_ => None,
	}
}
