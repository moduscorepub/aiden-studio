//! Postcard needs an explicit tag for dynamic service model values. The
//! serializer walks the existing model, rather than materializing an
//! intermediate value tree.
use std::fmt;

use serde::{
	Deserialize, Deserializer, Serialize, Serializer,
	de::{DeserializeSeed, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor},
};
use serde_json::{Map, Value};

pub(super) struct Ref<'a>(pub &'a Value);
struct Array<'a>(&'a [Value]);
struct Object<'a>(&'a Map<String, Value>);
impl Serialize for Array<'_> {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.collect_seq(self.0.iter().map(Ref))
	}
}
impl Serialize for Object<'_> {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.collect_map(self.0.iter().map(|(k, v)| (k, Ref(v))))
	}
}
impl Serialize for Ref<'_> {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		match self.0 {
			Value::Null => s.serialize_unit_variant("Data", 0, "Null"),
			Value::Bool(b) => s.serialize_newtype_variant("Data", 1, "Bool", b),
			Value::Number(n) => {
				if let Some(i) = n.as_i64() {
					s.serialize_newtype_variant("Data", 2, "Int", &i)
				} else if let Some(u) = n.as_u64() {
					s.serialize_newtype_variant("Data", 3, "Uint", &u)
				} else {
					s.serialize_newtype_variant("Data", 4, "Float", &n.as_f64().unwrap())
				}
			},
			Value::String(v) => s.serialize_newtype_variant("Data", 5, "String", v),
			Value::Array(v) => s.serialize_newtype_variant("Data", 6, "Array", &Array(v)),
			Value::Object(v) => s.serialize_newtype_variant("Data", 7, "Object", &Object(v)),
		}
	}
}
pub(super) struct Owned(pub Value);
impl<'de> Deserialize<'de> for Owned {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		Read(0).deserialize(d).map(Self)
	}
}
#[derive(Copy, Clone)]
struct Read(u8);
impl<'de> DeserializeSeed<'de> for Read {
	type Value = Value;

	fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
		if self.0 >= 128 {
			return Err(serde::de::Error::custom("service model exceeds depth limit"));
		}
		d.deserialize_enum(
			"Data",
			&["Null", "Bool", "Int", "Uint", "Float", "String", "Array", "Object"],
			self,
		)
	}
}
impl<'de> Visitor<'de> for Read {
	type Value = Value;

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("a tagged service model value")
	}

	fn visit_enum<A: EnumAccess<'de>>(self, a: A) -> Result<Value, A::Error> {
		let (tag, v) = a.variant::<u32>()?;
		Ok(match tag {
			0 => {
				v.unit_variant()?;
				Value::Null
			},
			1 => Value::Bool(v.newtype_variant()?),
			2 => Value::from(v.newtype_variant::<i64>()?),
			3 => Value::from(v.newtype_variant::<u64>()?),
			4 => Value::Number(
				serde_json::Number::from_f64(v.newtype_variant::<f64>()?)
					.ok_or_else(|| serde::de::Error::custom("nonfinite service value"))?,
			),
			5 => Value::String(v.newtype_variant()?),
			6 | 7 => v.newtype_variant_seed(Collection { depth: self.0 + 1, map: tag == 7 })?,
			_ => return Err(serde::de::Error::custom("unknown model tag")),
		})
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
		let mut out = Vec::new();
		while let Some(v) = a.next_element_seed(self)? {
			out.push(v);
		}
		Ok(Value::Array(out))
	}

	fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
		let mut out = Map::new();
		while let Some(k) = a.next_key()? {
			out.insert(k, a.next_value_seed(self)?);
		}
		Ok(Value::Object(out))
	}
}
struct Collection {
	depth: u8,
	map:   bool,
}
impl<'de> DeserializeSeed<'de> for Collection {
	type Value = Value;

	fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
		if self.map {
			d.deserialize_map(Read(self.depth))
		} else {
			d.deserialize_seq(Read(self.depth))
		}
	}
}
