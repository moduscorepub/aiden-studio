//! Wire-format compatibility, malformed input, and caller stream failures.

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use aiden_hpatch::{Error, apply};

const RESIDUAL: &[u8] = include_bytes!("fixtures/residual.hdiff");

fn run(old: &[u8], patch: &[u8]) -> Result<Vec<u8>, Error> {
	let mut output = Vec::new();
	let size = apply(&mut Cursor::new(old), &mut Cursor::new(patch), &mut output)?;
	assert_eq!(size, output.len() as u64);
	Ok(output)
}

fn uint(mut value: u64, output: &mut Vec<u8>) {
	let mut bytes = [0; 10];
	let mut start = bytes.len() - 1;
	bytes[start] = (value & 127) as u8;
	value >>= 7;
	while value != 0 {
		start -= 1;
		bytes[start] = (value & 127) as u8 | 128;
		value >>= 7;
	}
	output.extend_from_slice(&bytes[start..]);
}

fn patch(fields: [u64; 6], compression: &[u8], payload: &[u8]) -> Vec<u8> {
	let mut output = b"HDIFFSF20&".to_vec();
	output.extend_from_slice(compression);
	output.push(0);
	for value in fields {
		uint(value, &mut output);
	}
	output.extend_from_slice(payload);
	output
}

fn raw(new_size: u64, old_size: u64, count: u64, memory: u64, payload: &[u8]) -> Vec<u8> {
	patch([new_size, old_size, count, memory, payload.len() as u64, 0], b"", payload)
}

fn step(covers: &[u8], residual: &[u8], literals: &[u8], output: &mut Vec<u8>) {
	uint(covers.len() as u64, output);
	uint(residual.len() as u64, output);
	output.extend_from_slice(covers);
	output.extend_from_slice(residual);
	output.extend_from_slice(literals);
}

fn residual_inputs() -> (Vec<u8>, Vec<u8>) {
	let mut state = 0x1234_5678_u32;
	let old: Vec<_> = (0..262_144)
		.map(|_| {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state as u8
		})
		.collect();
	let mut new = Vec::new();
	for block in [3, 1, 2, 0] {
		let mut bytes = old[block * 65_536..(block + 1) * 65_536].to_vec();
		for index in (0..bytes.len()).step_by(13) {
			bytes[index] = bytes[index].wrapping_add((index % 251 + 1) as u8);
		}
		new.extend_from_slice(&bytes);
	}
	new.extend_from_slice(b"trailing literals\0\xff");
	(old, new)
}

#[test]
fn upstream_multistep_residuals_and_backward_covers() {
	// macOS HDiffPatch v5.1.3: hdiffz -d -m-6 -SD-4k -c-zstd-21-24 old new
	// residual.hdiff Inputs are exactly residual_inputs(). The upstream raw
	// encoding has 18 steps, 21 covers, two negative old deltas, and 60,677
	// payload bytes (step memory 3,939).
	let (old, expected) = residual_inputs();
	assert_eq!(run(&old, RESIDUAL).expect("upstream residual fixture"), expected);
}

#[test]
fn raw_steps_preserve_positions_but_reset_residual_runs() {
	let mut payload = Vec::new();
	step(&[2, 1, 2], &[2], b"!", &mut payload);
	// Previous old end is 4: signed delta -4 returns to old offset zero.
	// Previous new end is 3: gap 1 inserts '?' before this cover.
	step(&[0x84, 1, 2, 0, 2, 0], &[0, 2, 1, 255], b"?!!", &mut payload);
	assert_eq!(run(&[255, 1, 2, 3], &raw(8, 4, 3, 10, &payload)).unwrap(), b"!\x02\x03?\0\0!!");
}

#[test]
fn residual_literal_run_crosses_covers_and_large_reads() {
	let length = 131_073_u64;
	let mut covers = Vec::new();
	for count in [length, 17] {
		covers.extend_from_slice(&[0, 0]);
		uint(count, &mut covers);
	}
	let total = (length + 17) as usize;
	let mut residual = vec![0];
	uint(total as u64, &mut residual);
	residual.extend((0..total).map(|index| (index % 255 + 1) as u8));
	let mut payload = Vec::new();
	step(&covers, &residual, &[], &mut payload);
	let old = vec![255; total];
	let expected: Vec<_> = (0..total).map(|index| (index % 255) as u8).collect();
	assert_eq!(
		run(
			&old,
			&raw(total as u64, total as u64, 2, (covers.len() + residual.len()) as u64, &payload)
		)
		.unwrap(),
		expected
	);
}

#[test]
fn literal_only_and_empty_outputs() {
	for old in [b"".as_slice(), b"discarded old data".as_slice()] {
		assert!(
			run(old, &raw(0, old.len() as u64, 0, 0, &[]))
				.unwrap()
				.is_empty()
		);
		let mut payload = Vec::new();
		step(&[0, 3, 0], &[], b"new", &mut payload);
		assert_eq!(run(old, &raw(3, old.len() as u64, 1, 3, &payload)).unwrap(), b"new");
	}
}

