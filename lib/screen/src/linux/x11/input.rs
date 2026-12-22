//! Input through XTEST `FakeInput` on the session thread's own connection.
//!
//! Keys go by key code (evdev + 8), so the host's layout decides what they
//! type. Text goes by key symbol: a key that already types the character
//! (with Shift when it is on the second level), else a spare key code
//! remapped to the character's keysym. A remap lists the keysym alone, as
//! the core protocol's one-symbol key (the server turns a letter into its
//! lowercase and uppercase levels): Xlib clients miss changes to a key that
//! lists one symbol twice. Remapped codes stay mapped until the session
//! ends and are reused least recently used first.

use std::sync::Arc;

use x11rb::{
	connection::{Connection, RequestConnection},
	protocol::{
		Event,
		xproto::{
			BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, KEY_PRESS_EVENT,
			KEY_RELEASE_EVENT, Keycode, Keysym, MOTION_NOTIFY_EVENT, Mapping, Window,
		},
		xtest::{self, ConnectionExt as _},
	},
	rust_connection::RustConnection,
};

use super::{Shared, X, failed, flush, gone};
use crate::{Button, Failure, FailureKind, keys::Code};

/// Pixels of a pixel-precise scroll that make one wheel click.
const PIXELS_PER_CLICK: f32 = 40.0;

/// Most wheel clicks one scroll event sends per axis.
const MAX_CLICKS: u32 = 64;

/// `Shift_L`.
const SHIFT_L: Keysym = 0xffe1;
/// `Shift_R`.
const SHIFT_R: Keysym = 0xffe2;
/// `Return`.
const RETURN: Keysym = 0xff0d;
/// `Tab`.
const TAB: Keysym = 0xff09;

/// XTEST injection into the X server.
pub(super) struct Input {
	/// The connection, used by the session thread only.
	conn:     RustConnection,
	/// The root window.
	root:     Window,
	/// The shared monitor's geometry.
	shared:   Arc<Shared>,
	/// The server has XTEST.
	xtest:    bool,
	/// Key codes held, a bit each.
	keys:     [u64; 4],
	/// X buttons held, bit `n` for button `n`.
	buttons:  u16,
	/// Wheel clicks owed (x, y), fractions of the last scrolls.
	scroll:   aiden_math::Vec2,
	/// The keyboard mapping; `None` until needed or after it changed.
	keymap:   Option<Keymap>,
	/// Spare key codes remapped to a keysym for text, least recently used
	/// first.
	borrowed: Vec<(Keycode, Keysym)>,
}

impl Input {
	/// Injects through `x`.
	pub(super) fn new(x: X, shared: Arc<Shared>) -> Result<Self, Failure> {
		let xtest = x
			.conn
			.extension_information(xtest::X11_EXTENSION_NAME)
			.map_err(gone)?
			.is_some();
		if xtest {
			x.conn
				.xtest_get_version(2, 2)
				.map_err(gone)?
				.reply()
				.map_err(failed)?;
		} else {
			tracing::warn!("the X server has no XTEST: the session is view only");
		}
		Ok(Self {
			conn: x.conn,
			root: x.root,
			shared,
			xtest,
			keys: [0; 4],
			buttons: 0,
			scroll: aiden_math::Vec2::ZERO,
			keymap: None,
			borrowed: Vec::new(),
		})
	}

	/// Moves the pointer to display px (`x`, `y`).
	pub(super) fn motion(&mut self, x: f32, y: f32) -> Result<(), Failure> {
		self.ready()?;
		let rect = *self.shared.geometry.lock();
		let x = rect.x as f32 + x.clamp(0.0, rect.width.saturating_sub(1) as f32);
		let y = rect.y as f32 + y.clamp(0.0, rect.height.saturating_sub(1) as f32);
		self.fake(MOTION_NOTIFY_EVENT, 0, self.root, x.round() as i16, y.round() as i16)?;
		flush(&self.conn)
	}

	/// Presses or releases `button`.
	pub(super) fn button(&mut self, button: Button, down: bool) -> Result<(), Failure> {
		self.ready()?;
		let number = match button {
			Button::Left => 1,
			Button::Middle => 2,
			Button::Right => 3,
			Button::Back => 8,
			Button::Forward => 9,
		};
		self.press_button(number, down)?;
		flush(&self.conn)
	}

