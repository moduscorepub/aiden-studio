//! UI-independent keyboard input vocabulary for the Vim state machine.

use std::fmt;

/// Logical key handled by the Vim state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VimKey {
	/// A printable Unicode character (already shifted according to keyboard
	/// layout).
	Char(char),
	/// Return / Enter.
	Enter,
	/// Escape.
	Escape,
	/// Backspace.
	Backspace,
	/// Forward delete.
	Delete,
	/// Tab.
	Tab,
	/// Shift+Tab.
	BackTab,
	/// Left arrow.
	Left,
	/// Right arrow.
	Right,
	/// Up arrow.
	Up,
	/// Down arrow.
	Down,
	/// Home.
	Home,
	/// End.
	End,
	/// Page Up.
	PageUp,
	/// Page Down.
	PageDown,
}

/// Modifier flags on a [`KeyStroke`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VimMods {
	/// Control key held.
	pub ctrl:  bool,
	/// Alt / Option key held.
	pub alt:   bool,
	/// Shift key held.
	pub shift: bool,
}

/// One key event fed into [`crate::VimState::handle_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyStroke {
	/// The key.
	pub key:  VimKey,
	/// Active modifiers.
	pub mods: VimMods,
}

impl KeyStroke {
	/// A plain character stroke (with `shift` derived for uppercase ASCII
	/// letters).
	#[must_use]
	pub const fn char(c: char) -> Self {
		Self {
			key:  VimKey::Char(c),
			mods: VimMods { ctrl: false, alt: false, shift: c.is_ascii_uppercase() },
		}
	}

	/// A Control-modified character stroke (normalized to lowercase ASCII).
	#[must_use]
	pub const fn ctrl(c: char) -> Self {
		Self {
			key:  VimKey::Char(c.to_ascii_lowercase()),
			mods: VimMods { ctrl: true, alt: false, shift: false },
		}
	}

	/// A plain special key stroke.
	#[must_use]
	pub const fn key(key: VimKey) -> Self {
		Self { key, mods: VimMods { ctrl: false, alt: false, shift: false } }
	}

	/// Escape stroke.
	#[must_use]
	pub const fn esc() -> Self {
		Self::key(VimKey::Escape)
	}

	/// Enter stroke.
	#[must_use]
	pub const fn enter() -> Self {
		Self::key(VimKey::Enter)
	}

	/// Whether this stroke cancels the current mode or command (`Esc`, `⌃[`, or
	/// `⌃C`).
	#[must_use]
	pub const fn is_cancel(self) -> bool {
		matches!(self.key, VimKey::Escape)
			|| (self.mods.ctrl && !self.mods.alt && matches!(self.key, VimKey::Char('[' | 'c' | 'C')))
	}

	/// Plain (unmodified by Ctrl/Alt) character if this stroke is one.
	#[must_use]
	pub const fn plain_char(self) -> Option<char> {
		if self.mods.ctrl || self.mods.alt {
			return None;
		}
		match self.key {
			VimKey::Char(c) => Some(c),
			_ => None,
		}
	}

	/// Ctrl+char (lowercase ASCII) if Ctrl is held without Alt.
	#[must_use]
	pub const fn ctrl_char(self) -> Option<char> {
		if !self.mods.ctrl || self.mods.alt {
			return None;
		}
		match self.key {
			VimKey::Char(c) => Some(c.to_ascii_lowercase()),
			_ => None,
		}
	}
}

impl fmt::Display for KeyStroke {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.mods.ctrl {
			f.write_str("⌃")?;
		}
		if self.mods.alt {
			f.write_str("⌥")?;
		}
		match self.key {
			VimKey::Char(c) => write!(f, "{c}"),
			VimKey::Enter => f.write_str("⏎"),
			VimKey::Escape => f.write_str("⎋"),
			VimKey::Backspace => f.write_str("⌫"),
			VimKey::Delete => f.write_str("⌦"),
			VimKey::Tab => f.write_str("⇥"),
			VimKey::BackTab => f.write_str("⇤"),
			VimKey::Left => f.write_str("←"),
			VimKey::Right => f.write_str("→"),
			VimKey::Up => f.write_str("↑"),
			VimKey::Down => f.write_str("↓"),
			VimKey::Home => f.write_str("↖"),
			VimKey::End => f.write_str("↘"),
			VimKey::PageUp => f.write_str("⇞"),
			VimKey::PageDown => f.write_str("⇟"),
		}
	}
}
