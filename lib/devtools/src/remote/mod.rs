//! Desktop `DevTools` runs the same executable in its own window event loop.
//! Its inherited stdin/stdout are the only inspection endpoint. Pipe workers
//! encode, write and decode away from both UI threads. Requests stay ordered;
//! pending panel snapshots merge by domain on both sides of the pipe.

mod snapshot;

use std::{
	cell::RefCell,
	env,
	io::{self, BufRead, BufReader, BufWriter, IsTerminal, Read, Write},
	process::{Child, Command, Stdio},
	rc::Rc,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
};

use flume::{Receiver, Sender};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use aiden_harness::control;
use aiden_thread::{Builder, Later, Qos, Wake, blocking};

use self::snapshot::{Snapshot, Versions};
use crate::{Front, Link, Model, NAME, Request, View};

/// Private re-exec argument recognized before normal application startup.
pub const FLAG: &str = "--aiden-devtools-front";

#[derive(Deserialize, Serialize)]
enum ToFront {
	Snapshot(Box<Snapshot>),
	Raise,
	Control(String),
}

#[derive(Deserialize, Serialize)]
enum ToAgent {
	Input(View, Vec<Request>),
	Reply(String),
}

fn next<T: DeserializeOwned>(input: &mut impl BufRead) -> io::Result<Option<T>> {
	loop {
		match input.fill_buf() {
			Ok([]) => return Ok(None),
			Ok(_) => break,
			Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
			Err(e) => return Err(e),
		}
	}
	ciborium::from_reader(input)
		.map(Some)
		.map_err(io::Error::other)
}

fn write<T: Serialize>(out: &mut impl Write, value: &T) -> io::Result<()> {
	ciborium::into_writer(value, &mut *out).map_err(io::Error::other)?;
	out.flush()
}

fn worker(
	name: &'static str,
	work: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> io::Result<()> {
	Builder::new(name, Qos::User)
		.spawn(move || {
			if let Err(error) = work() {
				tracing::warn!(%error, thread = name, "devtools pipe closed");
			}
		})
		.map(drop)
}

/// The producer and consumer exchange ownership under the lock, not pipe I/O.
#[derive(Clone, Default)]
struct Latest(Arc<Mutex<Option<Box<Snapshot>>>>);

impl Latest {
	/// Whether the consumer needs a wake (nothing was waiting before).
	fn push(&self, snapshot: Box<Snapshot>) -> bool {
		let mut slot = self.0.lock();
		if let Some(waiting) = &mut *slot {
			waiting.merge(*snapshot);
			false
		} else {
			*slot = Some(snapshot);
			true
		}
	}

	fn take(&self) -> Option<Box<Snapshot>> {
		self.0.lock().take()
	}
}

enum SendFront {
	Changed,
	Raise,
}

/// Owns the child from spawn, including any error starting its pipe workers.
struct Process(Option<Child>);

impl Drop for Process {
	fn drop(&mut self) {
		if let Some(mut child) = self.0.take() {
			// Closing the owner also closes a suspended or unresponsive front.
			let _ = child.kill();
			if let Err(error) = blocking::run(Qos::Utility, move || {
				let _ = child.wait();
			}) {
				tracing::warn!(%error, "could not reap devtools");
			}
		}
	}
}

/// The inspected window's end of one child lifetime.
pub struct Session {
	_process: Process,
	_target:  Option<control::RemoteTarget>,
	input:    Receiver<(View, Vec<Request>)>,
	writer:   Sender<SendFront>,
	pending:  Latest,
	versions: Versions,
}

impl Session {
	pub(crate) fn spawn(wake: Wake) -> io::Result<Self> {
		let (route, commands) = flume::unbounded();
		let target = control::remote_target(NAME, route);
		let mut command = Command::new(env::current_exe()?);
		command
			.arg(FLAG)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped());
		if let Some(target) = &target {
			command.env(control::REMOTE_OUT, target.out());
		}
		let mut child = command.spawn()?;
		let stdin = child.stdin.take().expect("piped stdin");
		let stdout = child.stdout.take().expect("piped stdout");
		let process = Process(Some(child));
		let (input_tx, input) = flume::unbounded();
		let (reply_tx, replies) = flume::unbounded::<Sender<String>>();
		worker("inspector-input", move || {
			let result = read_agent(stdout, &input_tx, &replies, &wake);
			drop(input_tx);
			wake.wake();
			result
		})?;
		let (writer, events) = flume::unbounded();
		let pending = Latest::default();
		let queue = pending.clone();
		let controlled = target.is_some();
		worker("inspector-publish", move || {
			let mut out = BufWriter::new(stdin);
			enum Work {
				Event(SendFront),
				Control(control::Request),
			}
			loop {
				let select = flume::Selector::new().recv(&events, |e| e.ok().map(Work::Event));
				let work = if controlled {
					select.recv(&commands, |c| c.ok().map(Work::Control)).wait()
				} else {
					select.wait()
				};
				let message = match work {
					None => return Ok(()),
					Some(Work::Event(SendFront::Changed)) => {
						let Some(s) = queue.take() else { continue };
						ToFront::Snapshot(s)
					},
					Some(Work::Event(SendFront::Raise)) => ToFront::Raise,
					Some(Work::Control(c)) => {
						if reply_tx.send(c.reply).is_err() {
							return Ok(());
						}
						ToFront::Control(c.line)
					},
				};
				write(&mut out, &message)?;
			}
		})?;
		Ok(Self {
			_process: process,
			_target: target,
			input,
			writer,
			pending,
			versions: Versions::default(),
		})
	}

	pub(crate) fn locale_changed(&self) -> bool {
		self.versions.locale != Some(aiden_i18n::revision())
	}

	pub(crate) fn publish(&mut self, model: &Model) {
		if self.pending.push(Box::new(self.versions.take(model))) {
			let _ = self.writer.send(SendFront::Changed);
		}
	}

	pub(crate) fn raise(&self) {
		let _ = self.writer.send(SendFront::Raise);
	}

	pub(crate) fn receive(&self, link: &mut Link) {
		for (view, mut requests) in self.input.try_iter() {
			link.view = view;
			link.requests.append(&mut requests);
		}
		link.closed |= self.input.is_disconnected();
	}
}

