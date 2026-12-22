//! Physical keys across hosts: each [`Code`]'s USB HID usage (iOS
//! `UIKey.keyCode`), evdev code (Linux), Set 1 scan code with the `0xE0`
//! prefix of extended keys (Windows `lParam`) and macOS `kVK_*` code
//! (Chromium's `dom_code_data.inc` columns); the DOM `code` is its name.

use aiden_input::Code;

/// macOS virtual key codes (`kVK_*` from Carbon's `Events.h`) the macOS host
/// names keys by.
#[allow(dead_code, reason = "the macOS host uses a subset")]
pub mod vk {
	pub const RETURN: u16 = 36;
	pub const TAB: u16 = 48;
	pub const SPACE: u16 = 49;
	pub const DELETE: u16 = 51;
	pub const ESCAPE: u16 = 53;
	pub const RIGHT_COMMAND: u16 = 54;
	pub const COMMAND: u16 = 55;
	pub const SHIFT: u16 = 56;
	pub const CAPS_LOCK: u16 = 57;
	pub const OPTION: u16 = 58;
	pub const CONTROL: u16 = 59;
	pub const RIGHT_SHIFT: u16 = 60;
	pub const RIGHT_OPTION: u16 = 61;
	pub const RIGHT_CONTROL: u16 = 62;
	pub const FUNCTION: u16 = 63;
	pub const F17: u16 = 64;
	pub const KEYPAD_ENTER: u16 = 76;
	pub const F18: u16 = 79;
	pub const F19: u16 = 80;
	pub const F20: u16 = 90;
	pub const F5: u16 = 96;
	pub const F6: u16 = 97;
	pub const F7: u16 = 98;
	pub const F3: u16 = 99;
	pub const F8: u16 = 100;
	pub const F9: u16 = 101;
	pub const F11: u16 = 103;
	pub const F13: u16 = 105;
	pub const F16: u16 = 106;
	pub const F14: u16 = 107;
	pub const F10: u16 = 109;
	pub const CONTEXT_MENU: u16 = 110;
	pub const F12: u16 = 111;
	pub const F15: u16 = 113;
	pub const HELP: u16 = 114;
	pub const HOME: u16 = 115;
	pub const PAGE_UP: u16 = 116;
	pub const FORWARD_DELETE: u16 = 117;
	pub const F4: u16 = 118;
	pub const END: u16 = 119;
	pub const F2: u16 = 120;
	pub const PAGE_DOWN: u16 = 121;
	pub const F1: u16 = 122;
	pub const LEFT: u16 = 123;
	pub const RIGHT: u16 = 124;
	pub const DOWN: u16 = 125;
	pub const UP: u16 = 126;
	/// `kVK_ISO_Section`: the extra key of ISO keyboards, left of Z.
	pub const ISO_SECTION: u16 = 0x0a;
}

/// The `mac` column of a key macOS has no code for (`kVK_ANSI_A` is 0).
const NO_MAC: u16 = u16::MAX;

/// One physical key's codes; 0 ([`NO_MAC`] for `mac`) where a host has no
/// code for it.
struct Row {
	/// The key.
	code:  Code,
	/// USB HID usage on the keyboard page.
	hid:   u16,
	/// `linux/input-event-codes.h` code.
	evdev: u16,
	/// Windows scan code (`0xE0xx` for extended keys).
	scan:  u16,
	/// `kVK_*` code.
	mac:   u16,
}

/// A table row.
const fn row(code: Code, hid: u16, evdev: u16, scan: u16, mac: u16) -> Row {
	Row { code, hid, evdev, scan, mac }
}

