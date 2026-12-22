//! DOM keys as macOS keys: the virtual key code, characters and flags of
//! the `NSEvent` a [`WebInput::Key`](crate::WebInput::Key) step plays into a
//! page. Printable characters map to the US ANSI layout's keys (the physical
//! key the DOM `code` reports), whatever layout is active.

use crate::{
	Code, Key, conventions,
	keycodes::{self, vk},
};

/// The key code of characters no US key types (`Stroke::code`).
const UNKNOWN: u16 = u16::MAX;

/// A modifier key: its `flagsChanged:` event sets or clears this flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
	/// Shift.
	Shift,
	/// Control.
	Control,
	/// Option.
	Option,
	/// Command.
	Command,
	/// Caps Lock.
	CapsLock,
	/// The Fn key.
	Function,
}

/// What a key's `NSEvent` carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
	/// The `kVK_*` virtual key code ([`UNKNOWN`] for characters no
	/// US key types).
	pub code:     u16,
	/// `NSEvent.characters`: what a press types.
	pub chars:    String,
	/// `NSEvent.charactersIgnoringModifiers`.
	pub bare:     String,
	/// The modifier it is (played as `flagsChanged:`).
	pub modifier: Option<Modifier>,
	/// A navigation or function key (`NSEventModifierFlagFunction`).
	pub function: bool,
	/// A keypad or arrow key (`NSEventModifierFlagNumericPad`).
	pub keypad:   bool,
}

impl Stroke {
	/// A key of code `code` typing `ch` (nothing for `None`).
	fn new(code: u16, ch: Option<char>) -> Self {
		let chars = ch.map_or_default(String::from);
		Self { code, bare: chars.clone(), chars, modifier: None, function: false, keypad: false }
	}

	/// A modifier key of code `code`.
	const fn modifier(code: u16, modifier: Modifier) -> Self {
		Self {
			code,
			chars: String::new(),
			bare: String::new(),
			modifier: Some(modifier),
			function: false,
			keypad: false,
		}
	}

	/// Flags it as a navigation or function key.
	const fn function(mut self) -> Self {
		self.function = true;
		self
	}

	/// Flags it as a keypad key.
	const fn keypad(mut self) -> Self {
		self.keypad = true;
		self
	}
}

/// The stroke of DOM key value `key`, at the physical key DOM `code` names
/// when given, typing `text` when given (else `key` itself when it is one
/// character, or the control or `NSFunctionKey` character of a named key).
///
/// # Errors
/// A named key macOS has no key for, or a `code` it does not know.
pub fn stroke(key: &str, code: Option<&str>, text: Option<&str>) -> Result<Stroke, String> {
	let mut stroke = named(key, code)
		.or_else(|| single(key).map(|ch| Stroke::new(ansi_code(ch).unwrap_or(UNKNOWN), Some(ch))))
		.ok_or_else(|| format!("unknown key {key:?}"))?;
	if let Some(code) = code {
		let at = keycodes::from_dom(code);
		stroke.code = keycodes::to_mac(at).ok_or_else(|| format!("unknown key code {code:?}"))?;
		stroke.keypad |= at.is_keypad();
	}
	if let Some(text) = text {
		text.clone_into(&mut stroke.chars);
	}
	Ok(stroke)
}

/// The only character of `key`, when it has exactly one.
fn single(key: &str) -> Option<char> {
	let mut chars = key.chars();
	let ch = chars.next()?;
	chars.next().is_none().then_some(ch)
}

/// The US key typing `ch`, shifted or not.
fn ansi_code(ch: char) -> Option<u16> {
	if ch == ' ' {
		return Some(vk::SPACE);
	}
	Code::us_key(ch).and_then(|(code, _)| keycodes::to_mac(code))
}

