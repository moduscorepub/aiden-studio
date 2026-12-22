//! [`Accelerator`]: a menu item's keyboard shortcut in Electron's syntax
//! (`CmdOrCtrl+Shift+Z`), independent of the keyboard until a host resolves
//! it against its [`Keymap`].

use std::{borrow::Cow, fmt, str::FromStr};

use aiden_i18n::tr;

use crate::{
	Code, Key, Keymap, Modifiers,
	conventions::{function_key_characters, named_characters},
};

/// Modifier intent of an [`Accelerator`]; a host maps it to the physical
/// keys of its keyboard convention.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AccelMods {
	/// The shortcut key: ⌘ on Apple keyboards, Ctrl elsewhere (`CmdOrCtrl`).
	pub shortcut: bool,
	/// Control on every keyboard (`Ctrl`).
	pub ctrl:     bool,
	/// Option / Alt (`Alt`, `Option`).
	pub alt:      bool,
	/// Shift (`Shift`).
	pub shift:    bool,
	/// ⌘ on Apple keyboards, the Windows/Super key elsewhere (`Cmd`,
	/// `Super`, `Meta`).
	pub meta:     bool,
}

/// A keyboard shortcut that chooses a menu item.
///
/// Parsed from Electron's accelerator syntax: `+`-joined modifiers
/// (`CmdOrCtrl`/`CommandOrControl`, `Ctrl`/`Control`, `Alt`/`Option`,
/// `Shift`, `Cmd`/`Command`/`Super`/`Meta`) and one key: a character
/// (`A`, `1`, `,`, `Plus` for `+`), `Space`, `Tab`, `Enter`/`Return`,
/// `Esc`/`Escape`, `Backspace`, `Delete`/`Del`, `Up`/`Down`/`Left`/`Right`,
/// `Home`, `End`, `PageUp`, `PageDown`, `F1`–`F20` or another physical key
/// by its W3C `code` name (`Insert`, `CapsLock`). Case-insensitive;
/// [`Display`](fmt::Display) prints the canonical form, which parses back.
///
/// A modifier as the key after itself alone (`Shift+Shift`,
/// `CmdOrCtrl+CmdOrCtrl`) is that modifier tapped twice
/// ([`Accelerator::double_tap`]): menus show it (`⌘⌘`, `Ctrl Ctrl`), but no
/// host performs it, as key events never spell taps: the app detects them.
///
/// # Example
/// ```
/// use aiden_platform::{AccelMods, Accelerator, Key};
/// let redo: Accelerator = "CmdOrCtrl+Shift+Z".parse().unwrap();
/// assert_eq!(
/// 	redo,
/// 	Accelerator::new(Key::Char('z'), AccelMods {
/// 		shortcut: true,
/// 		shift: true,
/// 		..AccelMods::default()
/// 	})
/// );
/// assert_eq!(redo.to_string(), "CmdOrCtrl+Shift+Z");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Accelerator {
	/// The key; ASCII letters are lowercase (Shift is in `mods`). A
	/// modifier's own key ([`Key::Other`]) is that modifier tapped twice.
	pub key:  Key,
	/// Held modifiers.
	pub mods: AccelMods,
}

/// Why an accelerator string does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcceleratorError {
	/// The string names no key (empty, or modifiers only).
	MissingKey,
	/// A part before the key is not a modifier.
	UnknownModifier(String),
	/// The last part is not a key name.
	UnknownKey(String),
}

impl fmt::Display for AcceleratorError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::MissingKey => f.write_str(&tr!("accelerator.missing_key")),
			Self::UnknownModifier(part) => {
				f.write_str(&tr!("accelerator.unknown_modifier", part = part))
			},
			Self::UnknownKey(part) => f.write_str(&tr!("accelerator.unknown_key", part = part)),
		}
	}
}

impl std::error::Error for AcceleratorError {}

