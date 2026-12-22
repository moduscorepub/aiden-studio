//! The UI replaces demand; a device's one runner owns every side render and
//! its fence. The registry holds neither viewers nor devices alive.

#[cfg(native)]
mod native;
mod queue;
#[cfg(test)]
mod tests;
#[cfg(wasm)]
mod web;

#[cfg(wasm)]
use std::rc::{Rc as Shared, Weak as WeakLane};
use std::sync::{Arc, Weak};
#[cfg(native)]
use std::sync::{Arc as Shared, Weak as WeakLane};

use parking_lot::Mutex;
use aiden_color::Rgba;
use aiden_hash::HashMap;
use aiden_media::{Drawing, Look};
use aiden_thread::Wake;

use self::queue::{Queue, Request};
use super::{Grid, Tile};
use crate::gfx;

type Image = Option<gfx::PreparedImage>;

pub(super) struct Client {
	lane:     Shared<Lane>,
	id:       usize,
	scratch:  HashMap<Tile, f32>,
	activity: Activity,
}

/// UI-thread hints: idle clients don't poll the lane, and repeatedly
/// canceling a hidden client needn't take a lock even if it has results.
enum Activity {
	Idle,
	Requested,
	Published,
}

struct Source {
	drawing: Weak<Drawing>,
	current: Rgba,
	grid:    Grid,
	options: gfx::RenderOptions,
	wake:    Wake,
	#[cfg(native)]
	owner:   std::thread::ThreadId,
}

struct Lane {
	gpu:     gfx::Gpu,
	state:   Mutex<State>,
	#[cfg(native)]
	changed: parking_lot::Condvar,
}

struct State {
	queue:   Queue<Source, Image>,
	/// A native thread (possibly idle) or a scheduled browser task/promise
	/// owns the pump. Set under the same lock as demand; no lost restarts.
	running: bool,
	/// Terminal worker failures publish a whole batch; don't let capture
	/// rebuild between publishing its failures and firing their node wakes.
	#[cfg(native)]
	failing: usize,
}

struct Job {
	request: Request,
	drawing: Weak<Drawing>,
	current: Rgba,
	size:    [u32; 2],
	rect:    gfx::Rect,
	options: gfx::RenderOptions,
}

impl Client {
	pub(super) fn new(
		gpu: &gfx::Gpu,
		drawing: &Arc<Drawing>,
		current: Rgba,
		grid: Grid,
		options: gfx::RenderOptions,
		wake: Wake,
	) -> Self {
		#[cfg(native)]
		native::register_settler();
		let lane = Lane::get(gpu);
		let id = lane.state.lock().queue.add(Source {
			drawing: Arc::downgrade(drawing),
			current,
			grid,
			options,
			wake,
			#[cfg(native)]
			owner: std::thread::current().id(),
		});
		Self { lane, id, scratch: HashMap::default(), activity: Activity::Idle }
	}

	pub(super) fn same_device(&self, gpu: &gfx::Gpu) -> bool {
		self.lane.gpu.same_device(gpu)
	}

	pub(super) fn want(&mut self, mut missing: impl Iterator<Item = (Tile, f32)>) {
		let Some((tile, distance)) = missing.next() else {
			if matches!(self.activity, Activity::Requested) {
				let mut state = self.lane.state.lock();
				let viewer = state.queue.viewer(self.id);
				viewer.cancel();
				self.activity = if viewer.ready.is_empty() {
					Activity::Idle
				} else {
					Activity::Published
				};
			}
			return;
		};
		self.scratch.clear();
		self.scratch.insert(tile, distance);
		self.scratch.extend(missing);
		let (stale, start, idle) = {
			let mut state = self.lane.state.lock();
			let viewer = state.queue.viewer(self.id);
			let stale = viewer.replace(&mut self.scratch);
			let pending = !viewer.missing.is_empty();
			self.activity = if pending {
				Activity::Requested
			} else {
				Activity::Published
			};
			let start = pending && !state.running;
			state.running |= start;
			(stale, start, pending && state.queue.flight.is_none())
		};
		drop(stale);
		if start {
			Lane::start(self.lane.clone());
		} else if idle {
			#[cfg(native)]
			self.lane.changed.notify_all();
		}
	}

	pub(super) fn take_ready(&mut self) -> Vec<(Tile, Image)> {
		if matches!(self.activity, Activity::Idle) {
			return Vec::new();
		}
		let mut state = self.lane.state.lock();
		let viewer = state.queue.viewer(self.id);
		if viewer.missing.is_empty() {
			self.activity = Activity::Idle;
		}
		viewer.take()
	}
}

impl Drop for Client {
	fn drop(&mut self) {
		let viewer = self.lane.state.lock().queue.remove(self.id);
		#[cfg(native)]
		self.lane.changed.notify_all();
		drop(viewer);
	}
}

impl Lane {
	fn lookup(lanes: &mut Vec<WeakLane<Self>>, gpu: &gfx::Gpu) -> Shared<Self> {
		lanes.retain(|lane| lane.strong_count() != 0);
		if let Some(lane) = lanes
			.iter()
			.filter_map(WeakLane::upgrade)
			.find(|l| l.gpu.same_device(gpu))
		{
			return lane;
		}
		let lane = Shared::new(Self {
			gpu:                    gpu.clone(),
			state:                  Mutex::new(State {
				queue:                  Queue::new(),
				running:                false,
				#[cfg(native)]
				failing:                0,
			}),
			#[cfg(native)]
			changed:                parking_lot::Condvar::new(),
		});
		lanes.push(Shared::downgrade(&lane));
		lane
	}

