//! Exports a compiled PDF [`OperatorList`] and [`PageViewport`] to standalone
//! SVG XML using [`aiden_xml::Writer`].

use std::fmt::Write as _;

use aiden_color::{PremulRgba8, Rgba, Rgba8};
use aiden_encoding::base64::{Engine as _, STANDARD};
use aiden_image::encode_png;
use aiden_math::{Affine2, Rect};
use aiden_path::{FillRule, LineCap, LineJoin, Path};
use aiden_xml::{Indent, SVG_NS, Writer};

use crate::{
	document::PageViewport,
	ops::{
		FallbackFamily, Op, OperatorList, PdfBlendMode, PdfImage, PdfPaint, PositionedGlyph,
		TextRenderingMode, TilingPattern,
	},
	shading::{Shading, ShadingKind},
};

const MAX_EXPORT_DEPTH: usize = 16;

/// Serializes a compiled page [`OperatorList`] and [`PageViewport`] into a
/// standalone SVG string.
pub fn export_page_to_svg(ops: &OperatorList, viewport: PageViewport) -> String {
	let mut ctx = SvgExportContext::new(viewport.view_box);
	ctx.emit_ops(ops, 0);
	ctx.finish(viewport)
}

#[derive(Clone)]
struct SvgGraphicsState {
	ctm:          Affine2,
	fill_paint:   PdfPaint,
	stroke_paint: PdfPaint,
	fill_alpha:   f32,
	stroke_alpha: f32,
	line_width:   f32,
	line_cap:     LineCap,
	line_join:    LineJoin,
	miter_limit:  f32,
	dash_array:   std::sync::Arc<[f32]>,
	dash_phase:   f32,
	blend_mode:   PdfBlendMode,
	open_groups:  usize,
}

impl Default for SvgGraphicsState {
	fn default() -> Self {
		Self {
			ctm:          Affine2::IDENTITY,
			fill_paint:   PdfPaint::Solid(Rgba::BLACK),
			stroke_paint: PdfPaint::Solid(Rgba::BLACK),
			fill_alpha:   1.0,
			stroke_alpha: 1.0,
			line_width:   1.0,
			line_cap:     LineCap::Butt,
			line_join:    LineJoin::Miter,
			miter_limit:  10.0,
			dash_array:   std::sync::Arc::from([]),
			dash_phase:   0.0,
			blend_mode:   PdfBlendMode::Normal,
			open_groups:  0,
		}
	}
}

struct SvgExportContext {
	view_box: Rect,
	defs:     Writer,
	body:     Writer,
	has_defs: bool,
	next_id:  usize,
	state:    SvgGraphicsState,
	stack:    Vec<SvgGraphicsState>,
}

impl SvgExportContext {
	fn new(view_box: Rect) -> Self {
		Self {
			view_box,
			defs: Writer::new(Indent::Spaces(2), Indent::None),
			body: Writer::new(Indent::Spaces(2), Indent::None),
			has_defs: false,
			next_id: 1,
			state: SvgGraphicsState::default(),
			stack: Vec::new(),
		}
	}

	fn alloc_id(&mut self, prefix: &str) -> String {
		let id = self.next_id;
		self.next_id += 1;
		format!("{prefix}-{id}")
	}

	fn finish(mut self, viewport: PageViewport) -> String {
		// Close any unclosed clip/group wrappers.
		while self.state.open_groups > 0 {
			self.body.end("g");
			self.state.open_groups -= 1;
		}
		while let Some(prev) = self.stack.pop() {
			for _ in 0..prev.open_groups {
				self.body.end("g");
			}
		}

		let mut out = Writer::new(Indent::Spaces(2), Indent::None);
		out.raw_mut()
			.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
		out.start("svg");
		out.attr("xmlns", SVG_NS);
		out.attr("width", &fmt_num(viewport.width));
		out.attr("height", &fmt_num(viewport.height));
		out.attr("viewBox", &format!("0 0 {} {}", fmt_num(viewport.width), fmt_num(viewport.height)));
		out.enter();

		if self.has_defs {
			out.start("defs");
			out.enter();
			out.raw_mut().push('\n');
			out.raw_mut().push_str(&self.defs.finish());
			out.end("defs");
		}

		out.start("g");
		out.attr("transform", &fmt_matrix(&viewport.transform));
		out.enter();
		let body_str = self.body.finish();
		if !body_str.is_empty() {
			out.raw_mut().push('\n');
			out.raw_mut().push_str(&body_str);
		}
		out.end("g");

		out.end("svg");
		out.finish()
	}

