//! Profiles: spans and events recorded as a Chrome trace (JSON array
//! format), for <https://ui.perfetto.dev> or `chrome://tracing`.
//!
//! [`start`] opens `<log dir>/<role>-<time>-<pid>.trace.json` and lets the
//! recorder see what its directives allow (by default every span and event
//! of our targets, `aiden_*` and the app's, with the app's extra
//! directives, [`Config::with_profile`](crate::Config::with_profile));
//! [`stop`] ends the recording at once and leaves the file to its writer,
//! which finishes it on its own thread ([`Stopping`]): stopping never waits
//! for the writer. `AIDEN_TRACE` starts one at [`init`](crate::init), the
//! control protocol's `trace start` and `trace stop` around an interaction.
//!
//! While nothing records, the recorder's filter declines every callsite, so
//! spans cost what they cost without it. While recording, entering or leaving
//! a span appends a mark to the thread's own buffer (an uncontended lock and
//! a push; a span's fields are formatted once, when it is created); the
//! `aiden-profile` thread turns the marks into JSON every 100 ms. A
//! profile stops by itself at 1 GiB. The ten newest profiles are kept.
//!
//! Threads are the system's thread ids, so a lane's spans and that
//! thread's stack samples share a track. While a profile records, the
//! sampler ([`crate::sample`]) takes the stacks of the threads that ran, every
//! millisecond; the writer adds them as V8 CPU profile events (`P`:
//! `Profile`, then `ProfileChunk`s of call-tree nodes and samples), which
//! Perfetto draws as each thread's samples and flame graphs. [`counter`]
//! values become counter tracks (`C`), such as the GPU time of each frame.
//! Fields a span records after it was entered ride on its end (`E`), whose
//! arguments trace viewers merge into the slice.
//!
//! [`start_summary`] records the same spans and stacks without a file: its
//! writer folds them into a [`Summary`] ([`crate::summary`]), for an app's
//! background profiling. One recording runs at a time; a trace started
//! meanwhile takes over and drops the summary.

