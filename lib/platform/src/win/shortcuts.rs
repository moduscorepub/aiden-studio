//! Global shortcuts: system-wide hot keys (`RegisterHotKey`) owned by the
//! window, whose presses arrive as `WM_HOTKEY` and reach the app as
//! [`Event::GlobalShortcut`](crate::Event::GlobalShortcut).

use std::{cell::RefCell, io};

use windows_sys::Win32::{
	Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, WPARAM},
	UI::Input::KeyboardAndMouse::{
		HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
		UnregisterHotKey, VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
		VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
		VkKeyScanW,
	},
};

use super::window::Shared;
use crate::{Accelerator, Event, HostError, Key, Keymap};

/// The largest hot-key id an application may use.
const MAX_ID: i32 = 0xbfff;

/// The window's registered hot keys: `(id, accelerator)`.
pub struct Shortcuts {
	/// Registered hot keys, by `RegisterHotKey` id.
	registered: RefCell<Vec<(i32, Accelerator)>>,
}

impl Shortcuts {
	/// None registered.
	pub const fn new() -> Self {
		Self { registered: RefCell::new(Vec::new()) }
	}

	/// Registers `accelerator` as a hot key of `hwnd` (a no-op when this
	/// window already holds it). Fails with [`HostError::Unsupported`] for a
	/// key without a virtual key, or [`HostError::Failed`] when another
	/// application (or the system) holds the combination.
	pub fn register(&self, hwnd: HWND, accelerator: Accelerator) -> Result<(), HostError> {
		if self.id(accelerator).is_some() {
			return Ok(());
		}
		let (mods, key) = hot_key(accelerator).ok_or(HostError::Unsupported)?;
		let id = {
			let registered = self.registered.borrow();
			(1..=MAX_ID).find(|id| registered.iter().all(|&(taken, _)| taken != *id))
		}
		.ok_or_else(|| {
			HostError::Failed(aiden_i18n::tr!("shortcut_error.too_many").into_owned())
		})?;
		// SAFETY: registers a hot key for this thread's window.
		if unsafe { RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, u32::from(key)) } == 0 {
			let error = io::Error::last_os_error();
			tracing::debug!(error = %error, "cannot register the global shortcut");
			return Err(HostError::Failed(
				if error.raw_os_error() == Some(ERROR_HOTKEY_ALREADY_REGISTERED as i32) {
					aiden_i18n::tr!(
						"shortcut_error.taken_windows",
						accelerator = accelerator.to_string()
					)
				} else {
					format!("cannot register {accelerator}: {error}")
				},
			));
		}
		self.registered.borrow_mut().push((id, accelerator));
		Ok(())
	}

	/// Unregisters `accelerator` (no-op when this window does not hold it).
	pub fn unregister(&self, hwnd: HWND, accelerator: Accelerator) {
		let Some(id) = self.id(accelerator) else {
			return;
		};
		// SAFETY: releases this window's own hot key.
		unsafe { UnregisterHotKey(hwnd, id) };
		self
			.registered
			.borrow_mut()
			.retain(|&(taken, _)| taken != id);
	}

	/// The accelerator of the hot key `WM_HOTKEY` reported (its id in
	/// `wParam`).
	pub fn pressed(&self, wparam: WPARAM) -> Option<Accelerator> {
		self
			.registered
			.borrow()
			.iter()
			.find(|&&(id, _)| usize::try_from(id).is_ok_and(|id| id == wparam))
			.map(|&(_, accelerator)| accelerator)
	}

	/// Unregisters every hot key of the destroyed window.
	pub fn clear(&self, hwnd: HWND) {
		for (id, _) in self.registered.take() {
			// SAFETY: releases this window's own hot key.
			unsafe { UnregisterHotKey(hwnd, id) };
		}
	}

	/// The id `accelerator` is registered under.
	fn id(&self, accelerator: Accelerator) -> Option<i32> {
		self
			.registered
			.borrow()
			.iter()
			.find(|&&(_, held)| held == accelerator)
			.map(|&(id, _)| id)
	}
}

impl Shared {
	/// `WM_HOTKEY`: the hot key with id `wparam` was pressed; delivers its
	/// [`Event::GlobalShortcut`].
	pub(super) fn hot_key(&self, wparam: WPARAM) {
		if let Some(accelerator) = self.shortcuts.pressed(wparam) {
			self.dispatch(Event::GlobalShortcut(accelerator));
		}
	}
}