	fn emit_ops(&mut self, ops: &OperatorList, depth: usize) {
		if depth > MAX_EXPORT_DEPTH {
			return;
		}
		for op in &ops.ops {
			match op {
				Op::Save => {
					let mut saved = self.state.clone();
					saved.open_groups = 0;
					self.stack.push(saved);
				},
				Op::Restore => {
					while self.state.open_groups > 0 {
						self.body.end("g");
						self.state.open_groups -= 1;
					}
					if let Some(prev) = self.stack.pop() {
						self.state = prev;
					}
				},
				Op::Transform(m) => {
					self.state.ctm *= *m;
				},
				Op::SetLineWidth(w) => self.state.line_width = *w,
				Op::SetLineCap(c) => self.state.line_cap = *c,
				Op::SetLineJoin(j) => self.state.line_join = *j,
				Op::SetMiterLimit(m) => self.state.miter_limit = *m,
				Op::SetDash { array, phase } => {
					self.state.dash_array = std::sync::Arc::clone(array);
					self.state.dash_phase = *phase;
				},
				Op::SetFillAlpha(a) => self.state.fill_alpha = *a,
				Op::SetStrokeAlpha(a) => self.state.stroke_alpha = *a,
				Op::SetBlendMode(bm) => self.state.blend_mode = *bm,
				Op::SetSoftMask(_) => {},
				Op::SetFillPaint(p) => self.state.fill_paint = p.clone(),
				Op::SetStrokePaint(p) => self.state.stroke_paint = p.clone(),
				Op::ClipPath { path, rule } => {
					let clip_id = self.define_clip_path(path, *rule, self.state.ctm);
					self.body.start("g");
					self.body.attr("clip-path", &format!("url(#{clip_id})"));
					self.body.enter();
					self.state.open_groups += 1;
				},
				Op::DrawPath { path, fill, stroke } => {
					self.emit_path(path, *fill, *stroke, self.state.ctm, depth);
				},
				Op::Shading(shading) => {
					self.emit_shading(shading);
				},
				Op::Image(img) => {
					self.emit_image(img);
				},
				Op::BeginGroup { bbox, matrix, .. } => {
					let mut saved = self.state.clone();
					saved.open_groups = 0;
					self.stack.push(saved);
					self.state.ctm *= *matrix;
					if let Some(rect) = bbox
						&& let Some(clip_path) = aiden_path::PathBuilder::from_rect(*rect)
					{
						let clip_id =
							self.define_clip_path(&clip_path, FillRule::NonZero, self.state.ctm);
						self.body.start("g");
						self.body.attr("clip-path", &format!("url(#{clip_id})"));
						self.body.enter();
						self.state.open_groups += 1;
					}
				},
				Op::EndGroup => {
					while self.state.open_groups > 0 {
						self.body.end("g");
						self.state.open_groups -= 1;
					}
					if let Some(prev) = self.stack.pop() {
						self.state = prev;
					}
				},
				Op::ShowGlyphs { glyphs, mode } => {
					self.emit_glyphs(glyphs, *mode, depth);
				},
				Op::BeginMarkedContent(_) | Op::EndMarkedContent => {},
			}
		}
	}

	fn define_clip_path(&mut self, path: &Path, rule: FillRule, ctm: Affine2) -> String {
		let id = self.alloc_id("clip");
		self.has_defs = true;
		let mut d = String::new();
		path.write_d(3, &mut d);

		self.defs.start("clipPath");
		self.defs.attr("id", &id);
		self.defs.enter();
		self.defs.start("path");
		self.defs.attr("d", &d);
		if ctm != Affine2::IDENTITY {
			self.defs.attr("transform", &fmt_matrix(&ctm));
		}
		if rule == FillRule::EvenOdd {
			self.defs.attr("clip-rule", "evenodd");
		}
		self.defs.empty();
		self.defs.end("clipPath");
		id
	}