impl Accelerator {
	/// `key` with `mods` (ASCII letters are lowercased).
	pub const fn new(key: Key, mods: AccelMods) -> Self {
		let key = match key {
			Key::Char(ch) => Key::Char(ch.to_ascii_lowercase()),
			other => other,
		};
		Self { key, mods }
	}

	/// Modifier `modifier` (one flag) tapped twice; `None` for no modifier
	/// or several.
	pub const fn double_tap(modifier: AccelMods) -> Option<Self> {
		let AccelMods { shortcut, ctrl, alt, shift, meta } = modifier;
		let code = match [shortcut, ctrl, alt, shift, meta] {
			[true, false, false, false, false] | [false, false, false, false, true] => Code::MetaLeft,
			[false, true, false, false, false] => Code::ControlLeft,
			[false, false, true, false, false] => Code::AltLeft,
			[false, false, false, true, false] => Code::ShiftLeft,
			_ => return None,
		};
		Some(Self { key: Key::Other(code), mods: modifier })
	}

	/// The modifier this accelerator taps twice ([`Accelerator::double_tap`]);
	/// `None` for a chord.
	pub fn double_tapped(self) -> Option<AccelMods> {
		Self::double_tap(self.mods)
			.filter(|tap| tap.key == self.key)
			.map(|_| self.mods)
	}

	/// The modifiers a key event carries for this accelerator under `keymap`
	/// ([`Modifiers::primary`] is the shortcut key: ⌘, or Ctrl on PCs, where
	/// [`Modifiers::secondary`] is the Windows key).
	pub(crate) const fn modifiers(self, keymap: Keymap) -> Modifiers {
		let m = self.mods;
		match keymap {
			Keymap::Apple => Modifiers {
				shift:     m.shift,
				secondary: m.ctrl,
				alt:       m.alt,
				primary:   m.shortcut || m.meta,
				alt_right: false,
			},
			Keymap::Pc => Modifiers {
				shift:     m.shift,
				secondary: m.meta,
				alt:       m.alt,
				primary:   m.shortcut || m.ctrl,
				alt_right: false,
			},
		}
	}

	/// Whether a key-down of `key` with `mods` triggers it under `keymap`.
	/// Letters compare case-insensitively; a symbol typed with Shift
	/// (`CmdOrCtrl+Plus` is ⇧= on US layouts) matches without it. Either
	/// Option key matches.
	pub(crate) fn matches(self, key: Key, mods: Modifiers, keymap: Keymap) -> bool {
		if self.double_tapped().is_some() {
			return false;
		}
		let mods = Modifiers { alt_right: false, ..mods };
		let same_key = match (self.key, key) {
			(Key::Char(want), Key::Char(got)) => got.to_lowercase().eq(std::iter::once(want)),
			(want, got) => want == got,
		};
		if !same_key {
			return false;
		}
		let want = self.modifiers(keymap);
		want == mods
			|| matches!(self.key, Key::Char(ch) if !ch.is_alphabetic())
				&& !want.shift
				&& mods.shift
				&& Modifiers { shift: false, ..mods } == want
	}

