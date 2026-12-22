//! The seat's keyboard: a keymap and its modifier and layout state, compose
//! (dead key) sequences from the locale's table, and the translation of
//! evdev key codes into [`Key`], `NSEvent.characters` and typed text.
//!
//! The keymap is the server's, compiled by xkbcommon: the one the
//! compositor sends (Wayland: mapped, else read through, since proxies such
//! as Sommelier may pass a descriptor that doesn't seek) or the X server's
//! XKB keyboard (through libxkbcommon-x11), with the modifier and layout
//! state the server reports.
//! When that fails, keys still type ([`Keyboard::fallback`]): xkbcommon
//! compiles the layout the server names (X11's `_XKB_RULES_NAMES`) or its
//! default one, and without libxkbcommon or its layout data the built-in US
//! layout ([`us`]) stands in. A fallback on Wayland follows the keys pressed
//! for its modifiers ([`StateFrom::Keys`]): the compositor's masks are for a
//! keymap it doesn't have.

mod us;

use std::{
	ffi::{CStr, CString, c_char, c_void},
	fs::File,
	io::{self, Read},
	os::fd::{AsRawFd, OwnedFd},
	ptr::{self, NonNull},
};

use aiden_input::Held;
use xkbcommon_dl::{
	XkbCommon, XkbCommonCompose, keysyms, x11::xkbcommon_x11_option, xkb_compose_compile_flags,
	xkb_compose_feed_result, xkb_compose_state, xkb_compose_state_flags, xkb_compose_status,
	xkb_compose_table, xkb_context, xkb_context_flags, xkb_key_direction, xkb_keymap,
	xkb_keymap_compile_flags, xkb_keymap_format, xkb_keysym_t, xkb_rule_names, xkb_state,
	xkb_state_component, xkbcommon_compose_option, xkbcommon_option,
};

use crate::{Code, Key, conventions, keycodes};

/// Offset of xkb key codes over evdev codes.
const EVDEV_OFFSET: u32 = 8;
/// The highest evdev code an X keycode can carry (X keycodes stop at 255).
const LAST_CODE: u32 = 255 - EVDEV_OFFSET;

/// What a key press types once compose sequences are applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
	/// Text to insert.
	Text(String),
	/// A dead key or compose sequence is in progress: its keys so far.
	Composing(String),
	/// A sequence was canceled, or the key types nothing.
	Nothing,
}

/// Where a keyboard's modifier and layout state comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateFrom {
	/// The server's masks ([`Keyboard::set_modifiers`]): those of its own
	/// keymap, or X11's core modifiers, which every xkb keymap puts first.
	Server,
	/// The keys pressed ([`Keyboard::follow`]), when the server's masks are
	/// for a keymap the keyboard doesn't have.
	Keys,
}

/// An xkb layout by its rule names (`setxkbmap -query`'s fields). A field
/// left out takes libxkbcommon's default: `XKB_DEFAULT_RULES` and the like,
/// else `evdev`, `pc105`, `us`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Names {
	/// The rules file.
	pub rules:   Option<CString>,
	/// The keyboard model.
	pub model:   Option<CString>,
	/// The layouts, comma-separated.
	pub layout:  Option<CString>,
	/// Each layout's variant, comma-separated.
	pub variant: Option<CString>,
	/// The options, comma-separated.
	pub options: Option<CString>,
}

impl Names {
	/// The names an X server publishes in its root window's
	/// `_XKB_RULES_NAMES`: rules, model, layout, variant and options, each
	/// NUL-terminated (empty when unset).
	pub fn from_x11(value: &[u8]) -> Self {
		let mut fields = value
			.split(|&byte| byte == 0)
			.map(|field| CString::new(field).ok().filter(|field| !field.is_empty()));
		let mut next = || fields.next().flatten();
		Self { rules: next(), model: next(), layout: next(), variant: next(), options: next() }
	}
}

/// A compose table and the sequence in progress.
struct Compose {
	/// The library.
	lib:   &'static XkbCommonCompose,
	/// The locale's table.
	table: NonNull<xkb_compose_table>,
	/// The sequence state.
	state: NonNull<xkb_compose_state>,
	/// Characters of the sequence so far (shown as preedit).
	keys:  String,
}

impl Drop for Compose {
	fn drop(&mut self) {
		// SAFETY: both were created by this library and are released once.
		unsafe {
			(self.lib.xkb_compose_state_unref)(self.state.as_ptr());
			(self.lib.xkb_compose_table_unref)(self.table.as_ptr());
		}
	}
}

/// A keymap and its state.
pub struct Keyboard {
	/// The keymap.
	map:   Map,
	/// Where its state comes from.
	state: StateFrom,
}

/// A keymap of either kind.
enum Map {
	/// Compiled by libxkbcommon.
	Xkb(Xkb),
	/// The built-in US layout.
	Us(us::Us),
}

