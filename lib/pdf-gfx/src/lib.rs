//! Retained GPU display lists for PDF pages over `aiden-gfx`,
//! `aiden-svg-gfx`, `aiden-path`, and `aiden-text`.
//!
//! Converts a [`aiden_pdf::PdfPage`] (or compiled
//! [`aiden_pdf::OperatorList`] and [`aiden_pdf::Annotation`]s) once into an
//! immutable, thread-safe [`PdfDrawing`], then replays vector curves, strokes,
//! gradients, meshes, images, soft masks, and tiling patterns
//! into any [`aiden_gfx::Scene`] at arbitrary zoom and scroll without
//! re-parsing the PDF.

mod deferred;
mod fonts;
mod lower;

use std::{fmt, sync::Arc};

use parking_lot::Mutex;
use aiden_cache::Lru;
use aiden_color::Rgba;
use aiden_gfx::{BackdropScope, Layer, Paint, Radii, Scene};
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_pdf::{
	Annotation, OperatorList, PageViewport, PdfPage, Result, TextContent, ViewportParams,
};
use aiden_svg_gfx::emit;

pub use crate::fonts::PdfFonts;
use crate::lower::{DrawCmd, emit_cmds, lower_page};

/// An immutable retained GPU display list for a single PDF page.
///
/// Construction requires no GPU context and may run on background workers; the
/// resulting `PdfDrawing` is `Send + Sync` and can be shared across frames via
/// [`PageCache`].
#[derive(Debug)]
pub struct PdfDrawing {
	viewport:          PageViewport,
	size:              Size,
	cmds:              Vec<DrawCmd>,
	isolates_backdrop: bool,
	memory_bytes:      usize,
}

impl PdfDrawing {
	/// Compiles a [`PdfPage`]'s content stream and visible annotations into a
	/// retained [`PdfDrawing`] at intrinsic scale (`1.0`, honoring the page's
	/// `/Rotate` and `/CropBox`).
	pub fn new(page: &PdfPage, fonts: Option<&PdfFonts>) -> Result<Self> {
		let (drawing, _text) = Self::from_page_with_text(page, fonts)?;
		Ok(drawing)
	}

	/// Compiles a [`PdfPage`]'s content stream once into both a retained
	/// [`PdfDrawing`] (at intrinsic scale `1.0`) and its extracted
	/// [`TextContent`], avoiding a permanent cached [`OperatorList`].
	pub fn from_page_with_text(
		page: &PdfPage,
		fonts: Option<&PdfFonts>,
	) -> Result<(Self, Arc<TextContent>)> {
		let (ops, text) = page.compile_uncached()?;
		let annotations = page.annotations()?;
		let viewport = page.viewport(ViewportParams {
			scale:     1.0,
			rotation:  0,
			offset_x:  0.0,
			offset_y:  0.0,
			dont_flip: false,
		});
		Ok((Self::from_ops(&ops, &annotations, viewport, fonts), text))
	}

	/// Lowers a pre-compiled [`OperatorList`] and annotation slice into a
	/// retained [`PdfDrawing`] for the given [`PageViewport`].
	pub fn from_ops(
		ops: &OperatorList,
		annotations: &[Annotation],
		viewport: PageViewport,
		fonts: Option<&PdfFonts>,
	) -> Self {
		let lowered = lower_page(ops, annotations, viewport, fonts);
		let size = Size::new(viewport.width, viewport.height);
		let memory_bytes = std::mem::size_of::<Self>() + lowered.memory_bytes;
		Self {
			viewport,
			size,
			cmds: lowered.cmds,
			isolates_backdrop: lowered.isolates_backdrop,
			memory_bytes,
		}
	}

	/// Intrinsic page viewport size in PDF points (after page `/Rotate` and
	/// `/CropBox`).
	pub const fn size(&self) -> Size {
		self.size
	}

	/// The intrinsic [`PageViewport`] used to build this drawing.
	pub const fn viewport(&self) -> PageViewport {
		self.viewport
	}

	/// Draws an opaque white paper backdrop in `rect`, then emits the page
	/// content fitted into `rect`.
	pub fn draw(&self, scene: &mut Scene, rect: Rect) {
		self.emit_fitted(scene, rect, true);
	}

	/// Emits the page content fitted into `rect` without a white paper backdrop.
	pub fn draw_transparent(&self, scene: &mut Scene, rect: Rect) {
		self.emit_fitted(scene, rect, false);
	}

	/// Emits the page content using an explicit transform from intrinsic
	/// viewport space (`[0..size.w, 0..size.h]`) into scene coordinates.
	pub fn draw_with_transform(&self, scene: &mut Scene, transform: Affine2) {
		if self.size.w <= 0.0 || self.size.h <= 0.0 || !transform.is_finite() {
			return;
		}
		let page_rect = Rect::from_origin_size(Vec2::ZERO, self.size);
		emit::push_rect_clip(scene, page_rect, transform);
		if self.isolates_backdrop {
			let bounds = page_rect.transform(&transform);
			if !bounds.is_empty() {
				let mut layer = Layer::new(bounds);
				layer.backdrop_scope = BackdropScope::Isolate;
				scene.push_layer(layer);
				emit_cmds(&self.cmds, scene, transform);
				scene.pop_layer();
			}
		} else {
			emit_cmds(&self.cmds, scene, transform);
		}
		scene.pop_clip();
	}