	/// The macOS key-equivalent character (`NSMenuItem.keyEquivalent`,
	/// lowercase): the character, the control or private-use character of a
	/// named key, or `NSF<n>FunctionKey`; for a double tap the modifier's
	/// glyph, which AppKit draws after the same modifier (`⌘⌘`) and no key
	/// types, so it never performs it. `None` for keys macOS menus cannot
	/// show.
	#[cfg_attr(
		not(any(target_os = "macos", test)),
		expect(dead_code, reason = "only AppKit menus take key-equivalent characters")
	)]
	pub(crate) fn characters(self) -> Option<char> {
		if self.double_tapped().is_some() {
			let m = self.modifiers(Keymap::Apple);
			return [(m.primary, '⌘'), (m.secondary, '⌃'), (m.alt, '⌥'), (m.shift, '⇧')]
				.into_iter()
				.find_map(|(held, glyph)| held.then_some(glyph));
		}
		match self.key {
			Key::Char(ch) => Some(ch),
			Key::F(n) => function_key_characters(u32::from(n)),
			Key::Other(_) => None,
			named => named_characters(named),
		}
	}

	/// The shortcut as a menu shows it under `keymap`: `⌥⇧⌘Z` on Apple
	/// keyboards, `Ctrl+Alt+Shift+Z` elsewhere (the Windows, web and drawn
	/// Linux menus; AppKit draws its own), the Windows key `Win` (`Super` on
	/// Linux and Android); a double tap `⌘⌘`, `Ctrl Ctrl`.
	pub fn label(self, keymap: Keymap) -> String {
		let m = self.modifiers(keymap);
		let (mods, separator, repeat_separator) = match keymap {
			Keymap::Apple => {
				([(m.secondary, "⌃"), (m.alt, "⌥"), (m.shift, "⇧"), (m.primary, "⌘")], "", "")
			},
			Keymap::Pc => (
				[
					(m.primary, "accelerator.ctrl"),
					(m.secondary, WIN),
					(m.alt, "accelerator.alt"),
					(m.shift, "accelerator.shift"),
				],
				"+",
				" ",
			),
		};
		let mut held = mods
			.into_iter()
			.filter(|(held, _)| *held)
			.map(|(_, key)| match keymap {
				Keymap::Apple => Cow::Borrowed(key),
				Keymap::Pc => tr!(key),
			});
		if self.double_tapped().is_some() {
			let name = held.next().unwrap_or_default();
			return format!("{name}{repeat_separator}{name}");
		}
		let key = match keymap {
			Keymap::Apple => apple_key_label(self.key),
			Keymap::Pc => key_label(self.key),
		};
		let mut label = String::new();
		for name in held {
			label.push_str(&name);
			label.push_str(separator);
		}
		label.push_str(&key);
		label
	}
}

/// The message naming the Windows key in PC labels: Super where the
/// desktop calls it that.
const WIN: &str = if cfg!(any(target_os = "linux", target_os = "android")) {
	"accelerator.super"
} else {
	"accelerator.win"
};

/// A key as Apple menus draw it.
fn apple_key_label(key: Key) -> Cow<'static, str> {
	let glyph = match key {
		Key::Enter => "↩",
		Key::Escape => "⎋",
		Key::Tab => "⇥",
		Key::Backspace => "⌫",
		Key::Delete => "⌦",
		Key::Up => "↑",
		Key::Down => "↓",
		Key::Left => "←",
		Key::Right => "→",
		Key::Home => "↖",
		Key::End => "↘",
		Key::PageUp => "⇞",
		Key::PageDown => "⇟",
		Key::Char('+') => "+",
		_ => return key_label(key),
	};
	Cow::Borrowed(glyph)
}

/// A shortcut label as rendered in a menu, distinct from its parseable name.
fn key_label(key: Key) -> Cow<'static, str> {
	let name = match key {
		Key::Char('+') => "accelerator.plus",
		Key::Char(' ') | Key::Space => "accelerator.space",
		Key::Enter => "accelerator.enter",
		Key::Escape => "accelerator.escape",
		Key::Tab => "accelerator.tab",
		Key::Backspace => "accelerator.backspace",
		Key::Delete => "accelerator.delete",
		Key::Left => "accelerator.left",
		Key::Right => "accelerator.right",
		Key::Up => "accelerator.up",
		Key::Down => "accelerator.down",
		Key::Home => "accelerator.home",
		Key::End => "accelerator.end",
		Key::PageUp => "accelerator.page_up",
		Key::PageDown => "accelerator.page_down",
		Key::Other(code) => return Cow::Borrowed(code.name()),
		_ => return Cow::Owned(key_name(key)),
	};
	tr!(name)
}

