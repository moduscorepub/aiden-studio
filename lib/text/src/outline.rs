//! Unhinted font outlines positioned in the caller's coordinate space.

use std::iter;

use skrifa::{
	FontRef, GlyphId, MetadataProvider,
	instance::{LocationRef, Size},
	outline::{DrawSettings, OutlinePen},
};
use aiden_math::{Affine2, Vec2};
use aiden_path::{Path, PathBuilder, PathSink};

use crate::{FontSystem, GlyphRun, PlacedGlyph};

impl FontSystem {
	/// Streams a glyph outline at `size` into `sink`, with y down and origin on
	/// the baseline before `placement`. Bitmap-only and color glyph images
	/// do not contribute outlines.
	pub fn outline_glyph(
		&mut self,
		instance: u32,
		glyph: u16,
		size: f32,
		placement: Affine2,
		sink: &mut dyn PathSink,
	) {
		self.append_outlines(instance, size, iter::once((glyph, 0.0, 0.0)), placement, sink);
	}

	/// Streams a shaped run into `sink`, mapping its glyph positions through
	/// `placement`.
	pub fn append_glyph_outlines(
		&mut self,
		run: &GlyphRun,
		placement: Affine2,
		sink: &mut dyn PathSink,
	) {
		self.append_glyph_outlines_with(run, placement, |glyph| Vec2::new(glyph.x, glyph.y), sink);
	}

	/// Streams a run's outlines with custom pens in the glyphs' local axes.
	pub fn append_glyph_outlines_with(
		&mut self,
		run: &GlyphRun,
		placement: Affine2,
		pen: impl Fn(&PlacedGlyph) -> Vec2,
		sink: &mut dyn PathSink,
	) {
		let glyphs = run.glyphs.iter().map(|glyph| {
			let p = pen(glyph);
			(glyph.glyph, p.x, p.y)
		});
		self.append_outlines(run.font, run.size, glyphs, placement, sink);
	}

	/// Retains the shared glyph outlines in run coordinates, before baseline
	/// placement. A single outline can serve strokes and shadow silhouettes at
	/// any scroll offset or raster scale.
	pub fn glyph_run_path(&mut self, run: &GlyphRun) -> Option<Path> {
		let mut path = PathBuilder::default();
		self.append_glyph_outlines(run, Affine2::IDENTITY, &mut path);
		path.finish()
	}

	/// Opens the face once for a run or a single glyph and streams any outlines
	/// it has.
	fn append_outlines(
		&mut self,
		font: u32,
		size: f32,
		glyphs: impl IntoIterator<Item = (u16, f32, f32)>,
		placement: Affine2,
		sink: &mut dyn PathSink,
	) {
		let Some(instance) = self.fonts.get(font as usize) else {
			return;
		};
		let skew = instance.skew;
		let to_path = |reference| {
			let scale = size / reference;
			let basis =
				placement * Affine2::from_cols_array(&[scale, 0.0, skew * scale, -scale, 0.0, 0.0]);
			move |x, y| Affine2 { translation: placement.transform_point2(Vec2::new(x, y)), ..basis }
		};

		#[cfg(coretext)]
		{
			// Ask CoreText for the same detailed outline regardless of the
			// requested size; tiny outlines otherwise lose fixed-point precision.
			const NATIVE_OUTLINE_SIZE: f32 = 1024.0;
			let face = &mut self.faces[instance.face as usize];
			let native = if face.color {
				None
			} else {
				face.platform.native_outline_font(
					&face.data,
					face.index,
					NATIVE_OUTLINE_SIZE,
					&instance.variations,
				)
			};
			if let Some(native) = native {
				let to_path = to_path(NATIVE_OUTLINE_SIZE);
				for (glyph, x, y) in glyphs {
					if glyph != 0 {
						let mut pen = Pen { sink: &mut *sink, to_path: to_path(x, y) };
						crate::backend::native_outline_glyph(&native, glyph, &mut pen);
					}
				}
				return;
			}
		}

		// DirectWrite's installed outline faces are loaded only from their
		// full TrueType/OpenType files; registered faces already have their
		// bytes.
		let Some(data) = self.outline_data(instance.face) else {
			return;
		};
		let instance = &self.fonts[font as usize];
		let face = &self.faces[instance.face as usize];
		let to_path = to_path(face.upem);
		let Ok(face) = FontRef::from_index(&data, face.index) else {
			return;
		};
		let outlines = face.outline_glyphs();
		// Even unhinted scaled TrueType outlines use fixed-point coordinates.
		let location = LocationRef::new(&instance.coords);
		for (glyph, x, y) in glyphs {
			let Some(outline) = outlines.get(GlyphId::from(glyph)) else {
				continue;
			};
			let mut pen = Pen { sink: &mut *sink, to_path: to_path(x, y) };
			let _ = outline.draw(DrawSettings::unhinted(Size::unscaled(), location), &mut pen);
		}
	}
}

/// Applies the final glyph-to-path transform to every control point.
pub struct Pen<'a> {
	pub(crate) sink:    &'a mut dyn PathSink,
	pub(crate) to_path: Affine2,
}

impl OutlinePen for Pen<'_> {
	fn move_to(&mut self, x: f32, y: f32) {
		let p = self.to_path.transform_point2(Vec2::new(x, y));
		self.sink.move_to(p);
	}

	fn line_to(&mut self, x: f32, y: f32) {
		let p = self.to_path.transform_point2(Vec2::new(x, y));
		self.sink.line_to(p);
	}

	fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
		let c = self.to_path.transform_point2(Vec2::new(cx, cy));
		let p = self.to_path.transform_point2(Vec2::new(x, y));
		self.sink.quad_to(c, p);
	}

	fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
		let a = self.to_path.transform_point2(Vec2::new(ax, ay));
		let b = self.to_path.transform_point2(Vec2::new(bx, by));
		let p = self.to_path.transform_point2(Vec2::new(x, y));
		self.sink.cubic_to(a, b, p);
	}

	fn close(&mut self) {
		self.sink.close();
	}
}