use std::{
	fmt::{self, Write as _},
	fs::{self, File},
	io::{self, BufWriter, Write},
	path::{Path, PathBuf},
	sync::{
		Arc, LazyLock,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	thread::{self, JoinHandle},
	time::{Duration, Instant},
};

use parking_lot::{Mutex, RwLock};
use aiden_hash::HashMap;
use aiden_thread::{Builder, Qos};
use tracing::{
	Metadata, Subscriber,
	field::{Field, Visit},
	level_filters::LevelFilter,
	span::{Attributes, Id, Record},
	subscriber::Interest,
};
use tracing_subscriber::{
	Layer,
	filter::Targets,
	layer::{Context, Filter},
	registry::LookupSpan,
};

use crate::{
	dependency_level, max_level,
	native::HOME,
	summary::{self, Summary},
};

/// Bytes after which a profile stops by itself.
const LIMIT: u64 = 1 << 30;
/// Profiles kept in the log directory (the oldest go when one starts).
const KEEP: usize = 10;
/// How often the writer turns marks into JSON.
const INTERVAL: Duration = Duration::from_millis(100);

/// What a finished profile wrote ([`Stopping::wait`]).
#[derive(Clone, Debug)]
pub struct Recorded {
	/// The trace file.
	pub path:   PathBuf,
	/// Entries written (span begins and ends, events).
	pub events: u64,
	/// Its size.
	pub bytes:  u64,
}

/// Starts recording what `directives` allow, returning the trace file's
/// path.
///
/// `None` (`AIDEN_TRACE=1`, a bare `trace start`) records every span
/// and event of our targets, the app's extra profile directives and
/// dependencies' warnings.
///
/// # Errors
/// [`init`](crate::init) has not run, there is no log directory, the
/// directives do not parse, a profile is already recording, the last one's
/// writer is still finishing its file, or the file cannot be created.
pub fn start(directives: Option<&str>) -> Result<PathBuf, String> {
	let home = HOME
		.get()
		.ok_or_else(|| aiden_i18n::tr!("profile.not_initialized").into_owned())?;
	let dir = home
		.dir
		.as_deref()
		.ok_or_else(|| aiden_i18n::tr!("profile.no_log_directory", variable = &home.dir_var))?;
	let directives = directives.unwrap_or(home.profile.as_str());
	let filter = directives
		.parse::<Targets>()
		.map_err(|e| format!("{directives:?}: {e}"))?;
	let mut open = OPEN.lock();
	if let Some(Open::Trace { path, .. }) = open.as_ref() {
		return Err(aiden_i18n::tr!(
			"profile.already_recording",
			path = path.display().to_string()
		));
	}
	if let Some(Open::Summary { generation, writer }) = open.take() {
		take_over(generation, writer);
	}
	let finishing = || aiden_i18n::tr!("profile.finishing").into_owned();
	let mut capture = CAPTURE.try_lock().ok_or_else(finishing)?;
	if capture.is_some() || SUMMARY.lock().is_some() {
		return Err(finishing());
	}
	fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
	prune(dir);
	let stamp = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S");
	let path = dir.join(format!("{}-{stamp}-{}.trace.json", home.role, std::process::id()));
	let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
	let created = Capture::create(path.clone(), &home.role, generation)
		.map_err(|e| format!("{}: {e}", path.display()))?;
	*capture = Some(created);
	drop(capture);
	let dependencies = dependency_level(&filter, &home.ours);
	set_filter(Some(filter));
	crate::native::set_profile_dependencies(Some(dependencies));
	RECORDING.store(generation, Ordering::Relaxed);
	let sampler = crate::sample::start()
		.inspect_err(|e| tracing::warn!(error = %e, "the profile records no stack samples"))
		.ok();
	// Utility, not background: under a busy machine (a build) a background
	// writer starves, its marks and stacks pile up and a stopped profile
	// takes minutes to finish.
	let spawned = Builder::new("aiden-profile", Qos::Utility)
		.spawn(move || write_until_stopped(generation, sampler));
	match spawned {
		Ok(writer) => {
			*open = Some(Open::Trace { path: path.clone(), generation, writer });
			Ok(path)
		},
		Err(e) => {
			end_recording();
			let capture = CAPTURE.lock().take();
			if let Some(capture) = capture {
				capture.finish();
			}
			Err(aiden_i18n::tr!("profile.no_writer", detail = e.to_string()))
		},
	}
}

/// Stops the recording profile (`None` when none records, a summary
/// included): nothing more is recorded, and its writer finishes the file on
/// its own thread.
pub fn stop() -> Option<Stopping> {
	let Open::Trace { path, writer, .. } = OPEN.lock().take_if(|open| open.is_trace())? else {
		return None;
	};
	end_recording();
	writer.thread().unpark();
	Some(Stopping { path, writer })
}

/// Starts a summary recording, folded in memory into a [`Summary`].
///
/// It sees what the default directives allow (as [`start`] with `None`),
/// without a file ([`crate::summary`]); events, span fields and counters are
/// not kept. A trace started meanwhile ([`start`]) takes over and drops it.
///
/// # Errors
/// [`init`](crate::init) has not run, a profile or summary is already
/// recording, the last one's writer is still finishing, or the writer
/// thread cannot start.
pub fn start_summary() -> Result<(), String> {
	let home = HOME
		.get()
		.ok_or_else(|| aiden_i18n::tr!("profile.not_initialized").into_owned())?;
	let filter = home
		.profile
		.parse::<Targets>()
		.map_err(|e| format!("{:?}: {e}", home.profile))?;
	let mut open = OPEN.lock();
	if open.is_some() {
		return Err(aiden_i18n::tr!("profile.summary_already_recording").into_owned());
	}
	let finishing = || aiden_i18n::tr!("profile.finishing").into_owned();
	if CAPTURE.try_lock().ok_or_else(finishing)?.is_some() {
		return Err(finishing());
	}
	let mut summary = SUMMARY.lock();
	if summary.is_some() {
		return Err(finishing());
	}
	let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
	*summary = Some((generation, summary::Builder::new(now())));
	drop(summary);
	let dependencies = dependency_level(&filter, &home.ours);
	SUMMARIZING.store(true, Ordering::Relaxed);
	set_filter(Some(filter));
	crate::native::set_profile_dependencies(Some(dependencies));
	RECORDING.store(generation, Ordering::Relaxed);
	let sampler = crate::sample::start()
		.inspect_err(|e| tracing::warn!(error = %e, "the summary records no stack samples"))
		.ok();
	let spawned = Builder::new("aiden-profile", Qos::Utility)
		.spawn(move || summarize_until_stopped(generation, sampler));
	match spawned {
		Ok(writer) => {
			*open = Some(Open::Summary { generation, writer });
			Ok(())
		},
		Err(e) => {
			end_recording();
			SUMMARY.lock().take();
			Err(aiden_i18n::tr!("profile.no_writer", detail = e.to_string()))
		},
	}
}

/// Stops the summary recording (`None` when none records: none started, or
/// a trace took over); its writer finishes the [`Summary`] on its own
/// thread.
pub fn stop_summary() -> Option<Summarizing> {
	let Open::Summary { writer, .. } = OPEN.lock().take_if(|open| !open.is_trace())? else {
		return None;
	};
	end_recording();
	writer.thread().unpark();
	Some(Summarizing { writer })
}

/// Whether a summary (not a trace) records ([`start_summary`]).
pub fn summarizing() -> bool {
	SUMMARIZING.load(Ordering::Relaxed)
}

/// A stopped summary whose writer is naming its stacks ([`stop_summary`]).
#[derive(Debug)]
pub struct Summarizing {
	writer: JoinHandle<Option<Summary>>,
}

impl Summarizing {
	/// Waits for the summary; `None` when the writer did not finish it (a
	/// trace took over, the process exited, or the writer panicked).
	pub fn wait(self) -> Option<Summary> {
		self.writer.join().ok().flatten()
	}
}

/// Ends summary `generation` for a trace about to start: drops what it
/// folded and waits for its writer, so its sampler is gone before the
/// trace's starts.
fn take_over(generation: u64, writer: JoinHandle<Option<Summary>>) {
	SUMMARY.lock().take_if(|(number, _)| *number == generation);
	end_recording();
	writer.thread().unpark();
	let _ = writer.join();
	tracing::debug!("a trace took over the summary recording");
}

/// A stopped profile whose file its writer is finishing ([`stop`]).
#[derive(Debug)]
pub struct Stopping {
	/// The trace file.
	path:   PathBuf,
	/// The writer, which returns the finished file.
	writer: JoinHandle<Option<Recorded>>,
}

impl Stopping {
	/// The trace file being finished.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// Whether the writer is done: [`Stopping::wait`] returns at once.
	pub fn done(&self) -> bool {
		self.writer.is_finished()
	}

	/// Waits for the finished file; `None` when the writer did not finish
	/// it (the process finished it as it exited, or the writer panicked).
	pub fn wait(self) -> Option<Recorded> {
		self.writer.join().ok().flatten()
	}

	/// Deletes the file without waiting for it. The writer finishes it
	/// unseen: Unix keeps an open file that is removed until it is closed,
	/// as Windows does with the files std opens (shared for deletion).
	pub fn discard(self) {
		if let Err(e) = fs::remove_file(&self.path)
			&& e.kind() != io::ErrorKind::NotFound
		{
			tracing::debug!(path = %self.path.display(), error = %e, "cannot remove a profile");
		}
	}
}

/// Whether a profile records: windows time their GPU work for its counter
/// tracks meanwhile.
pub fn active() -> bool {
	number().is_some()
}

/// The recording profile's number (each profile takes the next one), so a
/// collector can tell one profile's frames from the previous one's; `None`
/// while none records.
pub fn number() -> Option<u64> {
	Some(RECORDING.load(Ordering::Relaxed)).filter(|&n| n != 0)
}

/// Records `value` of series `series` of counter `track` now, while a
/// profile records; nothing otherwise. Perfetto draws each series over the
/// timeline as the track `<track> <series>` (`frame gpu_ms`).
pub fn counter(track: &'static str, series: &'static str, value: f64) {
	if active() && !summarizing() {
		push(Mark { at: now(), kind: Kind::Counter(track, series, value) });
	}
}

/// Marks the profile stopped and has the recorder see nothing again.
fn end_recording() {
	RECORDING.store(0, Ordering::Relaxed);
	SUMMARIZING.store(false, Ordering::Relaxed);
	set_filter(None);
	crate::native::set_profile_dependencies(None);
}

/// The file the recording profile writes to (`None` for a summary).
pub fn recording() -> Option<PathBuf> {
	match OPEN.lock().as_ref()? {
		Open::Trace { path, .. } => Some(path.clone()),
		Open::Summary { .. } => None,
	}
}

/// Has the recording profile's writer write its marks so far out now (the
/// file stays open), without waiting for it.
pub(crate) fn flush_soon() {
	if let Some(Open::Trace { writer, .. }) = OPEN.lock().as_ref() {
		FLUSH.store(true, Ordering::Relaxed);
		writer.thread().unpark();
	}
}

/// Writes the recording profile's marks so far (the file stays open).
pub(crate) fn flush() {
	let mut capture = CAPTURE.lock();
	if let Some(open) = capture.as_mut() {
		let _ = open.drain();
		let _ = open.out.flush();
	}
}

/// Finishes the recording profile's file as the process exits, leaving the
/// filters alone; waits for a writer finishing a stopped one.
pub(crate) fn close() {
	OPEN.lock().take();
	RECORDING.store(0, Ordering::Relaxed);
	SUMMARY.lock().take();
	let capture = CAPTURE.lock().take();
	if let Some(capture) = capture {
		capture.finish();
	}
}

/// The recorder as a layer, behind its filter.
pub(crate) fn layer<S>() -> impl Layer<S>
where
	S: Subscriber + for<'a> LookupSpan<'a>,
{
	Recorder.with_filter(Gate)
}

/// What the recorder sees (`None`: nothing).
static FILTER: RwLock<Option<Targets>> = RwLock::new(None);

/// The recording profile or summary and its writer, while it records.
/// Never held for long, unlike [`CAPTURE`].
static OPEN: Mutex<Option<Open>> = Mutex::new(None);

/// A recording profile or summary ([`OPEN`]); each is numbered by
/// [`GENERATION`].
enum Open {
	/// A trace ([`start`]).
	Trace {
		/// Its file.
		path:       PathBuf,
		generation: u64,
		writer:     JoinHandle<Option<Recorded>>,
	},
	/// A summary ([`start_summary`]).
	Summary { generation: u64, writer: JoinHandle<Option<Summary>> },
}

impl Open {
	const fn is_trace(&self) -> bool {
		matches!(self, Self::Trace { .. })
	}

	const fn generation(&self) -> u64 {
		match self {
			Self::Trace { generation, .. } | Self::Summary { generation, .. } => *generation,
		}
	}
}

/// The open profile's file: its writer holds it while draining and
/// finishing it, so only the writer, [`flush`] and [`close`] wait for it.
static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);