/// A key's canonical name: uppercase letters, `Plus`, `F5`, `PageUp`, a
/// physical key's W3C name (`Insert`), …
fn key_name(key: Key) -> String {
	let name = match key {
		Key::Char('+') => "Plus",
		Key::Char(' ') | Key::Space => "Space",
		Key::Char(ch) => return ch.to_uppercase().collect(),
		Key::Enter => "Enter",
		Key::Escape => "Esc",
		Key::Tab => "Tab",
		Key::Backspace => "Backspace",
		Key::Delete => "Delete",
		Key::Left => "Left",
		Key::Right => "Right",
		Key::Up => "Up",
		Key::Down => "Down",
		Key::Home => "Home",
		Key::End => "End",
		Key::PageUp => "PageUp",
		Key::PageDown => "PageDown",
		Key::F(n) => return format!("F{n}"),
		Key::Other(code) => code.name(),
	};
	name.to_owned()
}

/// The key named `name` (case-insensitive).
fn parse_key(name: &str) -> Option<Key> {
	let mut chars = name.chars();
	if let (Some(ch), None) = (chars.next(), chars.next()) {
		return Some(Key::Char(ch.to_ascii_lowercase()));
	}
	let lower = name.to_ascii_lowercase();
	Some(match lower.as_str() {
		"plus" => Key::Char('+'),
		"space" => Key::Space,
		"tab" => Key::Tab,
		"enter" | "return" => Key::Enter,
		"esc" | "escape" => Key::Escape,
		"backspace" => Key::Backspace,
		"delete" | "del" => Key::Delete,
		"up" => Key::Up,
		"down" => Key::Down,
		"left" => Key::Left,
		"right" => Key::Right,
		"home" => Key::Home,
		"end" => Key::End,
		"pageup" => Key::PageUp,
		"pagedown" => Key::PageDown,
		_ => {
			if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
				return Code::function_key(n).map(|_| Key::F(n));
			}
			return Code::ALL
				.iter()
				.find(|code| code.name().eq_ignore_ascii_case(name))
				.map(|&code| Key::Other(code));
		},
	})
}

impl FromStr for Accelerator {
	type Err = AcceleratorError;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		let s = s.trim();
		// `Cmd++` names the `+` key like `Cmd+Plus`.
		let (mods, key) = match s.strip_suffix("++") {
			Some(rest) => (rest, "+"),
			None if s == "+" => ("", "+"),
			None => s.rsplit_once('+').unwrap_or(("", s)),
		};
		if key.is_empty() {
			return Err(AcceleratorError::MissingKey);
		}
		let mut held = AccelMods::default();
		for part in mods.split('+').filter(|part| !part.is_empty()) {
			*modifier(&mut held, part)
				.ok_or_else(|| AcceleratorError::UnknownModifier(part.to_owned()))? = true;
		}
		// A modifier after itself alone is a double tap; after others, or
		// alone, it names no key.
		let mut tapped = AccelMods::default();
		if let Some(flag) = modifier(&mut tapped, key) {
			*flag = true;
			return Self::double_tap(tapped)
				.filter(|_| held == tapped)
				.ok_or(AcceleratorError::MissingKey);
		}
		let key = parse_key(key).ok_or_else(|| AcceleratorError::UnknownKey(key.to_owned()))?;
		Ok(Self::new(key, held))
	}
}

/// The flag of `held` that modifier name `part` sets; `None` for a part
/// that names no modifier.
fn modifier<'a>(held: &'a mut AccelMods, part: &str) -> Option<&'a mut bool> {
	Some(match part.to_ascii_lowercase().as_str() {
		"cmdorctrl" | "commandorcontrol" => &mut held.shortcut,
		"ctrl" | "control" => &mut held.ctrl,
		"alt" | "option" => &mut held.alt,
		"shift" => &mut held.shift,
		"cmd" | "command" | "super" | "meta" => &mut held.meta,
		_ => return None,
	})
}

