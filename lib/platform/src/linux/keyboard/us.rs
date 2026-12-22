//! The US layout built into the host, for typing when libxkbcommon or the
//! layout data it compiles keymaps from is missing: evdev key codes to the
//! key symbols xkb's `us` layout gives them on a pc105 keyboard, with Shift,
//! Caps Lock and Num Lock picking the level. Its state is core modifier
//! masks (X11's, which every xkb keymap puts first): the server's
//! ([`Us::set_modifiers`]) or followed key by key ([`Us::follow`]).

use std::cell::Cell;

use aiden_input::Held;
use xkbcommon_dl::{keysyms as k, xkb_keysym_t};

const SHIFT: u32 = 1;
const LOCK: u32 = 1 << 1;
const CONTROL: u32 = 1 << 2;
const MOD1: u32 = 1 << 3;
const MOD2: u32 = 1 << 4;
const MOD4: u32 = 1 << 6;

/// The modifier keys (evdev codes) and the modifier each holds while down.
const MODIFIER_KEYS: [(u32, u32); 8] = [
	(42, SHIFT),
	(54, SHIFT),
	(29, CONTROL),
	(97, CONTROL),
	(56, MOD1),
	(100, MOD1),
	(125, MOD4),
	(126, MOD4),
];

/// Caps Lock and Num Lock (evdev codes) and the modifier each toggles.
const LOCK_KEYS: [(u32, u32); 2] = [(58, LOCK), (69, MOD2)];

/// What the keys from `KEY_1` (evdev 2) to `KEY_SLASH` (53) type unshifted
/// and shifted; NUL for the keys among them typing no character.
const BASE: &[u8; 52] = b"1234567890-=\0\0qwertyuiop[]\0\0asdfghjkl;'`\0\\zxcvbnm,./";
const SHIFTED: &[u8; 52] = b"!@#$%^&*()_+\0\0QWERTYUIOP{}\0\0ASDFGHJKL:\"~\0|ZXCVBNM<>?";

/// The modifier state.
#[derive(Debug, Default)]
pub struct Us {
	/// Depressed, latched and locked core modifiers.
	mods: Cell<[u32; 3]>,
	/// The [`MODIFIER_KEYS`] down, a bit per entry (when following keys).
	down: Cell<u8>,
}

impl Us {
	/// Takes the server's depressed, latched and locked core modifiers.
	pub fn set_modifiers(&self, mods: [u32; 3]) {
		self.mods.set(mods);
	}

	/// The depressed, latched and locked core modifiers in effect.
	pub const fn modifiers(&self) -> [u32; 3] {
		self.mods.get()
	}

	/// Follows evdev key `code` going down or up: a modifier key holds its
	/// modifier while down (either Shift keeps Shift), Caps Lock and Num Lock
	/// toggle theirs as they go down.
	pub fn follow(&self, code: u32, down: bool) {
		let [_, _, mut locked] = self.mods.get();
		if let Some(i) = MODIFIER_KEYS.iter().position(|&(key, _)| key == code) {
			let bit = 1 << i;
			self
				.down
				.update(|keys| if down { keys | bit } else { keys & !bit });
		} else if down && let Some(&(_, lock)) = LOCK_KEYS.iter().find(|&&(key, _)| key == code) {
			locked ^= lock;
		}
		let keys = self.down.get();
		let depressed = MODIFIER_KEYS
			.iter()
			.enumerate()
			.filter(|&(i, _)| keys & (1 << i) != 0)
			.fold(0, |mods, (_, &(_, bit))| mods | bit);
		self.mods.set([depressed, 0, locked]);
	}

	/// Starts over as focus arrives with the keys `pressed` down (evdev
	/// codes): locks stay, the modifiers held are those of `pressed`.
	pub fn refocus(&self, pressed: impl IntoIterator<Item = u32>) {
		let [_, _, locked] = self.mods.get();
		self.mods.set([0, 0, locked]);
		self.down.set(0);
		for code in pressed {
			if LOCK_KEYS.iter().all(|&(key, _)| key != code) {
				self.follow(code, true);
			}
		}
	}

	/// The physical modifiers in effect.
	pub const fn held(&self) -> Held {
		let on = self.effective();
		Held {
			shift: on & SHIFT != 0,
			ctrl:  on & CONTROL != 0,
			alt:   on & MOD1 != 0,
			meta:  on & MOD4 != 0,
		}
	}

