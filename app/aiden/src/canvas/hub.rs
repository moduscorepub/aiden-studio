//! The canvas hub: the one authority over the canvases open on a host.
//!
//! It runs beside the file hub, inside the daemon of the host that owns
//! the canvases (the local daemon, `aiden remote serve`, the daemon behind
//! `aiden web serve`), or in process behind a direct-call link when a window
//! has none ([`local`]). Windows talk to it in [`wire`](super::wire)
//! messages; a daemon connection gets them as frames on its writer queue
//! ([`Sink::Frames`]), an in-process window as values ([`Sink::Values`]).
//!
//! # Threads
//!
//! [`Hub`] is a handle on the hub thread, which owns every open canvas's
//! records and sequences their changes. Loading, saving and deleting run on
//! one disk worker, in the order the hub asks for them (a deletion never
//! overtakes a save of the same canvas), and report back to the hub
//! thread: neither the daemon's poll loop nor the hub thread waits on a
//! disk.
//!
//! # Canvases
//!
//! A canvas is `canvas:<id>` ([`super::CANVAS_PREFIX`]); the hub keeps it in
//! `<canvases dir>/<id>/` ([`canvases_dir`]: beside the notes, in the
//! host's state directory), created on first open: `canvas.json` holds the
//! records without asset bytes, `assets/<asset id>` each asset's bytes. A
//! window opening a canvas gets its snapshot once it has loaded (over a
//! daemon connection in pieces when it would not fit a frame:
//! [`Reply::split`]); its
//! changes apply to the hub's [`Records`] in arrival order, each taking the
//! next sequence number, and go to every window holding the canvas (the
//! origin's copy is its acknowledgement). Records merge by last write, so
//! the hub never rejects a well-formed change; one that does not decode is
//! refused to its origin and changes nothing.
//!
//! The hub also remembers, per canvas, the number of each client's last
//! change it applied (saved with the canvas), so a window that lost its
//! link learns from a fresh snapshot which of its changes arrived and
//! sends the rest again; a change it already applied is not applied twice.
//!
//! # Saving
//!
//! As notes are: [`AUTOSAVE`] after the last change, when the last window
//! closes the canvas (or its link drops), and before the hub stops
//! ([`Hub::flush`] for a process quitting, which says whether every change
//! reached the disk: a daemon upgrading in place waits for that). Saves are
//! atomic per file; an
//! asset's file is written once. Assets no shape shows are dropped when a
//! canvas loads, never while it is open (an undo may bring them back). A
//! canvas nobody shows lingers for [`LINGER`] after its last save (a
//! window reconnecting picks it up), then leaves memory.
//!
//! # Deleting
//!
//! As notes are: [`Request::Delete`] when its block closed and its undo
//! expired removes the canvas and its directory, and the canvases whose
//! deletion never arrived are found once per hub lifetime by
//! [`Hub::reconcile`]: the daemon hands it the canvases its first structure
//! names, and canvases nothing names, not open and not written for
//! [`ORPHAN_AGE`], go. The worker only finds them: the hub thread drops the
//! ones opened meanwhile, and a deletion still queued when its canvas opens
//! does not happen.

use std::{
	collections::{HashMap, HashSet},
	io,
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
	},
	thread::JoinHandle,
	time::{Duration, Instant},
};

use bytes::Bytes;
use flume::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use aiden_canvas::model::{AssetId, Change, Records};

use super::{
	canvas_id, store,
	wire::{Error, Reply, Request},
};
pub use crate::files::hub::Access;
use crate::{daemon::outbox::Outbox, pb};

/// How long after its last change a canvas is saved (as a note is).
pub const AUTOSAVE: Duration = crate::files::hub::AUTOSAVE;

/// How long a saved canvas nobody shows is kept for a window reconnecting.
pub const LINGER: Duration = crate::files::hub::LINGER;

/// How long a canvas nothing names must have been left alone before
/// [`Hub::reconcile`] deletes it (a canvas just created may not be in the
/// structure yet).
pub const ORPHAN_AGE: Duration = crate::files::hub::ORPHAN_AGE;

/// How long [`Hub::flush`] waits for the hub at most.
pub const FLUSH_WAIT: Duration = Duration::from_secs(3);

/// The most snapshot bytes one daemon frame carries: well inside a frame
/// ([`MAX_FRAME`](crate::daemon::wire::MAX_FRAME)), which a remote link
/// refuses to pass whole.
pub const PIECE: usize = crate::daemon::wire::MAX_FRAME / 4;

/// The first connection id [`Hub::attach`] hands out (daemon connections
/// count up from 1).
const IN_PROCESS: u64 = 1 << 62;

