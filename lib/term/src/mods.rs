//! Modifier keys held during a key press or mouse event.

use std::ops::{BitOr, BitOrAssign};

/// A set of modifiers, stored with the kitty keyboard protocol's bit values
/// (the protocol's modifier parameter is `1 + bits`). Used by key encoding
/// ([`crate::keys`]) and mouse reporting ([`crate::mouse`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods(u8);

impl Mods {
	/// Alt / Option.
	pub const ALT: Self = Self(1 << 1);
	/// Caps Lock is on.
	pub const CAPS_LOCK: Self = Self(1 << 6);
	/// Control.
	pub const CTRL: Self = Self(1 << 2);
	/// No modifiers.
	pub const EMPTY: Self = Self(0);
	/// Hyper.
	pub const HYPER: Self = Self(1 << 4);
	/// Meta (distinct from Alt; rare outside X11).
	pub const META: Self = Self(1 << 5);
	/// Num Lock is on.
	pub const NUM_LOCK: Self = Self(1 << 7);
	/// Shift.
	pub const SHIFT: Self = Self(1);
	/// Super / Command / Windows key.
	pub const SUPER: Self = Self(1 << 3);

	/// The set with raw kitty-protocol bits `bits`.
	#[must_use]
	pub const fn from_bits(bits: u8) -> Self {
		Self(bits)
	}

	/// The raw kitty-protocol bits.
	#[must_use]
	pub const fn bits(self) -> u8 {
		self.0
	}

	/// Whether every modifier of `other` is held.
	#[must_use]
	pub const fn contains(self, other: Self) -> bool {
		self.0 & other.0 == other.0
	}

	/// Whether any modifier of `other` is held.
	#[must_use]
	pub const fn intersects(self, other: Self) -> bool {
		self.0 & other.0 != 0
	}

	/// Adds the modifiers of `other`.
	pub const fn insert(&mut self, other: Self) {
		self.0 |= other.0;
	}

	/// Removes the modifiers of `other`.
	pub const fn remove(&mut self, other: Self) {
		self.0 &= !other.0;
	}

	/// The set without the modifiers of `other`.
	#[must_use]
	pub const fn without(self, other: Self) -> Self {
		Self(self.0 & !other.0)
	}

	/// Whether no modifier is held.
	#[must_use]
	pub const fn is_empty(self) -> bool {
		self.0 == 0
	}
}

impl BitOr for Mods {
	type Output = Self;

	fn bitor(self, rhs: Self) -> Self {
		Self(self.0 | rhs.0)
	}
}

impl BitOrAssign for Mods {
	fn bitor_assign(&mut self, rhs: Self) {
		self.0 |= rhs.0;
	}
}
