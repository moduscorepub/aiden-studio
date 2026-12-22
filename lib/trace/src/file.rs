//! The log file: a line goes into memory on the thread that logs it; the
//! `aiden-log` thread writes it out, rotating the file by size.

use std::{
	fs::{self, File, OpenOptions},
	io::{self, Write},
	path::{Path, PathBuf},
	sync::{Arc, OnceLock},
	time::Duration,
};

use parking_lot::{Condvar, Mutex};
use aiden_thread::{Builder, Qos};
use tracing::{Level, Metadata};
use tracing_subscriber::fmt::{MakeWriter, format::Writer, time::FormatTime};

/// The size past which the file moves to `<role>.1.log`.
const CAP: u64 = 16 << 20;
/// Generations kept besides the current file.
const KEEP: u32 = 2;
/// Buffered bytes that wake the writer before its interval is up.
const WAKE: usize = 64 << 10;
/// Buffered bytes past which new lines are dropped (the disk is stuck).
const MAX_PENDING: usize = 8 << 20;
/// The writer's interval when nothing urgent arrives.
const INTERVAL: Duration = Duration::from_secs(1);

/// The open log, for [`flush`].
static LOG: OnceLock<Arc<Shared>> = OnceLock::new();

/// The log file as the formatter's writer.
#[derive(Clone)]
pub struct LogFile(Arc<Shared>);

/// What the logging threads and the writer share.
struct Shared {
	/// Formatted lines not yet written, and how many were dropped.
	pending: Mutex<Pending>,
	/// Wakes the writer.
	wake:    Condvar,
	/// The file; held across taking a batch and writing it, so batches land
	/// in order whoever writes them.
	disk:    Mutex<Disk>,
}

/// Lines waiting for the writer.
#[derive(Default)]
struct Pending {
	/// The bytes.
	bytes:   Vec<u8>,
	/// Lines dropped since the last write because `bytes` was full.
	dropped: u64,
}

/// The file on disk.
struct Disk {
	/// `<dir>/<role>.log`.
	path:   PathBuf,
	/// The open file (`None` after a failed rotation's reopen).
	file:   Option<File>,
	/// Its length.
	len:    u64,
	/// Whether a write failed (said once on standard error).
	failed: bool,
}

impl LogFile {
	/// Opens (appends to) `<dir>/<role>.log`, creating the directory, and
	/// starts its writer.
	pub fn open(dir: &Path, role: &str) -> io::Result<Self> {
		fs::create_dir_all(dir)?;
		let disk = Disk::open(dir.join(format!("{role}.log")))?;
		let shared = Arc::new(Shared {
			pending: Mutex::new(Pending::default()),
			wake:    Condvar::new(),
			disk:    Mutex::new(disk),
		});
		let writer = Arc::clone(&shared);
		Builder::new("aiden-log", Qos::Background).spawn(move || writer.run())?;
		let _ = LOG.set(Arc::clone(&shared));
		Ok(Self(shared))
	}
}

/// Writes the buffered lines from the calling thread.
pub fn flush() {
	if let Some(shared) = LOG.get() {
		shared.write_pending();
	}
}

/// Wakes the writer for the buffered lines, without waiting for it.
pub fn flush_soon() {
	let Some(shared) = LOG.get() else { return };
	let pending = !shared.pending.lock().bytes.is_empty();
	if pending {
		shared.wake.notify_one();
	}
}

impl Shared {
	/// The writer thread: writes what is buffered every [`INTERVAL`], or as
	/// soon as a warning, an error or [`WAKE`] bytes arrive.
	fn run(&self) {
		loop {
			{
				let mut pending = self.pending.lock();
				if pending.bytes.is_empty() {
					self.wake.wait_for(&mut pending, INTERVAL);
				}
			}
			self.write_pending();
		}
	}

	/// Takes the buffered lines and writes them.
	fn write_pending(&self) {
		let mut disk = self.disk.lock();
		let (bytes, dropped) = {
			let mut pending = self.pending.lock();
			let bytes = std::mem::take(&mut pending.bytes);
			(bytes, std::mem::take(&mut pending.dropped))
		};
		if !bytes.is_empty() {
			disk.write(&bytes);
		}
		if dropped > 0 {
			disk.write(format!("({dropped} log lines dropped: the disk fell behind)\n").as_bytes());
		}
	}
}

impl Disk {
	/// Opens `path` for appending.
	fn open(path: PathBuf) -> io::Result<Self> {
		let file = append(&path)?;
		let len = file.metadata().map_or_default(|m| m.len());
		Ok(Self { path, file: Some(file), len, failed: false })
	}

	/// Appends `bytes`, rotating first when the file is full.
	fn write(&mut self, bytes: &[u8]) {
		if self.len >= CAP {
			self.rotate();
		}
		let Some(file) = &mut self.file else { return };
		match file.write_all(bytes) {
			Ok(()) => self.len += bytes.len() as u64,
			Err(e) => {
				if !std::mem::replace(&mut self.failed, true) {
					crate::errln!("aiden-trace: cannot write {}: {e}", self.path.display());
				}
			},
		}
	}

