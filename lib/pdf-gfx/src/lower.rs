//! Lowering of compiled PDF [`OperatorList`]s and [`Annotation`]s into an
//! immutable retained command list, and emission into a [`aiden_gfx::Scene`].

use std::sync::Arc;

use aiden_color::Rgba;
use aiden_gfx::{
	AlphaInterpolation, BackdropScope, BlendMode, DeferredRaster, Gradient, GradientColorSpace,
	GradientGeometry, Layer, Mesh, MeshVertex, Paint, PreparedStroke, Radii, Scene, Spread, Stop,
	prepare_stroke, stretch,
};
use aiden_hash::HashSet;
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_path::{FillRule, LineCap, LineJoin, Path, PathBuilder, StrokeStyle};
use aiden_pdf::{
	Annotation, AnnotationType, Op, OperatorList, PageViewport, PdfBlendMode, PdfImage, PdfPaint,
	PositionedGlyph, Shading, ShadingKind, SoftMask, TextRenderingMode, TilingPattern,
};
use aiden_svg_gfx::emit;

use crate::{deferred::DeferredPdfImage, fonts::PdfFonts};

/// Maximum recursion depth for nested groups, soft masks, patterns, and Type 3
/// glyphs.
const MAX_LOWER_DEPTH: usize = 16;

/// Maximum graphics state stack depth (`q`/`Q` + groups).
const MAX_STATE_STACK: usize = 256;

/// Hard cap on tiles emitted for a single tiling pattern fill/stroke to prevent
/// `DoS`.
const MAX_PATTERN_TILES: usize = 4_096;

/// Unit-square vertical flip mapping PDF image space (`(0,1)` = top-left,
/// `(0,0)` = bottom-left) to [`DeferredRaster`] space (`(0,0)` = top-left,
/// `(0,1)` = bottom-left).
const IMAGE_UNIT_FLIP: Affine2 = Affine2::from_cols_array(&[1.0, 0.0, 0.0, -1.0, 0.0, 1.0]);

/// Result of lowering a PDF page into retained drawing commands.
#[derive(Debug)]
pub struct LoweredPage {
	pub cmds:              Vec<DrawCmd>,
	pub isolates_backdrop: bool,
	pub memory_bytes:      usize,
}

/// An immutable retained drawing command in page viewport space (`[0..width,
/// 0..height]`).
#[derive(Debug)]
pub enum DrawCmd {
	FillPath {
		path:      Path,
		rule:      FillRule,
		transform: Affine2,
		paint:     Paint,
	},
	StrokePath {
		path:      Path,
		stroke:    PreparedStroke,
		transform: Affine2,
		paint:     Paint,
	},
	DeferredImage {
		image:     Arc<DeferredPdfImage>,
		transform: Affine2,
	},
	PushPathClip {
		path:      Path,
		rule:      FillRule,
		transform: Affine2,
	},
	PushRectClip {
		rect:      Rect,
		transform: Affine2,
	},
	PopClip,
	PushLayer {
		bounds:  Rect,
		opacity: f32,
		blend:   BlendMode,
	},
	PopLayer,
	ApplyMask {
		bounds:     Rect,
		luminosity: bool,
		backdrop:   Option<Rgba>,
		bbox:       Option<(Rect, Affine2)>,
		cmds:       Arc<[Self]>,
	},
	TilingFill {
		bounds:          Rect,
		opacity:         f32,
		blend:           BlendMode,
		bbox:            Rect,
		pat_to_viewport: Affine2,
		x_step:          f32,
		y_step:          f32,
		tile_range:      [i32; 4],
		tile_cmds:       Arc<[Self]>,
		coverage:        TilingCoverage,
	},
}

/// Coverage silhouette used to mask a [`DrawCmd::TilingFill`].
#[derive(Debug)]
pub enum TilingCoverage {
	Fill { path: Path, rule: FillRule, transform: Affine2 },
	Stroke { path: Path, stroke: PreparedStroke, transform: Affine2 },
	MaskImage { image: Arc<DeferredPdfImage>, transform: Affine2 },
}

/// Lowers a compiled page [`OperatorList`] and its [`Annotation`]s into a
/// [`LoweredPage`].
pub fn lower_page(
	ops: &OperatorList,
	annotations: &[Annotation],
	viewport: PageViewport,
	fonts: Option<&PdfFonts>,
) -> LoweredPage {
	let _span =
		tracing::debug_span!("pdf_lower_page", ops = ops.len(), annotations = annotations.len())
			.entered();

	let page_rect = Rect::from_origin_size(Vec2::ZERO, Size::new(viewport.width, viewport.height));
	let mut lowerer = Lowerer::new(viewport.transform, page_rect, fonts, None);
	lowerer.lower_ops(ops, 0);
	lowerer.finish_unbalanced();

	// Emit visible annotations on top of page content, each starting from a
	// fresh state.
	for annot in annotations {
		if annot.hidden {
			continue;
		}
		if let Some(ap_ops) = &annot.appearance {
			lowerer.reset_state();
			lowerer.lower_ops(ap_ops, 0);
			lowerer.finish_unbalanced();
		} else {
			lowerer.lower_synthetic_annotation(annot);
		}
	}

	let isolates_backdrop = lowerer.has_blend;
	let mut cmds = lowerer.cmds;
	cmds.shrink_to_fit();
	let memory_bytes = estimate_cmds_bytes(&cmds);
	LoweredPage { cmds, isolates_backdrop, memory_bytes }
}

