//! Images and their frames: the pixel data a placement refers to.
//!
//! Kitty stores the pixels in GPU textures and keeps the full data only in a
//! disk cache; here every frame keeps its pixels in memory as RGBA8, shared
//! with the renderer through an [`Arc`] around the very `Vec` the upload
//! produced, so storing a finished upload never copies its pixels.

use std::{collections::BTreeMap, sync::Arc};

use super::placement::Placement;

/// How an image's animation is driven, kitty's `s` key of an `a=a` command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimationState {
	/// `s=1`: the animation does not run.
	#[default]
	Stopped,
	/// `s=2`: it runs, but at the last frame it waits for more to arrive
	/// instead of looping.
	Loading,
	/// `s=3`: it runs and loops back to the first frame.
	Running,
}

/// One frame of an image: the pixels plus the metadata the renderer needs.
///
/// Every frame holds the pixels of the whole image in RGBA8 — a frame the
/// client transmitted as a rectangle is composed onto its canvas when it
/// arrives — so the renderer only has to swap the buffer.
#[derive(Clone, Debug)]
pub struct Frame {
	/// The 1-based id of this frame within its image.
	pub(crate) id:        u32,
	/// RGBA8 pixels, `width * height * 4` bytes for the image's size. The
	/// allocation identifies the frame's pixels: an edit of a frame nobody
	/// else holds happens in place, a shared one is copied first.
	pub(crate) data:      Arc<Vec<u8>>,
	/// Whether the frame's pixels have no transparency, so the renderer can
	/// skip blending it.
	pub(crate) is_opaque: bool,
	/// How long the frame stays on screen, in milliseconds, when the animation
	/// runs. Zero means the frame is skipped (`z` was negative).
	pub(crate) gap:       u32,
	/// Whether the client hinted that this frame is transient (`N=1`), so its
	/// data may be dropped first when storage runs out.
	pub(crate) transient: bool,
}

/// A decoded image: the frames plus every placement of it on the screen.
#[derive(Debug)]
pub struct Image {
	/// The manager's own id for the image, never zero and never reused.
	pub(crate) internal_id:            u64,
	/// The id the client gave it (`i`), zero when the client gave none.
	pub(crate) client_id:              u32,
	/// The number the client gave it (`I`), zero when the client gave none.
	pub(crate) client_number:          u32,
	/// Width in pixels of the image (the root frame's width).
	pub(crate) width:                  u32,
	/// Height in pixels of the image (the root frame's height).
	pub(crate) height:                 u32,
	/// The frame the image was transmitted with.
	pub(crate) root_frame:             Frame,
	/// Frames added after the root frame, in the order they were transmitted.
	pub(crate) frames:                 Vec<Frame>,
	/// Whether the root frame's data has been decoded and stored.
	pub(crate) root_frame_data_loaded: bool,
	/// Every placement of this image, keyed by the manager's placement id.
	pub(crate) placements:             BTreeMap<u64, Placement>,
	/// Counter for the manager's placement ids.
	pub(crate) ref_id_counter:         u64,
	/// Counter for frame ids.
	pub(crate) frame_id_counter:       u32,
	/// The logical time of the last command or placeholder scan that used this
	/// image; used to evict the least recently used image first.
	pub(crate) atime:                  u64,
	/// How many bytes of the storage quota this image accounts for.
	pub(crate) used_storage:           usize,
	/// Which frame is shown, as a zero based index into the root frame
	/// followed by the extra frames.
	pub(crate) current_frame_index:    u32,
	/// How the animation is driven (`s`).
	pub(crate) animation_state:        AnimationState,
	/// How many times the animation has looped since it started (`v`).
	pub(crate) current_loop:           u32,
	/// How many loops the client asked for; zero means "loop forever".
	pub(crate) max_loops:              u32,
	/// Whether the renderer drew the image the last time it built its layers.
	/// An animation only runs while the image is on screen.
	pub(crate) is_drawn:               bool,
	/// When the current frame started being shown (ms on the renderer's
	/// clock). `None` means the clock starts at the next
	/// [`super::Graphics::animate`] call, which happens after a frame or state
	/// change.
	pub(crate) current_frame_shown_at: Option<f64>,
	/// The sum of every frame's gap, in milliseconds; zero disables the
	/// animation.
	pub(crate) animation_duration:     u32,
}

impl Image {
	/// A new image with no data and no placements.
	pub fn new(internal_id: u64) -> Self {
		Self {
			internal_id,
			client_id: 0,
			client_number: 0,
			width: 0,
			height: 0,
			root_frame: Frame {
				id:        0,
				data:      Arc::default(),
				is_opaque: false,
				gap:       0,
				transient: false,
			},
			frames: Vec::new(),
			root_frame_data_loaded: false,
			placements: BTreeMap::new(),
			ref_id_counter: 0,
			frame_id_counter: 0,
			atime: 0,
			used_storage: 0,
			current_frame_index: 0,
			animation_state: AnimationState::Stopped,
			current_loop: 0,
			max_loops: 0,
			is_drawn: false,
			current_frame_shown_at: None,
			animation_duration: 0,
		}
	}

