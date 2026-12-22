//! A cell's value as SQLite stores it: one of its five storage classes.

use std::fmt;

#[cfg(native)]
use rusqlite::types::{ToSqlOutput, ValueRef};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use aiden_encoding::base64::{Engine as _, STANDARD};

/// One SQLite value. Text that is not valid UTF-8 is read as
/// [`Value::Text`] decoded lossily unless the caller decodes the bytes
/// through a table encoding first ([`Value::from_text_bytes`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
	/// SQL `NULL`.
	#[default]
	Null,
	/// A 64-bit integer.
	Integer(i64),
	/// A 64-bit float.
	Real(f64),
	/// Text.
	Text(String),
	/// Bytes.
	Blob(Vec<u8>),
}

/// A value's storage class, the `typeof()` of SQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Class {
	/// `null`.
	Null,
	/// `integer`.
	Integer,
	/// `real`.
	Real,
	/// `text`.
	Text,
	/// `blob`.
	Blob,
}

impl Value {
	/// The storage class.
	pub const fn class(&self) -> Class {
		match self {
			Self::Null => Class::Null,
			Self::Integer(_) => Class::Integer,
			Self::Real(_) => Class::Real,
			Self::Text(_) => Class::Text,
			Self::Blob(_) => Class::Blob,
		}
	}

	/// Whether it is `NULL`.
	pub const fn is_null(&self) -> bool {
		matches!(self, Self::Null)
	}

	/// Text read from the database as raw bytes, decoded through
	/// `encoding` when given, else as UTF-8 (lossily).
	pub fn from_text_bytes(bytes: &[u8], encoding: Option<&'static encoding_rs::Encoding>) -> Self {
		match encoding {
			Some(encoding) => Self::Text(encoding.decode_without_bom_handling(bytes).0.into_owned()),
			None => Self::Text(String::from_utf8_lossy(bytes).into_owned()),
		}
	}

	/// Reads a column of a row as SQLite returned it.
	#[cfg(native)]
	pub fn from_ref(value: ValueRef<'_>, encoding: Option<&'static encoding_rs::Encoding>) -> Self {
		match value {
			ValueRef::Null => Self::Null,
			ValueRef::Integer(i) => Self::Integer(i),
			ValueRef::Real(f) => Self::Real(f),
			ValueRef::Text(bytes) => Self::from_text_bytes(bytes, encoding),
			ValueRef::Blob(bytes) => Self::Blob(bytes.to_vec()),
		}
	}

	/// The value as text the way SQLite's `CAST(x AS TEXT)` shows numbers;
	/// blobs as lossy UTF-8; `NULL` as empty.
	pub fn text(&self) -> std::borrow::Cow<'_, str> {
		use std::borrow::Cow;
		match self {
			Self::Null => Cow::Borrowed(""),
			Self::Integer(i) => Cow::Owned(i.to_string()),
			Self::Real(f) => Cow::Owned(real_text(*f)),
			Self::Text(s) => Cow::Borrowed(s),
			Self::Blob(b) => String::from_utf8_lossy(b),
		}
	}

	/// The value as a grid shows it: like [`Value::text`], but a real in
	/// SQLite's own text form (`%!.15g`), so `0.1 + 2.18` reads `2.28`
	/// rather than `2.2800000000000002`. Editors keep [`Value::text`]'s
	/// full precision.
	pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
		match self {
			Self::Real(f) => std::borrow::Cow::Owned(real_display(*f)),
			other => other.text(),
		}
	}

	/// The value's bytes: text and blobs as stored, numbers as their text.
	pub fn bytes(&self) -> std::borrow::Cow<'_, [u8]> {
		use std::borrow::Cow;
		match self {
			Self::Text(s) => Cow::Borrowed(s.as_bytes()),
			Self::Blob(b) => Cow::Borrowed(b),
			other => Cow::Owned(other.text().into_owned().into_bytes()),
		}
	}

	/// The value to bind for a table whose text is stored in `encoding`
	/// (DB4S `SqliteTableModel::encode` before every write): text becomes
	/// the encoding's bytes, still bound as `TEXT`; everything else, and
	/// any text without an encoding (or UTF-8), binds as is. Record edits
	/// bind through it so a table read through [`Value::from_text_bytes`]
	/// gets back the bytes it had.
	#[cfg(native)]
	pub fn encoded(&self, encoding: Option<&'static encoding_rs::Encoding>) -> Encoded<'_> {
		let text = match self {
			Self::Text(s) if let std::borrow::Cow::Owned(bytes) = encode_text(s, encoding) => {
				Some(bytes)
			},
			_ => None,
		};
		Encoded { value: self, text }
	}
}

