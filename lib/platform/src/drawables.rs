//! The iOS host's `CAMetalLayer` ([`MetalLayer`]): it counts the drawables
//! Core Animation still holds, so a frame can wait for one without blocking
//! in `nextDrawable`. (macOS windows present through surfaces of their own,
//! `aiden_gfx`'s pool, and need no count.)
//!
//! A presented drawable stays queued until Core Animation shows it, and the
//! one on screen stays until the next one replaces it. Once all
//! `maximumDrawableCount` drawables are held, `nextDrawable` blocks the
//! calling thread (the main thread) until one comes back, for up to a second
//! (the layer's timeout). Whenever the display takes frames slower than the
//! display link asks for them, input then queues behind those waits with no
//! CPU in use. [`MetalLayer::can_present`] says whether a drawable is free.
//!
//! A display-link callback often finds every drawable held: the one the
//! display shows next comes back (its presented handler runs) only as it
//! shows, anywhere from a fraction of a millisecond after the callback to
//! nearly a refresh later. The window updates the document either way, but
//! only paints once a drawable is free. [`MetalLayer::when_presentable`]
//! delivers the actual return: if it precedes the update's target, there is
//! still time to paint that update; otherwise the next tick draws fresh
//! content.
//!
//! The presented handler also tells the window's [`DisplayMonitor`] when
//! each drawable showed.

use std::{
	ptr::NonNull,
	sync::{Arc, OnceLock},
	time::{Duration, Instant},
};

use block2::RcBlock;
use objc2::{
	DefinedClass, define_class, msg_send,
	rc::{Allocated, Retained},
	runtime::{AnyObject, NSObjectProtocol},
	sel,
};
use objc2_foundation::NSObject;
use objc2_quartz_core::{CACurrentMediaTime, CALayer, CAMetalLayer};
use parking_lot::Mutex;
use aiden_gfx::presentation::{DisplayMonitor, ShownCounters};

/// How long the count may stand still at the limit before it is no longer
/// trusted (a presented handler that never ran), so a drawable is asked for
/// anyway; the surface keeps the layer's own one-second timeout for that
/// case.
const STALL: Duration = Duration::from_secs(1);

/// Tracks drawables handed out and not yet shown.
#[derive(Debug)]
pub struct Drawables {
	held:      Arc<Mutex<Held>>,
	/// What the display did with them.
	monitor:   DisplayMonitor,
	// Metal retains the same block for each registration; it captures only the
	// count and the monitor.
	presented: OnceLock<RcBlock<dyn Fn(NonNull<AnyObject>)>>,
}

/// [`Drawables`]' count.
struct Held {
	/// Drawables handed out whose presented handler has not run.
	queued:   usize,
	/// When the count last changed.
	progress: Instant,
	/// Runs once `queued` drops below the limit it came with
	/// ([`MetalLayer::when_presentable`]).
	waiter:   Option<(usize, Waiter)>,
}

/// A callback waiting for a free drawable, run on a Metal thread.
type Waiter = Box<dyn FnOnce() + Send>;

impl std::fmt::Debug for Held {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Held")
			.field("queued", &self.queued)
			.field("progress", &self.progress)
			.field("waiting", &self.waiter.is_some())
			.finish()
	}
}

impl Default for Drawables {
	fn default() -> Self {
		Self {
			held:      Arc::new(Mutex::new(Held {
				queued:   0,
				progress: Instant::now(),
				waiter:   None,
			})),
			monitor:   DisplayMonitor::new(false),
			presented: OnceLock::new(),
		}
	}
}

impl Drawables {
	/// Counts `drawable` until its presented handler runs (Core Animation
	/// showed it); a handler that never runs is covered by [`STALL`].
	/// Drawables without presented handlers (the iOS Simulator's) are not
	/// counted: there `nextDrawable` may block as it would without a count.
	fn track(&self, drawable: &AnyObject) {
		// SAFETY: every drawable is an NSObject, whose `respondsToSelector:`
		// takes a selector and returns a BOOL.
		let presents: bool =
			unsafe { msg_send![drawable, respondsToSelector: sel!(addPresentedHandler:)] };
		if !presents {
			return;
		}
		{
			let mut held = self.held.lock();
			held.queued += 1;
			held.progress = Instant::now();
		}
		self
			.monitor
			.acquired(NonNull::from(drawable).addr().get(), CACurrentMediaTime());
		let handler = self.presented.get_or_init(|| {
			let count = Arc::clone(&self.held);
			let monitor = self.monitor.clone();
			RcBlock::new(move |drawable: NonNull<AnyObject>| {
				let trace = tracing::enabled!(tracing::Level::TRACE);
				let (waiter, queued) = {
					let mut held = count.lock();
					held.queued = held.queued.saturating_sub(1);
					held.progress = Instant::now();
					let queued = held.queued;
					let waiter = held
						.waiter
						.take_if(|(limit, _)| queued + 1 < *limit)
						.map(|(_, waiter)| waiter);
					(waiter, queued)
				};
				let at = (trace || monitor.pending()).then(|| presented_time(drawable));
				let counters = at.and_then(|at| monitor.shown(drawable.addr().get(), at));
				if trace && let Some(at) = at {
					shown(at, monitor.id(), queued, counters);
				}
				if let Some(waiter) = waiter {
					waiter();
				}
			})
		});
		// SAFETY: `drawable` is the `id<MTLDrawable>` `nextDrawable` returned;
		// `addPresentedHandler:` takes an `MTLDrawablePresentedHandler`
		// (`void (^)(id<MTLDrawable>)`), which the block matches. Metal copies
		// it and can call it from any thread: the captures are thread-safe.
		let () = unsafe { msg_send![drawable, addPresentedHandler: &**handler] };
	}
}

