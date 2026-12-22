//! Process profiling: samples a running process's call stacks with the
//! platform's profiler and reads them into a [`Profile`] to draw a flame
//! graph from.
//!
//! - macOS: `/usr/bin/sample` (every thread every millisecond, symbols read by
//!   `CoreSymbolication`); the profile is its report, kept as written.
//! - Linux: `perf record` (on-CPU samples at 999 Hz with call graphs) read back
//!   through `perf script`; needs `perf` installed and a
//!   `kernel.perf_event_paranoid` that lets the user profile the process.
//! - Windows: an in-process sampler: every thread is suspended in turn, its
//!   stack walked and its frames named by `DbgHelp` (PDBs found beside the
//!   binaries or through `_NT_SYMBOL_PATH`).
//! - Headless runs, whose process monitors show the synthetic process table
//!   (`aiden_procs::synthetic`): no profiler, the same folded profile every
//!   time (its `synthetic` recorder).
//!
//! Linux and Windows write the stacks as folded text ([`folded`]: one
//! `thread;outer;…;inner count` line per distinct stack after a `# key: value`
//! header). Chrome/V8 `.cpuprofile` JSON files are also supported: sample
//! deltas become microsecond stack weights (sample counts when deltas are
//! absent or all zero), and source URLs and positions identify frames.
//! [`load`] reads these formats back, and [`Parser`] reads them as their
//! text arrives in pieces (a file hub's, a pipe's). Rust symbols are demangled
//! (legacy and v0, hashes dropped); the platform tools demangle C++ and
//! Swift themselves.
//!
//! A [`Recording`] runs the profiler on a thread of its own and wakes the
//! caller once the profile is read; [`Recording::stop`] ends sampling early
//! and keeps what was sampled. The model ([`Profile`], [`Tree`]) builds on
//! every target; recording exists outside the browser and samples where
//! [`SUPPORTED`] is true.
//!
//! ```no_run
//! # #[cfg(target_os = "macos")]
//! # {
//! use std::time::Duration;
//!
//! use aiden_thread::Wake;
//! use aiden::profiling::{Recording, Shape};
//!
//! let out = std::env::temp_dir().join("aiden.sample.txt");
//! let recording = Recording::start(4242, Duration::from_secs(5), out, Wake::Noop);
//! std::thread::sleep(Duration::from_secs(6));
//! if let Some(Ok(profile)) = recording.take() {
//! 	let tree = profile.tree(Shape { hide_idle: true, ..Shape::default() });
//! 	println!("{} samples on CPU", tree.nodes[0].total);
//! }
//! # }
//! ```

mod chrome_trace;
mod cpuprofile;
#[cfg(test)]
mod cpuprofile_tests;
mod firefox;
pub mod folded;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
mod model;
mod perf_script;
mod pprof;
#[cfg(native)]
mod record;
pub mod sample;
mod speedscope;
mod symbol;
#[cfg(native)]
mod synthetic;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod win;

use std::{fmt, io, path::Path};

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) use self::record::Job;
#[cfg(native)]
pub use self::record::{Phase, Recording};
pub use self::{
	model::{Builder, Frame, Function, Label, Meta, Node, Profile, Shape, Stack, Tree},
	symbol::{compact, demangle, is_idle, short},
};

/// Whether this target can record profiles ([`Recording`] samples
/// something).
pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux", windows));

/// The file extension a recording on this platform writes: `sample.txt`
/// (the `sample` report) on macOS, `folded` elsewhere.
pub const EXTENSION: &str = if cfg!(target_os = "macos") {
	"sample.txt"
} else {
	"folded"
};

/// Why a profile could not be recorded or read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
	/// The process is gone (it exited before or while it was sampled).
	Gone,
	/// The user may not examine the process: the tool's message.
	Denied(String),
	/// The platform's profiler is missing or unusable: what it needs.
	Missing(String),
	/// Sampling ended without a single stack.
	Empty,
	/// The file is not a profile Aiden reads: what is wrong with it.
	Unreadable(String),
	/// Anything else: the tool's own message.
	Failed(String),
}

