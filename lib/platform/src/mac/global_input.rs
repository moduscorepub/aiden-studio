//! The global input monitor: one listen-only Quartz event tap on the login
//! session (`kCGSessionEventTap`, appended at the tail) for key downs and
//! scroll wheels, on the main run loop, delivered as
//! [`Event::GlobalInput`] to every window that turned the monitor on. A key
//! event's identity never leaves the tap.
//!
//! Creating the tap needs Input Monitoring; without it the tap is retried
//! quietly every 5 s while any window wants it. The system disables a tap
//! whose callback stalls (`kCGEventTapDisabledByTimeout`) or during secure
//! input (`kCGEventTapDisabledByUserInput`); it is re-enabled at once. The
//! tap goes away when the last window turns the monitor off or closes.

use std::{
	cell::RefCell,
	ffi::c_void,
	mem::ManuallyDrop,
	ptr::{self, NonNull},
};

use objc2::{Message, rc::Retained};
use objc2_core_foundation::{
	CFAbsoluteTimeGetCurrent, CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopTimer,
	kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
	CGEvent, CGEventField, CGEventMask, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
	CGEventTapProxy, CGEventType,
};

use super::view::AidenView;
use crate::{Event, GlobalInput, input::LINE_PIXELS};

/// Seconds between attempts to create the tap while it cannot be.
const RETRY_SECONDS: f64 = 5.0;

/// The installed tap.
struct Tap {
	/// The tap's port.
	port:   CFRetained<CFMachPort>,
	/// Its source on the main run loop.
	source: CFRetained<CFRunLoopSource>,
}

/// The windows that want global input, the tap and its retry timer.
struct Monitor {
	/// Views of the windows that turned the monitor on, in that order.
	owners: Vec<Retained<AidenView>>,
	/// The tap, while installed.
	tap:    Option<Tap>,
	/// Retries creating the tap while it cannot be.
	retry:  Option<CFRetained<CFRunLoopTimer>>,
}

thread_local! {
	/// The monitor, main thread only. Never dropped: its tap and timer live
	/// on the main run loop until the windows turn it off.
	static MONITOR: ManuallyDrop<RefCell<Monitor>> = const {
		ManuallyDrop::new(RefCell::new(Monitor { owners: Vec::new(), tap: None, retry: None }))
	};
}

/// Turns the monitor on or off for `owner`'s window.
pub fn set(owner: &AidenView, on: bool) {
	MONITOR.with(|monitor| {
		let mut monitor = monitor.borrow_mut();
		let at = monitor.owners.iter().position(|o| ptr::eq(&**o, owner));
		match (on, at) {
			(true, None) => monitor.owners.push(owner.retain()),
			(false, Some(at)) => {
				monitor.owners.remove(at);
			},
			_ => return,
		}
		monitor.sync();
	});
}

/// Turns the monitor off for `owner`'s window (it is closing).
pub fn window_closed(owner: &AidenView) {
	set(owner, false);
}

impl Monitor {
	/// Installs the tap (or its retry timer) while any window wants it,
	/// removes both when none does.
	fn sync(&mut self) {
		if self.owners.is_empty() {
			self.cancel_retry();
			if let Some(tap) = self.tap.take() {
				remove(&tap);
				tracing::debug!("global input monitor off");
			}
			return;
		}
		if self.tap.is_some() || self.retry.is_some() {
			return;
		}
		if !self.install() {
			tracing::info!(
				"no global input until the app has Input Monitoring; retrying every {RETRY_SECONDS} s"
			);
			self.retry = retry_timer();
		}
	}

	/// Creates the tap and adds it to the main run loop; `false` when the
	/// system refuses it (no Input Monitoring).
	fn install(&mut self) -> bool {
		let mask: CGEventMask = (1 << CGEventType::KeyDown.0) | (1 << CGEventType::ScrollWheel.0);
		// SAFETY: `tapped` has the callback's signature and uses no user info
		// (null).
		let port = unsafe {
			CGEvent::tap_create(
				CGEventTapLocation::SessionEventTap,
				CGEventTapPlacement::TailAppendEventTap,
				CGEventTapOptions::ListenOnly,
				mask,
				Some(tapped),
				ptr::null_mut(),
			)
		};
		let Some(port) = port else {
			return false;
		};
		let (Some(source), Some(main)) =
			(CFMachPort::new_run_loop_source(None, Some(&port), 0), CFRunLoop::main())
		else {
			port.invalidate();
			return false;
		};
		// SAFETY: an immutable CoreFoundation constant.
		main.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
		CGEvent::tap_enable(&port, true);
		self.tap = Some(Tap { port, source });
		tracing::debug!("global input monitor on");
		true
	}