/// The recording summary ([`start_summary`]) as its writer folds it, with
/// its [`GENERATION`]; held while folding, so a new recording cannot start
/// until the writer took what is left of the old one.
static SUMMARY: Mutex<Option<(u64, summary::Builder)>> = Mutex::new(None);

/// Whether the recording is a summary: the recorder keeps no fields, events
/// or counters.
static SUMMARIZING: AtomicBool = AtomicBool::new(false);

/// The recording profile's [`GENERATION`], 0 while none records
/// ([`number`]).
static RECORDING: AtomicU64 = AtomicU64::new(0);

/// Asks the writer to write its file's buffer out after its next drain
/// ([`flush_soon`]).
static FLUSH: AtomicBool = AtomicBool::new(false);

/// Counts profiles, so a writer thread outliving its profile stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The clock marks are taken on.
static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Every thread that recorded marks.
static LANES: Mutex<Vec<Arc<Lane>>> = Mutex::new(Vec::new());

thread_local! {
	/// This thread's lane.
	static LANE: Arc<Lane> = Lane::register();
}

/// Replaces the recorder's filter and has every callsite ask again.
fn set_filter(filter: Option<Targets>) {
	*FILTER.write() = filter;
	// Not under the lock: rebuilding asks `Gate` about every callsite.
	tracing::callsite::rebuild_interest_cache();
}

/// Whether the recorder's filter allows `meta`.
fn allows(meta: &Metadata<'_>) -> bool {
	FILTER
		.read()
		.as_ref()
		.is_some_and(|filter| filter.would_enable(meta.target(), meta.level()))
}

/// The recorder's filter.
struct Gate;

impl<S> Filter<S> for Gate {
	fn enabled(&self, meta: &Metadata<'_>, _: &Context<'_, S>) -> bool {
		allows(meta)
	}

	fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
		if allows(meta) {
			Interest::always()
		} else {
			Interest::never()
		}
	}

	fn max_level_hint(&self) -> Option<LevelFilter> {
		Some(FILTER.read().as_ref().map_or(LevelFilter::OFF, max_level))
	}
}

/// Nanoseconds since [`ORIGIN`]: the clock of marks and stack samples.
pub(crate) fn now() -> u64 {
	ORIGIN.elapsed().as_nanos() as u64
}

/// One thread's marks.
struct Lane {
	/// The thread's system id ([`crate::sample::current_tid`]), which its
	/// stack samples carry too.
	tid:   u64,
	/// Its name.
	name:  Box<str>,
	/// Marks not yet written.
	marks: Mutex<Vec<Mark>>,
}

impl Lane {
	/// A lane for the calling thread, listed in [`LANES`].
	fn register() -> Arc<Self> {
		let tid = crate::sample::current_tid();
		let name = thread::current()
			.name()
			.map_or_else(|| format!("thread {tid}"), str::to_owned);
		let lane = Arc::new(Self { tid, name: name.into(), marks: Mutex::new(Vec::new()) });
		LANES.lock().push(Arc::clone(&lane));
		lane
	}
}

/// Appends `mark` to the calling thread's lane (nothing while the thread
/// is being torn down).
fn push(mark: Mark) {
	let _ = LANE.try_with(|lane| lane.marks.lock().push(mark));
}

/// Every lane that may hold marks; a finished thread's lane goes once it
/// is empty.
fn lanes() -> Vec<Arc<Lane>> {
	let mut lanes = LANES.lock();
	lanes.retain(|lane| Arc::strong_count(lane) > 1 || !lane.marks.lock().is_empty());
	lanes.clone()
}