/// Emits a slice of retained [`DrawCmd`]s into `scene` under `base_transform`
/// (mapping viewport space to scene space).
pub fn emit_cmds(cmds: &[DrawCmd], scene: &mut Scene, base_transform: Affine2) {
	for cmd in cmds {
		match cmd {
			DrawCmd::FillPath { path, rule, transform, paint } => {
				scene.fill_path(path, *rule, base_transform * *transform, paint);
			},
			DrawCmd::StrokePath { path, stroke, transform, paint } => {
				scene.stroke_prepared(path, stroke, base_transform * *transform, paint);
			},
			DrawCmd::DeferredImage { image, transform } => {
				let source: Arc<dyn DeferredRaster> = Arc::clone(image) as Arc<dyn DeferredRaster>;
				scene.deferred(&source, base_transform * *transform);
			},
			DrawCmd::PushPathClip { path, rule, transform } => {
				scene.push_path_clip(path, *rule, base_transform * *transform);
			},
			DrawCmd::PushRectClip { rect, transform } => {
				emit::push_rect_clip(scene, *rect, base_transform * *transform);
			},
			DrawCmd::PopClip => {
				scene.pop_clip();
			},
			DrawCmd::PushLayer { bounds, opacity, blend } => {
				let mut layer = Layer::new(bounds.transform(&base_transform));
				layer.opacity = *opacity;
				layer.blend = *blend;
				layer.backdrop_scope = BackdropScope::Isolate;
				scene.push_layer(layer);
			},
			DrawCmd::PopLayer => {
				scene.pop_layer();
			},
			DrawCmd::ApplyMask { bounds, luminosity, backdrop, bbox, cmds } => {
				let mask_bounds = bounds.transform(&base_transform);
				emit::with_mask(scene, mask_bounds, *luminosity, |scene| {
					if *luminosity && let Some(bc) = backdrop {
						scene.fill(mask_bounds, Radii::ZERO, &Paint::Solid(*bc));
					}
					if let Some((rect, xform)) = bbox {
						emit::push_rect_clip(scene, *rect, base_transform * *xform);
					}
					emit_cmds(cmds, scene, base_transform);
					if bbox.is_some() {
						scene.pop_clip();
					}
				});
			},
			DrawCmd::TilingFill {
				bounds,
				opacity,
				blend,
				bbox,
				pat_to_viewport,
				x_step,
				y_step,
				tile_range: [ix0, iy0, ix1, iy1],
				tile_cmds,
				coverage,
			} => {
				let layer_bounds = bounds.transform(&base_transform);
				if layer_bounds.is_empty() {
					continue;
				}
				let mut layer = Layer::new(layer_bounds);
				layer.opacity = *opacity;
				layer.blend = *blend;
				scene.push_layer(layer);

				let pat_to_scene = base_transform * *pat_to_viewport;
				for iy in *iy0..=*iy1 {
					let ty = iy as f32 * *y_step;
					for ix in *ix0..=*ix1 {
						let tx = ix as f32 * *x_step;
						let cell_to_scene = pat_to_scene * Affine2::from_translation(Vec2::new(tx, ty));
						emit::push_rect_clip(scene, *bbox, cell_to_scene);
						emit_cmds(tile_cmds, scene, cell_to_scene);
						scene.pop_clip();
					}
				}

				emit::with_mask(scene, layer_bounds, false, |scene| {
					let white = Paint::Solid(Rgba::WHITE);
					match coverage {
						TilingCoverage::Fill { path, rule, transform } => {
							scene.fill_path(path, *rule, base_transform * *transform, &white);
						},
						TilingCoverage::Stroke { path, stroke, transform } => {
							scene.stroke_prepared(path, stroke, base_transform * *transform, &white);
						},
						TilingCoverage::MaskImage { image, transform } => {
							let source: Arc<dyn DeferredRaster> =
								Arc::clone(image) as Arc<dyn DeferredRaster>;
							scene.deferred(&source, base_transform * *transform);
						},
					}
				});

				scene.pop_layer();
			},
		}
	}
}

/// Pre-lowered soft mask ready to be applied via [`DrawCmd::ApplyMask`].
#[derive(Clone, Debug)]
struct LoweredSoftMask {
	luminosity: bool,
	backdrop:   Option<Rgba>,
	bbox:       Option<(Rect, Affine2)>,
	cmds:       Arc<[DrawCmd]>,
}

/// Active graphics state tracked while lowering an [`OperatorList`].
#[derive(Clone)]
struct LowerState {
	ctm:          Affine2,
	line_width:   f32,
	line_cap:     LineCap,
	line_join:    LineJoin,
	miter_limit:  f32,
	dash_array:   Arc<[f32]>,
	dash_phase:   f32,
	fill_alpha:   f32,
	stroke_alpha: f32,
	blend_mode:   PdfBlendMode,
	fill_paint:   PdfPaint,
	stroke_paint: PdfPaint,
	soft_mask:    Option<Arc<LoweredSoftMask>>,
	/// Number of clips pushed since the enclosing `Save` or `BeginGroup`.
	clips_pushed: usize,
	/// Whether the enclosing `BeginGroup` pushed a compositing `Layer`.
	group_layer:  bool,
	/// Soft mask deferred until the enclosing `BeginGroup` closes its `Layer`.
	group_mask:   Option<(Rect, Arc<LoweredSoftMask>)>,
}

impl LowerState {
	fn initial(override_color: Option<Rgba>) -> Self {
		let solid = PdfPaint::Solid(override_color.unwrap_or(Rgba::BLACK));
		Self {
			ctm:          Affine2::IDENTITY,
			line_width:   1.0,
			line_cap:     LineCap::Butt,
			line_join:    LineJoin::Miter,
			miter_limit:  10.0,
			dash_array:   Arc::from([]),
			dash_phase:   0.0,
			fill_alpha:   1.0,
			stroke_alpha: 1.0,
			blend_mode:   PdfBlendMode::Normal,
			fill_paint:   solid.clone(),
			stroke_paint: solid,
			soft_mask:    None,
			clips_pushed: 0,
			group_layer:  false,
			group_mask:   None,
		}
	}
}

/// Stateful compiler lowering PDF [`OperatorList`]s into [`DrawCmd`]s.
struct Lowerer<'a> {
	/// Transform mapping initial page (or tile/mask) space to target viewport
	/// space.
	base_to_vp:     Affine2,
	/// Target viewport bounds (used to bound layers and unbounded shadings).
	page_bounds:    Rect,
	fonts:          Option<&'a PdfFonts>,
	/// Replacement color for uncolored (`PaintType` 2) tiling pattern cells.
	override_color: Option<Rgba>,
	state:          LowerState,
	stack:          Vec<LowerState>,
	cmds:           Vec<DrawCmd>,
	has_blend:      bool,
}

impl<'a> Lowerer<'a> {
	fn new(
		base_to_vp: Affine2,
		page_bounds: Rect,
		fonts: Option<&'a PdfFonts>,
		override_color: Option<Rgba>,
	) -> Self {
		Self {
			base_to_vp,
			page_bounds,
			fonts,
			override_color,
			state: LowerState::initial(override_color),
			stack: Vec::new(),
			cmds: Vec::new(),
			has_blend: false,
		}
	}

	fn reset_state(&mut self) {
		self.finish_unbalanced();
		self.state = LowerState::initial(self.override_color);
	}

	fn finish_unbalanced(&mut self) {
		self.pop_state_clips_and_group();
		while let Some(prev) = self.stack.pop() {
			self.state = prev;
			self.pop_state_clips_and_group();
		}
	}

	fn pop_state_clips_and_group(&mut self) {
		for _ in 0..self.state.clips_pushed {
			self.cmds.push(DrawCmd::PopClip);
		}
		self.state.clips_pushed = 0;
		if let Some((bounds, mask)) = self.state.group_mask.take() {
			self.push_soft_mask_cmd(bounds, &mask);
		}
		if self.state.group_layer {
			self.cmds.push(DrawCmd::PopLayer);
			self.state.group_layer = false;
		}
	}

	fn user_to_vp(&self) -> Affine2 {
		self.base_to_vp * self.state.ctm
	}

