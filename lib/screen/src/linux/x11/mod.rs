//! X11 hosting: MIT-SHM capture with `XDamage`, `XFixes` cursors, XTEST input.
//!
//! Every session holds two connections to the X server (the pure-Rust
//! `x11rb` one: nothing links libxcb, so a build starts on hosts without X
//! libraries):
//!
//! - the event thread's ([`capture`]): `RandR` monitors, damage on the root
//!   window turned into frames of the shared monitor (MIT-SHM `GetImage`, or
//!   plain `GetImage` when the server is remote), the `XFixes` cursor and the
//!   pointer's position, and the `CLIPBOARD` selection ([`clipboard`]);
//! - the session thread's ([`input`]): XTEST pointer, wheel and key events and
//!   typed text.
//!
//! A daemon started outside the graphical session (no `DISPLAY`) still
//! reaches display `:0` with `XAUTHORITY` or `~/.Xauthority`.

mod capture;
mod clipboard;
mod input;

use std::{
	fmt,
	os::fd::{AsRawFd, FromRawFd, OwnedFd},
	path::Path,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos};
use x11rb::{
	connection::{Connection, RequestConnection},
	errors::{ConnectionError, ReplyError, ReplyOrIdError},
	protocol::{
		randr::{self, ConnectionExt as _},
		xproto::{self, AtomEnum, ConnectionExt as _, Window},
	},
	rust_connection::RustConnection,
};

use crate::{
	Button, Display, Failure, FailureKind, Rect,
	keys::Code,
	proto::SessionEnv,
	source::{Sink, Source},
};

/// How long [`detect`]'s answer stands before it probes again.
const DETECT_TTL: Duration = Duration::from_secs(5);

/// How long [`Source::set_clipboard`] waits for the event thread to own the
/// clipboard.
const SET_CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(2);

/// What [`probe`] found last.
struct Detected {
	/// When.
	at:      Instant,
	/// The session's `DISPLAY` it started from.
	display: Option<String>,
	/// The display that answered, if any.
	target:  Option<String>,
}

/// [`target`]'s last answer.
static DETECTED: Mutex<Option<Detected>> = Mutex::new(None);

/// Whether an X server of graphical session `session` is reachable.
pub fn detect(session: &SessionEnv) -> bool {
	target(session).is_some()
}

/// The monitors (`RandR`) of `session`'s X screen, the primary one first.
pub fn displays(session: &SessionEnv) -> Result<Vec<Display>, Failure> {
	let _span = tracing::debug_span!("x11_displays").entered();
	let x = X::connect(session)?;
	let scale = scale(&x.conn);
	let monitors = monitors(&x.conn, x.root)?;
	let mut displays = Vec::with_capacity(monitors.len());
	for monitor in monitors {
		let id = monitor_id(&x.conn, monitor.name)?;
		let name = product_name(&x.conn, &monitor.outputs).unwrap_or_else(|| {
			if monitor.name == x11rb::NONE {
				aiden_i18n::tr!("x11.display_name").into_owned()
			} else {
				id.clone()
			}
		});
		displays.push(Display {
			id,
			name,
			width: monitor.rect.width,
			height: monitor.rect.height,
			scale,
			primary: monitor.primary,
		});
	}
	Ok(displays)
}

/// Starts capturing `display` of `session`'s X screen into `sink`.
pub fn open(
	display: &Display,
	session: &SessionEnv,
	sink: Sink,
) -> Result<Box<dyn Source>, Failure> {
	let _span = tracing::debug_span!("x11_open").entered();
	let x = X::connect(session)?;
	let known = monitors(&x.conn, x.root)?;
	let mut monitor = None;
	for candidate in &known {
		if monitor_id(&x.conn, candidate.name)? == display.id {
			monitor = Some(candidate.clone());
			break;
		}
	}
	let Some(monitor) = monitor else {
		return Err(Failure::new(
			FailureKind::DisplayGone,
			aiden_i18n::tr!("x11.display_gone", id = &display.id),
		));
	};
	let (requests, inbox) = flume::unbounded();
	let shared = Arc::new(Shared {
		stop: AtomicBool::new(false),
		waker: Waker::new()?,
		geometry: Mutex::new(monitor.rect),
		clipboard: Mutex::new(None),
		inbox,
	});
	let input = input::Input::new(X::connect(session)?, Arc::clone(&shared))?;
	let events = capture::Capture::new(x, monitor, known, sink, Arc::clone(&shared))?;
	Builder::new("x11-screen", Qos::User)
		.spawn(move || events.run())
		.map_err(|e| {
			Failure::new(
				FailureKind::Other,
				aiden_i18n::tr!("x11.start_failed", error = aiden_i18n::Arg::display(&e)),
			)
		})?;
	tracing::debug!("x11 capture started");
	Ok(Box::new(X11Source { input, shared, requests }))
}

