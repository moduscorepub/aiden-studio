//! Large data files opened in two steps: the leading rows at once, the
//! whole file on a thread of its own, so a block shows the columns and the
//! first rows while the rest is read.
//!
//! A format that can open on part of a file gives
//! [`crate::format::TableFormat`] an [`OpenHead`].
//! [`crate::sqlite::conn::Conn::open`] makes the [`Head`] its table and
//! hands the rest to a [`Loading`], whose wake asks the connection's owner
//! to report how far it got ([`crate::sqlite::conn::Conn::load_progress`])
//! and, once read, to put the whole file in place
//! ([`crate::sqlite::conn::Conn::finish_loading`]).

use std::{
	path::Path,
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos, Wake};

use super::{Error, Table};

/// How often a read reports how far it got, at most.
const REPORT_EVERY: Duration = Duration::from_millis(50);

/// Reads the whole file, reporting to and stopping at its [`Reading`].
pub type Rest = Box<dyn FnOnce(&Reading) -> Result<Arc<dyn Table>, Error> + Send>;

/// A file opened on its leading rows.
pub struct Head {
	/// The rows read so far, as a table: the whole file when `rest` is
	/// `None`.
	pub table: Arc<dyn Table>,
	/// What reads the whole file, when `table` holds only its start.
	pub rest:  Option<Rest>,
}

/// Opens the file at `path` on about its first `bytes` (whole when it is
/// no longer).
pub type OpenHead = fn(&Path, u64) -> Result<Head, Error>;

/// What a read shares with whoever started it: whether to stop, and how far
/// it got, in units of the format's choosing (CSV: bytes read per pass).
#[derive(Default)]
pub struct Reading {
	stop:     AtomicBool,
	done:     AtomicU64,
	total:    AtomicU64,
	/// The permille last reported, and when.
	reported: Mutex<(u64, Option<Instant>)>,
	/// Fires when the permille moved ([`REPORT_EVERY`] apart at most).
	wake:     Wake,
}

impl Reading {
	/// Tells the read to stop.
	pub fn stop(&self) {
		self.stop.store(true, Ordering::Relaxed);
	}

	/// Whether the read should stop, with [`Error::Interrupted`].
	pub fn stopped(&self) -> bool {
		self.stop.load(Ordering::Relaxed)
	}

	/// Sets how many units the whole read takes.
	pub fn total(&self, units: u64) {
		self.total.store(units, Ordering::Relaxed);
	}

	/// Counts `units` more done, waking the starter when the permille moved
	/// and the last report is [`REPORT_EVERY`] old.
	pub fn advance(&self, units: u64) {
		let done = self.done.fetch_add(units, Ordering::Relaxed) + units;
		let total = self.total.load(Ordering::Relaxed);
		if total == 0 {
			return;
		}
		let permille =
			u64::try_from(u128::from(done.min(total)) * 1000 / u128::from(total)).unwrap_or(1000);
		let mut reported = self.reported.lock();
		let now = Instant::now();
		if permille > reported.0 && reported.1.is_none_or(|at| now - at >= REPORT_EVERY) {
			*reported = (permille, Some(now));
			drop(reported);
			self.wake.wake();
		}
	}

	/// Units done and in all.
	pub fn progress(&self) -> (u64, u64) {
		let total = self.total.load(Ordering::Relaxed);
		(self.done.load(Ordering::Relaxed).min(total), total)
	}
}

/// A file being read whole on its own thread; dropping it stops the read.
pub struct Loading {
	done:    flume::Receiver<Result<Arc<dyn Table>, Error>>,
	reading: Arc<Reading>,
}

impl Loading {
	/// Starts `rest`; `wake` fires as it gets on and once it ended, read or
	/// not.
	pub fn spawn(rest: Rest, wake: Wake) -> Self {
		let (tx, done) = flume::bounded(1);
		let reading = Arc::new(Reading { wake: wake.clone(), ..Reading::default() });
		let shared = Arc::clone(&reading);
		// A dedicated thread: it blocks on the file. The user waits on the
		// row count and on queries that need every row.
		let spawned = Builder::new("table-load", Qos::User).spawn(move || {
			let _span = tracing::debug_span!("table_load").entered();
			let result = rest(&shared);
			if let Err(error) = &result
				&& !matches!(error, Error::Interrupted)
			{
				tracing::warn!(%error, "data file didn't read whole");
			}
			let _ = tx.send(result);
			wake.wake();
		});
		if let Err(error) = spawned {
			tracing::warn!(%error, "can't start reading the data file whole");
		}
		Self { done, reading }
	}

	/// The whole file once its read ended (the table, or why it failed);
	/// `None` while it goes on.
	pub fn take(&self) -> Option<Result<Arc<dyn Table>, Error>> {
		match self.done.try_recv() {
			Ok(result) => Some(result),
			Err(flume::TryRecvError::Empty) => None,
			// The thread never started.
			Err(flume::TryRecvError::Disconnected) => Some(Err(Error::Interrupted)),
		}
	}

	/// Units read and in all ([`Reading::progress`]).
	pub fn progress(&self) -> (u64, u64) {
		self.reading.progress()
	}
}

impl Drop for Loading {
	fn drop(&mut self) {
		self.reading.stop();
	}
}