/// The hub's delays and sizes: [`Tuning::default`] in use, smaller ones in
/// tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning {
	/// How long after its last change a canvas is saved ([`AUTOSAVE`]).
	pub autosave:   Duration,
	/// How long a saved canvas nobody shows stays in memory ([`LINGER`]).
	pub linger:     Duration,
	/// How old an orphaned canvas must be to go ([`ORPHAN_AGE`]).
	pub orphan_age: Duration,
	/// How long [`Hub::flush`] waits ([`FLUSH_WAIT`]).
	pub flush_wait: Duration,
	/// The most snapshot bytes one daemon frame carries ([`PIECE`]).
	pub piece:      usize,
}

impl Default for Tuning {
	fn default() -> Self {
		Self {
			autosave:   AUTOSAVE,
			linger:     LINGER,
			orphan_age: ORPHAN_AGE,
			flush_wait: FLUSH_WAIT,
			piece:      PIECE,
		}
	}
}

/// Why [`Hub::flush`] cannot say every change is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlushError {
	/// The saves did not finish in time (they go on).
	Timeout(Duration),
	/// Saving these canvases failed (they are saved again later).
	Failed(Vec<String>),
	/// The hub is not running.
	Stopped,
}

impl std::fmt::Display for FlushError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Timeout(wait) => write!(f, "canvases still saving after {wait:?}"),
			Self::Failed(canvases) => write!(f, "cannot save {}", canvases.join(", ")),
			Self::Stopped => f.write_str("the canvas hub stopped"),
		}
	}
}

impl std::error::Error for FlushError {}

/// How a hub reaches one window.
#[derive(Clone)]
pub(crate) enum Sink {
	/// A daemon connection's writer queue: replies go as frames.
	Frames(Outbox),
	/// An in-process window: replies go as values.
	Values(Arc<dyn Fn(Reply) + Send + Sync>),
}

impl Sink {
	/// Sends `reply`, a snapshot as frames carrying at most `piece` of its
	/// bytes each ([`Reply::split`]).
	fn send(&self, reply: Reply, piece: usize) {
		match self {
			Self::Frames(tx) => {
				for part in reply.split(piece) {
					if let Some(frame) = frame(&part)
						&& tx.send(frame).is_err()
					{
						break;
					}
				}
			},
			Self::Values(put) => put(reply),
		}
	}
}

impl std::fmt::Debug for Sink {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			Self::Frames(_) => "Sink::Frames",
			Self::Values(_) => "Sink::Values",
		})
	}
}

/// `reply` as a whole daemon frame (`None`, logged, when it cannot be one).
fn frame(reply: &Reply) -> Option<Bytes> {
	let kind = pb::daemon::reply::Kind::Canvas(pb::canvas::Reply::from(reply));
	crate::daemon::wire::encode_frame(&pb::daemon::Reply { kind: Some(kind) })
		.map_err(|error| tracing::warn!(%error, "cannot frame a canvas reply"))
		.ok()
}

/// Where a hub journaling into `journals` keeps its canvases.
///
/// Beside them, `buffers` → `canvases` (the daemon's state directory),
/// `window-buffers` → `window-canvases` (a window without a daemon), else
/// `<journals>-canvases`. A hub without journals keeps its canvases in a
/// temporary directory of its own, removed when it stops.
pub fn canvases_dir(journals: &Path) -> PathBuf {
	let name = journals
		.file_name()
		.map_or_default(|n| n.to_string_lossy().into_owned());
	let canvases = if name.contains("buffers") {
		name.replacen("buffers", "canvases", 1)
	} else {
		format!("{name}-canvases")
	};
	journals.with_file_name(canvases)
}

/// Where a hub keeps its canvases.
struct Root {
	/// The directory.
	dir:       PathBuf,
	/// It is the hub's own temporary directory (removed when it stops).
	temporary: bool,
}

impl Root {
	/// The canvases of a hub journaling into `journals` ([`canvases_dir`]).
	fn new(journals: Option<&Path>) -> Self {
		/// Tells temporary directories of one process apart.
		static NEXT: AtomicU64 = AtomicU64::new(0);
		if let Some(journals) = journals {
			Self { dir: canvases_dir(journals), temporary: false }
		} else {
			let n = NEXT.fetch_add(1, Ordering::Relaxed);
			let name = format!("aiden-canvases-{}-{n}", std::process::id());
			Self { dir: std::env::temp_dir().join(name), temporary: true }
		}
	}
}

