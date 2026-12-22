//! A notebook kernel: a plain `python` process running the stdlib-only
//! `aiden_kernel` package, driven over its stdin and stdout.
//!
//! The kernel is split in two. [`Driver`] is the request bookkeeping with no
//! process (ids, outstanding requests, the derived [`Status`], answers when
//! dead) and builds on every target. On process targets (not wasm32 or iOS)
//! [`Process`] spawns `python -u -m aiden_kernel` in its own process group
//! with the package (embedded in this crate) installed under the runtime
//! directory; writer, reader and stderr tasks move [`Request`]s out as
//! JSON lines and raw [`Event`]s in, calling the [`aiden_thread::Wake`]
//! callback. [`Kernel`] is the two together. Front ends drive any of them
//! through [`Engine`].
//!
//! The kernel itself (see `kernel/aiden_kernel/protocol.py`) keeps private
//! copies of its original stdin and stdout for the protocol and points
//! fds 0, 1 and 2 at the null device and pipes it drains, so output from C
//! extensions and subprocesses lands in the running cell.

#[cfg(desktop)]
mod package;
#[cfg(desktop)]
mod process;
#[cfg(desktop)]
mod wire;

use std::{collections::HashMap, path::PathBuf};

#[cfg(desktop)]
pub use process::{Kernel, Process};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::nbformat::{MimeBundle, Output};

/// Identifies one request; events carry the id of the request they answer
/// (outputs: the execute request that produced them).
pub type RequestId = u64;

/// How matplotlib figures are rendered by default (`%config
/// InlineBackend.figure_format` overrides it per kernel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FigureFormat {
	/// PNG at the figure's dpi.
	Png,
	/// PNG at twice the figure's dpi, shown at half size (sharp on `HiDPI`
	/// screens).
	Retina,
	/// SVG.
	Svg,
}

impl FigureFormat {
	/// The name the kernel takes (`png`, `retina`, `svg`).
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Png => "png",
			Self::Retina => "retina",
			Self::Svg => "svg",
		}
	}
}

/// What to start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
	/// The interpreter (any Python ≥ 3.8).
	pub python:        PathBuf,
	/// The kernel's working directory (the notebook's folder).
	pub cwd:           PathBuf,
	/// The kernel's environment; `None` inherits this process's.
	pub env:           Option<Vec<(String, String)>>,
	/// A writable directory; the kernel package installs under a
	/// content-hashed subdirectory of it.
	pub runtime:       PathBuf,
	/// The default figure format.
	pub figure_format: FigureFormat,
}

/// Options of one execute request (Jupyter's `execute_request` fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Execute {
	/// Run without outputs of the last expression, history or a count.
	pub silent:        bool,
	/// Count the run and record it in `In`/`Out`.
	pub store_history: bool,
	/// Whether `input()` may ask; when false it raises `EOFError`.
	pub allow_stdin:   bool,
	/// After an error, answer every execute already queued with
	/// [`Done::Aborted`].
	pub stop_on_error: bool,
}

impl Default for Execute {
	fn default() -> Self {
		Self { silent: false, store_history: true, allow_stdin: true, stop_on_error: true }
	}
}

/// The kernel's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Status {
	/// Spawned, not answered yet.
	Starting,
	/// Ready, nothing running.
	Idle,
	/// Running an execute, completion or inspection request.
	Busy,
	/// The process exited.
	Dead,
}

/// What the kernel reported when it became ready.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
	/// Python's version (`3.14.7`).
	pub version:        String,
	/// `CPython`, `PyPy`, …
	pub implementation: String,
	/// `sys.executable`.
	pub executable:     PathBuf,
	/// The virtual or conda environment's name (`.venv`, `base`), if any.
	pub env_name:       Option<String>,
	/// The notebook's `metadata.language_info`.
	pub language_info:  Map<String, Value>,
	/// The kernel's process id.
	pub pid:            u32,
}

impl Info {
	/// `Python 3.14.7 · .venv` for the status chip.
	pub fn label(&self) -> String {
		label(&self.implementation, &self.version, self.env_name.as_deref())
	}
}