impl Error {
	/// What happened, in one sentence fit for a title.
	pub const fn title(&self) -> &'static str {
		match self {
			Self::Gone => "The process exited",
			Self::Denied(_) => "Not allowed to profile this process",
			Self::Missing(_) => "No profiler available",
			Self::Empty => "Nothing was sampled",
			Self::Unreadable(_) => "Couldn't read the profile",
			Self::Failed(_) => "Profiling failed",
		}
	}

	/// The details: the tool's message or what to do.
	pub fn detail(&self) -> &str {
		match self {
			Self::Gone => "It is no longer running, so there is nothing to sample.",
			Self::Empty => "The process ran no code that could be sampled while it was recorded.",
			Self::Denied(why) | Self::Missing(why) | Self::Unreadable(why) | Self::Failed(why) => why,
		}
	}
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}: {}", self.title(), self.detail())
	}
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
	fn from(err: io::Error) -> Self {
		match err.kind() {
			io::ErrorKind::NotFound => Self::Gone,
			io::ErrorKind::PermissionDenied => Self::Denied(err.to_string()),
			_ => Self::Failed(err.to_string()),
		}
	}
}

/// Reads a profile from disk.
///
/// Supports macOS `sample` reports, folded stacks, `perf script` output,
/// `pprof` protobuf (raw or `.pb.gz`), Chrome/V8 `.cpuprofile`, Chrome Trace
/// Event JSON, `speedscope`, and Firefox Profiler JSON.
///
/// # Errors
/// [`Error::Unreadable`] when the file cannot be read or has an invalid format;
/// [`Error::Empty`] when it holds no stack.
pub fn load(path: &Path) -> Result<Profile, Error> {
	let bytes =
		std::fs::read(path).map_err(|err| Error::Unreadable(format!("{}: {err}", path.display())))?;
	parse_bytes(&bytes)
}

/// Reads a profile from raw bytes (text, JSON, or binary `pprof`/gzip).
///
/// # Errors
/// As [`load`].
pub fn parse_bytes(bytes: &[u8]) -> Result<Profile, Error> {
	let mut parser = Parser::new();
	parser.feed(bytes)?;
	parser.finish()
}

/// Reads a profile from its text ([`load`] without the file).
///
/// # Errors
/// As [`load`].
pub fn parse(text: &str) -> Result<Profile, Error> {
	parse_bytes(text.as_bytes())
}

/// Reads a profile incrementally from byte chunks of any size.
///
/// Lines may straddle chunks (such as from a file hub or pipe); streaming text
/// formats read UTF-8 lossily, while JSON and binary `pprof`/gzip payloads are
/// buffered intact until complete.
pub struct Parser {
	/// What the input is, once enough bytes arrived to tell.
	form:    Form,
	/// The line the last piece ended inside (for line-streamed text formats).
	partial: Vec<u8>,
	/// Why the input is unreadable, once a line said.
	failed:  Option<Error>,
}

/// What a [`Parser`] reads.
enum Form {
	/// Raw bytes buffered until the format is decided.
	Undecided { buf: Vec<u8>, scanned: usize, blank: usize, saw_comment: bool },
	/// A `sample` report.
	Sample(sample::Reader),
	/// Folded stacks.
	Folded(folded::Reader),
	/// `perf script` text output.
	PerfScript(perf_script::Reader),
	/// A JSON profile document (`cpuprofile`, Chrome trace, speedscope, or
	/// Firefox).
	Json(Vec<u8>),
	/// A binary profile (`pprof`, raw or gzip-compressed).
	Binary(Vec<u8>),
}

/// Result of checking whether buffered bytes begin a JSON profile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonPrefix {
	Yes,
	No,
	NeedMore,
}

impl Form {
	/// Reads one line's bytes (`ended`: a line break followed them, which
	/// takes a `\r` before it along) for a line-streamed text reader.
	fn line(&mut self, bytes: &[u8], ended: bool) -> Result<(), Error> {
		let bytes = if ended {
			bytes.strip_suffix(b"\r").unwrap_or(bytes)
		} else {
			bytes
		};
		let line = String::from_utf8_lossy(bytes);
		match self {
			Self::Sample(reader) => {
				reader.line(&line);
				Ok(())
			},
			Self::Folded(reader) => reader.line(&line),
			Self::PerfScript(reader) => reader.line(&line),
			Self::Undecided { .. } | Self::Json(_) | Self::Binary(_) => Ok(()),
		}
	}
}

