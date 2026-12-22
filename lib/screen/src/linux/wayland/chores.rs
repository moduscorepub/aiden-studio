//! The session's chores thread: clipboard text to and from the portal, and
//! the end of pixel scrolls.
//!
//! The portal's clipboard works by file descriptors: reading the host's
//! clipboard (`SelectionRead`) and answering an application that pastes what
//! this session offered (`SelectionTransfer`, then `SelectionWrite` and
//! `SelectionWriteDone`) both move bytes through a pipe whose other end some
//! application serves, so they run here, with deadlines, never on the
//! session's thread or the signal thread.

use std::{
	fs::File,
	io::{self, Read, Write},
	os::fd::{AsRawFd, OwnedFd},
	sync::Arc,
	thread::JoinHandle,
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_filetype::clipboard::{LINUX_TEXT, preferred};
use aiden_thread::{Builder, Qos};
use zbus::{Connection, OwnedObjectPath, Variant};

use super::portal;

/// How long a clipboard transfer may take.
const TRANSFER_DEADLINE: Duration = Duration::from_secs(2);
/// The most clipboard text read from the host.
const MAX_TEXT: usize = 16 << 20;
/// A pause in pixel scrolling this long ends the scroll (the fingers
/// lifted).
const SCROLL_END: Duration = Duration::from_millis(150);
/// Owner changes this soon after the session starts describe what the
/// clipboard held already (the portal reports it as the session starts),
/// which is not news.
const INITIAL_OWNER: Duration = Duration::from_millis(500);

/// Work for the chores thread.
pub enum Chore {
	/// The host clipboard's owner changed: the `types` it offers; `own`:
	/// this session set it.
	Owner {
		/// MIME types offered.
		types: Vec<String>,
		/// This session owns the selection.
		own:   bool,
	},
	/// An application pastes what this session offered.
	Transfer {
		/// The type it asks for.
		mime:   String,
		/// Names the transfer.
		serial: u32,
	},
	/// A pixel scroll went out.
	Scrolled,
}

/// Text crossing the host's clipboard.
#[derive(Default)]
pub struct Clipboard {
	/// The host's clipboard text the viewer has not seen yet.
	incoming: Mutex<Option<String>>,
	/// What this session offers on the host's clipboard.
	outgoing: Mutex<Option<String>>,
}

impl Clipboard {
	/// The host clipboard's text, once per change.
	pub fn take_incoming(&self) -> Option<String> {
		self.incoming.lock().take()
	}

	/// Offers `text` to the host's applications.
	pub fn offer(&self, text: &str) {
		*self.outgoing.lock() = Some(text.to_owned());
	}

	/// Whether text is on offer.
	pub fn offered(&self) -> bool {
		self.outgoing.lock().is_some()
	}
}

/// The chores thread.
pub struct Chores {
	/// Its queue.
	tx:     flume::Sender<Chore>,
	/// Stops the thread, queued chores left undone.
	stop:   flume::Sender<()>,
	/// The thread.
	thread: Option<JoinHandle<()>>,
}

impl Chores {
	/// Starts the thread for `session`: it reads `rx` (fed through `tx` and
	/// by the signal thread) until the chores drop.
	pub fn start(
		conn: Connection,
		session: OwnedObjectPath,
		clipboard: Option<Arc<Clipboard>>,
		tx: flume::Sender<Chore>,
		rx: flume::Receiver<Chore>,
	) -> io::Result<Self> {
		let (stop, stopped) = flume::bounded(1);
		let thread = Builder::new("aiden-screen-chores", Qos::User)
			.spawn(move || run(&conn, &session, clipboard.as_deref(), &rx, &stopped))?;
		Ok(Self { tx, stop, thread: Some(thread) })
	}

	/// A pixel scroll went out: the scroll ends after a pause.
	pub fn scrolled(&self) {
		let _ = self.tx.send(Chore::Scrolled);
	}
}

impl Drop for Chores {
	fn drop(&mut self) {
		let _ = self.stop.send(());
		if let Some(thread) = self.thread.take() {
			let _ = thread.join();
		}
	}
}

/// The thread's loop, until `stopped` says so.
fn run(
	conn: &Connection,
	session: &OwnedObjectPath,
	clipboard: Option<&Clipboard>,
	rx: &flume::Receiver<Chore>,
	stopped: &flume::Receiver<()>,
) {
	let started = Instant::now();
	let mut scroll_end: Option<Instant> = None;
	loop {
		let select = flume::Selector::new()
			.recv(stopped, |_| None)
			.recv(rx, Result::ok);
		let woke = match scroll_end {
			Some(due) => select.wait_deadline(due),
			None => Ok(select.wait()),
		};
		let chore = match woke {
			Ok(Some(chore)) => chore,
			Ok(None) => break,
			Err(flume::select::SelectError::Timeout) => {
				scroll_end = None;
				end_scroll(conn, session);
				continue;
			},
		};
		match chore {
			Chore::Scrolled => scroll_end = Some(Instant::now() + SCROLL_END),
			Chore::Owner { types, own } => {
				if let Some(clipboard) = clipboard
					&& !own
					&& started.elapsed() >= INITIAL_OWNER
				{
					// Another application owns it now: this session's offer is gone.
					clipboard.outgoing.lock().take();
					read_selection(conn, session, clipboard, &types);
				}
			},
			Chore::Transfer { mime, serial } => {
				let _span = tracing::debug_span!("clipboard_transfer", mime).entered();
				let text = clipboard.and_then(|clipboard| clipboard.outgoing.lock().clone());
				let written = write_selection(conn, session, serial, text.as_deref());
				if let Err(e) = &written {
					tracing::debug!(error = %e, "cannot hand over the clipboard");
				}
				let done = (session, serial, written.is_ok());
				if let Err(e) = portal::clipboard_call(conn, "SelectionWriteDone", &done) {
					tracing::debug!(error = %e, "cannot finish the clipboard transfer");
				}
			},
		}
	}
}

/// Ends a pixel scroll (`NotifyPointerAxis` with `finish`).
fn end_scroll(conn: &Connection, session: &OwnedObjectPath) {
	let options = std::collections::HashMap::from([("finish", Variant::from(true))]);
	if let Err(e) = portal::notify(conn, "NotifyPointerAxis", &(session, options, 0.0_f64, 0.0_f64))
	{
		tracing::debug!(error = %e.message, "cannot end the scroll");
	}
}

/// Reads the host's clipboard as the first text type it offers among
/// `types` into `clipboard`.
fn read_selection(
	conn: &Connection,
	session: &OwnedObjectPath,
	clipboard: &Clipboard,
	types: &[String],
) {
	let Some(mime) = preferred(types.iter().map(String::as_str), &LINUX_TEXT) else {
		return;
	};
	let _span = tracing::debug_span!("clipboard_read", mime).entered();
	let read = portal::clipboard_call(conn, "SelectionRead", &(session, mime))
		.and_then(|reply| reply.body().deserialize::<zbus::OwnedFd>())
		.map_err(io::Error::other)
		.and_then(|fd| read_all(fd.into(), Instant::now() + TRANSFER_DEADLINE));
	match read {
		Ok(bytes) => {
			*clipboard.incoming.lock() = Some(String::from_utf8_lossy_owned(bytes));
		},
		Err(e) => tracing::debug!(error = %e, "cannot read the host's clipboard"),
	}
}

/// Answers transfer `serial` with `text` (`None`: the offer is gone).
fn write_selection(
	conn: &Connection,
	session: &OwnedObjectPath,
	serial: u32,
	text: Option<&str>,
) -> io::Result<()> {
	let text = text.ok_or_else(|| io::Error::other("nothing offered"))?;
	let fd = portal::clipboard_call(conn, "SelectionWrite", &(session, serial))
		.and_then(|reply| reply.body().deserialize::<zbus::OwnedFd>())
		.map_err(io::Error::other)?;
	write_all(fd.into(), text.as_bytes(), Instant::now() + TRANSFER_DEADLINE)
}

/// Reads `fd` to its end (at most [`MAX_TEXT`] bytes) before `deadline`.
fn read_all(fd: OwnedFd, deadline: Instant) -> io::Result<Vec<u8>> {
	aiden_os::fd::set_nonblocking(&fd)?;
	let mut file = File::from(fd);
	let mut bytes = Vec::new();
	let mut chunk = [0; 16 << 10];
	loop {
		match file.read(&mut chunk) {
			Ok(0) => return Ok(bytes),
			Ok(n) if bytes.len() + n > MAX_TEXT => {
				return Err(io::Error::other("the clipboard holds too much text"));
			},
			Ok(n) => bytes.extend_from_slice(&chunk[..n]),
			Err(e) if e.kind() == io::ErrorKind::WouldBlock => wait(&file, libc::POLLIN, deadline)?,
			Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
			Err(e) => return Err(e),
		}
	}
}

/// Writes all of `bytes` to `fd` before `deadline`, then closes it.
fn write_all(fd: OwnedFd, mut bytes: &[u8], deadline: Instant) -> io::Result<()> {
	aiden_os::fd::set_nonblocking(&fd)?;
	let mut file = File::from(fd);
	while !bytes.is_empty() {
		match file.write(bytes) {
			Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
			Ok(n) => bytes = &bytes[n..],
			Err(e) if e.kind() == io::ErrorKind::WouldBlock => wait(&file, libc::POLLOUT, deadline)?,
			Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
			Err(e) => return Err(e),
		}
	}
	Ok(())
}

/// Waits until `file` is ready for `events`, or fails at `deadline`.
fn wait(file: &File, events: libc::c_short, deadline: Instant) -> io::Result<()> {
	let left = deadline.saturating_duration_since(Instant::now());
	if left.is_zero() {
		return Err(io::ErrorKind::TimedOut.into());
	}
	let mut poll = libc::pollfd { fd: file.as_raw_fd(), events, revents: 0 };
	let millis = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
	// SAFETY: one valid `pollfd` that outlives the call.
	match unsafe { libc::poll(&raw mut poll, 1, millis) } {
		0 => Err(io::ErrorKind::TimedOut.into()),
		ready if ready > 0 => Ok(()),
		_ => {
			let e = io::Error::last_os_error();
			if e.kind() == io::ErrorKind::Interrupted {
				Ok(())
			} else {
				Err(e)
			}
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A pipe: (read end, write end).
	fn pipe() -> (OwnedFd, OwnedFd) {
		let (read, write) = std::io::pipe().expect("pipe");
		(read.into(), write.into())
	}

	#[test]
	fn reads_what_a_writer_sends_until_it_closes() {
		let (read, write) = pipe();
		let writer = Builder::new("chores-test-writer", Qos::User)
			.spawn(move || {
				let mut write = File::from(write);
				write.write_all("héllo ".as_bytes()).expect("write");
				std::thread::sleep(Duration::from_millis(20));
				write.write_all(b"world").expect("write");
			})
			.expect("start the writer");
		let bytes = read_all(read, Instant::now() + Duration::from_secs(5)).expect("read");
		writer.join().expect("writer");
		assert_eq!(String::from_utf8(bytes).expect("utf-8"), "héllo world");
	}

	#[test]
	fn a_stalled_transfer_times_out() {
		let (read, write) = pipe();
		let read = read_all(read, Instant::now() + Duration::from_millis(50));
		assert_eq!(read.expect_err("times out").kind(), io::ErrorKind::TimedOut);
		// A reader that never reads: the pipe fills, then the deadline.
		let (read_end, write_end) = pipe();
		let big = vec![b'x'; 1 << 20];
		let wrote = write_all(write_end, &big, Instant::now() + Duration::from_millis(50));
		assert_eq!(wrote.expect_err("times out").kind(), io::ErrorKind::TimedOut);
		drop((write, read_end));
	}
}