/// Every key, by HID usage. A key's first row holds the codes the host
/// reports it by; later rows of the same key are other keys hosts read as
/// it.
const KEYS: [Row; 122] = [
	row(Code::KeyA, 0x04, 30, 0x1e, 0x00),
	row(Code::KeyB, 0x05, 48, 0x30, 0x0b),
	row(Code::KeyC, 0x06, 46, 0x2e, 0x08),
	row(Code::KeyD, 0x07, 32, 0x20, 0x02),
	row(Code::KeyE, 0x08, 18, 0x12, 0x0e),
	row(Code::KeyF, 0x09, 33, 0x21, 0x03),
	row(Code::KeyG, 0x0a, 34, 0x22, 0x05),
	row(Code::KeyH, 0x0b, 35, 0x23, 0x04),
	row(Code::KeyI, 0x0c, 23, 0x17, 0x22),
	row(Code::KeyJ, 0x0d, 36, 0x24, 0x26),
	row(Code::KeyK, 0x0e, 37, 0x25, 0x28),
	row(Code::KeyL, 0x0f, 38, 0x26, 0x25),
	row(Code::KeyM, 0x10, 50, 0x32, 0x2e),
	row(Code::KeyN, 0x11, 49, 0x31, 0x2d),
	row(Code::KeyO, 0x12, 24, 0x18, 0x1f),
	row(Code::KeyP, 0x13, 25, 0x19, 0x23),
	row(Code::KeyQ, 0x14, 16, 0x10, 0x0c),
	row(Code::KeyR, 0x15, 19, 0x13, 0x0f),
	row(Code::KeyS, 0x16, 31, 0x1f, 0x01),
	row(Code::KeyT, 0x17, 20, 0x14, 0x11),
	row(Code::KeyU, 0x18, 22, 0x16, 0x20),
	row(Code::KeyV, 0x19, 47, 0x2f, 0x09),
	row(Code::KeyW, 0x1a, 17, 0x11, 0x0d),
	row(Code::KeyX, 0x1b, 45, 0x2d, 0x07),
	row(Code::KeyY, 0x1c, 21, 0x15, 0x10),
	row(Code::KeyZ, 0x1d, 44, 0x2c, 0x06),
	row(Code::Digit1, 0x1e, 2, 0x02, 0x12),
	row(Code::Digit2, 0x1f, 3, 0x03, 0x13),
	row(Code::Digit3, 0x20, 4, 0x04, 0x14),
	row(Code::Digit4, 0x21, 5, 0x05, 0x15),
	row(Code::Digit5, 0x22, 6, 0x06, 0x17),
	row(Code::Digit6, 0x23, 7, 0x07, 0x16),
	row(Code::Digit7, 0x24, 8, 0x08, 0x1a),
	row(Code::Digit8, 0x25, 9, 0x09, 0x1c),
	row(Code::Digit9, 0x26, 10, 0x0a, 0x19),
	row(Code::Digit0, 0x27, 11, 0x0b, 0x1d),
	row(Code::Enter, 0x28, 28, 0x1c, vk::RETURN),
	row(Code::Escape, 0x29, 1, 0x01, vk::ESCAPE),
	row(Code::Backspace, 0x2a, 14, 0x0e, vk::DELETE),
	row(Code::Tab, 0x2b, 15, 0x0f, vk::TAB),
	row(Code::Space, 0x2c, 57, 0x39, vk::SPACE),
	row(Code::Minus, 0x2d, 12, 0x0c, 0x1b),
	row(Code::Equal, 0x2e, 13, 0x0d, 0x18),
	row(Code::BracketLeft, 0x2f, 26, 0x1a, 0x21),
	row(Code::BracketRight, 0x30, 27, 0x1b, 0x1e),
	row(Code::Backslash, 0x31, 43, 0x2b, 0x2a),
	// ISO keyboards' key left of Return: evdev, Windows and the DOM report
	// it as the backslash key.
	row(Code::Backslash, 0x32, 0, 0, NO_MAC),
	row(Code::Semicolon, 0x33, 39, 0x27, 0x29),
	row(Code::Quote, 0x34, 40, 0x28, 0x27),
	row(Code::Backquote, 0x35, 41, 0x29, 0x32),
	row(Code::Comma, 0x36, 51, 0x33, 0x2b),
	row(Code::Period, 0x37, 52, 0x34, 0x2f),
	row(Code::Slash, 0x38, 53, 0x35, 0x2c),
	row(Code::CapsLock, 0x39, 58, 0x3a, vk::CAPS_LOCK),
	row(Code::F1, 0x3a, 59, 0x3b, vk::F1),
	row(Code::F2, 0x3b, 60, 0x3c, vk::F2),
	row(Code::F3, 0x3c, 61, 0x3d, vk::F3),
	row(Code::F4, 0x3d, 62, 0x3e, vk::F4),
	row(Code::F5, 0x3e, 63, 0x3f, vk::F5),
	row(Code::F6, 0x3f, 64, 0x40, vk::F6),
	row(Code::F7, 0x40, 65, 0x41, vk::F7),
	row(Code::F8, 0x41, 66, 0x42, vk::F8),
	row(Code::F9, 0x42, 67, 0x43, vk::F9),
	row(Code::F10, 0x43, 68, 0x44, vk::F10),
	row(Code::F11, 0x44, 87, 0x57, vk::F11),
	row(Code::F12, 0x45, 88, 0x58, vk::F12),
	// Insert sits where Apple keyboards have Help.
	row(Code::Insert, 0x49, 110, 0xe052, vk::HELP),
	row(Code::Home, 0x4a, 102, 0xe047, vk::HOME),
	row(Code::PageUp, 0x4b, 104, 0xe049, vk::PAGE_UP),
	row(Code::Delete, 0x4c, 111, 0xe053, vk::FORWARD_DELETE),
	row(Code::End, 0x4d, 107, 0xe04f, vk::END),
	row(Code::PageDown, 0x4e, 109, 0xe051, vk::PAGE_DOWN),
	row(Code::ArrowRight, 0x4f, 106, 0xe04d, vk::RIGHT),
	row(Code::ArrowLeft, 0x50, 105, 0xe04b, vk::LEFT),
	row(Code::ArrowDown, 0x51, 108, 0xe050, vk::DOWN),
	row(Code::ArrowUp, 0x52, 103, 0xe048, vk::UP),
	// Num Lock sits where Apple keypads have Clear.
	row(Code::NumLock, 0x53, 69, 0xe045, 0x47),
	row(Code::NumpadDivide, 0x54, 98, 0xe035, 0x4b),
	row(Code::NumpadMultiply, 0x55, 55, 0x37, 0x43),
	row(Code::NumpadSubtract, 0x56, 74, 0x4a, 0x4e),
	row(Code::NumpadAdd, 0x57, 78, 0x4e, 0x45),
	row(Code::NumpadEnter, 0x58, 96, 0xe01c, vk::KEYPAD_ENTER),
	row(Code::Numpad1, 0x59, 79, 0x4f, 0x53),
	row(Code::Numpad2, 0x5a, 80, 0x50, 0x54),
	row(Code::Numpad3, 0x5b, 81, 0x51, 0x55),
	row(Code::Numpad4, 0x5c, 75, 0x4b, 0x56),
	row(Code::Numpad5, 0x5d, 76, 0x4c, 0x57),
	row(Code::Numpad6, 0x5e, 77, 0x4d, 0x58),
	row(Code::Numpad7, 0x5f, 71, 0x47, 0x59),
	row(Code::Numpad8, 0x60, 72, 0x48, 0x5b),
	row(Code::Numpad9, 0x61, 73, 0x49, 0x5c),
	row(Code::Numpad0, 0x62, 82, 0x52, 0x52),
	row(Code::NumpadDecimal, 0x63, 83, 0x53, 0x41),
	row(Code::IntlBackslash, 0x64, 86, 0x56, vk::ISO_SECTION),
	row(Code::ContextMenu, 0x65, 127, 0xe05d, vk::CONTEXT_MENU),
	row(Code::NumpadEqual, 0x67, 117, 0x59, 0x51),
	row(Code::F13, 0x68, 183, 0x64, vk::F13),
	row(Code::F14, 0x69, 184, 0x65, vk::F14),
	row(Code::F15, 0x6a, 185, 0x66, vk::F15),
	row(Code::F16, 0x6b, 186, 0x67, vk::F16),
	row(Code::F17, 0x6c, 187, 0x68, vk::F17),
	row(Code::F18, 0x6d, 188, 0x69, vk::F18),
	row(Code::F19, 0x6e, 189, 0x6a, vk::F19),
	row(Code::F20, 0x6f, 190, 0x6b, vk::F20),
	// Help: read as Insert, which sits where Apple keyboards have it.
	row(Code::Insert, 0x75, 138, 0, vk::HELP),
	row(Code::AudioVolumeMute, 0x7f, 113, 0xe020, 0x4a),
	row(Code::AudioVolumeUp, 0x80, 115, 0xe030, 0x48),
	row(Code::AudioVolumeDown, 0x81, 114, 0xe02e, 0x49),
	row(Code::NumpadComma, 0x85, 121, 0x7e, 0x5f),
	row(Code::IntlRo, 0x87, 89, 0x73, 0x5e),
	row(Code::IntlYen, 0x89, 124, 0x7d, 0x5d),
	row(Code::Lang1, 0x90, 122, 0x72, 0x68),
	row(Code::Lang2, 0x91, 123, 0x71, 0x66),
	row(Code::ControlLeft, 0xe0, 29, 0x1d, vk::CONTROL),
	row(Code::ShiftLeft, 0xe1, 42, 0x2a, vk::SHIFT),
	row(Code::AltLeft, 0xe2, 56, 0x38, vk::OPTION),
	row(Code::MetaLeft, 0xe3, 125, 0xe05b, vk::COMMAND),
	row(Code::ControlRight, 0xe4, 97, 0xe01d, vk::RIGHT_CONTROL),
	row(Code::ShiftRight, 0xe5, 54, 0x36, vk::RIGHT_SHIFT),
	row(Code::AltRight, 0xe6, 100, 0xe038, vk::RIGHT_OPTION),
	row(Code::MetaRight, 0xe7, 126, 0xe05c, vk::RIGHT_COMMAND),
	row(Code::Fn, 0, 464, 0, vk::FUNCTION),
];

