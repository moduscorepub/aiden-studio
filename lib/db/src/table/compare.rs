//! SQLite's comparison rules, so statistics rule out only rows SQLite would
//! reject too.
//!
//! [`compare`] is SQLite's order of two values under the `BINARY`
//! collation: `NULL` < numbers < text < blobs, integers and reals compared
//! exactly. [`operand`] is the right-hand side of a `WHERE` term as SQLite
//! compares it with a column of a given [`Affinity`], or `None` where
//! SQLite might convert it (pruning then keeps every row).

use std::cmp::Ordering;

use rusqlite::types::{Value, ValueRef};

/// An owned SQLite value; text stays bytes, so comparisons stay exact
/// whatever the bytes are.
#[derive(Clone, Debug, PartialEq)]
pub enum Scalar {
	Null,
	Integer(i64),
	Real(f64),
	Text(Box<[u8]>),
	Blob(Box<[u8]>),
}

impl Scalar {
	/// A copy of `value`.
	pub fn of(value: ValueRef<'_>) -> Self {
		match value {
			ValueRef::Null => Self::Null,
			ValueRef::Integer(i) => Self::Integer(i),
			ValueRef::Real(r) => Self::Real(r),
			ValueRef::Text(t) => Self::Text(t.into()),
			ValueRef::Blob(b) => Self::Blob(b.into()),
		}
	}

	pub fn as_ref(&self) -> ValueRef<'_> {
		match self {
			Self::Null => ValueRef::Null,
			Self::Integer(i) => ValueRef::Integer(*i),
			Self::Real(r) => ValueRef::Real(*r),
			Self::Text(t) => ValueRef::Text(t),
			Self::Blob(b) => ValueRef::Blob(b),
		}
	}
}

impl From<&Scalar> for Value {
	fn from(scalar: &Scalar) -> Self {
		match scalar {
			Scalar::Null => Self::Null,
			Scalar::Integer(i) => Self::Integer(*i),
			Scalar::Real(r) => Self::Real(*r),
			Scalar::Text(t) => Self::Text(String::from_utf8_lossy(t).into_owned()),
			Scalar::Blob(b) => Self::Blob(b.to_vec()),
		}
	}
}

/// A column's type affinity, from its declared type (SQLite's
/// "Determination Of Column Affinity").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Affinity {
	/// Declared types containing `INT`.
	Integer,
	/// `CHAR`, `CLOB` or `TEXT`.
	Text,
	/// `BLOB`, or no type.
	Blob,
	/// `REAL`, `FLOA` or `DOUB`.
	Real,
	/// Anything else (`DATE`, `DECIMAL(10,2)`, `JSON`, …).
	Numeric,
}

impl Affinity {
	/// The affinity of a column declared as `decl`.
	pub fn of(decl: &str) -> Self {
		let decl = decl.to_ascii_uppercase();
		let has = |words: &[&str]| words.iter().any(|w| decl.contains(w));
		if has(&["INT"]) {
			Self::Integer
		} else if has(&["CHAR", "CLOB", "TEXT"]) {
			Self::Text
		} else if decl.is_empty() || has(&["BLOB"]) {
			Self::Blob
		} else if has(&["REAL", "FLOA", "DOUB"]) {
			Self::Real
		} else {
			Self::Numeric
		}
	}
}

/// `rhs` as SQLite compares it with a column of affinity `column`, or
/// `None` when SQLite may convert it first: text that could read as a
/// number against a numeric column, a number against a text column.
pub fn operand(rhs: ValueRef<'_>, column: Affinity) -> Option<ValueRef<'_>> {
	match (column, rhs) {
		(Affinity::Integer | Affinity::Real | Affinity::Numeric, ValueRef::Text(text))
			if may_be_numeric(text) =>
		{
			None
		},
		(Affinity::Text, ValueRef::Integer(_) | ValueRef::Real(_)) => None,
		_ => Some(rhs),
	}
}

/// Whether numeric affinity might turn `text` into a number: a [`literal`],
/// or an infinity or NaN name. `2024-01-01` and `0x10` stay text.
fn may_be_numeric(text: &[u8]) -> bool {
	let unsigned = text.trim_ascii();
	let unsigned = unsigned
		.strip_prefix(b"+")
		.or_else(|| unsigned.strip_prefix(b"-"))
		.unwrap_or(unsigned);
	["inf", "infinity", "nan"]
		.iter()
		.any(|name| unsigned.eq_ignore_ascii_case(name.as_bytes()))
		|| literal(text).is_some()
}

/// The shape of a number written out: SQLite's literal grammar, which CSV
/// type detection shares so a column it calls numeric is one SQLite reads
/// as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Literal {
	/// Digits only, no point or exponent.
	pub integer:      bool,
	/// The digits before the point start with a `0` that isn't alone
	/// (`007`, `00.5`): an identifier or a code more than a number.
	pub leading_zero: bool,
}

/// The [`Literal`] `text` is, between optional ASCII spaces and after an
/// optional sign (`12`, ` -1.5e3 `, `.5`, `5.`); `None` when it isn't one.
pub fn literal(text: &[u8]) -> Option<Literal> {
	let text = text.trim_ascii();
	let text = text
		.strip_prefix(b"+")
		.or_else(|| text.strip_prefix(b"-"))
		.unwrap_or(text);
	let digits = |from: usize| {
		text[from..]
			.iter()
			.take_while(|b| b.is_ascii_digit())
			.count()
	};
	let whole = digits(0);
	let (mut at, mantissa, mut integer) = if text.get(whole) == Some(&b'.') {
		let fraction = digits(whole + 1);
		(whole + 1 + fraction, whole + fraction, false)
	} else {
		(whole, whole, true)
	};
	if mantissa == 0 {
		return None;
	}
	if matches!(text.get(at), Some(b'e' | b'E')) {
		at += 1;
		if matches!(text.get(at), Some(b'+' | b'-')) {
			at += 1;
		}
		let exponent = digits(at);
		if exponent == 0 {
			return None;
		}
		at += exponent;
		integer = false;
	}
	(at == text.len()).then_some(Literal { integer, leading_zero: whole > 1 && text[0] == b'0' })
}

