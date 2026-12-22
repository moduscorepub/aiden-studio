//! Writes ordered with submissions ([`Uploads`]): bytes and texels are
//! copied into a staging belt and blitted into place by one encoder per
//! batch. The next submission can continue encoding into that command buffer
//! after the blit ends.
//!
//! Shared memory is written in place by the CPU instead while no lane of
//! the device has GPU work or writes under way (`Quiet::write`), as UI
//! writes between frames are: a blit
//! is work for the GPU's compute channel, and the first one makes Metal's
//! driver hold memory for that channel until the GPU has idled for about a
//! second (165 MB on an M4 Max, on top of the 230 MB rendering holds), the
//! bulk of an app's footprint at launch.

use std::{ptr, sync::Arc};

use objc2::runtime::ProtocolObject;
use objc2_metal::{
	MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandEncoder, MTLDevice, MTLOrigin,
	MTLResourceOptions, MTLSize,
};

use super::{
	Obj,
	device::{Busy, Shared},
	resources::{Buffer, Texture},
};
use crate::gpu::types::{Error, TextureWrite};

/// Bytes of a staging chunk: a frame's glyph uploads fit one.
const CHUNK: u64 = 4 << 20;

/// Free chunks of [`CHUNK`] bytes kept for later batches; larger ones (made
/// for a large image) are let go once free.
const KEEP: usize = 2;

/// Staging memory in chunks, each handed out front to back while any batch
/// still reads it and from its start again once none does.
#[derive(Debug)]
pub(super) struct Belt<T> {
	/// Each chunk and its size. A chunk nothing else holds is free.
	chunks:  Vec<(Arc<T>, u64)>,
	/// The chunk being filled.
	current: Option<usize>,
	/// Bytes of it handed out.
	used:    u64,
}

impl<T> Default for Belt<T> {
	fn default() -> Self {
		Self { chunks: Vec::new(), current: None, used: 0 }
	}
}

impl<T> Belt<T> {
	/// Room for `len` bytes at a multiple of `align`: the chunk and the
	/// offset in it. The current chunk if it has the room, else a free one
	/// large enough, else a new one from `make` (given its size).
	pub(super) fn place(
		&mut self,
		len: u64,
		align: u64,
		make: impl FnOnce(u64) -> Result<T, Error>,
	) -> Result<(&Arc<T>, u64), Error> {
		if let Some(at) = self.current {
			let start = self.used.next_multiple_of(align);
			if start + len <= self.chunks[at].1 {
				self.used = start + len;
				return Ok((&self.chunks[at].0, start));
			}
		}
		let free = self
			.chunks
			.iter_mut()
			.position(|(chunk, size)| *size >= len && Arc::get_mut(chunk).is_some());
		let at = if let Some(at) = free {
			at
		} else {
			let size = CHUNK.max(len.next_power_of_two());
			self.chunks.push((Arc::new(make(size)?), size));
			self.chunks.len() - 1
		};
		self.current = Some(at);
		self.used = len;
		Ok((&self.chunks[at].0, 0))
	}

	/// Lets go of free chunks beyond [`KEEP`] and of free ones larger than
	/// [`CHUNK`], but never of the current one.
	pub(super) fn trim(&mut self) {
		let current = self.current;
		let (mut seen, mut kept, mut free_kept) = (0, 0, 0);
		let mut moved = None;
		self.chunks.retain_mut(|(chunk, size)| {
			let at = seen;
			seen += 1;
			let keep = Some(at) == current
				|| Arc::get_mut(chunk).is_none()
				|| (*size <= CHUNK && {
					free_kept += 1;
					free_kept <= KEEP
				});
			if keep {
				if Some(at) == current {
					moved = Some(kept);
				}
				kept += 1;
			}
			keep
		});
		self.current = moved;
	}
}

/// A staging chunk: shared memory the CPU fills and blits read.
type Chunk = Obj<ProtocolObject<dyn MTLBuffer>>;