/// A span entered or left, an event or a counter's value.
pub(crate) struct Mark {
	/// When ([`now`]).
	pub(crate) at:   u64,
	/// What happened.
	pub(crate) kind: Kind,
}

/// What a [`Mark`] records.
pub(crate) enum Kind {
	/// A span entered (its callsite), with its fields as JSON members.
	Begin(&'static Metadata<'static>, Option<Arc<str>>),
	/// A span left, with all its fields when it recorded some since it was
	/// entered.
	End(Option<Arc<str>>),
	/// An event (its callsite): its message and its other fields as JSON
	/// members.
	Event(&'static Metadata<'static>, Box<str>, Box<str>),
	/// A counter series' value ([`counter`]): track, series, value.
	Counter(&'static str, &'static str, f64),
}

/// A span's fields as JSON members (`"k":v,…`), kept in its extensions.
struct SpanArgs {
	members:  Arc<str>,
	/// Fields were recorded since it was last entered: its end carries
	/// them.
	recorded: AtomicBool,
}

/// The recorder.
struct Recorder;

impl<S> Layer<S> for Recorder
where
	S: Subscriber + for<'a> LookupSpan<'a>,
{
	fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
		if attrs.fields().is_empty() || summarizing() {
			return;
		}
		let mut args = Args::default();
		attrs.record(&mut args);
		if let Some(span) = ctx.span(id) {
			span
				.extensions_mut()
				.insert(SpanArgs { members: args.members.into(), recorded: AtomicBool::new(false) });
		}
	}

	fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
		if summarizing() {
			return;
		}
		let Some(span) = ctx.span(id) else { return };
		let mut extensions = span.extensions_mut();
		let mut args = Args::default();
		if let Some(old) = extensions.remove::<SpanArgs>() {
			args.members.push_str(&old.members);
		}
		values.record(&mut args);
		extensions
			.insert(SpanArgs { members: args.members.into(), recorded: AtomicBool::new(true) });
	}

	fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
		if summarizing() {
			return;
		}
		let at = now();
		let meta = event.metadata();
		let mut args = Args::default();
		event.record(&mut args);
		args.key("level");
		quote(&mut args.members, meta.level().as_str());
		let message = args.message.unwrap_or_else(|| meta.name().to_owned());
		let mark = Mark { at, kind: Kind::Event(meta, message.into(), args.members.into()) };
		if args.has_counters {
			let _ = LANE.try_with(|lane| {
				let mut marks = lane.marks.lock();
				marks.push(mark);
				event.record(&mut EventCounters { at, marks: &mut marks });
			});
		} else {
			push(mark);
		}
	}

	fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
		let at = now();
		let Some(span) = ctx.span(id) else { return };
		let args = span.extensions().get::<SpanArgs>().map(|a| {
			a.recorded.store(false, Ordering::Relaxed);
			Arc::clone(&a.members)
		});
		push(Mark { at, kind: Kind::Begin(span.metadata(), args) });
	}

	fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
		let at = now();
		// `Filtered` has already checked that this ID exists and is enabled.
		let args = if summarizing() {
			None
		} else {
			ctx.span(id).and_then(|span| {
				span
					.extensions()
					.get::<SpanArgs>()
					.filter(|a| a.recorded.swap(false, Ordering::Relaxed))
					.map(|a| Arc::clone(&a.members))
			})
		};
		push(Mark { at, kind: Kind::End(args) });
	}
}

/// Fields as JSON members; an event's `message` apart.
#[derive(Default)]
struct Args {
	/// `"k":v,…`.
	members:      String,
	/// The event's message.
	message:      Option<String>,
	/// A numeric counter field to record with this event.
	has_counters: bool,
}

impl Args {
	/// Starts member `key`.
	fn key(&mut self, key: &str) {
		if !self.members.is_empty() {
			self.members.push(',');
		}
		quote(&mut self.members, key);
		self.members.push(':');
	}
}

impl Visit for Args {
	fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
		let text = format!("{value:?}");
		if field.name() == "message" {
			self.message = Some(text);
		} else {
			self.key(field.name());
			quote(&mut self.members, &text);
		}
	}

	fn record_str(&mut self, field: &Field, value: &str) {
		if field.name() == "message" {
			self.message = Some(value.to_owned());
		} else {
			self.key(field.name());
			quote(&mut self.members, value);
		}
	}

	fn record_i64(&mut self, field: &Field, value: i64) {
		self.key(field.name());
		self
			.members
			.push_str(value.format_into(&mut fmt::NumBuffer::new()));
	}

	fn record_u64(&mut self, field: &Field, value: u64) {
		self.key(field.name());
		self
			.members
			.push_str(value.format_into(&mut fmt::NumBuffer::new()));
	}

	fn record_f64(&mut self, field: &Field, value: f64) {
		self.key(field.name());
		self.has_counters |= field.name().starts_with("counter.");
		if value.is_finite() {
			let _ = write!(self.members, "{value}");
		} else {
			quote(&mut self.members, &value.to_string());
		}
	}

	fn record_bool(&mut self, field: &Field, value: bool) {
		self.key(field.name());
		let _ = write!(self.members, "{value}");
	}
}

/// Lets presentation callbacks emit `counter.<track>.<series>` f64 fields under
/// the event's lane lock.
struct EventCounters<'a> {
	at:    u64,
	marks: &'a mut Vec<Mark>,
}

impl Visit for EventCounters<'_> {
	fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}

	fn record_f64(&mut self, field: &Field, value: f64) {
		if let Some((track, series)) = field
			.name()
			.strip_prefix("counter.")
			.and_then(|s| s.split_once('.'))
		{
			self
				.marks
				.push(Mark { at: self.at, kind: Kind::Counter(track, series, value) });
		}
	}
}

/// Appends `text` to `out` as a JSON string.
fn quote(out: &mut String, text: &str) {
	out.push('"');
	for c in text.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			c if c < ' ' => {
				let _ = write!(out, "\\u{:04x}", c as u32);
			},
			c => out.push(c),
		}
	}
	out.push('"');
}