	/// Stops retrying.
	fn cancel_retry(&mut self) {
		if let Some(timer) = self.retry.take() {
			timer.invalidate();
		}
	}
}

/// Takes `tap` off the main run loop and invalidates its port.
fn remove(tap: &Tap) {
	if let Some(main) = CFRunLoop::main() {
		// SAFETY: an immutable CoreFoundation constant.
		main.remove_source(Some(&tap.source), unsafe { kCFRunLoopCommonModes });
	}
	tap.port.invalidate();
}

/// A repeating main run loop timer calling [`retry`].
fn retry_timer() -> Option<CFRetained<CFRunLoopTimer>> {
	let first = CFAbsoluteTimeGetCurrent() + RETRY_SECONDS;
	// SAFETY: `retry` has the callout's signature and needs no context
	// (null is allowed).
	let timer = unsafe {
		CFRunLoopTimer::new(None, first, RETRY_SECONDS, 0, 0, Some(retry), ptr::null_mut())
	}?;
	let main = CFRunLoop::main()?;
	// SAFETY: an immutable CoreFoundation constant.
	main.add_timer(Some(&timer), unsafe { kCFRunLoopCommonModes });
	Some(timer)
}

/// The retry timer fired: tries to create the tap again.
unsafe extern "C-unwind" fn retry(_timer: *mut CFRunLoopTimer, _info: *mut c_void) {
	MONITOR.with(|monitor| {
		let mut monitor = monitor.borrow_mut();
		if monitor.owners.is_empty() || monitor.tap.is_some() || monitor.install() {
			monitor.cancel_retry();
		}
	});
}

/// The tap's callback: re-enables a disabled tap, delivers key downs and
/// scrolls; passes every event on untouched (the tap only listens).
unsafe extern "C-unwind" fn tapped(
	_proxy: CGEventTapProxy,
	kind: CGEventType,
	event: NonNull<CGEvent>,
	_info: *mut c_void,
) -> *mut CGEvent {
	let input = match kind {
		CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
			MONITOR.with(|monitor| {
				if let Some(tap) = &monitor.borrow().tap {
					CGEvent::tap_enable(&tap.port, true);
				}
			});
			tracing::debug!(
				timeout = kind == CGEventType::TapDisabledByTimeout,
				"global input tap re-enabled"
			);
			return event.as_ptr();
		},
		CGEventType::KeyDown => GlobalInput::KeyDown,
		// SAFETY: the system passes a valid event for the callback's duration.
		CGEventType::ScrollWheel => scroll(unsafe { event.as_ref() }),
		_ => return event.as_ptr(),
	};
	deliver(input);
	event.as_ptr()
}

/// A scroll-wheel event's deltas in points, DOM sign (as
/// [`scroll_delta`](super::input::scroll_delta) reads them from `NSEvent`).
fn scroll(event: &CGEvent) -> GlobalInput {
	let field = |field| CGEvent::integer_value_field(Some(event), field);
	let (dx, dy) = if field(CGEventField::ScrollWheelEventIsContinuous) != 0 {
		(
			field(CGEventField::ScrollWheelEventPointDeltaAxis2) as f64,
			field(CGEventField::ScrollWheelEventPointDeltaAxis1) as f64,
		)
	} else {
		let lines = |field| CGEvent::double_value_field(Some(event), field) * LINE_PIXELS;
		(
			lines(CGEventField::ScrollWheelEventFixedPtDeltaAxis2),
			lines(CGEventField::ScrollWheelEventFixedPtDeltaAxis1),
		)
	};
	GlobalInput::Scroll { dx: -dx, dy: -dy }
}

/// Delivers `input` to every window that wanted it when it arrived and
/// still does at its turn, outside the registry's borrow: a window handling
/// it may turn its monitor off (or close), which must neither make another
/// window miss it nor reach a window that left.
fn deliver(input: GlobalInput) {
	let owners = MONITOR.with(|monitor| monitor.borrow().owners.clone());
	for owner in owners {
		let wanted = MONITOR.with(|monitor| {
			monitor
				.borrow()
				.owners
				.iter()
				.any(|o| ptr::eq(&**o, &*owner))
		});
		if wanted {
			owner.dispatch(Event::GlobalInput(input));
		}
	}
}