/// The stroke of a named DOM key (`Enter`, `ArrowLeft`, `Shift`, `F5`);
/// `code` picks a modifier's side.
fn named(key: &str, code: Option<&str>) -> Option<Stroke> {
	let right = code.is_some_and(|code| code.ends_with("Right"));
	let side = |left: u16, right_code: u16| if right { right_code } else { left };
	let with = |code: u16, key: Key| Stroke::new(code, conventions::named_characters(key));
	Some(match key {
		"Enter" => with(vk::RETURN, Key::Enter),
		"Tab" => with(vk::TAB, Key::Tab),
		"Backspace" => with(vk::DELETE, Key::Backspace),
		"Escape" => with(vk::ESCAPE, Key::Escape),
		"Delete" => with(vk::FORWARD_DELETE, Key::Delete).function(),
		"Home" => with(vk::HOME, Key::Home).function(),
		"End" => with(vk::END, Key::End).function(),
		"PageUp" => with(vk::PAGE_UP, Key::PageUp).function(),
		"PageDown" => with(vk::PAGE_DOWN, Key::PageDown).function(),
		"ArrowUp" => with(vk::UP, Key::Up).function().keypad(),
		"ArrowDown" => with(vk::DOWN, Key::Down).function().keypad(),
		"ArrowLeft" => with(vk::LEFT, Key::Left).function().keypad(),
		"ArrowRight" => with(vk::RIGHT, Key::Right).function().keypad(),
		// `NSHelpFunctionKey`, `NSMenuFunctionKey`, `NSClearLineFunctionKey`.
		"Insert" | "Help" => Stroke::new(vk::HELP, Some('\u{f746}')).function(),
		"ContextMenu" => Stroke::new(vk::CONTEXT_MENU, Some('\u{f735}')).function(),
		"Clear" => Stroke::new(0x47, Some('\u{f739}')).keypad(),
		"Shift" => Stroke::modifier(side(vk::SHIFT, vk::RIGHT_SHIFT), Modifier::Shift),
		"Control" => Stroke::modifier(side(vk::CONTROL, vk::RIGHT_CONTROL), Modifier::Control),
		"Alt" | "AltGraph" => Stroke::modifier(side(vk::OPTION, vk::RIGHT_OPTION), Modifier::Option),
		"Meta" => Stroke::modifier(side(vk::COMMAND, vk::RIGHT_COMMAND), Modifier::Command),
		"CapsLock" => Stroke::modifier(vk::CAPS_LOCK, Modifier::CapsLock),
		"Fn" => Stroke::modifier(vk::FUNCTION, Modifier::Function),
		function => {
			let n = function.strip_prefix('F')?.parse::<u8>().ok()?;
			let code = keycodes::to_mac(Code::function_key(n)?)?;
			Stroke::new(code, conventions::function_key_characters(n.into())).function()
		},
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn characters_map_to_their_us_keys_shifted_or_not() {
		let a = stroke("a", None, None).expect("a");
		assert_eq!((a.code, a.chars.as_str(), a.bare.as_str()), (0x00, "a", "a"));
		assert_eq!(stroke("A", None, None).expect("A").code, 0x00);
		assert_eq!(stroke("?", None, None).expect("?").code, 0x2c);
		assert_eq!(stroke(" ", None, None).expect("space").code, vk::SPACE);
		let accented = stroke("é", None, None).expect("é");
		assert_eq!((accented.code, accented.chars.as_str()), (UNKNOWN, "é"));
	}

	#[test]
	fn named_keys_carry_their_appkit_characters_and_flags() {
		let enter = stroke("Enter", None, None).expect("Enter");
		assert_eq!((enter.code, enter.chars.as_str(), enter.function), (vk::RETURN, "\r", false));
		let left = stroke("ArrowLeft", None, None).expect("ArrowLeft");
		assert_eq!((left.code, left.chars.as_str()), (vk::LEFT, "\u{f702}"));
		assert!(left.function && left.keypad);
		let f5 = stroke("F5", None, None).expect("F5");
		assert_eq!((f5.code, f5.chars.as_str(), f5.function), (vk::F5, "\u{f708}", true));
		assert!(stroke("Hyper", None, None).is_err());
		assert!(stroke("F0", None, None).is_err());
	}

	#[test]
	fn modifiers_pick_their_side_by_code() {
		let shift = stroke("Shift", Some("ShiftRight"), None).expect("Shift");
		assert_eq!((shift.code, shift.modifier), (vk::RIGHT_SHIFT, Some(Modifier::Shift)));
		let meta = stroke("Meta", None, None).expect("Meta");
		assert_eq!((meta.code, meta.modifier), (vk::COMMAND, Some(Modifier::Command)));
		assert!(meta.chars.is_empty());
	}

	#[test]
	fn codes_and_text_override_the_key() {
		let one = stroke("1", Some("Numpad1"), None).expect("Numpad1");
		assert_eq!((one.code, one.keypad, one.chars.as_str()), (0x53, true, "1"));
		let q = stroke("a", Some("KeyQ"), Some("à")).expect("KeyQ");
		assert_eq!((q.code, q.chars.as_str(), q.bare.as_str()), (0x0c, "à", "a"));
		assert_eq!(stroke("-", Some("Minus"), None).expect("Minus").code, 0x1b);
		assert!(stroke("a", Some("KeyAB"), None).is_err());
	}
}
