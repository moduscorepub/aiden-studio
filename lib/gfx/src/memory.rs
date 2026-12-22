//! The GPU memory a [`crate::Renderer`] holds, by what holds it
//! ([`crate::Renderer::memory`]): a window's control protocol reports it
//! (`stats`), so its video memory can be traced to the canvases, atlases and
//! images that hold it.

use crate::FragmentId;

/// Bytes of the GPU resources a group of canvases holds, by role.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasMemory {
	/// Canvases counted.
	pub count:      u32,
	/// Persistent frame targets (and those replaced this frame).
	pub frames:     u64,
	/// Pool targets, in use or idle.
	pub pool:       u64,
	/// Layer cache rasters.
	pub cache:      u64,
	/// Backdrop-filter result atlases.
	pub backdrops:  u64,
	/// Multisampled shadows of pass targets.
	pub msaa:       u64,
	/// Streams of the per-plan arrays (instances, data, uniforms), as sized:
	/// the device may keep several copies of one for the frames in flight.
	pub frame_data: u64,
}

impl CanvasMemory {
	/// Every byte counted.
	#[must_use]
	pub const fn total(&self) -> u64 {
		self.frames + self.pool + self.cache + self.backdrops + self.msaa + self.frame_data
	}

	/// Adds `other`'s canvases and bytes to these.
	pub const fn add(&mut self, other: &Self) {
		self.count += other.count;
		self.frames += other.frames;
		self.pool += other.pool;
		self.cache += other.cache;
		self.backdrops += other.backdrops;
		self.msaa += other.msaa;
		self.frame_data += other.frame_data;
	}
}

/// A fragment canvas and what it holds ([`Memory::largest`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FragmentMemory {
	/// The fragment it draws.
	pub id:        FragmentId,
	/// Size of its frame target, device px.
	pub px:        [u32; 2],
	/// Texels per local px of its frame target.
	pub scale:     f32,
	/// The last window frame drew it.
	pub on_screen: bool,
	/// What it holds.
	pub bytes:     CanvasMemory,
}

/// The GPU memory a renderer holds.
///
/// Its canvases by kind, the free targets they share, the glyph atlas and
/// images. Texture sizes are texel bytes, so the driver's own padding is not
/// in it, nor are the window's drawables and render nodes' buffers and
/// textures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
	/// The window's canvas.
	pub root:        CanvasMemory,
	/// Side renders' canvases.
	pub scratch:     CanvasMemory,
	/// Fragment canvases the last window frame drew.
	pub shown:       CanvasMemory,
	/// Fragment canvases kept warm for when they show again.
	pub hidden:      CanvasMemory,
	/// Free targets any canvas takes on a miss of its own pool.
	pub recycler:    u64,
	/// Glyph atlas textures.
	pub glyphs:      u64,
	/// Uploaded images (pictures, deferred rasters, captured frames).
	pub images:      u64,
	/// Freed image textures kept for reuse.
	pub free_images: u64,
	/// The fragment canvases holding the most, most first.
	pub largest:     Vec<FragmentMemory>,
}

impl Memory {
	/// Every byte counted.
	#[must_use]
	pub fn total(&self) -> u64 {
		[self.root, self.scratch, self.shown, self.hidden]
			.iter()
			.map(CanvasMemory::total)
			.sum::<u64>()
			+ self.recycler
			+ self.glyphs
			+ self.images
			+ self.free_images
	}
}
