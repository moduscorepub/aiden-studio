//! Per-frame data ([`Stream`]): buffers the CPU fills and the GPU reads in
//! place, from a ring that grows when every buffer is current or held by
//! recorded work.

use std::{fmt, sync::Arc};

use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLBuffer, MTLDevice, MTLResource, MTLResourceOptions};
use parking_lot::Mutex;

use super::{Obj, device::Shared, done::Done};
use crate::gpu::{backend, types::Error};

/// One buffer of a stream's ring.
pub(super) type Slab = Obj<ProtocolObject<dyn MTLBuffer>>;

/// The buffer a stream holds now, which bindings of it read as they are
/// bound.
pub(super) struct Current(Mutex<Arc<Slab>>);

impl Current {
	/// Keeps the current buffer in the recorder and returns its index.
	pub(super) fn hold(&self, done: &mut Done) -> usize {
		done.hold(&self.0.lock())
	}
}

impl fmt::Debug for Current {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("Current").field(&*self.0.lock()).finish()
	}
}

/// Items that are reused once nothing but the ring holds them.
#[derive(Debug)]
pub(super) struct Ring<T> {
	items: Vec<Arc<T>>,
}

impl<T> Ring<T> {
	/// The first item nothing else holds; else a new one from `make`, kept.
	pub(super) fn free(&mut self, make: impl FnOnce() -> Result<T, Error>) -> Result<Arc<T>, Error> {
		if let Some(at) = self
			.items
			.iter_mut()
			.position(|item| Arc::get_mut(item).is_some())
		{
			return Ok(Arc::clone(&self.items[at]));
		}
		let item = Arc::new(make()?);
		self.items.push(Arc::clone(&item));
		Ok(item)
	}
}

/// A buffer rewritten whole each frame. Passes read the buffer it held as
/// they bound it; a recorder that bound it keeps that buffer out of the
/// ring until its command buffer completed (or it was dropped).
pub struct Stream {
	shared:  Arc<Shared>,
	current: Arc<Current>,
	ring:    Ring<Slab>,
	size:    u64,
	label:   Box<str>,
}

impl fmt::Debug for Stream {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Stream")
			.field("label", &self.label)
			.field("size", &self.size)
			.field("buffers", &self.ring.items.len())
			.finish_non_exhaustive()
	}
}