/// `Python 3.14.7 · .venv`, `PyPy 3.10.14`.
pub(crate) fn label(implementation: &str, version: &str, env_name: Option<&str>) -> String {
	let name = if implementation == "CPython" {
		"Python"
	} else {
		implementation
	};
	if let Some(env) = env_name {
		aiden_i18n::tr!(
			"kernel.name_version_environment",
			name = name,
			version = version,
			env = env
		)
	} else {
		aiden_i18n::tr!("kernel.name_version", name = name, version = version)
	}
}

/// How an execute request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Done {
	/// It ran to the end.
	Ok,
	/// It raised (the error is in its outputs).
	Error,
	/// It never ran: an earlier cell failed with `stop_on_error`, or the
	/// kernel died.
	Aborted,
}

/// Something the kernel did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
	/// The kernel answered and takes requests.
	Ready(Info),
	/// The status changed.
	Status(Status),
	/// An execute request started running with this execution count.
	Started {
		/// The execute request.
		request: RequestId,
		/// Its execution count (`In[count]`).
		count:   u32,
	},
	/// A raw output chunk of a running cell; push it into
	/// [`crate::outputs::Outputs`].
	Output {
		/// The execute request it belongs to.
		request: RequestId,
		/// The output.
		output:  Output,
	},
	/// `clear_output()` in a running cell.
	Clear {
		/// The execute request.
		request: RequestId,
		/// Clear just before the next output instead of now.
		wait:    bool,
	},
	/// `update_display()`: replace every output with this display id, in any
	/// cell.
	Update {
		/// The display id.
		display_id: String,
		/// The new representations.
		data:       MimeBundle,
		/// The new metadata.
		metadata:   Map<String, Value>,
	},
	/// The cell called `input()` or `getpass()`; answer with
	/// [`Engine::reply_input`].
	Input {
		/// The execute request.
		request:  RequestId,
		/// The prompt.
		prompt:   String,
		/// Hide what is typed.
		password: bool,
	},
	/// The cell asked for its next input (`set_next_input`, `%load`):
	/// `text` becomes the running cell's source when `replace`, else a new
	/// code cell below it (Jupyter's `set_next_input` payload).
	SetInput {
		/// The execute request.
		request: RequestId,
		/// The source.
		text:    String,
		/// Replace the running cell's source instead of adding a cell.
		replace: bool,
	},
	/// An execute request ended.
	Done {
		/// The execute request.
		request: RequestId,
		/// How.
		status:  Done,
		/// Its execution count when it was recorded in history.
		count:   Option<u32>,
	},
	/// Completions for an [`Engine::complete`] request.
	Completions {
		/// The request.
		request:     RequestId,
		/// The matches.
		completions: Completions,
	},
	/// Help for an [`Engine::inspect`] request.
	Inspection {
		/// The request.
		request: RequestId,
		/// Whether an object was found at the cursor.
		found:   bool,
		/// Its description (`text/plain` with ANSI headings).
		data:    MimeBundle,
	},
	/// The user's variables for an [`Engine::variables`] request.
	Variables {
		/// The request.
		request:   RequestId,
		/// The variables, sorted by name.
		variables: Vec<Variable>,
	},
	/// The process exited without being asked to.
	Died {
		/// Its exit code (`None`: killed by a signal).
		code:    Option<i32>,
		/// The tail of its stderr, or a description of how it ended.
		message: String,
	},
}

/// The answer to a completion request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Completions {
	/// The matches, best first.
	pub matches: Vec<Completion>,
	/// Start of the replaced text (chars into the code).
	pub start:   usize,
	/// End of the replaced text (chars into the code).
	pub end:     usize,
}

/// One completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Completion {
	/// The text replacing `start..end`.
	pub text:      String,
	/// `function`, `class`, `module`, `instance`, `keyword`, `param`, `path`,
	/// `property`, `magic`, `key`, `statement`.
	pub kind:      String,
	/// `name(params)` for functions and classes, when known.
	pub signature: Option<String>,
}