impl Default for Parser {
	fn default() -> Self {
		Self::new()
	}
}

impl Parser {
	/// Nothing read yet.
	pub const fn new() -> Self {
		Self {
			form:    Form::Undecided {
				buf:         Vec::new(),
				scanned:     0,
				blank:       0,
				saw_comment: false,
			},
			partial: Vec::new(),
			failed:  None,
		}
	}

	/// Reads `bytes`.
	///
	/// # Errors
	/// [`Error::Unreadable`] as soon as a folded line is malformed (and from
	/// then on).
	pub fn feed(&mut self, bytes: &[u8]) -> Result<(), Error> {
		let _span = tracing::debug_span!("profile_parse", bytes = bytes.len()).entered();
		if let Some(error) = &self.failed {
			return Err(error.clone());
		}
		if bytes.is_empty() {
			return Ok(());
		}
		let result = match &mut self.form {
			Form::Binary(buf) | Form::Json(buf) => {
				buf.extend_from_slice(bytes);
				Ok(())
			},
			Form::Sample(_) | Form::Folded(_) | Form::PerfScript(_) => {
				feed_lines(&mut self.form, &mut self.partial, bytes)
			},
			Form::Undecided { .. } => feed_undecided(&mut self.form, &mut self.partial, bytes),
		};
		if let Err(error) = result {
			self.failed = Some(error.clone());
			return Err(error);
		}
		Ok(())
	}

	/// The profile.
	///
	/// # Errors
	/// [`Error::Unreadable`] when the input is malformed; [`Error::Empty`]
	/// when it holds no stack.
	pub fn finish(self) -> Result<Profile, Error> {
		let Self { mut form, partial, failed } = self;
		if let Some(error) = failed {
			return Err(error);
		}
		if let Form::Undecided { buf, .. } = form {
			return finish_undecided(buf);
		}
		if !partial.is_empty() {
			form.line(&partial, false)?;
		}
		let profile = match form {
			Form::Undecided { .. } => return Err(Error::Empty),
			Form::Sample(reader) => reader.finish()?,
			Form::Folded(reader) => reader.finish(),
			Form::PerfScript(reader) => reader.finish()?,
			Form::Json(json) => parse_json(&json)?,
			Form::Binary(bytes) => pprof::parse(&bytes)?,
		};
		if profile.stacks.is_empty() {
			return Err(Error::Empty);
		}
		Ok(profile)
	}
}

/// Streams `bytes` into a line-oriented [`Form`] reader.
fn feed_lines(form: &mut Form, partial: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
	let mut rest = bytes;
	while let Some(at) = rest.iter().position(|&b| b == b'\n') {
		let line = &rest[..at];
		rest = &rest[at + 1..];
		if partial.is_empty() {
			form.line(line, true)?;
		} else {
			partial.extend_from_slice(line);
			let read = form.line(partial, true);
			partial.clear();
			read?;
		}
	}
	partial.extend_from_slice(rest);
	Ok(())
}