impl Keyboard {
	/// Compiles the text keymap the compositor sent (`size` bytes of `fd`,
	/// NUL included). `None` (logged) when the keymap can't be read, without
	/// libxkbcommon, or for a keymap it rejects.
	pub fn from_keymap(fd: OwnedFd, size: u32) -> Option<Self> {
		let text = match read_keymap(File::from(fd), size) {
			Ok(text) => text,
			Err(err) => {
				tracing::warn!(error = %err, size, "cannot read the keymap");
				return None;
			},
		};
		let xkb = Xkb::from_string(&text);
		if xkb.is_none() {
			tracing::warn!(size, "cannot compile the compositor's keymap");
		}
		Some(Self { map: Map::Xkb(xkb?), state: StateFrom::Server })
	}

	/// The X server's core keyboard (XKB's: its keymap and current state) on
	/// the `xcb_connection_t` `connection`, whose XKB extension this sets
	/// up. `None` (logged) without libxkbcommon(-x11) or XKB.
	pub fn from_x11(connection: NonNull<c_void>) -> Option<Self> {
		Some(Self { map: Map::Xkb(Xkb::from_x11(connection)?), state: StateFrom::Server })
	}

	/// The layout `names` names, else the built-in US layout when
	/// libxkbcommon or its layout data are missing: what keys type when the
	/// server's keymap can't be had. Logs which.
	pub fn fallback(names: &Names, state: StateFrom) -> Self {
		let map = if let Some(xkb) = Xkb::from_names(names) {
			tracing::warn!(?names, "typing with the layout the rule names give");
			Map::Xkb(xkb)
		} else {
			tracing::warn!("typing with the built-in US layout");
			Map::Us(us::Us::default())
		};
		Self { map, state }
	}

	/// Applies the server's modifier state (depressed, latched and locked
	/// modifiers) and layout state (depressed, latched and locked layouts),
	/// unless the keyboard follows the keys ([`StateFrom::Keys`]).
	pub fn set_modifiers(&self, mods: [u32; 3], layouts: [u32; 3]) {
		if self.state == StateFrom::Keys {
			return;
		}
		match &self.map {
			Map::Xkb(xkb) => xkb.set_modifiers(mods, layouts),
			Map::Us(us) => us.set_modifiers(mods),
		}
	}

	/// The modifier and layout state in effect, as
	/// [`set_modifiers`](Self::set_modifiers) takes it.
	pub fn modifiers(&self) -> ([u32; 3], [u32; 3]) {
		match &self.map {
			Map::Xkb(xkb) => xkb.modifiers(),
			Map::Us(us) => (us.modifiers(), [0; 3]),
		}
	}

	/// Follows evdev key `code` going down or up when the keyboard's state
	/// comes from the keys ([`StateFrom::Keys`]): the modifiers held after
	/// it, else `None`.
	pub fn follow(&self, code: u32, down: bool) -> Option<Held> {
		if self.state != StateFrom::Keys {
			return None;
		}
		match &self.map {
			Map::Xkb(xkb) => xkb.follow(code, down),
			Map::Us(us) => us.follow(code, down),
		}
		Some(self.held())
	}

	/// Starts over as focus arrives with the keys `pressed` down (evdev
	/// codes), when the keyboard's state comes from the keys: locks stay,
	/// the modifiers held are those of `pressed`, which it returns; else
	/// `None`.
	pub fn refocus(&self, pressed: impl IntoIterator<Item = u32>) -> Option<Held> {
		if self.state != StateFrom::Keys {
			return None;
		}
		match &self.map {
			Map::Xkb(xkb) => xkb.refocus(pressed),
			Map::Us(us) => us.refocus(pressed),
		}
		Some(self.held())
	}

	/// The physical modifiers in effect.
	pub fn held(&self) -> Held {
		match &self.map {
			Map::Xkb(xkb) => xkb.held(),
			Map::Us(us) => us.held(),
		}
	}

	/// Whether evdev key `code` auto-repeats.
	pub fn repeats(&self, code: u32) -> bool {
		match &self.map {
			Map::Xkb(xkb) => xkb.repeats(code),
			Map::Us(_) => us::repeats(code),
		}
	}

	/// The key symbol evdev key `code` produces in the current state.
	pub fn sym(&self, code: u32) -> xkb_keysym_t {
		match &self.map {
			Map::Xkb(xkb) => xkb.sym(code),
			Map::Us(us) => us.sym(code),
		}
	}

	/// The printable character of `sym`.
	fn printable(&self, sym: xkb_keysym_t) -> Option<char> {
		match &self.map {
			Map::Xkb(xkb) => xkb.printable(sym),
			Map::Us(_) => us::char_of(sym),
		}
	}

	/// Logical key of evdev key `code`, like the macOS host's: named keys,
	/// then the printable character with Shift applied and other modifiers
	/// ignored (`charactersIgnoringModifiers`), then the key of the physical
	/// [`Code`].
	pub fn key(&self, code: u32, held: Held) -> Key {
		if let Some(key) = named(self.sym(code)) {
			return key;
		}
		self
			.level_char(code, u32::from(held.shift))
			.map_or_else(|| Key::from(virtual_key(code)), Key::Char)
	}

