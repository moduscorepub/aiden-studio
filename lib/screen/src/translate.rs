//! Adapts a viewer's physical key events to the host's shortcut convention.
//!
//! A Mac viewer's left ⌘ becomes Ctrl on a PC; right ⌘ stays Win/Super.
//! A PC viewer's left Ctrl becomes ⌘ on a Mac; right Ctrl stays Ctrl and
//! both Win/Super keys become Ctrl on their respective sides.
//!
//! With exactly the indicated modifiers other than Shift, these chords
//! change as well. Shift always carries through.
//!
//! | Mac viewer | PC host |
//! | --- | --- |
//! | Left ⌘ + ← / → | Home / End |
//! | Left ⌘ + ↑ / ↓ | Ctrl + Home / End |
//! | Option + ← / → / Backspace / Delete | Ctrl + the same key |
//! | Left ⌘ + Q | Alt + F4 |
//!
//! | PC viewer | Mac host |
//! | --- | --- |
//! | Home / End | ⌘ + ← / → |
//! | Left Ctrl + Home / End | ⌘ + ↑ / ↓ |
//! | Left Ctrl + ← / → / Backspace / Delete | Option + the same key |
//! | Alt + F4 | ⌘ + Q |
//!
//! Key-up releases the key actually sent on key-down and only drops
//! modifiers. Restoring a modifier that translation suppressed could make
//! its eventual release a lone Alt or Win tap, opening a menu on Windows.

use crate::{Mods, Os, keys::Code, proto::Request};

/// Which modifier a keyboard's shortcuts take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Convention {
	/// ⌘ (macOS, iOS).
	Mac,
	/// Ctrl (Windows, Linux, Android).
	Pc,
}

impl Convention {
	/// The convention of a host running `os`.
	pub const fn of(os: Os) -> Self {
		match os {
			Os::Mac => Self::Mac,
			Os::Windows | Os::Linux => Self::Pc,
		}
	}
}

/// What a viewer's chord does with the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
	/// Copy from the host.
	Copy,
	/// Paste the viewer's clipboard on the host.
	Paste,
}

/// Turns physical keys and modifiers into the requests a host gets. Defaults to
/// identity.
#[derive(Clone, Debug, Default)]
pub struct Translator {
	state: Option<State>,
}

impl Translator {
	/// From a `viewer` keyboard to a `host`; identity when they agree or
	/// `translate` is false.
	pub fn new(viewer: Convention, host: Convention, translate: bool) -> Self {
		let state = (translate && viewer != host).then_some(State {
			viewer,
			physical: 0,
			last_sent: Mods::NONE,
			pressed: [None; Code::LEFT_CONTROL.0 as usize],
		});
		Self { state }
	}

	/// Whether it changes anything.
	pub const fn translates(&self) -> bool {
		self.state.is_some()
	}

	/// Physical key `code` went down (again while held: a repeat) or up, `held`
	/// the viewer's physical modifiers after the event: the requests to send, in
	/// order (at most two; no heap).
	pub fn key(
		&mut self,
		code: Code,
		down: bool,
		held: Mods,
	) -> impl Iterator<Item = Request> + use<> {
		match &mut self.state {
			Some(state) => state.key(code, down, held),
			None => [Some(Request::Key { code, down, mods: held }), None],
		}
		.into_iter()
		.flatten()
	}

	/// The host modifiers for a pointer or wheel event with physical modifiers
	/// `held`.
	pub fn mods(&mut self, held: Mods) -> Mods {
		let Some(state) = &mut self.state else {
			return held;
		};
		let physical = state.reconcile(held);
		let mods = state.host_mods(physical);
		state.last_sent = mods;
		mods
	}

