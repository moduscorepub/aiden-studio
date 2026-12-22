//! Physical keys: USB HID usage ids (Keyboard/Keypad page 0x07) on the
//! wire, and the tables that turn them into each host's own key codes.
//!
//! A viewer reports the key at a position of a US ANSI keyboard whatever
//! its layout ([`Code::from_key`] reads the W3C key codes Aiden's UI
//! reports on every platform); the host types what that key types on its
//! own layout. Text that must arrive as is goes as
//! [`crate::proto::Request::Text`] instead.

use aiden_input::Code as KeyCode;

/// A physical key: its USB HID usage id on the Keyboard/Keypad page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Code(pub u16);

impl Code {
	/// Left Option / Alt.
	pub const LEFT_ALT: Self = Self(0xe2);
	/// Left Control.
	pub const LEFT_CONTROL: Self = Self(0xe0);
	/// Left Command / Windows / Super.
	pub const LEFT_META: Self = Self(0xe3);
	/// Left Shift.
	pub const LEFT_SHIFT: Self = Self(0xe1);
	/// Right Option / Alt.
	pub const RIGHT_ALT: Self = Self(0xe6);
	/// Right Control.
	pub const RIGHT_CONTROL: Self = Self(0xe4);
	/// Right Command / Windows / Super.
	pub const RIGHT_META: Self = Self(0xe7);
	/// Right Shift.
	pub const RIGHT_SHIFT: Self = Self(0xe5);

	/// The key at W3C `KeyboardEvent.code` `key`; `None` for keys with no
	/// HID key (Fn, unidentified keys).
	pub const fn from_key(key: KeyCode) -> Option<Self> {
		use KeyCode as K;
		let hid = match key {
			K::KeyA => 0x04,
			K::KeyB => 0x05,
			K::KeyC => 0x06,
			K::KeyD => 0x07,
			K::KeyE => 0x08,
			K::KeyF => 0x09,
			K::KeyG => 0x0a,
			K::KeyH => 0x0b,
			K::KeyI => 0x0c,
			K::KeyJ => 0x0d,
			K::KeyK => 0x0e,
			K::KeyL => 0x0f,
			K::KeyM => 0x10,
			K::KeyN => 0x11,
			K::KeyO => 0x12,
			K::KeyP => 0x13,
			K::KeyQ => 0x14,
			K::KeyR => 0x15,
			K::KeyS => 0x16,
			K::KeyT => 0x17,
			K::KeyU => 0x18,
			K::KeyV => 0x19,
			K::KeyW => 0x1a,
			K::KeyX => 0x1b,
			K::KeyY => 0x1c,
			K::KeyZ => 0x1d,
			K::Digit1 => 0x1e,
			K::Digit2 => 0x1f,
			K::Digit3 => 0x20,
			K::Digit4 => 0x21,
			K::Digit5 => 0x22,
			K::Digit6 => 0x23,
			K::Digit7 => 0x24,
			K::Digit8 => 0x25,
			K::Digit9 => 0x26,
			K::Digit0 => 0x27,
			K::Enter => 0x28,
			K::Escape => 0x29,
			K::Backspace => 0x2a,
			K::Tab => 0x2b,
			K::Space => 0x2c,
			K::Minus => 0x2d,
			K::Equal => 0x2e,
			K::BracketLeft => 0x2f,
			K::BracketRight => 0x30,
			K::Backslash => 0x31,
			K::Semicolon => 0x33,
			K::Quote => 0x34,
			K::Backquote => 0x35,
			K::Comma => 0x36,
			K::Period => 0x37,
			K::Slash => 0x38,
			K::CapsLock => 0x39,
			K::F1 => 0x3a,
			K::F2 => 0x3b,
			K::F3 => 0x3c,
			K::F4 => 0x3d,
			K::F5 => 0x3e,
			K::F6 => 0x3f,
			K::F7 => 0x40,
			K::F8 => 0x41,
			K::F9 => 0x42,
			K::F10 => 0x43,
			K::F11 => 0x44,
			K::F12 => 0x45,
			K::Insert => 0x49,
			K::Home => 0x4a,
			K::PageUp => 0x4b,
			K::Delete => 0x4c,
			K::End => 0x4d,
			K::PageDown => 0x4e,
			K::ArrowRight => 0x4f,
			K::ArrowLeft => 0x50,
			K::ArrowDown => 0x51,
			K::ArrowUp => 0x52,
			K::NumLock => 0x53,
			K::NumpadDivide => 0x54,
			K::NumpadMultiply => 0x55,
			K::NumpadSubtract => 0x56,
			K::NumpadAdd => 0x57,
			K::NumpadEnter => 0x58,
			K::Numpad1 => 0x59,
			K::Numpad2 => 0x5a,
			K::Numpad3 => 0x5b,
			K::Numpad4 => 0x5c,
			K::Numpad5 => 0x5d,
			K::Numpad6 => 0x5e,
			K::Numpad7 => 0x5f,
			K::Numpad8 => 0x60,
			K::Numpad9 => 0x61,
			K::Numpad0 => 0x62,
			K::NumpadDecimal => 0x63,
			K::IntlBackslash => 0x64,
			K::ContextMenu => 0x65,
			K::NumpadEqual => 0x67,
			K::F13 => 0x68,
			K::F14 => 0x69,
			K::F15 => 0x6a,
			K::F16 => 0x6b,
			K::F17 => 0x6c,
			K::F18 => 0x6d,
			K::F19 => 0x6e,
			K::F20 => 0x6f,
			K::AudioVolumeMute => 0x7f,
			K::AudioVolumeUp => 0x80,
			K::AudioVolumeDown => 0x81,
			K::NumpadComma => 0x85,
			K::IntlRo => 0x87,
			K::IntlYen => 0x89,
			K::Lang1 => 0x90,
			K::Lang2 => 0x91,
			K::ControlLeft => 0xe0,
			K::ShiftLeft => 0xe1,
			K::AltLeft => 0xe2,
			K::MetaLeft => 0xe3,
			K::ControlRight => 0xe4,
			K::ShiftRight => 0xe5,
			K::AltRight => 0xe6,
			K::MetaRight => 0xe7,
			K::Fn | K::Unidentified => return None,
		};
		Some(Self(hid))
	}