	/// What evdev key `code` types with no modifier held in the current
	/// layout: the printable character of its level-0 key symbol (`None`
	/// for keys typing no character, dead keys included).
	pub fn unshifted(&self, code: u32) -> Option<char> {
		self.level_char(code, 0)
	}

	/// The evdev key that types `ch` in the current layout, unshifted or
	/// with Shift (the lowest code when several do): the key an input
	/// method's commit of `ch` stands for. `None` when no key types it.
	pub fn code_of(&self, ch: char) -> Option<u32> {
		(1..=LAST_CODE).find(|&code| (0..2).any(|level| self.level_char(code, level) == Some(ch)))
	}

	/// The printable character of evdev key `code`'s first key symbol at
	/// shift level `level` of the current layout.
	fn level_char(&self, code: u32, level: u32) -> Option<char> {
		let sym = match &self.map {
			Map::Xkb(xkb) => xkb.level_sym(code, level),
			Map::Us(_) => us::level_sym(code, level),
		};
		self.printable(sym?)
	}

	/// `NSEvent.characters` of evdev key `code`: what it types with every
	/// modifier but Control applied (so `AltGr` characters count), the
	/// control character of Return/Tab/Delete/Escape, or the
	/// `NSFunctionKey` character of navigation and function keys; empty for
	/// modifiers and dead keys.
	pub fn characters(&self, code: u32, key: Key) -> String {
		let sym = self.sym(code);
		if let Some(ch) = self.printable(sym) {
			return String::from(ch);
		}
		conventions::named_characters(key)
			.or_else(|| {
				(keysyms::F1..=keysyms::F35)
					.contains(&sym)
					.then(|| conventions::function_key_characters(sym - keysyms::F1 + 1))
					.flatten()
			})
			.map_or_default(String::from)
	}

	/// The text evdev key `code` types into a field, through compose
	/// sequences (dead keys first).
	pub fn typed(&mut self, code: u32) -> Typed {
		match &mut self.map {
			Map::Xkb(xkb) => xkb.typed(code),
			Map::Us(us) => {
				us::char_of(us.sym(code)).map_or(Typed::Nothing, |ch| Typed::Text(ch.into()))
			},
		}
	}

	/// Forgets a compose sequence in progress (focus moved, or the key was
	/// consumed as a shortcut).
	pub fn reset_compose(&mut self) {
		if let Map::Xkb(xkb) = &mut self.map {
			xkb.reset_compose();
		}
	}
}

/// A keymap compiled by libxkbcommon, and its state.
struct Xkb {
	/// The library.
	lib:     &'static XkbCommon,
	/// The context the keymap was compiled in.
	context: NonNull<xkb_context>,
	/// The keymap.
	keymap:  NonNull<xkb_keymap>,
	/// The modifier and layout state.
	state:   NonNull<xkb_state>,
	/// Dead keys and compose sequences, when the locale has a table.
	compose: Option<Compose>,
}

impl Drop for Xkb {
	fn drop(&mut self) {
		self.compose = None;
		// SAFETY: created by this library in `assemble` and released once.
		unsafe {
			(self.lib.xkb_state_unref)(self.state.as_ptr());
			(self.lib.xkb_keymap_unref)(self.keymap.as_ptr());
			(self.lib.xkb_context_unref)(self.context.as_ptr());
		}
	}
}

impl Xkb {
	/// Compiles the text keymap `text`; `None` without libxkbcommon or for a
	/// keymap it rejects.
	fn from_string(text: &CStr) -> Option<Self> {
		let (lib, context) = context()?;
		// SAFETY: `context` is live and `text` NUL-terminated.
		let keymap = unsafe {
			(lib.xkb_keymap_new_from_string)(
				context.as_ptr(),
				text.as_ptr(),
				xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1,
				xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
			)
		};
		// SAFETY: `keymap` is live.
		Self::assemble(lib, context, keymap, |keymap| unsafe { (lib.xkb_state_new)(keymap.as_ptr()) })
	}

	/// See [`Keyboard::from_x11`].
	fn from_x11(connection: NonNull<c_void>) -> Option<Self> {
		let Some(x11) = xkbcommon_x11_option() else {
			tracing::warn!("cannot load libxkbcommon-x11");
			return None;
		};
		let conn = connection.as_ptr();
		let (mut major, mut minor, mut event, mut error) = (0, 0, 0, 0);
		// SAFETY: `conn` is a live connection; the outputs are writable.
		let set_up = unsafe {
			(x11.xkb_x11_setup_xkb_extension)(
				conn,
				xkbcommon_dl::x11::XKB_X11_MIN_MAJOR_XKB_VERSION,
				xkbcommon_dl::x11::XKB_X11_MIN_MINOR_XKB_VERSION,
				xkbcommon_dl::x11::xkb_x11_setup_xkb_extension_flags::XKB_X11_SETUP_XKB_EXTENSION_NO_FLAGS,
				&mut major,
				&mut minor,
				&mut event,
				&mut error,
			)
		};
		if set_up == 0 {
			tracing::warn!("the X server has no usable XKB extension");
			return None;
		}
		// SAFETY: `conn` is live with XKB set up.
		let device = unsafe { (x11.xkb_x11_get_core_keyboard_device_id)(conn) };
		if device < 0 {
			tracing::warn!("the X server has no core keyboard");
			return None;
		}
		let (lib, context) = context()?;
		// SAFETY: `context` and `conn` are live, `device` the core keyboard.
		let keymap = unsafe {
			(x11.xkb_x11_keymap_new_from_device)(
				context.as_ptr(),
				conn,
				device,
				xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
			)
		};
		let xkb = Self::assemble(lib, context, keymap, |keymap| {
			// SAFETY: `keymap` and `conn` are live.
			unsafe { (x11.xkb_x11_state_new_from_device)(keymap.as_ptr(), conn, device) }
		});
		if xkb.is_none() {
			tracing::warn!(device, "cannot read the X server's keymap");
		}
		xkb
	}

