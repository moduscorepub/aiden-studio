//! The background sampler thread.

use std::{
	io,
	sync::Arc,
	thread::JoinHandle,
	time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex};
use aiden_thread::{Builder, Qos, Wake};

use crate::{Sampler, Snapshot};

/// Background sampler thread: samples at once, then every `interval`, keeps the
/// latest snapshot and calls `wake` after each one. Dropping it stops the
/// thread promptly.
///
/// Over the synthetic table ([`crate::synthetic`]) it samples at once and
/// then only on [`Monitor::refresh`].
pub struct Monitor {
	shared: Arc<Shared>,
	thread: Option<JoinHandle<()>>,
}

/// State the thread and the handle share.
struct Shared {
	control: Mutex<Control>,
	changed: Condvar,
	latest:  Mutex<Option<Arc<Snapshot>>>,
}

/// What the handle asks of the thread.
struct Control {
	interval: Duration,
	paused:   bool,
	/// Sample now, then resume the interval.
	refresh:  bool,
	stop:     bool,
}

impl Monitor {
	/// Starts the sampler thread.
	///
	/// # Errors
	///
	/// The OS refused the thread (out of memory or thread slots).
	pub fn start(interval: Duration, wake: Wake) -> io::Result<Self> {
		let shared = Arc::new(Shared {
			control: Mutex::new(Control { interval, paused: false, refresh: false, stop: false }),
			changed: Condvar::new(),
			latest:  Mutex::new(None),
		});
		let thread = Builder::new("procs", Qos::User).spawn({
			let shared = shared.clone();
			move || run(&shared, &wake)
		})?;
		Ok(Self { shared, thread: Some(thread) })
	}

	/// Cancels monitoring without joining an in-flight OS sample on the caller's
	/// thread. Its private mailbox can never be observed by a later monitor.
	/// Dropping normally still waits for the thread (daemon shutdown).
	pub fn cancel(mut self) {
		drop(self.thread.take());
		// Drop signals stop and releases the final caller's mailbox reference.
	}

	/// The latest snapshot, `None` before the first one landed.
	pub fn latest(&self) -> Option<Arc<Snapshot>> {
		self.shared.latest.lock().clone()
	}

	/// Samples every `interval` from now on (measured from the previous sample).
	pub fn set_interval(&self, interval: Duration) {
		self.shared.control.lock().interval = interval;
		self.shared.changed.notify_one();
	}

	/// Pauses or resumes sampling; while paused the latest snapshot stays.
	pub fn set_paused(&self, paused: bool) {
		self.shared.control.lock().paused = paused;
		self.shared.changed.notify_one();
	}

	/// Samples now, also while paused.
	pub fn refresh(&self) {
		self.shared.control.lock().refresh = true;
		self.shared.changed.notify_one();
	}
}

impl Drop for Monitor {
	fn drop(&mut self) {
		self.shared.control.lock().stop = true;
		self.shared.changed.notify_one();
		if self
			.thread
			.take()
			.is_some_and(|thread| thread.join().is_ok())
		{
			tracing::debug!("sampler thread done");
		}
	}
}

impl std::fmt::Debug for Monitor {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let c = self.shared.control.lock();
		f.debug_struct("Monitor")
			.field("interval", &c.interval)
			.field("paused", &c.paused)
			.finish()
	}
}

fn publish(shared: &Shared, wake: &Wake, snapshot: Arc<Snapshot>) -> bool {
	// Retirement and publication have an order. Never call an arbitrary wake
	// under the control lock; the wake schedules work, it doesn't carry a
	// sample.
	{
		let control = shared.control.lock();
		if control.stop {
			return false;
		}
		*shared.latest.lock() = Some(snapshot);
	}
	wake.wake();
	true
}