	fn lower_ops(&mut self, ops: &OperatorList, depth: usize) {
		if depth > MAX_LOWER_DEPTH {
			return;
		}
		for op in &ops.ops {
			match op {
				Op::Save => {
					if self.stack.len() < MAX_STATE_STACK {
						let mut saved = self.state.clone();
						saved.clips_pushed = 0;
						saved.group_layer = false;
						saved.group_mask = None;
						self.stack.push(self.state.clone());
						self.state = saved;
					}
				},
				Op::Restore => {
					self.pop_state_clips_and_group();
					if let Some(prev) = self.stack.pop() {
						self.state = prev;
					}
				},
				Op::Transform(m) => {
					self.state.ctm *= *m;
				},
				Op::SetLineWidth(w) => {
					self.state.line_width = (*w).max(0.0);
				},
				Op::SetLineCap(cap) => {
					self.state.line_cap = *cap;
				},
				Op::SetLineJoin(join) => {
					self.state.line_join = *join;
				},
				Op::SetMiterLimit(limit) => {
					self.state.miter_limit = (*limit).max(1.0);
				},
				Op::SetDash { array, phase } => {
					self.state.dash_array = Arc::clone(array);
					self.state.dash_phase = *phase;
				},
				Op::SetFillAlpha(a) => {
					self.state.fill_alpha = a.clamp(0.0, 1.0);
				},
				Op::SetStrokeAlpha(a) => {
					self.state.stroke_alpha = a.clamp(0.0, 1.0);
				},
				Op::SetBlendMode(bm) => {
					self.state.blend_mode = *bm;
					if *bm != PdfBlendMode::Normal {
						self.has_blend = true;
					}
				},
				Op::SetSoftMask(smask) => {
					self.state.soft_mask = smask
						.as_deref()
						.and_then(|sm| self.lower_soft_mask(sm, depth));
				},
				Op::SetFillPaint(paint) => {
					if self.override_color.is_none() {
						self.state.fill_paint = paint.clone();
					}
				},
				Op::SetStrokePaint(paint) => {
					if self.override_color.is_none() {
						self.state.stroke_paint = paint.clone();
					}
				},
				Op::ClipPath { path, rule } => {
					self.cmds.push(DrawCmd::PushPathClip {
						path:      path.clone(),
						rule:      *rule,
						transform: self.user_to_vp(),
					});
					self.state.clips_pushed += 1;
				},
				Op::DrawPath { path, fill, stroke } => {
					if let Some(rule) = *fill {
						self.lower_path_fill(path, rule, depth);
					}
					if *stroke {
						self.lower_path_stroke(path, depth);
					}
				},
				Op::Shading(shading) => {
					self.lower_shading_op(shading);
				},
				Op::Image(img) => {
					self.lower_image(img, depth);
				},
				Op::BeginGroup { bbox, matrix, isolated, knockout } => {
					if self.stack.len() >= MAX_STATE_STACK {
						continue;
					}
					let saved_outer = self.state.clone();
					let blend = map_blend_mode(self.state.blend_mode);
					let opacity = self.state.fill_alpha;
					let outer_mask = self.state.soft_mask.clone();

					let child_ctm = self.state.ctm * *matrix;
					let child_to_vp = self.base_to_vp * child_ctm;
					let group_bounds = bbox.map_or(self.page_bounds, |r| {
						clamp_to_page(r.transform(&child_to_vp), self.page_bounds)
					});

					let needs_layer = *isolated
						|| *knockout
						|| blend != BlendMode::Normal
						|| opacity < 1.0
						|| outer_mask.is_some();

					let mut child = self.state.clone();
					child.ctm = child_ctm;
					child.clips_pushed = 0;
					child.group_layer = false;
					child.group_mask = None;

					if needs_layer && !group_bounds.is_empty() {
						if blend != BlendMode::Normal {
							self.has_blend = true;
						}
						self
							.cmds
							.push(DrawCmd::PushLayer { bounds: group_bounds, opacity, blend });
						child.group_layer = true;
						child.group_mask = outer_mask.map(|m| (group_bounds, m));
						// Reset outer group compositing state so children do not
						// double-apply it.
						child.fill_alpha = 1.0;
						child.stroke_alpha = 1.0;
						child.blend_mode = PdfBlendMode::Normal;
						child.soft_mask = None;
					}

					if let Some(rect) = bbox {
						self
							.cmds
							.push(DrawCmd::PushRectClip { rect: *rect, transform: child_to_vp });
						child.clips_pushed += 1;
					}

					self.stack.push(saved_outer);
					self.state = child;
				},
				Op::EndGroup => {
					self.pop_state_clips_and_group();
					if let Some(prev) = self.stack.pop() {
						self.state = prev;
					}
				},
				Op::ShowGlyphs { glyphs, mode } => {
					self.lower_glyphs(glyphs, *mode, depth);
				},
				Op::BeginMarkedContent(_) | Op::EndMarkedContent => {},
			}
		}
	}

	fn lower_soft_mask(&self, smask: &SoftMask, depth: usize) -> Option<Arc<LoweredSoftMask>> {
		if depth >= MAX_LOWER_DEPTH {
			return None;
		}
		let smask_to_vp = self.user_to_vp();
		let mut sub = Lowerer::new(smask_to_vp, self.page_bounds, self.fonts, None);
		sub.lower_ops(&smask.ops, depth + 1);
		sub.finish_unbalanced();

		let bbox = (!smask.bbox.is_empty()).then_some((smask.bbox, smask_to_vp));
		Some(Arc::new(LoweredSoftMask {
			luminosity: smask.luminosity,
			backdrop: smask.backdrop,
			bbox,
			cmds: Arc::from(sub.cmds),
		}))
	}

	fn push_soft_mask_cmd(&mut self, bounds: Rect, mask: &LoweredSoftMask) {
		self.cmds.push(DrawCmd::ApplyMask {
			bounds,
			luminosity: mask.luminosity,
			backdrop: mask.backdrop,
			bbox: mask.bbox,
			cmds: Arc::clone(&mask.cmds),
		});
	}

	fn build_stroke_style(&self, transform: Affine2) -> StrokeStyle {
		let width = if self.state.line_width > 0.0 && self.state.line_width.is_finite() {
			self.state.line_width
		} else {
			// PDF line width 0 = thinnest device hairline (~0.5 pt in viewport
			// space).
			let scale = stretch(transform).max(1e-4);
			(0.5 / scale).max(1e-4)
		};

		let dash = normalize_dash(&self.state.dash_array, self.state.dash_phase);

		StrokeStyle {
			width,
			cap: self.state.line_cap,
			join: self.state.line_join,
			miter_limit: self.state.miter_limit,
			dash,
		}
	}