	/// Compiles the layout `names` names; `None` (logged) without
	/// libxkbcommon or the layout data it reads.
	fn from_names(names: &Names) -> Option<Self> {
		let (lib, context) = context()?;
		let name = |field: &Option<CString>| field.as_deref().map_or(ptr::null(), CStr::as_ptr);
		let rule_names = xkb_rule_names {
			rules:   name(&names.rules),
			model:   name(&names.model),
			layout:  name(&names.layout),
			variant: name(&names.variant),
			options: name(&names.options),
		};
		// SAFETY: `context` is live; the names outlive the call.
		let keymap = unsafe {
			(lib.xkb_keymap_new_from_names)(
				context.as_ptr(),
				&rule_names,
				xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
			)
		};
		// SAFETY: `keymap` is live.
		let xkb = Self::assemble(lib, context, keymap, |keymap| unsafe {
			(lib.xkb_state_new)(keymap.as_ptr())
		});
		if xkb.is_none() {
			tracing::warn!(?names, "cannot compile the layout (is xkb-data installed?)");
		}
		xkb
	}

	/// The keymap `keymap` compiled in `context`, with the state `state`
	/// makes for it; `None` when either is null, releasing the rest.
	fn assemble(
		lib: &'static XkbCommon,
		context: NonNull<xkb_context>,
		keymap: *mut xkb_keymap,
		state: impl FnOnce(NonNull<xkb_keymap>) -> *mut xkb_state,
	) -> Option<Self> {
		let Some(keymap) = NonNull::new(keymap) else {
			// SAFETY: created by the caller, released once.
			unsafe { (lib.xkb_context_unref)(context.as_ptr()) };
			return None;
		};
		let Some(state) = NonNull::new(state(keymap)) else {
			// SAFETY: created by the caller, released once.
			unsafe {
				(lib.xkb_keymap_unref)(keymap.as_ptr());
				(lib.xkb_context_unref)(context.as_ptr());
			}
			return None;
		};
		let compose = compose(context);
		Some(Self { lib, context, keymap, state, compose })
	}

	/// See [`Keyboard::set_modifiers`].
	fn set_modifiers(&self, mods: [u32; 3], layouts: [u32; 3]) {
		let [depressed, latched, locked] = mods;
		let [base, latched_layout, locked_layout] = layouts;
		// SAFETY: `state` is live.
		unsafe {
			(self.lib.xkb_state_update_mask)(
				self.state.as_ptr(),
				depressed,
				latched,
				locked,
				base,
				latched_layout,
				locked_layout,
			);
		}
	}

	/// See [`Keyboard::modifiers`].
	fn modifiers(&self) -> ([u32; 3], [u32; 3]) {
		let state = self.state.as_ptr();
		let mods = |component| {
			// SAFETY: `state` is live.
			unsafe { (self.lib.xkb_state_serialize_mods)(state, component) }
		};
		let layout = |component| {
			// SAFETY: `state` is live.
			unsafe { (self.lib.xkb_state_serialize_layout)(state, component) }
		};
		(
			[
				mods(xkb_state_component::XKB_STATE_MODS_DEPRESSED),
				mods(xkb_state_component::XKB_STATE_MODS_LATCHED),
				mods(xkb_state_component::XKB_STATE_MODS_LOCKED),
			],
			[
				layout(xkb_state_component::XKB_STATE_LAYOUT_DEPRESSED),
				layout(xkb_state_component::XKB_STATE_LAYOUT_LATCHED),
				layout(xkb_state_component::XKB_STATE_LAYOUT_LOCKED),
			],
		)
	}

	/// Moves the state by evdev key `code` going down or up.
	fn follow(&self, code: u32, down: bool) {
		let direction = if down {
			xkb_key_direction::XKB_KEY_DOWN
		} else {
			xkb_key_direction::XKB_KEY_UP
		};
		// SAFETY: `state` is live; any code is accepted.
		unsafe {
			(self.lib.xkb_state_update_key)(self.state.as_ptr(), code + EVDEV_OFFSET, direction)
		};
	}