	/// Estimated heap and struct memory footprint in bytes (used as weight in
	/// [`PageCache`]).
	pub const fn memory_bytes(&self) -> usize {
		self.memory_bytes
	}

	fn emit_fitted(&self, scene: &mut Scene, rect: Rect, white_backdrop: bool) {
		if rect.is_empty() || self.size.w <= 0.0 || self.size.h <= 0.0 {
			return;
		}
		let sx = rect.w / self.size.w;
		let sy = rect.h / self.size.h;
		if !(sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0) {
			return;
		}
		let transform =
			Affine2::from_translation(rect.origin()) * Affine2::from_scale(Vec2::new(sx, sy));

		emit::push_rect_clip(scene, rect, Affine2::IDENTITY);
		// ISO 32000-1 §11.4.3: composite page content onto an initially
		// transparent backdrop first, then place the result over opaque white
		// paper so non-Normal blend modes (e.g. Difference) never blend against
		// the white sheet itself.
		if white_backdrop {
			scene.fill(rect, Radii::ZERO, &Paint::Solid(Rgba::WHITE));
		}
		if self.isolates_backdrop {
			let mut layer = Layer::new(rect);
			layer.backdrop_scope = BackdropScope::Isolate;
			scene.push_layer(layer);
		}
		emit_cmds(&self.cmds, scene, transform);
		if self.isolates_backdrop {
			scene.pop_layer();
		}
		scene.pop_clip();
	}
}

/// Thread-safe byte-budgeted LRU cache of compiled [`PdfDrawing`] pages, keyed
/// by `(doc_id, page_index)`.
pub struct PageCache {
	lru: Mutex<Lru<(u64, usize), Arc<PdfDrawing>>>,
}

impl fmt::Debug for PageCache {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let lru = self.lru.lock();
		f.debug_struct("PageCache")
			.field("entries", &lru.len())
			.field("weight_bytes", &lru.weight())
			.field("budget_bytes", &lru.budget())
			.finish()
	}
}

impl PageCache {
	/// Creates an empty cache retaining at most `budget_bytes` of compiled
	/// pages.
	pub fn new(budget_bytes: usize) -> Self {
		Self { lru: Mutex::new(Lru::new(budget_bytes)) }
	}

	/// Returns the cached drawing for `(doc_id, page_index)`, promoting it to
	/// most recently used.
	pub fn get(&self, doc_id: u64, page_index: usize) -> Option<Arc<PdfDrawing>> {
		self.lru.lock().get(&(doc_id, page_index)).cloned()
	}

	/// Inserts `drawing` under `(doc_id, page_index)` using
	/// [`PdfDrawing::memory_bytes`] as its weight, evicting the least recently
	/// used pages if the budget is exceeded.
	pub fn insert(&self, doc_id: u64, page_index: usize, drawing: Arc<PdfDrawing>) {
		let weight = drawing.memory_bytes();
		self
			.lru
			.lock()
			.insert((doc_id, page_index), drawing, weight);
	}