impl fmt::Display for Accelerator {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let m = self.mods;
		let mut last = "";
		for (held, name) in [
			(m.shortcut, "CmdOrCtrl"),
			(m.ctrl, "Ctrl"),
			(m.meta, "Meta"),
			(m.alt, "Alt"),
			(m.shift, "Shift"),
		] {
			if held {
				write!(f, "{name}+")?;
				last = name;
			}
		}
		// A double tap names its one modifier again as the key.
		match self.double_tapped() {
			Some(_) => f.write_str(last),
			None => f.write_str(&key_name(self.key)),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn parse(s: &str) -> Accelerator {
		s.parse().unwrap_or_else(|err| panic!("{s}: {err}"))
	}

	/// Modifiers from glyphs: `⇧` shift, `⌃` ctrl, `⌥` alt, `⌘` cmd.
	fn mods(glyphs: &str) -> Modifiers {
		Modifiers {
			shift:     glyphs.contains('⇧'),
			secondary: glyphs.contains('⌃'),
			alt:       glyphs.contains('⌥'),
			primary:   glyphs.contains('⌘'),
			alt_right: false,
		}
	}

	#[test]
	fn canonical_strings_round_trip() {
		for s in [
			"CmdOrCtrl+Shift+Z",
			"Ctrl+Meta+Alt+Shift+F12",
			"CmdOrCtrl+Plus",
			"Alt+Space",
			"CmdOrCtrl+,",
			"Esc",
			"Shift+PageDown",
		] {
			assert_eq!(parse(s).to_string(), s);
		}
	}

	#[test]
	fn aliases_and_case_parse_to_the_same_accelerator() {
		assert_eq!(parse("commandorcontrol+shift+z"), parse("CmdOrCtrl+Shift+Z"));
		assert_eq!(parse("Option+Return"), parse("Alt+Enter"));
		assert_eq!(parse("Command+Q"), parse("Super+q"));
		assert_eq!(parse("Cmd++"), parse("Cmd+Plus"));
		assert_eq!(parse("+").key, Key::Char('+'));
	}

	#[test]
	fn bad_strings_say_which_part_is_wrong() {
		assert_eq!("".parse::<Accelerator>(), Err(AcceleratorError::MissingKey));
		assert_eq!("Shift".parse::<Accelerator>(), Err(AcceleratorError::MissingKey));
		assert_eq!("Cmd+".parse::<Accelerator>(), Err(AcceleratorError::MissingKey));
		assert_eq!(
			"Hyper+A".parse::<Accelerator>(),
			Err(AcceleratorError::UnknownModifier("Hyper".into()))
		);
		assert_eq!("Cmd+F25".parse::<Accelerator>(), Err(AcceleratorError::UnknownKey("F25".into())));
		assert_eq!(
			"Cmd+Shift+Foo".parse::<Accelerator>(),
			Err(AcceleratorError::UnknownKey("Foo".into()))
		);
	}

	#[test]
	fn ctrl_and_meta_follow_the_physical_keys_of_each_keymap() {
		// Physical Control is `ctrl` on Macs and the shortcut key (`cmd`) on PCs.
		let ctrl = parse("Ctrl+K");
		assert_eq!(ctrl.modifiers(Keymap::Apple), mods("⌃"));
		assert_eq!(ctrl.modifiers(Keymap::Pc), mods("⌘"));
		// ⌘ on Macs, the Windows key (`ctrl`) on PCs.
		let meta = parse("Meta+K");
		assert_eq!(meta.modifiers(Keymap::Apple), mods("⌘"));
		assert_eq!(meta.modifiers(Keymap::Pc), mods("⌃"));
	}

	#[test]
	fn matching_needs_the_exact_modifiers() {
		let save = parse("CmdOrCtrl+S");
		assert!(save.matches(Key::Char('s'), mods("⌘"), Keymap::Apple));
		assert!(save.matches(Key::Char('S'), mods("⌘"), Keymap::Pc));
		assert!(!save.matches(Key::Char('s'), mods("⇧⌘"), Keymap::Apple));
		assert!(!save.matches(Key::Char('s'), mods(""), Keymap::Apple));
		assert!(!save.matches(Key::Char('d'), mods("⌘"), Keymap::Apple));
		let redo = parse("CmdOrCtrl+Shift+Z");
		assert!(redo.matches(Key::Char('Z'), mods("⇧⌘"), Keymap::Apple));
		assert!(!redo.matches(Key::Char('z'), mods("⌘"), Keymap::Apple));
	}

	#[test]
	fn shifted_symbols_match_with_or_without_shift_but_letters_do_not() {
		let zoom_in = parse("CmdOrCtrl+Plus");
		assert!(zoom_in.matches(Key::Char('+'), mods("⇧⌘"), Keymap::Apple));
		assert!(zoom_in.matches(Key::Char('+'), mods("⌘"), Keymap::Pc));
		let letter = parse("CmdOrCtrl+A");
		assert!(!letter.matches(Key::Char('A'), mods("⇧⌘"), Keymap::Apple));
	}

	/// What a PC keymap calls the Meta key on this platform.
	fn pc_meta() -> &'static str {
		if cfg!(any(target_os = "linux", target_os = "android")) {
			"Super"
		} else {
			"Win"
		}
	}