	/// See [`Keyboard::refocus`].
	fn refocus(&self, pressed: impl IntoIterator<Item = u32>) {
		let state = self.state.as_ptr();
		// SAFETY: `state` is live.
		unsafe {
			let locked =
				(self.lib.xkb_state_serialize_mods)(state, xkb_state_component::XKB_STATE_MODS_LOCKED);
			let layout = (self.lib.xkb_state_serialize_layout)(
				state,
				xkb_state_component::XKB_STATE_LAYOUT_LOCKED,
			);
			(self.lib.xkb_state_update_mask)(state, 0, 0, locked, 0, 0, layout);
		}
		for code in pressed {
			self.follow(code, true);
		}
	}

	/// See [`Keyboard::held`].
	fn held(&self) -> Held {
		let active = |name: &CStr| {
			// SAFETY: `state` is live and `name` NUL-terminated.
			unsafe {
				(self.lib.xkb_state_mod_name_is_active)(
					self.state.as_ptr(),
					name.as_ptr(),
					xkb_state_component::XKB_STATE_MODS_EFFECTIVE,
				) > 0
			}
		};
		Held {
			shift: active(c"Shift"),
			ctrl:  active(c"Control"),
			alt:   active(c"Mod1"),
			meta:  active(c"Mod4"),
		}
	}

	/// See [`Keyboard::repeats`].
	fn repeats(&self, code: u32) -> bool {
		// SAFETY: `keymap` is live; any code is accepted.
		unsafe { (self.lib.xkb_keymap_key_repeats)(self.keymap.as_ptr(), code + EVDEV_OFFSET) != 0 }
	}

	/// See [`Keyboard::sym`].
	fn sym(&self, code: u32) -> xkb_keysym_t {
		// SAFETY: `state` is live; any code is accepted.
		unsafe { (self.lib.xkb_state_key_get_one_sym)(self.state.as_ptr(), code + EVDEV_OFFSET) }
	}

	/// The printable character of `sym`.
	fn printable(&self, sym: xkb_keysym_t) -> Option<char> {
		// SAFETY: pure function.
		let ch = char::from_u32(unsafe { (self.lib.xkb_keysym_to_utf32)(sym) })?;
		(ch != '\0' && !ch.is_control()).then_some(ch)
	}

	/// The first key symbol of evdev key `code` at shift level `level` of
	/// the current layout.
	fn level_sym(&self, code: u32, level: u32) -> Option<xkb_keysym_t> {
		let keycode = code + EVDEV_OFFSET;
		// SAFETY: `state` is live; any code is accepted.
		let layout = unsafe { (self.lib.xkb_state_key_get_layout)(self.state.as_ptr(), keycode) };
		let mut syms: *const xkb_keysym_t = ptr::null();
		// SAFETY: `keymap` is live and `syms` writable; the array it points
		// to belongs to the keymap.
		let count = unsafe {
			(self.lib.xkb_keymap_key_get_syms_by_level)(
				self.keymap.as_ptr(),
				keycode,
				layout,
				level,
				&mut syms,
			)
		};
		// SAFETY: `count` > 0 symbols live at `syms`.
		(count > 0 && !syms.is_null()).then(|| unsafe { *syms })
	}

	/// See [`Keyboard::typed`].
	fn typed(&mut self, code: u32) -> Typed {
		let sym = self.sym(code);
		let dead = self.dead_character(sym);
		if let Some(compose) = &mut self.compose {
			let lib = compose.lib;
			// SAFETY: `state` is live.
			let fed = unsafe { (lib.xkb_compose_state_feed)(compose.state.as_ptr(), sym) };
			if fed == xkb_compose_feed_result::XKB_COMPOSE_FEED_ACCEPTED {
				// SAFETY: as above.
				let status = unsafe { (lib.xkb_compose_state_get_status)(compose.state.as_ptr()) };
				match status {
					xkb_compose_status::XKB_COMPOSE_COMPOSING => {
						if let Some(ch) = dead {
							compose.keys.push(ch);
						}
						return Typed::Composing(compose.keys.clone());
					},
					xkb_compose_status::XKB_COMPOSE_COMPOSED => {
						compose.keys.clear();
						let text = utf8(|buffer, size| {
							// SAFETY: `buffer` has `size` writable bytes.
							unsafe {
								(lib.xkb_compose_state_get_utf8)(compose.state.as_ptr(), buffer, size)
							}
						});
						// SAFETY: as above.
						unsafe { (lib.xkb_compose_state_reset)(compose.state.as_ptr()) };
						return if text.is_empty() {
							Typed::Nothing
						} else {
							Typed::Text(text)
						};
					},
					xkb_compose_status::XKB_COMPOSE_CANCELLED => {
						compose.keys.clear();
						// SAFETY: as above.
						unsafe { (lib.xkb_compose_state_reset)(compose.state.as_ptr()) };
						return Typed::Nothing;
					},
					xkb_compose_status::XKB_COMPOSE_NOTHING => {},
				}
			}
		}
		let (lib, state) = (self.lib, self.state);
		let text = utf8(|buffer, size| {
			// SAFETY: `state` is live and `buffer` has `size` writable bytes.
			unsafe { (lib.xkb_state_key_get_utf8)(state.as_ptr(), code + EVDEV_OFFSET, buffer, size) }
		});
		let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
		if text.is_empty() {
			Typed::Nothing
		} else {
			Typed::Text(text)
		}
	}

