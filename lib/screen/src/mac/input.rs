//! Input injection: Quartz events posted at the HID level, as if from the
//! Mac's own pointer and keyboard.
//!
//! Each request builds its events first ([`Injector`]'s `*_events`
//! methods), then posts them once Accessibility allows it. The injector
//! keeps what the desktop must agree on between events: where the pointer
//! is, which buttons and keys are held (motion drags, a held key repeats,
//! modifier flags ride on every event) and the last press (double and
//! triple clicks).

use std::{
	collections::HashSet,
	sync::atomic::{AtomicBool, Ordering},
	time::{Duration, Instant},
};

use objc2_app_kit::NSEvent;
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
	CGDirectDisplayID, CGDisplayBounds, CGEvent, CGEventField, CGEventFlags, CGEventSource,
	CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton, CGScrollEventUnit,
};
use aiden_platform::Permission;

use super::Geometry;
use crate::{Button, Buttons, Failure, FailureKind, keys::Code};

/// How often a refused (or granted) Accessibility answer is asked again.
const RECHECK: Duration = Duration::from_secs(2);

/// How far (points) the pointer may move between presses that still count
/// as one double or triple click.
const CLICK_SLOP: f64 = 4.0;

/// Most UTF-16 units one Quartz keyboard event carries.
const TEXT_CHUNK: usize = 20;

/// Builds and posts the events of one shared display.
pub struct Injector {
	/// The shared display.
	display:  CGDirectDisplayID,
	/// Its pixels per point.
	scale:    f64,
	/// The events' source (the HID system state), made on first use.
	source:   Option<CFRetained<CGEventSource>>,
	/// Where the pointer is, in global points; `None` before the first
	/// motion (events go where the Mac's pointer is).
	position: Option<CGPoint>,
	/// Buttons this injector holds.
	buttons:  Buttons,
	/// Modifier keys this injector holds (bit `n`: HID usage `0xe0 + n`).
	mods:     u8,
	/// Other keys this injector holds (macOS key codes).
	keys:     HashSet<u16>,
	/// The last press, for click counting.
	click:    Option<Click>,
	/// Scroll amounts below one unit, carried to the next wheel event
	/// (horizontal, vertical).
	rest:     aiden_math::DVec2,
	/// Whether Accessibility allowed injection when last asked, and when.
	trusted:  Option<(bool, Instant)>,
}

// SAFETY: `CGEventSource` is a CoreFoundation object with thread-safe
// reference counting; the injector uses it from one thread at a time (the
// session's), which Quartz allows.
#[expect(clippy::non_send_fields_in_send_ty, reason = "see the safety comment")]
unsafe impl Send for Injector {}

/// A press, for counting clicks.
#[derive(Clone, Copy, Debug)]
struct Click {
	/// Which button.
	button: Button,
	/// Where, in global points.
	at:     CGPoint,
	/// When.
	time:   Instant,
	/// Its click count (1, 2 for a double click, …).
	count:  i64,
}

impl Injector {
	/// An injector for `display` at `geometry`.
	pub fn new(display: CGDirectDisplayID, geometry: Geometry) -> Self {
		Self {
			display,
			scale: geometry.scale,
			source: None,
			position: None,
			buttons: Buttons::default(),
			mods: 0,
			keys: HashSet::new(),
			click: None,
			rest: aiden_math::DVec2::ZERO,
			trusted: None,
		}
	}

	/// Moves the pointer to display px (`x`, `y`), dragging held buttons.
	///
	/// # Errors
	///
	/// [`FailureKind::InputPermission`] without Accessibility consent.
	pub fn motion(&mut self, x: f32, y: f32) -> Result<(), Failure> {
		self.ready()?;
		post(&self.motion_events(x, y));
		Ok(())
	}

	/// Presses or releases `button` where the pointer is.
	///
	/// # Errors
	///
	/// As [`Injector::motion`].
	pub fn button(&mut self, button: Button, down: bool) -> Result<(), Failure> {
		self.ready()?;
		let events = self.button_events(button, down, Instant::now(), NSEvent::doubleClickInterval());
		post(&events);
		Ok(())
	}