	/// Its macOS virtual key code (`kVK_*`).
	pub fn mac(self) -> Option<u16> {
		self.row().map(|row| row.1).filter(|&kvk| kvk != NO)
	}

	/// Its Linux evdev code (`KEY_*`): what the Wayland portal takes; X11
	/// key codes are this plus 8.
	pub fn evdev(self) -> Option<u16> {
		self.row().map(|row| row.2).filter(|&key| key != NO)
	}

	/// Its Windows scan code (set 1) and whether it is an extended (`E0`)
	/// key, for `SendInput` with `KEYEVENTF_SCANCODE`.
	pub fn windows(self) -> Option<(u16, bool)> {
		self
			.row()
			.map(|row| row.3)
			.filter(|&scan| scan != NO)
			.map(|scan| (scan & 0xff, scan & 0xff00 == 0xe000))
	}

	/// Its row of [`KEYS`].
	fn row(self) -> Option<&'static (u16, u16, u16, u16)> {
		let row = *BY_HID.get(usize::from(self.0))?;
		(row != EMPTY).then(|| &KEYS[usize::from(row)])
	}
}

/// No code on that host.
const NO: u16 = 0xffff;

/// Every key: HID usage, macOS `kVK_*`, Linux evdev `KEY_*`, Windows set-1
/// scan code (`0xe0__` for extended keys); [`NO`] where the host has none.
/// Sorted by HID usage; one row per key so the columns cannot drift apart.
///
/// The non-US `#` key shares the US backslash key's evdev and scan codes
/// (both hosts report the two alike) and has no macOS code of its own; the
/// Mac's Help key sits where Insert does.
#[rustfmt::skip]
const KEYS: &[(u16, u16, u16, u16)] = &[
	(0x04, 0x00,  30, 0x1e),   // A
	(0x05, 0x0b,  48, 0x30),   // B
	(0x06, 0x08,  46, 0x2e),   // C
	(0x07, 0x02,  32, 0x20),   // D
	(0x08, 0x0e,  18, 0x12),   // E
	(0x09, 0x03,  33, 0x21),   // F
	(0x0a, 0x05,  34, 0x22),   // G
	(0x0b, 0x04,  35, 0x23),   // H
	(0x0c, 0x22,  23, 0x17),   // I
	(0x0d, 0x26,  36, 0x24),   // J
	(0x0e, 0x28,  37, 0x25),   // K
	(0x0f, 0x25,  38, 0x26),   // L
	(0x10, 0x2e,  50, 0x32),   // M
	(0x11, 0x2d,  49, 0x31),   // N
	(0x12, 0x1f,  24, 0x18),   // O
	(0x13, 0x23,  25, 0x19),   // P
	(0x14, 0x0c,  16, 0x10),   // Q
	(0x15, 0x0f,  19, 0x13),   // R
	(0x16, 0x01,  31, 0x1f),   // S
	(0x17, 0x11,  20, 0x14),   // T
	(0x18, 0x20,  22, 0x16),   // U
	(0x19, 0x09,  47, 0x2f),   // V
	(0x1a, 0x0d,  17, 0x11),   // W
	(0x1b, 0x07,  45, 0x2d),   // X
	(0x1c, 0x10,  21, 0x15),   // Y
	(0x1d, 0x06,  44, 0x2c),   // Z
	(0x1e, 0x12,   2, 0x02),   // 1
	(0x1f, 0x13,   3, 0x03),   // 2
	(0x20, 0x14,   4, 0x04),   // 3
	(0x21, 0x15,   5, 0x05),   // 4
	(0x22, 0x17,   6, 0x06),   // 5
	(0x23, 0x16,   7, 0x07),   // 6
	(0x24, 0x1a,   8, 0x08),   // 7
	(0x25, 0x1c,   9, 0x09),   // 8
	(0x26, 0x19,  10, 0x0a),   // 9
	(0x27, 0x1d,  11, 0x0b),   // 0
	(0x28, 0x24,  28, 0x1c),   // Return
	(0x29, 0x35,   1, 0x01),   // Escape
	(0x2a, 0x33,  14, 0x0e),   // Backspace
	(0x2b, 0x30,  15, 0x0f),   // Tab
	(0x2c, 0x31,  57, 0x39),   // Space
	(0x2d, 0x1b,  12, 0x0c),   // -
	(0x2e, 0x18,  13, 0x0d),   // =
	(0x2f, 0x21,  26, 0x1a),   // [
	(0x30, 0x1e,  27, 0x1b),   // ]
	(0x31, 0x2a,  43, 0x2b),   // \
	(0x32,   NO,  43, 0x2b),   // Non-US #
	(0x33, 0x29,  39, 0x27),   // ;
	(0x34, 0x27,  40, 0x28),   // '
	(0x35, 0x32,  41, 0x29),   // `
	(0x36, 0x2b,  51, 0x33),   // ,
	(0x37, 0x2f,  52, 0x34),   // .
	(0x38, 0x2c,  53, 0x35),   // /
	(0x39, 0x39,  58, 0x3a),   // Caps Lock
	(0x3a, 0x7a,  59, 0x3b),   // F1
	(0x3b, 0x78,  60, 0x3c),   // F2
	(0x3c, 0x63,  61, 0x3d),   // F3
	(0x3d, 0x76,  62, 0x3e),   // F4
	(0x3e, 0x60,  63, 0x3f),   // F5
	(0x3f, 0x61,  64, 0x40),   // F6
	(0x40, 0x62,  65, 0x41),   // F7
	(0x41, 0x64,  66, 0x42),   // F8
	(0x42, 0x65,  67, 0x43),   // F9
	(0x43, 0x6d,  68, 0x44),   // F10
	(0x44, 0x67,  87, 0x57),   // F11
	(0x45, 0x6f,  88, 0x58),   // F12
	(0x46,   NO,  99, 0xe037), // Print Screen
	(0x47,   NO,  70, 0x46),   // Scroll Lock
	(0x48,   NO, 119, 0x45),   // Pause
	(0x49, 0x72, 110, 0xe052), // Insert (Help on a Mac keyboard)
	(0x4a, 0x73, 102, 0xe047), // Home
	(0x4b, 0x74, 104, 0xe049), // Page Up
	(0x4c, 0x75, 111, 0xe053), // Delete (forward)
	(0x4d, 0x77, 107, 0xe04f), // End
	(0x4e, 0x79, 109, 0xe051), // Page Down
	(0x4f, 0x7c, 106, 0xe04d), // Right
	(0x50, 0x7b, 105, 0xe04b), // Left
	(0x51, 0x7d, 108, 0xe050), // Down
	(0x52, 0x7e, 103, 0xe048), // Up
	(0x53, 0x47,  69, 0xe045), // Num Lock (Clear on a Mac keyboard)
	(0x54, 0x4b,  98, 0xe035), // Keypad /
	(0x55, 0x43,  55, 0x37),   // Keypad *
	(0x56, 0x4e,  74, 0x4a),   // Keypad -
	(0x57, 0x45,  78, 0x4e),   // Keypad +
	(0x58, 0x4c,  96, 0xe01c), // Keypad Enter
	(0x59, 0x53,  79, 0x4f),   // Keypad 1
	(0x5a, 0x54,  80, 0x50),   // Keypad 2
	(0x5b, 0x55,  81, 0x51),   // Keypad 3
	(0x5c, 0x56,  75, 0x4b),   // Keypad 4
	(0x5d, 0x57,  76, 0x4c),   // Keypad 5
	(0x5e, 0x58,  77, 0x4d),   // Keypad 6
	(0x5f, 0x59,  71, 0x47),   // Keypad 7
	(0x60, 0x5b,  72, 0x48),   // Keypad 8
	(0x61, 0x5c,  73, 0x49),   // Keypad 9
	(0x62, 0x52,  82, 0x52),   // Keypad 0
	(0x63, 0x41,  83, 0x53),   // Keypad .
	(0x64, 0x0a,  86, 0x56),   // Non-US \ (§ on a Mac ISO keyboard)
	(0x65, 0x6e, 127, 0xe05d), // Application / Menu
	(0x66,   NO, 116, 0xe05e), // Power
	(0x67, 0x51, 117, 0x59),   // Keypad =
	(0x68, 0x69, 183, 0x64),   // F13
	(0x69, 0x6b, 184, 0x65),   // F14
	(0x6a, 0x71, 185, 0x66),   // F15
	(0x6b, 0x6a, 186, 0x67),   // F16
	(0x6c, 0x40, 187, 0x68),   // F17
	(0x6d, 0x4f, 188, 0x69),   // F18
	(0x6e, 0x50, 189, 0x6a),   // F19
	(0x6f, 0x5a, 190, 0x6b),   // F20
	(0x70,   NO, 191, 0x6c),   // F21
	(0x71,   NO, 192, 0x6d),   // F22
	(0x72,   NO, 193, 0x6e),   // F23
	(0x73,   NO, 194, 0x76),   // F24
	(0x75,   NO, 138, 0xe03b), // Help
	(0x7f, 0x4a, 113, 0xe020), // Mute
	(0x80, 0x48, 115, 0xe030), // Volume Up
	(0x81, 0x49, 114, 0xe02e), // Volume Down
	(0x85, 0x5f, 121, 0x7e),   // Keypad , (JIS)
	(0x87, 0x5e,  89, 0x73),   // International1: Ro (JIS _)
	(0x88,   NO,  93, 0x70),   // International2: Katakana/Hiragana
	(0x89, 0x5d, 124, 0x7d),   // International3: Yen
	(0x8a,   NO,  92, 0x79),   // International4: Henkan
	(0x8b,   NO,  94, 0x7b),   // International5: Muhenkan
	(0x90, 0x68, 122, 0x72),   // Lang1: Hangul, Kana on a Mac
	(0x91, 0x66, 123, 0x71),   // Lang2: Hanja, Eisu on a Mac
	(0xe0, 0x3b,  29, 0x1d),   // Left Control
	(0xe1, 0x38,  42, 0x2a),   // Left Shift
	(0xe2, 0x3a,  56, 0x38),   // Left Option / Alt
	(0xe3, 0x37, 125, 0xe05b), // Left Command / Windows
	(0xe4, 0x3e,  97, 0xe01d), // Right Control
	(0xe5, 0x3c,  54, 0x36),   // Right Shift
	(0xe6, 0x3d, 100, 0xe038), // Right Option / AltGr
	(0xe7, 0x36, 126, 0xe05c), // Right Command / Windows
];

