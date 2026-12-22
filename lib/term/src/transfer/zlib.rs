//! RFC 1950 (zlib) streams for the file transfer protocol.
//!
//! `miniz_oxide`'s streaming API only speaks raw deflate, while the file
//! transfer protocol carries genuine zlib streams (a two byte header, the
//! deflate data, then an Adler-32 trailer); this wraps its deflate and inflate
//! with that framing.
//!
//! Both directions work incrementally over the 4096 byte chunks the protocol
//! splits payloads into, and neither ever buffers the whole file: the inflate
//! side pushes decompressed bytes into a caller supplied sink so a large file
//! is streamed straight to disk.

use std::io;

use miniz_oxide::{
	DataFormat, MZError, MZFlush, MZStatus,
	deflate::{CompressionLevel, core::CompressorOxide, stream::deflate},
	inflate::stream::{InflateState, inflate},
	mz_adler32_oxide,
};

/// Scratch space handed to miniz for one round trip.
const CHUNK: usize = 16 * 1024;

/// zlib header: deflate method, 32 KiB window, default compression level.
const ZLIB_HEADER: [u8; 2] = [0x78, 0x9c];

/// Streaming zlib compressor producing one RFC 1950 stream.
///
/// The deflate state is boxed because it is far too large to move around on
/// the stack.
pub(crate) struct Compressor {
	inner:    Box<CompressorOxide>,
	adler:    u32,
	started:  bool,
	finished: bool,
}

impl Compressor {
	/// A compressor using the default deflate level.
	pub(crate) fn new() -> Self {
		Self {
			inner:    Box::new(CompressorOxide::with_format_and_level(
				DataFormat::Raw,
				CompressionLevel::DefaultLevel,
			)),
			adler:    1,
			started:  false,
			finished: false,
		}
	}

	/// Compresses `input`, appending the zlib bytes it produced to `out`.
	///
	/// Encoding cannot fail for well formed input, so a miniz error (which
	/// would mean an out of memory or a parameter bug) is swallowed rather
	/// than pushed onto every caller.
	pub(crate) fn compress(&mut self, input: &[u8], out: &mut Vec<u8>) {
		if self.finished {
			return;
		}
		self.adler = mz_adler32_oxide(self.adler, input);
		self.start(out);
		let _ = self.run(input, MZFlush::None, out);
	}

	/// Terminates the stream, appending the final deflate bytes and the
	/// Adler-32 trailer to `out`.
	pub(crate) fn finish(&mut self, out: &mut Vec<u8>) {
		if self.finished {
			return;
		}
		self.start(out);
		let _ = self.run(&[], MZFlush::Finish, out);
		out.extend_from_slice(&self.adler.to_be_bytes());
		self.finished = true;
	}

	/// Writes the zlib header into `out` the first time output is produced.
	fn start(&mut self, out: &mut Vec<u8>) {
		if !self.started {
			out.extend_from_slice(&ZLIB_HEADER);
			self.started = true;
		}
	}

	/// Feeds one buffer through the raw deflate encoder.
	///
	/// `MZError::Buf` only means miniz could make no progress, which happens
	/// routinely once the input is exhausted, so it is not a failure here.
	fn run(&mut self, input: &[u8], flush: MZFlush, out: &mut Vec<u8>) -> Result<MZStatus, MZError> {
		let mut buf = [0u8; CHUNK];
		let mut pos = 0;
		loop {
			let res = deflate(&mut self.inner, &input[pos..], &mut buf, flush);
			let status = match res.status {
				Ok(status) => status,
				Err(MZError::Buf) => MZStatus::Ok,
				Err(err) => return Err(err),
			};
			pos += res.bytes_consumed;
			out.extend_from_slice(&buf[..res.bytes_written]);
			if status == MZStatus::StreamEnd
				|| flush != MZFlush::Finish && pos == input.len() && res.bytes_written < buf.len()
			{
				return Ok(status);
			}
			if res.bytes_consumed == 0 && res.bytes_written == 0 {
				// Nothing can progress, so stop rather than spin.
				return Ok(status);
			}
		}
	}
}