/// The display to connect to: `session`'s `DISPLAY` when it answers, else
/// `:0` (an environment from outside the graphical session), cached for
/// [`DETECT_TTL`] while the session's `DISPLAY` stays the same.
fn target(session: &SessionEnv) -> Option<String> {
	let display = session.get("DISPLAY");
	let mut detected = DETECTED.lock();
	if let Some(found) = &*detected
		&& found.at.elapsed() < DETECT_TTL
		&& found.display.as_deref() == display
	{
		return found.target.clone();
	}
	let target = probe(display);
	*detected = Some(Detected {
		at:      Instant::now(),
		display: display.map(str::to_owned),
		target:  target.clone(),
	});
	target
}

/// Forgets [`target`]'s answer (a connection to it just failed).
fn forget() {
	*DETECTED.lock() = None;
}

/// Finds a display that accepts a connection, `display` (a session's
/// `DISPLAY`) first.
fn probe(display: Option<&str>) -> Option<String> {
	if let Some(name) = display
		&& RustConnection::connect(Some(name)).is_ok()
	{
		return Some(name.to_owned());
	}
	// x11rb authenticates with `XAUTHORITY`, else `~/.Xauthority`.
	if display != Some(":0")
		&& Path::new("/tmp/.X11-unix/X0").exists()
		&& RustConnection::connect(Some(":0")).is_ok()
	{
		return Some(":0".into());
	}
	None
}

/// A connection to the session's X server and its screen.
struct X {
	/// The connection.
	conn:  RustConnection,
	/// The screen's root window.
	root:  Window,
	/// Over a local (Unix) socket: shared memory reaches the server.
	local: bool,
}

impl X {
	/// Connects to `session`'s [`target`].
	fn connect(session: &SessionEnv) -> Result<Self, Failure> {
		let Some(target) = target(session) else {
			return Err(Failure::new(FailureKind::Unsupported, aiden_i18n::tr!("x11.no_server")));
		};
		let (conn, screen) = RustConnection::connect(Some(&target)).map_err(|e| {
			forget();
			Failure::new(
				FailureKind::Unsupported,
				aiden_i18n::tr!(
					"x11.connection_failed",
					target = &target,
					error = aiden_i18n::Arg::display(&e)
				),
			)
		})?;
		let root = conn.setup().roots[screen].root;
		let local = unix_socket(&conn);
		Ok(Self { conn, root, local })
	}
}

/// Whether `conn` runs over a Unix socket (the server shares this host's
/// memory), not TCP.
fn unix_socket(conn: &RustConnection) -> bool {
	// SAFETY: an all-zero `sockaddr_storage` is a valid value.
	let mut address: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
	let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
	// SAFETY: the descriptor is the connection's open socket; `address` and
	// `len` describe a buffer of `len` bytes that outlives the call.
	let ok = unsafe {
		libc::getsockname(conn.stream().as_raw_fd(), (&raw mut address).cast(), &raw mut len)
	} == 0;
	ok && i32::from(address.ss_family) == libc::AF_UNIX
}

/// One `RandR` monitor (or the whole screen without `RandR` 1.5).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Monitor {
	/// Its name atom; `NONE` for the whole screen.
	name:    xproto::Atom,
	/// Where it is on the root window.
	rect:    Rect,
	/// The primary monitor.
	primary: bool,
	/// Its outputs (connectors).
	outputs: Vec<randr::Output>,
}