#[test]
fn rejects_malformed_step_lengths_positions_and_residuals() {
	// A one-byte old source; each tuple is (new size, cover count, step memory,
	// payload).
	let cases: &[(u64, u64, u64, &[u8])] = &[
		(1, 1, 4, &[3, 1, 0, 0, 1, 1]), // valid baseline, checked separately below
		(1, 1, 3, &[3, 1, 0, 0, 1, 1]), // exceeds step memory
		(1, 1, 4, &[3, 1, 1, 0, 1, 1]), // old end out of bounds
		(1, 1, 4, &[3, 1, 0x81, 0, 1, 1]), // old position underflow
		(1, 1, 4, &[3, 1, 0, 1, 1, 1, 9]), // new end out of bounds
		(2, 1, 4, &[3, 1, 0, 0, 1, 1]), // output shorter than header
		(1, 2, 4, &[3, 1, 0, 0, 0, 1]), // nonterminal zero-length cover
		(1, 1, 4, &[3, 1, 0, 0, 1, 0x80]), // truncated residual varint
		(1, 1, 5, &[3, 2, 0, 0, 1, 0, 1]), // missing literal residual byte
		(1, 1, 3, &[3, 0, 0, 0, 1]),    // absent residual run
		(1, 1, 4, &[0, 1, 1]),          // step makes no progress
		(1, 1, 4, &[2, 1, 0, 0, 1]),    // truncated cover
		(1, 1, 4, &[3, 1, 0, 0, 1]),    // truncated step data
		(1, 1, 3, &[3, 0, 0, 1, 0]),    // missing literal gap data
		(1, 1, 4, &[0x80]),             // truncated step length
	];
	assert_eq!(run(&[7], &raw(1, 1, 1, 4, cases[0].3)).unwrap(), [7]);
	for (index, &(size, count, memory, payload)) in cases.iter().enumerate().skip(1) {
		assert!(
			matches!(run(&[7], &raw(size, 1, count, memory, payload)), Err(Error::Corrupt)),
			"case {index}"
		);
	}
	let payload = cases[0].3;
	for declared_size in [payload.len() as u64 - 1, payload.len() as u64 + 1] {
		let malformed = patch([1, 1, 1, 4, declared_size, 0], b"", payload);
		assert!(matches!(run(&[7], &malformed), Err(Error::Corrupt)));
	}
	let mut covers = vec![0, 0];
	uint(u64::MAX, &mut covers);
	let mut payload = Vec::new();
	step(&covers, &[1], &[], &mut payload);
	assert!(matches!(run(&[7], &raw(1, 1, 1, 32, &payload)), Err(Error::Corrupt)));
	let mut overflowing_header = b"HDIFFSF20&\0".to_vec();
	overflowing_header.extend_from_slice(&[0xff; 10]);
	overflowing_header.push(0);
	assert!(matches!(run(&[], &overflowing_header), Err(Error::Corrupt)));
}

#[test]
fn distinguishes_unsupported_compression_and_corrupt_compressed_data() {
	assert!(matches!(
		run(&[], &patch([1, 0, 1, 3, 100, 1], b"brotli", &[0])),
		Err(Error::Unsupported)
	));
	assert!(matches!(run(&[], &patch([1, 0, 1, 3, 100, 4], b"zstd", &[0; 4])), Err(Error::Corrupt)));
	let (old, _) = residual_inputs();
	for cut in [1, RESIDUAL.len() / 2, RESIDUAL.len() - 1] {
		assert!(matches!(run(&old, &RESIDUAL[..cut]), Err(Error::Corrupt)), "cut {cut}");
	}
}

#[test]
fn a_short_payload_declaring_a_huge_step_is_corrupt_not_out_of_memory() {
	// One raw zstd block holding only the step's two lengths, under a header
	// claiming sizes the payload never fills.
	let declared = 1 << 62;
	let mut lengths = Vec::new();
	uint(declared / 2, &mut lengths);
	uint(0, &mut lengths);
	let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, lengths.len() as u8];
	frame.extend_from_slice(&(((lengths.len() as u32) << 3) | 1).to_le_bytes()[..3]);
	frame.extend_from_slice(&lengths);
	let header = [declared, 0, 1, declared, declared, frame.len() as u64];
	assert!(matches!(run(&[], &patch(header, b"zstd", &frame)), Err(Error::Corrupt)));
}