	/// Scrolls by wheel clicks: one per line, or per [`PIXELS_PER_CLICK`].
	pub(super) fn wheel(&mut self, dx: f32, dy: f32, lines: bool) -> Result<(), Failure> {
		self.ready()?;
		let unit = if lines { 1.0 } else { PIXELS_PER_CLICK };
		// (owed, delta, button back, button forward): up 4, down 5, left 6,
		// right 7.
		for (axis, delta, back, forward) in [(0, dx, 6, 7), (1, dy, 4, 5)] {
			if !delta.is_finite() || delta == 0.0 {
				continue;
			}
			let owed = if axis == 0 {
				&mut self.scroll.x
			} else {
				&mut self.scroll.y
			};
			if owed.signum() != delta.signum() {
				*owed = 0.0;
			}
			*owed += delta / unit;
			let clicks = owed.trunc();
			*owed -= clicks;
			let button = if clicks < 0.0 { back } else { forward };
			for _ in 0..(clicks.abs() as u32).min(MAX_CLICKS) {
				self.fake(BUTTON_PRESS_EVENT, button, x11rb::NONE, 0, 0)?;
				self.fake(BUTTON_RELEASE_EVENT, button, x11rb::NONE, 0, 0)?;
			}
		}
		flush(&self.conn)
	}

	/// Presses or releases the key at `code`; a press of a key already held
	/// is a repeat, which the X server makes itself.
	pub(super) fn key(&mut self, code: Code, down: bool) -> Result<(), Failure> {
		self.ready()?;
		let Some(keycode) = code.evdev().and_then(|evdev| u8::try_from(evdev + 8).ok()) else {
			return Ok(());
		};
		if self.held(keycode) == down {
			return Ok(());
		}
		self.press_key(keycode, down)?;
		flush(&self.conn)
	}

	/// Types `text` by key symbol.
	pub(super) fn text(&mut self, text: &str) -> Result<(), Failure> {
		self.ready()?;
		for c in text.chars() {
			let keysym = match c {
				'\n' | '\r' => RETURN,
				'\t' => TAB,
				c if c.is_control() => continue,
				' '..='~' | '\u{a0}'..='\u{ff}' => c as Keysym,
				c => 0x0100_0000 + c as Keysym,
			};
			let found = self.keymap()?.find(keysym);
			let (keycode, shift) = if let Some(found) = found {
				found
			} else {
				let keycode = self.borrow(keysym)?;
				// The levels the server made of it.
				self.keymap()?.find(keysym).unwrap_or((keycode, None))
			};
			if let Some(i) = self.borrowed.iter().position(|&(k, _)| k == keycode) {
				let entry = self.borrowed.remove(i);
				self.borrowed.push(entry);
			}
			self.type_key(keycode, shift)?;
		}
		flush(&self.conn)
	}

	/// Fails when the server takes no injected input, and reads what the
	/// server sent meanwhile (keyboard mapping changes, errors of earlier
	/// requests).
	fn ready(&mut self) -> Result<(), Failure> {
		if !self.xtest {
			return Err(Failure::new(FailureKind::InputPermission, aiden_i18n::tr!("x11.no_xtest")));
		}
		while let Some(event) = self.conn.poll_for_event().map_err(gone)? {
			match event {
				Event::MappingNotify(e) if e.request == Mapping::KEYBOARD => self.keymap = None,
				Event::Error(e) => tracing::debug!(error = ?e.error_kind, "x11 input request failed"),
				_ => {},
			}
		}
		Ok(())
	}

