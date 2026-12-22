//! Headless capture support. Settlers: how an offscreen capture waits for
//! work running on worker threads.
//!
//! A settler is a plain [`Settler`] function. Content crates whose components
//! hand work to worker threads (code highlighting, diagram and figure
//! drawings in `aiden-kit`, streamed models in `aiden-model`) register
//! theirs once per process with [`register`], naming the [`Phase`] of the
//! capture it belongs to. Called, a settler blocks until the work its component
//! requested on the calling thread has landed, pulls it in and returns whether
//! the document needs another update or paint to show it.
//!
//! Only headless capture runs settlers (`aiden-window`'s shots, recordings
//! and serve loop, through [`settle`]); windows showing a document never do,
//! so they cost nothing per frame. The registry is process-wide and settlers
//! read their own thread's state, so one registration serves every document
//! on every thread.

use std::sync::Arc;

use parking_lot::Mutex;

/// Pulls finished background work into the calling thread's components.
///
/// Returns whether the document needs another update or paint to show it.
/// Registered by content crates ([`register`]), run by headless capture
/// ([`settle`]).
pub type Settler = fn() -> bool;

/// The point of a headless capture at which a [`Settler`] runs, in capture
/// order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
	/// At the current virtual time, outside frame timing. `true` asks
	/// for another frame to apply size-changing background work.
	Frame,
	/// Before the first update, for a bounded number of rounds: a round in
	/// which any settler returned `true` ticks and updates the document, then
	/// asks again (code highlighting trackers syncing their viewport).
	Tick,
	/// Once after the tick rounds: `true` updates the document once (pending
	/// highlight fills applied by the app's callbacks).
	Update,
	/// After that: the document updates again while any settler returns
	/// `true` (streamed model fences).
	Updates,
	/// After the first scene build: the scene builds again while any settler
	/// returns `true` (diagram and figure drawings).
	Scene,
	/// After a render: the document updates, builds its scene and renders
	/// again while any settler returns `true` (backdrop statistics the GPU
	/// read back from that render, [`crate::sense`]).
	Render,
}

/// A snapshot of the registry, so invoking a settler needs no lock.
type Settlers = Arc<[(Phase, Settler)]>;

/// Every registered settler with its phase, in registration order.
static SETTLERS: Mutex<Option<Settlers>> = Mutex::new(None);

/// Adds `settler` to `phase`'s settlers, after those registered before it.
///
/// Register each settler once per process (a second registration runs it
/// twice per round); content crates do it from their install function.
pub fn register(phase: Phase, settler: Settler) {
	let mut registered = SETTLERS.lock();
	let mut list = registered.as_deref().unwrap_or_default().to_vec();
	list.push((phase, settler));
	*registered = Some(list.into());
}

/// Runs every settler of `phase` in registration order (each one, even
/// after one returned `true`); whether any returned `true`. Headless capture
/// calls it; `false` when none is registered.
pub fn settle(phase: Phase) -> bool {
	// A copy, so settlers run unlocked (one may register another).
	let settlers = SETTLERS.lock().clone();
	settlers
		.as_deref()
		.unwrap_or_default()
		.iter()
		.fold(false, |any, &(p, settler)| if p == phase { settler() | any } else { any })
}
