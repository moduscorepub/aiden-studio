use std::{
	alloc::Layout,
	any::Any,
	mem::{MaybeUninit, align_of, size_of},
	ptr, slice,
	sync::{
		Arc, OnceLock,
		atomic::{AtomicU64, Ordering},
	},
};

use aiden_math::Rect;

use crate::{Seg, hull_rect, include, points};

#[repr(C, align(8))]
pub struct Header {
	pub(super) id:     u64,
	pub(super) bounds: Rect,
	slot:              Slot,
}

/// The Arc's value is a fixed header followed directly by the segment slice.
#[repr(C)]
pub struct Retained {
	pub(super) header: Header,
	pub(super) segs:   [Seg],
}

type Slot = OnceLock<Box<dyn ErasedSlot>>;

trait ErasedSlot: Send + Sync {
	fn value(&self) -> &dyn Any;
	fn next(&self) -> &Slot;
}

struct SlotEntry<T> {
	value: T,
	next:  Slot,
}

impl<T: Any + Send + Sync> ErasedSlot for SlotEntry<T> {
	fn value(&self) -> &dyn Any {
		&self.value
	}

	fn next(&self) -> &Slot {
		&self.next
	}
}

// A backing slice of these has exactly the size and alignment of a Retained
// value with the requested segment count, including its trailing padding.
#[repr(align(8))]
struct Word {
	_bytes: [u8; 8],
}

const _: () = {
	assert!(align_of::<Seg>() <= align_of::<Header>());
	assert!(align_of::<Word>() == align_of::<Header>());
	assert!(size_of::<Word>() == align_of::<Word>());
};

impl Retained {
	pub(super) fn slot<T: Any + Send + Sync>(&self, init: impl FnOnce() -> T) -> &T {
		let mut init = Some(init);
		let mut slot = &self.header.slot;
		loop {
			let entry = slot.get_or_init(|| {
				let value = init.take().expect("initializer is used only once")();
				Box::new(SlotEntry { value, next: Slot::new() })
			});
			if let Some(value) = entry.value().downcast_ref() {
				return value;
			}
			slot = entry.next();
		}
	}

	pub(super) fn collect(count: usize, mut segs: impl Iterator<Item = Seg>) -> Option<Arc<Self>> {
		static NEXT: AtomicU64 = AtomicU64::new(1);

		if count == 0 {
			return None;
		}
		let (layout, offset) = Layout::new::<Header>()
			.extend(Layout::array::<Seg>(count).ok()?)
			.ok()?;
		let words = layout.pad_to_align().size() / size_of::<Word>();
		let mut storage = Arc::<[Word]>::new_uninit_slice(words);
		let data = Arc::get_mut(&mut storage)
			.expect("new Arc is unique")
			.as_mut_ptr()
			.cast::<u8>();
		// SAFETY: the C layout calculation reserves an aligned array of `count`
		// segments at `offset`; the unique backing Arc is still uninitialized.
		let destination =
			unsafe { slice::from_raw_parts_mut(data.add(offset).cast::<MaybeUninit<Seg>>(), count) };
		let mut hull = None;
		let mut drawn = false;
		for cell in destination {
			let seg = segs.next()?;
			drawn |= matches!(seg, Seg::Line(_) | Seg::Quad(..) | Seg::Cubic(..));
			for point in points(seg) {
				if !point.is_finite() {
					return None;
				}
				include(&mut hull, point);
			}
			cell.write(seg);
		}
		let bounds = hull_rect(hull.filter(|_| drawn)?);
		let header =
			Header { id: NEXT.fetch_add(1, Ordering::Relaxed), bounds, slot: OnceLock::new() };
		// SAFETY: the unique Arc reserves aligned space for the header at its
		// value pointer, disjoint from the segment array initialized above.
		unsafe { data.cast::<Header>().write(header) };
		let data = Arc::into_raw(storage).cast::<Seg>();
		let retained = ptr::slice_from_raw_parts(data, count) as *const Self;
		// SAFETY: this is the pointer from `Arc::into_raw` with slice metadata
		// adjusted for Retained. Both payloads have identical size and alignment,
		// and the header and every segment have been initialized. The new Arc
		// owns the original strong reference and drops the typed payload once.
		Some(unsafe { Arc::from_raw(retained) })
	}
}