	fn lower_path_fill(&mut self, path: &Path, rule: FillRule, depth: usize) {
		let alpha = self.state.fill_alpha;
		if alpha <= 0.0 {
			return;
		}
		let transform = self.user_to_vp();
		let vp_bounds = clamp_to_page(path.bounds().transform(&transform), self.page_bounds);
		if vp_bounds.is_empty() {
			return;
		}

		let paint = self.state.fill_paint.clone();
		let blend = map_blend_mode(self.state.blend_mode);
		let soft_mask = self.state.soft_mask.clone();

		match paint {
			PdfPaint::Solid(color) => {
				let c = color.fade(alpha);
				if c.a() <= 0.0 {
					return;
				}
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					this.cmds.push(DrawCmd::FillPath {
						path: path.clone(),
						rule,
						transform,
						paint: Paint::Solid(c),
					});
				});
			},
			PdfPaint::Shading(shading) => {
				self.lower_shading_on_path(
					&shading,
					path,
					Some(rule),
					None,
					transform,
					vp_bounds,
					alpha,
					blend,
					soft_mask.as_deref(),
				);
			},
			PdfPaint::Tiling(pattern) => {
				self.lower_tiling_pattern(
					&pattern,
					vp_bounds,
					alpha,
					blend,
					soft_mask.as_deref(),
					TilingCoverage::Fill { path: path.clone(), rule, transform },
					depth,
				);
			},
		}
	}

	fn lower_path_stroke(&mut self, path: &Path, depth: usize) {
		let alpha = self.state.stroke_alpha;
		if alpha <= 0.0 {
			return;
		}
		let transform = self.user_to_vp();
		let style = self.build_stroke_style(transform);
		let prepared = prepare_stroke(path, &style);
		let local_bounds = prepared.bounds(path);
		let vp_bounds = clamp_to_page(local_bounds.transform(&transform), self.page_bounds);
		if vp_bounds.is_empty() {
			return;
		}

		let paint = self.state.stroke_paint.clone();
		let blend = map_blend_mode(self.state.blend_mode);
		let soft_mask = self.state.soft_mask.clone();

		match paint {
			PdfPaint::Solid(color) => {
				let c = color.fade(alpha);
				if c.a() <= 0.0 {
					return;
				}
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					this.cmds.push(DrawCmd::StrokePath {
						path: path.clone(),
						stroke: prepared,
						transform,
						paint: Paint::Solid(c),
					});
				});
			},
			PdfPaint::Shading(shading) => {
				self.lower_shading_on_path(
					&shading,
					path,
					None,
					Some(prepared),
					transform,
					vp_bounds,
					alpha,
					blend,
					soft_mask.as_deref(),
				);
			},
			PdfPaint::Tiling(pattern) => {
				self.lower_tiling_pattern(
					&pattern,
					vp_bounds,
					alpha,
					blend,
					soft_mask.as_deref(),
					TilingCoverage::Stroke { path: path.clone(), stroke: prepared, transform },
					depth,
				);
			},
		}
	}

	/// Lowers a direct `sh` shading operator covering `shading.bbox` or the page
	/// viewport.
	fn lower_shading_op(&mut self, shading: &Shading) {
		let alpha = self.state.fill_alpha;
		if alpha <= 0.0 {
			return;
		}
		let blend = map_blend_mode(self.state.blend_mode);
		let soft_mask = self.state.soft_mask.clone();

		let shading_to_vp = self.user_to_vp() * shading.matrix;
		let vp_bounds = shading.bbox.map_or(self.page_bounds, |b| {
			clamp_to_page(b.transform(&shading_to_vp), self.page_bounds)
		});
		if vp_bounds.is_empty() {
			return;
		}

		let cover_rect = if let Some(bbox) = shading.bbox {
			bbox
		} else {
			let inv = shading_to_vp.inverse();
			if inv.is_finite() {
				self.page_bounds.transform(&inv).outset(1.0)
			} else {
				return;
			}
		};
		let Some(cover_path) = PathBuilder::from_rect(cover_rect) else {
			return;
		};

		match &shading.kind {
			ShadingKind::Axial { .. } | ShadingKind::Radial { .. } => {
				let Some(paint) = build_gradient_paint(&shading.kind, Affine2::IDENTITY, alpha) else {
					return;
				};
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					this.cmds.push(DrawCmd::FillPath {
						path: cover_path,
						rule: FillRule::NonZero,
						transform: shading_to_vp,
						paint,
					});
				});
			},
			ShadingKind::Mesh { vertices, triangles } => {
				let Some(paint) = build_mesh_paint(vertices, triangles, shading_to_vp, alpha) else {
					return;
				};
				let Some(vp_path) = PathBuilder::from_rect(vp_bounds) else {
					return;
				};
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					if let Some(bbox) = shading.bbox {
						this
							.cmds
							.push(DrawCmd::PushRectClip { rect: bbox, transform: shading_to_vp });
					}
					this.cmds.push(DrawCmd::FillPath {
						path: vp_path,
						rule: FillRule::NonZero,
						transform: Affine2::IDENTITY,
						paint,
					});
					if shading.bbox.is_some() {
						this.cmds.push(DrawCmd::PopClip);
					}
				});
			},
			ShadingKind::Function { domain, matrix, function, color_space } => {
				let Some(image) =
					DeferredPdfImage::from_function_shading(*domain, function, color_space, alpha)
				else {
					return;
				};
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					if let Some(bbox) = shading.bbox {
						this
							.cmds
							.push(DrawCmd::PushRectClip { rect: bbox, transform: shading_to_vp });
					}
					this
						.cmds
						.push(DrawCmd::DeferredImage { image, transform: shading_to_vp * *matrix });
					if shading.bbox.is_some() {
						this.cmds.push(DrawCmd::PopClip);
					}
				});
			},
		}
	}

	/// Lowers a Type 2 shading pattern paint filling or stroking a path.
	#[expect(
		clippy::too_many_arguments,
		reason = "shading paint lowering carries full path context"
	)]
	fn lower_shading_on_path(
		&mut self,
		shading: &Shading,
		path: &Path,
		fill_rule: Option<FillRule>,
		stroke: Option<PreparedStroke>,
		path_to_vp: Affine2,
		vp_bounds: Rect,
		alpha: f32,
		blend: BlendMode,
		soft_mask: Option<&LoweredSoftMask>,
	) {
		// Pattern space maps to initial page space via `shading.matrix`, so into
		// path-local space via `ctm.inverse() * shading.matrix`.
		let ctm_inv = self.state.ctm.inverse();
		let shading_to_local = if ctm_inv.is_finite() {
			ctm_inv * shading.matrix
		} else {
			shading.matrix
		};
		let shading_to_vp = self.base_to_vp * shading.matrix;

		self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask, |this| {
			// Type 2 shading patterns honor `/Background` beneath the shading
			// inside the path.
			if let Some(bg) = shading.background {
				let bg = bg.fade(alpha);
				if bg.a() > 0.0 {
					let bg_paint = Paint::Solid(bg);
					if let Some(rule) = fill_rule {
						this.cmds.push(DrawCmd::FillPath {
							path: path.clone(),
							rule,
							transform: path_to_vp,
							paint: bg_paint,
						});
					} else if let Some(ref prepared) = stroke {
						this.cmds.push(DrawCmd::StrokePath {
							path:      path.clone(),
							stroke:    prepared.clone(),
							transform: path_to_vp,
							paint:     bg_paint,
						});
					}
				}
			}

			if let Some(bbox) = shading.bbox {
				this
					.cmds
					.push(DrawCmd::PushRectClip { rect: bbox, transform: shading_to_vp });
			}

			match &shading.kind {
				ShadingKind::Axial { .. } | ShadingKind::Radial { .. } => {
					if let Some(paint) = build_gradient_paint(&shading.kind, shading_to_local, alpha) {
						if let Some(rule) = fill_rule {
							this.cmds.push(DrawCmd::FillPath {
								path: path.clone(),
								rule,
								transform: path_to_vp,
								paint,
							});
						} else if let Some(prepared) = stroke {
							this.cmds.push(DrawCmd::StrokePath {
								path: path.clone(),
								stroke: prepared,
								transform: path_to_vp,
								paint,
							});
						}
					}
				},
				ShadingKind::Mesh { vertices, triangles } => {
					if let Some(paint) = build_mesh_paint(vertices, triangles, shading_to_vp, alpha) {
						if let Some(rule) = fill_rule {
							if let Some(vp_path) = path.transformed(&path_to_vp) {
								this.cmds.push(DrawCmd::FillPath {
									path: vp_path,
									rule,
									transform: Affine2::IDENTITY,
									paint,
								});
							}
						} else if let Some(prepared) = stroke
							&& let Some(vp_rect_path) = PathBuilder::from_rect(vp_bounds)
						{
							// Mask viewport-space mesh with stroked silhouette.
							this.cmds.push(DrawCmd::PushLayer {
								bounds:  vp_bounds,
								opacity: 1.0,
								blend:   BlendMode::Normal,
							});
							this.cmds.push(DrawCmd::FillPath {
								path: vp_rect_path,
								rule: FillRule::NonZero,
								transform: Affine2::IDENTITY,
								paint,
							});
							this.cmds.push(DrawCmd::ApplyMask {
								bounds:     vp_bounds,
								luminosity: false,
								backdrop:   None,
								bbox:       None,
								cmds:       Arc::from([DrawCmd::StrokePath {
									path:      path.clone(),
									stroke:    prepared,
									transform: path_to_vp,
									paint:     Paint::Solid(Rgba::WHITE),
								}]),
							});
							this.cmds.push(DrawCmd::PopLayer);
						}
					}
				},
				ShadingKind::Function { domain, matrix, function, color_space } => {
					if let Some(image) =
						DeferredPdfImage::from_function_shading(*domain, function, color_space, alpha)
					{
						if let Some(rule) = fill_rule {
							this.cmds.push(DrawCmd::PushPathClip {
								path: path.clone(),
								rule,
								transform: path_to_vp,
							});
							this
								.cmds
								.push(DrawCmd::DeferredImage { image, transform: shading_to_vp * *matrix });
							this.cmds.push(DrawCmd::PopClip);
						} else if let Some(prepared) = stroke {
							this.cmds.push(DrawCmd::PushLayer {
								bounds:  vp_bounds,
								opacity: 1.0,
								blend:   BlendMode::Normal,
							});
							this
								.cmds
								.push(DrawCmd::DeferredImage { image, transform: shading_to_vp * *matrix });
							this.cmds.push(DrawCmd::ApplyMask {
								bounds:     vp_bounds,
								luminosity: false,
								backdrop:   None,
								bbox:       None,
								cmds:       Arc::from([DrawCmd::StrokePath {
									path:      path.clone(),
									stroke:    prepared,
									transform: path_to_vp,
									paint:     Paint::Solid(Rgba::WHITE),
								}]),
							});
							this.cmds.push(DrawCmd::PopLayer);
						}
					}
				},
			}

			if shading.bbox.is_some() {
				this.cmds.push(DrawCmd::PopClip);
			}
		});
	}

	/// Lowers a Type 1 tiling pattern filling or stroking `coverage`.
	#[expect(
		clippy::too_many_arguments,
		reason = "tiling pattern emission requires pattern and coverage"
	)]
	fn lower_tiling_pattern(
		&mut self,
		pattern: &TilingPattern,
		vp_bounds: Rect,
		alpha: f32,
		blend: BlendMode,
		soft_mask: Option<&LoweredSoftMask>,
		coverage: TilingCoverage,
		depth: usize,
	) {
		if depth >= MAX_LOWER_DEPTH || pattern.bbox.is_empty() {
			return;
		}
		let x_step = pattern.x_step.abs();
		let y_step = pattern.y_step.abs();
		if !(x_step.is_finite() && y_step.is_finite() && x_step > 1e-4 && y_step > 1e-4) {
			return;
		}

		// Pattern matrix maps pattern space to initial page space.
		let pat_to_viewport = self.base_to_vp * pattern.matrix;
		let vp_to_pat = pat_to_viewport.inverse();
		if !vp_to_pat.is_finite() {
			return;
		}

		let cov_pat = vp_bounds.transform(&vp_to_pat);
		if cov_pat.is_empty() {
			return;
		}

		let ix0 = ((cov_pat.x - pattern.bbox.right()) / x_step).floor() as i64;
		let ix1 = ((cov_pat.right() - pattern.bbox.x) / x_step).ceil() as i64;
		let iy0 = ((cov_pat.y - pattern.bbox.bottom()) / y_step).floor() as i64;
		let iy1 = ((cov_pat.bottom() - pattern.bbox.y) / y_step).ceil() as i64;

		let cols = (ix1 - ix0 + 1).max(0) as u64;
		let rows = (iy1 - iy0 + 1).max(0) as u64;
		if cols == 0 || rows == 0 || cols.saturating_mul(rows) > MAX_PATTERN_TILES as u64 {
			return;
		}

		let (Ok(ix0), Ok(iy0), Ok(ix1), Ok(iy1)) =
			(i32::try_from(ix0), i32::try_from(iy0), i32::try_from(ix1), i32::try_from(iy1))
		else {
			return;
		};

		let override_color = if pattern.colored {
			None
		} else {
			Some(pattern.color.unwrap_or(Rgba::BLACK))
		};
		let mut tile_lowerer =
			Lowerer::new(Affine2::IDENTITY, pattern.bbox, self.fonts, override_color);
		tile_lowerer.lower_ops(&pattern.ops, depth + 1);
		tile_lowerer.finish_unbalanced();
		if tile_lowerer.cmds.is_empty() {
			return;
		}
		if tile_lowerer.has_blend || blend != BlendMode::Normal {
			self.has_blend = true;
		}

		let tile_cmds: Arc<[DrawCmd]> = Arc::from(tile_lowerer.cmds);

		if let Some(mask) = soft_mask {
			self
				.cmds
				.push(DrawCmd::PushLayer { bounds: vp_bounds, opacity: 1.0, blend });
			self.cmds.push(DrawCmd::TilingFill {
				bounds: vp_bounds,
				opacity: alpha,
				blend: BlendMode::Normal,
				bbox: pattern.bbox,
				pat_to_viewport,
				x_step,
				y_step,
				tile_range: [ix0, iy0, ix1, iy1],
				tile_cmds,
				coverage,
			});
			self.push_soft_mask_cmd(vp_bounds, mask);
			self.cmds.push(DrawCmd::PopLayer);
		} else {
			self.cmds.push(DrawCmd::TilingFill {
				bounds: vp_bounds,
				opacity: alpha,
				blend,
				bbox: pattern.bbox,
				pat_to_viewport,
				x_step,
				y_step,
				tile_range: [ix0, iy0, ix1, iy1],
				tile_cmds,
				coverage,
			});
		}
	}

	/// Lowers a PDF Image `XObject` or aiden mask (`/ImageMask true`) in the
	/// unit square.
	fn lower_image(&mut self, img: &PdfImage, depth: usize) {
		let alpha = self.state.fill_alpha;
		if alpha <= 0.0 {
			return;
		}
		let user_to_vp = self.user_to_vp();
		let img_transform = user_to_vp * IMAGE_UNIT_FLIP;
		let vp_bounds =
			clamp_to_page(Rect::new(0.0, 0.0, 1.0, 1.0).transform(&img_transform), self.page_bounds);
		if vp_bounds.is_empty() {
			return;
		}

		let blend = map_blend_mode(self.state.blend_mode);
		let soft_mask = self.state.soft_mask.clone();

		if !img.is_mask {
			let Some(deferred) = DeferredPdfImage::from_rgba_image(img) else {
				return;
			};
			self.with_leaf_compositing(vp_bounds, alpha, blend, soft_mask.as_deref(), |this| {
				this
					.cmds
					.push(DrawCmd::DeferredImage { image: deferred, transform: img_transform });
			});
			return;
		}

		// Aiden mask (`/ImageMask true`): tinted by current fill paint.
		match self.state.fill_paint.clone() {
			PdfPaint::Solid(color) => {
				let tint = color.fade(alpha);
				if tint.a() <= 0.0 {
					return;
				}
				let Some(deferred) = DeferredPdfImage::from_stencil_mask(img, tint) else {
					return;
				};
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					this
						.cmds
						.push(DrawCmd::DeferredImage { image: deferred, transform: img_transform });
				});
			},
			PdfPaint::Shading(shading) => {
				let Some(white_mask) = DeferredPdfImage::from_stencil_mask(img, Rgba::WHITE) else {
					return;
				};
				let Some(unit_path) = PathBuilder::from_rect(Rect::new(0.0, 0.0, 1.0, 1.0)) else {
					return;
				};
				self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
					this.cmds.push(DrawCmd::PushLayer {
						bounds:  vp_bounds,
						opacity: 1.0,
						blend:   BlendMode::Normal,
					});
					this.lower_shading_on_path(
						&shading,
						&unit_path,
						Some(FillRule::NonZero),
						None,
						user_to_vp,
						vp_bounds,
						alpha,
						BlendMode::Normal,
						None,
					);
					this.cmds.push(DrawCmd::ApplyMask {
						bounds:     vp_bounds,
						luminosity: false,
						backdrop:   None,
						bbox:       None,
						cmds:       Arc::from([DrawCmd::DeferredImage {
							image:     white_mask,
							transform: img_transform,
						}]),
					});
					this.cmds.push(DrawCmd::PopLayer);
				});
			},
			PdfPaint::Tiling(pattern) => {
				let Some(white_mask) = DeferredPdfImage::from_stencil_mask(img, Rgba::WHITE) else {
					return;
				};
				self.lower_tiling_pattern(
					&pattern,
					vp_bounds,
					alpha,
					blend,
					soft_mask.as_deref(),
					TilingCoverage::MaskImage { image: white_mask, transform: img_transform },
					depth,
				);
			},
		}
	}

	/// Lowers a run of positioned glyphs according to `mode` (`Tr`).
	fn lower_glyphs(&mut self, glyphs: &[PositionedGlyph], mode: TextRenderingMode, depth: usize) {
		if glyphs.is_empty() || mode == TextRenderingMode::Invisible {
			return;
		}

		let user_to_vp = self.user_to_vp();
		let fills = mode.fills();
		let strokes = mode.strokes();
		let clips = mode.clips();

		// Fast path: solid fill only, no stroke, no clip, no Type 3 glyphs ->
		// keep shared glyph Paths!
		let simple_solid_fill = fills
			&& !strokes
			&& !clips
			&& matches!(self.state.fill_paint, PdfPaint::Solid(_))
			&& glyphs.iter().all(|g| g.type3_ops.is_none());

		if simple_solid_fill {
			let PdfPaint::Solid(color) = self.state.fill_paint else {
				unreachable!();
			};
			let color = color.fade(self.state.fill_alpha);
			if color.a() <= 0.0 {
				return;
			}
			let paint = Paint::Solid(color);
			let blend = map_blend_mode(self.state.blend_mode);
			let soft_mask = self.state.soft_mask.clone();

			let mut resolved = Vec::with_capacity(glyphs.len());
			let mut run_bounds: Option<Rect> = None;
			for g in glyphs {
				let Some(outline) = self.resolve_glyph_outline(g) else {
					continue;
				};
				let xform = user_to_vp * g.transform;
				let gb = outline.bounds().transform(&xform);
				run_bounds = Some(run_bounds.map_or(gb, |b| b.union(&gb)));
				resolved.push((outline, xform));
			}

			let Some(run_bounds) = run_bounds else {
				return;
			};
			let vp_bounds = clamp_to_page(run_bounds, self.page_bounds);
			if vp_bounds.is_empty() {
				return;
			}

			self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
				for (outline, xform) in resolved {
					this.cmds.push(DrawCmd::FillPath {
						path:      outline,
						rule:      FillRule::NonZero,
						transform: xform,
						paint:     paint.clone(),
					});
				}
			});
			return;
		}

		// General path: handles Type 3 fonts, stroked text, text clipping, and
		// shading/pattern fills.
		let mut clip_builder = clips.then(PathBuilder::new);
		let mut combined_user_builder =
			((fills && !matches!(self.state.fill_paint, PdfPaint::Solid(_))) || strokes)
				.then(PathBuilder::new);

		for g in glyphs {
			if let Some(t3_ops) = &g.type3_ops {
				if depth < MAX_LOWER_DEPTH {
					let saved_ctm = self.state.ctm;
					self.state.ctm = saved_ctm * g.transform;
					self.lower_ops(t3_ops, depth + 1);
					self.state.ctm = saved_ctm;
				}
				continue;
			}

			let Some(outline) = self.resolve_glyph_outline(g) else {
				continue;
			};

			if let Some(ref mut cb) = clip_builder
				&& let Some(transformed) = outline.transformed(&g.transform)
			{
				transformed.emit(cb);
			}

			if let Some(ref mut ub) = combined_user_builder {
				if let Some(transformed) = outline.transformed(&g.transform) {
					transformed.emit(ub);
				}
			} else if fills && let PdfPaint::Solid(color) = self.state.fill_paint {
				let c = color.fade(self.state.fill_alpha);
				if c.a() > 0.0 {
					let xform = user_to_vp * g.transform;
					let vp_bounds = clamp_to_page(outline.bounds().transform(&xform), self.page_bounds);
					if !vp_bounds.is_empty() {
						let blend = map_blend_mode(self.state.blend_mode);
						let soft_mask = self.state.soft_mask.clone();
						self.with_leaf_compositing(vp_bounds, 1.0, blend, soft_mask.as_deref(), |this| {
							this.cmds.push(DrawCmd::FillPath {
								path:      outline,
								rule:      FillRule::NonZero,
								transform: xform,
								paint:     Paint::Solid(c),
							});
						});
					}
				}
			}
		}

		if let Some(ub) = combined_user_builder
			&& let Some(user_path) = ub.finish()
		{
			if fills {
				self.lower_path_fill(&user_path, FillRule::NonZero, depth);
			}
			if strokes {
				self.lower_path_stroke(&user_path, depth);
			}
		}

		if let Some(cb) = clip_builder
			&& let Some(clip_path) = cb.finish()
		{
			self.cmds.push(DrawCmd::PushPathClip {
				path:      clip_path,
				rule:      FillRule::NonZero,
				transform: user_to_vp,
			});
			self.state.clips_pushed += 1;
		}
	}

	fn resolve_glyph_outline(&self, glyph: &PositionedGlyph) -> Option<Path> {
		if let Some(outline) = &glyph.outline {
			return Some(outline.clone());
		}
		self
			.fonts
			.and_then(|f| f.outline_fallback(glyph.fallback, &glyph.unicode))
	}

	/// Wraps a leaf draw in a compositing [`DrawCmd::PushLayer`] + optional
	/// [`DrawCmd::ApplyMask`] whenever opacity, blend mode, or an active soft
	/// mask requires it.
	fn with_leaf_compositing(
		&mut self,
		bounds: Rect,
		opacity: f32,
		blend: BlendMode,
		soft_mask: Option<&LoweredSoftMask>,
		draw: impl FnOnce(&mut Self),
	) {
		let needs_layer = opacity < 1.0 || blend != BlendMode::Normal || soft_mask.is_some();
		if needs_layer {
			if blend != BlendMode::Normal {
				self.has_blend = true;
			}
			self
				.cmds
				.push(DrawCmd::PushLayer { bounds, opacity, blend });
		}
		draw(self);
		if let Some(mask) = soft_mask {
			self.push_soft_mask_cmd(bounds, mask);
		}
		if needs_layer {
			self.cmds.push(DrawCmd::PopLayer);
		}
	}

	/// Synthesizes fallback markup rendering for Highlight, Underline, Squiggly,
	/// and `StrikeOut` annotations that lack a `/AP /N` appearance stream.
	fn lower_synthetic_annotation(&mut self, annot: &Annotation) {
		if !matches!(
			annot.subtype,
			AnnotationType::Highlight
				| AnnotationType::Underline
				| AnnotationType::Squiggly
				| AnnotationType::StrikeOut
		) {
			return;
		}

		let color = annot
			.color
			.unwrap_or_else(|| default_annotation_color(annot.subtype));

		// Collect quadrilaterals as `[tl, tr, br, bl]` in PDF page space.
		let mut quads: Vec<[Vec2; 4]> = Vec::new();
		if !annot.quad_points.is_empty() {
			for q in &annot.quad_points {
				quads.push(normalize_quad(*q));
			}
		} else if !annot.rect.is_empty() {
			let r = annot.rect;
			// PDF page space is y-up: top = r.bottom() (y + h), bottom = r.y.
			quads.push([
				Vec2::new(r.x, r.bottom()),
				Vec2::new(r.right(), r.bottom()),
				Vec2::new(r.right(), r.y),
				Vec2::new(r.x, r.y),
			]);
		}

		if quads.is_empty() {
			return;
		}

		let transform = self.base_to_vp;
		match annot.subtype {
			AnnotationType::Highlight => {
				self.has_blend = true;
				let mut builder = PathBuilder::new();
				for [tl, tr, br, bl] in quads {
					builder.move_to(tl);
					builder.line_to(tr);
					builder.line_to(br);
					builder.line_to(bl);
					builder.close();
				}
				let Some(path) = builder.finish() else {
					return;
				};
				let vp_bounds = clamp_to_page(path.bounds().transform(&transform), self.page_bounds);
				if vp_bounds.is_empty() {
					return;
				}
				self.cmds.push(DrawCmd::PushLayer {
					bounds:  vp_bounds,
					opacity: 1.0,
					blend:   BlendMode::Multiply,
				});
				self.cmds.push(DrawCmd::FillPath {
					path,
					rule: FillRule::NonZero,
					transform,
					paint: Paint::Solid(color.fade(0.35)),
				});
				self.cmds.push(DrawCmd::PopLayer);
			},
			AnnotationType::Underline | AnnotationType::StrikeOut | AnnotationType::Squiggly => {
				let paint = Paint::Solid(color.fade(0.85));
				for [tl, tr, br, bl] in quads {
					let height = (tl - bl).length().max((tr - br).length()).max(1.0);
					let width = (height * 0.07).clamp(0.75, 2.0);
					let mut builder = PathBuilder::new();
					match annot.subtype {
						AnnotationType::Underline => {
							let a = bl.lerp(tl, 0.08);
							let b = br.lerp(tr, 0.08);
							builder.move_to(a);
							builder.line_to(b);
						},
						AnnotationType::StrikeOut => {
							let a = bl.lerp(tl, 0.45);
							let b = br.lerp(tr, 0.45);
							builder.move_to(a);
							builder.line_to(b);
						},
						AnnotationType::Squiggly => {
							let a = bl.lerp(tl, 0.08);
							let b = br.lerp(tr, 0.08);
							let dir = b - a;
							let len = dir.length();
							if len > 1e-3 {
								let step = (height * 0.18).clamp(2.0, 5.0);
								let amp = (height * 0.08).clamp(0.75, 2.0);
								let up = (tl - bl).normalize_or_zero() * amp;
								let steps = ((len / step).ceil() as usize).clamp(2, 256);
								builder.move_to(a);
								for i in 1..=steps {
									let t = i as f32 / steps as f32;
									let base = a + dir * t;
									let offset = if i % 2 == 1 { up } else { -up };
									builder.line_to(base + offset);
								}
							}
						},
						_ => {},
					}
					if let Some(path) = builder.finish() {
						let style = StrokeStyle {
							width,
							cap: LineCap::Round,
							join: LineJoin::Round,
							miter_limit: 4.0,
							dash: None,
						};
						let stroke = prepare_stroke(&path, &style);
						self.cmds.push(DrawCmd::StrokePath {
							path,
							stroke,
							transform,
							paint: paint.clone(),
						});
					}
				}
			},
			_ => {},
		}
	}
}