/// Traces when Core Animation showed `drawable` (its `presentedTime`):
/// `ago_ms` before this event, or `dropped` when it never showed. Frame
/// callbacks only see when frames were presented; this is what the display
/// did with them. `layer` tells a window's layers apart, `queued` counts
/// the drawables still presented and not shown.
fn shown(at: f64, layer: usize, queued: usize, counters: Option<ShownCounters>) {
	let dropped = at == 0.0;
	let ago_ms = if dropped {
		0.0
	} else {
		(CACurrentMediaTime() - at) * 1000.0
	};
	tracing::trace!(
		layer,
		queued,
		dropped,
		ago_ms,
		counter.frame.shown_interval_ms = counters.and_then(|(interval, _)| interval),
		counter.frame.glass_latency = counters.map(|(_, l)| f64::from(l)),
		"drawable shown"
	);
}

/// The scanout timestamp, or zero when Core Animation discarded the drawable.
fn presented_time(drawable: NonNull<AnyObject>) -> f64 {
	// SAFETY: Metal supplies the live MTLDrawable registered with this handler;
	// presentedTime takes no arguments and returns a CFTimeInterval.
	unsafe { msg_send![drawable.as_ref(), presentedTime] }
}

define_class!(
	// SAFETY:
	// - CAMetalLayer may be subclassed and has no subclassing requirements.
	// - `MetalLayer` does not implement `Drop`.
	#[unsafe(super(CAMetalLayer, CALayer, NSObject))]
	#[ivars = Drawables]
	pub struct MetalLayer;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for MetalLayer {}

	// SAFETY: each method matches the Core Animation declaration of its
	// selector and calls the superclass's implementation.
	impl MetalLayer {
		// UIKit makes a view's layer from `layerClass` with `init`.
		#[unsafe(method_id(init))]
		fn init(this: Allocated<Self>) -> Option<Retained<Self>> {
			let this = this.set_ivars(Drawables::default());
			// SAFETY: CALayer's designated initializer.
			unsafe { msg_send![super(this), init] }
		}

		// Core Animation copies layers (presentation layers) with
		// `initWithLayer:`; a copy hands out no drawables of its own.
		#[unsafe(method_id(initWithLayer:))]
		fn init_with_layer(this: Allocated<Self>, layer: &AnyObject) -> Option<Retained<Self>> {
			let this = this.set_ivars(Drawables::default());
			// SAFETY: CALayer's copying initializer with the layer it was given.
			unsafe { msg_send![super(this), initWithLayer: layer] }
		}

		#[unsafe(method_id(nextDrawable))]
		fn next_drawable(&self) -> Option<Retained<AnyObject>> {
			// SAFETY: CAMetalLayer's `nextDrawable` takes nothing and returns
			// an autoreleased `id<CAMetalDrawable>` or nil.
			let drawable: Option<Retained<AnyObject>> =
				unsafe { msg_send![super(self), nextDrawable] };
			if let Some(drawable) = &drawable {
				self.ivars().track(drawable);
			}
			drawable
		}
	}
);

impl MetalLayer {
	/// Whether `nextDrawable` would return without waiting: fewer drawables
	/// held than the layer allows, counting the one on screen. A count stuck
	/// at the limit for [`STALL`] is not trusted.
	pub fn can_present(&self) -> bool {
		let held = self.ivars().held.lock();
		held.queued + 1 < self.maximumDrawableCount() || held.progress.elapsed() >= STALL
	}

	/// Runs `waiter` once [`Self::can_present`] would say yes: at once when
	/// it does now, else from the presented handler that frees a drawable
	/// (on a Metal thread). A later call replaces a waiter still waiting.
	pub fn when_presentable(&self, waiter: impl FnOnce() + Send + 'static) {
		let limit = self.maximumDrawableCount();
		{
			let mut held = self.ivars().held.lock();
			if held.queued + 1 >= limit {
				held.waiter = Some((limit, Box::new(waiter)));
				return;
			}
		}
		waiter();
	}
}

/// [`MetalLayer::can_present`] of `layer`, true for a layer of another class.
pub fn can_present(layer: &CAMetalLayer) -> bool {
	layer
		.downcast_ref::<MetalLayer>()
		.is_none_or(MetalLayer::can_present)
}

/// [`MetalLayer::when_presentable`] of `layer`; a layer of another class
/// counts nothing, so `waiter` never runs (its frame waits for the next
/// refresh).
pub fn when_presentable(layer: &CAMetalLayer, waiter: impl FnOnce() + Send + 'static) {
	if let Some(layer) = layer.downcast_ref::<MetalLayer>() {
		layer.when_presentable(waiter);
	}
}

/// What the display did with `layer`'s drawables, for a [`MetalLayer`].
pub fn display_monitor(layer: &CAMetalLayer) -> Option<DisplayMonitor> {
	layer
		.downcast_ref::<MetalLayer>()
		.map(|layer| layer.ivars().monitor.clone())
}