/// This process's hub for this machine's canvases when no daemon serves
/// them.
///
/// One per process, shared by its windows, keeping them in the window
/// state directory's `window-canvases`. Ephemeral sessions (headless
/// shots, tests) get a hub of their own that keeps nothing.
pub fn local(ephemeral: bool) -> Option<Arc<Hub>> {
	use std::sync::Weak;

	use parking_lot::Mutex;
	static SHARED: Mutex<Weak<Hub>> = Mutex::new(Weak::new());
	if ephemeral {
		return Hub::start(None)
			.inspect_err(|error| tracing::warn!(error = %error, "cannot start ephemeral canvas hub"))
			.ok()
			.map(Arc::new);
	}
	let mut shared = SHARED.lock();
	if let Some(hub) = shared.upgrade() {
		return Some(hub);
	}
	let hub = Arc::new(
		Hub::start(crate::daemon::window_journals())
			.inspect_err(|error| tracing::warn!(error = %error, "cannot start local canvas hub"))
			.ok()?,
	);
	*shared = Arc::downgrade(&hub);
	Some(hub)
}

/// A handle on a running hub; dropping it stops the hub (saving every
/// canvas with changes first).
pub struct Hub {
	/// The hub thread's inbox.
	tx:         Sender<Msg>,
	/// How long [`Hub::flush`] waits.
	flush_wait: Duration,
	/// The hub thread.
	thread:     Option<JoinHandle<()>>,
	/// The next in-process connection id ([`Hub::attach`]).
	next_conn:  AtomicU64,
}

impl std::fmt::Debug for Hub {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Hub").finish_non_exhaustive()
	}
}

impl Hub {
	/// Starts a hub keeping its canvases in the [`canvases_dir`] of
	/// `journals` (the file hub's journal directory; `None`: a temporary
	/// directory).
	///
	/// # Errors
	/// When its threads cannot start.
	pub fn start(journals: Option<PathBuf>) -> io::Result<Self> {
		Self::start_with(journals, Tuning::default())
	}

	/// [`Hub::start`] with other delays and sizes.
	///
	/// # Errors
	/// When its threads cannot start.
	pub fn start_with(journals: Option<PathBuf>, tuning: Tuning) -> io::Result<Self> {
		let (tx, rx) = flume::unbounded();
		let worker = Worker::start()?;
		let back = tx.clone();
		let root = Root::new(journals.as_deref());
		let thread = aiden_thread::Builder::new("aiden-canvas-hub", aiden_thread::Qos::User)
			.spawn(move || {
				tracing::info!(path = %root.dir.display(), "canvas hub started");
				let mut state = State {
					tx: back,
					worker,
					root,
					tuning,
					conns: HashMap::new(),
					canvases: HashMap::new(),
					generation: 0,
					reconciled: false,
					doomed: Arc::new(Mutex::new(HashSet::new())),
				};
				state.run(&rx);
				tracing::info!("canvas hub stopped");
			})?;
		Ok(Self {
			tx,
			flush_wait: tuning.flush_wait,
			thread: Some(thread),
			next_conn: AtomicU64::new(IN_PROCESS),
		})
	}

	/// Saves every canvas with changes and returns once saved, or after a
	/// few seconds ([`FLUSH_WAIT`]): a process quitting calls it so the last
	/// second of drawing survives.
	///
	/// # Errors
	/// When a change made before the call may not be on disk: a save failed,
	/// the saves took too long, or the hub is not running.
	pub fn flush(&self) -> Result<(), FlushError> {
		let (done, wait) = flume::bounded(1);
		self
			.tx
			.send(Msg::Flush(done))
			.map_err(|_| FlushError::Stopped)?;
		let result = match wait.recv_timeout(self.flush_wait) {
			Ok(result) => result,
			Err(RecvTimeoutError::Timeout) => Err(FlushError::Timeout(self.flush_wait)),
			Err(RecvTimeoutError::Disconnected) => Err(FlushError::Stopped),
		};
		if let Err(error) = &result {
			tracing::error!(error = %error, "canvas hub flush did not save everything");
		}
		result
	}

	/// Holds the disk worker once the jobs queued before are done, until
	/// the returned sender drops; the receiver hears when it holds.
	#[cfg(test)]
	pub(super) fn hold_disk(&self) -> (Sender<()>, Receiver<()>) {
		let (release, held) = flume::bounded(0);
		let (holding, started) = flume::unbounded();
		let _ = self.tx.send(Msg::Hold(held, holding));
		(release, started)
	}

	/// Deletes the canvases no block names any more, once per hub lifetime
	/// (later calls do nothing): every canvas not in `keep` (their ids, as
	/// [`super::canvas_ids_in`] finds them), not open and not written for
	/// [`ORPHAN_AGE`].
	pub fn reconcile(&self, keep: Vec<String>) {
		let _ = self.tx.send(Msg::Reconcile(keep));
	}

	/// An in-process window joins with `access`, its replies going to
	/// `sink`: its connection id (apart from any daemon connection's).
	pub(crate) fn attach(&self, access: Access, sink: Sink) -> u64 {
		let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
		self.join(conn, access, sink);
		conn
	}

