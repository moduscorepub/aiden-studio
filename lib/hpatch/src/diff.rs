//! Native, bounded-candidate matching and HDIFFSF20 encoding.

use std::io::Write;

use ruzstd::encoding::{CompressionLevel, compress_to_vec};

use crate::Error;

const ANCHOR: usize = 8;
const STRIDE: usize = 4;
const MIN_MATCH: usize = 16;
const MAX_BUCKETS: usize = 1 << 20;
const COVER_CHUNK: usize = 64 * 1024;
const STEP_MEMORY: usize = 256 * 1024;
const STEP_COVERS: usize = 4096;

/// Generates an `HDiffPatch` single-stream (`HDIFFSF20`) patch from immutable
/// in-memory inputs, returning the number of bytes written to `patch`.
///
/// The result interoperates with `hpatchz` and [`crate::apply`]. Matching uses
/// eight-byte anchors sampled every four old bytes, four candidates per hash
/// bucket, and aligned extension across sparse changes. It recognizes moved
/// regions, but is heuristic: it does not promise upstream's matching choices
/// or patch sizes. Bucket collisions can discard useful anchors; matches under
/// 16 bytes and regions without an eight-byte exact anchor become literals.
/// Zstd uses pure-Rust ruzstd's implemented `Fastest` level
/// (roughly zstd level 1), **not** upstream's level 21. Incompressible payloads
/// are stored without compression.
///
/// Working memory includes a compact old-data index (at most 4,194,304 `usize`
/// entries), the encoded payload and its compressed candidate, bounded step
/// buffers, and ruzstd's encoder workspace. Input slices are never copied in
/// full merely for matching. Patch generation is in-memory, not streaming;
/// decoder step memory is at most 256 KiB.
///
/// # Errors
/// [`Error::Io`] preserves writer failures; the writer may contain a partial
/// patch. Fallible generator allocations return [`Error::NoMemory`]. Ruzstd's
/// internal allocations use its own, infallible allocation API.
pub fn diff<W: Write>(old: &[u8], new: &[u8], patch: &mut W) -> Result<u64, Error> {
	let index = Index::new(old, new.len())?;
	let mut encoder = Encoder::new(new);
	let mut position = 0;
	while position + MIN_MATCH <= new.len() && !index.buckets.is_empty() {
		let mut best = None;
		let mut best_length = 0;
		// Preserve aligned regions even when repetitive anchors evict their
		// positions from a bucket. Bucket candidates also find moved regions.
		let bucket = &index.buckets[index.bucket(&new[position..])];
		for candidate in [Some(encoder.old_end), Some(position)]
			.into_iter()
			.chain(bucket.iter().map(|&offset| offset.checked_sub(1)))
			.flatten()
		{
			if candidate > old.len().saturating_sub(ANCHOR)
				|| old[candidate..candidate + ANCHOR] != new[position..position + ANCHOR]
			{
				continue;
			}
			let length = extension(&old[candidate..], &new[position..], 64);
			if length > best_length {
				best = Some(candidate);
				best_length = length;
			}
		}
		if best_length < MIN_MATCH {
			position += 1;
			continue;
		}
		let mut old_position = best.expect("a useful candidate was found");
		let length = extension(&old[old_position..], &new[position..], usize::MAX);
		let end = position + length;
		// Recover bytes skipped while searching for a sampled old anchor.
		while position > encoder.new_end
			&& old_position != 0
			&& old[old_position - 1] == new[position - 1]
		{
			position -= 1;
			old_position -= 1;
		}
		while position < end {
			let length = (end - position).min(COVER_CHUNK);
			encoder.cover(old, old_position, position, length)?;
			old_position += length;
			position += length;
		}
	}
	if encoder.new_end != new.len() {
		encoder.cover(old, encoder.old_end, new.len(), 0)?;
	}
	encoder.flush()?;
	drop(index);
	// Ruzstd currently implements only Fastest and Uncompressed. Never select
	// its advertised but unimplemented higher levels.
	let compressed = if encoder.payload.len() >= 64 {
		compress_to_vec(encoder.payload.as_slice(), CompressionLevel::Fastest)
	} else {
		Vec::new()
	};
	let use_compressed = !compressed.is_empty() && compressed.len() < encoder.payload.len();
	let payload = if use_compressed {
		&compressed
	} else {
		&encoder.payload
	};
	let mut header = Vec::new();
	header.try_reserve_exact(80).map_err(|_| Error::NoMemory)?;
	append(&mut header, b"HDIFFSF20&")?;
	append(&mut header, if use_compressed { b"zstd\0" } else { b"\0" })?;
	for value in [
		new.len() as u64,
		old.len() as u64,
		encoder.cover_count,
		encoder.step_memory as u64,
		encoder.payload.len() as u64,
		if use_compressed {
			compressed.len() as u64
		} else {
			0
		},
	] {
		integer(&mut header, value, Tag::None)?;
	}
	patch.write_all(&header)?;
	patch.write_all(payload)?;
	Ok(header.len() as u64 + payload.len() as u64)
}