	/// Scrolls where the pointer is: positive `dy` down, positive `dx`
	/// right; `lines` or display px.
	///
	/// # Errors
	///
	/// As [`Injector::motion`].
	pub fn wheel(&mut self, dx: f32, dy: f32, lines: bool) -> Result<(), Failure> {
		self.ready()?;
		post(&self.wheel_events(dx, dy, lines));
		Ok(())
	}

	/// Presses (again: repeats) or releases physical key `code`; keys
	/// without a Mac key code do nothing.
	///
	/// # Errors
	///
	/// As [`Injector::motion`].
	pub fn key(&mut self, code: Code, down: bool) -> Result<(), Failure> {
		self.ready()?;
		post(&self.key_events(code, down));
		Ok(())
	}

	/// Types `text` as is.
	///
	/// # Errors
	///
	/// As [`Injector::motion`].
	pub fn text(&mut self, text: &str) -> Result<(), Failure> {
		self.ready()?;
		post(&self.text_events(text));
		Ok(())
	}

	/// Whether Accessibility lets this process inject input: asked once per
	/// [`RECHECK`] (the person may allow or revoke it meanwhile), prompting
	/// the first time a process asks.
	fn ready(&mut self) -> Result<(), Failure> {
		let now = Instant::now();
		let trusted = match self.trusted {
			Some((trusted, at)) if now.duration_since(at) < RECHECK => trusted,
			_ => {
				let trusted = accessibility_trusted();
				self.trusted = Some((trusted, now));
				trusted
			},
		};
		trusted.ok_or_else(|| {
			Failure::new(
				FailureKind::InputPermission,
				aiden_i18n::tr!("mac.accessibility_permission"),
			)
		})
	}

	/// The events' source, made on first use.
	fn source(&mut self) -> Option<CFRetained<CGEventSource>> {
		if self.source.is_none() {
			self.source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
		}
		self.source.clone()
	}

	/// Global points of display px (`x`, `y`): the display's origin in the
	/// global space plus the px in points.
	fn point(&self, x: f32, y: f32) -> CGPoint {
		let bounds = CGDisplayBounds(self.display);
		CGPoint::new(
			bounds.origin.x + f64::from(x) / self.scale,
			bounds.origin.y + f64::from(y) / self.scale,
		)
	}

	/// Where the pointer is: where the last motion put it, else where the
	/// Mac's pointer is.
	fn position(&self) -> CGPoint {
		self.position.unwrap_or_else(|| {
			let event = CGEvent::new(None);
			CGEvent::location(event.as_deref())
		})
	}

	/// The modifier flags of the held modifier keys.
	const fn flags(&self) -> CGEventFlags {
		let mut flags = 0;
		// Each modifier bit pair: left (bit n) and right (bit n + 4).
		let held = self.mods | (self.mods >> 4);
		if held & 1 != 0 {
			flags |= CGEventFlags::MaskControl.0;
		}
		if held & 2 != 0 {
			flags |= CGEventFlags::MaskShift.0;
		}
		if held & 4 != 0 {
			flags |= CGEventFlags::MaskAlternate.0;
		}
		if held & 8 != 0 {
			flags |= CGEventFlags::MaskCommand.0;
		}
		CGEventFlags(flags)
	}

	/// The event moving the pointer to display px (`x`, `y`).
	fn motion_events(&mut self, x: f32, y: f32) -> Vec<CFRetained<CGEvent>> {
		let at = self.point(x, y);
		self.position = Some(at);
		let (kind, button) = if self.buttons.has(Button::Left) {
			(CGEventType::LeftMouseDragged, Button::Left)
		} else if self.buttons.has(Button::Right) {
			(CGEventType::RightMouseDragged, Button::Right)
		} else if let Some(&other) = Button::ALL.iter().find(|&&button| self.buttons.has(button)) {
			(CGEventType::OtherMouseDragged, other)
		} else {
			(CGEventType::MouseMoved, Button::Left)
		};
		let source = self.source();
		let Some(event) = CGEvent::new_mouse_event(source.as_deref(), kind, at, mouse_button(button))
		else {
			return Vec::new();
		};
		if kind == CGEventType::OtherMouseDragged {
			CGEvent::set_integer_value_field(
				Some(&event),
				CGEventField::MouseEventButtonNumber,
				number(button),
			);
		}
		CGEvent::set_flags(Some(&event), self.flags());
		vec![event]
	}

