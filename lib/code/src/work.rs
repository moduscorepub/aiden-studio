//! Background work for the views: wrap measurement past the viewport,
//! long-line column indexes, search counts. Tasks run on rope snapshots
//! (O(1) clones), never touch the UI, and stream results back.
//!
//! A [`Task`] works in resumable slices: [`Task::run`] does work until its
//! [`Budget`] says stop, pushing results as it goes. On native targets, a
//! small set of dedicated parked workers (`code-work-N`, `Qos::User`) takes
//! queued tasks round-robin, one slice per turn; each slice lasts at most
//! [`SLICE_MS`], after which its results are published, the window is woken
//! and the task goes to the back of the queue — so batches stream in steadily,
//! a new task never waits behind a long one, and a canceled task stops within
//! one slice. wasm32 has no threads: the same queue runs cooperatively on the
//! UI thread, one [`SLICE_MS`] slice per `ui.after_for(root, 0)` callback
//! ([`drive`]), so the page stays responsive.
//!
//! Results arrive through the task's [`Handle`], which the view drains in
//! its tick. Dropping the handle cancels the task.

#[cfg(wasm)]
use std::cell::{Cell, RefCell};
use std::{
	collections::VecDeque,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
};

use flume::{Receiver, Sender};
#[cfg(native)]
use parking_lot::{Condvar, Mutex};
use aiden_thread::Wake;
#[cfg(native)]
use aiden_thread::{Builder, Qos};
use aiden_ui::Document;
use web_time::Instant;

/// Longest slice of one task before its results are published (ms).
pub const SLICE_MS: f64 = 4.0;

/// Resumable background work (see the module docs).
pub trait Task: Send + 'static {
	/// One result (a batch of measured lines, a batch of matches).
	type Out: Send + 'static;

	/// Works until done (returns true) or until `budget` is over (returns
	/// false; it is called again later), pushing results to `out`.
	fn run(&mut self, budget: &Budget, out: &mut Vec<Self::Out>) -> bool;
}

/// When a slice of a [`Task`] should stop.
pub struct Budget {
	/// The slice's end.
	until:  Instant,
	/// The task's handle was dropped.
	cancel: Arc<AtomicBool>,
}

impl Budget {
	/// A budget of [`SLICE_MS`] from now.
	fn slice(cancel: Arc<AtomicBool>) -> Self {
		let slice = std::time::Duration::from_micros((SLICE_MS * 1000.0) as u64);
		Self { until: Instant::now() + slice, cancel }
	}

	/// Whether the slice is over (time is up, or the task was canceled).
	/// Cheap enough to call per line.
	pub fn over(&self) -> bool {
		self.cancel.load(Ordering::Relaxed) || Instant::now() >= self.until
	}

	/// Whether the task was canceled.
	pub fn canceled(&self) -> bool {
		self.cancel.load(Ordering::Relaxed)
	}
}

/// The view's end of a running task: its results, and cancellation on drop.
pub struct Handle<O> {
	/// Results as they are published.
	rx:     Receiver<O>,
	/// Set on drop.
	cancel: Arc<AtomicBool>,
	/// Set when the task finished.
	done:   Arc<AtomicBool>,
}

impl<O> Handle<O> {
	/// Hands every result published so far to `f`; true when the task has
	/// finished and `f` saw its last result.
	pub fn drain(&self, mut f: impl FnMut(O)) -> bool {
		// Results are sent before `done` is set: reading it first means a
		// true value guarantees the drain below sees everything.
		let done = self.done.load(Ordering::Acquire);
		while let Ok(out) = self.rx.try_recv() {
			f(out);
		}
		done
	}
}

