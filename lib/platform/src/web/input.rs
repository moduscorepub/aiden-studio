//! DOM → Aiden input translation: positions, pointers, physical
//! modifiers, logical keys and their `NSEvent.characters` equivalents. Key
//! bindings and the modifier conventions live in
//! [`conventions`](crate::conventions).

use aiden_input::Held;
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::{Element, KeyboardEvent, MouseEvent, PointerEvent};

use crate::{Code, DVec2, Key, Keymap, Pointer, PointerType, Vec2, conventions, keycodes};

#[wasm_bindgen]
extern "C" {
	/// A `MouseEvent` read through its fractional CSS-px offsets (web-sys
	/// binds the legacy integer ones).
	#[wasm_bindgen(extends = MouseEvent)]
	pub type PreciseMouseEvent;

	/// `offsetX`: CSS px from the target's left padding edge.
	#[wasm_bindgen(method, getter, js_name = offsetX)]
	fn offset_x(this: &PreciseMouseEvent) -> f64;

	/// `offsetY`: CSS px from the target's top padding edge.
	#[wasm_bindgen(method, getter, js_name = offsetY)]
	fn offset_y(this: &PreciseMouseEvent) -> f64;

	/// Safari's trackpad pinch and rotation event (`gesturestart`,
	/// `gesturechange`, `gestureend`; web-sys binds it only behind
	/// `web_sys_unstable_apis`).
	#[wasm_bindgen(extends = web_sys::Event)]
	pub type GestureEvent;

	/// `scale`: the pinch's cumulative scale factor since `gesturestart`.
	#[wasm_bindgen(method, getter)]
	pub fn scale(this: &GestureEvent) -> f64;

	/// `rotation`: the cumulative rotation since `gesturestart`, in degrees,
	/// positive clockwise.
	#[wasm_bindgen(method, getter)]
	pub fn rotation(this: &GestureEvent) -> f64;

	/// `clientX`: the gesture's center in CSS px from the viewport's left.
	#[wasm_bindgen(method, getter, js_name = clientX)]
	fn client_x(this: &GestureEvent) -> f64;

	/// `clientY`: the gesture's center in CSS px from the viewport's top.
	#[wasm_bindgen(method, getter, js_name = clientY)]
	fn client_y(this: &GestureEvent) -> f64;
}

/// Position of a mouse, pointer or wheel event targeting the canvas, in view
/// points (CSS px).
pub fn position(event: &MouseEvent) -> DVec2 {
	let event: &PreciseMouseEvent = wasm_bindgen::JsCast::unchecked_ref(event);
	DVec2 { x: event.offset_x(), y: event.offset_y() }
}

/// Center of a Safari gesture event over `canvas`, in view points (CSS px).
pub fn gesture_position(event: &GestureEvent, canvas: &Element) -> DVec2 {
	let rect = canvas.get_bounding_client_rect();
	DVec2 { x: event.client_x() - rect.left(), y: event.client_y() - rect.top() }
}

/// The pointer of a pointer event: [`Pointer::MOUSE`] for a mouse (whatever
/// id the browser gave it), else the pen or touch with its DOM id, pressure,
/// pen tilt, primary flag and whether a pen's eraser end is used (`button`
/// 5 on its press and release, `buttons & 32` while it touches).
pub fn pointer(event: &PointerEvent) -> Pointer {
	let kind = match event.pointer_type().as_str() {
		"pen" => PointerType::Pen,
		"touch" => PointerType::Touch,
		_ => return Pointer::MOUSE,
	};
	let pen = kind == PointerType::Pen;
	let tilt = if pen {
		Vec2::new(event.tilt_x() as f32, event.tilt_y() as f32)
	} else {
		Vec2::ZERO
	};
	Pointer {
		kind,
		id: event.pointer_id().cast_unsigned(),
		pressure: event.pressure(),
		tilt,
		primary: event.is_primary(),
		eraser: pen && is_eraser(event.button(), event.buttons()),
		activating: false,
	}
}

/// Whether DOM `button` / `buttons` name a pen's eraser (button 5, buttons
/// bit 32).
const fn is_eraser(button: i16, buttons: u16) -> bool {
	button == 5 || buttons & 32 != 0
}

/// The keyboard conventions of the platform the browser runs on.
///
/// Apple's on macOS and iOS, else the PC's. Apps read it where the
/// convention the modifiers were reported in matters (a screen block
/// translating shortcuts for another computer).
pub fn browser_keymap() -> Keymap {
	web_sys::window().map_or(Keymap::Pc, |window| detect_keymap(&window.navigator()))
}