	/// See [`Keyboard::reset_compose`].
	fn reset_compose(&mut self) {
		if let Some(compose) = &mut self.compose {
			compose.keys.clear();
			// SAFETY: `state` is live.
			unsafe { (compose.lib.xkb_compose_state_reset)(compose.state.as_ptr()) };
		}
	}

	/// The spacing character of dead-key symbol `sym` (`dead_acute` → ´),
	/// else its own character.
	fn dead_character(&self, sym: xkb_keysym_t) -> Option<char> {
		let spacing = match sym {
			keysyms::dead_grave => '`',
			keysyms::dead_acute => '´',
			keysyms::dead_circumflex => '^',
			keysyms::dead_tilde => '~',
			keysyms::dead_macron => '¯',
			keysyms::dead_breve => '˘',
			keysyms::dead_abovedot => '˙',
			keysyms::dead_diaeresis => '¨',
			keysyms::dead_abovering => '˚',
			keysyms::dead_doubleacute => '˝',
			keysyms::dead_caron => 'ˇ',
			keysyms::dead_cedilla => '¸',
			keysyms::dead_ogonek => '˛',
			_ => return self.printable(sym),
		};
		Some(spacing)
	}
}

/// The keymap text the compositor sent in `file` (`size` bytes, NUL
/// included): mapped from its start, as the protocol has clients read it,
/// else read through from where it stands (a pipe neither maps nor seeks).
///
/// # Errors
/// The descriptor neither maps nor reads, or holds no text.
fn read_keymap(file: File, size: u32) -> io::Result<CString> {
	let mut len = size as usize;
	// Touching a mapped page past the end of a file faults: a file shorter
	// than the size sent is mapped as far as it goes.
	if let Ok(meta) = file.metadata()
		&& meta.is_file()
	{
		len = len.min(usize::try_from(meta.len()).unwrap_or(usize::MAX));
	}
	// Private mappings are the protocol's since wl_keyboard 7; older
	// compositors' memory may only map shared (read-only either way).
	for flags in [libc::MAP_PRIVATE, libc::MAP_SHARED] {
		if len == 0 {
			break;
		}
		// SAFETY: maps `len` bytes of the open `file` read-only; unmapped
		// below.
		let map =
			unsafe { libc::mmap(ptr::null_mut(), len, libc::PROT_READ, flags, file.as_raw_fd(), 0) };
		if map == libc::MAP_FAILED {
			tracing::debug!(error = %io::Error::last_os_error(), flags, "cannot map the keymap");
			continue;
		}
		// SAFETY: `map` holds `len` readable bytes until the unmap below.
		let text = keymap_text(unsafe { std::slice::from_raw_parts(map.cast::<u8>(), len) });
		// SAFETY: mapped above, unmapped once.
		unsafe { libc::munmap(map, len) };
		return text;
	}
	let mut bytes = Vec::with_capacity(size as usize);
	file.take(u64::from(size)).read_to_end(&mut bytes)?;
	keymap_text(&bytes)
}

/// The text of keymap `bytes`, up to its NUL.
///
/// # Errors
/// [`io::ErrorKind::UnexpectedEof`] when it is empty.
fn keymap_text(bytes: &[u8]) -> io::Result<CString> {
	let end = bytes
		.iter()
		.position(|&byte| byte == 0)
		.unwrap_or(bytes.len());
	if end == 0 {
		return Err(io::ErrorKind::UnexpectedEof.into());
	}
	Ok(CString::new(&bytes[..end]).expect("cut at the first NUL"))
}

/// The xkbcommon library and a fresh context; `None` (logged) without them.
fn context() -> Option<(&'static XkbCommon, NonNull<xkb_context>)> {
	let Some(lib) = xkbcommon_option() else {
		tracing::warn!("cannot load libxkbcommon");
		return None;
	};
	// SAFETY: plain constructor.
	let context =
		NonNull::new(unsafe { (lib.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS) });
	if context.is_none() {
		tracing::warn!("cannot create the xkb context");
	}
	Some((lib, context?))
}

