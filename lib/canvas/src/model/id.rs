//! Record identities.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use sha2::{Digest, Sha256};

/// A shape's identity: random 64-bit values, so every replica of a canvas
/// mints ids without coordinating ([`Ids`]). Serialized as 16 lowercase hex
/// digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u64);

impl fmt::Display for Id {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:016x}", self.0)
	}
}

impl std::str::FromStr for Id {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		u64::from_str_radix(text, 16)
			.map(Self)
			.map_err(|_| format!("bad shape id {text:?}"))
	}
}

impl Serialize for Id {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for Id {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
		text.parse().map_err(D::Error::custom)
	}
}

/// An image's identity: the first 128 bits of the SHA-256 of its encoded
/// bytes, so the same picture pasted twice is stored once. Serialized as 32
/// lowercase hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(pub u128);

impl AssetId {
	/// The id of an asset with these encoded bytes.
	#[must_use]
	pub fn of(bytes: &[u8]) -> Self {
		let digest = Sha256::digest(bytes);
		Self(u128::from_be_bytes(*digest.first_chunk().expect("SHA-256 digests are 32 bytes")))
	}
}

impl fmt::Display for AssetId {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:032x}", self.0)
	}
}

impl Serialize for AssetId {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for AssetId {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
		u128::from_str_radix(&text, 16).map(Self).map_err(|_| {
			D::Error::custom(aiden_i18n::tr!("error.asset_id", text = format!("{text:?}")))
		})
	}
}

/// Mints [`Id`]s: a `SplitMix64` sequence from a seed. Hosts seed it from the
/// OS's randomness so replicas never collide, and with a constant in
/// headless runs so goldens repeat.
#[derive(Clone, Debug)]
pub struct Ids {
	state: u64,
}

impl Ids {
	/// A sequence starting from `seed`.
	#[must_use]
	pub const fn new(seed: u64) -> Self {
		Self { state: seed }
	}

	/// The next id (never zero).
	pub const fn mint(&mut self) -> Id {
		loop {
			self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
			let mut z = self.state;
			z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
			z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
			z ^= z >> 31;
			if z != 0 {
				return Id(z);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ids_round_trip_as_hex() {
		let id = Id(0x00ab_cdef_0123_4567);
		let json = serde_json::to_string(&id).unwrap();
		assert_eq!(json, "\"00abcdef01234567\"");
		assert_eq!(serde_json::from_str::<Id>(&json).unwrap(), id);
		assert!(serde_json::from_str::<Id>("\"shape:1\"").is_err());
	}

	#[test]
	fn same_bytes_same_asset() {
		assert_eq!(AssetId::of(b"png"), AssetId::of(b"png"));
		assert_ne!(AssetId::of(b"png"), AssetId::of(b"jpg"));
	}

	#[test]
	fn seeded_sequences_repeat_and_differ_by_seed() {
		let a: Vec<_> = (0..4)
			.map({
				let mut ids = Ids::new(1);
				move |_| ids.mint()
			})
			.collect();
		let b: Vec<_> = (0..4)
			.map({
				let mut ids = Ids::new(1);
				move |_| ids.mint()
			})
			.collect();
		let c = Ids::new(2).mint();
		assert_eq!(a, b);
		assert!(!a.contains(&c));
	}
}