	/// Moves `<role>.log` to `<role>.1.log` (and that one on, dropping the
	/// oldest) and starts a new file. Renames can fail (another process's
	/// rotation won the race, Windows sharing): the file is reopened anyway.
	fn rotate(&mut self) {
		self.file = None;
		for n in (1..KEEP).rev() {
			let _ = fs::rename(generation(&self.path, n), generation(&self.path, n + 1));
		}
		let _ = fs::rename(&self.path, generation(&self.path, 1));
		self.file = append(&self.path).ok();
		self.len = self
			.file
			.as_ref()
			.and_then(|f| f.metadata().ok())
			.map_or_default(|m| m.len());
	}
}

/// `path` opened for appending, created if missing.
fn append(path: &Path) -> io::Result<File> {
	OpenOptions::new().create(true).append(true).open(path)
}

/// Generation `n` of the log at `path`: `<role>.<n>.log`.
fn generation(path: &Path, n: u32) -> PathBuf {
	let stem = path.file_stem().unwrap_or_default().to_string_lossy();
	path.with_file_name(format!("{stem}.{n}.log"))
}

/// One formatted line on its way to the buffer.
pub struct Line<'a> {
	/// The log.
	shared: &'a Shared,
	/// A warning or an error: the writer wakes for it.
	urgent: bool,
}

impl Write for Line<'_> {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		let wake = {
			let mut pending = self.shared.pending.lock();
			if pending.bytes.len() + buf.len() > MAX_PENDING {
				pending.dropped += 1;
				return Ok(buf.len());
			}
			pending.bytes.extend_from_slice(buf);
			self.urgent || pending.bytes.len() >= WAKE
		};
		if wake {
			self.shared.wake.notify_one();
		}
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

impl<'a> MakeWriter<'a> for LogFile {
	type Writer = Line<'a>;

	fn make_writer(&'a self) -> Self::Writer {
		Line { shared: &self.0, urgent: false }
	}

	fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
		Line { shared: &self.0, urgent: *meta.level() <= Level::WARN }
	}
}

/// A line's stamp: local time to the millisecond with its offset, and the
/// process id (processes of one role can share a file).
pub struct Stamp {
	/// The system time zone, looked up once.
	zone: jiff::tz::TimeZone,
	/// This process's id.
	pid:  u32,
}

impl Stamp {
	/// The stamp of this process in the system time zone.
	pub fn new() -> Self {
		Self { zone: jiff::tz::TimeZone::system(), pid: std::process::id() }
	}
}

impl FormatTime for Stamp {
	fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
		let now = jiff::Timestamp::now();
		let offset = self.zone.to_offset(now);
		write!(w, "{:.3} {}", now.display_with_offset(offset), self.pid)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A log in a scratch directory, without its writer thread.
	fn scratch(dir: &Path) -> Shared {
		Shared {
			pending: Mutex::new(Pending::default()),
			wake:    Condvar::new(),
			disk:    Mutex::new(Disk::open(dir.join("app.log")).expect("open")),
		}
	}

	fn line(shared: &Shared, text: &str) {
		Line { shared, urgent: false }
			.write_all(text.as_bytes())
			.expect("write");
	}

	#[test]
	fn lines_reach_the_file_in_order() {
		let dir = tempfile::tempdir().expect("dir");
		let shared = scratch(dir.path());
		line(&shared, "one\n");
		line(&shared, "two\n");
		shared.write_pending();
		line(&shared, "three\n");
		shared.write_pending();
		let text = fs::read_to_string(dir.path().join("app.log")).expect("read");
		assert_eq!(text, "one\ntwo\nthree\n");
	}

	#[test]
	fn rotation_keeps_two_older_generations() {
		let dir = tempfile::tempdir().expect("dir");
		let shared = scratch(dir.path());
		for n in 0..4 {
			line(&shared, &format!("{n}\n"));
			shared.write_pending();
			// The next write finds the file full.
			shared.disk.lock().len = CAP;
		}
		let read = |name: &str| fs::read_to_string(dir.path().join(name)).expect(name);
		assert_eq!(read("app.log"), "3\n");
		assert_eq!(read("app.1.log"), "2\n");
		assert_eq!(read("app.2.log"), "1\n");
		assert!(!dir.path().join("app.3.log").exists());
	}

	#[test]
	fn a_full_buffer_drops_lines_and_says_so() {
		let dir = tempfile::tempdir().expect("dir");
		let shared = scratch(dir.path());
		let big = "x".repeat(MAX_PENDING - 10);
		line(&shared, &big);
		line(&shared, "dropped, too long\n");
		line(&shared, "dropped too\n");
		shared.write_pending();
		line(&shared, "\nkept\n");
		shared.write_pending();
		let text = fs::read_to_string(dir.path().join("app.log")).expect("read");
		assert!(text.starts_with(&big));
		assert!(text.ends_with("(2 log lines dropped: the disk fell behind)\n\nkept\n"));
	}
}
