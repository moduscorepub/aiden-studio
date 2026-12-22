//! The clock plugin timers read.
//!
//! `aiden.timer`, `aiden.sleep`, `aiden.now` and the coalescing of host lens
//! views run on a VM's [`Clock`] ([`crate::vm::Setup::clock`]): real time in
//! windows and daemons; in a headless session, the session's virtual time,
//! which only the session moves ([`Clock::set`]), so a scenario's `wait`
//! fires the plugins' timers at the same virtual moment in every run. Handler
//! budgets, and the pauses of hooks that ran over them, stay on real time.
//!
//! On a manual clock each host worker joins ([`Clock::join`]) and publishes
//! when its earliest timer is due ([`Member::publish`]). Moving the clock
//! wakes the workers it made due, and [`Clock::behind`] holds until they ran
//! everything due, which the session waits for before it draws on.

use std::{
	sync::{Arc, LazyLock},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::Wake;

/// Where VMs read the time for their timers: the system's ([`Clock::default`])
/// or a manual clock ([`Clock::manual`]). Clones share it.
#[derive(Clone, Default)]
pub struct Clock(Option<Arc<Manual>>);

/// A manual clock.
struct Manual {
	/// The instant its time 0 stands for.
	origin: Instant,
	/// Its time and members.
	state:  Mutex<State>,
}

/// What a manual clock's lock guards.
#[derive(Default)]
struct State {
	/// Its time, since `origin`.
	now:     Duration,
	/// The last member id handed out.
	last_id: u64,
	/// Its members.
	members: Vec<Slot>,
}

/// A member of a manual clock.
struct Slot {
	/// Its id.
	id:   u64,
	/// When its earliest timer is due, as it last published.
	due:  Option<Instant>,
	/// Wakes it.
	wake: Wake,
}

impl std::fmt::Debug for Clock {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(if self.is_manual() {
			"Clock::manual"
		} else {
			"Clock::real"
		})
	}
}

impl Clock {
	/// A clock that stands at 0 until [`Clock::set`] moves it.
	#[must_use]
	pub fn manual() -> Self {
		Self(Some(Arc::new(Manual { origin: Instant::now(), state: Mutex::default() })))
	}

	/// Whether it is a manual clock.
	#[must_use]
	pub const fn is_manual(&self) -> bool {
		self.0.is_some()
	}

	/// The current instant: the system's, or a manual clock's origin plus its
	/// time.
	#[must_use]
	pub fn now(&self) -> Instant {
		match &self.0 {
			None => Instant::now(),
			Some(m) => m.origin + m.state.lock().now,
		}
	}

	/// Milliseconds on this clock (`aiden.now`): since the process first read
	/// it on real time, since its start on a manual clock.
	#[must_use]
	pub fn ms(&self) -> f64 {
		static START: LazyLock<Instant> = LazyLock::new(Instant::now);
		match &self.0 {
			None => START.elapsed().as_secs_f64() * 1000.0,
			Some(m) => m.state.lock().now.as_secs_f64() * 1000.0,
		}
	}

	/// Where something that happened at real instant `at` (a process ending
	/// on another thread) falls on this clock: `at` on real time; on a manual
	/// clock its current time, when the VM takes it in.
	#[must_use]
	pub fn stamp(&self, at: Instant) -> Instant {
		if self.is_manual() { self.now() } else { at }
	}

	/// How long to wait in real time for `at` on this clock: until then on
	/// real time; on a manual clock nothing once it is there, else `None`
	/// (the clock wakes its members when it gets there).
	#[must_use]
	pub fn wait(&self, at: Instant) -> Option<Duration> {
		match &self.0 {
			None => Some(at.saturating_duration_since(Instant::now())),
			Some(_) => (at <= self.now()).then_some(Duration::ZERO),
		}
	}

	/// Moves a manual clock to `ms` milliseconds after its start (never
	/// back) and wakes every member due by then; true when one was. Nothing
	/// on real time.
	pub fn set(&self, ms: f64) -> bool {
		let Some(m) = &self.0 else {
			return false;
		};
		let Ok(to) = Duration::try_from_secs_f64(ms.max(0.0) / 1000.0) else {
			return false;
		};
		let due: Vec<Wake> = {
			let mut state = m.state.lock();
			state.now = state.now.max(to);
			let now = m.origin + state.now;
			state
				.members
				.iter()
				.filter(|s| s.due.is_some_and(|due| due <= now))
				.map(|s| s.wake.clone())
				.collect()
		};
		for wake in &due {
			wake.wake();
		}
		!due.is_empty()
	}