/// A profile being written.
struct Capture {
	/// The trace file.
	path:       PathBuf,
	/// Its writer.
	out:        BufWriter<File>,
	/// When it started ([`now`]): earlier marks belong to a previous one.
	from:       u64,
	/// The process id entries carry.
	pid:        u32,
	/// Threads whose names were written.
	named:      Vec<u64>,
	/// Entries written.
	events:     u64,
	/// Bytes written.
	bytes:      u64,
	/// Which profile this is ([`GENERATION`]).
	generation: u64,
	/// One entry being formatted.
	entry:      String,
	/// Each sampled thread's call tree as written so far, by thread.
	trees:      HashMap<u64, Tree>,
	/// The call-frame names of stacks' addresses: function and module.
	frames:     HashMap<usize, (Box<str>, Box<str>)>,
	/// The names the sampler found for threads.
	threads:    HashMap<u64, String>,
}

/// A sampled thread's stacks as a call tree: the nodes its `ProfileChunk`
/// events defined so far.
#[derive(Default)]
struct Tree {
	/// Node ids (from 1) by parent node (0 for none) and address.
	nodes:   HashMap<(u32, usize), u32>,
	/// The time of its last sample written (µs).
	last:    u64,
	/// Lets the recording test keep its worker alive until it has actually been
	/// sampled.
	#[cfg(test)]
	samples: usize,
}

/// A node a chunk adds to a thread's call tree: its id, its parent's (0 for
/// none) and its address.
type NewNode = (u32, u32, usize);