	/// The viewer's copy/paste chord when translating PC shortcuts to a Mac and
	/// only left Ctrl is held, so the caller can use the clipboard path instead
	/// of forwarding keys.
	pub fn clipboard(&self, code: Code, held: Mods) -> Option<Clip> {
		let state = self.state.as_ref()?;
		if state.viewer != Convention::Pc
			|| held != Mods::CONTROL
			|| state.physical & modifier_bit(Code::RIGHT_CONTROL) != 0
		{
			return None;
		}
		match code {
			C => Some(Clip::Copy),
			V => Some(Clip::Paste),
			_ => None,
		}
	}

	/// Forgets every key and modifier held (the viewer sent
	/// [`Request::Release`]).
	pub fn reset(&mut self) {
		if let Some(state) = &mut self.state {
			state.physical = 0;
			state.last_sent = Mods::NONE;
			state.pressed.fill(None);
		}
	}
}

type Chord = (Code, Mods);

#[derive(Clone, Debug)]
struct State {
	viewer:    Convention,
	/// Physical modifiers seen explicitly. Guesses made at focus entry aren't
	/// stored here.
	physical:  u8,
	last_sent: Mods,
	/// The chord pressed on the host, indexed by the viewer's non-modifier HID
	/// usage.
	pressed:   [Option<Chord>; Code::LEFT_CONTROL.0 as usize],
}

impl State {
	fn key(&mut self, code: Code, down: bool, held: Mods) -> [Option<Request>; 2] {
		let bit = modifier_bit(code);
		if bit != 0 {
			if down {
				self.physical |= bit;
			} else {
				self.physical &= !bit;
			}
		}
		let physical = self.reconcile(held);
		let host = self.host_mods(physical);
		if bit != 0 {
			let code = self
				.remapped_modifiers()
				.iter()
				.find_map(|&(from, to)| (from == code).then_some(to))
				.unwrap_or(code);
			return [Some(self.event(code, down, host)), None];
		}

		let release_mods = Mods(host.0 & self.last_sent.0);
		if down {
			let chord = self.chord(physical, code).unwrap_or((code, host));
			let old = self
				.pressed
				.get_mut(usize::from(code.0))
				.and_then(|pressed| pressed.replace(chord));
			let release = old
				.filter(|&old| old != chord)
				.map(|(old, _)| self.event(old, false, release_mods));
			let press = self.event(chord.0, true, chord.1);
			if release.is_some() {
				[release, Some(press)]
			} else {
				[Some(press), None]
			}
		} else {
			// Usages beyond the keyboard's tracked range always pass through
			// unchanged.
			let released = self
				.pressed
				.get_mut(usize::from(code.0))
				.map_or(Some((code, host)), Option::take);
			[released.map(|(code, _)| self.event(code, false, release_mods)), None]
		}
	}

	const fn event(&mut self, code: Code, down: bool, mods: Mods) -> Request {
		self.last_sent = mods;
		Request::Key { code, down, mods }
	}

	const fn reconcile(&mut self, held: Mods) -> u8 {
		let held = held.0 & MOD_MASK;
		self.physical &= held | (held << RIGHT);
		// If focus arrived with a modifier already down, assume its left key
		// until seen.
		self.physical | (held & !wire_mods(self.physical).0)
	}

	const fn remapped_modifiers(&self) -> &'static [(Code, Code)] {
		match self.viewer {
			Convention::Mac => &[(Code::LEFT_META, Code::LEFT_CONTROL)],
			Convention::Pc => &[
				(Code::LEFT_CONTROL, Code::LEFT_META),
				(Code::LEFT_META, Code::LEFT_CONTROL),
				(Code::RIGHT_META, Code::RIGHT_CONTROL),
			],
		}
	}

	fn host_mods(&self, physical: u8) -> Mods {
		let mut unchanged = physical;
		let mut mapped = 0;
		for &(from, to) in self.remapped_modifiers() {
			let from = modifier_bit(from);
			unchanged &= !from;
			if physical & from != 0 {
				mapped |= modifier_bit(to);
			}
		}
		wire_mods(unchanged | mapped)
	}

	fn chord(&self, physical: u8, code: Code) -> Option<Chord> {
		let shortcuts = match self.viewer {
			Convention::Mac => MAC_TO_PC,
			Convention::Pc => PC_TO_MAC,
		};
		let shift = wire_mods(physical).0 & Mods::SHIFT.0;
		// Only Alt can match on either side; remove Shift when looking up a
		// trigger.
		let trigger = (physical | ((physical >> RIGHT) & Mods::ALT.0))
			& !(Mods::SHIFT.0 | ((Mods::SHIFT.0 | Mods::ALT.0) << RIGHT));
		shortcuts
			.iter()
			.find_map(|&((mods, key), (code_out, mods_out))| {
				((mods, key) == (trigger, code)).then_some((code_out, Mods(mods_out.0 | shift)))
			})
	}
}