/// SQLite's order of `a` and `b` under the `BINARY` collation; `None` when
/// either is a NaN (SQLite never holds one).
pub fn compare(a: ValueRef<'_>, b: ValueRef<'_>) -> Option<Ordering> {
	use ValueRef as V;
	match (a, b) {
		(V::Integer(a), V::Integer(b)) => Some(a.cmp(&b)),
		(V::Real(a), V::Real(b)) => a.partial_cmp(&b),
		(V::Integer(a), V::Real(b)) => int_real(a, b),
		(V::Real(a), V::Integer(b)) => int_real(b, a).map(Ordering::reverse),
		(V::Text(a), V::Text(b)) | (V::Blob(a), V::Blob(b)) => Some(a.cmp(b)),
		(V::Real(r), _) | (_, V::Real(r)) if r.is_nan() => None,
		_ => Some(rank(a).cmp(&rank(b))),
	}
}

/// Where a value's storage class sorts.
const fn rank(value: ValueRef<'_>) -> u8 {
	match value {
		ValueRef::Null => 0,
		ValueRef::Integer(_) | ValueRef::Real(_) => 1,
		ValueRef::Text(_) => 2,
		ValueRef::Blob(_) => 3,
	}
}

/// An integer against a real, exactly (SQLite's `sqlite3IntFloatCompare`).
fn int_real(i: i64, r: f64) -> Option<Ordering> {
	// 2^63: every i64 is below it, and at or above -2^63.
	const TWO_63: f64 = 9_223_372_036_854_775_808.0;
	if r.is_nan() {
		return None;
	}
	if r < -TWO_63 {
		return Some(Ordering::Greater);
	}
	if r >= TWO_63 {
		return Some(Ordering::Less);
	}
	let whole = r as i64;
	match i.cmp(&whole) {
		Ordering::Equal => 0.0_f64.partial_cmp(&(r - whole as f64)),
		other => Some(other),
	}
}

#[cfg(test)]
mod tests {
	use std::cmp::Ordering::{Equal, Greater, Less};

	use rusqlite::types::ValueRef as V;

	use super::*;

	#[test]
	fn affinity_follows_sqlite_rules() {
		assert_eq!(Affinity::of("BIGINT"), Affinity::Integer);
		assert_eq!(Affinity::of("INTERVAL"), Affinity::Integer);
		assert_eq!(Affinity::of("TEXT"), Affinity::Text);
		assert_eq!(Affinity::of(""), Affinity::Blob);
		assert_eq!(Affinity::of("FLOAT16"), Affinity::Real);
		assert_eq!(Affinity::of("TIMESTAMP"), Affinity::Numeric);
		assert_eq!(Affinity::of("DECIMAL(10,2)"), Affinity::Numeric);
	}

	#[test]
	fn integers_and_reals_compare_exactly() {
		assert_eq!(compare(V::Integer(i64::MAX), V::Real(9.223_372_036_854_776e18)), Some(Less));
		assert_eq!(compare(V::Integer(3), V::Real(3.5)), Some(Less));
		assert_eq!(compare(V::Real(-3.5), V::Integer(-3)), Some(Less));
		assert_eq!(compare(V::Integer(3), V::Real(3.0)), Some(Equal));
		assert_eq!(compare(V::Integer(0), V::Real(f64::NAN)), None);
	}

	#[test]
	fn storage_classes_order_numbers_text_blobs() {
		assert_eq!(compare(V::Integer(9), V::Text(b"1")), Some(Less));
		assert_eq!(compare(V::Text(b"z"), V::Blob(b"a")), Some(Less));
		assert_eq!(compare(V::Null, V::Integer(-1)), Some(Less));
		assert_eq!(compare(V::Text(b"b"), V::Text(b"ab")), Some(Greater));
	}

	#[test]
	fn operands_sqlite_might_convert_are_unknown() {
		assert!(operand(V::Text(b" 12 "), Affinity::Integer).is_none());
		assert!(operand(V::Text(b"-Inf"), Affinity::Real).is_none());
		assert!(operand(V::Text(b"1.5e+3"), Affinity::Numeric).is_none());
		assert!(operand(V::Text(b"2024-01-01"), Affinity::Numeric).is_some());
		assert!(operand(V::Text(b"0x10"), Affinity::Integer).is_some());
		assert!(operand(V::Text(b"1e"), Affinity::Integer).is_some());
		assert!(operand(V::Integer(5), Affinity::Text).is_none());
		assert!(operand(V::Integer(5), Affinity::Blob).is_some());
	}

	#[test]
	fn literals_tell_integers_reals_and_codes_apart() {
		let shape = |text: &[u8]| literal(text).map(|l| (l.integer, l.leading_zero));
		assert_eq!(shape(b" -42 "), Some((true, false)));
		assert_eq!(shape(b"0"), Some((true, false)));
		assert_eq!(shape(b"007"), Some((true, true)));
		assert_eq!(shape(b"0.5"), Some((false, false)));
		assert_eq!(shape(b"00.5"), Some((false, true)));
		assert_eq!(shape(b"5."), Some((false, false)));
		assert_eq!(shape(b"1e9"), Some((false, false)));
		assert_eq!(shape(b"inf"), None);
		assert_eq!(shape(b"1-2"), None);
	}
}
