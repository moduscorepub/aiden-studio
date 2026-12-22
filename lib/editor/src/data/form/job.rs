//! One-shot background work for the form and the lockfile explorer: a
//! closure run off the UI thread (blocking reads and fetches), its answer
//! sent back and the window woken.

use aiden_thread::Wake;

/// A running job's answer, once it is in.
pub struct Job<T> {
	/// Where the answer arrives.
	rx: flume::Receiver<T>,
}

/// What [`Job::poll`] found.
pub enum Poll<T> {
	/// Still running.
	Pending,
	/// Done: its answer (`None`: it never answered, its thread was refused
	/// or it panicked).
	Done(Option<T>),
}

impl<T: Send + 'static> Job<T> {
	/// Runs `f` off the UI thread (inline where there are no threads), then
	/// wakes the window with `wake`.
	pub fn spawn(wake: &Wake, f: impl FnOnce() -> T + Send + 'static) -> Self {
		let (tx, rx) = flume::bounded(1);
		let wake = wake.clone();
		let run = move || {
			let _ = tx.send(f());
			wake.wake();
		};
		#[cfg(native)]
		if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::Utility, run) {
			tracing::warn!(%error, "data job not started");
		}
		#[cfg(not(native))]
		run();
		Self { rx }
	}

	/// The answer, if it is in.
	pub fn poll(&self) -> Poll<T> {
		match self.rx.try_recv() {
			Ok(out) => Poll::Done(Some(out)),
			Err(flume::TryRecvError::Empty) => Poll::Pending,
			Err(flume::TryRecvError::Disconnected) => Poll::Done(None),
		}
	}
}