// Physical modifier bits: the wire's modifier bits for the left keys, and
// the same pattern shifted up for the right keys.
const RIGHT: u8 = 4;
const MOD_MASK: u8 = (1 << RIGHT) - 1;

const fn modifier_bit(code: Code) -> u8 {
	let bit = match code {
		Code::LEFT_SHIFT | Code::RIGHT_SHIFT => Mods::SHIFT.0,
		Code::LEFT_CONTROL | Code::RIGHT_CONTROL => Mods::CONTROL.0,
		Code::LEFT_ALT | Code::RIGHT_ALT => Mods::ALT.0,
		Code::LEFT_META | Code::RIGHT_META => Mods::META.0,
		_ => return 0,
	};
	if code.0 >= Code::RIGHT_CONTROL.0 {
		bit << RIGHT
	} else {
		bit
	}
}

const fn wire_mods(bits: u8) -> Mods {
	Mods((bits | (bits >> RIGHT)) & MOD_MASK)
}

const C: Code = Code(0x06);
const Q: Code = Code(0x14);
const V: Code = Code(0x19);
const BACKSPACE: Code = Code(0x2a);
const F4: Code = Code(0x3d);
const HOME: Code = Code(0x4a);
const DELETE: Code = Code(0x4c);
const END: Code = Code(0x4d);
const ARROW_RIGHT: Code = Code(0x4f);
const ARROW_LEFT: Code = Code(0x50);
const ARROW_DOWN: Code = Code(0x51);
const ARROW_UP: Code = Code(0x52);

type Shortcut = ((u8, Code), Chord);

#[rustfmt::skip]
const MAC_TO_PC: &[Shortcut] = &[
	((Mods::META.0, ARROW_LEFT),  (HOME, Mods::NONE)),
	((Mods::META.0, ARROW_RIGHT), (END, Mods::NONE)),
	((Mods::META.0, ARROW_UP),    (HOME, Mods::CONTROL)),
	((Mods::META.0, ARROW_DOWN),  (END, Mods::CONTROL)),
	((Mods::ALT.0,  ARROW_LEFT),  (ARROW_LEFT, Mods::CONTROL)),
	((Mods::ALT.0,  ARROW_RIGHT), (ARROW_RIGHT, Mods::CONTROL)),
	((Mods::ALT.0,  BACKSPACE),   (BACKSPACE, Mods::CONTROL)),
	((Mods::ALT.0,  DELETE),      (DELETE, Mods::CONTROL)),
	((Mods::META.0, Q),           (F4, Mods::ALT)),
];

#[rustfmt::skip]
const PC_TO_MAC: &[Shortcut] = &[
	((Mods::NONE.0,    HOME),        (ARROW_LEFT, Mods::META)),
	((Mods::NONE.0,    END),         (ARROW_RIGHT, Mods::META)),
	((Mods::CONTROL.0, HOME),        (ARROW_UP, Mods::META)),
	((Mods::CONTROL.0, END),         (ARROW_DOWN, Mods::META)),
	((Mods::CONTROL.0, ARROW_LEFT),  (ARROW_LEFT, Mods::ALT)),
	((Mods::CONTROL.0, ARROW_RIGHT), (ARROW_RIGHT, Mods::ALT)),
	((Mods::CONTROL.0, BACKSPACE),   (BACKSPACE, Mods::ALT)),
	((Mods::CONTROL.0, DELETE),      (DELETE, Mods::ALT)),
	((Mods::ALT.0,     F4),          (Q, Mods::META)),
];

