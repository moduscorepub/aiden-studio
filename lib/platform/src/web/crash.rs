//! What a panic leaves running. A wasm build aborts on panic: the trap
//! unwinds the JS stack but not Rust's, so the app never returns to the host
//! and its state stays as the panic left it. Without a stop, every later
//! animation frame found the app missing and asked for the next one (a
//! frame loop running forever on a frozen canvas) and every event, wake and
//! resize queued for an app that never came back.
//!
//! The panic hook schedules a stop of every mounted canvas for the page's
//! next task, outside the dead call: [`Shared::halt`] stops frames, timers
//! and listeners, leaks the app instead of dropping it, and tells the page
//! with a `aiden-crash` event on the canvas whose `detail` is the panic's
//! message.

use std::{
	cell::RefCell,
	panic::PanicHookInfo,
	rc::{Rc, Weak},
	sync::Once,
};

use wasm_bindgen::{JsCast as _, closure::Closure};

use super::shared::Shared;

thread_local! {
	/// The mounted canvases ([`watch`]).
	static MOUNTS: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
}

/// Stops `shared` should the app panic. Installs the panic hook once,
/// chained after the one already set (the console's).
pub fn watch(shared: &Rc<Shared>) {
	static HOOK: Once = Once::new();
	HOOK.call_once(|| {
		let previous = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |info| {
			previous(info);
			panicked(info);
		}));
	});
	MOUNTS.with_borrow_mut(|mounts| {
		mounts.retain(|m| m.strong_count() > 0);
		mounts.push(Rc::downgrade(shared));
	});
}

/// The hook: halts every canvas in a task of its own, the panicking call
/// being about to trap.
fn panicked(info: &PanicHookInfo<'_>) {
	let message = info
		.payload_as_str()
		.map_or_else(|| info.to_string(), ToOwned::to_owned);
	let Some(window) = web_sys::window() else {
		return;
	};
	let halt = Closure::once_into_js(move || {
		let mounts = MOUNTS
			.try_with(|mounts| mounts.try_borrow().map_or_default(|m| m.clone()))
			.unwrap_or_default();
		for shared in mounts.iter().filter_map(Weak::upgrade) {
			shared.halt(&message);
		}
	});
	if window
		.set_timeout_with_callback(halt.unchecked_ref())
		.is_err()
	{
		tracing::error!("cannot schedule stopping the app after its panic");
	}
}