struct Index {
	buckets: Vec<[usize; 4]>,
}

impl Index {
	fn new(old: &[u8], new_size: usize) -> Result<Self, Error> {
		if old.len() < MIN_MATCH || new_size < MIN_MATCH {
			return Ok(Self { buckets: Vec::new() });
		}
		let samples = (old.len() - ANCHOR) / STRIDE + 1;
		let count = samples
			.div_ceil(2)
			.clamp(64, MAX_BUCKETS)
			.next_power_of_two();
		let mut buckets = Vec::new();
		buckets
			.try_reserve_exact(count)
			.map_err(|_| Error::NoMemory)?;
		buckets.resize(count, [0; 4]);
		let mut index = Self { buckets };
		for position in (0..=old.len() - ANCHOR).step_by(STRIDE) {
			let slot = index.bucket(&old[position..]);
			let bucket = &mut index.buckets[slot];
			// Retain the first occurrence and the three latest occurrences.
			if bucket[0] == 0 {
				bucket[0] = position + 1;
			} else {
				bucket[3] = bucket[2];
				bucket[2] = bucket[1];
				bucket[1] = position + 1;
			}
		}
		Ok(index)
	}

	const fn bucket(&self, bytes: &[u8]) -> usize {
		let mut word = u64::from_le_bytes(*bytes.first_chunk::<ANCHOR>().expect("anchor length"));
		word ^= word >> 33;
		word = word.wrapping_mul(0xff51_afd7_ed55_8ccd);
		word ^= word >> 33;
		(word as usize) & (self.buckets.len() - 1)
	}
}

/// Linear aligned extension with a bounded mismatch debt. Sparse changes stay
/// inside a cover and become residual additions; insertions/deletions terminate
/// the alignment and let the anchor search resynchronize. Returning the last
/// equal byte excludes a useless mismatching suffix.
fn extension(old: &[u8], new: &[u8], limit: usize) -> usize {
	let end = old.len().min(new.len()).min(limit);
	let mut position = ANCHOR;
	let mut matched_end = ANCHOR;
	let mut credit = 32_i32;
	while position < end {
		if end - position >= ANCHOR
			&& old[position..position + ANCHOR] == new[position..position + ANCHOR]
		{
			position += ANCHOR;
			credit = (credit + ANCHOR as i32).min(32);
			matched_end = position;
		} else {
			if old[position] == new[position] {
				credit = (credit + 1).min(32);
				matched_end = position + 1;
			} else {
				credit -= 4;
				if credit < 0 {
					break;
				}
			}
			position += 1;
		}
	}
	matched_end
}

struct Encoder<'a> {
	new:              &'a [u8],
	payload:          Vec<u8>,
	covers:           Vec<u8>,
	residuals:        Vec<u8>,
	residual_scratch: Vec<u8>,
	gaps:             Vec<(usize, usize)>,
	old_end:          usize,
	new_end:          usize,
	cover_count:      u64,
	step_count:       usize,
	step_memory:      usize,
}

impl<'a> Encoder<'a> {
	const fn new(new: &'a [u8]) -> Self {
		Self {
			new,
			payload: Vec::new(),
			covers: Vec::new(),
			residuals: Vec::new(),
			residual_scratch: Vec::new(),
			gaps: Vec::new(),
			old_end: 0,
			new_end: 0,
			cover_count: 0,
			step_count: 0,
			step_memory: 0,
		}
	}