/// The keyboard conventions of the platform the browser runs on.
pub fn detect_keymap(navigator: &web_sys::Navigator) -> Keymap {
	let platform = navigator.platform().unwrap_or_default();
	if ["Mac", "iPhone", "iPad", "iPod"]
		.iter()
		.any(|name| platform.contains(name))
	{
		Keymap::Apple
	} else {
		Keymap::Pc
	}
}

/// Modifiers of a keyboard event.
pub fn held_of_key(event: &KeyboardEvent) -> Held {
	Held {
		shift: event.shift_key(),
		ctrl:  event.ctrl_key(),
		alt:   event.alt_key(),
		meta:  event.meta_key(),
	}
}

/// Modifiers of a mouse, pointer or wheel event.
pub fn held_of_mouse(event: &MouseEvent) -> Held {
	Held {
		shift: event.shift_key(),
		ctrl:  event.ctrl_key(),
		alt:   event.alt_key(),
		meta:  event.meta_key(),
	}
}

/// The physical key at DOM `code`, whatever the layout. On [`Keymap::Pc`]
/// Ctrl and the Windows key swap roles like the modifiers do.
fn virtual_key(code: &str, keymap: Keymap) -> Code {
	let at = keycodes::from_dom(code);
	match keymap {
		Keymap::Apple => at,
		Keymap::Pc => keycodes::pc_roles(at),
	}
}

/// A keyboard event's physical key.
pub fn code(event: &KeyboardEvent, keymap: Keymap) -> Code {
	virtual_key(&event.code(), keymap)
}

/// What a keyboard event's key types with no modifier held. The DOM has no
/// synchronous layout query, so it is the typed character only when nothing
/// could have changed it: no Shift, Caps Lock, Alt or `AltGr`, no dead key.
pub fn unshifted(event: &KeyboardEvent) -> Option<char> {
	let altered = event.shift_key()
		|| event.alt_key()
		|| event.get_modifier_state("AltGraph")
		|| event.get_modifier_state("CapsLock");
	if altered {
		return None;
	}
	printable(&event.key())
}

/// The single printable character of a DOM `key` value.
fn printable(key: &str) -> Option<char> {
	let mut chars = key.chars();
	let ch = chars.next()?;
	(chars.next().is_none() && !ch.is_control()).then_some(ch)
}

/// The unmodified lowercase character of a letter or digit key by physical
/// `code` (`KeyA`, `Digit1`).
fn code_char(code: &str) -> Option<char> {
	code
		.strip_prefix("Key")
		.or_else(|| code.strip_prefix("Digit"))
		.and_then(printable)
		.map(|ch| ch.to_ascii_lowercase())
}

/// Logical key of a keyboard event, like the macOS host's: named keys, then
/// printable keys as `charactersIgnoringModifiers` reports them (Shift
/// applies, Option and dead-key composition do not), then the key of the
/// physical [`Code`].
pub fn key(event: &KeyboardEvent, keymap: Keymap) -> Key {
	let name = event.key();
	match name.as_str() {
		"Enter" => Key::Enter,
		"Escape" => Key::Escape,
		"Tab" => Key::Tab,
		"Backspace" => Key::Backspace,
		"Delete" => Key::Delete,
		"ArrowLeft" => Key::Left,
		"ArrowRight" => Key::Right,
		"ArrowUp" => Key::Up,
		"ArrowDown" => Key::Down,
		"Home" => Key::Home,
		"End" => Key::End,
		"PageUp" => Key::PageUp,
		"PageDown" => Key::PageDown,
		" " => Key::Space,
		_ => {
			let code = event.code();
			let shift = event.shift_key();
			let composed = event.alt_key() || name == "Dead";
			let ch = if composed {
				code_char(&code).or_else(|| printable(&name).filter(|_| name != "Dead"))
			} else {
				printable(&name)
			};
			// Shift applies like AppKit's (Chrome reports ⌘⇧Z as "z").
			let ch = ch.map(|ch| {
				if shift && ch.is_lowercase() {
					ch.to_uppercase().next().unwrap_or(ch)
				} else {
					ch
				}
			});
			ch.map_or_else(|| Key::from(virtual_key(&code, keymap)), Key::Char)
		},
	}
}

/// `NSEvent.characters` of a keyboard event whose logical key is `key`:
/// the typed character, the control character of Return/Tab/Delete/Escape,
/// or the `NSFunctionKey` private-use character of navigation and function
/// keys; empty for modifiers and dead keys.
pub fn characters(event: &KeyboardEvent, key: Key) -> String {
	let name = event.key();
	printable(&name)
		.or_else(|| conventions::named_characters(key))
		.or_else(|| {
			name
				.strip_prefix('F')
				.and_then(|n| n.parse().ok())
				.and_then(conventions::function_key_characters)
		})
		.map_or_default(String::from)
}