	/// The key symbol evdev key `code` gives in the current state
	/// (`NoSymbol` for keys the layout lacks).
	pub fn sym(&self, code: u32) -> xkb_keysym_t {
		let Some((syms, pick)) = levels(code) else {
			return k::NoSymbol;
		};
		let on = self.effective();
		let shift = on & SHIFT != 0;
		let second = match pick {
			Pick::Shift => shift,
			Pick::Alphabetic => shift != (on & LOCK != 0),
			Pick::Keypad => shift != (on & MOD2 != 0),
		};
		syms[usize::from(second)]
	}

	/// Depressed, latched and locked modifiers together.
	const fn effective(&self) -> u32 {
		let [depressed, latched, locked] = self.mods.get();
		depressed | latched | locked
	}
}

/// The key symbol of evdev key `code` at shift level `level`.
pub fn level_sym(code: u32, level: u32) -> Option<xkb_keysym_t> {
	let (syms, _) = levels(code)?;
	syms.get(usize::try_from(level).ok()?).copied()
}

/// Whether evdev key `code` auto-repeats: all but the modifier and lock
/// keys.
pub fn repeats(code: u32) -> bool {
	!levels(code).is_some_and(|([sym, _], _)| {
		(k::Shift_L..=k::Hyper_R).contains(&sym) || matches!(sym, k::Num_Lock | k::Scroll_Lock)
	})
}

/// The character this layout's key symbol `sym` types: ASCII symbols their
/// own, the keypad's the ASCII on their keys.
pub fn char_of(sym: xkb_keysym_t) -> Option<char> {
	Some(match sym {
		0x20..=0x7e => char::from_u32(sym)?,
		k::KP_0..=k::KP_9 => char::from_digit(sym - k::KP_0, 10)?,
		k::KP_Decimal => '.',
		k::KP_Divide => '/',
		k::KP_Multiply => '*',
		k::KP_Subtract => '-',
		k::KP_Add => '+',
		k::KP_Equal => '=',
		_ => return None,
	})
}

/// What picks a key's second level.
#[derive(Clone, Copy, Debug)]
enum Pick {
	/// Shift.
	Shift,
	/// Shift or Caps Lock, not both (letters).
	Alphabetic,
	/// Shift or Num Lock, not both (the keypad's digits).
	Keypad,
}