	/// Drop everything a re-transmission of the image with the same id must
	/// forget: the frames, the placements and the usage hint. Returns the
	/// storage that is freed.
	pub fn reset_for_new_data(&mut self) -> usize {
		let freed = self.used_storage;
		self.used_storage = 0;
		self.frames.clear();
		self.placements.clear();
		self.root_frame = Frame {
			id:        0,
			data:      Arc::default(),
			is_opaque: false,
			gap:       0,
			transient: false,
		};
		self.root_frame_data_loaded = false;
		self.current_frame_index = 0;
		self.animation_state = AnimationState::Stopped;
		self.current_loop = 0;
		self.max_loops = 0;
		self.is_drawn = false;
		self.current_frame_shown_at = None;
		self.animation_duration = 0;
		freed
	}

	/// The next placement id of this image, never zero.
	pub const fn next_ref_id(&mut self) -> u64 {
		self.ref_id_counter += 1;
		if self.ref_id_counter == 0 {
			self.ref_id_counter += 1;
		}
		self.ref_id_counter
	}

	/// The next frame id, never zero.
	pub const fn next_frame_id(&mut self) -> u32 {
		self.frame_id_counter = self.frame_id_counter.wrapping_add(1);
		if self.frame_id_counter == 0 {
			self.frame_id_counter = 1;
		}
		self.frame_id_counter
	}

	/// Whether the root frame asked to be evicted first.
	pub const fn transient(&self) -> bool {
		self.root_frame.transient
	}

	/// How many frames the image has besides the root frame.
	pub const fn frame_count(&self) -> u32 {
		self.frames.len() as u32
	}

	/// The frame at a zero based index: `0` is the root frame, `n + 1` the
	/// `n`-th extra frame.
	pub fn frame_at(&self, index: u32) -> Option<&Frame> {
		if index == 0 {
			Some(&self.root_frame)
		} else {
			self.frames.get(index as usize - 1)
		}
	}

	/// The same frame, mutably.
	pub fn frame_at_mut(&mut self, index: u32) -> Option<&mut Frame> {
		if index == 0 {
			Some(&mut self.root_frame)
		} else {
			self.frames.get_mut(index as usize - 1)
		}
	}

	/// The frame a 1-based frame number names,
	/// `None` for frame number zero and for numbers past the end.
	pub fn frame_for_number(&self, number: u32) -> Option<&Frame> {
		number.checked_sub(1).and_then(|index| self.frame_at(index))
	}

	/// The frame the renderer is showing.
	pub fn current_frame(&self) -> &Frame {
		self
			.frame_at(self.current_frame_index)
			.unwrap_or(&self.root_frame)
	}

	/// Set a frame's gap, keeping the animation's total duration in sync.
	pub fn set_frame_gap(&mut self, index: u32, gap: i32) {
		let Some(previous) = self.frame_at(index).map(|frame| frame.gap) else {
			return;
		};
		let new_gap = gap.max(0) as u32;
		let duration = self.animation_duration;
		let Some(frame) = self.frame_at_mut(index) else {
			return;
		};
		frame.gap = new_gap;
		let without_previous = duration.saturating_sub(previous);
		self.animation_duration = without_previous.saturating_add(new_gap);
	}

	/// Whether the animation should be advanced by the renderer's clock: it is
	/// running, has frames with a total gap, is on screen and has not used up
	/// its loops.
	pub fn is_animatable(&self) -> bool {
		self.animation_state != AnimationState::Stopped
			&& self.frame_count() != 0
			&& self.is_drawn
			&& self.animation_duration != 0
			&& (self.max_loops == 0 || self.current_loop < self.max_loops)
	}
}

/// Every image the manager holds, keyed by internal id.
pub type ImageStore = BTreeMap<u64, Image>;

/// The bytes an image of this size accounts against the storage quota: kitty
/// counts the pixels as transmitted, i.e. three bytes per pixel for opaque
/// images and four otherwise.
pub const fn storage_for(width: u32, height: u32, is_opaque: bool) -> usize {
	let bytes_per_pixel = if is_opaque { 3 } else { 4 };
	bytes_per_pixel * width as usize * height as usize
}

/// Frame pixels holding the finished buffer `pixels` itself, not a copy. Spare
/// capacity over an eighth of the length (a decoder's or a regrown buffer's
/// slack) is given back first, so a stored frame does not pin it; smaller
/// slack is kept rather than paying for a reallocation.
pub fn frame_pixels(mut pixels: Vec<u8>) -> Arc<Vec<u8>> {
	if pixels.capacity() - pixels.len() > pixels.len() / 8 {
		pixels.shrink_to_fit();
	}
	Arc::new(pixels)
}