/// Buffers `bytes` while the format is undecided, transitioning as soon as
/// binary bytes, a JSON root, or a distinguishing text line appears.
fn feed_undecided(form: &mut Form, partial: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
	let Form::Undecided { buf, scanned, blank, saw_comment } = form else {
		return Ok(());
	};
	buf.extend_from_slice(bytes);
	if bytes.iter().any(|&b| is_binary_control(b)) {
		let raw = std::mem::take(buf);
		*form = Form::Binary(raw);
		return Ok(());
	}
	if !*saw_comment {
		match starts_with_json(buf) {
			JsonPrefix::Yes => {
				let raw = std::mem::take(buf);
				*form = Form::Json(raw);
				return Ok(());
			},
			JsonPrefix::NeedMore => return Ok(()),
			JsonPrefix::No => {},
		}
	}
	if *scanned == 0 && buf.starts_with(b"\xef\xbb\xbf") {
		*scanned = 3;
	}
	let mut transition: Option<(Form, usize)> = None;
	while let Some(rel) = buf[*scanned..].iter().position(|&b| b == b'\n') {
		let line_start = *scanned;
		let line_end = line_start + rel;
		*scanned = line_end + 1;
		let raw_line = buf[line_start..line_end]
			.strip_suffix(b"\r")
			.unwrap_or_else(|| &buf[line_start..line_end]);
		let trimmed = raw_line.trim_ascii();
		if trimmed.is_empty() {
			if !*saw_comment {
				*blank += 1;
			}
			continue;
		}
		if !*saw_comment {
			let text = String::from_utf8_lossy(raw_line);
			if sample::is_report(&text) {
				transition = Some((Form::Sample(sample::Reader::new()), line_start));
				break;
			}
			if *blank == 0 && trimmed == b"# aiden-profile" {
				transition = Some((Form::Folded(folded::Reader::new(0, "# aiden-profile")), line_start));
				break;
			}
			if trimmed.starts_with(b"#") {
				*saw_comment = true;
				continue;
			}
			if perf_script::is_header(&text) {
				transition = Some((Form::PerfScript(perf_script::Reader::new()), line_start));
				break;
			}
			transition = Some((Form::Folded(folded::Reader::new(*blank, &text)), line_start));
			break;
		}
		if trimmed.starts_with(b"#") {
			continue;
		}
		let replay_from = if buf.starts_with(b"\xef\xbb\xbf") {
			3
		} else {
			0
		};
		let text = String::from_utf8_lossy(raw_line);
		if perf_script::is_header(&text) {
			transition = Some((Form::PerfScript(perf_script::Reader::new()), replay_from));
		} else {
			transition = Some((Form::Folded(folded::Reader::new(0, "#")), replay_from));
		}
		break;
	}
	if let Some((next_form, replay_from)) = transition {
		let raw = std::mem::take(buf);
		*form = next_form;
		feed_lines(form, partial, &raw[replay_from..])?;
	}
	Ok(())
}

/// Finishes an input that reached EOF while still in [`Form::Undecided`].
fn finish_undecided(buf: Vec<u8>) -> Result<Profile, Error> {
	if buf.is_empty() {
		return Err(Error::Empty);
	}
	if buf.iter().any(|&b| is_binary_control(b)) {
		let profile = pprof::parse(&buf)?;
		return if profile.stacks.is_empty() {
			Err(Error::Empty)
		} else {
			Ok(profile)
		};
	}
	let stripped = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
	let trimmed = stripped.trim_ascii();
	if trimmed.is_empty() {
		return Err(Error::Empty);
	}
	match starts_with_json(stripped) {
		JsonPrefix::Yes => {
			let profile = parse_json(stripped)?;
			return if profile.stacks.is_empty() {
				Err(Error::Empty)
			} else {
				Ok(profile)
			};
		},
		JsonPrefix::NeedMore => {
			return Err(Error::Unreadable(String::from("truncated JSON profile")));
		},
		JsonPrefix::No => {},
	}
	// Single-line or comment-only text without a trailing newline.
	let mut blank = 0usize;
	let mut saw_comment = false;
	let mut chosen: Option<Form> = None;
	for raw_line in stripped.split(|&b| b == b'\n') {
		let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
		let line_trimmed = raw_line.trim_ascii();
		if line_trimmed.is_empty() {
			if !saw_comment {
				blank += 1;
			}
			continue;
		}
		if !saw_comment {
			let text = String::from_utf8_lossy(raw_line);
			if sample::is_report(&text) {
				chosen = Some(Form::Sample(sample::Reader::new()));
				break;
			}
			if blank == 0 && line_trimmed == b"# aiden-profile" {
				chosen = Some(Form::Folded(folded::Reader::new(0, "# aiden-profile")));
				break;
			}
			if line_trimmed.starts_with(b"#") {
				saw_comment = true;
				continue;
			}
			if perf_script::is_header(&text) {
				chosen = Some(Form::PerfScript(perf_script::Reader::new()));
				break;
			}
			chosen = Some(Form::Folded(folded::Reader::new(0, &text)));
			break;
		}
		if line_trimmed.starts_with(b"#") {
			continue;
		}
		let text = String::from_utf8_lossy(raw_line);
		if perf_script::is_header(&text) {
			chosen = Some(Form::PerfScript(perf_script::Reader::new()));
		} else {
			chosen = Some(Form::Folded(folded::Reader::new(0, "#")));
		}
		break;
	}
	let Some(mut form) = chosen else {
		return Err(Error::Empty);
	};
	let mut partial = Vec::new();
	feed_lines(&mut form, &mut partial, stripped)?;
	if !partial.is_empty() {
		form.line(&partial, false)?;
	}
	let profile = match form {
		Form::Sample(reader) => reader.finish()?,
		Form::Folded(reader) => reader.finish(),
		Form::PerfScript(reader) => reader.finish()?,
		Form::Undecided { .. } | Form::Json(_) | Form::Binary(_) => return Err(Error::Empty),
	};
	if profile.stacks.is_empty() {
		return Err(Error::Empty);
	}
	Ok(profile)
}