/// One user variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
	/// Its name.
	pub name:    String,
	/// Its type's name.
	pub kind:    String,
	/// Its length or shape (`3`, `100 × 4`), when it has one.
	pub size:    Option<String>,
	/// A one-line, truncated repr.
	pub summary: String,
}

/// Starting a kernel or probing an interpreter failed.
#[derive(Debug)]
pub enum Error {
	/// The kernel package couldn't be written.
	Install {
		/// The runtime directory.
		path:   PathBuf,
		/// Why.
		source: std::io::Error,
	},
	/// The interpreter couldn't be started.
	Spawn {
		/// The interpreter.
		python: PathBuf,
		/// Why.
		source: std::io::Error,
	},
	/// The interpreter ran but isn't usable.
	Probe {
		/// The interpreter.
		python:  PathBuf,
		/// What went wrong.
		message: String,
	},
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Install { path, source } => f.write_str(&aiden_i18n::tr!(
				"kernel.install",
				path = path.display().to_string(),
				source = source.to_string()
			)),
			Self::Spawn { python, source } => f.write_str(&aiden_i18n::tr!(
				"kernel.spawn",
				python = python.display().to_string(),
				source = source.to_string()
			)),
			Self::Probe { python, message } => f.write_str(&aiden_i18n::tr!(
				"interpreter.probe",
				python = python.display().to_string(),
				message = message
			)),
		}
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Install { source, .. } | Self::Spawn { source, .. } => Some(source),
			_ => None,
		}
	}
}

/// What an outstanding request is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
	/// An execute request.
	Execute,
	/// A completion request.
	Complete,
	/// An inspection request.
	Inspect,
	/// A variables listing request.
	Variables,
}

/// One request to a kernel, with the id its caller allocated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
	/// Run code.
	Execute {
		/// The request id.
		id:      RequestId,
		/// The code.
		code:    String,
		/// How to run it.
		options: Execute,
	},
	/// Completions at `cursor` (in chars).
	Complete {
		/// The request id.
		id:     RequestId,
		/// The code.
		code:   String,
		/// The cursor, in chars.
		cursor: usize,
	},
	/// Help on the object at `cursor` (in chars).
	Inspect {
		/// The request id.
		id:     RequestId,
		/// The code.
		code:   String,
		/// The cursor, in chars.
		cursor: usize,
		/// 0 is `obj?`, 1 is `obj??` (with source).
		detail: u8,
	},
	/// The user's variables.
	Variables {
		/// The request id.
		id: RequestId,
	},
	/// The answer to the pending [`Event::Input`].
	InputReply {
		/// What was typed.
		value: String,
	},
}

/// Request bookkeeping without a process: ids, outstanding requests, the
/// derived status and answers to requests made after the kernel died.
#[derive(Debug)]
pub struct Driver {
	next:    RequestId,
	status:  Status,
	info:    Option<Info>,
	pending: HashMap<RequestId, Kind>,
	/// Events the driver made up itself (status changes, answers while dead).
	local:   Vec<Event>,
}

impl Default for Driver {
	fn default() -> Self {
		Self::new()
	}
}

impl Driver {
	/// A driver for a kernel that is starting.
	pub fn new() -> Self {
		Self {
			next:    1,
			status:  Status::Starting,
			info:    None,
			pending: HashMap::new(),
			local:   Vec::new(),
		}
	}

	/// A driver taking over a running kernel: ids continue after `seen`,
	/// `pending` stays outstanding, and with `info` (it was ready) the status
	/// is idle or busy, reported by the next [`Self::take`].
	pub fn adopt(seen: RequestId, pending: Vec<(RequestId, Kind)>, info: Option<Info>) -> Self {
		let ready = info.is_some();
		let mut driver = Self {
			next: seen + 1,
			status: Status::Starting,
			info,
			pending: pending.into_iter().collect(),
			local: Vec::new(),
		};
		if ready {
			driver.status = Status::Idle;
			let mut local = Vec::new();
			driver.refresh(&mut local);
			if local.is_empty() {
				local.push(Event::Status(Status::Idle));
			}
			driver.local = local;
		}
		driver
	}

