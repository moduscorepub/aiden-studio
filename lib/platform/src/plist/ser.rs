//! Serde to XML property lists, written directly into one output buffer.
//!
//! Structs and string-keyed maps become dictionaries; sequences and tuples
//! become arrays. Bytes use base64 data, newtypes are transparent, and enums
//! use Serde's externally tagged representation. Plists have no null: omit
//! absent fields with `skip_serializing_if` instead of serializing `None` or
//! unit. Integers range from `i64::MIN` to `u64::MAX`; reals must be finite.

use std::fmt::{self, Write};

use serde::{Serialize, ser};
use aiden_encoding::base64::{Engine as _, STANDARD};

/// A value that XML property lists cannot represent.
#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
	#[error("plist dictionaries require string keys")]
	Key,
	#[error("plist cannot represent {0}")]
	Unsupported(&'static str),
	#[error("{0}")]
	Custom(String),
}

impl ser::Error for Error {
	fn custom<T: fmt::Display>(message: T) -> Self {
		Self::Custom(message.to_string())
	}
}

/// Serializes a Serde value as a complete XML property list.
pub(super) fn to_string(value: &impl Serialize) -> Result<String, Error> {
	let mut serializer = Serializer {
		out:   String::from(concat!(
			"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
			"<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ",
			"\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
			"<plist version=\"1.0\">\n",
		)),
		depth: 0,
		key:   false,
	};
	value.serialize(&mut serializer)?;
	serializer.out.push_str("</plist>\n");
	Ok(serializer.out)
}

struct Serializer {
	out:   String,
	depth: usize,
	key:   bool,
}

impl Serializer {
	const fn value(&self) -> Result<(), Error> {
		if self.key { Err(Error::Key) } else { Ok(()) }
	}

	fn indent(&mut self) {
		for _ in 0..self.depth {
			self.out.push('\t');
		}
	}

	fn line(&mut self, text: &str) {
		self.indent();
		self.out.push_str(text);
		self.out.push('\n');
	}

	fn number(&mut self, tag: &str, value: impl fmt::Display) -> Result<(), Error> {
		self.value()?;
		self.indent();
		writeln!(self.out, "<{tag}>{value}</{tag}>").expect("writing to String");
		Ok(())
	}

	fn text(&mut self, value: impl fmt::Display) {
		self.indent();
		let tag = if self.key { "key" } else { "string" };
		write!(self.out, "<{tag}>").expect("writing to String");
		write!(aiden_xml::Escaped(&mut self.out, aiden_xml::Escape::Text), "{value}")
			.expect("writing to String");
		writeln!(self.out, "</{tag}>").expect("writing to String");
	}

	fn compound(&mut self, tag: &'static str) -> Result<Compound<'_>, Error> {
		self.value()?;
		self.indent();
		writeln!(self.out, "<{tag}>").expect("writing to String");
		self.depth += 1;
		Ok(Compound { serializer: self, tag, variant: false })
	}

	fn variant(&mut self, name: &str) -> Result<(), Error> {
		self.value()?;
		self.line("<dict>");
		self.depth += 1;
		self.key(name)
	}

	fn key(&mut self, key: &(impl Serialize + ?Sized)) -> Result<(), Error> {
		self.key = true;
		let result = key.serialize(&mut *self);
		self.key = false;
		result
	}

	fn close(&mut self, tag: &str) {
		self.depth -= 1;
		self.indent();
		writeln!(self.out, "</{tag}>").expect("writing to String");
	}
}

macro_rules! number {
	($($method:ident($ty:ty) => $tag:literal),* $(,)?) => {
		$(fn $method(self, value: $ty) -> Result<(), Error> {
			self.number($tag, value)
		})*
	};
}

impl<'a> ser::Serializer for &'a mut Serializer {
	type Error = Error;
	type Ok = ();
	type SerializeMap = Compound<'a>;
	type SerializeSeq = Compound<'a>;
	type SerializeStruct = Compound<'a>;
	type SerializeStructVariant = Compound<'a>;
	type SerializeTuple = Compound<'a>;
	type SerializeTupleStruct = Compound<'a>;
	type SerializeTupleVariant = Compound<'a>;

	number!(
		serialize_i8(i8) => "integer", serialize_i16(i16) => "integer",
		serialize_i32(i32) => "integer", serialize_i64(i64) => "integer",
		serialize_u8(u8) => "integer", serialize_u16(u16) => "integer",
		serialize_u32(u32) => "integer", serialize_u64(u64) => "integer",
	);

	fn serialize_i128(self, value: i128) -> Result<(), Error> {
		if value < i128::from(i64::MIN) || value > i128::from(u64::MAX) {
			return Err(Error::Unsupported("integer outside the plist range"));
		}
		self.number("integer", value)
	}

	fn serialize_u128(self, value: u128) -> Result<(), Error> {
		self.serialize_u64(
			u64::try_from(value).map_err(|_| Error::Unsupported("integer outside the plist range"))?,
		)
	}