/// `text` as a table encoding stores it.
///
/// The encoding's bytes (characters
/// it lacks as `&#N;`, `encoding_rs`'s substitute), or the UTF-8 bytes,
/// borrowed, when there is no encoding, it is UTF-8 or the bytes come out
/// the same. Writes and filters encode through it, reads decode through
/// [`Value::from_text_bytes`].
pub fn encode_text<'a>(
	text: &'a str,
	encoding: Option<&'static encoding_rs::Encoding>,
) -> std::borrow::Cow<'a, [u8]> {
	use std::borrow::Cow;
	match encoding {
		Some(encoding)
			if encoding != encoding_rs::UTF_8
				&& let Cow::Owned(bytes) = encoding.encode(text).0
				&& bytes != text.as_bytes() =>
		{
			Cow::Owned(bytes)
		},
		_ => Cow::Borrowed(text.as_bytes()),
	}
}

/// A [`Value`] bound through a table encoding ([`Value::encoded`]).
#[cfg(native)]
#[derive(Clone, Debug)]
pub struct Encoded<'a> {
	/// The value.
	value: &'a Value,
	/// Its text in the table encoding, when that differs from UTF-8.
	text:  Option<Vec<u8>>,
}

#[cfg(native)]
impl rusqlite::ToSql for Encoded<'_> {
	fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
		match &self.text {
			Some(bytes) => Ok(ToSqlOutput::Borrowed(ValueRef::Text(bytes))),
			None => rusqlite::ToSql::to_sql(self.value),
		}
	}
}

/// A float as SQLite prints it: `1.0`, `0.5`, `1.0e+20`.
pub fn real_text(f: f64) -> String {
	if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
		format!("{f:.1}")
	} else {
		format!("{f}")
	}
}

/// A float rounded to 15 significant digits, as SQLite converts a real to
/// text (`%!.15g`), then printed like [`real_text`].
pub fn real_display(f: f64) -> String {
	if !f.is_finite() {
		return real_text(f);
	}
	let rounded = format!("{f:.14e}").parse::<f64>().unwrap_or(f);
	real_text(rounded)
}

impl fmt::Display for Value {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.text())
	}
}

#[cfg(native)]
impl rusqlite::ToSql for Value {
	fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
		Ok(ToSqlOutput::Borrowed(match self {
			Self::Null => ValueRef::Null,
			Self::Integer(i) => ValueRef::Integer(*i),
			Self::Real(f) => ValueRef::Real(*f),
			Self::Text(s) => ValueRef::Text(s.as_bytes()),
			Self::Blob(b) => ValueRef::Blob(b),
		}))
	}
}

#[cfg(native)]
impl rusqlite::types::FromSql for Value {
	fn column_result(value: ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
		Ok(Self::from_ref(value, None))
	}
}

/// A non-finite [`Value::Real`] on the wire (JSON has no infinities).
const fn non_finite_name(f: f64) -> &'static str {
	if f.is_nan() {
		"nan"
	} else if f.is_sign_negative() {
		"-inf"
	} else {
		"inf"
	}
}

/// Externally tagged like a derived enum; a blob is base64 text and a
/// non-finite real is `"inf"`, `"-inf"` or `"nan"`.
impl Serialize for Value {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Self::Null => serializer.serialize_unit_variant("Value", 0, "Null"),
			Self::Integer(i) => serializer.serialize_newtype_variant("Value", 1, "Integer", i),
			Self::Real(f) if f.is_finite() => {
				serializer.serialize_newtype_variant("Value", 2, "Real", f)
			},
			Self::Real(f) => {
				serializer.serialize_newtype_variant("Value", 2, "Real", non_finite_name(*f))
			},
			Self::Text(s) => serializer.serialize_newtype_variant("Value", 3, "Text", s),
			Self::Blob(b) => {
				serializer.serialize_newtype_variant("Value", 4, "Blob", &STANDARD.encode(b))
			},
		}
	}
}