/// The thread: sample, publish, wait for the next turn or a stop.
fn run(shared: &Shared, wake: &Wake) {
	tracing::debug!("sampler thread started");
	// `None`: the synthetic table, numbered by `seq`.
	let mut sampler = (!crate::synthetic()).then(Sampler::new);
	let mut seq = 0;
	loop {
		if shared.control.lock().stop {
			return;
		}
		let at = Instant::now();
		let snapshot = Arc::new(sampler.as_mut().map_or_else(
			|| {
				seq += 1;
				crate::synthetic::snapshot(seq)
			},
			Sampler::sample,
		));
		if !publish(shared, wake, snapshot) {
			return;
		}

		let mut c = shared.control.lock();
		loop {
			if c.stop {
				return;
			}
			if c.refresh {
				c.refresh = false;
				break;
			}
			if c.paused {
				shared.changed.wait(&mut c);
				continue;
			}
			let Some(due) = at.checked_add(c.interval).filter(|_| sampler.is_some()) else {
				shared.changed.wait(&mut c);
				continue;
			};
			if Instant::now() >= due {
				break;
			}
			shared.changed.wait_until(&mut c, due);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn retirement_does_not_join_or_publish_an_in_flight_sample() {
		let shared = Arc::new(Shared {
			control: Mutex::new(Control {
				interval: Duration::from_secs(60),
				paused:   false,
				refresh:  false,
				stop:     false,
			}),
			changed: Condvar::new(),
			latest:  Mutex::new(None),
		});
		let (resume, gate) = flume::unbounded();
		let worker = shared.clone();
		let (finished, done) = flume::unbounded();
		let thread = Builder::new("procs-test", Qos::User)
			.spawn(move || {
				gate
					.recv_timeout(Duration::from_secs(2))
					.expect("cancel returns before sample completes");
				let emitted = publish(
					&worker,
					&Wake::new(|| panic!("retired sample woke a window")),
					Arc::new(crate::synthetic::snapshot(1)),
				);
				finished.send(emitted).unwrap();
			})
			.unwrap();
		Monitor { shared: shared.clone(), thread: Some(thread) }.cancel();
		resume.send(()).unwrap();
		assert!(!done.recv_timeout(Duration::from_secs(2)).unwrap());
		assert!(shared.latest.lock().is_none());
	}

	/// Waits until `monitor`'s latest snapshot has a seq of at least `seq`.
	fn until(monitor: &Monitor, seq: u64) -> Arc<Snapshot> {
		let end = Instant::now() + Duration::from_secs(10);
		loop {
			if let Some(s) = monitor.latest().filter(|s| s.seq >= seq) {
				return s;
			}
			assert!(Instant::now() < end, "no snapshot {seq}");
			std::thread::sleep(Duration::from_millis(5));
		}
	}

	/// Driven by the wakes, not by polling for each sample: a sample slower
	/// than the interval (a /proc walk on a loaded Linux runner) is followed
	/// at once by the next, which can replace it between two polls.
	#[test]
	fn samples_repeatedly_and_wakes() {
		// Unbounded: every wake is counted, none coalesced.
		let (woke, wakes) = flume::unbounded();
		let monitor = Monitor::start(Duration::from_millis(20), Wake::Channel(woke)).unwrap();
		for n in 1..=2 {
			wakes
				.recv_timeout(Duration::from_secs(10))
				.expect("a wake after each sample");
			// The nth wake follows the nth publication.
			assert!(monitor.latest().is_some_and(|s| s.seq >= n), "wake {n} before its sample");
		}
	}

	#[test]
	fn paused_holds_until_refresh() {
		let monitor = Monitor::start(Duration::from_millis(10), Wake::Noop).unwrap();
		until(&monitor, 1);
		monitor.set_paused(true);
		let held = monitor.latest().unwrap().seq;
		std::thread::sleep(Duration::from_millis(100));
		// At most one sample was already under way when the pause landed.
		let paused = monitor.latest().unwrap().seq;
		assert!(paused <= held + 1);
		monitor.refresh();
		until(&monitor, paused + 1);
	}
}