/// A batch to commit and the chunks its copies read.
type Taken = (Obj<ProtocolObject<dyn MTLCommandBuffer>>, Vec<Arc<Chunk>>);

/// The writes since the last submission and the memory they came from.
#[derive(Default)]
pub(super) struct Uploads {
	belt:  Belt<Obj<ProtocolObject<dyn MTLBuffer>>>,
	batch: Option<Batch>,
}

/// One command buffer of writes, waiting to be committed.
struct Batch {
	buffer: Obj<ProtocolObject<dyn MTLCommandBuffer>>,
	blit:   Obj<ProtocolObject<dyn MTLBlitCommandEncoder>>,
	/// The chunks its copies read.
	staged: Vec<Arc<Obj<ProtocolObject<dyn MTLBuffer>>>>,
	/// Counts it until taken: no write in place may overtake its copies.
	_busy:  Busy,
}

impl Drop for Uploads {
	fn drop(&mut self) {
		// Metal requires an encoder ended before its command buffer goes.
		if let Some(batch) = &self.batch {
			batch.blit.endEncoding();
		}
	}
}

impl Batch {
	/// The batch in `batch`, begun when there is none.
	fn open<'a>(batch: &'a mut Option<Self>, shared: &Shared) -> Result<&'a mut Self, Error> {
		if let Some(batch) = batch {
			return Ok(batch);
		}
		let buffer = shared.command_buffer()?;
		let Some(blit) = buffer.blitCommandEncoder().map(Obj) else {
			shared.release_command_buffer();
			return Err(Error::Gpu(
				aiden_i18n::tr!("error.metal_made_no_blit_encoder").into_owned(),
			));
		};
		if let Some(label) = super::label("aiden writes") {
			buffer.setLabel(Some(&label));
		}
		Ok(batch.insert(Self { buffer, blit, staged: Vec::new(), _busy: shared.quiet.busy() }))
	}
}

impl Uploads {
	/// The batch's blit encoder and the chunk and offset of `len` staged
	/// bytes (at a multiple of `align`) that `fill` wrote.
	fn stage(
		&mut self,
		shared: &Shared,
		len: u64,
		align: u64,
		fill: impl FnOnce(&mut [u8]),
	) -> Result<(&Batch, Chunk, u64), Error> {
		let (chunk, offset) = self.belt.place(len, align, |size| {
			// Written once by the CPU and read once by a blit, which no GPU
			// write races: neither cached nor tracked.
			let options = MTLResourceOptions::StorageModeShared
				| MTLResourceOptions::CPUCacheModeWriteCombined
				| MTLResourceOptions::HazardTrackingModeUntracked;
			shared
				.raw
				.newBufferWithLength_options(size as usize, options)
				.map(Obj)
				.ok_or_else(|| {
					Error::OutOfMemory(aiden_i18n::tr!(
						"error.staging_chunk_of_bytes",
						size = size.to_string()
					))
				})
		})?;
		// SAFETY: `offset..offset + len` of the chunk is handed out to this
		// write alone: no batch reads it yet and no other write gets it.
		let staged = unsafe {
			std::slice::from_raw_parts_mut(
				chunk.contents().as_ptr().cast::<u8>().add(offset as usize),
				len as usize,
			)
		};
		fill(staged);
		let chunk = Arc::clone(chunk);
		let batch = Batch::open(&mut self.batch, shared)?;
		if !batch.staged.iter().any(|known| Arc::ptr_eq(known, &chunk)) {
			batch.staged.push(Arc::clone(&chunk));
		}
		let raw = Obj::clone(&chunk);
		Ok((&*batch, raw, offset))
	}