	fn cover(
		&mut self,
		old: &[u8],
		old_pos: usize,
		new_pos: usize,
		length: usize,
	) -> Result<(), Error> {
		self.residual_scratch.clear();
		if length != 0 {
			residuals(
				&old[old_pos..old_pos + length],
				&self.new[new_pos..new_pos + length],
				&mut self.residual_scratch,
			)?;
		}
		// Thirty bytes suffice for three u64 integers, including the sign tag.
		if self.covers.len() + 30 + self.residuals.len() + self.residual_scratch.len() > STEP_MEMORY
			|| self.step_count == STEP_COVERS
		{
			self.flush()?;
		}
		let sign = if old_pos < self.old_end {
			Tag::Negative
		} else {
			Tag::Positive
		};
		integer(&mut self.covers, old_pos.abs_diff(self.old_end) as u64, sign)?;
		integer(&mut self.covers, (new_pos - self.new_end) as u64, Tag::None)?;
		integer(&mut self.covers, length as u64, Tag::None)?;
		append(&mut self.residuals, &self.residual_scratch)?;
		if new_pos != self.new_end {
			self.gaps.try_reserve(1).map_err(|_| Error::NoMemory)?;
			self.gaps.push((self.new_end, new_pos));
		}
		self.new_end = new_pos + length;
		if length != 0 {
			self.old_end = old_pos + length;
		}
		self.cover_count += 1;
		self.step_count += 1;
		Ok(())
	}

	fn flush(&mut self) -> Result<(), Error> {
		if self.covers.is_empty() {
			return Ok(());
		}
		// A zero-length literal run bridges covers, but is unnecessary after
		// the last cover of a step. Nonzero residual data never ends in zero.
		self.residuals.pop_if(|r| *r == 0);
		self.step_memory = self
			.step_memory
			.max(self.covers.len() + self.residuals.len());
		integer(&mut self.payload, self.covers.len() as u64, Tag::None)?;
		integer(&mut self.payload, self.residuals.len() as u64, Tag::None)?;
		append(&mut self.payload, &self.covers)?;
		append(&mut self.payload, &self.residuals)?;
		for &(start, end) in &self.gaps {
			append(&mut self.payload, &self.new[start..end])?;
		}
		self.covers.clear();
		self.residuals.clear();
		self.gaps.clear();
		self.step_count = 0;
		Ok(())
	}
}

fn residuals(old: &[u8], new: &[u8], output: &mut Vec<u8>) -> Result<(), Error> {
	// Each pair finishes in literal state, even for an empty literal run, so
	// the next cover can start with a zero run without resetting step state.
	let mut position = 0;
	while position < old.len() {
		let start = position;
		while position < old.len() && old[position] == new[position] {
			position += 1;
		}
		integer(output, (position - start) as u64, Tag::None)?;
		let start = position;
		while position < old.len() && old[position] != new[position] {
			position += 1;
		}
		integer(output, (position - start) as u64, Tag::None)?;
		output
			.try_reserve(position - start)
			.map_err(|_| Error::NoMemory)?;
		output.extend((start..position).map(|i| new[i].wrapping_sub(old[i])));
	}
	Ok(())
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
	output
		.try_reserve(bytes.len())
		.map_err(|_| Error::NoMemory)?;
	output.extend_from_slice(bytes);
	Ok(())
}

enum Tag {
	None,
	Positive,
	Negative,
}

/// The first byte has six data bits for signed old deltas, seven otherwise.
fn integer(output: &mut Vec<u8>, mut value: u64, tag: Tag) -> Result<(), Error> {
	let mut bytes = [0; 10];
	let mut start = bytes.len() - 1;
	let first_limit = if matches!(tag, Tag::None) { 0x7f } else { 0x3f };
	while value > first_limit {
		bytes[start] = (value & 0x7f) as u8;
		if start != bytes.len() - 1 {
			bytes[start] |= 0x80;
		}
		start -= 1;
		value >>= 7;
	}
	bytes[start] = value as u8;
	if start != bytes.len() - 1 {
		bytes[start] |= if matches!(tag, Tag::None) { 0x80 } else { 0x40 };
	}
	if matches!(tag, Tag::Negative) {
		bytes[start] |= 0x80;
	}
	append(output, &bytes[start..])
}