/// The two levels of evdev key `code` (a one-level key repeats its symbol)
/// and what picks the second.
fn levels(code: u32) -> Option<([xkb_keysym_t; 2], Pick)> {
	if let Some(i) = code.checked_sub(2).and_then(|i| usize::try_from(i).ok())
		&& let Some(&base) = BASE.get(i)
		&& base != 0
	{
		let pick = if base.is_ascii_lowercase() {
			Pick::Alphabetic
		} else {
			Pick::Shift
		};
		return Some(([u32::from(base), u32::from(SHIFTED[i])], pick));
	}
	let one = |sym| Some(([sym, sym], Pick::Shift));
	let keypad = |navigation, digit| Some(([navigation, digit], Pick::Keypad));
	match code {
		1 => one(k::Escape),
		14 => one(k::BackSpace),
		15 => Some(([k::Tab, k::ISO_Left_Tab], Pick::Shift)),
		28 => one(k::Return),
		29 => one(k::Control_L),
		42 => one(k::Shift_L),
		54 => one(k::Shift_R),
		55 => one(k::KP_Multiply),
		56 => one(k::Alt_L),
		57 => one(k::space),
		58 => one(k::Caps_Lock),
		59..=68 => one(k::F1 + code - 59),
		69 => one(k::Num_Lock),
		70 => one(k::Scroll_Lock),
		71 => keypad(k::KP_Home, k::KP_7),
		72 => keypad(k::KP_Up, k::KP_8),
		73 => keypad(k::KP_Prior, k::KP_9),
		74 => one(k::KP_Subtract),
		75 => keypad(k::KP_Left, k::KP_4),
		76 => keypad(k::KP_Begin, k::KP_5),
		77 => keypad(k::KP_Right, k::KP_6),
		78 => one(k::KP_Add),
		79 => keypad(k::KP_End, k::KP_1),
		80 => keypad(k::KP_Down, k::KP_2),
		81 => keypad(k::KP_Next, k::KP_3),
		82 => keypad(k::KP_Insert, k::KP_0),
		83 => keypad(k::KP_Delete, k::KP_Decimal),
		86 => Some(([k::less, k::greater], Pick::Shift)),
		87 => one(k::F11),
		88 => one(k::F12),
		96 => one(k::KP_Enter),
		97 => one(k::Control_R),
		98 => one(k::KP_Divide),
		99 => one(k::Print),
		100 => one(k::Alt_R),
		102 => one(k::Home),
		103 => one(k::Up),
		104 => one(k::Prior),
		105 => one(k::Left),
		106 => one(k::Right),
		107 => one(k::End),
		108 => one(k::Down),
		109 => one(k::Next),
		110 => one(k::Insert),
		111 => one(k::Delete),
		117 => one(k::KP_Equal),
		119 => one(k::Pause),
		125 => one(k::Super_L),
		126 => one(k::Super_R),
		127 => one(k::Menu),
		183..=194 => one(k::F13 + code - 183),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const KEY_A: u32 = 30;
	const KEY_1: u32 = 2;
	const KEY_KP7: u32 = 71;
	const LEFT_SHIFT: u32 = 42;
	const RIGHT_SHIFT: u32 = 54;
	const CAPS_LOCK: u32 = 58;
	const NUM_LOCK: u32 = 69;

	fn typed(us: &Us, code: u32) -> Option<char> {
		char_of(us.sym(code))
	}

	#[test]
	fn caps_lock_shifts_letters_only_and_shift_undoes_it() {
		let us = Us::default();
		us.set_modifiers([0, 0, LOCK]);
		assert_eq!(typed(&us, KEY_A), Some('A'));
		assert_eq!(typed(&us, KEY_1), Some('1'), "Caps Lock leaves digits alone");
		us.set_modifiers([SHIFT, 0, LOCK]);
		assert_eq!(typed(&us, KEY_A), Some('a'));
		assert_eq!(typed(&us, KEY_1), Some('!'));
	}

	#[test]
	fn keypad_types_digits_under_num_lock_and_navigates_without() {
		let us = Us::default();
		assert_eq!(us.sym(KEY_KP7), k::KP_Home);
		us.set_modifiers([0, 0, MOD2]);
		assert_eq!(typed(&us, KEY_KP7), Some('7'));
		us.set_modifiers([SHIFT, 0, MOD2]);
		assert_eq!(us.sym(KEY_KP7), k::KP_Home, "Shift undoes Num Lock");
	}

	#[test]
	fn followed_shift_lasts_until_both_shift_keys_are_up() {
		let us = Us::default();
		us.follow(LEFT_SHIFT, true);
		us.follow(RIGHT_SHIFT, true);
		us.follow(LEFT_SHIFT, false);
		assert!(us.held().shift);
		assert_eq!(typed(&us, KEY_A), Some('A'));
		us.follow(RIGHT_SHIFT, false);
		assert!(!us.held().shift);
		assert_eq!(typed(&us, KEY_A), Some('a'));
	}

	#[test]
	fn followed_locks_toggle_on_press_only() {
		let us = Us::default();
		us.follow(CAPS_LOCK, true);
		us.follow(CAPS_LOCK, false);
		assert_eq!(typed(&us, KEY_A), Some('A'));
		us.follow(NUM_LOCK, true);
		assert_eq!(typed(&us, KEY_KP7), Some('7'));
		us.follow(CAPS_LOCK, true);
		assert_eq!(typed(&us, KEY_A), Some('a'));
	}

	#[test]
	fn refocus_drops_modifiers_released_away_and_keeps_locks() {
		let us = Us::default();
		us.follow(CAPS_LOCK, true);
		us.follow(29, true);
		us.refocus([LEFT_SHIFT, CAPS_LOCK]);
		let held = us.held();
		assert!(held.shift && !held.ctrl, "Shift is down now, Ctrl went up unseen");
		assert_eq!(typed(&us, KEY_A), Some('a'), "Caps Lock stays on, Shift undoes it");
	}

	#[test]
	fn modifier_and_lock_keys_do_not_repeat() {
		assert!(repeats(KEY_A));
		assert!(repeats(14), "Backspace");
		assert!(!repeats(LEFT_SHIFT));
		assert!(!repeats(CAPS_LOCK));
		assert!(!repeats(NUM_LOCK));
		assert!(!repeats(125), "Super");
	}
}
