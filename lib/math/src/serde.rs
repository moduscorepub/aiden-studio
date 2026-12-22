//! Serde support (feature `serde`): every type is a tuple struct of its
//! array form, so it serializes exactly as the array it replaced did: `Vec2`
//! as `[x, y]`, matrices column by column, `Affine2` as `[m00, m01, m10, m11,
//! tx, ty]` (glam's shape, so documents it stored still load), `Rect` as `[x,
//! y, w, h]`, `Insets` in CSS order.

use std::{fmt, marker::PhantomData};

use serde::{
	Deserialize, Deserializer, Serialize, Serializer,
	de::{self, SeqAccess, Visitor},
	ser::SerializeTupleStruct,
};

use crate::{
	Affine2, Corners, DAffine2, DCorners, DInsets, DMat2, DMat3, DMat4, DQuat, DRect, DSize, DVec2,
	DVec3, DVec4, Insets, Mat2, Mat3, Mat4, Quat, Rect, Size, Vec2, Vec3, Vec4,
};

fn serialize<S: Serializer, T: Serialize>(
	s: S,
	name: &'static str,
	values: &[T],
) -> Result<S::Ok, S::Error> {
	let mut state = s.serialize_tuple_struct(name, values.len())?;
	for v in values {
		state.serialize_field(v)?;
	}
	state.end()
}

struct Components<T, const N: usize>(&'static str, PhantomData<T>);

impl<'de, T: Deserialize<'de> + Default + Copy, const N: usize> Visitor<'de> for Components<T, N> {
	type Value = [T; N];

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "struct {}: a sequence of {N} numbers", self.0)
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<[T; N], A::Error> {
		let mut out = [T::default(); N];
		for (i, slot) in out.iter_mut().enumerate() {
			*slot = seq
				.next_element()?
				.ok_or_else(|| de::Error::invalid_length(i, &self))?;
		}
		Ok(out)
	}
}

fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default + Copy, const N: usize>(
	d: D,
	name: &'static str,
) -> Result<[T; N], D::Error> {
	d.deserialize_tuple_struct(name, N, Components::<T, N>(name, PhantomData))
}

/// Serde impls for a type through an array of `$N` `$T`s.
macro_rules! components {
	($Ty:ident, $T:ident, $N:literal) => {
		impl Serialize for $Ty {
			fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
				serialize(s, stringify!($Ty), &<[$T; $N]>::from(*self))
			}
		}

		impl<'de> Deserialize<'de> for $Ty {
			fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
				deserialize::<D, $T, $N>(d, stringify!($Ty)).map(Self::from)
			}
		}
	};
}

components!(Vec2, f32, 2);
components!(Vec3, f32, 3);
components!(Vec4, f32, 4);
components!(DVec2, f64, 2);
components!(DVec3, f64, 3);
components!(DVec4, f64, 4);
components!(Quat, f32, 4);
components!(DQuat, f64, 4);
components!(Mat2, f32, 4);
components!(Mat3, f32, 9);
components!(Mat4, f32, 16);
components!(DMat2, f64, 4);
components!(DMat3, f64, 9);
components!(DMat4, f64, 16);
components!(Affine2, f32, 6);
components!(DAffine2, f64, 6);
components!(Size, f32, 2);
components!(DSize, f64, 2);
components!(Rect, f32, 4);
components!(DRect, f64, 4);
components!(Insets, f32, 4);
components!(DInsets, f64, 4);
components!(Corners, f32, 4);
components!(DCorners, f64, 4);
