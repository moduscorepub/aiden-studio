//! Input into the desktop (`SendInput`) and its clipboard, for one shared
//! output.

use std::{thread, time::Duration};

use windows::Win32::{
	Foundation::{ERROR_ACCESS_DENIED, GetLastError, GlobalFree, HANDLE, HGLOBAL},
	System::{
		DataExchange::{
			CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
			OpenClipboard, SetClipboardData,
		},
		Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
		Ole::CF_UNICODETEXT,
	},
	UI::{
		Input::KeyboardAndMouse::{
			INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
			KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
			MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
			MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
			MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
			MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
		},
		WindowsAndMessaging::{
			GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
			SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
		},
	},
};

use super::{
	capture::Subscription,
	output::DpiAware,
	pure::{self, Area, Wheel},
};
use crate::{Button, Failure, FailureKind, keys::Code, source::Source};

/// How often opening the clipboard is tried (another app may hold it).
const CLIPBOARD_TRIES: u32 = 10;
/// The pause between tries.
const CLIPBOARD_PAUSE: Duration = Duration::from_millis(10);

/// A shared output: input goes into the desktop over it; capture runs while
/// it lives.
pub struct Host {
	/// The output's capture, which knows where on the desktop it is.
	capture:   Subscription,
	/// Scrolls too small to send yet.
	wheel:     Wheel,
	/// The clipboard's sequence number when last read or written.
	clipboard: Option<u32>,
}

impl Host {
	/// Input for the output `capture` shares.
	pub fn new(capture: Subscription) -> Self {
		Self { capture, wheel: Wheel::default(), clipboard: None }
	}
}

