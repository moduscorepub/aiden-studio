//! Packing scrollback pages off the thread that feeds the screen.
//!
//! Sealing a page ([`super::scrollback`]) hands its lines to one of
//! [`PACKERS`] packer threads, which packs them straight from their cells
//! ([`pack::encode_lines`]) and compresses them with LZ4 ([`Codec::Lz4`]);
//! the page holds a [`Packed`] that waits for the bytes only when someone
//! needs them (reading, changing or saving the page). At most [`BACKLOG`]
//! pages wait for the packers: a page sealed while that many do packs in
//! place, on the thread feeding the screen, so output arriving faster than
//! the packers keep up shares its work instead of piling up unpacked lines
//! or sleeping until a job runs (a waiting thread yields, which macOS
//! deprioritizes). A page needed before its job started packs in place as
//! well, so nobody waits for a job queued behind others. Without threads
//! (wasm32), pages pack in place.
//!
//! The packers are threads of their own that sleep on a channel between
//! pages, not jobs on the shared pool ([`aiden_thread::pool`]): a pool
//! thread spins, yielding, for a while after every job before it sleeps,
//! and a job per page kept every thread of both of Aiden's parsing processes
//! spinning while output streamed, which cost several cores and starved the
//! program writing the output.
//!
//! The job hands the packed lines' cell buffers back ([`Packed::poll`])
//! blanked, for the screen to take as rows scroll in instead of allocating.
//! Cells are plain data and a blank is all zeros, so blanking is a memory
//! fill; doing it in the job keeps it off the thread feeding the screen,
//! which measured faster than blanking there even though the screen's first
//! writes to a row then miss its cache.

use std::{cell::OnceCell, sync::Arc};
#[cfg(native)]
use std::{
	cell::RefCell,
	panic::{self, AssertUnwindSafe},
	sync::{
		LazyLock,
		atomic::{AtomicUsize, Ordering},
	},
};

use flume::Receiver;
#[cfg(native)]
use parking_lot::Condvar;
use parking_lot::Mutex;
#[cfg(native)]
use aiden_thread::{Builder, Qos};

use super::pack::{self, Codec, Corrupt, Writer};
use crate::cell::{Cell, Line};

/// The job's answer: the packed bytes and the lines' cell buffers
/// ([`Line::into_buffer`]).
type Done = (Arc<[u8]>, Vec<Buffer>);

/// A cell buffer and how many of its cells may not be blank.
pub(super) type Buffer = (Vec<Cell>, usize);

/// Pages waiting for the packers at most; sealing one more packs it in place.
#[cfg(native)]
const BACKLOG: usize = 12;

/// Packer threads per process: on gitlog output, one fell behind the screen
/// and more than two cost CPU without finishing sooner.
#[cfg(native)]
const PACKERS: usize = 2;

/// A page's packed bytes, possibly still being packed.
#[derive(Debug)]
pub(super) struct Packed {
	/// The compressed bytes, once known.
	bytes:   OnceCell<Arc<[u8]>>,
	/// How `bytes` are compressed.
	codec:   Codec,
	/// The job packing the page while `bytes` is unset.
	pending: Option<Pending>,
	/// The cell buffers of lines packed in place, until [`Packed::poll`]
	/// hands them back.
	spares:  Vec<Buffer>,
}

/// A page handed to a packer thread, as its page sees it.
#[derive(Debug)]
#[cfg_attr(wasm, allow(dead_code, reason = "wasm32 packs every page in place"))]
struct Pending {
	/// The job's answer.
	answer: Receiver<Done>,
	/// The page's lines until the job starts and takes them, or a reader
	/// needing the bytes first does.
	lines:  Arc<Mutex<Option<Vec<Line>>>>,
}

impl Packed {
	/// Bytes compressed with `codec` already (a restored page).
	pub(super) fn new(bytes: Box<[u8]>, codec: Codec) -> Self {
		Self { bytes: OnceCell::from(Arc::from(bytes)), codec, pending: None, spares: Vec::new() }
	}

	/// `lines`, packed by a packer thread when the backlog has room.
	pub(super) fn lines(lines: Vec<Line>) -> Self {
		match send(lines) {
			Ok(pending) => Self {
				bytes:   OnceCell::new(),
				codec:   Codec::Lz4,
				pending: Some(pending),
				spares:  Vec::new(),
			},
			Err(lines) => Self::here(lines),
		}
	}

