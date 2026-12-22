//! What the producer of a stream (a spawned child's reader on the I/O
//! runtime, a streamed request's thread) handed its VM and the VM has not
//! taken yet: at most [`BACKLOG`]. Past it the producer waits, so the
//! child blocks on its pipe or the request stops reading, until the VM
//! takes what waits: each piece holds its share ([`Held`]) until dropped.

use std::sync::Arc;

use parking_lot::{Condvar, Mutex};

/// Most of one stream waiting for its VM.
pub(super) const BACKLOG: usize = 16 << 20;

/// What each piece counts against [`BACKLOG`] besides its bytes: the call
/// it becomes, so a flood of empty pieces is bounded too.
pub(super) const PIECE: usize = 64;

/// One stream's backlog.
#[derive(Default)]
pub(super) struct Backlog {
	/// What waits: its bytes and [`PIECE`] per piece.
	held:      Mutex<usize>,
	/// Wakes producers on the I/O runtime when some was taken.
	freed:     tokio::sync::Notify,
	/// Wakes producers on threads of their own when some was taken, or
	/// they should look at their stop.
	freed_now: Condvar,
}

impl Backlog {
	/// Whether `cost` more fits beside `held`: anything fits when nothing
	/// waits.
	const fn fits(held: usize, cost: usize) -> bool {
		held == 0 || held + cost <= BACKLOG
	}

	/// Waits until `cost` more fits, and holds it.
	#[cfg(hosts)]
	pub(super) async fn reserve(self: &Arc<Self>, cost: usize) -> Held {
		loop {
			// Registered before the check: a release after it still wakes.
			let freed = self.freed.notified();
			{
				let mut held = self.held.lock();
				if Self::fits(*held, cost) {
					*held += cost;
					return Held { backlog: Arc::clone(self), cost };
				}
			}
			freed.await;
		}
	}

	/// Blocks until `cost` more fits, and holds it; `None` once `stopped`
	/// says so (asked again at every [`Backlog::wake`]).
	pub(super) fn reserve_blocking(
		self: &Arc<Self>,
		cost: usize,
		stopped: impl Fn() -> bool,
	) -> Option<Held> {
		let mut held = self.held.lock();
		loop {
			if stopped() {
				return None;
			}
			if Self::fits(*held, cost) {
				*held += cost;
				return Some(Held { backlog: Arc::clone(self), cost });
			}
			self.freed_now.wait(&mut held);
		}
	}

	/// Wakes a producer blocked in [`Backlog::reserve_blocking`] to ask its
	/// stop again; call it after setting the stop.
	pub(super) fn wake(&self) {
		// Taken once: a producer between its check and its wait is waiting
		// by now.
		drop(self.held.lock());
		self.freed_now.notify_all();
	}
}

/// A piece's share of its stream's backlog, given back when dropped: the
/// VM took the piece, or dropped it with the VM.
pub(super) struct Held {
	/// The backlog.
	backlog: Arc<Backlog>,
	/// What the piece counts.
	cost:    usize,
}

impl Drop for Held {
	fn drop(&mut self) {
		*self.backlog.held.lock() -= self.cost;
		self.backlog.freed.notify_waiters();
		self.backlog.freed_now.notify_all();
	}
}