	/// Drops all cached pages.
	pub fn clear(&self) {
		self.lru.lock().clear();
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use aiden_color::Rgba;
	use aiden_gfx::{
		AlphaInterpolation, BackdropScope, BlendMode, DeferredRaster, Gradient, GradientColorSpace,
		GradientGeometry, Paint, RecordedCommand, Sampling, Scene, Spread, Stop,
	};
	use aiden_math::{Affine2, Rect, Vec2};
	use aiden_path::{FillRule, LineCap, LineJoin, PathBuilder};
	use aiden_pdf::{
		Annotation, AnnotationType, DocumentOptions, FallbackFamily, FallbackFont, Op, OperatorList,
		PageViewport, PdfBlendMode, PdfDocument, PdfImage, PdfPaint, PositionedGlyph, Shading,
		ShadingKind, ShadingVertex, SoftMask, TextRenderingMode, TilingPattern, ViewportParams,
	};
	use aiden_text::FontSystem;

	use super::*;

	/// Minimal PDF builder for testing `PdfDrawing::new` end-to-end.
	fn build_test_pdf() -> Vec<u8> {
		let mut buf = Vec::new();
		let mut offsets = Vec::new();
		buf.extend_from_slice(b"%PDF-1.7\n");

		let mut add_obj = |body: &[u8]| -> u32 {
			let id = (offsets.len() + 1) as u32;
			offsets.push(buf.len());
			buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
			buf.extend_from_slice(body);
			buf.extend_from_slice(b"\nendobj\n");
			id
		};

		let font_id = add_obj(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
		let fn_id = add_obj(b"<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>");
		let sh_id = add_obj(
			format!(
				"<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [50 400 250 400] /Function {fn_id} \
				 0 R /Extend [true false] >>"
			)
			.as_bytes(),
		);
		let stream_body = b"q\n0.1 0.3 0.7 rg\n50 500 120 60 re f\n1 0 0 RG 2 w [4 2] 0 d\n50 500 120 60 re S\nQ\nq\n/Sh1 sh\nQ\nBT\n/F1 18 Tf\n72 700 Td\n(Hello PDF) Tj\nET\n";
		let content_id = add_obj(
			format!(
				"<< /Length {} >>\nstream\n{}\nendstream",
				stream_body.len(),
				std::str::from_utf8(stream_body).unwrap()
			)
			.as_bytes(),
		);
		let annot_id =
			add_obj(b"<< /Type /Annot /Subtype /Highlight /Rect [72 695 180 720] /C [1 1 0] >>");
		// Page = 6, Pages = 7, Catalog = 8
		let page_id = add_obj(
			format!(
				"<< /Type /Page /Parent 7 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 \
				 {font_id} 0 R >> /Shading << /Sh1 {sh_id} 0 R >> >> /Contents {content_id} 0 R \
				 /Annots [{annot_id} 0 R] >>"
			)
			.as_bytes(),
		);
		let pages_id =
			add_obj(format!("<< /Type /Pages /Kids [{page_id} 0 R] /Count 1 >>").as_bytes());
		let catalog_id = add_obj(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").as_bytes());

		let xref_off = buf.len();
		let total = offsets.len() + 1;
		buf.extend_from_slice(format!("xref\n0 {total}\n0000000000 65535 f \n").as_bytes());
		for off in offsets {
			buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
		}
		buf.extend_from_slice(
			format!(
				"trailer\n<< /Size {total} /Root {catalog_id} 0 R >>\nstartxref\n{xref_off}\n%%EOF\n"
			)
			.as_bytes(),
		);
		buf
	}

	fn assert_drawing_balanced(drawing: &PdfDrawing) {
		fn check_cmds(cmds: &[DrawCmd]) {
			let mut clips = 0isize;
			let mut layers = 0isize;
			for (i, cmd) in cmds.iter().enumerate() {
				match cmd {
					DrawCmd::PushPathClip { .. } | DrawCmd::PushRectClip { .. } => clips += 1,
					DrawCmd::PopClip => clips -= 1,
					DrawCmd::PushLayer { .. } => layers += 1,
					DrawCmd::PopLayer => layers -= 1,
					DrawCmd::ApplyMask { cmds: sub, .. } => check_cmds(sub),
					DrawCmd::TilingFill { tile_cmds, .. } => check_cmds(tile_cmds),
					_ => {},
				}
				assert!(clips >= 0, "clip stack underflow in DrawCmd at {i}");
				assert!(layers >= 0, "layer stack underflow in DrawCmd at {i}");
			}
			assert_eq!(clips, 0, "unbalanced clips in DrawCmd");
			assert_eq!(layers, 0, "unbalanced layers in DrawCmd");
		}
		check_cmds(&drawing.cmds);
	}

	fn assert_scene_layers_balanced(scene: &Scene) {
		let mut layers = 0isize;
		for i in 0..scene.command_count() {
			scene.inspect_command(i, |cmd| match cmd {
				RecordedCommand::PushLayer(_) => layers += 1,
				RecordedCommand::PopLayer => layers -= 1,
				_ => {},
			});
			assert!(layers >= 0, "layer stack underflow at command {i}");
		}
		assert_eq!(layers, 0, "unbalanced layers in scene");
	}

	#[test]
	fn end_to_end_pdf_drawing_emits_to_scene() {
		let bytes = build_test_pdf();
		let doc = PdfDocument::open(bytes, DocumentOptions::default()).expect("open test PDF");
		let page = doc.page(0).expect("page 0");
		let fonts = PdfFonts::system();

		let (drawing, text) =
			PdfDrawing::from_page_with_text(&page, Some(&fonts)).expect("compile PdfDrawing");
		assert!(
			text.full_text().contains("Hello PDF"),
			"expected extracted text, got {:?}",
			text.full_text()
		);
		assert_eq!(drawing.size(), Size::new(612.0, 792.0));
		assert!(drawing.memory_bytes() > std::mem::size_of::<PdfDrawing>());

		assert_drawing_balanced(&drawing);
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw(&mut scene, Rect::new(10.0, 20.0, 306.0, 396.0));
		assert!(scene.command_count() > 5, "expected multiple scene commands");
		assert_scene_layers_balanced(&scene);

		let mut fills = 0usize;
		let mut strokes = 0usize;
		for i in 0..scene.command_count() {
			scene.inspect_command(i, |cmd| match cmd {
				RecordedCommand::FillPath { .. } => fills += 1,
				RecordedCommand::StrokePath { .. } => strokes += 1,
				_ => {},
			});
		}
		assert!(
			fills >= 3,
			"expected vector rect, shading, glyphs, and highlight fills (got {fills})"
		);
		assert!(strokes >= 1, "expected stroked rect (got {strokes})");

		// draw_transparent emits one fewer command (no white paper Fill rect)
		// than draw.
		let mut transparent_scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw_transparent(&mut transparent_scene, Rect::new(10.0, 20.0, 306.0, 396.0));
		assert_scene_layers_balanced(&transparent_scene);
		assert_eq!(scene.command_count(), transparent_scene.command_count() + 1);

		// draw_with_transform emits balanced commands too.
		let mut xform_scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw_with_transform(
			&mut xform_scene,
			Affine2::from_scale_angle_translation(Vec2::splat(1.5), 0.0, Vec2::new(24.0, 32.0)),
		);
		assert!(xform_scene.command_count() > 5);
		assert_scene_layers_balanced(&xform_scene);
	}

	#[test]
	fn fonts_fallback_outlines_in_y_up_em_space_and_caches() {
		let mut font_system = FontSystem::new();
		let fonts = PdfFonts::of(&mut font_system);

		let sans = FallbackFont { family: FallbackFamily::Sans, bold: false, italic: false };
		let bold_serif = FallbackFont { family: FallbackFamily::Serif, bold: true, italic: true };

		let path_a = fonts
			.outline_fallback(sans, "A")
			.expect("system font should outline 'A'");
		let bounds = path_a.bounds();
		// In 1-em PDF y-up glyph coordinates, capital 'A' rises above baseline (y
		// > 0) and fits within roughly 1 em height.
		assert!(bounds.bottom() > 0.3, "expected y-up glyph rising above baseline, got {bounds:?}");
		assert!(bounds.h > 0.3 && bounds.h < 1.5, "expected ~1-em height, got {bounds:?}");
		assert!(bounds.w > 0.1 && bounds.w < 1.5, "expected ~1-em width, got {bounds:?}");

		// Second lookup hits the cache and returns an equivalent outline.
		let path_a2 = fonts.outline_fallback(sans, "A").expect("cached outline");
		assert_eq!(path_a.bounds(), path_a2.bounds());

		// Empty / whitespace returns None cleanly; leading whitespace before a
		// glyph still shapes the multi-char path.
		assert!(fonts.outline_fallback(sans, "").is_none());
		assert!(fonts.outline_fallback(sans, " ").is_none());
		assert!(fonts.outline_fallback(sans, "   ").is_none());
		assert!(fonts.outline_fallback(sans, "fi").is_some());
		assert!(fonts.outline_fallback(sans, " A").is_some());

		// Other fallback family works too.
		assert!(fonts.outline_fallback(bold_serif, "H").is_some());
	}

	#[test]
	fn page_cache_hits_evicts_and_clears() {
		let viewport =
			PageViewport::new(Rect::new(0.0, 0.0, 100.0, 100.0), 0, ViewportParams::default());
		let make_page = |x: f32| {
			let mut ops = OperatorList::new();
			ops.push(Op::DrawPath {
				path:   PathBuilder::from_rect(Rect::new(x, 0.0, 20.0, 20.0)).unwrap(),
				fill:   Some(FillRule::NonZero),
				stroke: false,
			});
			Arc::new(PdfDrawing::from_ops(&ops, &[], viewport, None))
		};

		let p0 = make_page(0.0);
		let p1 = make_page(10.0);
		let p2 = make_page(20.0);
		let page_bytes = p0.memory_bytes();

		// Budget fits 2 pages, not 3.
		let cache = PageCache::new(page_bytes * 2 + 16);
		assert!(cache.get(1, 0).is_none());

		cache.insert(1, 0, Arc::clone(&p0));
		cache.insert(1, 1, Arc::clone(&p1));
		assert!(cache.get(1, 0).is_some()); // promotes (1, 0), so (1, 1) is LRU

		cache.insert(1, 2, Arc::clone(&p2)); // should evict (1, 1)
		assert!(cache.get(1, 0).is_some());
		assert!(cache.get(1, 1).is_none());
		assert!(cache.get(1, 2).is_some());

		cache.clear();
		assert!(cache.get(1, 0).is_none());
		assert!(cache.get(1, 2).is_none());
	}

	#[test]
	fn complex_ops_masks_patterns_images_shadings_and_annotations() {
		let viewport =
			PageViewport::new(Rect::new(0.0, 0.0, 200.0, 200.0), 0, ViewportParams::default());
		let mut ops = OperatorList::new();

		// 1. Save + Clip + Group + BlendMode + SoftMask + Restore
		ops.push(Op::Save);
		ops.push(Op::ClipPath {
			path: PathBuilder::from_rect(Rect::new(0.0, 0.0, 200.0, 200.0)).unwrap(),
			rule: FillRule::NonZero,
		});
		let mut mask_ops = OperatorList::new();
		mask_ops.push(Op::SetFillPaint(PdfPaint::Solid(Rgba::WHITE)));
		mask_ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(10.0, 10.0, 80.0, 80.0)).unwrap(),
			fill:   Some(FillRule::NonZero),
			stroke: false,
		});
		ops.push(Op::SetSoftMask(Some(Arc::new(SoftMask {
			luminosity: true,
			bbox:       Rect::new(0.0, 0.0, 100.0, 100.0),
			backdrop:   Some(Rgba::BLACK),
			ops:        Arc::new(mask_ops),
		}))));
		ops.push(Op::SetBlendMode(PdfBlendMode::Multiply));
		ops.push(Op::SetFillAlpha(0.75));
		ops.push(Op::BeginGroup {
			bbox:     Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
			matrix:   Affine2::IDENTITY,
			isolated: true,
			knockout: false,
		});

		// 2. RGBA image + Aiden image mask
		ops.push(Op::Transform(Affine2::from_scale(Vec2::new(40.0, 40.0))));
		ops.push(Op::Image(Arc::new(PdfImage {
			width:       2,
			height:      2,
			pixels:      Arc::from([255u8; 16]),
			is_mask:     false,
			interpolate: true,
		})));
		ops.push(Op::SetFillPaint(PdfPaint::Solid(Rgba::new(0.0, 0.5, 1.0, 1.0))));
		ops.push(Op::Image(Arc::new(PdfImage {
			width:       2,
			height:      2,
			pixels:      Arc::from([255u8, 128, 64, 0]),
			is_mask:     true,
			interpolate: false,
		})));
		ops.push(Op::EndGroup);
		ops.push(Op::Restore);

		// 3. Radial shading + Mesh shading + Type 1 Function shading
		ops.push(Op::Shading(Arc::new(Shading {
			kind:       ShadingKind::Radial {
				coords: [50.0, 50.0, 0.0, 50.0, 50.0, 40.0],
				domain: [0.0, 1.0],
				extend: [false, true],
				stops:  vec![(0.0, Rgba::WHITE), (1.0, Rgba::BLACK)],
			},
			bbox:       Some(Rect::new(10.0, 10.0, 80.0, 80.0)),
			background: None,
			antialias:  true,
			matrix:     Affine2::IDENTITY,
		})));
		ops.push(Op::Shading(Arc::new(Shading {
			kind:       ShadingKind::Mesh {
				vertices:  vec![
					ShadingVertex { pos: [0.0, 0.0], color: Rgba::new(1.0, 0.0, 0.0, 1.0) },
					ShadingVertex { pos: [100.0, 0.0], color: Rgba::new(0.0, 1.0, 0.0, 1.0) },
					ShadingVertex { pos: [50.0, 100.0], color: Rgba::new(0.0, 0.0, 1.0, 1.0) },
				],
				triangles: vec![[0, 1, 2]],
			},
			bbox:       None,
			background: None,
			antialias:  true,
			matrix:     Affine2::IDENTITY,
		})));
		let func_pdf = {
			let mut buf = Vec::new();
			let mut offsets = Vec::new();
			buf.extend_from_slice(b"%PDF-1.7\n");
			let mut add_obj = |body: &[u8]| -> u32 {
				let id = (offsets.len() + 1) as u32;
				offsets.push(buf.len());
				buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
				buf.extend_from_slice(body);
				buf.extend_from_slice(b"\nendobj\n");
				id
			};
			let ps_prog = b"{ add 0.5 mul }";
			let fn_id = add_obj(
				format!(
					"<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 1] /Length {} \
					 >>\nstream\n{}\nendstream",
					ps_prog.len(),
					std::str::from_utf8(ps_prog).unwrap()
				)
				.as_bytes(),
			);
			let sh_id = add_obj(
				format!(
					"<< /ShadingType 1 /ColorSpace /DeviceGray /Domain [0 1 0 1] /Matrix [50 0 0 50 0 \
					 0] /BBox [0 0 50 50] /Function {fn_id} 0 R >>"
				)
				.as_bytes(),
			);
			let content = b"/Sh1 sh\n";
			let c_id = add_obj(
				format!(
					"<< /Length {} >>\nstream\n{}\nendstream",
					content.len(),
					std::str::from_utf8(content).unwrap()
				)
				.as_bytes(),
			);
			let p_id = add_obj(
				format!(
					"<< /Type /Page /Parent 5 0 R /MediaBox [0 0 200 200] /Resources << /Shading << \
					 /Sh1 {sh_id} 0 R >> >> /Contents {c_id} 0 R >>"
				)
				.as_bytes(),
			);
			let pages_id =
				add_obj(format!("<< /Type /Pages /Kids [{p_id} 0 R] /Count 1 >>").as_bytes());
			let cat_id = add_obj(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").as_bytes());
			let xref_off = buf.len();
			let total = offsets.len() + 1;
			buf.extend_from_slice(format!("xref\n0 {total}\n0000000000 65535 f \n").as_bytes());
			for off in offsets {
				buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
			}
			buf.extend_from_slice(
				format!(
					"trailer\n<< /Size {total} /Root {cat_id} 0 R >>\nstartxref\n{xref_off}\n%%EOF\n"
				)
				.as_bytes(),
			);
			buf
		};
		let func_doc = PdfDocument::open(func_pdf, DocumentOptions::default()).unwrap();
		let func_ops = func_doc.page(0).unwrap().operator_list().unwrap();
		ops.ops.extend(func_ops.ops.iter().cloned());

		// 4. Tiling pattern fill
		let mut tile_ops = OperatorList::new();
		tile_ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(0.0, 0.0, 5.0, 5.0)).unwrap(),
			fill:   Some(FillRule::NonZero),
			stroke: false,
		});
		let pattern = Arc::new(TilingPattern {
			colored: false,
			bbox:    Rect::new(0.0, 0.0, 10.0, 10.0),
			x_step:  10.0,
			y_step:  10.0,
			matrix:  Affine2::IDENTITY,
			ops:     Arc::new(tile_ops),
			color:   Some(Rgba::new(0.2, 0.8, 0.3, 1.0)),
		});
		ops.push(Op::SetFillPaint(PdfPaint::Tiling(pattern)));
		ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(100.0, 100.0, 30.0, 30.0)).unwrap(),
			fill:   Some(FillRule::EvenOdd),
			stroke: false,
		});

		// 5. Stroked + Clipped text with odd dash array and hairline stroke
		ops.push(Op::Save);
		ops.push(Op::SetLineWidth(0.0));
		ops.push(Op::SetLineCap(LineCap::Round));
		ops.push(Op::SetLineJoin(LineJoin::Bevel));
		ops.push(Op::SetDash { array: Arc::from([3.0]), phase: -1.0 });
		ops.push(Op::SetFillPaint(PdfPaint::Solid(Rgba::BLACK)));
		ops.push(Op::SetStrokePaint(PdfPaint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0))));
		ops.push(Op::ShowGlyphs {
			glyphs: Arc::from([PositionedGlyph {
				code:      b'A' as u32,
				unicode:   "A".to_owned(),
				glyph_id:  0,
				advance:   10.0,
				transform: Affine2::from_scale_angle_translation(
					Vec2::splat(16.0),
					0.0,
					Vec2::new(20.0, 150.0),
				),
				outline:   PathBuilder::from_rect(Rect::new(0.0, 0.0, 0.6, 0.7)),
				type3_ops: None,
				fallback:  FallbackFont::default(),
				font_size: 16.0,
			}]),
			mode:   TextRenderingMode::FillStrokeClip,
		});
		ops.push(Op::Restore);

		// 6. Synthetic Underline + StrikeOut + hidden Highlight annotations
		let annotations = vec![
			Annotation {
				subtype:     AnnotationType::Underline,
				rect:        Rect::new(10.0, 20.0, 60.0, 12.0),
				contents:    None,
				title:       None,
				action:      None,
				color:       Some(Rgba::new(0.0, 0.4, 0.9, 1.0)),
				quad_points: vec![[10.0, 32.0, 70.0, 32.0, 10.0, 20.0, 70.0, 20.0]],
				appearance:  None,
				field_name:  None,
				field_value: None,
				hidden:      false,
			},
			Annotation {
				subtype:     AnnotationType::StrikeOut,
				rect:        Rect::new(10.0, 40.0, 60.0, 12.0),
				contents:    None,
				title:       None,
				action:      None,
				color:       None,
				quad_points: Vec::new(),
				appearance:  None,
				field_name:  None,
				field_value: None,
				hidden:      false,
			},
			Annotation {
				subtype:     AnnotationType::Highlight,
				rect:        Rect::new(10.0, 60.0, 60.0, 12.0),
				contents:    None,
				title:       None,
				action:      None,
				color:       None,
				quad_points: Vec::new(),
				appearance:  None,
				field_name:  None,
				field_value: None,
				hidden:      true,
			},
		];

		let drawing = PdfDrawing::from_ops(&ops, &annotations, viewport, None);
		assert_drawing_balanced(&drawing);
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw(&mut scene, Rect::new(0.0, 0.0, 200.0, 200.0));
		assert_scene_layers_balanced(&scene);

		let mut deferred_count = 0usize;
		let mut layer_count = 0usize;
		for i in 0..scene.command_count() {
			scene.inspect_command(i, |cmd| match cmd {
				RecordedCommand::Deferred { .. } => deferred_count += 1,
				RecordedCommand::PushLayer(_) => layer_count += 1,
				_ => {},
			});
		}
		// 1 RGBA image + 1 aiden mask + 1 sampled function shading = 3 deferred
		// rasters.
		assert_eq!(deferred_count, 3);
		assert!(layer_count >= 3, "expected layers for group, soft mask, and tiling pattern");
	}

	#[test]
	fn type2_shading_pattern_ignores_ctm_scaling() {
		// Models `coons-allflags-withfunction.pdf`:
		// page = 612x792, CTM = scale(0.24), pattern /Matrix = [2 0 0 2 150 300],
		// filled rect = [0, 0, 2550, 3300] (which covers the full 612x792 page).
		let viewport =
			PageViewport::new(Rect::new(0.0, 0.0, 612.0, 792.0), 0, ViewportParams::default());
		let pat_matrix = Affine2::from_cols_array(&[2.0, 0.0, 0.0, 2.0, 150.0, 300.0]);
		let mut ops = OperatorList::new();
		ops.push(Op::Transform(Affine2::from_scale(Vec2::splat(0.24))));
		ops.push(Op::SetFillPaint(PdfPaint::Shading(Arc::new(Shading {
			kind:       ShadingKind::Mesh {
				vertices:  vec![
					ShadingVertex { pos: [0.0, 0.0], color: Rgba::new(1.0, 0.0, 0.0, 1.0) },
					ShadingVertex { pos: [100.0, 0.0], color: Rgba::new(0.0, 1.0, 0.0, 1.0) },
					ShadingVertex { pos: [0.0, 100.0], color: Rgba::new(0.0, 0.0, 1.0, 1.0) },
				],
				triangles: vec![[0, 1, 2]],
			},
			bbox:       None,
			background: None,
			antialias:  true,
			matrix:     pat_matrix,
		}))));
		ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(0.0, 0.0, 2550.0, 3300.0)).unwrap(),
			fill:   Some(FillRule::NonZero),
			stroke: false,
		});

		// Also verify Axial Type 2 shading pattern (`gradientfill.pdf` style)
		// under the same 0.24 CTM scaling.
		let axial_matrix = Affine2::from_cols_array(&[0.8, 0.0, 0.0, -0.8, 0.0, 792.0]);
		ops.push(Op::SetFillPaint(PdfPaint::Shading(Arc::new(Shading {
			kind:       ShadingKind::Axial {
				coords: [100.0, 100.0, 100.0, 300.0],
				domain: [0.0, 1.0],
				extend: [true, true],
				stops:  vec![
					(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
					(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
				],
			},
			bbox:       None,
			background: None,
			antialias:  true,
			matrix:     axial_matrix,
		}))));
		ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(0.0, 0.0, 2550.0, 3300.0)).unwrap(),
			fill:   Some(FillRule::NonZero),
			stroke: false,
		});

		let drawing = PdfDrawing::from_ops(&ops, &[], viewport, None);
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw(&mut scene, Rect::new(0.0, 0.0, 612.0, 792.0));

		let mut found_mesh = false;
		let mut found_axial = false;
		for i in 0..scene.command_count() {
			scene.inspect_command(i, |cmd| {
				if let RecordedCommand::FillPath { transform, paint, .. } = cmd {
					match paint {
						Paint::Mesh(mesh) => {
							found_mesh = true;
							// Expected vertex positions in viewport space =
							// viewport.transform * pat_matrix * pos (NOT * 0.24!).
							let expected = [
								(viewport.transform * pat_matrix).transform_point2(Vec2::new(0.0, 0.0)),
								(viewport.transform * pat_matrix).transform_point2(Vec2::new(100.0, 0.0)),
								(viewport.transform * pat_matrix).transform_point2(Vec2::new(0.0, 100.0)),
							];
							assert_eq!(mesh.vertices.len(), 3);
							for (v, exp) in mesh.vertices.iter().zip(expected) {
								let actual = transform.transform_point2(v.position);
								assert!(
									(actual - exp).length() < 1e-3,
									"mesh vertex {actual:?} != expected {exp:?}"
								);
							}
						},
						Paint::Gradient(grad) => {
							found_axial = true;
							// `path` is transformed by `viewport.transform * ctm`, so
							// the gradient's local transform must equal
							// `ctm.inverse() * axial_matrix` (canceling `ctm` so the
							// shading lands at `viewport.transform * axial_matrix`).
							let ctm = Affine2::from_scale(Vec2::splat(0.24));
							let expected_grad = Gradient::new(
								GradientGeometry::Linear {
									start: Vec2::new(100.0, 100.0),
									end:   Vec2::new(100.0, 300.0),
								},
								[Stop { offset: 0.0, color: Rgba::new(1.0, 0.0, 0.0, 1.0) }, Stop {
									offset: 1.0,
									color:  Rgba::new(0.0, 0.0, 1.0, 1.0),
								}],
							)
							.with_transform(ctm.inverse() * axial_matrix)
							.with_spread(Spread::Pad)
							.with_interpolation(AlphaInterpolation::Straight, GradientColorSpace::Srgb);
							assert_eq!(grad, &expected_grad);
							assert_eq!(transform, viewport.transform * ctm);
						},
						_ => {},
					}
				}
			});
		}
		assert!(found_mesh, "expected mesh shading fill");
		assert!(found_axial, "expected axial shading fill");
	}

	#[test]
	fn page_level_difference_blend_isolated_from_white_paper() {
		// Models `transparency_group.pdf`: a magenta Form XObject composited
		// with `/BM /Difference` over an empty page area must blend against a
		// transparent page backdrop first, then composite over opaque white
		// paper (so magenta stays magenta, not cyan/green).
		let viewport =
			PageViewport::new(Rect::new(0.0, 0.0, 200.0, 200.0), 0, ViewportParams::default());
		let mut ops = OperatorList::new();
		ops.push(Op::SetBlendMode(PdfBlendMode::Difference));
		ops.push(Op::BeginGroup {
			bbox:     Some(Rect::new(20.0, 20.0, 100.0, 100.0)),
			matrix:   Affine2::IDENTITY,
			isolated: true,
			knockout: false,
		});
		ops.push(Op::SetFillPaint(PdfPaint::Solid(Rgba::new(1.0, 0.0, 1.0, 1.0))));
		ops.push(Op::DrawPath {
			path:   PathBuilder::from_rect(Rect::new(20.0, 20.0, 100.0, 100.0)).unwrap(),
			fill:   Some(FillRule::NonZero),
			stroke: false,
		});
		ops.push(Op::EndGroup);

		let drawing = PdfDrawing::from_ops(&ops, &[], viewport, None);
		assert!(drawing.isolates_backdrop, "page with Difference blend must isolate backdrop");
		assert_drawing_balanced(&drawing);

		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		drawing.draw(&mut scene, Rect::new(0.0, 0.0, 200.0, 200.0));
		assert_scene_layers_balanced(&scene);

		// Inspect command order:
		// 0: PushClip (page rect)
		// 1: Other (white paper Fill rect — MUST be outside the isolated layer!)
		// 2: PushLayer (page-level isolated transparent backdrop, Normal blend)
		// 3: PushLayer (group layer with BlendMode::Difference)
		let mut white_fill_idx = None;
		let mut page_iso_layer_idx = None;
		let mut diff_layer_idx = None;
		for i in 0..scene.command_count() {
			scene.inspect_command(i, |cmd| match cmd {
				RecordedCommand::Other if white_fill_idx.is_none() => {
					white_fill_idx = Some(i);
				},
				RecordedCommand::PushLayer(layer) => {
					if layer.blend == BlendMode::Normal
						&& layer.backdrop_scope == BackdropScope::Isolate
						&& page_iso_layer_idx.is_none()
					{
						page_iso_layer_idx = Some(i);
					} else if layer.blend == BlendMode::Difference {
						diff_layer_idx = Some(i);
					}
				},
				_ => {},
			});
		}

		let white_idx = white_fill_idx.expect("expected white paper fill");
		let iso_idx = page_iso_layer_idx.expect("expected page-level isolated layer");
		let diff_idx = diff_layer_idx.expect("expected Difference blend layer");
		assert!(
			white_idx < iso_idx && iso_idx < diff_idx,
			"white paper fill ({white_idx}) must precede isolated page layer ({iso_idx}) which wraps \
			 Difference blend ({diff_idx})"
		);
	}

	#[test]
	fn image_sampling_honors_interpolate_flag() {
		let small_nearest = crate::deferred::DeferredPdfImage::from_rgba_image(&PdfImage {
			width:       8,
			height:      8,
			pixels:      Arc::from(vec![255u8; 8 * 8 * 4]),
			is_mask:     false,
			interpolate: false,
		})
		.unwrap();
		assert_eq!(small_nearest.image().unwrap().sampling, Sampling::Nearest);

		let small_interp = crate::deferred::DeferredPdfImage::from_rgba_image(&PdfImage {
			width:       8,
			height:      8,
			pixels:      Arc::from(vec![255u8; 8 * 8 * 4]),
			is_mask:     false,
			interpolate: true,
		})
		.unwrap();
		assert_eq!(small_interp.image().unwrap().sampling, Sampling::HighQuality);

		let large_photo = crate::deferred::DeferredPdfImage::from_rgba_image(&PdfImage {
			width:       128,
			height:      128,
			pixels:      Arc::from(vec![255u8; 128 * 128 * 4]),
			is_mask:     false,
			interpolate: false,
		})
		.unwrap();
		assert_eq!(large_photo.image().unwrap().sampling, Sampling::Linear);

		let mask_nearest = crate::deferred::DeferredPdfImage::from_stencil_mask(
			&PdfImage {
				width:       128,
				height:      128,
				pixels:      Arc::from(vec![255u8; 128 * 128]),
				is_mask:     true,
				interpolate: false,
			},
			Rgba::BLACK,
		)
		.unwrap();
		assert_eq!(mask_nearest.image().unwrap().sampling, Sampling::Nearest);
	}

	#[test]
	fn estimate_cmds_bytes_deduplicates_shared_paths() {
		let viewport =
			PageViewport::new(Rect::new(0.0, 0.0, 200.0, 200.0), 0, ViewportParams::default());

		let build_poly = |offset: f32| {
			let mut b = PathBuilder::new();
			b.move_to(Vec2::new(offset, 0.0));
			for i in 1..64 {
				b.line_to(Vec2::new(offset + (i as f32) * 0.5, (i % 7) as f32));
			}
			b.close();
			b.finish().unwrap()
		};

		let shared_path = build_poly(0.0);
		let seg_bytes = std::mem::size_of_val(shared_path.segs());
		let count = 200usize;

		let mut shared_ops = OperatorList::new();
		let mut unique_ops = OperatorList::new();
		for i in 0..count {
			shared_ops.push(Op::DrawPath {
				path:   shared_path.clone(),
				fill:   Some(FillRule::NonZero),
				stroke: false,
			});
			unique_ops.push(Op::DrawPath {
				path:   build_poly(i as f32 * 0.25),
				fill:   Some(FillRule::NonZero),
				stroke: false,
			});
		}

		let shared_drawing = PdfDrawing::from_ops(&shared_ops, &[], viewport, None);
		let unique_drawing = PdfDrawing::from_ops(&unique_ops, &[], viewport, None);

		let saved = unique_drawing
			.memory_bytes()
			.saturating_sub(shared_drawing.memory_bytes());
		assert_eq!(
			saved,
			seg_bytes * (count - 1),
			"expected shared path segments to be counted once instead of {count} times"
		);
	}
}
