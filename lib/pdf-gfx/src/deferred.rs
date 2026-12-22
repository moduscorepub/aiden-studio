//! Deferred raster pixel sources for PDF images, tinted aiden masks, and
//! sampled Type 1 function shadings.

use std::sync::Arc;

use aiden_color::{PremulRgba8, Rgba};
use aiden_gfx::{DeferredImage, DeferredRaster, Sampling, deferred_id};
use aiden_math::Rect;
use aiden_pdf::{ColorSpace, PdfFunction, PdfImage};

/// Resolution (width and height in texels) used to pre-sample Type 1 function
/// shadings.
const FUNCTION_SHADING_RES: u32 = 128;

/// An immutable premultiplied RGBA8 image uploaded lazily by `aiden-gfx` when
/// visible.
#[derive(Clone, Debug)]
pub struct DeferredPdfImage {
	id:       u64,
	size:     [u32; 2],
	bounds:   Rect,
	pixels:   Arc<[PremulRgba8]>,
	sampling: Sampling,
}

impl DeferredPdfImage {
	/// Builds a deferred raster for a decoded premultiplied RGBA8 PDF image
	/// (`!is_mask`).
	///
	/// The raster occupies the unit square `[0, 0]..[1, 1]` in source-local
	/// space.
	pub fn from_rgba_image(img: &PdfImage) -> Option<Arc<Self>> {
		if img.width == 0 || img.height == 0 {
			return None;
		}
		let expected = (img.width as usize).checked_mul(img.height as usize)?;
		let byte_len = expected.checked_mul(4)?;
		if img.pixels.len() < byte_len {
			return None;
		}

		let pixels: Arc<[PremulRgba8]> = img.pixels[..byte_len]
			.as_chunks::<4>()
			.0
			.iter()
			.map(|&c| PremulRgba8(c))
			.collect();

		let sampling = image_sampling(img);

		Some(Arc::new(Self {
			id: deferred_id(),
			size: [img.width, img.height],
			bounds: Rect::new(0.0, 0.0, 1.0, 1.0),
			pixels,
			sampling,
		}))
	}

	/// Builds a deferred raster for a 1-channel aiden mask (`/ImageMask
	/// true`), tinted with straight-alpha `tint` into premultiplied RGBA8.
	pub fn from_stencil_mask(img: &PdfImage, tint: Rgba) -> Option<Arc<Self>> {
		if img.width == 0 || img.height == 0 {
			return None;
		}
		let expected = (img.width as usize).checked_mul(img.height as usize)?;
		if img.pixels.len() < expected {
			return None;
		}

		let tint = tint.clamp();
		let [r, g, b, base_a] = tint.0;
		let pixels: Arc<[PremulRgba8]> = img.pixels[..expected]
			.iter()
			.map(|&mask_a| {
				let a = base_a * (f32::from(mask_a) / 255.0);
				PremulRgba8([
					(r * a * 255.0).round() as u8,
					(g * a * 255.0).round() as u8,
					(b * a * 255.0).round() as u8,
					(a * 255.0).round() as u8,
				])
			})
			.collect();

		let sampling = image_sampling(img);

		Some(Arc::new(Self {
			id: deferred_id(),
			size: [img.width, img.height],
			bounds: Rect::new(0.0, 0.0, 1.0, 1.0),
			pixels,
			sampling,
		}))
	}

	/// Pre-samples a PDF Type 1 function shading over `domain = [x_min, x_max,
	/// y_min, y_max]` into a `128 × 128` premultiplied RGBA8 raster placed at
	/// its domain rectangle.
	pub fn from_function_shading(
		domain: [f32; 4],
		function: &PdfFunction,
		color_space: &ColorSpace,
		alpha: f32,
	) -> Option<Arc<Self>> {
		let x_min = domain[0].min(domain[1]);
		let x_max = domain[0].max(domain[1]);
		let y_min = domain[2].min(domain[3]);
		let y_max = domain[2].max(domain[3]);
		let w = x_max - x_min;
		let h = y_max - y_min;
		if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
			return None;
		}

		let res = FUNCTION_SHADING_RES;
		let res_f = res as f32;
		let mut pixels = Vec::with_capacity((res * res) as usize);
		let alpha = alpha.clamp(0.0, 1.0);

		for iy in 0..res {
			let v = (iy as f32 + 0.5) / res_f;
			let y = y_min + v * h;
			for ix in 0..res {
				let u = (ix as f32 + 0.5) / res_f;
				let x = x_min + u * w;
				let comps = function.eval(&[x, y]);
				let c = color_space.to_rgba(&comps).fade(alpha).clamp();
				let a = c.a();
				pixels.push(PremulRgba8([
					(c.r() * a * 255.0).round() as u8,
					(c.g() * a * 255.0).round() as u8,
					(c.b() * a * 255.0).round() as u8,
					(a * 255.0).round() as u8,
				]));
			}
		}

		Some(Arc::new(Self {
			id:       deferred_id(),
			size:     [res, res],
			bounds:   Rect::new(x_min, y_min, w, h),
			pixels:   Arc::from(pixels),
			sampling: Sampling::HighQuality,
		}))
	}

	/// Pixel buffer footprint in bytes.
	pub fn memory_bytes(&self) -> usize {
		std::mem::size_of::<Self>() + std::mem::size_of_val(&*self.pixels)
	}
}

/// Pixel sampling policy honoring PDF's `/Interpolate` flag:
/// - `/Interpolate true`: bilinear magnification with mipmapped minification.
/// - `/Interpolate false`: nearest-neighbor for small (`< 64 px`) pixel blocks
///   and 1-bit aiden masks, bilinear for larger photos to avoid minification
///   aliasing when zoomed out.
const fn image_sampling(img: &PdfImage) -> Sampling {
	if img.interpolate {
		Sampling::HighQuality
	} else if !img.is_mask && img.width >= 64 && img.height >= 64 {
		Sampling::Linear
	} else {
		Sampling::Nearest
	}
}

impl DeferredRaster for DeferredPdfImage {
	fn id(&self) -> u64 {
		self.id
	}

	fn bounds(&self) -> Rect {
		self.bounds
	}

	fn image(&self) -> Option<DeferredImage<'_>> {
		Some(DeferredImage { size: self.size, pixels: &self.pixels, sampling: self.sampling })
	}
}
