//! The global input monitor (`Host::set_input_monitor`): low-level keyboard
//! and mouse hooks (`WH_KEYBOARD_LL`, `WH_MOUSE_LL`) see every key down and
//! wheel turn on the desktop, delivered as [`Event::GlobalInput`] to every
//! window that turned the monitor on. A key's identity never leaves the
//! hook.
//!
//! The hooks live on a thread of their own that only waits for messages:
//! the system calls a low-level hook on the thread that installed it for
//! every key and mouse event (pointer moves included) and holds the input
//! until it returns, so hooks on the windows' thread would stall the
//! pointer system-wide while a frame or a callback runs (and the system
//! silently removes a hook that times out). A hook posts
//! [`WM_GLOBAL_INPUT`] to every window that wants global input when the
//! event arrives, and returns; a window delivers it if it still wants it
//! at its turn ([`deliver`]), so a window turning the monitor off (or
//! closing) while handling one neither makes another miss it nor gets
//! later ones. The thread starts with the first window turning the monitor
//! on and ends, unhooking, when the last turns it off or closes.
//!
//! No permission is needed. The hooks see no input meant for elevated
//! windows (unless the app runs elevated too) and none on the secure
//! desktop (sign-in, UAC prompts).

use std::{cell::RefCell, mem, ptr, thread::JoinHandle};

use flume::Sender;
use parking_lot::Mutex;
use aiden_thread::{Builder, Qos};
use windows_sys::Win32::{
	Foundation::{HWND, LPARAM, LRESULT, WPARAM},
	System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
	UI::WindowsAndMessaging::{
		CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
		PeekMessageW, PostMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
		WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
	},
};

use super::{
	accessory::Hooked,
	input,
	window::{Shared, WM_GLOBAL_INPUT},
};
use crate::Event;

/// The windows that turned the monitor on (window handles, which are
/// process-global), in that order; the hooks post to them.
static OWNERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// The running hook thread.
struct Hooks {
	/// Its id, for `PostThreadMessageW`.
	thread: u32,
	/// Joined once it quits.
	join:   JoinHandle<()>,
}

thread_local! {
	/// The hook thread while any window wants global input; windows' thread
	/// only.
	static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

/// Turns the monitor on or off for window `hwnd`.
pub fn set(hwnd: HWND, on: bool) {
	let wanted = {
		let mut owners = OWNERS.lock();
		let at = owners.iter().position(|&owner| owner == hwnd as isize);
		match (on, at) {
			(true, None) => owners.push(hwnd as isize),
			(false, Some(at)) => {
				owners.remove(at);
			},
			_ => return,
		}
		!owners.is_empty()
	};
	HOOKS.with_borrow_mut(|hooks| {
		if wanted && hooks.is_none() {
			*hooks = Hooks::start();
		} else if !wanted && let Some(running) = hooks.take() {
			running.stop();
		}
	});
}

/// Turns the monitor off for window `hwnd` (it is closing).
pub fn window_closed(hwnd: HWND) {
	set(hwnd, false);
}

/// [`WM_GLOBAL_INPUT`] reached `shared`'s window: [`Event::GlobalInput`]
/// if it still wants global input. Wheel notches scroll as the window's
/// own wheel events do.
pub fn deliver(shared: &Shared, wparam: WPARAM, lparam: LPARAM) {
	let wanted = OWNERS.lock().contains(&(shared.hwnd() as isize));
	let Some(hooked) = Hooked::unpack(wparam, lparam).filter(|_| wanted) else {
		return;
	};
	let size = shared.size.get();
	let input = hooked
		.input(|horizontal| input::wheel_step(horizontal, if horizontal { size.w } else { size.h }));
	shared.dispatch(Event::GlobalInput(input));
}

impl Hooks {
	/// Starts the hook thread and waits for its hooks; `None` when the
	/// system refuses them.
	fn start() -> Option<Self> {
		let (ready, hooked) = flume::bounded(1);
		let join = Builder::new("aiden-global-input", Qos::User)
			.spawn(move || pump(&ready))
			.map_err(|error| tracing::warn!(%error, "cannot start the global input thread"))
			.ok()?;
		if let Ok(Some(thread)) = hooked.recv() {
			tracing::debug!("global input monitor on");
			Some(Self { thread, join })
		} else {
			let _ = join.join();
			None
		}
	}

	/// Ends the hook thread, which unhooks.
	fn stop(self) {
		// SAFETY: posting to the hook thread's queue, which exists before it
		// reports its id; `WM_QUIT` ends its message loop.
		unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
		if self.join.join().is_err() {
			tracing::warn!("the global input thread panicked");
		}
		tracing::debug!("global input monitor off");
	}
}

/// The hook thread: installs both hooks, reports its id on `ready` (`None`
/// when the hooks cannot be installed) and waits for messages, inside which
/// the system calls the hooks, until `WM_QUIT`; then unhooks.
fn pump(ready: &Sender<Option<u32>>) {
	// SAFETY: `MSG` is plain data; all-zero is valid.
	let mut msg: MSG = unsafe { mem::zeroed() };
	// SAFETY: creates this thread's message queue, so `PostThreadMessageW`
	// reaches it, without removing anything.
	unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
	// SAFETY: hook procedures in this executable, called on this thread while
	// it waits for messages, until unhooked below.
	let hooks: [HHOOK; 2] = unsafe {
		let module = GetModuleHandleW(ptr::null());
		[
			SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0),
			SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0),
		]
	};
	let installed = hooks.iter().all(|hook| !hook.is_null());
	if installed {
		// SAFETY: plain query of this thread's id.
		let _ = ready.send(Some(unsafe { GetCurrentThreadId() }));
		// SAFETY: `msg` is writable; this thread's messages only.
		while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {}
	} else {
		tracing::warn!(error = %std::io::Error::last_os_error(), "cannot hook global input");
		let _ = ready.send(None);
	}
	for hook in hooks.into_iter().filter(|hook| !hook.is_null()) {
		// SAFETY: a hook installed above, removed once.
		unsafe { UnhookWindowsHookEx(hook) };
	}
}

/// The keyboard hook: posts key downs, passes every event on.
unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
	if code == HC_ACTION as i32
		&& let Some(hooked) = Hooked::key(wparam as u32)
	{
		post(hooked);
	}
	// SAFETY: hands the event to the next hook with its own parameters.
	unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

/// The mouse hook: posts wheel turns, passes every event on.
unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
	if code == HC_ACTION as i32 {
		// SAFETY: a low-level mouse hook's `HC_ACTION` `lParam` is the event's
		// `MSLLHOOKSTRUCT`, valid for the call.
		let data = unsafe { (*(lparam as *const MSLLHOOKSTRUCT)).mouseData };
		if let Some(hooked) = Hooked::mouse(wparam as u32, data) {
			post(hooked);
		}
	}
	// SAFETY: hands the event to the next hook with its own parameters.
	unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

/// Posts `hooked` to every window that wants global input now.
fn post(hooked: Hooked) {
	let (wparam, lparam) = hooked.pack();
	for &owner in OWNERS.lock().iter() {
		// SAFETY: posting to a window handle is thread-safe; a closed window's
		// post fails harmlessly.
		unsafe { PostMessageW(owner as HWND, WM_GLOBAL_INPUT, wparam, lparam) };
	}
}