	fn serialize_f32(self, value: f32) -> Result<(), Error> {
		if !value.is_finite() {
			return Err(Error::Unsupported("non-finite real"));
		}
		self.number("real", value)
	}

	fn serialize_f64(self, value: f64) -> Result<(), Error> {
		if !value.is_finite() {
			return Err(Error::Unsupported("non-finite real"));
		}
		self.number("real", value)
	}

	fn serialize_bool(self, value: bool) -> Result<(), Error> {
		self.value()?;
		self.line(if value { "<true/>" } else { "<false/>" });
		Ok(())
	}

	fn serialize_char(self, value: char) -> Result<(), Error> {
		self.text(value);
		Ok(())
	}

	fn serialize_str(self, value: &str) -> Result<(), Error> {
		self.text(value);
		Ok(())
	}

	fn serialize_bytes(self, value: &[u8]) -> Result<(), Error> {
		self.value()?;
		self.indent();
		self.out.push_str("<data>");
		STANDARD.encode_string(value, &mut self.out);
		self.out.push_str("</data>\n");
		Ok(())
	}

	fn serialize_none(self) -> Result<(), Error> {
		Err(Error::Unsupported("None"))
	}

	fn serialize_unit(self) -> Result<(), Error> {
		Err(Error::Unsupported("unit"))
	}

	fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
		self.serialize_unit()
	}

	fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
		value.serialize(self)
	}

	fn serialize_unit_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
	) -> Result<(), Error> {
		self.serialize_str(variant)
	}

	fn serialize_newtype_struct<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		value: &T,
	) -> Result<(), Error> {
		value.serialize(self)
	}

	fn serialize_newtype_variant<T: Serialize + ?Sized>(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		value: &T,
	) -> Result<(), Error> {
		self.variant(variant)?;
		value.serialize(&mut *self)?;
		self.close("dict");
		Ok(())
	}

	fn serialize_seq(self, _len: Option<usize>) -> Result<Compound<'a>, Error> {
		self.compound("array")
	}

	fn serialize_tuple(self, len: usize) -> Result<Compound<'a>, Error> {
		self.serialize_seq(Some(len))
	}

	fn serialize_tuple_struct(self, _name: &'static str, len: usize) -> Result<Compound<'a>, Error> {
		self.serialize_tuple(len)
	}

	fn serialize_tuple_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		_len: usize,
	) -> Result<Compound<'a>, Error> {
		self.variant(variant)?;
		let mut compound = self.compound("array")?;
		compound.variant = true;
		Ok(compound)
	}

	fn serialize_map(self, _len: Option<usize>) -> Result<Compound<'a>, Error> {
		self.compound("dict")
	}

	fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Compound<'a>, Error> {
		self.serialize_map(Some(len))
	}

	fn serialize_struct_variant(
		self,
		_name: &'static str,
		_index: u32,
		variant: &'static str,
		_len: usize,
	) -> Result<Compound<'a>, Error> {
		self.variant(variant)?;
		let mut compound = self.compound("dict")?;
		compound.variant = true;
		Ok(compound)
	}

	fn collect_str<T: fmt::Display + ?Sized>(self, value: &T) -> Result<(), Error> {
		self.text(value);
		Ok(())
	}
}

struct Compound<'a> {
	serializer: &'a mut Serializer,
	tag:        &'static str,
	variant:    bool,
}

impl Compound<'_> {
	fn element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
		value.serialize(&mut *self.serializer)
	}

	fn field<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Error> {
		self.serializer.key(key)?;
		self.element(value)
	}

	fn finish(self) {
		self.serializer.close(self.tag);
		if self.variant {
			self.serializer.close("dict");
		}
	}
}

macro_rules! sequence {
	($($trait:ident::$method:ident),* $(,)?) => {
		$(impl ser::$trait for Compound<'_> {
			type Ok = ();
			type Error = Error;
			fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> { self.element(value) }
			fn end(self) -> Result<(), Error> {
				self.finish();
				Ok(())
			}
		})*
	};
}
sequence!(
	SerializeSeq::serialize_element,
	SerializeTuple::serialize_element,
	SerializeTupleStruct::serialize_field,
	SerializeTupleVariant::serialize_field
);

impl ser::SerializeMap for Compound<'_> {
	type Error = Error;
	type Ok = ();

	fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
		self.serializer.key(key)
	}

	fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
		self.element(value)
	}

	fn end(self) -> Result<(), Error> {
		self.finish();
		Ok(())
	}
}

macro_rules! structure {
	($($trait:ident),* $(,)?) => {
		$(impl ser::$trait for Compound<'_> {
			type Ok = ();
			type Error = Error;
			fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), Error> { self.field(key, value) }
			fn end(self) -> Result<(), Error> {
				self.finish();
				Ok(())
			}
		})*
	};
}
structure!(SerializeStruct, SerializeStructVariant);