	fn define_tiling_pattern(&mut self, pat: &TilingPattern, depth: usize) -> String {
		let id = self.alloc_id("pat");
		self.has_defs = true;

		let mut inner_ctx = Self::new(pat.bbox);
		if let Some(c) = pat.color {
			inner_ctx.state.fill_paint = PdfPaint::Solid(c);
			inner_ctx.state.stroke_paint = PdfPaint::Solid(c);
		}
		inner_ctx.emit_ops(&pat.ops, depth + 1);
		while inner_ctx.state.open_groups > 0 {
			inner_ctx.body.end("g");
			inner_ctx.state.open_groups -= 1;
		}
		let inner_defs = inner_ctx.defs.finish();
		if !inner_defs.is_empty() {
			self.defs.raw_mut().push_str(&inner_defs);
		}
		let inner_body = inner_ctx.body.finish();

		self.defs.start("pattern");
		self.defs.attr("id", &id);
		self.defs.attr("patternUnits", "userSpaceOnUse");
		self.defs.attr("x", &fmt_num(pat.bbox.x));
		self.defs.attr("y", &fmt_num(pat.bbox.y));
		self.defs.attr("width", &fmt_num(pat.x_step));
		self.defs.attr("height", &fmt_num(pat.y_step));
		if pat.matrix != Affine2::IDENTITY {
			self.defs.attr("patternTransform", &fmt_matrix(&pat.matrix));
		}
		self.defs.enter();
		if !inner_body.is_empty() {
			self.defs.raw_mut().push('\n');
			self.defs.raw_mut().push_str(&inner_body);
		}
		self.defs.end("pattern");
		id
	}

	fn define_shading_gradient(&mut self, shading: &Shading) -> Option<String> {
		match &shading.kind {
			ShadingKind::Axial { coords, .. } => {
				let id = self.alloc_id("grad");
				self.has_defs = true;
				let stops = sample_shading_stops(shading);
				self.defs.start("linearGradient");
				self.defs.attr("id", &id);
				self.defs.attr("gradientUnits", "userSpaceOnUse");
				self.defs.attr("x1", &fmt_num(coords[0]));
				self.defs.attr("y1", &fmt_num(coords[1]));
				self.defs.attr("x2", &fmt_num(coords[2]));
				self.defs.attr("y2", &fmt_num(coords[3]));
				self.defs.enter();
				for (offset, color) in stops {
					self.defs.start("stop");
					self
						.defs
						.attr("offset", &format!("{}%", fmt_num(offset * 100.0)));
					self.defs.attr("stop-color", &fmt_hex_rgb(color));
					if color.a() < 0.999 {
						self.defs.attr("stop-opacity", &fmt_num(color.a()));
					}
					self.defs.empty();
				}
				self.defs.end("linearGradient");
				Some(id)
			},
			ShadingKind::Radial { coords, .. } => {
				let id = self.alloc_id("grad");
				self.has_defs = true;
				let stops = sample_shading_stops(shading);
				self.defs.start("radialGradient");
				self.defs.attr("id", &id);
				self.defs.attr("gradientUnits", "userSpaceOnUse");
				self.defs.attr("fx", &fmt_num(coords[0]));
				self.defs.attr("fy", &fmt_num(coords[1]));
				self.defs.attr("fr", &fmt_num(coords[2]));
				self.defs.attr("cx", &fmt_num(coords[3]));
				self.defs.attr("cy", &fmt_num(coords[4]));
				self.defs.attr("r", &fmt_num(coords[5]));
				self.defs.enter();
				for (offset, color) in stops {
					self.defs.start("stop");
					self
						.defs
						.attr("offset", &format!("{}%", fmt_num(offset * 100.0)));
					self.defs.attr("stop-color", &fmt_hex_rgb(color));
					if color.a() < 0.999 {
						self.defs.attr("stop-opacity", &fmt_num(color.a()));
					}
					self.defs.empty();
				}
				self.defs.end("radialGradient");
				Some(id)
			},
			_ => None,
		}
	}

	fn resolve_paint_attr(&mut self, paint: &PdfPaint, alpha: f32, depth: usize) -> (String, f32) {
		match paint {
			PdfPaint::Solid(c) => (fmt_hex_rgb(*c), (c.a() * alpha).clamp(0.0, 1.0)),
			PdfPaint::Tiling(pat) => {
				let id = self.define_tiling_pattern(pat, depth);
				(format!("url(#{id})"), alpha.clamp(0.0, 1.0))
			},
			PdfPaint::Shading(sh) => match self.define_shading_gradient(sh) {
				Some(id) => (format!("url(#{id})"), alpha.clamp(0.0, 1.0)),
				None => ("#000000".to_owned(), alpha.clamp(0.0, 1.0)),
			},
		}
	}