	/// The event pressing or releasing `button` at `now`; presses within
	/// `interval` seconds of the last one of the same button, near it, count
	/// as double and triple clicks.
	fn button_events(
		&mut self,
		button: Button,
		down: bool,
		now: Instant,
		interval: f64,
	) -> Vec<CFRetained<CGEvent>> {
		let at = self.position();
		let count = if down {
			let count = match self.click {
				Some(last)
					if last.button == button
						&& now.duration_since(last.time).as_secs_f64() <= interval
						&& (last.at.x - at.x).hypot(last.at.y - at.y) <= CLICK_SLOP =>
				{
					last.count + 1
				},
				_ => 1,
			};
			self.click = Some(Click { button, at, time: now, count });
			self.buttons.0 |= button.bit().0;
			count
		} else {
			self.buttons.0 &= !button.bit().0;
			self
				.click
				.filter(|last| last.button == button)
				.map_or(1, |last| last.count)
		};
		let kind = match (button, down) {
			(Button::Left, true) => CGEventType::LeftMouseDown,
			(Button::Left, false) => CGEventType::LeftMouseUp,
			(Button::Right, true) => CGEventType::RightMouseDown,
			(Button::Right, false) => CGEventType::RightMouseUp,
			(_, true) => CGEventType::OtherMouseDown,
			(_, false) => CGEventType::OtherMouseUp,
		};
		let source = self.source();
		let Some(event) = CGEvent::new_mouse_event(source.as_deref(), kind, at, mouse_button(button))
		else {
			return Vec::new();
		};
		CGEvent::set_integer_value_field(
			Some(&event),
			CGEventField::MouseEventButtonNumber,
			number(button),
		);
		CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, count);
		CGEvent::set_flags(Some(&event), self.flags());
		vec![event]
	}

	/// The scroll event of (`dx`, `dy`): lines, or display px as points.
	/// Quartz scrolls up for a positive vertical amount and left for a
	/// positive horizontal one: both flip. Fractions carry to the next call.
	fn wheel_events(&mut self, dx: f32, dy: f32, lines: bool) -> Vec<CFRetained<CGEvent>> {
		let per = if lines { 1.0 } else { self.scale };
		let wanted = self.rest - aiden_math::DVec2::new(f64::from(dx), f64::from(dy)) / per;
		let whole = wanted.map(f64::trunc);
		self.rest = wanted - whole;
		#[expect(clippy::cast_possible_truncation, reason = "clamped to i32's range")]
		let (horizontal, vertical) = (
			whole.x.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
			whole.y.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32,
		);
		if vertical == 0 && horizontal == 0 {
			return Vec::new();
		}
		let units = if lines {
			CGScrollEventUnit::Line
		} else {
			CGScrollEventUnit::Pixel
		};
		let source = self.source();
		let Some(event) =
			CGEvent::new_scroll_wheel_event2(source.as_deref(), units, 2, vertical, horizontal, 0)
		else {
			return Vec::new();
		};
		CGEvent::set_location(Some(&event), self.position());
		CGEvent::set_flags(Some(&event), self.flags());
		vec![event]
	}

	/// The event pressing (repeating while held) or releasing `code`.
	fn key_events(&mut self, code: Code, down: bool) -> Vec<CFRetained<CGEvent>> {
		let Some(key) = code.mac() else {
			return Vec::new();
		};
		let repeat = if let Some(bit) = modifier_bit(code) {
			if down {
				self.mods |= bit;
			} else {
				self.mods &= !bit;
			}
			false
		} else if down {
			!self.keys.insert(key)
		} else {
			self.keys.remove(&key);
			false
		};
		let source = self.source();
		let Some(event) = CGEvent::new_keyboard_event(source.as_deref(), key, down) else {
			return Vec::new();
		};
		if repeat {
			CGEvent::set_integer_value_field(Some(&event), CGEventField::KeyboardEventAutorepeat, 1);
		}
		CGEvent::set_flags(Some(&event), CGEventFlags(self.flags().0 | key_flags(key).0));
		vec![event]
	}

	/// Key down and up pairs typing `text`, at most [`TEXT_CHUNK`] UTF-16
	/// units each, never splitting a surrogate pair.
	fn text_events(&mut self, text: &str) -> Vec<CFRetained<CGEvent>> {
		let source = self.source();
		let flags = self.flags();
		let mut events = Vec::new();
		let mut chunk: Vec<u16> = Vec::with_capacity(TEXT_CHUNK);
		let mut units = [0; char::MAX_LEN_UTF16];
		let mut chars = text.chars().peekable();
		while let Some(char) = chars.next() {
			chunk.extend_from_slice(char.encode_utf16(&mut units));
			let full = chars
				.peek()
				.is_none_or(|next| chunk.len() + next.len_utf16() > TEXT_CHUNK);
			if !full {
				continue;
			}
			for down in [true, false] {
				let Some(event) = CGEvent::new_keyboard_event(source.as_deref(), 0, down) else {
					continue;
				};
				// SAFETY: `chunk` holds `chunk.len()` UTF-16 units; Quartz
				// copies them.
				unsafe {
					CGEvent::keyboard_set_unicode_string(Some(&event), chunk.len() as _, chunk.as_ptr());
				};
				CGEvent::set_flags(Some(&event), flags);
				events.push(event);
			}
			chunk.clear();
		}
		events
	}
}