impl Capture {
	/// Creates the file at `path` and writes its opening and the process's
	/// name, `role`.
	fn create(path: PathBuf, role: &str, generation: u64) -> io::Result<Self> {
		let out = BufWriter::with_capacity(1 << 20, File::create(&path)?);
		let mut capture = Self {
			path,
			out,
			from: now(),
			pid: std::process::id(),
			named: Vec::new(),
			events: 0,
			bytes: 0,
			generation,
			entry: String::new(),
			trees: HashMap::default(),
			frames: HashMap::default(),
			threads: HashMap::default(),
		};
		capture.out.write_all(b"[")?;
		capture.bytes = 1;
		let pid = capture.pid;
		capture.entry(|e| {
			e.push_str(r#"{"ph":"M","name":"process_name","pid":"#);
			let _ = write!(e, r#"{pid},"args":{{"name":"#);
			quote(e, role);
			e.push_str("}}");
		})?;
		Ok(capture)
	}

	/// Writes one entry that `fill` formats.
	fn entry(&mut self, fill: impl FnOnce(&mut String)) -> io::Result<()> {
		self.entry.clear();
		self
			.entry
			.push_str(if self.events == 0 { "\n" } else { ",\n" });
		fill(&mut self.entry);
		self.out.write_all(self.entry.as_bytes())?;
		self.events += 1;
		self.bytes += self.entry.len() as u64;
		Ok(())
	}

	/// Writes every lane's marks and the stacks sampled since the last
	/// drain.
	fn drain(&mut self) -> io::Result<()> {
		self.drain_lanes()?;
		self.drain_samples()
	}

	/// Writes a `thread_name` entry for thread `tid` unless one was.
	fn name_thread(&mut self, tid: u64, name: &str) -> io::Result<()> {
		if self.named.contains(&tid) {
			return Ok(());
		}
		self.named.push(tid);
		let pid = self.pid;
		self.entry(|e| {
			let _ = write!(
				e,
				r#"{{"ph":"M","name":"thread_name","pid":{pid},"tid":{tid},"args":{{"name":"#
			);
			quote(e, name);
			e.push_str("}}");
		})
	}

	/// Writes every lane's marks since the last drain.
	fn drain_lanes(&mut self) -> io::Result<()> {
		for lane in lanes() {
			let marks = std::mem::take(&mut *lane.marks.lock());
			if marks.is_empty() {
				continue;
			}
			let (pid, tid) = (self.pid, lane.tid);
			self.name_thread(tid, &lane.name)?;
			let from = self.from;
			for mark in marks.iter().filter(|mark| mark.at >= from) {
				let ts = mark.at - from;
				let (us, ns) = (ts / 1000, ts % 1000);
				self.entry(|e| {
					let phase = match mark.kind {
						Kind::Begin(..) => "B",
						Kind::End(_) => "E",
						Kind::Event(..) => "i",
						Kind::Counter(..) => "C",
					};
					let _ = write!(e, r#"{{"ph":"{phase}","pid":{pid},"tid":{tid},"ts":{us}.{ns:03}"#);
					match &mark.kind {
						Kind::Begin(meta, args) => {
							e.push_str(r#","name":"#);
							quote(e, meta.name());
							e.push_str(r#","cat":"#);
							quote(e, meta.target());
							if let Some(args) = args {
								let _ = write!(e, r#","args":{{{args}}}"#);
							}
						},
						Kind::End(args) => {
							if let Some(args) = args {
								let _ = write!(e, r#","args":{{{args}}}"#);
							}
						},
						Kind::Event(meta, message, args) => {
							e.push_str(r#","s":"t","name":"#);
							quote(e, message);
							e.push_str(r#","cat":"#);
							quote(e, meta.target());
							let _ = write!(e, r#","args":{{{args}}}"#);
						},
						Kind::Counter(track, series, value) => {
							e.push_str(r#","name":"#);
							quote(e, track);
							e.push_str(r#","args":{"#);
							quote(e, series);
							let value = if value.is_finite() { *value } else { 0.0 };
							let _ = write!(e, ":{value}}}");
						},
					}
					e.push('}');
				})?;
			}
		}
		Ok(())
	}

	/// Writes the stacks sampled since the last drain, each thread's as
	/// a V8 CPU profile: a `Profile` entry starting it, then a
	/// `ProfileChunk` adding the call-tree nodes its new stacks need, the
	/// leaf node of each and the µs since the one before.
	fn drain_samples(&mut self) -> io::Result<()> {
		let samples = crate::sample::take();
		for (tid, name) in &samples.names {
			self.threads.entry(*tid).or_insert_with(|| name.clone());
		}
		let from = self.from;
		let mut stacks: Vec<&crate::sample::Stack> =
			samples.stacks.iter().filter(|s| s.at >= from).collect();
		// By thread, each thread's in the order taken (a stable sort).
		stacks.sort_by_key(|stack| stack.tid);
		for thread in stacks.chunk_by(|a, b| a.tid == b.tid) {
			let tid = thread[0].tid;
			let first = (thread[0].at - from) / 1000;
			if !self.trees.contains_key(&tid) {
				let name = self
					.threads
					.get(&tid)
					.cloned()
					.unwrap_or_else(|| format!("thread {tid}"));
				self.name_thread(tid, &name)?;
				let pid = self.pid;
				self.entry(|e| {
					let _ = write!(
						e,
						r#"{{"ph":"P","name":"Profile","id":"{tid:#x}","pid":{pid},"tid":{tid},"ts":{first},"args":{{"data":{{"startTime":{first}}}}}}}"#
					);
				})?;
				self
					.trees
					.insert(tid, Tree { last: first, ..Tree::default() });
			}
			let tree = self.trees.get_mut(&tid).expect("inserted above");
			#[cfg(test)]
			{
				tree.samples += thread.len();
			}
			let mut added: Vec<NewNode> = Vec::new();
			let mut leaves = Vec::with_capacity(thread.len());
			let mut deltas = Vec::with_capacity(thread.len());
			for stack in thread {
				let frames = samples.frames_of(stack);
				let mut parent = 0;
				// Outermost first; a return address names its call (one byte
				// back), the innermost address its own instruction.
				for (depth, &address) in frames.iter().enumerate().rev() {
					let address = if depth == 0 {
						address
					} else {
						address.saturating_sub(1)
					};
					let next = u32::try_from(tree.nodes.len() + 1).unwrap_or(u32::MAX);
					let id = *tree.nodes.entry((parent, address)).or_insert_with(|| {
						added.push((next, parent, address));
						next
					});
					parent = id;
				}
				let us = (stack.at - from) / 1000;
				leaves.push(parent);
				deltas.push(us.saturating_sub(tree.last));
				tree.last = us.max(tree.last);
			}
			let nodes = self.nodes_json(&added);
			let pid = self.pid;
			self.entry(|e| {
				let _ = write!(
					e,
					r#"{{"ph":"P","name":"ProfileChunk","id":"{tid:#x}","pid":{pid},"tid":{tid},"ts":{first},"args":{{"data":{{"cpuProfile":{{"nodes":[{nodes}],"samples":["#
				);
				join(e, &leaves);
				e.push_str(r#"]},"timeDeltas":["#);
				join(e, &deltas);
				e.push_str("]}}}");
			})?;
		}
		Ok(())
	}

	/// `nodes` as the members of a `cpuProfile`'s `nodes` array, each with
	/// its call frame's function and module ([`Self::frame`]).
	fn nodes_json(&mut self, nodes: &[NewNode]) -> String {
		let mut json = String::new();
		for &(id, parent, address) in nodes {
			if !json.is_empty() {
				json.push(',');
			}
			let _ = write!(json, r#"{{"id":{id},"#);
			if parent != 0 {
				let _ = write!(json, r#""parent":{parent},"#);
			}
			let (function, module) = self.frame(address);
			json.push_str(r#""callFrame":{"functionName":"#);
			quote(&mut json, function);
			json.push_str(r#","url":"#);
			quote(&mut json, module);
			json.push_str("}}");
		}
		json
	}

	/// The function and module names of the code at `address`, looked up
	/// once ([`crate::sample::symbol`]): the symbol where the module names
	/// one, else the offset in the module (`0x1a2b`) to resolve against its
	/// symbols, else the address itself.
	fn frame(&mut self, address: usize) -> (&str, &str) {
		let (function, module) =
			self
				.frames
				.entry(address)
				.or_insert_with(|| match crate::sample::symbol(address) {
					Some(symbol) => (
						symbol
							.name
							.unwrap_or_else(|| format!("{:#x}", symbol.offset))
							.into(),
						symbol.module.into(),
					),
					None => (format!("{address:#x}").into(), "".into()),
				});
		(function, module)
	}

	/// Writes the last marks and stacks and closes the file.
	fn finish(mut self) -> Recorded {
		let _ = self.drain();
		let _ = self.out.write_all(b"\n]\n");
		let _ = self.out.flush();
		Recorded { path: self.path, events: self.events, bytes: self.bytes + 3 }
	}
}

/// The writer thread of profile `generation`: drains every [`INTERVAL`]
/// until that profile stops, stopping it when its file fails or passes
/// [`LIMIT`]; then stops `sampler` and finishes the file, returning it
/// (`None` when [`close`] finished it first).
fn write_until_stopped(
	generation: u64,
	sampler: Option<crate::sample::Running>,
) -> Option<Recorded> {
	crate::sample::quiet(crate::sample::current_tid());
	loop {
		// [`stop`] and [`flush_soon`] wake it early.
		thread::park_timeout(INTERVAL);
		if RECORDING.load(Ordering::Relaxed) != generation {
			break;
		}
		let mut capture = CAPTURE.lock();
		let open = capture.as_mut().filter(|c| c.generation == generation)?;
		let mut failed = open.drain().err();
		if failed.is_none() && FLUSH.swap(false, Ordering::Relaxed) {
			failed = open.out.flush().err();
		}
		if failed.is_none() && open.bytes < LIMIT {
			continue;
		}
		let path = open.path.clone();
		drop(capture);
		// Unless [`stop`] just took it.
		if OPEN
			.lock()
			.take_if(|open| open.generation() == generation)
			.is_some()
		{
			end_recording();
		}
		if let Some(e) = failed {
			tracing::warn!(path = %path.display(), error = %e, "profile stopped");
		} else {
			tracing::warn!(path = %path.display(), "profile stopped at 1 GiB");
		}
		break;
	}
	// The sampler's last stacks, then the file, under the lock: [`close`]
	// waits for it.
	drop(sampler);
	let mut capture = CAPTURE.lock();
	Some(capture.take_if(|c| c.generation == generation)?.finish())
}

/// The writer thread of summary `generation`: folds the marks and stacks
/// into its [`SUMMARY`] every [`INTERVAL`] until it stops; then stops
/// `sampler`, folds the rest and names the stacks, returning the summary
/// (`None` when a trace took over or [`close`] dropped it).
fn summarize_until_stopped(
	generation: u64,
	sampler: Option<crate::sample::Running>,
) -> Option<Summary> {
	crate::sample::quiet(crate::sample::current_tid());
	let fold = |builder: &mut summary::Builder| {
		for lane in lanes() {
			let marks = std::mem::take(&mut *lane.marks.lock());
			if !marks.is_empty() {
				builder.marks(lane.tid, &lane.name, &marks);
			}
		}
		builder.samples(&crate::sample::take());
	};
	loop {
		// [`stop_summary`] and [`take_over`] wake it early.
		thread::park_timeout(INTERVAL);
		let mut summary = SUMMARY.lock();
		let (_, builder) = summary
			.as_mut()
			.filter(|(number, _)| *number == generation)?;
		if RECORDING.load(Ordering::Relaxed) != generation {
			break;
		}
		fold(builder);
	}
	// The sampler's last stacks, then the rest under the lock: a new
	// recording waits for it.
	drop(sampler);
	let mut summary = SUMMARY.lock();
	let (_, mut builder) = summary.take_if(|(number, _)| *number == generation)?;
	fold(&mut builder);
	drop(summary);
	Some(builder.finish(now()))
}

/// Appends `values` to `out`, comma-separated.
fn join<T: fmt::Display>(out: &mut String, values: &[T]) {
	for (i, value) in values.iter().enumerate() {
		if i > 0 {
			out.push(',');
		}
		let _ = write!(out, "{value}");
	}
}

/// Deletes all but the newest `KEEP - 1` profiles in `dir`, making room for
/// one more.
fn prune(dir: &Path) {
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let mut traces: Vec<(std::time::SystemTime, PathBuf)> = entries
		.filter_map(Result::ok)
		.filter(|entry| entry.file_name().to_string_lossy().ends_with(".trace.json"))
		.filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
		.collect();
	traces.sort_unstable_by_key(|(modified, _)| std::cmp::Reverse(*modified));
	for (_, path) in traces.into_iter().skip(KEEP - 1) {
		let _ = fs::remove_file(path);
	}
}

#[cfg(test)]
mod tests {
	use serde_json::Value;
	use tracing_subscriber::layer::SubscriberExt;

	use super::*;

	/// Keeps a CPU busy for `time`, in a frame the stack samples name.
	#[inline(never)]
	fn spin_for_profile(time: Duration) {
		let end = Instant::now() + time;
		let mut x = 1_u64;
		while Instant::now() < end {
			x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
		}
	}

	/// Held by each test that records: recordings are process-wide.
	static RECORDS: Mutex<()> = Mutex::new(());

	#[test]
	fn a_profile_is_valid_chrome_json() {
		const SAMPLES: usize = 64;
		let _alone = RECORDS.lock();
		let dir = tempfile::tempdir().expect("dir");
		let _ = HOME.set(crate::native::Home::scratch(dir.path()));
		let dispatch = tracing::Dispatch::new(tracing_subscriber::registry().with(layer()));
		let path = tracing::dispatcher::with_default(&dispatch, || {
			let path = start(Some("aiden_trace=trace")).expect("start");
			assert!(start(None).is_err(), "one profile at a time");
			{
				let _frame = tracing::trace_span!("frame", n = 1_u64, label = "a \"b\"").entered();
				tracing::trace!(bytes = 3_u64, "read");
				let _inner = tracing::trace_span!("paint").entered();
				// Known only once its work is done: its end carries it.
				let style = tracing::trace_span!("style", restyled = tracing::field::Empty).entered();
				style.record("restyled", 7_u64);
			}
			let worker = dispatch.clone();
			let spinner = Builder::new("worker", Qos::User)
				.spawn(move || {
					tracing::dispatcher::with_default(&worker, || {
						let _job = tracing::debug_span!("job").entered();
						counter("frame", "gpu_ms", 2.5);
					});
					let tid = crate::sample::current_tid();
					let deadline = Instant::now() + Duration::from_secs(10);
					loop {
						spin_for_profile(Duration::from_millis(25));
						if CAPTURE
							.lock()
							.as_ref()
							.and_then(|c| c.trees.get(&tid))
							.is_some_and(|t| t.samples >= SAMPLES)
						{
							break tid;
						}
						assert!(Instant::now() < deadline, "the sampler did not capture the worker");
					}
				})
				.expect("spawn")
				.join()
				.expect("join");
			// Filtered out by the directives.
			tracing::trace!(target: "elsewhere", "not recorded");
			// Asked to, the writer writes its buffer out; nobody waits for it.
			flush_soon();
			let deadline = Instant::now() + Duration::from_secs(10);
			while fs::metadata(&path).map_or(0, |meta| meta.len()) == 0 {
				assert!(Instant::now() < deadline, "the writer did not write the file out");
				thread::sleep(Duration::from_millis(5));
			}
			// The writer busy with the file: stopping does not wait for it.
			let busy = CAPTURE.lock();
			let stopping = stop().expect("recording");
			assert_eq!(stopping.path(), path);
			assert!(stop().is_none());
			assert!(!active());
			assert_eq!(recording(), None);
			assert!(!stopping.done(), "the writer waits for the file");
			assert!(start(None).is_err(), "the last profile is still being written");
			// Stopped: nothing more is recorded.
			let _late = tracing::trace_span!("late").entered();
			counter("frame", "gpu_ms", 9.0);
			drop(busy);
			let recorded = stopping.wait().expect("finished");
			assert_eq!(recorded.path, path);
			(path, spinner)
		});
		let (path, spinner) = path;
		let text = fs::read_to_string(&path).expect("trace");
		let entries: Vec<Value> = serde_json::from_str(&text).expect("valid JSON");
		let names: Vec<&str> = entries
			.iter()
			.filter(|e| !["M", "E", "P", "C"].contains(&e["ph"].as_str().unwrap_or_default()))
			.filter_map(|e| e["name"].as_str())
			.collect();
		assert_eq!(names, ["frame", "read", "paint", "style", "job"]);
		assert!(
			entries
				.iter()
				.any(|e| e["ph"] == "E" && e["args"]["restyled"] == 7),
			"a field recorded after the enter rides on the end"
		);
		let counters: Vec<(&str, f64)> = entries
			.iter()
			.filter(|e| e["ph"] == "C")
			.map(|e| (e["name"].as_str().unwrap(), e["args"]["gpu_ms"].as_f64().unwrap()))
			.collect();
		assert_eq!(counters, [("frame", 2.5)], "recorded only while recording");
		// The spinning thread's stacks: a `Profile`, then chunks whose
		// samples name nodes they (or earlier chunks) define, one time delta
		// each.
		let chunks: Vec<&Value> = entries
			.iter()
			.filter(|e| e["ph"] == "P" && e["tid"] == spinner && e["name"] == "ProfileChunk")
			.collect();
		assert!(
			entries
				.iter()
				.any(|e| e["name"] == "Profile" && e["tid"] == spinner),
			"the spinner's samples start with a Profile"
		);
		let mut nodes = std::collections::BTreeMap::new();
		let mut samples = 0;
		for chunk in &chunks {
			let data = &chunk["args"]["data"];
			for node in data["cpuProfile"]["nodes"].as_array().unwrap() {
				let name = node["callFrame"]["functionName"]
					.as_str()
					.unwrap()
					.to_owned();
				nodes.insert(node["id"].as_u64().unwrap(), name);
			}
			let leaves = data["cpuProfile"]["samples"].as_array().unwrap();
			assert_eq!(leaves.len(), data["timeDeltas"].as_array().unwrap().len());
			for leaf in leaves {
				assert!(nodes.contains_key(&leaf.as_u64().unwrap()), "a sample names a node");
			}
			samples += leaves.len();
		}
		assert!(samples >= SAMPLES, "the trace retained only {samples} spinner samples");
		// Windows frames carry their module and offset, no names.
		if cfg!(unix) {
			assert!(
				nodes.values().any(|name| name.contains("spin_for_profile")),
				"frames are named: {:?}",
				nodes.values().take(20).collect::<Vec<_>>()
			);
		}
		let frame = entries
			.iter()
			.find(|e| e["name"] == "frame")
			.expect("frame");
		assert_eq!(frame["args"]["n"], 1);
		assert_eq!(frame["args"]["label"], "a \"b\"");
		let read = entries.iter().find(|e| e["name"] == "read").expect("read");
		assert_eq!((read["ph"].as_str(), read["args"]["bytes"].as_u64()), (Some("i"), Some(3)));
		// Every lane's begins and ends pair up, and threads are named.
		for tid in entries.iter().filter_map(|e| e["tid"].as_u64()) {
			let count = |ph: &str| {
				entries
					.iter()
					.filter(|e| e["tid"] == tid && e["ph"] == ph)
					.count()
			};
			assert_eq!(count("B"), count("E"), "lane {tid}");
		}
		assert!(
			entries
				.iter()
				.any(|e| e["name"] == "thread_name" && e["args"]["name"] == "worker")
		);
	}

	#[test]
	fn a_summary_times_spans_and_folds_stacks() {
		const SAMPLES: u64 = 32;
		let _alone = RECORDS.lock();
		let dir = tempfile::tempdir().expect("dir");
		let _ = HOME.set(crate::native::Home::scratch(dir.path()));
		let dispatch = tracing::Dispatch::new(tracing_subscriber::registry().with(layer()));
		let summary = tracing::dispatcher::with_default(&dispatch, || {
			start_summary().expect("start");
			assert!(start_summary().is_err(), "one recording at a time");
			assert!(summarizing() && active());
			assert_eq!(recording(), None, "a summary has no file");
			assert!(stop().is_none(), "stopping a trace leaves a summary alone");
			{
				let _outer = tracing::trace_span!("outer").entered();
				thread::sleep(Duration::from_millis(5));
				for _ in 0..2 {
					let _inner = tracing::trace_span!("inner").entered();
					thread::sleep(Duration::from_millis(5));
				}
			}
			let worker = dispatch.clone();
			Builder::new("pool-3", Qos::User)
				.spawn(move || {
					tracing::dispatcher::with_default(&worker, || {
						let _job = tracing::debug_span!("job").entered();
						let tid = crate::sample::current_tid();
						let deadline = Instant::now() + Duration::from_secs(10);
						while SUMMARY
							.lock()
							.as_ref()
							.is_none_or(|(_, builder)| builder.sampled(tid) < SAMPLES)
						{
							spin_for_profile(Duration::from_millis(25));
							assert!(Instant::now() < deadline, "the sampler did not capture the worker");
						}
					});
				})
				.expect("spawn")
				.join()
				.expect("join");
			let summary = stop_summary()
				.expect("summarizing")
				.wait()
				.expect("summary");
			assert!(!active() && !summarizing());
			// A trace takes over a summary, which is then gone.
			start_summary().expect("start again");
			let path = start(Some("aiden_trace=trace")).expect("a trace takes over");
			assert!(!summarizing());
			assert!(stop_summary().is_none());
			let stopping = stop().expect("the trace records");
			assert_eq!(stopping.path(), path);
			stopping.wait().expect("finished");
			summary
		});
		let span = |name: &str| {
			summary
				.threads
				.iter()
				.flat_map(|t| &t.spans)
				.find(|s| s.name == name)
				.unwrap_or_else(|| panic!("no {name} span"))
		};
		let (outer, inner) = (span("outer"), span("inner"));
		assert_eq!((outer.count, inner.count), (1, 2));
		assert!(inner.total >= Duration::from_millis(10));
		assert_eq!(
			outer.total.checked_sub(outer.own),
			Some(inner.total),
			"self time leaves the nested spans out"
		);
		assert!(outer.own >= Duration::from_millis(5));
		let pool = summary
			.threads
			.iter()
			.find(|t| t.name == "pool-*")
			.expect("the pool's threads fold into one role");
		assert_eq!(
			pool
				.spans
				.iter()
				.map(|s| (s.name, s.count))
				.collect::<Vec<_>>(),
			[("job", 1)]
		);
		assert!(pool.samples >= SAMPLES && pool.busy > 0);
		assert_eq!(pool.samples, pool.stacks.iter().map(|s| s.samples).sum::<u64>());
		if cfg!(unix) {
			assert!(
				pool.stacks.iter().flat_map(|s| &s.frames).any(|&i| {
					summary.frames[i as usize]
						.function
						.contains("spin_for_profile")
				}),
				"stacks name their functions"
			);
		}
	}

	#[test]
	fn quoting_escapes_json() {
		let mut out = String::new();
		quote(&mut out, "a \"b\"\\\n\u{1}é");
		assert_eq!(out, r#""a \"b\"\\\n\u0001é""#);
	}
}