	fn emit_path(
		&mut self,
		path: &Path,
		fill: Option<FillRule>,
		stroke: bool,
		ctm: Affine2,
		depth: usize,
	) {
		let mut d = String::new();
		path.write_d(3, &mut d);
		if d.is_empty() {
			return;
		}

		let fill_paint = self.state.fill_paint.clone();
		let stroke_paint = self.state.stroke_paint.clone();
		let fill_alpha = self.state.fill_alpha;
		let stroke_alpha = self.state.stroke_alpha;

		let fill_resolved = fill.map(|rule| {
			let (attr, op) = self.resolve_paint_attr(&fill_paint, fill_alpha, depth);
			(attr, op, rule)
		});
		let stroke_resolved =
			stroke.then(|| self.resolve_paint_attr(&stroke_paint, stroke_alpha, depth));

		self.body.start("path");
		self.body.attr("d", &d);
		if ctm != Affine2::IDENTITY {
			self.body.attr("transform", &fmt_matrix(&ctm));
		}

		if let Some((fill_str, opacity, rule)) = fill_resolved {
			self.body.attr("fill", &fill_str);
			if opacity < 0.999 {
				self.body.attr("fill-opacity", &fmt_num(opacity));
			}
			if rule == FillRule::EvenOdd {
				self.body.attr("fill-rule", "evenodd");
			}
		} else {
			self.body.attr("fill", "none");
		}

		if let Some((stroke_str, opacity)) = stroke_resolved {
			self.body.attr("stroke", &stroke_str);
			self
				.body
				.attr("stroke-width", &fmt_num(self.state.line_width));
			if opacity < 0.999 {
				self.body.attr("stroke-opacity", &fmt_num(opacity));
			}
			match self.state.line_cap {
				LineCap::Butt => {},
				LineCap::Round => self.body.attr("stroke-linecap", "round"),
				LineCap::Square => self.body.attr("stroke-linecap", "square"),
			}
			match self.state.line_join {
				LineJoin::Miter | LineJoin::MiterClip => {
					if (self.state.miter_limit - 4.0).abs() > 0.01 {
						self
							.body
							.attr("stroke-miterlimit", &fmt_num(self.state.miter_limit));
					}
				},
				LineJoin::Round => self.body.attr("stroke-linejoin", "round"),
				LineJoin::Bevel => self.body.attr("stroke-linejoin", "bevel"),
			}
			if !self.state.dash_array.is_empty() {
				let dash_str: String = self
					.state
					.dash_array
					.iter()
					.map(|v| fmt_num(*v))
					.collect::<Vec<_>>()
					.join(" ");
				self.body.attr("stroke-dasharray", &dash_str);
				if self.state.dash_phase.abs() > 1e-4 {
					self
						.body
						.attr("stroke-dashoffset", &fmt_num(self.state.dash_phase));
				}
			}
		}

		if let Some(bm) = blend_mode_css(self.state.blend_mode) {
			self.body.attr("style", &format!("mix-blend-mode:{bm}"));
		}
		self.body.empty();
	}

	fn emit_shading(&mut self, shading: &Shading) {
		let rect = shading.bbox.unwrap_or(self.view_box);
		if let Some(grad_id) = self.define_shading_gradient(shading) {
			self.body.start("rect");
			self.body.attr("x", &fmt_num(rect.x));
			self.body.attr("y", &fmt_num(rect.y));
			self.body.attr("width", &fmt_num(rect.w));
			self.body.attr("height", &fmt_num(rect.h));
			if self.state.ctm != Affine2::IDENTITY {
				self.body.attr("transform", &fmt_matrix(&self.state.ctm));
			}
			self.body.attr("fill", &format!("url(#{grad_id})"));
			if self.state.fill_alpha < 0.999 {
				self
					.body
					.attr("fill-opacity", &fmt_num(self.state.fill_alpha));
			}
			self.body.empty();
		} else if let Some(bg) = shading.background {
			self.body.start("rect");
			self.body.attr("x", &fmt_num(rect.x));
			self.body.attr("y", &fmt_num(rect.y));
			self.body.attr("width", &fmt_num(rect.w));
			self.body.attr("height", &fmt_num(rect.h));
			if self.state.ctm != Affine2::IDENTITY {
				self.body.attr("transform", &fmt_matrix(&self.state.ctm));
			}
			self.body.attr("fill", &fmt_hex_rgb(bg));
			self.body.empty();
		}
	}