/// Posts `events` at the HID level, in order.
fn post(events: &[CFRetained<CGEvent>]) {
	for event in events {
		CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
	}
}

/// Quartz's button of `button` (the other-mouse buttons share one).
const fn mouse_button(button: Button) -> CGMouseButton {
	match button {
		Button::Left => CGMouseButton::Left,
		Button::Right => CGMouseButton::Right,
		Button::Middle | Button::Back | Button::Forward => CGMouseButton::Center,
	}
}

/// Quartz's button number of `button`: middle, back and forward are
/// other-mouse buttons 2, 3 and 4.
const fn number(button: Button) -> i64 {
	match button {
		Button::Left => 0,
		Button::Right => 1,
		Button::Middle => 2,
		Button::Back => 3,
		Button::Forward => 4,
	}
}

/// The [`Injector::mods`] bit of a modifier key; `None` for other keys.
fn modifier_bit(code: Code) -> Option<u8> {
	(Code::LEFT_CONTROL.0..=Code::RIGHT_META.0)
		.contains(&code.0)
		.then(|| 1 << (code.0 - Code::LEFT_CONTROL.0))
}

/// The flags a Mac keyboard sets on its own for key code `key`: arrows and
/// the keypad are numeric-pad keys; arrows, function keys and the
/// navigation block are function (fn) keys.
const fn key_flags(key: u16) -> CGEventFlags {
	let pad = CGEventFlags::MaskNumericPad.0;
	let function = CGEventFlags::MaskSecondaryFn.0;
	CGEventFlags(match key {
		// Arrows (left, right, down, up).
		0x7b..=0x7e => pad | function,
		// Keypad: decimal, multiply, plus, clear, divide, enter, minus,
		// equals, 0–7, 8, 9.
		0x41 | 0x43 | 0x45 | 0x47 | 0x4b | 0x4c | 0x4e | 0x51..=0x59 | 0x5b | 0x5c => pad,
		// F1–F20, help, home, page up, forward delete, end, page down.
		0x7a
		| 0x78
		| 0x63
		| 0x76
		| 0x60
		| 0x61
		| 0x62
		| 0x64
		| 0x65
		| 0x6d
		| 0x67
		| 0x6f
		| 0x69
		| 0x6b
		| 0x71
		| 0x6a
		| 0x40
		| 0x4f
		| 0x50
		| 0x5a
		| 0x72..=0x77
		| 0x79 => function,
		_ => 0,
	})
}

/// Set once this process asked for Accessibility consent.
static INPUT_ASKED: AtomicBool = AtomicBool::new(false);

/// Whether Accessibility lets this process post events; the first call of
/// a process prompts when it does not.
fn accessibility_trusted() -> bool {
	if !INPUT_ASKED.swap(true, Ordering::Relaxed) {
		aiden_platform::request_permission(Permission::Accessibility);
	}
	aiden_platform::permission(Permission::Accessibility) == Some(true)
}