/// The locale's compose table and a fresh sequence state, if both load.
fn compose(context: NonNull<xkb_context>) -> Option<Compose> {
	let Some(lib) = xkbcommon_compose_option() else {
		tracing::debug!("cannot load the xkb compose library, dead keys are unavailable");
		return None;
	};
	let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
		.into_iter()
		.find_map(|var| std::env::var(var).ok().filter(|v| !v.is_empty()))
		.unwrap_or_else(|| String::from("C"));
	let locale = CString::new(locale).ok()?;
	// SAFETY: `context` is live and `locale` NUL-terminated.
	let table = NonNull::new(unsafe {
		(lib.xkb_compose_table_new_from_locale)(
			context.as_ptr(),
			locale.as_ptr(),
			xkb_compose_compile_flags::XKB_COMPOSE_COMPILE_NO_FLAGS,
		)
	})?;
	// SAFETY: `table` is live.
	let state = NonNull::new(unsafe {
		(lib.xkb_compose_state_new)(
			table.as_ptr(),
			xkb_compose_state_flags::XKB_COMPOSE_STATE_NO_FLAGS,
		)
	});
	let Some(state) = state else {
		// SAFETY: created above, released once.
		unsafe { (lib.xkb_compose_table_unref)(table.as_ptr()) };
		return None;
	};
	Some(Compose { lib, table, state, keys: String::new() })
}

/// The UTF-8 text an xkb `*_get_utf8` call writes.
fn utf8(get: impl Fn(*mut c_char, usize) -> i32) -> String {
	let mut buffer = [0u8; 64];
	let written = get(buffer.as_mut_ptr().cast(), buffer.len());
	let len = usize::try_from(written).unwrap_or(0).min(buffer.len() - 1);
	String::from_utf8_lossy(&buffer[..len]).into_owned()
}

/// The named [`Key`] of key symbol `sym`.
const fn named(sym: xkb_keysym_t) -> Option<Key> {
	Some(match sym {
		keysyms::Return | keysyms::KP_Enter | keysyms::ISO_Enter => Key::Enter,
		keysyms::Escape => Key::Escape,
		keysyms::Tab | keysyms::ISO_Left_Tab | keysyms::KP_Tab => Key::Tab,
		keysyms::BackSpace => Key::Backspace,
		keysyms::Delete | keysyms::KP_Delete => Key::Delete,
		keysyms::Left | keysyms::KP_Left => Key::Left,
		keysyms::Right | keysyms::KP_Right => Key::Right,
		keysyms::Up | keysyms::KP_Up => Key::Up,
		keysyms::Down | keysyms::KP_Down => Key::Down,
		keysyms::Home | keysyms::KP_Home => Key::Home,
		keysyms::End | keysyms::KP_End => Key::End,
		keysyms::Prior | keysyms::KP_Prior => Key::PageUp,
		keysyms::Next | keysyms::KP_Next => Key::PageDown,
		keysyms::space | keysyms::KP_Space => Key::Space,
		_ => return None,
	})
}