	#[test]
	fn labels_follow_platform_conventions() {
		let accel = parse("CmdOrCtrl+Alt+Shift+Z");
		assert_eq!(accel.label(Keymap::Apple), "⌥⇧⌘Z");
		assert_eq!(accel.label(Keymap::Pc), "Ctrl+Alt+Shift+Z");
		assert_eq!(parse("Ctrl+Meta+Backspace").label(Keymap::Apple), "⌃⌘⌫");
		let win = pc_meta();
		assert_eq!(parse("Ctrl+Meta+Backspace").label(Keymap::Pc), format!("Ctrl+{win}+Backspace"));
		assert_eq!(parse("F11").label(Keymap::Pc), "F11");
		assert_eq!(parse("CmdOrCtrl+Plus").label(Keymap::Apple), "⌘+");
		assert_eq!(parse("CmdOrCtrl+Plus").label(Keymap::Pc), "Ctrl+Plus");
	}

	#[test]
	fn a_modifier_after_itself_is_a_double_tap_shown_but_never_performed() {
		let twice = parse("CmdOrCtrl+CmdOrCtrl");
		assert_eq!(twice.double_tapped(), Some(AccelMods { shortcut: true, ..AccelMods::default() }));
		assert_eq!(twice.to_string(), "CmdOrCtrl+CmdOrCtrl");
		assert_eq!(parse("shift+SHIFT").to_string(), "Shift+Shift");
		assert_eq!(twice.label(Keymap::Apple), "⌘⌘");
		assert_eq!(twice.label(Keymap::Pc), "Ctrl Ctrl");
		let win = pc_meta();
		assert_eq!(parse("Meta+Meta").label(Keymap::Pc), format!("{win} {win}"));
		// AppKit draws ⌘ then the glyph, which no key types.
		assert_eq!(twice.characters(), Some('⌘'));
		assert_eq!(parse("Ctrl+Ctrl").characters(), Some('⌃'));
		// The modifier's own key down (its flag reported before or after
		// the change) performs nothing.
		for held in ["⌘", ""] {
			assert!(!twice.matches(Key::Other(Code::MetaLeft), mods(held), Keymap::Apple));
		}
		// After other modifiers, or alone, a modifier names no key.
		assert_eq!("Shift+Cmd".parse::<Accelerator>(), Err(AcceleratorError::MissingKey));
		assert_eq!("Alt+Shift+Shift".parse::<Accelerator>(), Err(AcceleratorError::MissingKey));
		assert_eq!(parse("Shift+S").double_tapped(), None);
	}

	#[test]
	fn key_equivalent_characters_are_appkits() {
		assert_eq!(parse("Cmd+Shift+N").characters(), Some('n'));
		assert_eq!(parse("Cmd+Backspace").characters(), Some('\u{7f}'));
		assert_eq!(parse("Cmd+Up").characters(), Some('\u{f700}'));
		assert_eq!(parse("F1").characters(), Some('\u{f704}'));
		assert_eq!(parse("F20").characters(), Some('\u{f717}'));
	}
}