#[test]
fn concatenated_checksummed_frames_and_skippable_frames() {
	// The raw payload of the upstream residual fixture, split at 1,000 and
	// 30,000 bytes, independently compressed with libzstd 1.5.7, level 3,
	// ZSTD_c_checksumFlag=1. Between frames 1 and 2 is skippable magic
	// 0x184d2a50, a little-endian length 5, and the bytes "skip!".
	const FRAMES: &[u8] = include_bytes!("fixtures/residual-frames.zstd");
	let (old, expected) = residual_inputs();
	let encode = |bytes: &[u8], size| {
		patch([262_163, 262_144, 21, 3_939, size, bytes.len() as u64], b"zstd", bytes)
	};
	assert_eq!(run(&old, &encode(FRAMES, 60_677)).unwrap(), expected);
	let mut with_final_skip = FRAMES.to_vec();
	with_final_skip.extend_from_slice(&[0x50, 0x2a, 0x4d, 0x18, 0, 0, 0, 0]);
	assert_eq!(run(&old, &encode(&with_final_skip, 60_677)).unwrap(), expected);
	// Adjust the header too: these are decoder truncations, not simply an
	// outer patch whose declared compressed length exceeds the input length.
	for cut in [FRAMES.len() - 1, 462 + 13 + 651] {
		assert!(matches!(run(&old, &encode(&FRAMES[..cut], 60_677)), Err(Error::Corrupt)));
	}
	let mut bad_checksum = FRAMES.to_vec();
	let last = bad_checksum.len() - 1;
	bad_checksum[last] ^= 1;
	assert!(matches!(run(&old, &encode(&bad_checksum, 60_677)), Err(Error::Corrupt)));
	for wrong_size in [60_676, 60_678] {
		assert!(matches!(run(&old, &encode(FRAMES, wrong_size)), Err(Error::Corrupt)));
	}
}

struct FaultyInput<'a> {
	inner:     Cursor<&'a [u8]>,
	fail_at:   u64,
	fail_seek: bool,
}

impl Read for FaultyInput<'_> {
	fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
		if self.inner.position() >= self.fail_at {
			return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected read error"));
		}
		let count = output
			.len()
			.min((self.fail_at - self.inner.position()) as usize);
		self.inner.read(&mut output[..count])
	}
}

impl Seek for FaultyInput<'_> {
	fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
		if self.fail_seek {
			return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected seek error"));
		}
		self.inner.seek(from)
	}
}

fn assert_io(result: Result<u64, Error>) {
	assert!(
		matches!(result, Err(Error::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied)
	);
}

#[test]
fn preserves_read_and_seek_errors_including_compressed_payload() {
	let (old, _) = residual_inputs();
	for fail_seek in [false, true] {
		let mut input = FaultyInput { inner: Cursor::new(old.as_slice()), fail_at: 0, fail_seek };
		assert_io(apply(&mut input, &mut Cursor::new(RESIDUAL), &mut Vec::new()));
		for fail_at in [0, 100, RESIDUAL.len() as u64 - 1] {
			let mut input = FaultyInput { inner: Cursor::new(RESIDUAL), fail_at, fail_seek };
			assert_io(apply(&mut Cursor::new(&old), &mut input, &mut Vec::new()));
		}
	}
}

#[test]
fn caller_writer_panics_are_not_converted_to_patch_errors() {
	// The former FFI implementation caught callback panics and resumed them;
	// the pure Rust implementation must retain that public behavior.
	struct Panicking;
	impl Write for Panicking {
		fn write(&mut self, _: &[u8]) -> io::Result<usize> {
			std::panic::panic_any(0x1234_u32);
		}

		fn flush(&mut self) -> io::Result<()> {
			Ok(())
		}
	}
	let mut payload = Vec::new();
	step(&[0, 1, 0], &[], b"x", &mut payload);
	let patch = raw(1, 0, 1, 3, &payload);
	let panic = std::panic::catch_unwind(|| {
		let _ = apply(&mut Cursor::new(&[]), &mut Cursor::new(&patch), &mut Panicking);
	})
	.expect_err("caller panic must propagate");
	assert_eq!(panic.downcast_ref::<u32>(), Some(&0x1234));
}

#[test]
fn handles_short_writes_and_preserves_write_errors() {
	struct Output {
		bytes:      Vec<u8>,
		fail_after: usize,
	}
	impl Write for Output {
		fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
			if self.bytes.len() >= self.fail_after {
				return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected write error"));
			}
			let count = bytes.len().min(7).min(self.fail_after - self.bytes.len());
			self.bytes.extend_from_slice(&bytes[..count]);
			Ok(count)
		}

		fn flush(&mut self) -> io::Result<()> {
			Ok(())
		}
	}
	let (old, expected) = residual_inputs();
	for fail_after in [0, 101, usize::MAX] {
		let mut output = Output { bytes: Vec::new(), fail_after };
		let result = apply(&mut Cursor::new(&old), &mut Cursor::new(RESIDUAL), &mut output);
		if fail_after == usize::MAX {
			assert_eq!(result.unwrap(), expected.len() as u64);
			assert_eq!(output.bytes, expected);
		} else {
			assert_io(result);
			assert_eq!(output.bytes, expected[..fail_after]);
		}
	}
}