#[cfg(test)]
mod tests {
	use Convention::{Mac, Pc};

	use super::*;

	const NONE: Mods = Mods::NONE;
	const SHIFT: Mods = Mods::SHIFT;
	const CTRL: Mods = Mods::CONTROL;
	const ALT: Mods = Mods::ALT;
	const META: Mods = Mods::META;

	type Key = (Code, bool, Mods);

	fn keys(t: &mut Translator, (code, down, held): Key, expected: &[Key]) {
		let expected: Vec<_> = expected
			.iter()
			.map(|&(code, down, mods)| Request::Key { code, down, mods })
			.collect();
		assert_eq!(
			t.key(code, down, held).collect::<Vec<_>>(),
			expected,
			"{code:?}, {down}, {held:?}"
		);
	}

	#[test]
	fn identity_keeps_the_physical_events() {
		for mut t in [
			Translator::default(),
			Translator::new(Mac, Mac, true),
			Translator::new(Pc, Pc, true),
			Translator::new(Mac, Pc, false),
			Translator::new(Pc, Mac, false),
		] {
			assert!(!t.translates());
			for event in [
				(Code::RIGHT_META, true, META | SHIFT),
				(ARROW_LEFT, true, META | SHIFT),
				(ARROW_LEFT, false, META),
				(Code::RIGHT_META, false, NONE),
			] {
				keys(&mut t, event, &[event]);
				assert_eq!(t.mods(event.2), event.2);
			}
		}
	}

	#[test]
	fn modifier_keys_translate_by_side() {
		use Code as K;
		for (from, to, modifier, held, host_modifier, sent) in [
			(Mac, Pc, K::LEFT_META, META, K::LEFT_CONTROL, CTRL),
			(Mac, Pc, K::RIGHT_META, META, K::RIGHT_META, META),
			(Mac, Pc, K::LEFT_CONTROL, CTRL, K::LEFT_CONTROL, CTRL),
			(Mac, Pc, K::RIGHT_CONTROL, CTRL, K::RIGHT_CONTROL, CTRL),
			(Mac, Pc, K::LEFT_ALT, ALT, K::LEFT_ALT, ALT),
			(Mac, Pc, K::LEFT_SHIFT, SHIFT, K::LEFT_SHIFT, SHIFT),
			(Pc, Mac, K::LEFT_CONTROL, CTRL, K::LEFT_META, META),
			(Pc, Mac, K::RIGHT_CONTROL, CTRL, K::RIGHT_CONTROL, CTRL),
			(Pc, Mac, K::LEFT_META, META, K::LEFT_CONTROL, CTRL),
			(Pc, Mac, K::RIGHT_META, META, K::RIGHT_CONTROL, CTRL),
			(Pc, Mac, K::LEFT_ALT, ALT, K::LEFT_ALT, ALT),
			(Pc, Mac, K::RIGHT_SHIFT, SHIFT, K::RIGHT_SHIFT, SHIFT),
		] {
			let mut t = Translator::new(from, to, true);
			assert!(t.translates());
			keys(&mut t, (modifier, true, held), &[(host_modifier, true, sent)]);
			keys(&mut t, (C, true, held), &[(C, true, sent)]);
			keys(&mut t, (C, false, held), &[(C, false, sent)]);
			keys(&mut t, (modifier, false, NONE), &[(host_modifier, false, NONE)]);
		}
	}

