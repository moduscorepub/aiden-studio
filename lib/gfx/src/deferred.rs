use std::{
	fmt,
	sync::atomic::{AtomicU64, Ordering},
};

use aiden_color::PremulRgba8;

use crate::{Rect, Sampling, Turbulence, Vec2};

/// An immutable pixel source the renderer draws on the GPU only where it is
/// visible: original image texels or a noise shader (`Scene::deferred`).
pub trait DeferredRaster: fmt::Debug + Send + Sync {
	/// Returns a process-unique source ID for renderer-local cache entries.
	fn id(&self) -> u64;
	/// Returns the source's full extent in user units.
	fn bounds(&self) -> Rect;
	/// Supplies original texels that fill [`Self::bounds`] when the source is
	/// an image. The pixels are immutable for this source ID.
	fn image(&self) -> Option<DeferredImage<'_>> {
		None
	}
	/// Supplies the noise shader when the source is turbulence.
	fn turbulence(&self) -> Option<&Turbulence> {
		None
	}
}

/// A deferred image's isolated original pixels, before any resizing.
pub struct DeferredImage<'a> {
	/// Original dimensions in texels.
	pub size:     [u32; 2],
	/// Rows of premultiplied RGBA pixels.
	pub pixels:   &'a [PremulRgba8],
	/// How the original pixels should be sampled.
	pub sampling: Sampling,
}

/// Allocates a process-unique ID for a retained deferred source.
pub fn deferred_id() -> u64 {
	static NEXT: AtomicU64 = AtomicU64::new(1);
	NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A device pixel grid and its placement in user units.
#[derive(Clone, Copy, Debug)]
pub struct DeferredGrid {
	/// Device pixels from the source origin to the top-left texel corner.
	pub origin:    Vec2,
	/// Width and height in texels.
	pub size:      [u32; 2],
	/// The same area in source-local user units.
	pub placement: Rect,
}

/// Rounds the intersection of `bounds` and `clip` out to complete texels at
/// `scale`.
pub fn deferred_grid(bounds: Rect, scale: f32, clip: Rect) -> Option<DeferredGrid> {
	if !scale.is_finite() || scale <= 0.0 {
		return None;
	}
	let visible = bounds.intersect(&clip);
	if visible.is_empty() {
		return None;
	}
	let x = (visible.x * scale).floor();
	let y = (visible.y * scale).floor();
	let w = (visible.right() * scale).ceil() - x;
	let h = (visible.bottom() * scale).ceil() - y;
	if !w.is_finite()
		|| !h.is_finite()
		|| w < 1.0
		|| h < 1.0
		|| w >= u32::MAX as f32
		|| h >= u32::MAX as f32
	{
		return None;
	}
	Some(DeferredGrid {
		origin:    Vec2::new(x, y),
		size:      [w as u32, h as u32],
		placement: Rect::new(x / scale, y / scale, w / scale, h / scale),
	})
}