impl<O> Drop for Handle<O> {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

/// A queued task with its channel, type-erased.
trait Job: Send {
	/// Runs one slice; true when the job is over (finished or canceled).
	fn slice(&mut self) -> bool;
}

/// A [`Task`] with its result channel and wake-up.
struct Queued<T: Task> {
	/// The work.
	task:   T,
	/// Scratch for one slice's results.
	out:    Vec<T::Out>,
	/// Where results go.
	tx:     Sender<T::Out>,
	/// Set when the handle drops.
	cancel: Arc<AtomicBool>,
	/// Set when the task finishes.
	done:   Arc<AtomicBool>,
	/// Wakes the window after results land.
	wake:   Wake,
}

impl<T: Task> Job for Queued<T> {
	fn slice(&mut self) -> bool {
		if self.cancel.load(Ordering::Relaxed) {
			return true;
		}
		let span = tracing::trace_span!("work_slice", task = std::any::type_name::<T>()).entered();
		let budget = Budget::slice(Arc::clone(&self.cancel));
		let finished = self.task.run(&budget, &mut self.out);
		let published = !self.out.is_empty();
		drop(span);
		for out in self.out.drain(..) {
			if self.tx.send(out).is_err() {
				return true;
			}
		}
		if finished {
			self.done.store(true, Ordering::Release);
		}
		if published || finished {
			self.wake.wake();
		}
		finished || budget.canceled()
	}
}

/// Queues `task`; `wake` is called whenever results land.
pub fn spawn<T: Task>(task: T, wake: Wake) -> Handle<T::Out> {
	tracing::trace!(task = std::any::type_name::<T>(), "task queued");
	let (tx, rx) = flume::unbounded();
	let cancel = Arc::new(AtomicBool::new(false));
	let done = Arc::new(AtomicBool::new(false));
	let job = Queued {
		task,
		out: Vec::new(),
		tx,
		cancel: Arc::clone(&cancel),
		done: Arc::clone(&done),
		wake,
	};
	queue(job);
	Handle { rx, cancel, done }
}

// ---------------------------------------------------------------- native

/// Dedicated background workers taking queued slices. Two threads let a
/// longer non-yielding task (such as image decoding) run without stalling
/// short 4 ms slices (wrap measurement, search counts), while idle workers
/// park on [`WAKE`] without spinning.
#[cfg(native)]
const WORKERS: usize = 2;

/// Process-wide queue and worker-pool state.
#[cfg(native)]
struct WorkQueue {
	/// Queued jobs, front first.
	jobs:    VecDeque<Box<dyn Job>>,
	/// Number of workers spawned so far (up to [`WORKERS`]).
	workers: usize,
	/// Number of workers currently running a slice.
	busy:    usize,
}

/// Shared queue of resumable jobs.
#[cfg(native)]
static QUEUE: Mutex<WorkQueue> =
	Mutex::new(WorkQueue { jobs: VecDeque::new(), workers: 0, busy: 0 });

/// Parks idle workers until a job is queued.
#[cfg(native)]
static WAKE: Condvar = Condvar::new();

/// Wakes a parked worker or reserves a new worker slot when queued work
/// exceeds idle workers.
#[cfg(native)]
fn wake_or_spawn(q: &mut WorkQueue) -> Option<usize> {
	let idle = q.workers.saturating_sub(q.busy);
	if q.jobs.len() > idle && q.workers < WORKERS {
		let id = q.workers;
		q.workers += 1;
		return Some(id);
	}
	if !q.jobs.is_empty() && idle > 0 {
		WAKE.notify_one();
	}
	None
}

/// Spawns worker `id` when `wake_or_spawn` reserved a slot, rolling back on
/// failure.
#[cfg(native)]
fn maybe_spawn(id: Option<usize>) {
	let Some(id) = id else {
		return;
	};
	let name = format!("code-work-{id}");
	if let Err(error) = Builder::new(name, Qos::User).spawn(worker_loop) {
		tracing::error!(%error, worker = id, "cannot start code worker");
		let mut q = QUEUE.lock();
		q.workers = q.workers.saturating_sub(1);
		if !q.jobs.is_empty() && q.workers > q.busy {
			WAKE.notify_one();
		}
	}
}

/// Queues a job at the back and wakes or lazily starts a worker.
#[cfg(native)]
fn queue(job: impl Job + 'static) {
	let spawn_id = {
		let mut q = QUEUE.lock();
		q.jobs.push_back(Box::new(job));
		wake_or_spawn(&mut q)
	};
	maybe_spawn(spawn_id);
}

/// Worker loop: runs the front job one slice, requeuing unfinished jobs at
/// the back for round-robin fairness, and parks when the queue is empty.
#[cfg(native)]
fn worker_loop() {
	let mut q = QUEUE.lock();
	loop {
		let Some(mut job) = q.jobs.pop_front() else {
			WAKE.wait(&mut q);
			continue;
		};
		q.busy += 1;
		let spawn_id = wake_or_spawn(&mut q);
		drop(q);
		maybe_spawn(spawn_id);

		let over = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.slice())) {
			Ok(over) => over,
			Err(payload) => {
				let message = payload
					.downcast_ref::<&str>()
					.copied()
					.or_else(|| payload.downcast_ref::<String>().map(String::as_str))
					.unwrap_or("non-string payload");
				tracing::error!(message, "code work job panicked");
				true
			},
		};

