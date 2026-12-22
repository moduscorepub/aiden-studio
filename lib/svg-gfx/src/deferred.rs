use std::sync::Arc;

use aiden_gfx::{DeferredImage, DeferredRaster, Scene, Turbulence, TurbulenceDesc, deferred_id};
use aiden_math::{Affine2, Rect, Vec2};
use aiden_svg::{ImageNode, ImageRendering, RasterImage};

/// Retained source pixels or a GPU noise producer at the final raster density.
#[derive(Clone, Debug)]
pub struct Raster(RasterSource);

#[derive(Clone, Debug)]
enum RasterSource {
	Image(Arc<Source>),
	Noise(Arc<Noise>),
}

impl Raster {
	pub(super) fn image(image: &ImageNode, raster: &Arc<RasterImage>) -> Self {
		Self::new(image.bounding_box, image.rendering_mode, raster)
	}

	pub(super) fn new(bounds: Rect, rendering: ImageRendering, raster: &Arc<RasterImage>) -> Self {
		Self(RasterSource::Image(Arc::new(Source {
			id: deferred_id(),
			bounds,
			raster: raster.clone(),
			rendering,
		})))
	}

	pub(super) fn noise(desc: TurbulenceDesc) -> Self {
		Self(RasterSource::Noise(Arc::new(Noise {
			id:    deferred_id(),
			noise: Turbulence::new(desc),
		})))
	}

	pub(super) fn bounds(&self) -> Rect {
		match &self.0 {
			RasterSource::Image(source) => source.bounds,
			RasterSource::Noise(source) => source.bounds(),
		}
	}

	pub(super) fn draw(&self, scene: &mut Scene, transform: Affine2) {
		let source: Arc<dyn DeferredRaster>;
		let transform = match &self.0 {
			RasterSource::Noise(noise) => {
				source = noise.clone();
				transform
			},
			RasterSource::Image(image) => {
				source = image.clone();
				if let Some(crop) = image.raster.glyph_crop() {
					if crop.is_empty() {
						return;
					}
					// Use the cropped glyph grid, not the strike's transparent
					// margin.
					transform * Affine2::from_translation(crop.origin())
				} else {
					transform
				}
			},
		};
		scene.deferred(&source, transform);
	}
}

#[derive(Debug)]
struct Noise {
	id:    u64,
	noise: Turbulence,
}

impl DeferredRaster for Noise {
	fn id(&self) -> u64 {
		self.id
	}

	fn bounds(&self) -> Rect {
		self.noise.crop()
	}

	fn turbulence(&self) -> Option<&Turbulence> {
		Some(&self.noise)
	}
}

#[derive(Debug)]
struct Source {
	id:        u64,
	bounds:    Rect,
	raster:    Arc<RasterImage>,
	rendering: ImageRendering,
}

impl DeferredRaster for Source {
	fn id(&self) -> u64 {
		self.id
	}

	fn bounds(&self) -> Rect {
		self
			.raster
			.glyph_crop()
			.map_or(self.bounds, |crop| Rect::from_origin_size(Vec2::ZERO, crop.size()))
	}

	fn image(&self) -> Option<DeferredImage<'_>> {
		// A glyph's decoded pixels fill its crop, which `bounds` places at
		// the origin (`Raster::draw` translates to it).
		let pixels = self.raster.pixels()?;
		Some(DeferredImage {
			size:     [pixels.width, pixels.height],
			pixels:   &pixels.data,
			sampling: self.rendering.sampling(),
		})
	}
}