	#[test]
	fn shortcut_chords_carry_shift() {
		for (from, to, held, code, translated, mods) in [
			(Mac, Pc, META, ARROW_LEFT, HOME, NONE),
			(Mac, Pc, META, ARROW_RIGHT, END, NONE),
			(Mac, Pc, META, ARROW_UP, HOME, CTRL),
			(Mac, Pc, META, ARROW_DOWN, END, CTRL),
			(Mac, Pc, ALT, ARROW_LEFT, ARROW_LEFT, CTRL),
			(Mac, Pc, ALT, ARROW_RIGHT, ARROW_RIGHT, CTRL),
			(Mac, Pc, ALT, BACKSPACE, BACKSPACE, CTRL),
			(Mac, Pc, ALT, DELETE, DELETE, CTRL),
			(Mac, Pc, META, Q, F4, ALT),
			(Pc, Mac, NONE, HOME, ARROW_LEFT, META),
			(Pc, Mac, NONE, END, ARROW_RIGHT, META),
			(Pc, Mac, CTRL, HOME, ARROW_UP, META),
			(Pc, Mac, CTRL, END, ARROW_DOWN, META),
			(Pc, Mac, CTRL, ARROW_LEFT, ARROW_LEFT, ALT),
			(Pc, Mac, CTRL, ARROW_RIGHT, ARROW_RIGHT, ALT),
			(Pc, Mac, CTRL, BACKSPACE, BACKSPACE, ALT),
			(Pc, Mac, CTRL, DELETE, DELETE, ALT),
			(Pc, Mac, ALT, F4, Q, META),
		] {
			for shift in [NONE, SHIFT] {
				let mut t = Translator::new(from, to, true);
				keys(&mut t, (code, true, held | shift), &[(translated, true, mods | shift)]);
			}
		}
	}

	#[test]
	fn shortcut_triggers_require_the_exact_modifiers() {
		use Code as K;
		for (from, to, modifier_events, code, held, sent) in [
			(Mac, Pc, &[K::RIGHT_META][..], ARROW_LEFT, META, META),
			(Mac, Pc, &[K::LEFT_META, K::RIGHT_META][..], ARROW_LEFT, META, CTRL | META),
			(Mac, Pc, &[][..], Q, META | ALT, CTRL | ALT),
			(Pc, Mac, &[K::RIGHT_CONTROL][..], ARROW_LEFT, CTRL, CTRL),
			(Pc, Mac, &[K::LEFT_CONTROL, K::RIGHT_CONTROL][..], HOME, CTRL, META | CTRL),
			(Pc, Mac, &[][..], F4, ALT | CTRL, ALT | META),
		] {
			let mut t = Translator::new(from, to, true);
			for &code in modifier_events {
				t.key(code, true, held).for_each(drop);
			}
			keys(&mut t, (code, true, held), &[(code, true, sent)]);
		}
	}

	#[test]
	fn option_shortcut_does_not_restore_alt_on_key_up() {
		let mut t = Translator::new(Mac, Pc, true);
		let alt = Code::RIGHT_ALT;
		for (input, output) in [
			((alt, true, ALT), (alt, true, ALT)),
			((ARROW_LEFT, true, ALT), (ARROW_LEFT, true, CTRL)),
			((ARROW_LEFT, false, ALT), (ARROW_LEFT, false, NONE)),
			((alt, false, NONE), (alt, false, NONE)),
		] {
			keys(&mut t, input, &[output]);
		}
	}

	#[test]
	fn key_up_remembers_the_host_key_after_the_modifier_goes_up() {
		let mut t = Translator::new(Mac, Pc, true);
		for (input, output) in [
			((Code::LEFT_META, true, META), (Code::LEFT_CONTROL, true, CTRL)),
			((ARROW_LEFT, true, META), (HOME, true, NONE)),
			((Code::LEFT_META, false, NONE), (Code::LEFT_CONTROL, false, NONE)),
			((ARROW_LEFT, false, NONE), (HOME, false, NONE)),
		] {
			keys(&mut t, input, &[output]);
		}
	}