		q = QUEUE.lock();
		q.busy -= 1;
		if !over {
			q.jobs.push_back(job);
		}
	}
}

/// Keeps cooperative work going on targets without threads; nothing to do
/// natively (dedicated workers run on their own).
#[cfg(native)]
pub const fn drive(_doc: &mut Document) {}

// ---------------------------------------------------------------- wasm32

#[cfg(wasm)]
thread_local! {
	/// Queued jobs, front first.
	static JOBS: RefCell<VecDeque<Box<dyn Job>>> = const { RefCell::new(VecDeque::new()) };
	/// A pump is scheduled with `ui.after_for(root, 0)`.
	static SCHEDULED: Cell<bool> = const { Cell::new(false) };
}

/// Queues a job.
#[cfg(wasm)]
fn queue(job: impl Job + 'static) {
	JOBS.with(|jobs| jobs.borrow_mut().push_back(Box::new(job)));
}

/// Runs the front job for one slice; true while jobs remain.
#[cfg(wasm)]
fn pump() -> bool {
	let Some(mut job) = JOBS.with(|jobs| jobs.borrow_mut().pop_front()) else {
		return false;
	};
	let over = job.slice();
	JOBS.with(|jobs| {
		let mut jobs = jobs.borrow_mut();
		if !over {
			jobs.push_back(job);
		}
		!jobs.is_empty()
	})
}

/// Schedules one cooperative slice with `doc.after_for` while jobs are
/// queued, each slice scheduling the next.
#[cfg(wasm)]
pub fn drive(doc: &mut Document) {
	if SCHEDULED.with(Cell::get) || JOBS.with(|jobs| jobs.borrow().is_empty()) {
		return;
	}
	SCHEDULED.with(|s| s.set(true));
	let root = doc.root();
	doc.after_for(root, 0.0, |doc| {
		SCHEDULED.with(|s| s.set(false));
		if pump() {
			drive(doc);
		}
	});
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use super::*;

	/// Counts to `to` in slices, publishing each slice's last number.
	struct Count {
		at: u64,
		to: u64,
	}

	impl Task for Count {
		type Out = u64;

		fn run(&mut self, budget: &Budget, out: &mut Vec<u64>) -> bool {
			while self.at < self.to {
				self.at += 1;
				if self.at.is_multiple_of(1024) && budget.over() {
					out.push(self.at);
					return false;
				}
			}
			out.push(self.at);
			true
		}
	}

	fn nowake() -> Wake {
		Wake::Noop
	}

	#[test]
	fn results_stream_and_the_task_finishes() {
		let handle = spawn(Count { at: 0, to: 50_000_000 }, nowake());
		let mut last = 0;
		let start = Instant::now();
		while !handle.drain(|n| {
			assert!(n > last, "results arrive in order");
			last = n;
		}) {
			assert!(start.elapsed() < Duration::from_secs(30));
			std::thread::sleep(Duration::from_millis(1));
		}
		assert_eq!(last, 50_000_000);
	}

	#[test]
	fn dropping_the_handle_cancels_within_a_slice() {
		let handle = spawn(Count { at: 0, to: u64::MAX }, nowake());
		std::thread::sleep(Duration::from_millis(20));
		let cancel = Arc::clone(&handle.cancel);
		drop(handle);
		assert!(cancel.load(Ordering::Relaxed));
		// A second task still runs: the canceled one left the queue.
		let next = spawn(Count { at: 0, to: 10 }, nowake());
		let start = Instant::now();
		while !next.drain(|_| {}) {
			assert!(start.elapsed() < Duration::from_secs(5), "queue unblocked");
			std::thread::sleep(Duration::from_millis(1));
		}
	}
}
