//! The input tap: every platform event and resize a window gets.
//!
//! Each is handed as it arrives to the sink an app installs ([`install`]),
//! before the window coalesces hover moves, resamples precise scrolls or
//! routes anything to its extensions and document. Aiden's `aiden record`
//! installs one to keep a session's input for replaying it.
//!
//! Off by default: a window's only cost then is one atomic load per event.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::RwLock;
use aiden_platform::Event;
use web_time::Instant;

/// What a window got.
#[derive(Debug)]
pub enum Tapped {
	/// A platform event; `injected` when the control channel synthesized it
	/// (a scenario's or `ctl`'s input) rather than the user.
	Event {
		/// The event, as the host delivered it.
		event:    Event,
		/// The control channel made it.
		injected: bool,
	},
	/// The window's content took a new size (view points) or scale.
	Resized {
		/// Width in view points.
		w:     f32,
		/// Height in view points.
		h:     f32,
		/// Device pixels per point.
		scale: f64,
	},
}

/// One arrival at one window.
#[derive(Debug)]
pub struct Tap {
	/// The window: a number unique in this process, in the order windows
	/// were made.
	pub window: u64,
	/// When it arrived.
	pub at:     Instant,
	/// What it was.
	pub what:   Tapped,
}

/// Where taps go; called on the window's thread.
pub type Sink = Box<dyn Fn(Tap) + Send + Sync>;

/// Whether a sink is installed.
static ON: AtomicBool = AtomicBool::new(false);
/// The installed sink.
static SINK: RwLock<Option<Sink>> = RwLock::new(None);
/// The next window's number.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Hands every window's input from now on to `sink`, replacing the one
/// before; `None` stops the tap.
pub fn install(sink: Option<Sink>) {
	let on = sink.is_some();
	*SINK.write() = sink;
	ON.store(on, Ordering::Release);
}

/// A new window's number.
pub(crate) fn window() -> u64 {
	NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Hands what `what` builds to the sink, if one is installed.
pub(crate) fn send(window: u64, what: impl FnOnce() -> Tapped) {
	if !ON.load(Ordering::Acquire) {
		return;
	}
	if let Some(sink) = &*SINK.read() {
		sink(Tap { window, at: Instant::now(), what: what() });
	}
}