/// Maps all 16 PDF blend modes (ISO 32000-1 §11.3.5) to
/// [`aiden_gfx::BlendMode`].
pub const fn map_blend_mode(mode: PdfBlendMode) -> BlendMode {
	match mode {
		PdfBlendMode::Normal => BlendMode::Normal,
		PdfBlendMode::Multiply => BlendMode::Multiply,
		PdfBlendMode::Screen => BlendMode::Screen,
		PdfBlendMode::Overlay => BlendMode::Overlay,
		PdfBlendMode::Darken => BlendMode::Darken,
		PdfBlendMode::Lighten => BlendMode::Lighten,
		PdfBlendMode::ColorDodge => BlendMode::ColorDodge,
		PdfBlendMode::ColorBurn => BlendMode::ColorBurn,
		PdfBlendMode::HardLight => BlendMode::HardLight,
		PdfBlendMode::SoftLight => BlendMode::SoftLight,
		PdfBlendMode::Difference => BlendMode::Difference,
		PdfBlendMode::Exclusion => BlendMode::Exclusion,
		PdfBlendMode::Hue => BlendMode::Hue,
		PdfBlendMode::Saturation => BlendMode::Saturation,
		PdfBlendMode::Color => BlendMode::Color,
		PdfBlendMode::Luminosity => BlendMode::Luminosity,
	}
}