/// Streaming zlib decompressor for one RFC 1950 stream.
pub(crate) struct Decompressor {
	inner: Box<InflateState>,
	done:  bool,
}

impl Decompressor {
	/// A decompressor expecting a zlib wrapped deflate stream.
	pub(crate) fn new() -> Self {
		Self { inner: InflateState::new_boxed(DataFormat::Zlib), done: false }
	}

	/// Decompresses `input`, handing every byte of output to `sink`.
	///
	/// `last` marks the end of the stream, in which case the stream must be
	/// complete and its Adler-32 checksum must verify.
	pub(crate) fn decompress(
		&mut self,
		input: &[u8],
		last: bool,
		sink: &mut dyn FnMut(&[u8]) -> io::Result<()>,
	) -> io::Result<()> {
		if self.done {
			return Ok(());
		}
		let mut buf = [0u8; CHUNK];
		let mut pos = 0;
		// Input is always drained without a finishing flush: miniz only accepts
		// a finishing call as the very first one if the whole output fits in a
		// single output buffer, which the protocol's 4096 byte chunks cannot
		// promise.
		loop {
			let res = inflate(&mut self.inner, &input[pos..], &mut buf, MZFlush::None);
			let status = match res.status {
				Ok(status) => status,
				// `Buf` also reports a full output buffer, which just means
				// another round is needed, so the checks below decide.
				Err(MZError::Buf) => MZStatus::Ok,
				Err(err) => {
					return Err(invalid(&aiden_i18n::tr!(
						"transfer_zlib.zlib_inflate_error",
						err = format!("{:?}", err)
					)));
				},
			};
			let (consumed, written) = (res.bytes_consumed, res.bytes_written);
			pos += consumed;
			sink(&buf[..written])?;
			if status == MZStatus::StreamEnd {
				// Any bytes after the trailer are ignored, as kitty does.
				self.done = true;
				return Ok(());
			}
			if pos == input.len() && written < buf.len() {
				break;
			}
			if consumed == 0 && written == 0 {
				if pos != input.len() {
					return Err(invalid(&aiden_i18n::tr!(
						"transfer_zlib.zlib_stream_made_no_progress"
					)));
				}
				break;
			}
		}
		if !last {
			return Ok(());
		}
		// Drain whatever the decompressor still holds and check that the stream
		// really did end.
		loop {
			let res = inflate(&mut self.inner, &[], &mut buf, MZFlush::Finish);
			let written = res.bytes_written;
			let status = match res.status {
				Ok(status) => status,
				Err(MZError::Buf) => {
					return Err(invalid(&aiden_i18n::tr!("transfer_zlib.truncated_zlib_stream")));
				},
				Err(err) => {
					return Err(invalid(&aiden_i18n::tr!(
						"transfer_zlib.zlib_inflate_error",
						err = format!("{:?}", err)
					)));
				},
			};
			sink(&buf[..written])?;
			if status == MZStatus::StreamEnd {
				self.done = true;
				return Ok(());
			}
			if written == 0 {
				return Err(invalid(&aiden_i18n::tr!("transfer_zlib.truncated_zlib_stream")));
			}
		}
	}
}