	/// Whether a member of a manual clock has timers due that it did not run
	/// yet.
	#[must_use]
	pub fn behind(&self) -> bool {
		self.0.as_ref().is_some_and(|m| {
			let state = m.state.lock();
			let now = m.origin + state.now;
			state
				.members
				.iter()
				.any(|s| s.due.is_some_and(|due| due <= now))
		})
	}

	/// When the earliest timer of a manual clock's members is due, in
	/// milliseconds since its start; `None` without one, or on real time.
	#[must_use]
	pub fn next_due_ms(&self) -> Option<f64> {
		let m = self.0.as_ref()?;
		let state = m.state.lock();
		state
			.members
			.iter()
			.filter_map(|s| s.due)
			.min()
			.map(|due| due.saturating_duration_since(m.origin).as_secs_f64() * 1000.0)
	}

	/// Joins a host worker, which `wake` wakes when the clock reaches its
	/// earliest timer; only a manual clock keeps track of it.
	#[must_use]
	pub fn join(&self, wake: Wake) -> Member {
		let id = self.0.as_ref().map_or(0, |m| {
			let mut state = m.state.lock();
			state.last_id += 1;
			let id = state.last_id;
			state.members.push(Slot { id, due: None, wake });
			id
		});
		Member { clock: self.clone(), id }
	}
}

/// A host worker on a clock ([`Clock::join`]); it leaves when dropped.
pub struct Member {
	/// The clock.
	clock: Clock,
	/// Its id there.
	id:    u64,
}

impl Member {
	/// Tells a manual clock when the member's earliest timer is due (`None`:
	/// it has none). True when that came earlier, or the member caught up
	/// with the clock (it was due and is not anymore): the clock's owner
	/// should look again ([`Clock::behind`], [`Clock::next_due_ms`]). Always
	/// false on real time.
	pub fn publish(&self, due: Option<Instant>) -> bool {
		let Some(m) = &self.clock.0 else {
			return false;
		};
		let mut state = m.state.lock();
		let now = m.origin + state.now;
		let Some(slot) = state.members.iter_mut().find(|s| s.id == self.id) else {
			return false;
		};
		let was = std::mem::replace(&mut slot.due, due);
		let caught_up = was.is_some_and(|at| at <= now) && due.is_none_or(|at| at > now);
		let earlier = due.is_some_and(|at| was.is_none_or(|was| at < was));
		caught_up || earlier
	}
}

impl Drop for Member {
	fn drop(&mut self) {
		if let Some(m) = &self.clock.0 {
			m.state.lock().members.retain(|s| s.id != self.id);
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use super::*;

	/// A manual clock wakes a member only once it reaches the member's
	/// deadline, stays behind until the member publishes past it, and says
	/// when the next deadline is.
	#[test]
	fn a_manual_clock_wakes_members_it_makes_due_until_they_catch_up() {
		let clock = Clock::manual();
		let wakes = Arc::new(AtomicUsize::new(0));
		let counter = Arc::clone(&wakes);
		let member = clock.join(Wake::new(move || {
			counter.fetch_add(1, Ordering::SeqCst);
		}));
		let at = |ms: u64| clock.now() + Duration::from_millis(ms);
		assert!(member.publish(Some(at(100))), "a first deadline is news");
		assert_eq!(clock.next_due_ms(), Some(100.0));
		assert!(!clock.set(99.0), "not due yet");
		assert!(!clock.behind());
		assert_eq!(wakes.load(Ordering::SeqCst), 0);

		assert!(clock.set(100.0), "due now");
		assert!(clock.behind(), "until the member ran it");
		assert_eq!(wakes.load(Ordering::SeqCst), 1);
		assert_eq!(clock.ms(), 100.0);

		assert!(member.publish(Some(at(400))), "caught up");
		assert!(!clock.behind());
		assert_eq!(clock.next_due_ms(), Some(500.0));
		assert!(!clock.set(50.0), "never back, nothing due");
		assert_eq!(clock.ms(), 100.0);
		assert!(!member.publish(Some(at(450))), "later is no news");
		drop(member);
		assert_eq!(clock.next_due_ms(), None, "a member that left has no deadline");
	}

	/// Real time keeps no members and never stands still.
	#[test]
	fn real_time_ignores_set_and_members() {
		let clock = Clock::default();
		let member = clock.join(Wake::Noop);
		assert!(!member.publish(Some(Instant::now())));
		assert!(!clock.set(1e9));
		assert!(!clock.behind());
		assert_eq!(clock.next_due_ms(), None);
		let at = Instant::now();
		assert_eq!(clock.stamp(at), at);
	}
}