/// No row in a lookup table.
const EMPTY: u8 = u8::MAX;

/// [`KEYS`] row by HID usage. Building it checks the table: sorted, one row
/// per usage.
const BY_HID: [u8; 0xe8] = {
	assert!(KEYS.len() < EMPTY as usize, "rows are indexed by u8");
	let mut table = [EMPTY; 0xe8];
	let mut i = 0;
	while i < KEYS.len() {
		assert!(i == 0 || KEYS[i - 1].0 < KEYS[i].0, "KEYS must be sorted by HID usage");
		table[KEYS[i].0 as usize] = i as u8;
		i += 1;
	}
	table
};

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_key_code_but_fn_is_a_table_key() {
		for &key in KeyCode::ALL {
			let code = Code::from_key(key);
			if matches!(key, KeyCode::Fn | KeyCode::Unidentified) {
				assert_eq!(code, None, "{key:?}");
			} else {
				assert!(code.is_some_and(|c| c.row().is_some()), "{key:?}");
			}
		}
	}

	#[test]
	fn columns_match_each_host() {
		let a = Code(0x04);
		assert_eq!((a.mac(), a.evdev(), a.windows()), (Some(0x00), Some(30), Some((0x1e, false))));
		assert_eq!(Code::from_key(KeyCode::KeyA), Some(a));
		let left = Code(0x50);
		assert_eq!(
			(left.mac(), left.evdev(), left.windows()),
			(Some(0x7b), Some(105), Some((0x4b, true)))
		);
		let meta = Code::RIGHT_META;
		assert_eq!(
			(meta.mac(), meta.evdev(), meta.windows()),
			(Some(0x36), Some(126), Some((0x5c, true)))
		);
		assert_eq!(Code(0x58).windows(), Some((0x1c, true)), "keypad Enter is extended");
		assert_eq!(Code(0x28).windows(), Some((0x1c, false)), "Return is not");
		assert_eq!(Code::from_key(KeyCode::NumLock), Some(Code(0x53)), "keypad Clear");
		assert_eq!(Code::from_key(KeyCode::Insert), Some(Code(0x49)), "Help types Insert");
		// Keys some hosts lack.
		assert_eq!(Code(0x46).mac(), None);
		assert_eq!(Code(0x46).windows(), Some((0x37, true)));
		assert_eq!(Code(0x32).evdev(), Code(0x31).evdev(), "non-US # shares backslash");
		// Usages that are no key at all.
		for code in [Code(0), Code(0x03), Code(0x74), Code(0xe8), Code(0xffff)] {
			assert_eq!((code.mac(), code.evdev(), code.windows()), (None, None, None), "{code:?}");
		}
	}

	#[test]
	fn modifiers_have_every_code() {
		for hid in 0xe0..=0xe7 {
			let code = Code(hid);
			assert!(code.mac().is_some() && code.evdev().is_some() && code.windows().is_some());
		}
	}
}