	/// `lines`, packed on this thread; [`Packed::poll`] hands their cell
	/// buffers back.
	pub(super) fn here(lines: Vec<Line>) -> Self {
		let mut packed = Self {
			bytes:   OnceCell::from(compress(&lines)),
			codec:   Codec::Lz4,
			pending: None,
			spares:  Vec::new(),
		};
		packed.spares = lines.into_iter().map(Line::into_buffer).collect();
		packed
	}

	/// How many compressed bytes the page takes; `None` while its job still
	/// packs it.
	pub(super) fn packed_len(&self) -> Option<usize> {
		self.bytes.get().map(|bytes| bytes.len())
	}

	/// The packed lines, uncompressed (waiting for live work).
	///
	/// # Errors
	/// When the bytes do not decompress (a corrupt snapshot page).
	pub(super) fn raw(&self) -> Result<Vec<u8>, Corrupt> {
		self.codec.decompress(self.bytes())
	}

	/// The page as snapshots store it: deflated (waiting for live work).
	///
	/// # Panics
	/// If an unresolved job disconnects, or a live page fails to
	/// decompress (memory the job wrote).
	pub(super) fn deflated(&self) -> Box<[u8]> {
		match self.codec {
			Codec::Deflate => self.bytes().into(),
			Codec::Lz4 => Codec::Deflate.compress(&self.raw().expect("live pages decompress")),
		}
	}

	/// The bytes, waiting for a running job, or packing the lines here
	/// when their job has not started (their cell buffers are then not
	/// handed back).
	///
	/// # Panics
	/// If an unresolved job disconnects instead of publishing history.
	pub(super) fn shared_bytes(&self) -> &Arc<[u8]> {
		self.bytes.get_or_init(|| {
			let pending = self
				.pending
				.as_ref()
				.expect("scrollback packer disconnected");
			let lines = pending.lines.lock().take();
			if let Some(lines) = lines {
				return compress(&lines);
			}
			pending
				.answer
				.recv()
				.map(|(bytes, _)| bytes)
				.expect("scrollback packer disconnected")
		})
	}

	/// The bytes, without waiting for a running job.
	///
	/// # Panics
	/// If an unresolved job disconnects instead of publishing history.
	pub(super) fn bytes(&self) -> &[u8] {
		self.shared_bytes()
	}

	/// The bytes and their codec, sharing the packed buffer.
	pub(super) fn shared(&self) -> (Arc<[u8]>, Codec) {
		(Arc::clone(self.shared_bytes()), self.codec)
	}

	/// `None` while packing; otherwise takes the recycled buffers (possibly
	/// empty) and caches the bytes. Panics on unresolved job disconnection.
	pub(super) fn poll(&mut self) -> Option<Vec<Buffer>> {
		if self.bytes.get().is_some() {
			self.pending = None;
			return Some(std::mem::take(&mut self.spares));
		}
		let pending = self
			.pending
			.as_ref()
			.expect("scrollback packer disconnected");
		let (bytes, spares) = match pending.answer.try_recv() {
			Ok(packed) => packed,
			Err(flume::TryRecvError::Empty) => return None,
			Err(flume::TryRecvError::Disconnected) => {
				panic!("scrollback packer disconnected")
			},
		};
		self.pending = None;
		let _ = self.bytes.set(bytes);
		Some(spares)
	}
}

impl Clone for Packed {
	fn clone(&self) -> Self {
		Self {
			bytes:   OnceCell::from(Arc::clone(self.shared_bytes())),
			codec:   self.codec,
			pending: None,
			spares:  Vec::new(),
		}
	}
}

/// `lines` packed and compressed with LZ4, on this thread.
fn compress(lines: &[Line]) -> Arc<[u8]> {
	let _span = tracing::trace_span!("scrollback_pack", lines = lines.len()).entered();
	let mut w = Writer::default();
	pack::encode_lines(&mut w, lines);
	Arc::from(Codec::Lz4.compress(&w.0))
}

/// The packer threads and the pages handed to them: how many wait, and how
/// many are unfinished, including pages already evicted.
#[cfg(native)]
struct Packer {
	/// Jobs not started yet, at most [`BACKLOG`].
	waiting:  AtomicUsize,
	/// Jobs not finished yet.
	progress: Arc<Progress>,
	/// Hands jobs to the threads; `None` when the OS started none.
	jobs:     Option<flume::Sender<Job>>,
}

/// A page handed to a packer thread.
#[cfg(native)]
struct Job {
	/// The page's lines, unless a reader needing them first took them.
	lines:      Arc<Mutex<Option<Vec<Line>>>>,
	answer:     flume::Sender<Done>,
	completion: Completion,
}

