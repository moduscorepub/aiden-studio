//! Native generation: wire invariants, residuals, and stream errors.

use std::io::{self, Cursor, Read, Write};

use aiden_hpatch::{Error, apply, diff};

fn generated(old: &[u8], new: &[u8]) -> Vec<u8> {
	let mut patch = Vec::new();
	assert_eq!(diff(old, new, &mut patch).unwrap(), patch.len() as u64);
	let mut restored = Vec::new();
	assert_eq!(
		apply(&mut Cursor::new(old), &mut Cursor::new(&patch), &mut restored).unwrap(),
		new.len() as u64
	);
	assert_eq!(restored, new);
	patch
}

fn noise(length: usize) -> Vec<u8> {
	let mut state = 0x1234_5678_u32;
	(0..length)
		.map(|_| {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state as u8
		})
		.collect()
}

fn uint(bytes: &[u8], position: &mut usize, tag_bits: u8) -> (u64, bool) {
	let first = bytes[*position];
	*position += 1;
	let continuation = 0x80 >> tag_bits;
	let mut value = u64::from(first & (continuation - 1));
	let mut more = first & continuation != 0;
	while more {
		let byte = bytes[*position];
		*position += 1;
		value = value * 128 + u64::from(byte & 0x7f);
		more = byte & 0x80 != 0;
	}
	(value, tag_bits != 0 && first & 0x80 != 0)
}

#[derive(Default)]
struct Stats {
	compressed:     bool,
	steps:          usize,
	backward:       usize,
	residual_bytes: u64,
	literal_bytes:  u64,
}

/// Inspect wire sections independently of the production decoder, including
/// exact consumption of each residual stream and the declared step bound.
fn inspect(patch: &[u8]) -> Stats {
	assert_eq!(&patch[..10], b"HDIFFSF20&");
	let nul = patch[10..].iter().position(|&byte| byte == 0).unwrap() + 10;
	let mut position = nul + 1;
	let mut fields = [0; 6];
	for field in &mut fields {
		*field = uint(patch, &mut position, 0).0;
	}
	assert!(fields[3] <= 256 * 1024);
	let mut stats = Stats { compressed: fields[5] != 0, ..Stats::default() };
	let mut decoded = Vec::new();
	let data = if stats.compressed {
		assert_eq!(&patch[10..nul], b"zstd");
		assert_eq!(patch.len() - position, fields[5] as usize);
		ruzstd::decoding::StreamingDecoder::new(&patch[position..])
			.unwrap()
			.read_to_end(&mut decoded)
			.unwrap();
		decoded.as_slice()
	} else {
		assert_eq!(nul, 10);
		&patch[position..]
	};
	assert_eq!(data.len(), fields[4] as usize);
	let mut position = 0;
	let mut count = 0;
	let mut max_memory = 0;
	while count < fields[2] {
		stats.steps += 1;
		let covers_len = uint(data, &mut position, 0).0 as usize;
		let residuals_len = uint(data, &mut position, 0).0 as usize;
		max_memory = max_memory.max(covers_len + residuals_len);
		let covers = &data[position..position + covers_len];
		position += covers_len;
		let residuals = &data[position..position + residuals_len];
		position += residuals_len;
		let mut cover_pos = 0;
		let mut copied = 0;
		let mut gaps = 0;
		while cover_pos < covers.len() {
			stats.backward += usize::from(uint(covers, &mut cover_pos, 1).1);
			gaps += uint(covers, &mut cover_pos, 0).0;
			copied += uint(covers, &mut cover_pos, 0).0;
			count += 1;
		}
		let mut residual_pos = 0;
		let mut consumed = 0;
		let mut zeros = true;
		while consumed < copied {
			let length = uint(residuals, &mut residual_pos, 0).0;
			if !zeros {
				stats.residual_bytes += length;
				assert!(length as usize <= residuals.len() - residual_pos);
				residual_pos += length as usize;
			}
			consumed += length;
			zeros = !zeros;
		}
		assert_eq!(consumed, copied);
		assert_eq!(residual_pos, residuals.len());
		stats.literal_bytes += gaps;
		position += gaps as usize;
	}
	assert_eq!(count, fields[2]);
	assert_eq!(max_memory as u64, fields[3]);
	assert_eq!(position, data.len());
	stats
}

#[test]
fn reordered_sparse_changes_use_compressed_residuals() {
	let old = noise(262_144);
	let mut new = Vec::new();
	for block in [3, 1, 2, 0] {
		let start = new.len();
		new.extend_from_slice(&old[block * 65_536..(block + 1) * 65_536]);
		for index in (0..65_536).step_by(13) {
			new[start + index] = new[start + index].wrapping_add((index % 251 + 1) as u8);
		}
	}
	new.extend_from_slice(b"trailing literals\0\xff");
	let patch = generated(&old, &new);
	let stats = inspect(&patch);
	assert!(stats.compressed);
	assert!(stats.backward > 0);
	assert!(stats.residual_bytes > 19_000);
	assert!(stats.literal_bytes < 1024);
	assert!(patch.len() < new.len() / 20, "patch size {}", patch.len());
}