#[cfg(test)]
thread_local! {
	static FAIL_NEXT_SLAB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes the next stream allocation on this test thread return out of memory.
#[cfg(test)]
pub fn fail_next_stream_allocation() {
	FAIL_NEXT_SLAB.set(true);
}

/// A buffer of `size` bytes the CPU writes and the GPU reads in place:
/// shared memory, or (on a discrete GPU) managed memory that Metal copies
/// into video memory as the CPU says it wrote it. Write-combined, as the
/// CPU never reads it, and untracked, as only the CPU writes it.
fn slab(shared: &Shared, label: &str, size: u64) -> Result<Slab, Error> {
	let storage = if shared.unified {
		MTLResourceOptions::StorageModeShared
	} else {
		MTLResourceOptions::StorageModeManaged
	};
	let options = storage
		| MTLResourceOptions::CPUCacheModeWriteCombined
		| MTLResourceOptions::HazardTrackingModeUntracked;
	let out_of_memory = || {
		Error::OutOfMemory(aiden_i18n::tr!(
			"error.stream_bytes",
			label = label.to_string(),
			size = size.to_string()
		))
	};
	#[cfg(test)]
	if FAIL_NEXT_SLAB.replace(false) {
		return Err(out_of_memory());
	}
	let raw = shared
		.raw
		.newBufferWithLength_options(size.max(1) as usize, options)
		.ok_or_else(out_of_memory)?;
	if let Some(label) = super::label(label) {
		raw.setLabel(Some(&label));
	}
	Ok(Obj(raw))
}

impl Stream {
	/// A stream of `size` bytes.
	pub(super) fn new(shared: &Arc<Shared>, label: &str, size: u64) -> Result<Self, Error> {
		let mut ring = Ring { items: Vec::new() };
		let first = ring.free(|| slab(shared, label, size))?;
		Ok(Self {
			shared: Arc::clone(shared),
			current: Arc::new(Current(Mutex::new(first))),
			ring,
			size,
			label: label.into(),
		})
	}

	/// Its size in bytes.
	pub(super) const fn size(&self) -> u64 {
		self.size
	}

	/// What bindings of it read.
	pub(super) const fn current(&self) -> &Arc<Current> {
		&self.current
	}
}

impl backend::Stream for Stream {
	fn write(&mut self, len: u64, fill: impl FnOnce(&mut [u8])) -> Result<(), Error> {
		let (shared, label, size) = (&self.shared, &*self.label, self.size);
		// The current buffer is held by `current`, so this is another one.
		let slab = self.ring.free(|| slab(shared, label, size))?;
		let len = len.min(size) as usize;
		// SAFETY: the buffer holds `size` bytes of CPU-visible memory. The
		// ring hands out only buffers no recorder holds, and no recorder
		// can bind this one until it is published below.
		let bytes =
			unsafe { std::slice::from_raw_parts_mut(slab.contents().as_ptr().cast::<u8>(), len) };
		fill(bytes);
		#[cfg(target_os = "macos")]
		if !shared.unified && len > 0 {
			slab.didModifyRange(objc2_foundation::NSRange::new(0, len));
		}
		*self.current.0.lock() = slab;
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use objc2::rc::autoreleasepool;
	use objc2_metal::{MTLBuffer, MTLCreateSystemDefaultDevice};

	use super::{Done, Error, Ring, fail_next_stream_allocation};
	use crate::gpu::{
		BufferUses,
		backend::{Device as _, Stream as _},
		faults::Faults,
		metal::Device,
	};

	#[test]
	fn a_failed_write_keeps_the_published_buffer_and_unsubmitted_snapshots() {
		const SIZE: usize = 4;
		autoreleasepool(|_| {
			let raw = MTLCreateSystemDefaultDevice().expect("a Metal device");
			let device = Device::open(&raw, Arc::new(Faults::default())).unwrap();
			let mut stream = device
				.stream("test", SIZE as u64, BufferUses::UNIFORM)
				.unwrap();
			let mut unsubmitted = Done::default();

			stream.write(SIZE as u64, |bytes| bytes.fill(1)).unwrap();
			let first = stream.current().hold(&mut unsubmitted);
			stream.write(SIZE as u64, |bytes| bytes.fill(2)).unwrap();
			let current = stream.current().hold(&mut unsubmitted);

			// Neither slab can be reused: both snapshots are still held and
			// the second is also published. The next write must allocate.
			fail_next_stream_allocation();
			let mut filled = false;
			let result = stream.write(SIZE as u64, |bytes| {
				filled = true;
				bytes.fill(3);
			});
			assert_eq!(result, Err(Error::OutOfMemory("stream test: 4 bytes".to_owned())));
			assert!(!filled);
			assert_eq!(stream.current().hold(&mut unsubmitted), current);
			for (at, value) in [(first, 1), (current, 2)] {
				// SAFETY: these CPU-visible buffers each hold SIZE initialized
				// bytes. The test owns the stream and has submitted no work.
				let bytes = unsafe {
					std::slice::from_raw_parts(
						unsubmitted.held[at].contents().as_ptr().cast::<u8>(),
						SIZE,
					)
				};
				assert_eq!(bytes, &[value; SIZE]);
			}
		});
	}

	#[test]
	fn a_buffer_submitted_work_holds_is_never_handed_out() {
		let mut ring = Ring { items: Vec::new() };
		let mut made = 0;
		let mut make = || {
			made += 1;
			Ok(made)
		};
		// The stream holds its current buffer, two frames in flight the two
		// before it.
		let current = ring.free(&mut make).unwrap();
		let in_flight = ring.free(&mut make).unwrap();
		assert_eq!((*current, *in_flight), (1, 2));
		let third = ring.free(&mut make).unwrap();
		assert_eq!(*third, 3);
		// The first frame completed: its buffer comes back, nothing is made.
		drop(in_flight);
		assert_eq!(*ring.free(&mut make).unwrap(), 2);
		assert_eq!(made, 3);
		drop((current, third));
	}

	#[test]
	fn the_ring_reuses_its_first_free_buffer() {
		let mut ring = Ring { items: Vec::new() };
		let first = ring.free(|| Ok(1)).unwrap();
		drop(ring.free(|| Ok(2)).unwrap());
		assert_eq!(*ring.free(|| Ok(3)).unwrap(), 2);
		assert_eq!(Arc::strong_count(&first), 2);
	}
}