#[cfg(native)]
impl Job {
	/// Packs the page and answers, unless a reader packed it in place first.
	fn run(self) {
		// Bound in this order so unwinding drops job-owned data before
		// publishing completion too.
		let Self { completion, answer, lines } = self;
		PACKER.waiting.fetch_sub(1, Ordering::Relaxed);
		let Some(lines) = lines.lock().take() else {
			return;
		};
		let _span = tracing::trace_span!("scrollback_pack", lines = lines.len()).entered();
		let bytes = RAW.with_borrow_mut(|raw| {
			raw.0.clear();
			pack::encode_lines(raw, &lines);
			Arc::from(Codec::Lz4.compress(&raw.0))
		});
		let spares = lines.into_iter().map(Line::into_blank_buffer).collect();
		// The page may be gone already; then nobody waits.
		let _ = answer.send((bytes, spares));
		drop(answer);
		drop(completion);
	}
}

#[cfg(native)]
#[derive(Default)]
struct Progress {
	outstanding: Mutex<usize>,
	settled:     Condvar,
}

#[cfg(native)]
impl Progress {
	fn begin(self: &Arc<Self>) -> Completion {
		*self.outstanding.lock() += 1;
		Completion(Arc::clone(self))
	}

	#[cfg(any(test, feature = "bench"))]
	fn settle(&self) {
		let mut outstanding = self.outstanding.lock();
		while *outstanding != 0 {
			self.settled.wait(&mut outstanding);
		}
	}
}

#[cfg(native)]
struct Completion(Arc<Progress>);

#[cfg(native)]
impl Drop for Completion {
	fn drop(&mut self) {
		let mut outstanding = self.0.outstanding.lock();
		*outstanding -= 1;
		if *outstanding == 0 {
			self.0.settled.notify_all();
		}
	}
}

#[cfg(native)]
static PACKER: LazyLock<Packer> = LazyLock::new(|| {
	let (jobs, queue) = flume::unbounded::<Job>();
	let mut started = 0;
	for i in 0..PACKERS {
		let queue = queue.clone();
		let thread = Builder::new(format!("term-packer-{i}"), Qos::User).spawn(move || {
			for job in &queue {
				// A panic is a bug in packing; log it and keep the thread.
				if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| job.run())) {
					let message = payload
						.downcast_ref::<&str>()
						.copied()
						.or_else(|| payload.downcast_ref::<String>().map(String::as_str))
						.unwrap_or("non-string payload");
					tracing::error!(message, "scrollback packer panicked");
				}
			}
		});
		match thread {
			Ok(_) => started += 1,
			Err(error) => tracing::warn!(%error, "the OS refused a scrollback packer thread"),
		}
	}
	Packer {
		waiting:  AtomicUsize::new(0),
		progress: Arc::new(Progress::default()),
		jobs:     (started > 0).then_some(jobs),
	}
});

#[cfg(native)]
thread_local! {
	/// A packer thread's packed bytes before compression, reused page to page.
	static RAW: RefCell<Writer> = RefCell::default();
}

/// Waits for all pages handed to the packers; benchmarks run in isolation.
#[cfg(any(test, feature = "bench"))]
pub(super) fn settle() {
	#[cfg(native)]
	PACKER.progress.settle();
}

/// Hands `lines` to the packer threads; gives them back when [`BACKLOG`]
/// pages wait for them already, when the OS started none, or while the
/// clock is pinned (a headless run packs every page in place, so what the
/// scrollback holds and takes at a shot never depends on the packers' pace).
#[cfg(native)]
fn send(lines: Vec<Line>) -> Result<Pending, Vec<Line>> {
	if aiden_time::clock::pinned().is_some() {
		return Err(lines);
	}
	let packer = &*PACKER;
	let Some(jobs) = &packer.jobs else {
		return Err(lines);
	};
	if packer.waiting.fetch_add(1, Ordering::Relaxed) >= BACKLOG {
		packer.waiting.fetch_sub(1, Ordering::Relaxed);
		return Err(lines);
	}
	let (answer, receiver) = flume::bounded(1);
	let lines = Arc::new(Mutex::new(Some(lines)));
	let job = Job { lines: Arc::clone(&lines), answer, completion: packer.progress.begin() };
	// The threads hold the receiver for the life of the process.
	jobs.send(job).expect("scrollback packers stopped");
	Ok(Pending { answer: receiver, lines })
}

