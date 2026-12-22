//! The shared [`Input`] as `parquet` reads files: `parquet`'s own reader for
//! a [`std::fs::File`] clones the handle and seeks it, so readers on several
//! threads would move each other's offset.

use std::io::{self, BufReader, Read};

use parquet::{
	errors::Result,
	file::reader::{ChunkReader, Length},
};

use crate::table::input::Input;

impl Length for Input {
	fn len(&self) -> u64 {
		self.len
	}
}

impl ChunkReader for Input {
	type T = BufReader<At>;

	fn get_read(&self, start: u64) -> Result<Self::T> {
		Ok(BufReader::new(At { input: self.clone(), pos: start }))
	}

	fn get_bytes(&self, start: u64, length: usize) -> Result<bytes::Bytes> {
		Ok(self.bytes(start, length)?.into())
	}
}

/// A [`Read`] from `pos` on, for page headers (`parquet` buffers it).
#[derive(Debug)]
pub struct At {
	input: Input,
	pos:   u64,
}

impl Read for At {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		let n = self.input.read_at(buf, self.pos)?;
		self.pos += n as u64;
		Ok(n)
	}
}