	/// Sends one XTEST event.
	fn fake(&self, kind: u8, detail: u8, root: Window, x: i16, y: i16) -> Result<(), Failure> {
		self
			.conn
			.xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, root, x, y, 0)
			.map_err(gone)?;
		Ok(())
	}

	/// Presses or releases X button `number`, keeping track.
	fn press_button(&mut self, number: u8, down: bool) -> Result<(), Failure> {
		let bit = 1u16 << number;
		if (self.buttons & bit != 0) == down {
			return Ok(());
		}
		self.buttons ^= bit;
		self.fake(
			if down {
				BUTTON_PRESS_EVENT
			} else {
				BUTTON_RELEASE_EVENT
			},
			number,
			0,
			0,
			0,
		)
	}

	/// Whether key `keycode` is held.
	const fn held(&self, keycode: Keycode) -> bool {
		self.keys[keycode as usize / 64] & (1 << (keycode % 64)) != 0
	}

	/// Presses or releases `keycode`, keeping track.
	fn press_key(&mut self, keycode: Keycode, down: bool) -> Result<(), Failure> {
		self.keys[keycode as usize / 64] ^= 1 << (keycode % 64);
		self.fake(
			if down {
				KEY_PRESS_EVENT
			} else {
				KEY_RELEASE_EVENT
			},
			keycode,
			0,
			0,
			0,
		)
	}

	/// Presses and releases `keycode` with Shift down (`Some(true)`), up
	/// (`Some(false)`) or as it is (`None`).
	fn type_key(&mut self, keycode: Keycode, shift: Option<bool>) -> Result<(), Failure> {
		let held: Vec<Keycode> = (0..=255).filter(|&k| self.held(k)).collect();
		let keymap = self.keymap()?;
		let shifts: Vec<Keycode> = held.into_iter().filter(|&k| keymap.is_shift(k)).collect();
		let shift_key = keymap.find(SHIFT_L).map_or(50, |(k, _)| k);
		match shift {
			Some(true) if shifts.is_empty() => {
				self.fake(KEY_PRESS_EVENT, shift_key, 0, 0, 0)?;
				self.tap(keycode)?;
				self.fake(KEY_RELEASE_EVENT, shift_key, 0, 0, 0)
			},
			Some(false) if !shifts.is_empty() => {
				for &k in &shifts {
					self.fake(KEY_RELEASE_EVENT, k, 0, 0, 0)?;
				}
				self.tap(keycode)?;
				for &k in &shifts {
					self.fake(KEY_PRESS_EVENT, k, 0, 0, 0)?;
				}
				Ok(())
			},
			_ => self.tap(keycode),
		}
	}

	/// Presses and releases `keycode` (released first when held).
	fn tap(&mut self, keycode: Keycode) -> Result<(), Failure> {
		if self.held(keycode) {
			self.press_key(keycode, false)?;
		}
		self.fake(KEY_PRESS_EVENT, keycode, 0, 0, 0)?;
		self.fake(KEY_RELEASE_EVENT, keycode, 0, 0, 0)
	}

	/// The keyboard mapping, fetched when unknown.
	fn keymap(&mut self) -> Result<&mut Keymap, Failure> {
		load_keymap(&self.conn, &mut self.keymap)
	}

	/// A key code remapped to `keysym`: an unmapped one this session has not
	/// borrowed, else the one it borrowed least recently.
	fn borrow(&mut self, keysym: Keysym) -> Result<Keycode, Failure> {
		let keymap = load_keymap(&self.conn, &mut self.keymap)?;
		let borrowed = &self.borrowed;
		let spare = (keymap.min..=keymap.max())
			.rev()
			.find(|&k| keymap.syms(k).iter().all(|&s| s == 0) && !borrowed.iter().any(|b| b.0 == k));
		let keycode = match spare {
			Some(keycode) => keycode,
			None if !self.borrowed.is_empty() => self.borrowed.remove(0).0,
			None => {
				return Err(Failure::new(FailureKind::Other, aiden_i18n::tr!("x11.no_spare_key")));
			},
		};
		self.remap(keycode, keysym)?;
		self.borrowed.push((keycode, keysym));
		Ok(keycode)
	}

	/// Maps `keycode` to `keysym` alone (0: unmapped) and reads back the
	/// levels the server made of it.
	fn remap(&mut self, keycode: Keycode, keysym: Keysym) -> Result<(), Failure> {
		self
			.conn
			.change_keyboard_mapping(1, keycode, 1, &[keysym])
			.map_err(gone)?;
		let reply = self
			.conn
			.get_keyboard_mapping(keycode, 1)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		let syms = self.keymap()?.syms_mut(keycode);
		for (i, sym) in syms.iter_mut().enumerate() {
			*sym = reply.keysyms.get(i).copied().unwrap_or(0);
		}
		Ok(())
	}
}