/// The screen's monitors, the primary one first.
fn monitors(conn: &RustConnection, root: Window) -> Result<Vec<Monitor>, Failure> {
	let randr15 = match conn
		.extension_information(randr::X11_EXTENSION_NAME)
		.map_err(gone)?
	{
		Some(_) => {
			let version = conn
				.randr_query_version(1, 5)
				.map_err(gone)?
				.reply()
				.map_err(failed)?;
			(version.major_version, version.minor_version) >= (1, 5)
		},
		None => false,
	};
	let mut monitors = Vec::new();
	if randr15 {
		let reply = conn
			.randr_get_monitors(root, true)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		for info in reply.monitors {
			if info.width == 0 || info.height == 0 {
				continue;
			}
			monitors.push(Monitor {
				name:    info.name,
				rect:    Rect {
					x:      info.x.max(0) as u32,
					y:      info.y.max(0) as u32,
					width:  u32::from(info.width),
					height: u32::from(info.height),
				},
				primary: info.primary,
				outputs: info.outputs,
			});
		}
	}
	if monitors.is_empty() {
		let geometry = conn
			.get_geometry(root)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		monitors.push(Monitor {
			name:    x11rb::NONE,
			rect:    Rect {
				x:      0,
				y:      0,
				width:  u32::from(geometry.width),
				height: u32::from(geometry.height),
			},
			primary: true,
			outputs: Vec::new(),
		});
	}
	// Stable: the server's order otherwise.
	monitors.sort_by_key(|m| !m.primary);
	if !monitors.iter().any(|m| m.primary) {
		monitors[0].primary = true;
	}
	Ok(monitors)
}

/// The [`Display::id`] of the monitor named `name`: the name itself (`DP-1`),
/// `screen` for the whole screen.
fn monitor_id(conn: &RustConnection, name: xproto::Atom) -> Result<String, Failure> {
	if name == x11rb::NONE {
		return Ok("screen".into());
	}
	let reply = conn
		.get_atom_name(name)
		.map_err(gone)?
		.reply()
		.map_err(failed)?;
	Ok(String::from_utf8_lossy_owned(reply.name))
}

/// The product name in the EDID of the monitor's first output
/// ("DELL U2720Q"), when it has one.
fn product_name(conn: &RustConnection, outputs: &[randr::Output]) -> Option<String> {
	let output = *outputs.first()?;
	let edid = conn.intern_atom(true, b"EDID").ok()?.reply().ok()?.atom;
	if edid == x11rb::NONE {
		return None;
	}
	let reply = conn
		.randr_get_output_property(output, edid, AtomEnum::ANY, 0, 32, false, false)
		.ok()?
		.reply()
		.ok()?;
	edid_name(&reply.data)
}

/// The monitor name descriptor (tag `0xfc`) of an EDID base block.
fn edid_name(edid: &[u8]) -> Option<String> {
	(0..4).find_map(|i| {
		let descriptor = edid.get(54 + 18 * i..72 + 18 * i)?;
		if descriptor[..3] != [0, 0, 0] || descriptor[3] != 0xfc {
			return None;
		}
		let text = &descriptor[5..];
		let end = text.iter().position(|&b| b == b'\n').unwrap_or(text.len());
		let name = String::from_utf8_lossy(&text[..end]).trim().to_owned();
		(!name.is_empty()).then_some(name)
	})
}

/// Pixels per point: the desktop's `Xft.dpi` over 96, else 1.
fn scale(conn: &RustConnection) -> f32 {
	let Ok(Some(database)) = x11rb::resource_manager::new_from_resource_manager(conn) else {
		return 1.0;
	};
	database
		.get_string("Xft.dpi", "")
		.and_then(|dpi| dpi.trim().parse::<f32>().ok())
		.filter(|dpi| dpi.is_finite() && *dpi > 0.0)
		.map_or(1.0, |dpi| dpi / 96.0)
}

/// The connection to the X server broke (the server exited, the session
/// ended).
fn gone(error: impl fmt::Display) -> Failure {
	Failure::new(
		FailureKind::DisplayGone,
		aiden_i18n::tr!("x11.connection_lost", error = aiden_i18n::Arg::display(&error)),
	)
}

/// A request that expected a reply failed.
fn failed(error: ReplyError) -> Failure {
	match error {
		ReplyError::ConnectionError(error) => gone(error),
		ReplyError::X11Error(error) => Failure::new(
			FailureKind::Other,
			aiden_i18n::tr!("x11.request_refused", error = format!("{:?}", error.error_kind)),
		),
	}
}

/// Allocating an id (or the request using it) failed.
fn failed_id(error: ReplyOrIdError) -> Failure {
	match error {
		ReplyOrIdError::ConnectionError(error) => gone(error),
		ReplyOrIdError::X11Error(error) => failed(ReplyError::X11Error(error)),
		ReplyOrIdError::IdsExhausted => {
			Failure::new(FailureKind::Other, aiden_i18n::tr!("x11.no_ids"))
		},
	}
}