/// Top-level JSON object keys used to dispatch between JSON profile formats
/// without materializing a full dynamic value tree.
#[derive(serde::Deserialize)]
struct JsonProbe<'a> {
	#[serde(rename = "$schema", borrow)]
	schema:       Option<&'a serde_json::value::RawValue>,
	#[serde(borrow)]
	shared:       Option<&'a serde_json::value::RawValue>,
	#[serde(borrow)]
	profiles:     Option<&'a serde_json::value::RawValue>,
	#[serde(rename = "traceEvents", borrow)]
	trace_events: Option<&'a serde_json::value::RawValue>,
	#[serde(borrow)]
	meta:         Option<&'a serde_json::value::RawValue>,
	#[serde(borrow)]
	threads:      Option<&'a serde_json::value::RawValue>,
}

/// Dispatches a buffered JSON profile document to the matching parser.
fn parse_json(bytes: &[u8]) -> Result<Profile, Error> {
	let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let trimmed = bytes.trim_ascii_start();
	if trimmed.starts_with(b"[") {
		return chrome_trace::parse(trimmed);
	}
	let Ok(probe) = serde_json::from_slice::<JsonProbe<'_>>(trimmed) else {
		return cpuprofile::parse(trimmed);
	};
	if probe.schema.is_some_and(|s| s.get().contains("speedscope"))
		|| (probe.shared.is_some() && probe.profiles.is_some())
	{
		return speedscope::parse(trimmed);
	}
	if probe.trace_events.is_some() {
		return chrome_trace::parse(trimmed);
	}
	if probe.meta.is_some() && probe.threads.is_some() {
		return firefox::parse(trimmed);
	}
	cpuprofile::parse(trimmed)
}

/// Whether `b` is a non-whitespace ASCII control byte (present in gzip headers
/// and raw `pprof` protobufs, never in valid text/JSON profiles).
const fn is_binary_control(b: u8) -> bool {
	b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')
}

/// Checks whether `bytes` starts a JSON object (`{`) or JSON array of trace
/// events (`[{` or `[]`), waiting when only whitespace, a partial BOM, or `[`
/// has arrived so far.
fn starts_with_json(bytes: &[u8]) -> JsonPrefix {
	if bytes.len() < 3 && b"\xef\xbb\xbf".starts_with(bytes) {
		return JsonPrefix::NeedMore;
	}
	let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let rest = bytes.trim_ascii_start();
	if rest.is_empty() {
		return JsonPrefix::NeedMore;
	}
	match rest[0] {
		b'{' => JsonPrefix::Yes,
		b'[' => {
			let after = rest[1..].trim_ascii_start();
			match after.first() {
				None => JsonPrefix::NeedMore,
				Some(b'{' | b']') => JsonPrefix::Yes,
				Some(_) => JsonPrefix::No,
			}
		},
		_ => JsonPrefix::No,
	}
}