/// Builds a [`Paint::Gradient`] for an Axial or Radial PDF shading.
fn build_gradient_paint(kind: &ShadingKind, transform: Affine2, alpha: f32) -> Option<Paint> {
	match kind {
		ShadingKind::Axial { coords, extend, stops, .. } => {
			let gfx_stops = build_gradient_stops(stops, *extend, alpha)?;
			let geometry = GradientGeometry::Linear {
				start: Vec2::new(coords[0], coords[1]),
				end:   Vec2::new(coords[2], coords[3]),
			};
			let gradient = Gradient::new(geometry, gfx_stops)
				.with_transform(transform)
				.with_spread(Spread::Pad)
				.with_interpolation(AlphaInterpolation::Straight, GradientColorSpace::Srgb);
			Some(Paint::Gradient(gradient))
		},
		ShadingKind::Radial { coords, extend, stops, .. } => {
			let gfx_stops = build_gradient_stops(stops, *extend, alpha)?;
			let geometry = GradientGeometry::Focal {
				focus:        Vec2::new(coords[0], coords[1]),
				focus_radius: coords[2],
				center:       Vec2::new(coords[3], coords[4]),
				radius:       coords[5],
			};
			let gradient = Gradient::new(geometry, gfx_stops)
				.with_transform(transform)
				.with_spread(Spread::Pad)
				.with_interpolation(AlphaInterpolation::Straight, GradientColorSpace::Srgb);
			Some(Paint::Gradient(gradient))
		},
		_ => None,
	}
}

