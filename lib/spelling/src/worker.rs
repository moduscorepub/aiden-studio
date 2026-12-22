//! The worker thread of a window's spell checking.

use std::{
	ops::Range,
	sync::Arc,
	time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex, MutexGuard};
use aiden_thread::{Builder, Qos, Wake};
use aiden_ui::{NodeId, SpellChecker, SpellRequest};

/// How long a field's text must stay unchanged before it is checked.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// A finished check.
pub struct Done {
	/// The text field.
	pub(crate) field:      NodeId,
	/// The text generation checked.
	pub(crate) generation: u64,
	/// Its misspelled ranges.
	pub(crate) ranges:     Vec<Range<usize>>,
}

/// A queued check.
struct Job {
	/// What to check.
	request: SpellRequest,
	/// With what.
	checker: Arc<dyn SpellChecker>,
	/// Not before.
	due:     Instant,
}

/// State shared with the thread.
#[derive(Default)]
struct Queue {
	/// Queued checks, at most one per field.
	jobs: Vec<Job>,
	/// Finished checks, awaiting the UI thread.
	done: Vec<Done>,
	/// The window went away.
	stop: bool,
}

/// The queue and its signal.
#[derive(Default)]
struct Shared {
	/// The queue.
	queue:  Mutex<Queue>,
	/// Signals new jobs and `stop`.
	signal: Condvar,
}

/// A spell-checking thread for one window; it ends when this drops.
pub struct Worker {
	/// State shared with the thread.
	shared: Arc<Shared>,
}

impl Worker {
	/// Starts the thread, which calls `wake` after every finished check.
	pub(crate) fn start(wake: Wake) -> Self {
		let shared = Arc::new(Shared::default());
		let thread = Arc::clone(&shared);
		let spawned = Builder::new("aiden-spelling", Qos::User).spawn(move || run(&thread, &wake));
		if let Err(err) = spawned {
			tracing::error!(error = %err, "cannot start the spelling thread");
		}
		Self { shared }
	}

	/// Queues `request`, replacing the field's queued one, due after the
	/// debounce.
	pub(crate) fn submit(&self, request: SpellRequest, checker: Arc<dyn SpellChecker>) {
		let due = Instant::now() + DEBOUNCE;
		let mut queue = self.shared.queue.lock();
		let job = Job { request, checker, due };
		match queue
			.jobs
			.iter_mut()
			.find(|j| j.request.field == job.request.field)
		{
			Some(queued) => *queued = job,
			None => queue.jobs.push(job),
		}
		drop(queue);
		self.shared.signal.notify_one();
	}

	/// The checks finished since the last call.
	pub(crate) fn take_done(&self) -> Vec<Done> {
		std::mem::take(&mut self.shared.queue.lock().done)
	}
}

impl Drop for Worker {
	fn drop(&mut self) {
		self.shared.queue.lock().stop = true;
		self.shared.signal.notify_one();
	}
}

/// The thread: runs due jobs, earliest first, until stopped.
fn run(shared: &Shared, wake: &Wake) {
	let mut queue = shared.queue.lock();
	loop {
		if queue.stop {
			return;
		}
		let next = queue
			.jobs
			.iter()
			.enumerate()
			.min_by_key(|(_, job)| job.due)
			.map(|(i, job)| (i, job.due));
		match next {
			None => shared.signal.wait(&mut queue),
			Some((_, due)) if due > Instant::now() => {
				shared.signal.wait_until(&mut queue, due);
			},
			Some((i, _)) => {
				let job = queue.jobs.swap_remove(i);
				let ranges = MutexGuard::unlocked(&mut queue, || {
					let _span =
						tracing::trace_span!("spell_check", bytes = job.request.text.len()).entered();
					job.checker.check(&job.request.text)
				});
				queue.done.push(Done {
					field: job.request.field,
					generation: job.request.generation,
					ranges,
				});
				MutexGuard::unlocked(&mut queue, || wake.wake());
			},
		}
	}
}