/// The key of the row whose `column` is `code` (`none` matches nothing).
fn find(column: fn(&Row) -> u16, code: u32, none: u16) -> Code {
	u16::try_from(code)
		.ok()
		.filter(|&code| code != none)
		.and_then(|code| KEYS.iter().find(|row| column(row) == code))
		.map_or(Code::Unidentified, |row| row.code)
}

/// The column `column` of `code`'s first row holding one (not `none`).
fn host(column: fn(&Row) -> u16, code: Code, none: u16) -> Option<u16> {
	KEYS
		.iter()
		.filter(|row| row.code == code)
		.map(column)
		.find(|&at| at != none)
}

/// The key at USB HID usage `usage`.
pub fn from_hid(usage: u32) -> Code {
	find(|row| row.hid, usage, 0)
}

/// The key of evdev code `code`.
pub fn from_evdev(code: u32) -> Code {
	find(|row| row.evdev, code, 0)
}

/// The key of Windows scan code `scan` (`0xE0` prefix for extended keys).
pub fn from_scan(scan: u32) -> Code {
	find(|row| row.scan, scan, 0)
}

/// The key of `kVK_*` code `mac`.
pub fn from_mac(mac: u16) -> Code {
	find(|row| row.mac, u32::from(mac), NO_MAC)
}