/// Builds the error reported for compressed data that cannot be decoded.
fn invalid(msg: &str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Compresses `data` in small pieces, as the protocol would.
	fn compress_in_pieces(data: &[u8]) -> Vec<u8> {
		let mut z = Compressor::new();
		let mut compressed = Vec::new();
		for chunk in data.chunks(1000) {
			z.compress(chunk, &mut compressed);
		}
		z.finish(&mut compressed);
		compressed
	}

	/// Decompresses `compressed` one byte at a time, as a peer's chunks would.
	fn decompress_in_pieces(compressed: &[u8]) -> io::Result<Vec<u8>> {
		let mut d = Decompressor::new();
		let mut out = Vec::new();
		let mut rest = compressed;
		while !rest.is_empty() {
			let take = rest.len().min(7);
			let (head, tail) = rest.split_at(take);
			let is_last = tail.is_empty();
			d.decompress(head, is_last, &mut |bytes| {
				out.extend_from_slice(bytes);
				Ok(())
			})?;
			rest = tail;
		}
		Ok(out)
	}

	#[test]
	fn round_trips_various_sizes() {
		for size in [0usize, 1, 2, 4095, 4096, 4097, 100_000] {
			let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
			let compressed = compress_in_pieces(&data);
			assert_eq!(
				&compressed[..2],
				&ZLIB_HEADER,
				"stream must carry the zlib header, size {size}"
			);
			assert_eq!(decompress_in_pieces(&compressed).unwrap(), data, "size {size}");
		}
	}

	#[test]
	fn round_trips_a_payload_larger_than_the_scratch_buffer() {
		// Incompressible data, so both the compressor and the decompressor have
		// to make several passes over their scratch buffers.
		let mut state = 0x1234_5678_9abc_def0_u64;
		let data: Vec<u8> = (0..300_000)
			.map(|_| {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				(state >> 24) as u8
			})
			.collect();
		let compressed = compress_in_pieces(&data);
		assert!(
			compressed.len() > 4 * CHUNK,
			"the payload should need several passes, got {}",
			compressed.len()
		);
		assert_eq!(decompress_in_pieces(&compressed).unwrap(), data);
	}

	#[test]
	fn decompresses_in_one_call_more_than_the_scratch_buffer_holds() {
		let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
		let compressed = compress_in_pieces(&data);
		let mut d = Decompressor::new();
		let mut out = Vec::new();
		d.decompress(&compressed, true, &mut |bytes| {
			out.extend_from_slice(bytes);
			Ok(())
		})
		.unwrap();
		assert_eq!(out, data);
	}

	#[test]
	fn compressed_output_is_actually_compressed() {
		let compressed = compress_in_pieces(&[b'a'; 10_000]);
		assert!(compressed.len() < 200, "unexpectedly large output: {}", compressed.len());
	}

	#[test]
	fn rejects_damaged_stream() {
		let mut d = Decompressor::new();
		let mut sink = |_: &[u8]| Ok(());
		assert!(
			d.decompress(&[0x78, 0x9c, 0x00, 0x01, 0x02], true, &mut sink)
				.is_err()
		);
	}

	#[test]
	fn rejects_truncated_stream() {
		let compressed = compress_in_pieces(b"hello world, this is a payload");
		let mut d = Decompressor::new();
		let mut sink = |_: &[u8]| Ok(());
		let n = compressed.len() - 1;
		assert!(d.decompress(&compressed[..n], true, &mut sink).is_err());
	}

	#[test]
	fn rejects_wrong_adler32() {
		let mut compressed = compress_in_pieces(b"some payload data");
		let last = compressed.len() - 1;
		compressed[last] ^= 0xff;
		let mut d = Decompressor::new();
		let mut sink = |_: &[u8]| Ok(());
		assert!(d.decompress(&compressed, true, &mut sink).is_err());
	}

	#[test]
	fn empty_end_data_after_end_of_stream_is_ignored() {
		let compressed = compress_in_pieces(b"payload");
		let mut d = Decompressor::new();
		let mut out = Vec::new();
		d.decompress(&compressed, true, &mut |bytes| {
			out.extend_from_slice(bytes);
			Ok(())
		})
		.unwrap();
		let before = out.len();
		d.decompress(&[], true, &mut |bytes| {
			out.extend_from_slice(bytes);
			Ok(())
		})
		.unwrap();
		assert_eq!(out.len(), before);
		assert_eq!(out, b"payload");
	}

	#[test]
	fn empty_stream_finishes() {
		let compressed = compress_in_pieces(b"");
		assert!(compressed.len() > 4, "a finished empty stream still has framing");
		assert_eq!(decompress_in_pieces(&compressed).unwrap(), Vec::<u8>::new());
	}
}