	fn emit_image(&mut self, img: &PdfImage) {
		if img.width == 0 || img.height == 0 {
			return;
		}
		let rgba8 = pdf_image_to_rgba8(img, &self.state.fill_paint);
		let mut png_bytes = Vec::new();
		if encode_png(img.width, img.height, &rgba8, &mut png_bytes).is_err() {
			return;
		}
		let mut href = format!("data:{};base64,", aiden_filetype::mime::IMAGE_PNG);
		STANDARD.encode_string(&png_bytes, &mut href);

		// Map image (0..1, 0..1) y-down onto PDF unit square (0..1, 0..1) y-up.
		let img_matrix = self.state.ctm * Affine2::from_cols_array(&[1.0, 0.0, 0.0, -1.0, 0.0, 1.0]);
		self.body.start("image");
		self.body.attr("x", "0");
		self.body.attr("y", "0");
		self.body.attr("width", "1");
		self.body.attr("height", "1");
		self.body.attr("preserveAspectRatio", "none");
		self.body.attr("transform", &fmt_matrix(&img_matrix));
		if self.state.fill_alpha < 0.999 {
			self.body.attr("opacity", &fmt_num(self.state.fill_alpha));
		}
		self.body.attr("href", &href);
		self.body.empty();
	}

	fn emit_glyphs(&mut self, glyphs: &[PositionedGlyph], mode: TextRenderingMode, depth: usize) {
		if mode == TextRenderingMode::Invisible {
			return;
		}
		let fill = mode.fills().then_some(FillRule::NonZero);
		let stroke = mode.strokes();

		for glyph in glyphs {
			if let Some(outline) = &glyph.outline {
				let ctm = self.state.ctm * glyph.transform;
				self.emit_path(outline, fill, stroke, ctm, depth);
			} else if let Some(t3_ops) = &glyph.type3_ops {
				let saved = self.state.clone();
				self.state.ctm *= glyph.transform;
				self.state.open_groups = 0;
				self.emit_ops(t3_ops, depth + 1);
				while self.state.open_groups > 0 {
					self.body.end("g");
					self.state.open_groups -= 1;
				}
				self.state = saved;
			} else if !glyph.unicode.is_empty() && (fill.is_some() || stroke) {
				let fill_paint = self.state.fill_paint.clone();
				let stroke_paint = self.state.stroke_paint.clone();
				let fill_attr =
					fill.map(|_| self.resolve_paint_attr(&fill_paint, self.state.fill_alpha, depth));
				let stroke_attr = stroke
					.then(|| self.resolve_paint_attr(&stroke_paint, self.state.stroke_alpha, depth));

				let fs = glyph.font_size.abs().max(1.0);
				let inv_fs = 1.0 / fs;
				// Flip local Y so SVG <text> renders right-side-up inside PDF y-up
				// user space.
				let text_mat = self.state.ctm
					* glyph.transform
					* Affine2::from_cols_array(&[inv_fs, 0.0, 0.0, -inv_fs, 0.0, 0.0]);

				self.body.start("text");
				self.body.attr("transform", &fmt_matrix(&text_mat));
				self.body.attr("font-size", &fmt_num(fs));
				self.body.attr("font-family", match glyph.fallback.family {
					FallbackFamily::Sans => "sans-serif",
					FallbackFamily::Serif => "serif",
					FallbackFamily::Mono => "monospace",
					FallbackFamily::Symbol | FallbackFamily::Dingbats => "sans-serif",
				});
				if glyph.fallback.bold {
					self.body.attr("font-weight", "bold");
				}
				if glyph.fallback.italic {
					self.body.attr("font-style", "italic");
				}
				if let Some((f_str, f_op)) = fill_attr {
					self.body.attr("fill", &f_str);
					if f_op < 0.999 {
						self.body.attr("fill-opacity", &fmt_num(f_op));
					}
				} else {
					self.body.attr("fill", "none");
				}
				if let Some((s_str, s_op)) = stroke_attr {
					self.body.attr("stroke", &s_str);
					self
						.body
						.attr("stroke-width", &fmt_num(self.state.line_width));
					if s_op < 0.999 {
						self.body.attr("stroke-opacity", &fmt_num(s_op));
					}
				}
				self.body.enter();
				self.body.text(&glyph.unicode);
				self.body.end("text");
			}
		}
	}
}