	/// Allocates an id for running code; the request is `None` when the
	/// kernel is dead (answered by the next [`Self::take`]).
	pub fn execute(&mut self, code: &str, options: Execute) -> (RequestId, Option<Request>) {
		let id = self.request(Kind::Execute);
		(id, self.live(id, Kind::Execute, || Request::Execute { id, code: code.to_owned(), options }))
	}

	/// Allocates an id for completions at `cursor` (in chars).
	pub fn complete(&mut self, code: &str, cursor: usize) -> (RequestId, Option<Request>) {
		let id = self.request(Kind::Complete);
		(
			id,
			self.live(id, Kind::Complete, || Request::Complete { id, code: code.to_owned(), cursor }),
		)
	}

	/// Allocates an id for help at `cursor` (in chars); `detail` 0 is `obj?`,
	/// 1 is `obj??`.
	pub fn inspect(
		&mut self,
		code: &str,
		cursor: usize,
		detail: u8,
	) -> (RequestId, Option<Request>) {
		let id = self.request(Kind::Inspect);
		(
			id,
			self.live(id, Kind::Inspect, || Request::Inspect {
				id,
				code: code.to_owned(),
				cursor,
				detail,
			}),
		)
	}

	/// Allocates an id for the user's variables.
	pub fn variables(&mut self) -> (RequestId, Option<Request>) {
		let id = self.request(Kind::Variables);
		(id, self.live(id, Kind::Variables, || Request::Variables { id }))
	}

	/// Raw events in (never [`Event::Status`]), in order; the events with
	/// [`Event::Status`] changes in between and the driver's own answers out.
	pub fn take(&mut self, raw: Vec<Event>) -> Vec<Event> {
		let mut out = std::mem::take(&mut self.local);
		for event in raw {
			match &event {
				Event::Ready(info) => {
					self.info = Some(info.clone());
					out.push(event);
					self.status = Status::Idle;
					let before = out.len();
					self.refresh(&mut out);
					if out.len() == before {
						out.push(Event::Status(Status::Idle));
					}
				},
				Event::Done { request, .. }
				| Event::Completions { request, .. }
				| Event::Inspection { request, .. }
				| Event::Variables { request, .. } => {
					self.pending.remove(request);
					out.push(event);
					self.refresh(&mut out);
				},
				Event::Died { .. } => {
					let mut pending: Vec<_> = self.pending.drain().collect();
					pending.sort_unstable_by_key(|(id, _)| *id);
					for (id, kind) in pending {
						out.push(dead_answer(id, kind));
					}
					if self.status != Status::Dead {
						self.status = Status::Dead;
						out.push(Event::Status(Status::Dead));
					}
					out.push(event);
				},
				_ => out.push(event),
			}
		}
		out
	}

	/// The current status (as of the last [`Self::take`] or request).
	pub const fn status(&self) -> Status {
		self.status
	}

	/// What the kernel reported when ready.
	pub const fn info(&self) -> Option<&Info> {
		self.info.as_ref()
	}

	fn request(&mut self, kind: Kind) -> RequestId {
		let id = self.next;
		self.next += 1;
		self.pending.insert(id, kind);
		let mut local = std::mem::take(&mut self.local);
		self.refresh(&mut local);
		self.local = local;
		id
	}

	/// The request to send, or `None` after answering it at once because the
	/// kernel is dead.
	fn live(
		&mut self,
		id: RequestId,
		kind: Kind,
		request: impl FnOnce() -> Request,
	) -> Option<Request> {
		if self.status == Status::Dead {
			self.pending.remove(&id);
			self.local.push(dead_answer(id, kind));
			None
		} else {
			Some(request())
		}
	}

	/// Busy while executes, completions or inspections are outstanding.
	fn refresh(&mut self, out: &mut Vec<Event>) {
		if !matches!(self.status, Status::Idle | Status::Busy) {
			return;
		}
		let busy = self.pending.values().any(|kind| *kind != Kind::Variables);
		let status = if busy { Status::Busy } else { Status::Idle };
		if status != self.status {
			self.status = status;
			out.push(Event::Status(status));
		}
	}
}