/// Converts PDF `(offset, Rgba)` stops into `aiden-gfx` [`Stop`]s, inserting
/// transparent boundary stops just outside `0.0` / `1.0` when `extend[0]` or
/// `extend[1]` is false.
fn build_gradient_stops(
	stops: &[(f32, Rgba)],
	extend: [bool; 2],
	alpha: f32,
) -> Option<Arc<[Stop]>> {
	if stops.is_empty() {
		return None;
	}
	let mut out = Vec::with_capacity(stops.len() + 2);
	if !extend[0] {
		out.push(Stop { offset: -1e-4, color: Rgba::TRANSPARENT });
	}
	for &(offset, color) in stops {
		out.push(Stop { offset: offset.clamp(0.0, 1.0), color: color.fade(alpha) });
	}
	if !extend[1] {
		out.push(Stop { offset: 1.0 + 1e-4, color: Rgba::TRANSPARENT });
	}
	Some(Arc::from(out))
}

/// Builds a [`Paint::Mesh`] from PDF shading vertices/triangles transformed
/// into target space.
fn build_mesh_paint(
	vertices: &[aiden_pdf::ShadingVertex],
	triangles: &[[u32; 3]],
	transform: Affine2,
	alpha: f32,
) -> Option<Paint> {
	if vertices.is_empty() || triangles.is_empty() {
		return None;
	}
	let mesh_vertices: Arc<[MeshVertex]> = vertices
		.iter()
		.map(|v| MeshVertex {
			position: transform.transform_point2(Vec2::new(v.pos[0], v.pos[1])),
			color:    v.color.fade(alpha),
		})
		.collect();
	let mesh_triangles: Arc<[[u32; 3]]> = Arc::from(triangles);
	Some(Paint::Mesh(Mesh { vertices: mesh_vertices, triangles: mesh_triangles, tile: None }))
}

