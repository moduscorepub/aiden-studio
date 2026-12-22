use std::cell::RefCell;

use super::{Attempt, Baker, Lane, Shared, WeakLane, gfx};

thread_local! {
	static LANES: RefCell<Vec<WeakLane<Lane>>> = const { RefCell::new(Vec::new()) };
}

impl Lane {
	pub(super) fn get(gpu: &gfx::Gpu) -> Shared<Self> {
		LANES.with_borrow_mut(|lanes| Self::lookup(lanes, gpu))
	}

	pub(super) fn start(lane: Shared<Self>) {
		Self::schedule(lane, None);
	}

	fn schedule(lane: Shared<Self>, mut baker: Option<Baker>) {
		gfx::Gpu::schedule_background(move |scheduled| {
			if !scheduled {
				lane.fail_pending();
				return;
			}
			let job = {
				let mut state = lane.state.lock();
				let Some(job) = state.next() else {
					state.running = false;
					return;
				};
				job
			};
			match job.prepare(&lane, &mut baker) {
				Attempt::Immediate(result) => {
					lane.finish(&job, result);
					Self::resume(lane, baker);
				},
				Attempt::Fence(result) => {
					let gpu = baker.as_ref().unwrap().gpu.clone();
					let fence = job.fence_span();
					gpu.after_background(move |ok| {
						let _span = fence.enter();
						let result = Baker::checked(&mut baker, result, ok);
						lane.finish(&job, result);
						Self::resume(lane, baker);
					});
				},
			}
		});
	}

	fn resume(lane: Shared<Self>, baker: Option<Baker>) {
		{
			let mut state = lane.state.lock();
			if state.queue.viewers.iter().all(|v| v.missing.is_empty()) {
				state.running = false;
				return;
			}
		}
		// Yield to browser input/paint rather than encoding the next tile
		// inside the work-done promise's microtask. No idle polling.
		Self::schedule(lane, baker);
	}
}
