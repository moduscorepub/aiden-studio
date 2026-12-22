//! The engine's GLib main context inside a host's own event loop, for the
//! hosts whose loop cannot wait on the context's descriptors itself
//! (`AppKit`'s run loop, the Windows message loop; the Linux hosts poll
//! them with their own).
//!
//! The context is prepared on the main thread, a helper thread sleeps on
//! what it asked for, and the host runs [`Pump::ready`] on the main thread
//! for what became ready, which prepares the context again. Sources added
//! meanwhile wake the context's own descriptor, so the sleep ends for them
//! too.

use std::{cell::OnceCell, ffi::c_uint, sync::Arc};

use aiden_thread::{Builder, Qos};

use super::glib::{Glib, PollFd};

/// What the poller waits on for the main thread: the main context's
/// descriptors and how long it may sleep (ms; `-1`: until one is ready).
struct Wait {
	/// The descriptors, as [`Glib::prepare`] gave them.
	fds:     Vec<PollFd>,
	/// The longest wait.
	timeout: i32,
}

/// What the poller's last wait found, until the main thread takes it.
type Found = Arc<parking_lot::Mutex<Option<Vec<PollFd>>>>;

/// The main thread's side of the pump.
pub struct Pump {
	/// GLib, whose default context this (the main) thread owns.
	glib:  &'static Glib,
	/// The poller's next wait.
	waits: flume::Sender<Wait>,
	/// What its last one found.
	found: Found,
}

thread_local! {
	/// The main thread's pump, started with the engine.
	static PUMP: OnceCell<Pump> = const { OnceCell::new() };
}

impl Pump {
	/// Starts pumping `glib`'s main context on this (the main) thread, once
	/// per process. The poller thread calls `wake` after each wait: the host
	/// answers by running [`ready`](Self::ready) on the main thread.
	pub fn start(glib: &'static Glib, wake: impl Fn() + Send + 'static) {
		let started = PUMP.with(|pump| {
			if pump.get().is_some() {
				return false;
			}
			let (waits, polled) = flume::bounded::<Wait>(1);
			let found = Found::default();
			let slot = Arc::clone(&found);
			let poll = glib.api.g_poll;
			let poller = Builder::new("web-glib-poll", Qos::User).spawn(move || {
				for mut wait in &polled {
					// SAFETY: the descriptors the main context listed, owned by
					// this wait; an interrupted or failed poll finds nothing
					// new, which the context's check finds out.
					unsafe { poll(wait.fds.as_mut_ptr(), wait.fds.len() as c_uint, wait.timeout) };
					*slot.lock() = Some(wait.fds);
					wake();
				}
			});
			if let Err(error) = poller {
				tracing::error!(%error, "cannot start the web engine's poller: its pages stall");
				return false;
			}
			pump.set(Self { glib, waits, found }).is_ok()
		});
		if started {
			tracing::debug!("web engine main context pumped from the host's loop");
			Self::arm();
		}
	}

	/// Prepares the context and hands its wait to the poller.
	fn arm() {
		PUMP.with(|pump| {
			let Some(pump) = pump.get() else {
				return;
			};
			let mut fds = Vec::new();
			let timeout = pump.glib.prepare(&mut fds);
			if pump.waits.send(Wait { fds, timeout }).is_err() {
				tracing::error!("the web engine's poller is gone: its pages stall");
			}
		});
	}

	/// Dispatches what the poller's wait found ready, then waits again. For
	/// the main thread, after the poller called the host's `wake`; a call
	/// with no wait finished does nothing.
	pub fn ready() {
		let found = PUMP.with(|pump| pump.get().and_then(|pump| pump.found.lock().take()));
		let Some(fds) = found else {
			return;
		};
		PUMP.with(|pump| {
			if let Some(pump) = pump.get() {
				pump.glib.dispatch(&fds);
			}
		});
		Self::arm();
	}
}