#[test]
fn moved_repeated_inserted_deleted_and_modified_spans() {
	let old = noise(131_072);
	let mut new = b"new prefix".to_vec();
	new.extend_from_slice(&old[65_537..100_001]);
	new.extend_from_slice(b"inserted bytes between moved regions");
	new.extend_from_slice(&old[3..32_768]);
	new[37] = new[37].wrapping_add(255);
	new[701] = new[701].wrapping_add(1);
	new.extend_from_slice(&old[65_537..100_001]);
	new.extend_from_slice(b"new suffix");
	let patch = generated(&old, &new);
	let stats = inspect(&patch);
	assert!(stats.backward != 0);
	assert!(stats.literal_bytes < 1024);
	assert!(patch.len() < new.len() / 20);
}

#[test]
fn no_shared_anchors_preserve_all_new_bytes() {
	let old = noise(8192);
	let new: Vec<_> = old.iter().map(|byte| byte.wrapping_add(1)).collect();
	let patch = generated(&old, &new);
	let stats = inspect(&patch);
	assert_eq!(stats.literal_bytes, new.len() as u64);
	assert_eq!(stats.residual_bytes, 0);
}

#[test]
fn varint_match_and_chunk_boundaries() {
	let old = noise(131_200);
	for length in [0, 1, 7, 8, 15, 16, 17, 63, 64, 127, 128, 16_383, 16_384, 65_535, 65_536, 65_537]
	{
		inspect(&generated(&old, &old[..length]));
		inspect(&generated(&[], &old[..length]));
	}
	for start in [63, 64, 127, 128, 16_383, 16_384] {
		let mut new = old[start..start + 256].to_vec();
		new.extend_from_slice(&old[..128]);
		inspect(&generated(&old, &new));
	}
}

#[test]
fn residuals_cross_bounded_steps() {
	let old = noise(2 * 1024 * 1024);
	let mut new = old.clone();
	for index in (0..new.len()).step_by(13) {
		new[index] = new[index].wrapping_add((index % 251 + 1) as u8);
	}
	let patch = generated(&old, &new);
	let stats = inspect(&patch);
	assert!(stats.steps >= 2);
	assert!(stats.residual_bytes > 150_000);
	assert!(patch.len() < new.len() / 20);
}

#[test]
fn many_small_covers_cross_steps() {
	let old = noise(32 * 8192);
	let mut new = Vec::with_capacity(old.len());
	for block in old.as_chunks::<32>().0.iter().rev() {
		new.extend_from_slice(block);
	}
	let patch = generated(&old, &new);
	let stats = inspect(&patch);
	assert!(stats.steps >= 2);
	assert!(stats.backward > 4096);
	assert!(patch.len() < new.len() / 4);
}

#[derive(Debug)]
struct Failure;

impl std::fmt::Display for Failure {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str("original writer failure")
	}
}

impl std::error::Error for Failure {}

struct ShortWriter {
	bytes:      Vec<u8>,
	fail_after: usize,
}

impl Write for ShortWriter {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		if self.bytes.len() == self.fail_after {
			return Err(io::Error::new(io::ErrorKind::BrokenPipe, Failure));
		}
		let length = bytes.len().min(3).min(self.fail_after - self.bytes.len());
		self.bytes.extend_from_slice(&bytes[..length]);
		Ok(length)
	}

	fn flush(&mut self) -> io::Result<()> {
		panic!("diff must not flush a caller-owned writer")
	}
}

#[test]
fn short_writes_counts_and_original_errors() {
	let new = noise(128);
	let expected = generated(&[], &new);
	for fail_after in [0, 3, 17, expected.len() - 1] {
		let mut writer = ShortWriter { bytes: Vec::new(), fail_after };
		let Error::Io(error) = diff(&[], &new, &mut writer).unwrap_err() else {
			panic!("expected original writer error");
		};
		assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
		assert!(error.get_ref().unwrap().downcast_ref::<Failure>().is_some());
		assert_eq!(writer.bytes, expected[..fail_after]);
	}
	let mut writer = ShortWriter { bytes: b"prefix".to_vec(), fail_after: usize::MAX };
	assert_eq!(diff(&[], &new, &mut writer).unwrap(), expected.len() as u64);
	assert_eq!(&writer.bytes[6..], expected);
	let mut empty = [];
	assert!(
		matches!(diff(&[], &new, &mut Cursor::new(&mut empty[..])), Err(Error::Io(error)) if error.kind() == io::ErrorKind::WriteZero)
	);
}