/// Normalizes a PDF dash array and phase for `aiden-path` / `tiny-skia`:
/// duplicates odd-length arrays (per ISO 32000-1 §8.4.3.6) and wraps negative
/// phases.
fn normalize_dash(array: &[f32], phase: f32) -> Option<(Arc<[f32]>, f32)> {
	if array.is_empty() || !phase.is_finite() {
		return None;
	}
	if array.iter().any(|v| !v.is_finite() || *v < 0.0) {
		return None;
	}
	let sum: f32 = array.iter().sum();
	if sum <= 0.0 {
		return None;
	}
	let intervals: Arc<[f32]> = if array.len().is_multiple_of(2) {
		Arc::from(array)
	} else {
		let mut doubled = Vec::with_capacity(array.len() * 2);
		doubled.extend_from_slice(array);
		doubled.extend_from_slice(array);
		Arc::from(doubled)
	};
	let period: f32 = intervals.iter().sum();
	let phase = if phase < 0.0 {
		phase.rem_euclid(period)
	} else {
		phase
	};
	Some((intervals, phase))
}

/// Intersects `bounds` with `page_bounds` when `page_bounds` is non-empty.
fn clamp_to_page(bounds: Rect, page_bounds: Rect) -> Rect {
	if page_bounds.is_empty() {
		bounds
	} else {
		bounds.intersect(&page_bounds)
	}
}

/// Converts a PDF `/QuadPoints` 8-float entry into `[tl, tr, br, bl]` polygon
/// vertices, handling both the PDF-spec Z-order `(tl, tr, bl, br)` and cyclic
/// vertex order.
fn normalize_quad(q: [f32; 8]) -> [Vec2; 4] {
	let p0 = Vec2::new(q[0], q[1]);
	let p1 = Vec2::new(q[2], q[3]);
	let p2 = Vec2::new(q[4], q[5]);
	let p3 = Vec2::new(q[6], q[7]);
	// In Z-order (tl, tr, bl, br), (p1 - p0) and (p3 - p2) point in the same
	// direction.
	if (p1 - p0).dot(p3 - p2) >= 0.0 {
		[p0, p1, p3, p2]
	} else {
		[p0, p1, p2, p3]
	}
}

/// Default highlight/markup colors when an annotation omits `/C`.
const fn default_annotation_color(subtype: AnnotationType) -> Rgba {
	match subtype {
		AnnotationType::Highlight => Rgba::new(1.0, 0.92, 0.25, 1.0),
		AnnotationType::Underline | AnnotationType::Squiggly => Rgba::new(0.15, 0.65, 0.25, 1.0),
		AnnotationType::StrikeOut => Rgba::new(0.9, 0.2, 0.2, 1.0),
		_ => Rgba::new(1.0, 0.92, 0.25, 1.0),
	}
}

/// Estimates retained heap memory used by `cmds`, deduplicating shared
/// path, image, and sublist allocations.
fn estimate_cmds_bytes(cmds: &[DrawCmd]) -> usize {
	let mut seen_paths = HashSet::default();
	let mut seen_images = HashSet::default();
	let mut seen_lists = HashSet::default();
	estimate_cmds_inner(cmds, &mut seen_paths, &mut seen_images, &mut seen_lists)
}

fn estimate_cmds_inner(
	cmds: &[DrawCmd],
	seen_paths: &mut HashSet<u64>,
	seen_images: &mut HashSet<usize>,
	seen_lists: &mut HashSet<usize>,
) -> usize {
	let mut total = std::mem::size_of_val(cmds);
	for cmd in cmds {
		match cmd {
			DrawCmd::FillPath { path, paint, .. } => {
				if seen_paths.insert(path.id()) {
					total += std::mem::size_of_val(path.segs());
				}
				total += estimate_paint_bytes(paint);
			},
			DrawCmd::StrokePath { path, paint, .. } => {
				if seen_paths.insert(path.id()) {
					total += std::mem::size_of_val(path.segs());
				}
				total += 64 + estimate_paint_bytes(paint);
			},
			DrawCmd::DeferredImage { image, .. } => {
				if seen_images.insert(Arc::as_ptr(image) as usize) {
					total += image.memory_bytes();
				}
			},
			DrawCmd::PushPathClip { path, .. } => {
				if seen_paths.insert(path.id()) {
					total += std::mem::size_of_val(path.segs());
				}
			},
			DrawCmd::ApplyMask { cmds: sub, .. } => {
				if seen_lists.insert(Arc::as_ptr(sub).cast::<()>() as usize) {
					total += estimate_cmds_inner(sub, seen_paths, seen_images, seen_lists);
				}
			},
			DrawCmd::TilingFill { tile_cmds, coverage, .. } => {
				if seen_lists.insert(Arc::as_ptr(tile_cmds).cast::<()>() as usize) {
					total += estimate_cmds_inner(tile_cmds, seen_paths, seen_images, seen_lists);
				}
				match coverage {
					TilingCoverage::Fill { path, .. } => {
						if seen_paths.insert(path.id()) {
							total += std::mem::size_of_val(path.segs());
						}
					},
					TilingCoverage::Stroke { path, .. } => {
						if seen_paths.insert(path.id()) {
							total += std::mem::size_of_val(path.segs());
						}
						total += 64;
					},
					TilingCoverage::MaskImage { image, .. } => {
						if seen_images.insert(Arc::as_ptr(image) as usize) {
							total += image.memory_bytes();
						}
					},
				}
			},
			DrawCmd::PushRectClip { .. }
			| DrawCmd::PopClip
			| DrawCmd::PushLayer { .. }
			| DrawCmd::PopLayer => {},
		}
	}
	total
}

fn estimate_paint_bytes(paint: &Paint) -> usize {
	match paint {
		Paint::Solid(_) => 0,
		Paint::Gradient(g) => std::mem::size_of_val(g.stops()),
		Paint::Mesh(m) => std::mem::size_of_val(&*m.vertices) + std::mem::size_of_val(&*m.triangles),
		Paint::Custom { data, .. } => std::mem::size_of_val(&**data),
	}
}