impl Drop for Input {
	fn drop(&mut self) {
		if !self.xtest {
			return;
		}
		for keycode in 0..=255u8 {
			if self.held(keycode) {
				let _ = self.press_key(keycode, false);
			}
		}
		for number in 1..=9 {
			let _ = self.press_button(number, false);
		}
		for (keycode, _) in std::mem::take(&mut self.borrowed) {
			let _ = self.remap(keycode, 0);
		}
		let _ = self.conn.flush();
	}
}

/// `keymap`, fetched from the server when unknown.
fn load_keymap<'a>(
	conn: &RustConnection,
	keymap: &'a mut Option<Keymap>,
) -> Result<&'a mut Keymap, Failure> {
	let loaded = if let Some(loaded) = keymap.take() {
		loaded
	} else {
		let setup = conn.setup();
		let (min, max) = (setup.min_keycode, setup.max_keycode);
		let reply = conn
			.get_keyboard_mapping(min, max - min + 1)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		Keymap { min, per: usize::from(reply.keysyms_per_keycode), syms: reply.keysyms }
	};
	Ok(keymap.insert(loaded))
}

/// The core keyboard mapping: `per` keysyms for each key code from `min`.
struct Keymap {
	/// The first key code.
	min:  Keycode,
	/// Keysyms per key code.
	per:  usize,
	/// The keysyms.
	syms: Vec<Keysym>,
}

impl Keymap {
	/// The last key code.
	fn max(&self) -> Keycode {
		(usize::from(self.min) + self.syms.len() / self.per.max(1))
			.saturating_sub(1)
			.min(255) as u8
	}

	/// `keycode`'s keysyms.
	fn syms(&self, keycode: Keycode) -> &[Keysym] {
		let start = usize::from(keycode - self.min) * self.per;
		&self.syms[start..start + self.per]
	}

	/// `keycode`'s keysyms, to change.
	fn syms_mut(&mut self, keycode: Keycode) -> &mut [Keysym] {
		let start = usize::from(keycode - self.min) * self.per;
		&mut self.syms[start..start + self.per]
	}

	/// Whether `keycode` is a Shift key.
	fn is_shift(&self, keycode: Keycode) -> bool {
		(self.min..=self.max()).contains(&keycode)
			&& matches!(self.syms(keycode).first(), Some(&(SHIFT_L | SHIFT_R)))
	}

	/// The key code typing `keysym` on the first group and whether Shift
	/// selects it (`Some(false)`: Shift must be up).
	fn find(&self, keysym: Keysym) -> Option<(Keycode, Option<bool>)> {
		if self.per == 0 {
			return None;
		}
		// An uppercase Latin letter is also the shifted level of a key that
		// lists only the lowercase one.
		let lower = match keysym {
			0x41..=0x5a | 0xc0..=0xd6 | 0xd8..=0xde => Some(keysym + 0x20),
			_ => None,
		};
		let mut shifted = None;
		for keycode in self.min..=self.max() {
			let syms = self.syms(keycode);
			if syms[0] == keysym {
				// Shift up, unless it types the same either way.
				let shift = (syms.get(1) != Some(&keysym)).then_some(false);
				return Some((keycode, shift));
			}
			if shifted.is_none()
				&& (syms.get(1) == Some(&keysym)
					|| (lower == Some(syms[0]) && syms.get(1).is_none_or(|&s| s == 0)))
			{
				shifted = Some((keycode, Some(true)));
			}
		}
		shifted
	}
}

#[cfg(test)]
mod tests {
	use super::Keymap;

	#[test]
	fn keymap_levels() {
		// 38: a A, 39: b (uppercase implied), 40: 1 !, 41: Shift_L.
		let keymap =
			Keymap { min: 38, per: 2, syms: vec![0x61, 0x41, 0x62, 0, 0x31, 0x21, 0xffe1, 0] };
		assert_eq!(keymap.find(0x61), Some((38, Some(false))));
		assert_eq!(keymap.find(0x41), Some((38, Some(true))));
		assert_eq!(keymap.find(0x62), Some((39, Some(false))));
		assert_eq!(keymap.find(0x42), Some((39, Some(true))));
		assert_eq!(keymap.find(0x21), Some((40, Some(true))));
		assert_eq!(keymap.find(0xffe1), Some((41, Some(false))));
		assert_eq!(keymap.find(0x20ac), None);
	}
}