fn sample_shading_stops(shading: &Shading) -> Vec<(f32, Rgba)> {
	match &shading.kind {
		ShadingKind::Axial { stops, .. } | ShadingKind::Radial { stops, .. } => stops.clone(),
		ShadingKind::Function { function, color_space, .. } => {
			const SAMPLES: usize = 16;
			(0..=SAMPLES)
				.map(|i| {
					let t = i as f32 / SAMPLES as f32;
					let out = function.eval(&[t, 0.5]);
					(t, color_space.to_rgba(&out))
				})
				.collect()
		},
		ShadingKind::Mesh { vertices, .. } => {
			if let (Some(first), Some(last)) = (vertices.first(), vertices.last()) {
				vec![(0.0, first.color), (1.0, last.color)]
			} else {
				Vec::new()
			}
		},
	}
}

fn pdf_image_to_rgba8(img: &PdfImage, fill_paint: &PdfPaint) -> Vec<Rgba8> {
	let count = (img.width as usize).saturating_mul(img.height as usize);
	let mut out = Vec::with_capacity(count);
	if img.is_mask {
		let tint = match fill_paint {
			PdfPaint::Solid(c) => c.to_rgba8(),
			_ => Rgba8::new(0, 0, 0, 255),
		};
		for &alpha in img.pixels.iter().take(count) {
			out.push(Rgba8::new(tint.0[0], tint.0[1], tint.0[2], alpha));
		}
	} else {
		for chunk in img.pixels.as_chunks::<4>().0.iter().take(count) {
			let premul = PremulRgba8([chunk[0], chunk[1], chunk[2], chunk[3]]);
			let straight = aiden_color::PremulRgba::from(premul)
				.unpremultiply()
				.to_rgba8();
			out.push(straight);
		}
	}
	out.resize(count, Rgba8::new(0, 0, 0, 0));
	out
}

fn fmt_num(v: f32) -> String {
	if !v.is_finite() {
		return "0".to_owned();
	}
	let rounded = (v * 1000.0).round() / 1000.0;
	if rounded == 0.0 {
		return "0".to_owned();
	}
	let mut s = String::new();
	let _ = write!(&mut s, "{rounded:.3}");
	if s.contains('.') {
		while s.ends_with('0') {
			s.pop();
		}
		if s.ends_with('.') {
			s.pop();
		}
	}
	s
}

fn fmt_matrix(m: &Affine2) -> String {
	let [a, b, c, d, e, f] = m.to_cols_array();
	format!(
		"matrix({} {} {} {} {} {})",
		fmt_num(a),
		fmt_num(b),
		fmt_num(c),
		fmt_num(d),
		fmt_num(e),
		fmt_num(f)
	)
}

fn fmt_hex_rgb(c: Rgba) -> String {
	let Rgba8([r, g, b, _]) = c.to_rgba8();
	format!("#{r:02x}{g:02x}{b:02x}")
}

const fn blend_mode_css(mode: PdfBlendMode) -> Option<&'static str> {
	match mode {
		PdfBlendMode::Normal => None,
		PdfBlendMode::Multiply => Some("multiply"),
		PdfBlendMode::Screen => Some("screen"),
		PdfBlendMode::Overlay => Some("overlay"),
		PdfBlendMode::Darken => Some("darken"),
		PdfBlendMode::Lighten => Some("lighten"),
		PdfBlendMode::ColorDodge => Some("color-dodge"),
		PdfBlendMode::ColorBurn => Some("color-burn"),
		PdfBlendMode::HardLight => Some("hard-light"),
		PdfBlendMode::SoftLight => Some("soft-light"),
		PdfBlendMode::Difference => Some("difference"),
		PdfBlendMode::Exclusion => Some("exclusion"),
		PdfBlendMode::Hue => Some("hue"),
		PdfBlendMode::Saturation => Some("saturation"),
		PdfBlendMode::Color => Some("color"),
		PdfBlendMode::Luminosity => Some("luminosity"),
	}
}