/// [`Value`] as it arrives, before the blob is decoded.
#[derive(Deserialize)]
#[serde(rename = "Value")]
enum WireValue {
	Null,
	Integer(i64),
	Real(WireReal),
	Text(String),
	Blob(String),
}

/// A real as it arrives: a number, or the name of a non-finite one.
#[derive(Deserialize)]
#[serde(untagged)]
enum WireReal {
	Finite(f64),
	Named(String),
}

impl<'de> Deserialize<'de> for Value {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		use serde::de::Error as _;
		Ok(match WireValue::deserialize(deserializer)? {
			WireValue::Null => Self::Null,
			WireValue::Integer(i) => Self::Integer(i),
			WireValue::Real(WireReal::Finite(f)) => Self::Real(f),
			WireValue::Real(WireReal::Named(name)) => Self::Real(match name.as_str() {
				"inf" => f64::INFINITY,
				"-inf" => f64::NEG_INFINITY,
				"nan" => f64::NAN,
				other => {
					return Err(D::Error::custom(aiden_i18n::tr!("data.invalid_real", other = other)));
				},
			}),
			WireValue::Text(s) => Self::Text(s),
			WireValue::Blob(b) => Self::Blob(STANDARD.decode(b).map_err(D::Error::custom)?),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::{Value, encode_text, real_text};

	#[test]
	fn values_round_trip_through_json() {
		for value in [
			Value::Null,
			Value::Integer(-7),
			Value::Real(0.5),
			Value::Real(f64::INFINITY),
			Value::Real(f64::NEG_INFINITY),
			Value::Text("inf".to_owned()),
			Value::Blob(vec![0, 159, 255, 10]),
		] {
			let json = serde_json::to_string(&value).unwrap();
			assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), value, "{json}");
		}
		assert_eq!(serde_json::to_string(&Value::Blob(vec![1, 2, 3])).unwrap(), r#"{"Blob":"AQID"}"#);
		let nan = serde_json::to_string(&Value::Real(f64::NAN)).unwrap();
		assert!(matches!(serde_json::from_str(&nan).unwrap(), Value::Real(f) if f.is_nan()));
	}

	#[test]
	fn reals_print_as_sqlite_does() {
		assert_eq!(real_text(1.0), "1.0");
		assert_eq!(real_text(0.5), "0.5");
		assert_eq!(real_text(-3.0), "-3.0");
	}

	#[test]
	fn legacy_text_binds_its_encoding_bytes_and_reads_back() {
		let latin = Some(encoding_rs::WINDOWS_1252);
		assert_eq!(&*encode_text("é", latin), [0xe9]);
		assert_eq!(&*encode_text("é", None), "é".as_bytes());
		assert_eq!(&*encode_text("é", Some(encoding_rs::UTF_8)), "é".as_bytes());
		assert!(matches!(encode_text("plain", latin), std::borrow::Cow::Borrowed(_)));
		let db = rusqlite::Connection::open_in_memory().unwrap();
		db.execute_batch("CREATE TABLE t(v)").unwrap();
		let value = Value::Text(String::from("café"));
		db.execute("INSERT INTO t VALUES (?1)", [value.encoded(latin)])
			.unwrap();
		db.execute("INSERT INTO t VALUES (?1)", [Value::Integer(3).encoded(latin)])
			.unwrap();
		let rows: Vec<(String, Vec<u8>)> = db
			.prepare("SELECT typeof(v), CAST(v AS BLOB) FROM t")
			.unwrap()
			.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
			.unwrap()
			.collect::<rusqlite::Result<_>>()
			.unwrap();
		assert_eq!(rows[0], (String::from("text"), b"caf\xE9".to_vec()));
		assert_eq!(rows[1].0, "integer");
		assert_eq!(Value::from_text_bytes(&rows[0].1, latin), value);
	}
}
