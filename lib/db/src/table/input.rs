//! A table's file, read by position.
//!
//! Readers of one table run on several threads at once (a sort decodes
//! chunks in parallel), so they read at explicit offsets (`pread`,
//! `ReadFile` with an offset) through one shared handle instead of seeking
//! clones of it.

use std::{
	fs::File,
	io::{self, ErrorKind},
	path::Path,
	sync::Arc,
};

/// A file every reader of one table shares.
#[derive(Clone, Debug)]
pub struct Input {
	file:    Arc<File>,
	/// The length when opened.
	pub len: u64,
}

impl Input {
	/// Opens `path` for reading.
	pub fn open(path: &Path) -> io::Result<Self> {
		let file = File::open(path)?;
		let len = file.metadata()?.len();
		Ok(Self { file: Arc::new(file), len })
	}

	/// Reads the `length` bytes at `start`.
	pub fn bytes(&self, start: u64, length: usize) -> io::Result<Vec<u8>> {
		let mut buf = vec![0; length];
		self.read_exact_at(&mut buf, start)?;
		Ok(buf)
	}

	/// Fills `buf` from `pos` on.
	pub fn read_exact_at(&self, mut buf: &mut [u8], mut pos: u64) -> io::Result<()> {
		while !buf.is_empty() {
			match self.read_at(buf, pos) {
				Ok(0) => {
					return Err(io::Error::new(
						ErrorKind::UnexpectedEof,
						aiden_i18n::tr!("table.early_eof").into_owned(),
					));
				},
				Ok(n) => {
					buf = &mut buf[n..];
					pos += n as u64;
				},
				Err(e) if e.kind() == ErrorKind::Interrupted => {},
				Err(e) => return Err(e),
			}
		}
		Ok(())
	}

	/// Reads what is at `pos` into `buf`; how many bytes (0 at the end).
	#[cfg(unix)]
	pub fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
		std::os::unix::fs::FileExt::read_at(self.file.as_ref(), buf, pos)
	}

	/// Reads what is at `pos` into `buf`; how many bytes (0 at the end).
	#[cfg(windows)]
	pub fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
		std::os::windows::fs::FileExt::seek_read(self.file.as_ref(), buf, pos)
	}
}