	/// A worker could not run. Deliver failure to every waiting viewer so it
	/// can fall back to its vector or overview instead of waiting forever.
	fn fail_pending(&self) {
		let wakes: Vec<_> = {
			let mut state = self.state.lock();
			state.running = false;
			#[cfg(native)]
			{
				state.failing += 1;
			}
			state.queue.flight = None;
			state
				.queue
				.viewers
				.iter_mut()
				.filter(|v| !v.missing.is_empty())
				.map(|v| {
					v.ready
						.extend(v.missing.drain().map(|(tile, _)| (tile, None)));
					v.fresh = true;
					v.source.wake.clone()
				})
				.collect()
		};
		for wake in wakes {
			wake.wake();
		}
		#[cfg(native)]
		{
			self.state.lock().failing -= 1;
			self.changed.notify_all();
		}
	}

	fn finish(&self, job: &Job, result: Outcome) {
		if let Outcome::Ready(mut image) = result {
			let wake = self
				.state
				.lock()
				.queue
				.publish(job.request, || image.take())
				.map(|s| s.wake.clone());
			if let Some(wake) = wake {
				wake.wake();
			}
		}
		self.state.lock().queue.completed(job.request);
		#[cfg(native)]
		self.changed.notify_all();
	}
}

impl State {
	fn next(&mut self) -> Option<Job> {
		let (request, source) = self.queue.next()?;
		let (size, rect) = source.grid.raster(request.tile);
		Some(Job {
			request,
			size,
			rect,
			drawing: source.drawing.clone(),
			current: source.current,
			options: source.options,
		})
	}
}

/// The renderer never crosses threads. Idle lanes release its scratch targets;
/// its glyph atlases can stay tiny because SVG text is already outlined.
struct Baker {
	gpu:      gfx::Gpu,
	renderer: Option<gfx::Renderer>,
	mark:     u64,
	failures: u64,
}

impl Baker {
	fn new(gpu: &gfx::Gpu) -> Self {
		let mark = gpu.device.faults().mark();
		let failures = gpu.failures();
		Self { gpu: gpu.background(), renderer: None, mark, failures }
	}

	/// A rejected work-done promise or a fault during encoding/execution
	/// invalidates the renderer's intermediate contents as well as this tile.
	fn checked(worker: &mut Option<Self>, result: Outcome, ok: bool) -> Outcome {
		if ok && worker.as_ref().is_some_and(Self::healthy) {
			return result;
		}
		*worker = None;
		match result {
			Outcome::Superseded => Outcome::Superseded,
			Outcome::Ready(_) => Outcome::Ready(None),
		}
	}

	fn healthy(&self) -> bool {
		self.gpu.device.faults().mark() == self.mark
			&& self.gpu.failures() == self.failures
			&& !self.gpu.lost()
	}
}

struct NoGlyphs;
impl gfx::GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _: gfx::GlyphKey) -> Option<gfx::GlyphImage> {
		None
	}
}

enum Outcome {
	/// Do not publish a failure. A camera may request the same tile again
	/// between the cancellation check and releasing its flight.
	Superseded,
	Ready(Image),
}

enum Attempt {
	Immediate(Outcome),
	/// Even an unsuccessful encode or a new renderer's uploads may have
	/// put work on the queue. Retire this flight only after its fence.
	Fence(Outcome),
}

impl Job {
	fn fence_span(&self) -> tracing::Span {
		let Tile { level, x, y } = self.request.tile;
		tracing::trace_span!("zoom_raster_fence", level, x, y)
	}

	fn prepare(&self, lane: &Lane, baker: &mut Option<Baker>) -> Attempt {
		let Some(drawing) = self.drawing.upgrade() else {
			return Attempt::Immediate(Outcome::Ready(None));
		};
		if lane.gpu.lost() {
			return Attempt::Immediate(Outcome::Ready(None));
		}
		let Tile { level, x, y } = self.request.tile;
		let scene = {
			let _span = tracing::trace_span!("zoom_raster_prepare", level, x, y).entered();
			let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
			drawing.draw(&mut scene, self.rect, &Look { current: self.current, ..Look::default() });
			scene
		};
		if !lane.state.lock().queue.wants(self.request) {
			return Attempt::Immediate(Outcome::Superseded);
		}
		let _span = tracing::trace_span!("zoom_raster_bake", level, x, y).entered();
		if baker.as_ref().is_some_and(|b| !b.healthy()) {
			*baker = None;
		}
		let baker = baker.get_or_insert_with(|| Baker::new(&lane.gpu));
		baker.renderer.get_or_insert_with(|| {
			gfx::Renderer::with_atlas_geometry(&baker.gpu, gfx::AtlasGeometry {
				page:        16,
				mono_pages:  1,
				color_pages: 1,
			})
		});
		let result = if !lane.state.lock().queue.wants(self.request) {
			Outcome::Superseded
		} else if !baker.healthy() {
			Outcome::Ready(None)
		} else {
			let renderer = baker.renderer.as_mut().unwrap();
			renderer.set_options(&baker.gpu, &self.options);
			Outcome::Ready(renderer.prepare_image(
				&baker.gpu,
				&scene,
				&mut NoGlyphs,
				self.size,
				1.0,
				Rgba::TRANSPARENT,
			))
		};
		Attempt::Fence(result)
	}
}