impl Source for Host {
	fn motion(&mut self, x: f32, y: f32) -> Result<(), Failure> {
		let _dpi = DpiAware::enter();
		// SAFETY: plain metric queries.
		let screen = unsafe {
			Area {
				left:   GetSystemMetrics(SM_XVIRTUALSCREEN),
				top:    GetSystemMetrics(SM_YVIRTUALSCREEN),
				width:  GetSystemMetrics(SM_CXVIRTUALSCREEN),
				height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
			}
		};
		let (dx, dy) = pure::absolute(x, y, self.capture.area(), screen);
		send(&[mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)])
	}

	fn button(&mut self, button: Button, down: bool) -> Result<(), Failure> {
		let (flags, data) = match (button, down) {
			(Button::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
			(Button::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
			(Button::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
			(Button::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
			(Button::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
			(Button::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
			(Button::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
			(Button::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1),
			(Button::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
			(Button::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2),
		};
		send(&[mouse(0, 0, u32::from(data), flags)])
	}

	fn wheel(&mut self, dx: f32, dy: f32, lines: bool) -> Result<(), Failure> {
		let (horizontal, vertical) = self.wheel.add(dx, dy, lines);
		let mut inputs = Vec::with_capacity(2);
		// `mouseData` carries the signed delta as its two's complement.
		if vertical != 0 {
			inputs.push(mouse(0, 0, vertical as u32, MOUSEEVENTF_WHEEL));
		}
		if horizontal != 0 {
			inputs.push(mouse(0, 0, horizontal as u32, MOUSEEVENTF_HWHEEL));
		}
		if inputs.is_empty() {
			Ok(())
		} else {
			send(&inputs)
		}
	}

	fn key(&mut self, code: Code, down: bool) -> Result<(), Failure> {
		let Some((scan, extended)) = code.windows() else {
			return Ok(());
		};
		let mut flags = KEYEVENTF_SCANCODE;
		if extended {
			flags |= KEYEVENTF_EXTENDEDKEY;
		}
		if !down {
			flags |= KEYEVENTF_KEYUP;
		}
		send(&[key(scan, flags)])
	}

	fn text(&mut self, text: &str) -> Result<(), Failure> {
		let inputs: Vec<INPUT> = text
			.encode_utf16()
			.flat_map(|unit| {
				[key(unit, KEYEVENTF_UNICODE), key(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]
			})
			.collect();
		if inputs.is_empty() {
			Ok(())
		} else {
			send(&inputs)
		}
	}

	fn clipboard(&mut self) -> Option<String> {
		// SAFETY: plain call.
		let sequence = unsafe { GetClipboardSequenceNumber() };
		if self.clipboard == Some(sequence) {
			return None;
		}
		// Busy: try again at the next poll.
		let _open = Opened::open()?;
		self.clipboard = Some(sequence);
		// SAFETY: the clipboard is open; the handle stays the clipboard's (never
		// freed here) and is read only while locked.
		unsafe {
			let handle = GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?;
			let memory = HGLOBAL(handle.0);
			let data = GlobalLock(memory).cast::<u16>();
			if data.is_null() {
				return None;
			}
			let units = std::slice::from_raw_parts(data, GlobalSize(memory) / 2);
			let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
			let text = String::from_utf16_lossy(&units[..end]);
			let _ = GlobalUnlock(memory);
			Some(text)
		}
	}

	fn set_clipboard(&mut self, text: &str) -> Result<(), Failure> {
		let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
		let bytes = units.len() * 2;
		// SAFETY: a fresh movable allocation of `bytes`, written while locked;
		// once SetClipboardData succeeds the clipboard owns it, else it is freed
		// here.
		unsafe {
			let memory = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| clipboard_failure(&e))?;
			let data = GlobalLock(memory).cast::<u16>();
			if data.is_null() {
				let _ = GlobalFree(Some(memory));
				return Err(Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!("windows.clipboard_write"),
				));
			}
			std::ptr::copy_nonoverlapping(units.as_ptr(), data, units.len());
			let _ = GlobalUnlock(memory);
			let Some(open) = Opened::open() else {
				let _ = GlobalFree(Some(memory));
				return Err(Failure::new(
					FailureKind::Other,
					aiden_i18n::tr!("windows.clipboard_held"),
				));
			};
			let set = EmptyClipboard()
				.and_then(|()| SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))));
			drop(open);
			if let Err(e) = set {
				let _ = GlobalFree(Some(memory));
				return Err(clipboard_failure(&e));
			}
			// What we wrote is no news to the viewer.
			self.clipboard = Some(GetClipboardSequenceNumber());
		}
		Ok(())
	}
}

/// The clipboard, open for this thread (no window: the daemon has none)
/// until dropped.
struct Opened;

impl Opened {
	/// Opens the clipboard, trying again briefly while another app holds it.
	fn open() -> Option<Self> {
		for attempt in 0..CLIPBOARD_TRIES {
			if attempt > 0 {
				thread::sleep(CLIPBOARD_PAUSE);
			}
			// SAFETY: plain call; `Drop` closes what it opened.
			if unsafe { OpenClipboard(None) }.is_ok() {
				return Some(Self);
			}
		}
		None
	}
}

impl Drop for Opened {
	fn drop(&mut self) {
		// SAFETY: this thread opened the clipboard.
		let _ = unsafe { CloseClipboard() };
	}
}

/// The clipboard refused text.
fn clipboard_failure(error: &windows::core::Error) -> Failure {
	Failure::new(
		FailureKind::Other,
		aiden_i18n::tr!(
			"windows.clipboard_write_error",
			error = aiden_i18n::Arg::display(&error)
		),
	)
}

/// A mouse input.
const fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
	INPUT {
		r#type:    INPUT_MOUSE,
		Anonymous: INPUT_0 {
			mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: 0 },
		},
	}
}

/// A keyboard input by scan code or UTF-16 unit (`scan`), no virtual key.
const fn key(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
	INPUT {
		r#type:    INPUT_KEYBOARD,
		Anonymous: INPUT_0 {
			ki: KEYBDINPUT {
				wVk:         VIRTUAL_KEY(0),
				wScan:       scan,
				dwFlags:     flags,
				time:        0,
				dwExtraInfo: 0,
			},
		},
	}
}

/// Injects `inputs`.
///
/// # Errors
///
/// [`FailureKind::InputPermission`] when Windows takes none of them or
/// denies access: User Interface Privilege Isolation keeps input from
/// windows running at a higher integrity level (an app run as
/// administrator, a UAC prompt, the lock screen) while they have focus.
fn send(inputs: &[INPUT]) -> Result<(), Failure> {
	let _dpi = DpiAware::enter();
	// SAFETY: a slice of complete INPUTs and their size, as the call requires.
	let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
	if sent as usize == inputs.len() {
		return Ok(());
	}
	// SAFETY: plain call, right after the failing one.
	let error = unsafe { GetLastError() };
	if sent == 0 || error == ERROR_ACCESS_DENIED {
		return Err(Failure::new(
			FailureKind::InputPermission,
			aiden_i18n::tr!("windows.input_blocked"),
		));
	}
	Err(Failure::new(
		FailureKind::Other,
		aiden_i18n::tr!("windows.input_partial", sent = sent, total = inputs.len(), code = error.0),
	))
}
