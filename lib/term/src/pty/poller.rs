//! The one thread that watches every quiet pseudoterminal of the process
//! (Unix): a terminal whose reader thread parked ([`reader::IDLE`]) waits
//! here for output, which starts it a reader thread again
//! ([`Port::output_ready`]), and input a program had no room for waits here
//! for room ([`Port::flush`]). After EOF it also watches for the child to
//! exit; an open, quiet terminal needs no periodic checks.
//!
//! It uses `poll`, which every Unix supports on a pseudoterminal's master;
//! the watched set is rebuilt for each wait. Only terminals whose PTYs
//! have closed need an exit-check deadline.
//!
//! [`reader::IDLE`]: super::reader::IDLE

use std::{
	io::{PipeReader, PipeWriter, Read as _, Write as _},
	os::fd::AsRawFd as _,
	sync::{Arc, OnceLock},
	thread,
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_thread::{Builder, Qos};

use super::port::Port;

/// The process's poller, once started.
static POLLER: OnceLock<Poller> = OnceLock::new();

/// Serializes starting the poller, which may fail (and be tried again).
static START: Mutex<()> = Mutex::new(());

/// How often to probe an unreaped child after its PTY closes.
const EXIT_POLL: Duration = Duration::from_millis(10);

/// The pseudoterminals the poller thread watches, and how to wake it when
/// they change.
pub(super) struct Poller {
	/// What is watched, by port.
	watched: Mutex<Vec<Watch>>,
	/// The wake pipe's write end (non-blocking): a byte makes the thread
	/// read `watched` again.
	wake:    PipeWriter,
}

/// One port the poller watches, and for what.
struct Watch {
	/// The port.
	port:   Arc<Port>,
	/// For output: its reader thread parked.
	output: bool,
	/// For room: input waits.
	room:   bool,
	/// For child exit: the PTY has closed.
	exit:   bool,
}

/// The process's poller, started by the first call.
///
/// # Errors
/// When the wake pipe or the thread cannot be created; a later call tries
/// again.
pub(super) fn get() -> std::io::Result<&'static Poller> {
	if let Some(poller) = POLLER.get() {
		return Ok(poller);
	}
	let _start = START.lock();
	if let Some(poller) = POLLER.get() {
		return Ok(poller);
	}
	let (woken, wake) = std::io::pipe()?;
	aiden_os::fd::set_nonblocking(&woken)?;
	aiden_os::fd::set_nonblocking(&wake)?;
	Builder::new("term-pty-poller", Qos::User).spawn(move || run(POLLER.wait(), &woken))?;
	Ok(POLLER.get_or_init(|| Poller { watched: Mutex::new(Vec::new()), wake }))
}

impl Poller {
	/// Watches `port` for output: its reader thread parked.
	pub(super) fn watch_output(&self, port: &Arc<Port>) {
		self.update(port, |watch| watch.output = true);
	}

	/// Stops watching `port` for output.
	pub(super) fn unwatch_output(&self, port: &Arc<Port>) {
		self.update(port, |watch| watch.output = false);
	}

	/// Watches `port` for room for the input it holds.
	pub(super) fn watch_room(&self, port: &Arc<Port>) {
		self.update(port, |watch| watch.room = true);
	}

	/// Stops watching `port` for room.
	pub(super) fn unwatch_room(&self, port: &Arc<Port>) {
		self.update(port, |watch| watch.room = false);
	}

	/// Watches `port`'s child after output closes.
	pub(super) fn watch_exit(&self, port: &Arc<Port>) {
		self.update(port, |watch| watch.exit = true);
	}

	/// Stops watching the dropped port for anything.
	pub(super) fn forget(&self, port: &Arc<Port>) {
		self.update(port, |watch| {
			watch.output = false;
			watch.room = false;
			watch.exit = false;
		});
	}

	/// Changes what `port` is watched for with `change`, forgetting it once
	/// it is watched for nothing, and wakes the thread to watch accordingly.
	fn update(&self, port: &Arc<Port>, change: impl FnOnce(&mut Watch)) {
		{
			let mut watched = self.watched.lock();
			let at = watched
				.iter()
				.position(|w| Arc::ptr_eq(&w.port, port))
				.unwrap_or_else(|| {
					watched.push(Watch {
						port:   Arc::clone(port),
						output: false,
						room:   false,
						exit:   false,
					});
					watched.len() - 1
				});
			change(&mut watched[at]);
			if !watched[at].output && !watched[at].room && !watched[at].exit {
				watched.swap_remove(at);
			}
		}
		// A full pipe already holds a wakeup.
		let _ = (&self.wake).write(&[1]);
	}
}

/// The poller thread: waits for what [`Poller::watched`] names and hands
/// each port that became ready to it.
fn run(poller: &Poller, woken: &PipeReader) {
	tracing::debug!("pty poller started");
	let mut fds: Vec<libc::pollfd> = Vec::new();
	let mut ports: Vec<(Arc<Port>, bool, bool)> = Vec::new();
	let mut exits = Vec::new();
	let mut next_exit = Instant::now();
	loop {
		fds.clear();
		ports.clear();
		exits.clear();
		fds.push(super::reader::pollfd(woken.as_raw_fd()));
		for watch in poller.watched.lock().iter() {
			if watch.exit {
				exits.push(Arc::clone(&watch.port));
			}
			let mut events = 0;
			if watch.output {
				events |= libc::POLLIN;
			}
			if watch.room {
				events |= libc::POLLOUT;
			}
			if events != 0 {
				fds.push(libc::pollfd { fd: watch.port.fd(), events, revents: 0 });
				ports.push((Arc::clone(&watch.port), watch.output, watch.room));
			}
		}
		let count = libc::nfds_t::try_from(fds.len()).unwrap_or(libc::nfds_t::MAX);
		let timeout = if exits.is_empty() {
			-1
		} else {
			let left = next_exit.saturating_duration_since(Instant::now());
			libc::c_int::try_from(left.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX)
		};
		// SAFETY: `fds` holds `count` valid pollfd structs and outlives the
		// call; each descriptor stays open while `ports` holds its port.
		if unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) } < 0 {
			let error = std::io::Error::last_os_error();
			if error.kind() != std::io::ErrorKind::Interrupted {
				tracing::error!(error = %error, "pty poller cannot poll");
				thread::sleep(std::time::Duration::from_millis(100));
			}
			continue;
		}
		if fds[0].revents != 0 {
			let mut drain = [0; 64];
			while matches!((&*woken).read(&mut drain), Ok(n) if n > 0) {}
		}
		for (fd, (port, output, room)) in fds[1..].iter().zip(&ports) {
			if *output && fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
				port.output_ready(poller);
			}
			if *room && fd.revents & (libc::POLLOUT | libc::POLLHUP | libc::POLLERR) != 0 {
				port.flush(poller);
			}
		}
		if !exits.is_empty() && Instant::now() >= next_exit {
			next_exit = Instant::now() + EXIT_POLL;
			for port in &exits {
				let pending = port.exit_pending();
				if pending != Some(true) {
					poller.update(port, |watch| watch.exit = false);
					if pending == Some(false) {
						port.out().child_exited();
					}
				}
			}
		}
	}
}