/// The physical key at evdev key `code`
/// (`linux/input-event-codes.h`), whatever the layout. Ctrl and the Super
/// key swap roles like the modifiers do (Ctrl is the shortcut key).
pub fn virtual_key(code: u32) -> Code {
	keycodes::pc_roles(keycodes::from_evdev(code))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn modifier_and_function_codes_map_like_the_pc_hosts() {
		assert_eq!(virtual_key(29), Code::MetaLeft, "left Ctrl is the shortcut key");
		assert_eq!(virtual_key(125), Code::ControlLeft, "Super plays macOS Control");
		assert_eq!(virtual_key(59), Code::F1);
		assert_eq!(virtual_key(88), Code::F12);
		assert_eq!(virtual_key(183), Code::F13);
		assert_eq!(virtual_key(190), Code::F20);
		assert_eq!(virtual_key(1_000), Code::Unidentified);
	}

	#[test]
	fn main_block_and_keypad_codes_are_physical_positions() {
		assert_eq!(virtual_key(2), Code::Digit1, "KEY_1");
		assert_eq!(virtual_key(30), Code::KeyA, "KEY_A");
		assert_eq!(virtual_key(16), Code::KeyQ, "KEY_Q (AZERTY's A)");
		assert_eq!(virtual_key(86), Code::IntlBackslash, "KEY_102ND");
		assert_eq!(virtual_key(79), Code::Numpad1, "KEY_KP1");
		assert_eq!(virtual_key(96), Code::NumpadEnter);
		assert_eq!(virtual_key(57), Code::Space);
	}

	#[test]
	fn keypad_navigation_names_its_keys() {
		assert_eq!(named(keysyms::KP_Enter), Some(Key::Enter));
		assert_eq!(named(keysyms::ISO_Left_Tab), Some(Key::Tab), "Shift+Tab is still Tab");
		assert_eq!(named(keysyms::KP_Next), Some(Key::PageDown));
		assert_eq!(named(keysyms::a), None);
	}

	#[test]
	fn x11_rule_names_split_at_nuls_and_unset_fields_take_defaults() {
		let names = Names::from_x11(b"evdev\0pc105\0us,de\0\0grp:alt_shift_toggle\0");
		assert_eq!(names.rules.as_deref(), Some(c"evdev"));
		assert_eq!(names.layout.as_deref(), Some(c"us,de"));
		assert_eq!(names.variant, None, "an empty field is the default");
		assert_eq!(names.options.as_deref(), Some(c"grp:alt_shift_toggle"));
		assert_eq!(Names::from_x11(b"evdev\0"), Names {
			rules: Some(c"evdev".into()),
			..Names::default()
		});
		assert_eq!(Names::from_x11(b""), Names::default());
	}

	const KEYMAP: &[u8] = b"xkb_keymap {\n\txkb_keycodes { include \"evdev\" };\n};\n\0";

	#[test]
	fn a_keymap_reads_through_a_pipe_that_cannot_seek_or_map() {
		let (reader, mut writer) = io::pipe().unwrap();
		std::io::Write::write_all(&mut writer, KEYMAP).unwrap();
		drop(writer);
		let text = read_keymap(File::from(OwnedFd::from(reader)), KEYMAP.len() as u32).unwrap();
		assert_eq!(text.as_bytes_with_nul(), KEYMAP);
	}

	#[test]
	fn a_mapped_keymap_reads_from_its_start_wherever_the_shared_offset_stands() {
		// SAFETY: plain constructor with a NUL-terminated name.
		let fd = unsafe { libc::memfd_create(c"keymap".as_ptr(), libc::MFD_CLOEXEC) };
		assert!(fd >= 0);
		// SAFETY: a new descriptor nobody else owns.
		let mut file = File::from(unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) });
		std::io::Write::write_all(&mut file, KEYMAP).unwrap();
		let text = read_keymap(file, KEYMAP.len() as u32).unwrap();
		assert_eq!(text.as_bytes_with_nul(), KEYMAP);
	}

	#[test]
	fn a_size_past_the_end_of_the_file_reads_what_it_holds() {
		// SAFETY: as above.
		let fd = unsafe { libc::memfd_create(c"keymap".as_ptr(), libc::MFD_CLOEXEC) };
		assert!(fd >= 0);
		// SAFETY: as above.
		let mut file = File::from(unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) });
		std::io::Write::write_all(&mut file, KEYMAP).unwrap();
		let text = read_keymap(file, 1 << 20).unwrap();
		assert_eq!(text.as_bytes_with_nul(), KEYMAP);
	}

	#[test]
	fn an_empty_keymap_is_an_error() {
		let (reader, writer) = io::pipe().unwrap();
		drop(writer);
		assert!(read_keymap(File::from(OwnedFd::from(reader)), 64).is_err());
		assert!(keymap_text(b"\0rest").is_err());
	}

	/// A keyboard on the built-in layout, as [`Keyboard::fallback`] makes
	/// one without libxkbcommon.
	fn us_keyboard(state: StateFrom) -> Keyboard {
		Keyboard { map: Map::Us(us::Us::default()), state }
	}

	#[test]
	fn a_keyboard_following_keys_types_shifted_text_and_ignores_server_masks() {
		const KEY_A: u32 = 30;
		const SHIFT: u32 = 42;
		let mut keyboard = us_keyboard(StateFrom::Keys);
		assert_eq!(keyboard.follow(SHIFT, true).map(|held| held.shift), Some(true));
		keyboard.set_modifiers([0, 0, 0], [0, 0, 0]);
		assert_eq!(keyboard.key(KEY_A, keyboard.held()), Key::Char('A'));
		assert_eq!(keyboard.typed(KEY_A), Typed::Text(String::from("A")));
		assert_eq!(keyboard.unshifted(KEY_A), Some('a'));
		assert_eq!(keyboard.follow(SHIFT, false).map(|held| held.shift), Some(false));
		assert_eq!(keyboard.typed(KEY_A), Typed::Text(String::from("a")));
	}

	#[test]
	fn a_keyboard_on_server_masks_takes_them_and_does_not_follow_keys() {
		const KEY_SLASH: u32 = 53;
		let mut keyboard = us_keyboard(StateFrom::Server);
		assert_eq!(keyboard.follow(42, true), None);
		assert_eq!(keyboard.typed(KEY_SLASH), Typed::Text(String::from("/")));
		keyboard.set_modifiers([1, 0, 0], [0, 0, 0]);
		assert!(keyboard.held().shift);
		assert_eq!(keyboard.typed(KEY_SLASH), Typed::Text(String::from("?")));
	}

	#[test]
	fn a_committed_character_maps_back_to_the_key_that_types_it() {
		let keyboard = us_keyboard(StateFrom::Server);
		assert_eq!(keyboard.code_of('x'), Some(45), "KEY_X");
		assert_eq!(keyboard.code_of('X'), Some(45), "Shift+KEY_X");
		assert_eq!(keyboard.code_of('?'), Some(53), "Shift+KEY_SLASH");
		assert_eq!(keyboard.code_of('1'), Some(2), "the main row before the keypad");
		assert_eq!(keyboard.code_of('é'), None, "no key types it");
	}

	#[test]
	fn the_built_in_layout_names_control_keys_and_types_nothing_for_them() {
		let mut keyboard = us_keyboard(StateFrom::Server);
		assert_eq!(keyboard.key(28, Held::default()), Key::Enter);
		assert_eq!(keyboard.characters(28, Key::Enter), "\r");
		assert_eq!(keyboard.typed(28), Typed::Nothing);
		assert_eq!(keyboard.characters(59, keyboard.key(59, Held::default())), "\u{F704}", "F1");
	}
}
