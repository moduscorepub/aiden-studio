//! A presented page's frames as the frame channel's thread receives them
//! (macOS). The thread that reads a host's Mach channel ([`mach::receive`])
//! keeps each page's buffers and leaves each frame to the main thread
//! ([`Left`]), which hands it to the app to draw; a frame of a page with
//! nowhere to show goes back to the host at once. The host destroying a
//! buffer reaches the page's presenter from here ([`Screen::gone`]).

use std::{
	collections::HashMap,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::Instant,
};

use parking_lot::Mutex;

use super::mach;
use crate::mac::wpe::{Screen, Surface};

/// The presenter's key of buffer `buffer` of block `block`.
pub(super) const fn key(block: u64, buffer: u32) -> usize {
	((block as usize) << 32) | buffer as usize
}

/// A buffer the host draws a page's frames into.
pub(super) struct Buffer {
	/// The surface (a reference of the page's own).
	pub surface: Surface,
	/// Width in device px.
	pub width:   u32,
	/// Height in device px.
	pub height:  u32,
}

/// A page's frames, shared by its state on the main thread and the thread
/// its host's frames arrive on.
#[derive(Default)]
pub(super) struct Frames {
	/// The buffers of its presentation, by their ids.
	buffers:  Mutex<HashMap<u32, Buffer>>,
	/// Where its frames show while it belongs to a web view.
	screen:   Mutex<Option<Arc<Screen>>>,
	/// It is presented: its frames show (else they go back at once).
	shown:    AtomicBool,
	/// When the navigation whose first frame is still to show committed.
	painting: Mutex<Option<Instant>>,
}

/// The pages of a host by block, as its frame thread finds them.
pub(super) type Blocks = Arc<Mutex<HashMap<u32, Arc<Frames>>>>;

/// What the frame thread leaves to the main thread.
#[derive(Debug)]
pub(super) enum Left {
	/// The host's `hello` ([`mach::Event::Hello`]).
	Hello {
		/// The channel's version.
		version: u32,
		/// The host's process id.
		pid:     u32,
		/// The host's port, for the app's messages.
		port:    mach::Port,
	},
	/// A frame of block `block` in buffer `buffer`, received at `at`, for
	/// the main thread to show (or read).
	Frame {
		/// The block.
		block:  u32,
		/// The buffer.
		buffer: u32,
		/// When it arrived.
		at:     Instant,
	},
}

/// Handles `event`, which arrived at `at`, on the frame thread: what is
/// left for the main thread, if anything.
pub(super) fn arrived(blocks: &Blocks, event: mach::Event, at: Instant) -> Option<Left> {
	let frames = |block: u32| blocks.lock().get(&block).cloned();
	match event {
		mach::Event::Hello { version, pid, port } => Some(Left::Hello { version, pid, port }),
		mach::Event::Buffer { block, buffer, width, height, port } => {
			match (frames(block), mach::surface(port)) {
				(Some(frames), Some(surface)) => {
					let buffer_of = Buffer { surface: Surface(surface), width, height };
					frames.buffers.lock().insert(buffer, buffer_of);
				},
				(frames, surface) => tracing::debug!(
					block,
					buffer,
					page = frames.is_some(),
					surface = surface.is_some(),
					"a web page's buffer has nowhere to go"
				),
			}
			None
		},
		mach::Event::Frame { block, buffer } => {
			if let Some(frames) = frames(block) {
				frames.show(block, buffer, at)
			} else {
				// The host has it back, should it still present the block.
				mach::released(block, buffer);
				None
			}
		},
		mach::Event::Gone { block, buffer } => {
			if let Some(frames) = frames(block) {
				frames.gone(u64::from(block), buffer);
			}
			None
		},
		mach::Event::Bye { block } => {
			if let Some(frames) = frames(block) {
				frames.forget(u64::from(block));
			}
			None
		},
	}
}

impl Frames {
	/// Takes the frame of block `block` in buffer `buffer`, which arrived
	/// at `at`, on the frame thread: left to the main thread to hand to the
	/// app. A frame of a page not presented, of no web view, or in a buffer
	/// unknown here goes back at once.
	fn show(&self, block: u32, buffer: u32, at: Instant) -> Option<Left> {
		let known = self.buffers.lock().contains_key(&buffer);
		let bound = self.screen.lock().is_some();
		if !(known && bound && self.shown.load(Ordering::Acquire)) {
			mach::released(block, buffer);
			return None;
		}
		Some(Left::Frame { block, buffer, at })
	}

	/// Where its frames show from now on: the screen of the web view it
	/// belongs to, or (`None`) nowhere: its frames go back at once.
	pub(super) fn bind(&self, screen: Option<Arc<Screen>>) {
		*self.screen.lock() = screen;
	}

	/// Its frames show (`true`: it is presented), or go back at once.
	pub(super) fn set_shown(&self, shown: bool) {
		self.shown.store(shown, Ordering::Release);
	}

	/// A navigation committed at `at`: the next frame shown is its first
	/// ([`painted`](Self::painted)).
	pub(super) fn committed(&self, at: Instant) {
		*self.painting.lock() = Some(at);
	}

	/// A frame of block `block` that arrived at `at` went to the app:
	/// whether it is the first since a navigation committed.
	pub(super) fn painted(&self, block: u32, at: Instant) -> bool {
		let Some(committed) = self.painting.lock().take() else {
			return false;
		};
		let now = Instant::now();
		tracing::debug!(
			block,
			hop_us = now.duration_since(at).as_micros() as u64,
			after_commit_ms = now.duration_since(committed).as_secs_f64() * 1000.0,
			"web frame shown"
		);
		true
	}

	/// Buffer `buffer`'s surface and size, while the host has it.
	pub(super) fn buffer(&self, buffer: u32) -> Option<(Surface, u32, u32)> {
		let buffers = self.buffers.lock();
		let known = buffers.get(&buffer)?;
		Some((Surface(known.surface.0.clone()), known.width, known.height))
	}

	/// The host destroyed buffer `buffer` of block `block`: the app may keep
	/// drawing it, and nothing hands it back.
	fn gone(&self, block: u64, buffer: u32) {
		let known = self.buffers.lock().remove(&buffer);
		if let (Some(_), Some(screen)) = (known, self.screen.lock().as_ref()) {
			screen.gone(key(block, buffer));
		}
	}

	/// The presentation of block `block` ended: its buffers are gone.
	pub(super) fn forget(&self, block: u64) {
		let buffers = std::mem::take(&mut *self.buffers.lock());
		if let Some(screen) = self.screen.lock().as_ref() {
			for buffer in buffers.into_keys() {
				screen.gone(key(block, buffer));
			}
		}
	}
}