/// The `RegisterHotKey` modifiers and virtual key of `accelerator` under
/// the PC keymap (the shortcut key and Ctrl are Ctrl, Meta the Windows
/// key). Letters, digits, Space, named keys and F1–F20 have fixed keys;
/// other characters take the key the current keyboard layout types them
/// with, plus the modifiers it needs (Shift for `+` on US layouts, Ctrl+Alt
/// for `AltGr` characters). `None` for characters the layout cannot type and
/// other keys.
fn hot_key(accelerator: Accelerator) -> Option<(HOT_KEY_MODIFIERS, VIRTUAL_KEY)> {
	let (key, layout_mods) = match (fixed_key(accelerator.key), accelerator.key) {
		(Some(key), _) => (key, 0),
		(None, Key::Char(ch)) => layout_key(ch)?,
		(None, _) => return None,
	};
	Some((modifiers(accelerator) | layout_mods, key))
}

/// The hot-key modifiers `accelerator` holds under the PC keymap.
fn modifiers(accelerator: Accelerator) -> HOT_KEY_MODIFIERS {
	let held = accelerator.modifiers(Keymap::Pc);
	[
		(held.primary, MOD_CONTROL),
		(held.secondary, MOD_WIN),
		(held.alt, MOD_ALT),
		(held.shift, MOD_SHIFT),
	]
	.into_iter()
	.filter(|&(on, _)| on)
	.fold(0, |mods, (_, bit)| mods | bit)
}

/// The layout-independent virtual key of `key`: ASCII letters and digits
/// (`VK_A`… and `VK_0`… are their characters), Space, the named keys and
/// F1–F20.
fn fixed_key(key: Key) -> Option<VIRTUAL_KEY> {
	Some(match key {
		Key::Char(ch) if ch.is_ascii_alphanumeric() => ch.to_ascii_uppercase() as VIRTUAL_KEY,
		Key::Char(' ') | Key::Space => VK_SPACE,
		Key::Enter => VK_RETURN,
		Key::Escape => VK_ESCAPE,
		Key::Tab => VK_TAB,
		Key::Backspace => VK_BACK,
		Key::Delete => VK_DELETE,
		Key::Left => VK_LEFT,
		Key::Right => VK_RIGHT,
		Key::Up => VK_UP,
		Key::Down => VK_DOWN,
		Key::Home => VK_HOME,
		Key::End => VK_END,
		Key::PageUp => VK_PRIOR,
		Key::PageDown => VK_NEXT,
		Key::F(n @ 1..=20) => VK_F1 + VIRTUAL_KEY::from(n - 1),
		Key::Char(_) | Key::F(_) | Key::Other(_) => return None,
	})
}

/// The virtual key and modifiers typing `ch` on the thread's keyboard
/// layout (`VkKeyScanW`); `None` when the layout has no key for it.
fn layout_key(ch: char) -> Option<(VIRTUAL_KEY, HOT_KEY_MODIFIERS)> {
	let mut buffer = [0u16; char::MAX_LEN_UTF16];
	let [unit] = ch.encode_utf16(&mut buffer) else {
		return None;
	};
	// SAFETY: plain keyboard-layout query.
	let scan = unsafe { VkKeyScanW(*unit) };
	let [key, shift_state] = scan.to_le_bytes();
	if scan == -1 || key == 0 {
		return None;
	}
	let mods = [(1, MOD_SHIFT), (2, MOD_CONTROL), (4, MOD_ALT)]
		.into_iter()
		.filter(|&(bit, _)| shift_state & bit != 0)
		.fold(0, |mods, (_, flag)| mods | flag);
	Some((VIRTUAL_KEY::from(key), mods))
}

#[cfg(test)]
mod tests {
	use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_F13, VK_PRIOR};

	use super::*;

	/// The hot key of accelerator string `s`.
	fn hot(s: &str) -> Option<(HOT_KEY_MODIFIERS, VIRTUAL_KEY)> {
		hot_key(s.parse().unwrap())
	}

	#[test]
	fn hot_keys_use_pc_modifiers_and_layout_independent_keys() {
		assert_eq!(hot("CmdOrCtrl+Shift+Z"), Some((MOD_CONTROL | MOD_SHIFT, u16::from(b'Z'))));
		assert_eq!(hot("Ctrl+Alt+7"), Some((MOD_CONTROL | MOD_ALT, u16::from(b'7'))));
		assert_eq!(hot("Super+Space"), Some((MOD_WIN, VK_SPACE)));
		assert_eq!(hot("Meta+CmdOrCtrl+F13"), Some((MOD_CONTROL | MOD_WIN, VK_F13)));
		assert_eq!(hot("Alt+PageUp"), Some((MOD_ALT, VK_PRIOR)));
		assert_eq!(hot("CmdOrCtrl+Unidentified"), None);
	}
}