/// The key of DOM `code`, legacy names (`OSLeft`) and the Help key (read as
/// Insert) included.
pub fn from_dom(code: &str) -> Code {
	let code = match code {
		"OSLeft" => "MetaLeft",
		"OSRight" => "MetaRight",
		"Help" => "Insert",
		code => code,
	};
	let known = Code::from_name(code).filter(|code| KEYS.iter().any(|row| row.code == *code));
	known.unwrap_or(Code::Unidentified)
}

/// The `kVK_*` code of `code`.
pub fn to_mac(code: Code) -> Option<u16> {
	host(|row| row.mac, code, NO_MAC)
}

/// The evdev code of `code`.
pub fn to_evdev(code: Code) -> Option<u32> {
	host(|row| row.evdev, code, 0).map(u32::from)
}

/// `code` on a PC keymap, where Ctrl is the shortcut key: Ctrl and the
/// Super/Windows key swap roles like the modifiers do.
pub const fn pc_roles(code: Code) -> Code {
	match code {
		Code::ControlLeft => Code::MetaLeft,
		Code::ControlRight => Code::MetaRight,
		Code::MetaLeft => Code::ControlLeft,
		Code::MetaRight => Code::ControlRight,
		code => code,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_host_code_names_one_key() {
		for (i, a) in KEYS.iter().enumerate() {
			for b in &KEYS[i + 1..] {
				assert!(a.hid == 0 || a.hid != b.hid, "HID usage {:#x} twice", a.hid);
				assert!(a.evdev == 0 || a.evdev != b.evdev, "evdev {} twice", a.evdev);
				assert!(a.scan == 0 || a.scan != b.scan, "scan code {:#x} twice", a.scan);
			}
		}
	}

	#[test]
	fn every_code_has_a_row_and_every_us_ansi_key_a_code_on_every_host() {
		for &code in Code::ALL {
			if code == Code::Unidentified {
				continue;
			}
			assert!(KEYS.iter().any(|row| row.code == code), "{code} has no row");
			if code.us_char().is_some() {
				let hid = host(|row| row.hid, code, 0).expect("HID usage");
				assert_eq!(from_hid(u32::from(hid)), code);
				assert!(to_evdev(code).is_some(), "{code} lacks an evdev code");
				assert!(host(|row| row.scan, code, 0).is_some(), "{code} lacks a scan code");
				assert!(to_mac(code).is_some(), "{code} lacks a kVK code");
			}
		}
	}

	#[test]
	fn keypad_digits_are_not_the_main_row() {
		assert_eq!(from_evdev(79), Code::Numpad1, "KP1");
		assert_eq!(from_evdev(2), Code::Digit1, "main-row 1");
		assert_eq!(from_scan(0x4f), Code::Numpad1, "keypad 1 (End without Num Lock)");
		assert_eq!(from_scan(0xe04f), Code::End);
		assert_eq!(from_hid(0x59), Code::Numpad1);
		assert_eq!(from_mac(0x53), Code::Numpad1);
		assert_eq!(from_dom("Numpad1"), Code::Numpad1);
		assert!(from_dom("Numpad1").is_keypad());
		assert_eq!(from_dom("Digit1"), Code::Digit1);
	}

	#[test]
	fn unknown_and_empty_codes_have_no_key() {
		assert_eq!(from_evdev(0), Code::Unidentified);
		assert_eq!(from_scan(0), Code::Unidentified);
		assert_eq!(from_scan(0xe000), Code::Unidentified);
		assert_eq!(from_hid(0x32), Code::Backslash, "ISO hash key");
		assert_eq!(from_dom(""), Code::Unidentified);
		assert_eq!(from_dom("KeyAB"), Code::Unidentified);
		assert_eq!(from_dom("OSRight"), Code::MetaRight);
		assert_eq!(from_dom("Help"), Code::Insert);
		assert_eq!(from_mac(vk::HELP), Code::Insert);
		assert_eq!(to_mac(Code::KeyA), Some(0));
		assert_eq!(from_mac(0), Code::KeyA);
		assert_eq!(to_mac(Code::Insert), Some(vk::HELP));
		assert_eq!(to_evdev(Code::Insert), Some(110));
	}
}
