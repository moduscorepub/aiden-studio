//! Every hash the workspace computes, by what it is for:
//!
//! - **Tables**: [`HashMap`] and [`HashSet`] hash with foldhash under a fixed
//!   seed, so a map iterates in the same order every run (goldens and benchmark
//!   counters stay put). Maps keyed by what the network sends stay `std`'s,
//!   whose random seed resists collision floods.
//! - **Content in memory**: [`hash`] and [`ContentHasher`] (foldhash's
//!   `quality` hasher) where a hash stands for what it was made from: cache
//!   keys, damage tiles, versions. Every output bit depends on every input bit,
//!   and it is 64 bits wide on 32-bit targets too.
//! - **Stored or sent**: [`stable_hash`] and [`StableHasher`] (XXH3-64), whose
//!   value is fixed by the algorithm's spec, not by this build.
//! - **Names that already exist**: [`fnv1a_32`], [`fnv1a_64`], [`fnv1a_128`],
//!   [`Fnv32`] and [`Fnv64`], for the FNV-1a values files, rule lists and
//!   stores were named with. New code takes [`stable_hash`] instead.
//!
//! ```
//! use aiden_hash::{HashMap, hash};
//!
//! let mut sizes: HashMap<&str, u32> = HashMap::default();
//! sizes.insert("tab", 4);
//! assert_eq!(hash(("tab", 4)), hash(("tab", 4)));
//! ```

use std::hash::{BuildHasher as _, Hash};

pub use foldhash::fast::FixedState;
use foldhash::quality;

/// A hash map with a fixed seed: the same order every run.
pub type HashMap<K, V> = std::collections::HashMap<K, V, FixedState>;

/// A hash set with a fixed seed: the same order every run.
pub type HashSet<T> = std::collections::HashSet<T, FixedState>;

/// Hashes content kept in memory ([`hasher`]); see the crate docs.
pub type ContentHasher = quality::FoldHasher<'static>;

/// A [`ContentHasher`] that was fed nothing yet.
#[must_use]
pub fn hasher() -> ContentHasher {
	quality::FixedState::default().build_hasher()
}

/// The content hash of `value` ([`ContentHasher`]).
#[must_use]
pub fn hash(value: impl Hash) -> u64 {
	quality::FixedState::default().hash_one(value)
}

/// Hashes bytes that are stored or sent: XXH3-64, the same in every build.
pub type StableHasher = xxhash_rust::xxh3::Xxh3;

/// The XXH3-64 hash of `bytes` ([`StableHasher`]).
#[must_use]
pub fn stable_hash(bytes: &[u8]) -> u64 {
	xxhash_rust::xxh3::xxh3_64(bytes)
}

/// FNV-1a (32 bits) of `bytes`.
#[must_use]
pub fn fnv1a_32(bytes: &[u8]) -> u32 {
	let mut h = Fnv32::new();
	h.write(bytes);
	h.finish()
}

/// FNV-1a (64 bits) of `bytes`.
#[must_use]
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
	let mut h = Fnv64::new();
	h.write(bytes);
	h.finish()
}

/// FNV-1a (128 bits) of `bytes`.
#[must_use]
pub fn fnv1a_128(bytes: &[u8]) -> u128 {
	const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
	const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
	bytes
		.iter()
		.fold(OFFSET, |h, &b| (h ^ u128::from(b)).wrapping_mul(PRIME))
}

/// FNV-1a (32 bits) fed in pieces: equal to [`fnv1a_32`] of them joined.
#[derive(Clone, Copy, Debug)]
pub struct Fnv32(u32);

impl Fnv32 {
	/// Fed nothing yet (the offset basis).
	#[must_use]
	pub const fn new() -> Self {
		Self(0x811c_9dc5)
	}

	/// Feeds `bytes`.
	pub fn write(&mut self, bytes: &[u8]) {
		for &b in bytes {
			self.0 = (self.0 ^ u32::from(b)).wrapping_mul(0x0100_0193);
		}
	}

	/// The hash of everything fed.
	#[must_use]
	pub const fn finish(self) -> u32 {
		self.0
	}
}

impl Default for Fnv32 {
	fn default() -> Self {
		Self::new()
	}
}

/// FNV-1a (64 bits) fed in pieces: equal to [`fnv1a_64`] of them joined.
#[derive(Clone, Copy, Debug)]
pub struct Fnv64(u64);

impl Fnv64 {
	/// Fed nothing yet (the offset basis).
	#[must_use]
	pub const fn new() -> Self {
		Self(0xcbf2_9ce4_8422_2325)
	}

	/// Feeds `bytes`.
	pub fn write(&mut self, bytes: &[u8]) {
		for &b in bytes {
			self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
		}
	}

	/// The hash of everything fed.
	#[must_use]
	pub const fn finish(self) -> u64 {
		self.0
	}
}

impl Default for Fnv64 {
	fn default() -> Self {
		Self::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fnv_matches_the_published_vectors() {
		assert_eq!(fnv1a_32(b""), 0x811c_9dc5);
		assert_eq!(fnv1a_32(b"a"), 0xe40c_292c);
		assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
		assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);
		assert_eq!(fnv1a_128(b"a"), 0xd228_cb69_6f1a_8caf_7891_2b70_4e4a_8964);
	}
}