/// The answer an outstanding request gets when the kernel is gone.
fn dead_answer(request: RequestId, kind: Kind) -> Event {
	match kind {
		Kind::Execute => Event::Done { request, status: Done::Aborted, count: None },
		Kind::Complete => Event::Completions { request, completions: Completions::default() },
		Kind::Inspect => Event::Inspection { request, found: false, data: MimeBundle::default() },
		Kind::Variables => Event::Variables { request, variables: Vec::new() },
	}
}

/// What a front end drives: this machine's process kernel or a host's.
pub trait Engine: Send {
	/// Runs code; its events carry the returned id.
	fn execute(&mut self, code: &str, options: Execute) -> RequestId;
	/// Asks for completions at `cursor` (in chars).
	fn complete(&mut self, code: &str, cursor: usize) -> RequestId;
	/// Asks for help on the object at `cursor` (in chars); `detail` 0 is
	/// `obj?`, 1 is `obj??`.
	fn inspect(&mut self, code: &str, cursor: usize, detail: u8) -> RequestId;
	/// Asks for the user's variables.
	fn variables(&mut self) -> RequestId;
	/// Answers the pending [`Event::Input`].
	fn reply_input(&mut self, value: &str);
	/// Interrupts the running cell (`KeyboardInterrupt`).
	fn interrupt(&mut self);
	/// The events since the last call, in order, with [`Event::Status`]
	/// changes in between.
	fn events(&mut self) -> Vec<Event>;
	/// The current status.
	fn status(&self) -> Status;
	/// What the kernel reported when ready.
	fn info(&self) -> Option<&Info>;
	/// The kernel's process id while it runs.
	fn pid(&self) -> Option<u32>;
	/// Stops the kernel.
	fn shutdown(self: Box<Self>);
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use serde::{Serialize, de::DeserializeOwned};
	use serde_json::json;

	use super::*;
	use crate::{
		nbformat::Stream,
		python::{Interpreter, Source},
	};

	fn info() -> Info {
		Info {
			version:        "3.14.7".to_owned(),
			implementation: "CPython".to_owned(),
			executable:     PathBuf::from("/usr/bin/python3"),
			env_name:       Some(".venv".to_owned()),
			language_info:  Map::new(),
			pid:            42,
		}
	}

	fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
		let text = serde_json::to_string(value).unwrap();
		assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
	}

	#[test]
	fn busy_while_requests_are_outstanding() {
		let mut driver = Driver::new();
		assert_eq!(driver.status(), Status::Starting);
		let (run, request) = driver.execute("1", Execute::default());
		assert_eq!(
			request,
			Some(Request::Execute {
				id:      run,
				code:    "1".to_owned(),
				options: Execute::default(),
			})
		);
		assert_eq!(driver.take(vec![Event::Ready(info())]), vec![
			Event::Ready(info()),
			Event::Status(Status::Busy)
		]);
		let (vars, _) = driver.variables();
		assert_eq!(
			driver.take(vec![Event::Done { request: run, status: Done::Ok, count: Some(1) }]),
			vec![
				Event::Done { request: run, status: Done::Ok, count: Some(1) },
				Event::Status(Status::Idle)
			]
		);
		assert_eq!(driver.status(), Status::Idle);
		assert_eq!(
			driver.take(vec![Event::Variables { request: vars, variables: Vec::new() }]),
			vec![Event::Variables { request: vars, variables: Vec::new() }]
		);
		let (..) = driver.complete("pri", 3);
		assert_eq!(driver.status(), Status::Busy);
		assert_eq!(driver.take(Vec::new()), vec![Event::Status(Status::Busy)]);
	}

	#[test]
	fn dead_kernels_answer_at_once() {
		let mut driver = Driver::new();
		let (run, _) = driver.execute("1", Execute::default());
		let (look, _) = driver.inspect("x", 1, 0);
		let died = Event::Died { code: Some(1), message: "gone".to_owned() };
		assert_eq!(driver.take(vec![died.clone()]), vec![
			Event::Done { request: run, status: Done::Aborted, count: None },
			Event::Inspection { request: look, found: false, data: MimeBundle::default() },
			Event::Status(Status::Dead),
			died
		]);
		let (complete, request) = driver.complete("pri", 3);
		assert_eq!(request, None);
		let (vars, request) = driver.variables();
		assert_eq!(request, None);
		assert_eq!(driver.take(Vec::new()), vec![
			Event::Completions { request: complete, completions: Completions::default() },
			Event::Variables { request: vars, variables: Vec::new() }
		]);
		assert_eq!(driver.status(), Status::Dead);
	}

	#[test]
	fn adopt_continues_ids_and_pending() {
		let mut driver = Driver::adopt(7, vec![(5, Kind::Execute)], Some(info()));
		assert_eq!(driver.status(), Status::Busy);
		assert_eq!(driver.info(), Some(&info()));
		let (id, _) = driver.variables();
		assert_eq!(id, 8);
		assert_eq!(
			driver.take(vec![Event::Done { request: 5, status: Done::Ok, count: None }]),
			vec![
				Event::Status(Status::Busy),
				Event::Done { request: 5, status: Done::Ok, count: None },
				Event::Status(Status::Idle)
			]
		);

		let mut starting = Driver::adopt(3, Vec::new(), None);
		assert_eq!(starting.status(), Status::Starting);
		assert_eq!(starting.take(Vec::new()), Vec::new());
		assert_eq!(starting.execute("1", Execute::default()).0, 4);
	}

	#[test]
	fn serde_round_trips() {
		let mut data = std::collections::BTreeMap::new();
		data.insert("text/plain".to_owned(), json!("1"));
		let output = Output::ExecuteResult {
			count:    Some(1),
			data:     MimeBundle(data.clone()),
			metadata: Map::new(),
		};
		round_trip(&output);
		round_trip(&Output::Stream { name: Stream::Stderr, text: "oops\n".to_owned() });
		round_trip(&Output::Error {
			ename:     "ValueError".to_owned(),
			evalue:    "bad".to_owned(),
			traceback: vec!["\u{1b}[31mValueError\u{1b}[0m".to_owned()],
		});
		assert_eq!(serde_json::to_value(MimeBundle(data)).unwrap(), json!({ "text/plain": "1" }));
		for event in [
			Event::Ready(info()),
			Event::Status(Status::Busy),
			Event::Output { request: 1, output },
			Event::Clear { request: 1, wait: true },
			Event::Input { request: 1, prompt: "? ".to_owned(), password: true },
			Event::Done { request: 1, status: Done::Error, count: Some(2) },
			Event::Completions {
				request:     2,
				completions: Completions {
					matches: vec![Completion {
						text:      "print".to_owned(),
						kind:      "function".to_owned(),
						signature: Some("print(*args)".to_owned()),
					}],
					start:   0,
					end:     3,
				},
			},
			Event::Variables {
				request:   3,
				variables: vec![Variable {
					name:    "x".to_owned(),
					kind:    "int".to_owned(),
					size:    None,
					summary: "1".to_owned(),
				}],
			},
			Event::Died { code: None, message: "killed".to_owned() },
		] {
			round_trip(&event);
		}
		for request in [
			Request::Execute { id: 1, code: "x = 1".to_owned(), options: Execute::default() },
			Request::Complete { id: 2, code: "pri".to_owned(), cursor: 3 },
			Request::Inspect { id: 3, code: "x".to_owned(), cursor: 1, detail: 1 },
			Request::Variables { id: 4 },
			Request::InputReply { value: "yes".to_owned() },
		] {
			round_trip(&request);
		}
		round_trip(&Interpreter {
			path:   PathBuf::from("/work/.venv/bin/python"),
			label:  ".venv".to_owned(),
			source: Source::Venv,
		});
	}
}