	/// Connection `conn` joins with `access`; replies to it go to `sink`.
	pub(crate) fn join(&self, conn: u64, access: Access, sink: Sink) {
		let _ = self.tx.send(Msg::Join(conn, access, sink));
	}

	/// Connection `conn` is gone: it holds no canvas any more.
	pub fn leave(&self, conn: u64) {
		let _ = self.tx.send(Msg::Leave(conn));
	}

	/// Connection `conn` asks `request`.
	pub fn request(&self, conn: u64, request: Request) {
		let _ = self.tx.send(Msg::Request(conn, request));
	}
}

impl Drop for Hub {
	fn drop(&mut self) {
		let _ = self.tx.send(Msg::Stop);
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

/// A job for the worker.
type Job = Box<dyn FnOnce() + Send>;

/// The disk worker: one thread, so jobs run in the order queued.
struct Worker {
	/// Its queue.
	tx:     Option<Sender<Job>>,
	/// The thread.
	thread: Option<JoinHandle<()>>,
}

impl Worker {
	/// Starts the thread.
	fn start() -> io::Result<Self> {
		let (tx, rx) = flume::unbounded::<Job>();
		let thread = aiden_thread::Builder::new("aiden-canvas-disk", aiden_thread::Qos::User)
			.spawn(move || {
				while let Ok(job) = rx.recv() {
					job();
				}
			})?;
		Ok(Self { tx: Some(tx), thread: Some(thread) })
	}

	/// Runs `job` after the jobs queued before it.
	fn run(&self, job: impl FnOnce() + Send + 'static) {
		if let Some(tx) = &self.tx
			&& let Err(error) = tx.send(Box::new(job))
		{
			tracing::error!(error = %error, "canvas disk worker queue closed");
		}
	}

	/// Finishes the queued jobs and stops the thread.
	fn finish(&mut self) {
		self.tx = None;
		if let Some(thread) = self.thread.take()
			&& thread.join().is_err()
		{
			tracing::error!("canvas disk worker panicked");
		}
	}
}

/// What the hub thread hears.
enum Msg {
	/// A connection joined.
	Join(u64, Access, Sink),
	/// A connection left.
	Leave(u64),
	/// A connection's request.
	Request(u64, Request),
	/// A canvas finished loading (or failed to).
	Loaded {
		/// The canvas.
		canvas:     String,
		/// The entry that asked.
		generation: u64,
		/// What was read.
		result:     Result<store::Canvas, Error>,
	},
	/// A save finished.
	Saved {
		/// The canvas.
		canvas:     String,
		/// The entry that asked.
		generation: u64,
		/// The sequence number saved.
		seq:        u64,
		/// The assets written.
		assets:     Vec<AssetId>,
		/// It worked.
		ok:         bool,
	},
	/// Save everything, then say whether it worked.
	Flush(Sender<Result<(), FlushError>>),
	/// The saves a flush queued are done: whether these canvases (name,
	/// entry generation, sequence number) are on disk now.
	Flushed(Vec<(String, u64, u64)>, Sender<Result<(), FlushError>>),
	/// Delete orphaned canvases: every one but these ids.
	Reconcile(Vec<String>),
	/// The worker found these orphaned canvases (ids).
	Orphans(Vec<String>),
	/// Hold the worker until the first channel closes, saying so on the
	/// second ([`Hub::hold_disk`]).
	#[cfg(test)]
	Hold(Receiver<()>, Sender<()>),
	/// Stop.
	Stop,
}

/// A connection.
struct Conn {
	/// What it may do.
	access: Access,
	/// Where its replies go.
	sink:   Sink,
}

/// An open canvas, loaded.
struct Doc {
	/// Its records.
	records: Records,
	/// The sequence number of its last change.
	seq:     u64,
	/// The sequence number on disk.
	saved:   u64,
	/// The sequence number of the last save queued.
	queued:  u64,
	/// Saves in flight.
	saving:  u32,
	/// When it is to be saved.
	save_at: Option<Instant>,
	/// The number of each client's last change applied.
	clients: HashMap<u64, u64>,
	/// The assets whose files exist.
	on_disk: HashSet<AssetId>,
}

impl Doc {
	/// Everything is on disk, and nothing is being written.
	const fn clean(&self) -> bool {
		self.saved == self.seq && self.saving == 0
	}
}

/// Where an open canvas is.
enum Phase {
	/// Loading for these opens: (connection, open id, client).
	Loading(Vec<(u64, u64, u64)>),
	/// Loaded.
	Ready(Box<Doc>),
}

/// An open canvas.
struct Entry {
	/// Tells this entry's disk reports from an earlier one's (the canvas
	/// deleted and opened again meanwhile).
	generation: u64,
	/// The opens holding it, by connection.
	holders:    HashMap<u64, HashSet<u64>>,
	/// Loading or loaded.
	phase:      Phase,
	/// Since when nobody holds it.
	idle_since: Option<Instant>,
}

/// The hub thread's state.
struct State {
	/// Its own inbox, for the worker's reports.
	tx:         Sender<Msg>,
	/// The disk worker.
	worker:     Worker,
	/// Where the canvases live.
	root:       Root,
	/// The delays and sizes.
	tuning:     Tuning,
	/// Connections by id.
	conns:      HashMap<u64, Conn>,
	/// Open canvases by name.
	canvases:   HashMap<String, Entry>,
	/// The last entry generation handed out.
	generation: u64,
	/// Orphans were looked for.
	reconciled: bool,
	/// The ids of orphaned canvases whose deletion is queued; opening one
	/// takes it out, and the worker deletes only those still in.
	doomed:     Arc<Mutex<HashSet<String>>>,
}

impl State {
	/// The loop: messages, then due saves and lingering canvases.
	fn run(&mut self, rx: &Receiver<Msg>) {
		loop {
			let timeout = self
				.next_deadline()
				.map_or(Duration::from_secs(3600), |at| at.saturating_duration_since(Instant::now()));
			match rx.recv_timeout(timeout) {
				Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
					break;
				},
				Ok(msg) => self.handle(msg),
				Err(RecvTimeoutError::Timeout) => {},
			}
			self.timers();
		}
		self.stop();
	}

	/// When a save is due or a lingering canvas expires.
	fn next_deadline(&self) -> Option<Instant> {
		self
			.canvases
			.values()
			.filter_map(|e| {
				let Phase::Ready(doc) = &e.phase else {
					return None;
				};
				let save = doc.save_at.filter(|_| doc.saving == 0);
				let linger = e
					.idle_since
					.filter(|_| doc.clean())
					.map(|at| at + self.tuning.linger);
				save.into_iter().chain(linger).min()
			})
			.min()
	}

	/// Starts due saves and drops expired canvases.
	fn timers(&mut self) {
		let now = Instant::now();
		let due: Vec<String> = self
			.canvases
			.iter()
			.filter(|(_, e)| {
				matches!(&e.phase, Phase::Ready(doc)
					if doc.saving == 0 && doc.save_at.is_some_and(|at| at <= now))
			})
			.map(|(name, _)| name.clone())
			.collect();
		for name in due {
			self.save(&name);
		}
		let linger = self.tuning.linger;
		self.canvases.retain(|name, e| {
			let expired = e.holders.is_empty()
				&& matches!(&e.phase, Phase::Ready(doc) if doc.clean())
				&& e.idle_since.is_some_and(|at| at + linger <= now);
			if expired {
				tracing::debug!(canvas = %name, "canvas leaves memory");
			}
			!expired
		});
	}

	/// Applies one message.
	fn handle(&mut self, msg: Msg) {
		let _span = tracing::trace_span!("canvas_hub_message").entered();
		match msg {
			Msg::Join(conn, access, sink) => {
				self.conns.insert(conn, Conn { access, sink });
			},
			Msg::Leave(conn) => self.leave(conn),
			Msg::Request(conn, request) => self.request(conn, request),
			Msg::Loaded { canvas, generation, result } => self.loaded(canvas, generation, result),
			Msg::Saved { canvas, generation, seq, assets, ok } => {
				self.saved(&canvas, generation, seq, assets, ok);
			},
			Msg::Flush(done) => {
				// Every change made so far, written now or being written.
				let unsaved: Vec<(String, u64, u64)> = self
					.canvases
					.iter()
					.filter_map(|(name, e)| match &e.phase {
						Phase::Ready(doc) if doc.saved < doc.seq => {
							Some((name.clone(), e.generation, doc.seq))
						},
						_ => None,
					})
					.collect();
				self.flush();
				// The worker reports each save before this.
				let tx = self.tx.clone();
				self.worker.run(move || {
					let _ = tx.send(Msg::Flushed(unsaved, done));
				});
			},
			Msg::Flushed(unsaved, done) => {
				let _ = done.send(self.flushed(unsaved));
			},
			Msg::Reconcile(keep) => self.reconcile(keep),
			Msg::Orphans(ids) => self.orphans(ids),
			#[cfg(test)]
			Msg::Hold(held, holding) => self.worker.run(move || {
				let _ = holding.send(());
				let _ = held.recv();
			}),
			Msg::Stop => {},
		}
	}

	/// Sends `reply` to connection `conn`.
	fn send(&self, conn: u64, reply: Reply) {
		if let Some(c) = self.conns.get(&conn) {
			c.sink.send(reply, self.tuning.piece);
		}
	}

	/// Applies connection `conn`'s request (a connection that never joined
	/// is not heard).
	fn request(&mut self, conn: u64, request: Request) {
		let Some(access) = self.conns.get(&conn).map(|c| c.access) else {
			return;
		};
		match request {
			Request::Open { id, canvas, client } => self.open(conn, id, canvas, client),
			Request::Push { canvas, client, number, change } => {
				if access != Access::Edit {
					self.send(conn, Reply::Refused { canvas, number, error: Error::ReadOnly });
					return;
				}
				self.push(conn, canvas, client, number, &change);
			},
			Request::Close { id, canvas } => self.close(conn, id, &canvas),
			Request::Delete { canvas } => {
				// A viewer may not delete what it cannot change.
				if access == Access::Edit {
					self.delete(&canvas);
				}
			},
		}
	}

	/// Opens `canvas` for connection `conn`'s open `id`: at once when
	/// loaded, else after loading it on the worker.
	fn open(&mut self, conn: u64, id: u64, canvas: String, client: u64) {
		let Some(key) = canvas_id(&canvas) else {
			self.send(conn, Reply::Failed { id, canvas, error: Error::BadName });
			return;
		};
		let dir = self.root.dir.join(key);
		// An orphan's deletion still queued does not happen.
		self.doomed.lock().remove(key);
		if let Some(entry) = self.canvases.get_mut(&canvas) {
			entry.holders.entry(conn).or_default().insert(id);
			entry.idle_since = None;
			match &mut entry.phase {
				Phase::Loading(waiters) => {
					if !waiters.iter().any(|&(c, i, _)| (c, i) == (conn, id)) {
						waiters.push((conn, id, client));
					}
				},
				Phase::Ready(doc) => {
					let reply = snapshot_reply(doc, id, canvas, client, &encode(doc));
					self.send(conn, reply);
				},
			}
			return;
		}
		self.generation += 1;
		let generation = self.generation;
		self.canvases.insert(canvas.clone(), Entry {
			generation,
			holders: HashMap::from([(conn, HashSet::from([id]))]),
			phase: Phase::Loading(vec![(conn, id, client)]),
			idle_since: None,
		});
		let tx = self.tx.clone();
		self.worker.run(move || {
			let result = store::load(&dir);
			if let Err(error) = &result {
				tracing::warn!(path = %dir.display(), error = %error, "cannot load canvas");
			}
			let _ = tx.send(Msg::Loaded { canvas, generation, result });
		});
	}

	/// A canvas finished loading: its opens get its snapshot, or fail.
	fn loaded(&mut self, canvas: String, generation: u64, result: Result<store::Canvas, Error>) {
		let Some(entry) = self
			.canvases
			.get_mut(&canvas)
			.filter(|e| e.generation == generation)
		else {
			return;
		};
		let Phase::Loading(waiters) = &mut entry.phase else {
			return;
		};
		let waiters = std::mem::take(waiters);
		// Opens closed while it loaded get nothing.
		let holders = &entry.holders;
		let waiters: Vec<(u64, u64, u64)> = waiters
			.into_iter()
			.filter(|(conn, id, _)| holders.get(conn).is_some_and(|ids| ids.contains(id)))
			.collect();
		let loaded = match result {
			Ok(loaded) => loaded,
			Err(error) => {
				self.canvases.remove(&canvas);
				for (conn, id, _) in waiters {
					let reply = Reply::Failed { id, canvas: canvas.clone(), error: error.clone() };
					self.send(conn, reply);
				}
				return;
			},
		};
		let on_disk = loaded.snapshot.assets.iter().map(|a| a.id).collect();
		let doc = Doc {
			records: Records::from(loaded.snapshot),
			seq: loaded.seq,
			saved: loaded.seq,
			queued: loaded.seq,
			saving: 0,
			save_at: None,
			clients: loaded.clients,
			on_disk,
		};
		let snapshot = encode(&doc);
		let replies: Vec<(u64, Reply)> = waiters
			.into_iter()
			.map(|(conn, id, client)| {
				(conn, snapshot_reply(&doc, id, canvas.clone(), client, &snapshot))
			})
			.collect();
		if entry.holders.is_empty() {
			entry.idle_since = Some(Instant::now());
		}
		entry.phase = Phase::Ready(Box::new(doc));
		for (conn, reply) in replies {
			self.send(conn, reply);
		}
	}

	/// Applies connection `conn`'s change `number` of `client` to `canvas`
	/// and relays it to every window holding the canvas.
	fn push(&mut self, conn: u64, canvas: String, client: u64, number: u64, change: &Bytes) {
		let autosave = self.tuning.autosave;
		let refusal = match self.canvases.get_mut(&canvas) {
			Some(Entry { phase: Phase::Ready(doc), holders, .. }) if holders.contains_key(&conn) => {
				if doc.clients.get(&client).is_some_and(|&last| number <= last) {
					// Sent again after a resync that crossed its relay: the
					// canvas has it.
					tracing::debug!(canvas = %canvas, client, number, "canvas change already applied");
					return;
				}
				match Change::from_json(change) {
					Ok(parsed) => {
						let _span =
							tracing::trace_span!("canvas_apply", ops = parsed.ops.len()).entered();
						doc.records.apply(&parsed);
						doc.seq += 1;
						doc.clients.insert(client, number);
						doc.save_at = Some(Instant::now() + autosave);
						let reply = Reply::Changed {
							canvas: canvas.clone(),
							seq: doc.seq,
							client,
							number,
							change: change.clone(),
						};
						let conns: Vec<u64> = holders.keys().copied().collect();
						broadcast(conns.iter().filter_map(|c| self.conns.get(c)), &reply);
						return;
					},
					Err(error) => Error::Malformed(error.to_string()),
				}
			},
			_ => Error::NotOpen,
		};
		tracing::warn!(canvas = %canvas, client, number, error = %refusal, "canvas change refused");
		self.send(conn, Reply::Refused { canvas, number, error: refusal });
	}

	/// Connection `conn`'s open `id` of `canvas` is over.
	fn close(&mut self, conn: u64, id: u64, canvas: &str) {
		let Some(entry) = self.canvases.get_mut(canvas) else {
			return;
		};
		if let Some(ids) = entry.holders.get_mut(&conn) {
			ids.remove(&id);
			if ids.is_empty() {
				entry.holders.remove(&conn);
			}
		}
		Self::release(entry);
	}

	/// Connection `conn` is gone: so are its opens.
	fn leave(&mut self, conn: u64) {
		self.conns.remove(&conn);
		for entry in self.canvases.values_mut() {
			if entry.holders.remove(&conn).is_some() {
				Self::release(entry);
			}
		}
	}

	/// After a window let go of `entry`: the last one leaving saves it now
	/// and starts its linger (a loading one lingers once loaded).
	fn release(entry: &mut Entry) {
		if !entry.holders.is_empty() || entry.idle_since.is_some() {
			return;
		}
		entry.idle_since = Some(Instant::now());
		if let Phase::Ready(doc) = &mut entry.phase
			&& doc.queued < doc.seq
		{
			doc.save_at = Some(Instant::now());
		}
	}

	/// Queues a save of `canvas` on the worker (after any save in flight).
	fn save(&mut self, canvas: &str) {
		let Some(key) = canvas_id(canvas) else {
			return;
		};
		let dir = self.root.dir.join(key);
		let Some(Entry { phase: Phase::Ready(doc), generation, .. }) = self.canvases.get_mut(canvas)
		else {
			return;
		};
		doc.save_at = None;
		// Saved, or queued already.
		if doc.queued == doc.seq {
			return;
		}
		let snapshot = doc.records.to_snapshot();
		let fresh: Vec<(AssetId, Arc<[u8]>)> = snapshot
			.assets
			.iter()
			.filter(|a| !doc.on_disk.contains(&a.id))
			.map(|a| (a.id, Arc::clone(&a.bytes)))
			.collect();
		let assets = fresh.iter().map(|(id, _)| *id).collect();
		let save = store::Save {
			dir,
			snapshot,
			seq: doc.seq,
			clients: doc.clients.iter().map(|(&c, &n)| (c, n)).collect(),
			fresh,
		};
		doc.queued = doc.seq;
		doc.saving += 1;
		let (tx, canvas, generation, seq) =
			(self.tx.clone(), canvas.to_owned(), *generation, doc.seq);
		self.worker.run(move || {
			let ok = match store::write(&save) {
				Ok(()) => true,
				Err(error) => {
					tracing::warn!(path = %save.dir.display(), error = %error, "cannot save canvas");
					false
				},
			};
			let _ = tx.send(Msg::Saved { canvas, generation, seq, assets, ok });
		});
	}

	/// A save finished: on failure the canvas is saved again later.
	fn saved(&mut self, canvas: &str, generation: u64, seq: u64, assets: Vec<AssetId>, ok: bool) {
		let autosave = self.tuning.autosave;
		let Some(Entry { phase: Phase::Ready(doc), .. }) = self
			.canvases
			.get_mut(canvas)
			.filter(|e| e.generation == generation)
		else {
			return;
		};
		doc.saving = doc.saving.saturating_sub(1);
		if ok {
			doc.saved = doc.saved.max(seq);
			doc.on_disk.extend(assets);
		} else {
			doc.queued = doc.saved;
			doc.save_at.get_or_insert_with(|| Instant::now() + autosave);
		}
	}

	/// Queues a save of every canvas with changes not saved or being saved.
	fn flush(&mut self) {
		let dirty: Vec<String> = self
			.canvases
			.iter()
			.filter(|(_, e)| matches!(&e.phase, Phase::Ready(doc) if doc.queued < doc.seq))
			.map(|(name, _)| name.clone())
			.collect();
		let _span = tracing::debug_span!("canvas_hub_flush", count = dirty.len()).entered();
		for name in dirty {
			self.save(&name);
		}
	}

	/// After a flush's saves: whether each of `unsaved` (name, generation,
	/// sequence number), not on disk when it began, is now (or deleted).
	fn flushed(&self, unsaved: Vec<(String, u64, u64)>) -> Result<(), FlushError> {
		let failed: Vec<String> = unsaved
			.into_iter()
			.filter(|(name, generation, seq)| {
				self.canvases.get(name).is_some_and(|e| {
					e.generation == *generation
						&& matches!(&e.phase, Phase::Ready(doc) if doc.saved < *seq)
				})
			})
			.map(|(name, ..)| name)
			.collect();
		failed.is_empty().ok_or(FlushError::Failed(failed))
	}

	/// Deletes `canvas`: windows holding it hear it is gone, its changes not
	/// saved are dropped, and its directory goes (after any save queued).
	fn delete(&mut self, canvas: &str) {
		let Some(key) = canvas_id(canvas) else {
			return;
		};
		if let Some(entry) = self.canvases.remove(canvas) {
			let reply = Reply::Failed { id: 0, canvas: canvas.to_owned(), error: Error::Deleted };
			broadcast(entry.holders.keys().filter_map(|c| self.conns.get(c)), &reply);
		}
		let dir = self.root.dir.join(key);
		tracing::info!(canvas, "deleting canvas");
		self.worker.run(move || store::remove(&dir));
	}

	/// Finds, on the worker, the canvases not in `keep`, not open and left
	/// alone for the orphan age (the first call only), for
	/// [`State::orphans`] to delete.
	fn reconcile(&mut self, mut keep: Vec<String>) {
		if std::mem::replace(&mut self.reconciled, true) {
			return;
		}
		keep.extend(
			self
				.canvases
				.keys()
				.filter_map(|name| canvas_id(name))
				.map(str::to_owned),
		);
		let (root, age, tx) = (self.root.dir.clone(), self.tuning.orphan_age, self.tx.clone());
		self.worker.run(move || {
			let _ = tx.send(Msg::Orphans(store::orphans(&root, &keep, age)));
		});
	}

	/// The worker found orphaned canvases `ids`: those still not open go,
	/// each unless it opens before the worker gets to it.
	fn orphans(&self, ids: Vec<String>) {
		for id in ids {
			if self
				.canvases
				.contains_key(&format!("{}{id}", super::CANVAS_PREFIX))
			{
				continue;
			}
			self.doomed.lock().insert(id.clone());
			let (dir, doomed) = (self.root.dir.join(&id), Arc::clone(&self.doomed));
			self.worker.run(move || {
				if doomed.lock().remove(&id) {
					tracing::info!(path = %dir.display(), "removing orphan canvas");
					store::remove(&dir);
				}
			});
		}
	}

	/// Stops: saves every canvas with changes, finishes the disk work and
	/// removes a temporary directory.
	fn stop(&mut self) {
		self.flush();
		self.worker.finish();
		if self.root.temporary {
			store::remove(&self.root.dir);
		}
	}
}

/// `doc`'s records as snapshot JSON.
fn encode(doc: &Doc) -> Bytes {
	let _span =
		tracing::debug_span!("canvas_snapshot", shapes = doc.records.shapes().len()).entered();
	Bytes::from(doc.records.to_snapshot().to_json())
}

/// The answer to open `id` of `canvas` by `client`.
fn snapshot_reply(doc: &Doc, id: u64, canvas: String, client: u64, snapshot: &Bytes) -> Reply {
	Reply::Snapshot {
		id,
		canvas,
		seq: doc.seq,
		applied: doc.clients.get(&client).copied().unwrap_or(0),
		snapshot: snapshot.clone(),
	}
}

/// Sends `reply` to every connection, encoding it once for all frame sinks.
fn broadcast<'a>(conns: impl IntoIterator<Item = &'a Conn>, reply: &Reply) {
	let mut encoded = None;
	for conn in conns {
		match &conn.sink {
			Sink::Frames(tx) => {
				if let Some(frame) = encoded.get_or_insert_with(|| frame(reply)) {
					let _ = tx.send(frame.clone());
				}
			},
			Sink::Values(put) => put(reply.clone()),
		}
	}
}