fn read_agent(
	input: impl Read,
	tx: &Sender<(View, Vec<Request>)>,
	replies: &Receiver<Sender<String>>,
	wake: &Wake,
) -> io::Result<()> {
	let mut input = BufReader::new(input);
	while let Some(message) = next(&mut input)? {
		match message {
			ToAgent::Input(view, requests) => {
				if tx.send((view, requests)).is_err() {
					break;
				}
			},
			ToAgent::Reply(reply) => {
				let sink = replies
					.try_recv()
					.map_err(|_| io::Error::other("unexpected devtools control reply"))?;
				let _ = sink.send(reply);
			},
		}
		wake.wake();
	}
	Ok(())
}

/// The front-end's end of the pipe. A stalled front-end never blocks its
/// reader from replacing pending model data with the latest inspection.
pub struct Peer {
	out:     Sender<ToAgent>,
	pending: Latest,
	raise:   Arc<AtomicBool>,
	closed:  Arc<AtomicBool>,
	wake:    Later,
}

impl Peer {
	pub(crate) fn input(&self, view: View, requests: Vec<Request>) {
		let _ = self.out.send(ToAgent::Input(view, requests));
	}

	pub(crate) fn waker(&self, wake: Wake) {
		self.wake.set(wake);
	}

	pub(crate) fn take_raise(&self) -> bool {
		self.raise.swap(false, Ordering::Relaxed)
	}
}

/// Applies every changed domain in the latest publication before rendering.
pub fn receive(link: &mut Link) {
	if let Some(peer) = &link.peer {
		if let Some(snapshot) = peer.pending.take() {
			snapshot.apply(&mut link.model);
		}
		link.closed |= peer.closed.load(Ordering::Acquire);
	}
}

/// Boots the child from its inherited pipes. Only the child waits for the
/// initial title/locale; the inspected window never waits for the child.
pub fn front() -> io::Result<Front> {
	if io::stdin().is_terminal() {
		return Err(io::Error::other("devtools requires its parent's pipe"));
	}
	let Some(ToFront::Snapshot(snapshot)) = next(&mut io::stdin().lock())? else {
		return Err(io::Error::other("missing initial devtools model"));
	};
	let mut link = Link::default();
	snapshot.apply(&mut link.model);
	let (out, outbound) = flume::unbounded::<ToAgent>();
	worker("devtools-requests", move || {
		let mut pipe = BufWriter::new(io::stdout().lock());
		for message in outbound {
			write(&mut pipe, &message)?;
		}
		Ok(())
	})?;
	let (dispatch, commands) = flume::unbounded();
	control::add_source(NAME, commands);
	let (answer, replies) = flume::unbounded();
	let relay = out.clone();
	worker("devtools-control", move || {
		for reply in replies {
			if relay.send(ToAgent::Reply(reply)).is_err() {
				break;
			}
		}
		Ok(())
	})?;
	let pending = Latest::default();
	let raise = Arc::new(AtomicBool::new(false));
	let closed = Arc::new(AtomicBool::new(false));
	let wake = Later::default();
	link.peer = Some(Peer {
		out,
		pending: pending.clone(),
		raise: Arc::clone(&raise),
		closed: Arc::clone(&closed),
		wake: wake.clone(),
	});
	worker("devtools-model", move || {
		let mut input = io::stdin().lock();
		let wake = Wake::Later(wake);
		let result = (|| {
			while let Some(message) = next(&mut input)? {
				match message {
					ToFront::Snapshot(snapshot) => {
						if !pending.push(snapshot) {
							continue;
						}
					},
					ToFront::Raise => raise.store(true, Ordering::Relaxed),
					ToFront::Control(line) => {
						if dispatch
							.send(control::Request { line, reply: answer.clone() })
							.is_err()
						{
							break;
						}
					},
				}
				wake.wake();
			}
			Ok(())
		})();
		closed.store(true, Ordering::Release);
		wake.wake();
		result
	})?;
	Ok(Front::new(Rc::new(RefCell::new(link))))
}