/// What the session thread and the event thread share.
struct Shared {
	/// The session ended: the event thread stops.
	stop:      AtomicBool,
	/// Wakes the event thread (stop, a clipboard to own).
	waker:     Waker,
	/// The shared monitor on the root window (it moves with mode changes).
	geometry:  Mutex<Rect>,
	/// Clipboard text that changed since the session last asked.
	clipboard: Mutex<Option<String>>,
	/// Clipboard text to own, from [`Source::set_clipboard`].
	inbox:     flume::Receiver<SetClipboard>,
}

/// A request to own the clipboard with `text`.
struct SetClipboard {
	/// The text.
	text: String,
	/// Where the event thread answers.
	done: flume::Sender<Result<(), Failure>>,
}

/// An eventfd that wakes the event thread out of `poll`.
struct Waker(OwnedFd);

impl Waker {
	/// A new, unsignalled waker.
	fn new() -> Result<Self, Failure> {
		// SAFETY: plain syscall; the result is checked before use.
		let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
		if fd < 0 {
			let error = std::io::Error::last_os_error();
			return Err(Failure::new(
				FailureKind::Other,
				aiden_i18n::tr!("x11.eventfd_failed", error = aiden_i18n::Arg::display(&error)),
			));
		}
		// SAFETY: `fd` is a new descriptor nothing else owns.
		Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
	}

	/// Signals it.
	fn wake(&self) {
		let one = 1u64.to_ne_bytes();
		// SAFETY: writes 8 bytes from a live buffer to the owned eventfd.
		let _ = unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), one.len()) };
	}

	/// Clears the signal.
	fn drain(&self) {
		let mut count = [0u8; 8];
		// SAFETY: reads at most 8 bytes into a live buffer from the owned,
		// non-blocking eventfd.
		let _ = unsafe { libc::read(self.0.as_raw_fd(), count.as_mut_ptr().cast(), count.len()) };
	}
}

/// A shared X11 monitor: input on this (the session's) thread, capture and
/// the clipboard on the event thread.
struct X11Source {
	/// XTEST injection.
	input:    input::Input,
	/// What the event thread shares.
	shared:   Arc<Shared>,
	/// Clipboard text for the event thread to own.
	requests: flume::Sender<SetClipboard>,
}

impl Source for X11Source {
	fn motion(&mut self, x: f32, y: f32) -> Result<(), Failure> {
		self.input.motion(x, y)
	}

	fn button(&mut self, button: Button, down: bool) -> Result<(), Failure> {
		self.input.button(button, down)
	}

	fn wheel(&mut self, dx: f32, dy: f32, lines: bool) -> Result<(), Failure> {
		self.input.wheel(dx, dy, lines)
	}

	fn key(&mut self, code: Code, down: bool) -> Result<(), Failure> {
		self.input.key(code, down)
	}

	fn text(&mut self, text: &str) -> Result<(), Failure> {
		self.input.text(text)
	}

	fn clipboard(&mut self) -> Option<String> {
		self.shared.clipboard.lock().take()
	}

	fn set_clipboard(&mut self, text: &str) -> Result<(), Failure> {
		let (done, answer) = flume::bounded(1);
		let stopped = || Failure::new(FailureKind::Other, aiden_i18n::tr!("x11.stopped"));
		self
			.requests
			.send(SetClipboard { text: text.to_owned(), done })
			.map_err(|_| stopped())?;
		self.shared.waker.wake();
		answer.recv_timeout(SET_CLIPBOARD_TIMEOUT).map_err(|_| {
			Failure::new(FailureKind::Other, aiden_i18n::tr!("x11.clipboard_unavailable"))
		})?
	}
}

impl Drop for X11Source {
	fn drop(&mut self) {
		// The event thread may be inside the sink: it notices and exits on its
		// own, releasing its connection (and with it the server's resources).
		self.shared.stop.store(true, Ordering::Relaxed);
		self.shared.waker.wake();
	}
}

/// Flushes `conn`, reporting a broken connection.
fn flush(conn: &RustConnection) -> Result<(), Failure> {
	conn.flush().map_err(|e: ConnectionError| gone(e))
}

#[cfg(test)]
mod tests {
	use super::edid_name;

	#[test]
	fn edid_monitor_name() {
		let mut edid = vec![0u8; 128];
		// A detailed timing descriptor first, then the name.
		edid[54] = 0x02;
		edid[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
		edid[77..90].copy_from_slice(b"DELL U2720Q\n ");
		assert_eq!(edid_name(&edid).as_deref(), Some("DELL U2720Q"));
		edid[75] = 0xff; // a serial number descriptor instead
		assert_eq!(edid_name(&edid), None);
	}
}