	#[test]
	fn a_changed_repeat_releases_the_old_chord_before_pressing_the_new_one() {
		for (held, old_code, old_mods) in [(META, HOME, NONE), (ALT, ARROW_LEFT, CTRL)] {
			let mut t = Translator::new(Mac, Pc, true);
			for _ in 0..2 {
				keys(&mut t, (ARROW_LEFT, true, held), &[(old_code, true, old_mods)]);
			}
			keys(&mut t, (ARROW_LEFT, true, NONE), &[
				(old_code, false, NONE),
				(ARROW_LEFT, true, NONE),
			]);
			keys(&mut t, (ARROW_LEFT, false, NONE), &[(ARROW_LEFT, false, NONE)]);
		}
	}

	#[test]
	fn pointer_modifiers_reconcile_missing_and_stale_physical_keys() {
		for (from, to, left, right, held, mapped, right_mapped) in [
			(Mac, Pc, Code::LEFT_META, Code::RIGHT_META, META, CTRL, META),
			(Pc, Mac, Code::LEFT_CONTROL, Code::RIGHT_CONTROL, CTRL, META, CTRL),
		] {
			let mut t = Translator::new(from, to, true);
			assert_eq!(t.mods(held | SHIFT), mapped | SHIFT);
			t.key(right, true, held).for_each(drop);
			assert_eq!(t.mods(held), right_mapped);
			t.key(left, true, held).for_each(drop);
			assert_eq!(t.mods(held), mapped | right_mapped);
			assert_eq!(t.mods(NONE), NONE);
			assert_eq!(t.mods(held), mapped);
		}
	}

	#[test]
	fn key_up_preserves_modifiers_sent_by_a_pointer_event() {
		let mut t = Translator::new(Mac, Pc, true);
		keys(&mut t, (ARROW_LEFT, true, ALT), &[(ARROW_LEFT, true, CTRL)]);
		assert_eq!(t.mods(ALT), ALT);
		keys(&mut t, (ARROW_LEFT, false, ALT), &[(ARROW_LEFT, false, ALT)]);
	}

	#[test]
	fn only_pc_left_ctrl_copy_and_paste_intercept_the_clipboard() {
		for (code, clip) in [(C, Clip::Copy), (V, Clip::Paste)] {
			let mut t = Translator::new(Pc, Mac, true);
			assert_eq!(t.clipboard(code, CTRL), Some(clip)); // held when focus arrived
			t.key(Code::LEFT_CONTROL, true, CTRL).for_each(drop);
			assert_eq!(t.clipboard(code, CTRL), Some(clip));
			for other in [SHIFT, ALT, META] {
				assert_eq!(t.clipboard(code, CTRL | other), None);
			}
			assert_eq!(t.clipboard(code, NONE), None);
			t.key(Code::RIGHT_CONTROL, true, CTRL).for_each(drop);
			assert_eq!(t.clipboard(code, CTRL), None);
			t.key(Code::LEFT_CONTROL, false, CTRL).for_each(drop);
			assert_eq!(t.clipboard(code, CTRL), None);
			for (from, to, translate) in [(Mac, Pc, true), (Pc, Pc, true), (Pc, Mac, false)] {
				assert_eq!(Translator::new(from, to, translate).clipboard(code, CTRL), None);
			}
		}
		assert_eq!(Translator::new(Pc, Mac, true).clipboard(Q, CTRL), None);
	}

	#[test]
	fn release_forgets_keys_and_modifier_sides_but_keeps_the_convention() {
		let mut t = Translator::new(Mac, Pc, true);
		keys(&mut t, (ARROW_LEFT, true, META), &[(HOME, true, NONE)]);
		keys(&mut t, (Code::RIGHT_META, true, META), &[(Code::RIGHT_META, true, META)]);
		t.reset();
		keys(&mut t, (ARROW_LEFT, false, META), &[]);
		assert_eq!(t.mods(META), CTRL);
		keys(&mut t, (ARROW_LEFT, true, META), &[(HOME, true, NONE)]);
	}
}