	/// Writes `bytes` into `buffer` from `offset` with the next submission.
	pub(super) fn write_buffer(
		&mut self,
		shared: &Shared,
		owned: &Buffer,
		offset: u64,
		bytes: &[u8],
	) -> Result<(), Error> {
		let buffer = owned.raw();
		let len = bytes.len() as u64;
		if offset
			.checked_add(len)
			.is_none_or(|end| end > buffer.length() as u64)
		{
			return Err(Error::Gpu(aiden_i18n::tr!(
				"error.a_write_of_bytes_at_past_a_buffer",
				len = len.to_string(),
				offset = offset.to_string()
			)));
		}
		if owned.in_place(&shared.quiet) {
			let write = || {
				// SAFETY: `offset..offset + len` lies inside the buffer
				// (checked above), whose shared contents no GPU work of its
				// device uses meanwhile, and no other write in place runs on
				// any of its lanes.
				unsafe {
					ptr::copy_nonoverlapping(
						bytes.as_ptr(),
						buffer.contents().as_ptr().cast::<u8>().add(offset as usize),
						bytes.len(),
					);
				}
			};
			if shared.quiet.write(write).is_some() {
				return Ok(());
			}
		}
		let (batch, chunk, at) =
			self.stage(shared, len, 4, |staged| staged.copy_from_slice(bytes))?;
		// SAFETY: `at..at + len` of the chunk holds the bytes, and
		// `offset..offset + len` lies inside the buffer (checked above).
		unsafe {
			batch
				.blit
				.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
					&chunk,
					at as usize,
					buffer,
					offset as usize,
					len as usize,
				);
		}
		Ok(())
	}

	/// Writes `texels` (rows `to.stride` bytes apart) into `to` of
	/// `texture` with the next submission.
	pub(super) fn write_texture(
		&mut self,
		shared: &Shared,
		texture: &Texture,
		to: &TextureWrite,
		texels: &[u8],
	) -> Result<(), Error> {
		let [width, height] = to.size;
		let texel = u64::from(texture.format().texel_bytes());
		let row = u64::from(width) * texel;
		// Rows at 4-byte strides of whole texels, which a caller's stride
		// (and a single-channel row) need not be.
		let pitch = row.next_multiple_of(4);
		let len = pitch * u64::from(height);
		let stride = u64::from(to.stride);
		// Every row it reads lies in `texels`, every texel it writes in the
		// texture.
		let read = u64::from(height).saturating_sub(1) * stride + row;
		if height == 0 || width == 0 || stride < row || (texels.len() as u64) < read {
			return Err(Error::Gpu(aiden_i18n::tr!(
				"error.a_texture_write_of_x_at_a_byte",
				width = width.to_string(),
				height = height.to_string(),
				stride = stride.to_string(),
				detail_4 = texels.len().to_string()
			)));
		}
		if !texture.holds(to.at, to.size, to.layer..to.layer.saturating_add(1), to.mip) {
			return Err(Error::Gpu(aiden_i18n::tr!(
				"error.a_texture_write_at_past_the_texture",
				detail = format!("{:?}", to.at)
			)));
		}
		if texture.replaces(to, &shared.quiet)
			&& shared.quiet.write(|| texture.replace(to, texels)).is_some()
		{
			return Ok(());
		}
		let (batch, chunk, at) = self.stage(shared, len, texel.max(4), |staged| {
			if stride == pitch && texels.len() as u64 >= len {
				staged.copy_from_slice(&texels[..len as usize]);
				return;
			}
			for (line, dst) in staged.chunks_exact_mut(pitch as usize).enumerate() {
				let start = line * stride as usize;
				dst[..row as usize].copy_from_slice(&texels[start..start + row as usize]);
			}
		})?;
		// SAFETY: the chunk holds `height` rows `pitch` bytes apart at `at`,
		// and the front keeps the region inside the texture's mip and layer.
		unsafe {
			batch
				.blit
				.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
					&chunk,
					at as usize,
					pitch as usize,
					len as usize,
					MTLSize { width: width as usize, height: height as usize, depth: 1 },
					texture.raw(),
					to.layer as usize,
					to.mip as usize,
					MTLOrigin { x: to.at[0] as usize, y: to.at[1] as usize, z: 0 },
				);
		}
		Ok(())
	}

	/// The batch to commit, its encoder ended, with the chunks it reads;
	/// `None` when nothing was written since the last.
	pub(super) fn take(&mut self) -> Option<Taken> {
		let batch = self.batch.take()?;
		batch.blit.endEncoding();
		self.belt.trim();
		Some((batch.buffer, batch.staged))
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::{Belt, CHUNK, KEEP};

	#[test]
	fn writes_fill_a_chunk_front_to_back_at_their_alignment() {
		let mut belt = Belt::default();
		assert_eq!(belt.place(3, 4, Ok).unwrap().1, 0);
		assert_eq!(belt.place(8, 4, Ok).unwrap().1, 4);
		assert_eq!(belt.place(1, 16, Ok).unwrap().1, 16);
		assert_eq!(belt.chunks.len(), 1);
	}

	#[test]
	fn a_chunk_a_batch_reads_is_never_written_from_its_start_again() {
		let mut belt = Belt::default();
		let (first, _) = belt.place(CHUNK - 8, 4, Ok).unwrap();
		// The batch holds it until its command buffer completed.
		let held = Arc::clone(first);
		let (second, at) = belt.place(16, 4, Ok).unwrap();
		assert!(!Arc::ptr_eq(&held, second) && at == 0);
		let second = Arc::clone(second);
		// The second fills up too: the first is still read, so a third comes.
		let (third, _) = belt.place(CHUNK, 4, Ok).unwrap();
		assert!(!Arc::ptr_eq(&held, third) && !Arc::ptr_eq(&second, third));
		assert_eq!(belt.chunks.len(), 3);
		// Once the first completed, the next chunk needed is the first again.
		drop(held);
		drop(second);
		let (again, at) = belt.place(CHUNK, 4, Ok).unwrap();
		assert_eq!((**again, at), (CHUNK, 0));
		assert_eq!(belt.chunks.len(), 3);
	}

	#[test]
	fn a_large_write_gets_a_chunk_of_its_own_let_go_once_free() {
		let mut belt = Belt::default();
		let (big, at) = belt.place(3 * CHUNK, 4, Ok).unwrap();
		assert_eq!((**big, at), (4 * CHUNK, 0));
		let held = Arc::clone(big);
		// Past its end: the next write starts a chunk of its size.
		let (next, at) = belt.place(2 * CHUNK, 4, Ok).unwrap();
		assert_eq!((**next, at), (2 * CHUNK, 0));
		belt.trim();
		assert_eq!(belt.chunks.len(), 2, "the large chunk is still read");
		drop(held);
		belt.trim();
		assert_eq!(belt.chunks.len(), 1, "the free large chunk went, the current one stays");
		assert_eq!((belt.current, belt.chunks[0].1), (Some(0), 2 * CHUNK));
	}

	#[test]
	fn trimming_keeps_the_current_chunk_and_a_few_free_ones() {
		let mut belt = Belt::default();
		let held: Vec<_> = (0..5)
			.map(|_| Arc::clone(belt.place(CHUNK, 4, Ok).unwrap().0))
			.collect();
		assert_eq!(belt.chunks.len(), 5);
		drop(held);
		belt.trim();
		// The current (last) chunk and KEEP free ones.
		assert_eq!(belt.chunks.len(), KEEP + 1);
		let current = belt.current.unwrap();
		assert_eq!(belt.used, CHUNK);
		assert!(current < belt.chunks.len());
		// Filling on starts a free chunk, not the full current one.
		let (_, at) = belt.place(8, 4, Ok).unwrap();
		assert_eq!((at, belt.chunks.len()), (0, KEEP + 1));
		assert_ne!(belt.current, Some(current));
	}
}