/// No threads: the page packs in place.
#[cfg(wasm)]
const fn send(lines: Vec<Line>) -> Result<Pending, Vec<Line>> {
	Err(lines)
}

#[cfg(all(test, native))]
mod tests {
	use std::time::Duration;

	use super::*;
	use crate::cell::Color;

	/// A page whose job took its lines and answers through `answer`.
	fn taken(answer: Receiver<Done>) -> Packed {
		Packed {
			bytes:   OnceCell::new(),
			codec:   Codec::Lz4,
			pending: Some(Pending { answer, lines: Arc::new(Mutex::new(None)) }),
			spares:  Vec::new(),
		}
	}

	#[test]
	fn live_results_distinguish_pending_cached_and_disconnected() {
		let (answer, receiver) = flume::bounded(1);
		let mut packed = taken(receiver);
		assert!(packed.poll().is_none());
		let lines = vec![Line::blank(2, Color::Indexed(4))];
		let mut raw = Writer::default();
		pack::encode_lines(&mut raw, &lines);
		let bytes = Arc::from(Codec::Lz4.compress(&raw.0));
		answer
			.send((Arc::clone(&bytes), Vec::new()))
			.expect("receiver alive");
		drop(answer);
		assert_eq!(packed.bytes(), &*bytes);
		assert_eq!(packed.poll(), Some(Vec::new()));
		assert_eq!(pack::decode_lines(&packed.raw().expect("valid")).expect("valid"), lines);
		assert_eq!(pack::unpack_lines(&packed.deflated()).expect("valid"), lines);

		for read_bytes in [true, false] {
			let (answer, receiver) = flume::bounded(1);
			let mut packed = taken(receiver);
			drop(answer);
			let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
				if read_bytes {
					packed.bytes();
				} else {
					packed.poll();
				}
			}));
			let error = failed.expect_err("a dead job must not produce blank history");
			let message = error
				.downcast_ref::<String>()
				.map(String::as_str)
				.or_else(|| error.downcast_ref::<&str>().copied())
				.expect("panic message");
			assert!(message.contains("scrollback packer disconnected"), "{message}");
		}
	}

	#[test]
	fn a_page_needed_before_its_job_starts_packs_in_place() {
		let lines = vec![Line::blank(2, Color::Indexed(4))];
		let (answer, receiver) = flume::bounded(1);
		let unstarted = Arc::new(Mutex::new(Some(lines.clone())));
		let mut packed = Packed {
			bytes:   OnceCell::new(),
			codec:   Codec::Lz4,
			pending: Some(Pending { answer: receiver, lines: unstarted }),
			spares:  Vec::new(),
		};
		assert!(packed.poll().is_none(), "the job has not answered");
		assert_eq!(pack::decode_lines(&packed.raw().expect("valid")).expect("valid"), lines);
		// The job finds its lines gone and answers nothing.
		drop(answer);
		assert_eq!(packed.poll(), Some(Vec::new()));
	}

	#[test]
	fn pages_pack_on_the_packers() {
		let lines = vec![Line::blank(3, Color::Indexed(2)); 4];
		let mut packed = Packed::lines(lines.clone());
		assert_eq!(pack::decode_lines(&packed.raw().expect("valid")).expect("valid"), lines);
		assert!(packed.poll().is_some());
		settle();
	}

	#[test]
	fn completion_waits_for_unfinished_jobs() {
		let progress = Arc::new(Progress::default());
		let completion = progress.begin();
		let (started, running) = flume::unbounded();
		let (release, released) = flume::unbounded::<()>();
		let worker = Builder::new("packer-test-job", Qos::User)
			.spawn(move || {
				let completion = completion;
				started.send(()).expect("test waiting");
				released.recv().expect("released");
				drop(completion);
			})
			.expect("start the job");
		running.recv().expect("job started");
		let (settled, result) = flume::unbounded();
		let waiting = Arc::clone(&progress);
		let waiter = Builder::new("packer-test-settle", Qos::User)
			.spawn(move || {
				waiting.settle();
				settled.send(()).expect("test waiting");
			})
			.expect("start the waiter");
		let early = result.recv_timeout(Duration::from_millis(50));
		release.send(()).expect("job waiting");
		worker.join().expect("job");
		let finished = result.recv_timeout(Duration::from_secs(5));
		waiter.join().expect("waiter");
		assert!(early.is_err(), "settle returned with a job still running");
		assert!(finished.is_ok(), "settle did not observe completion");
		assert_eq!(*progress.outstanding.lock(), 0);
		settle();
	}
}
