use std::mem;

use aiden_color::Rgba;
use aiden_math::{Affine2, Rect, Vec2};
use aiden_path::{DecorationLine, Path, PathBuilder};
use aiden_svg::{
	Color, Fill, ImageKind, Paint, PaintOrder, Shaper, TextRendering,
	eval::{Bounds, GlyphRun, GradientKind, PositionedGlyph, TextStep},
	text::{ColorGlyph, ColorGlyphLayer, GlyphContour, TextPath},
};
use aiden_svg_gfx::{Look, emit};

use super::{
	super::{mat4, shaper::ColorKey},
	Brush, Content, Emitter, Frame, LiveShaper, Op, Scratch, ShapeDraw, TextDraw, TextGeometry,
	TextPart, map, merge,
};
use crate::{
	NodeId,
	css::Property,
	gfx,
	paint::{convert, text::TextInk},
	style,
};

pub(super) struct ColorDraw {
	placement: Affine2,
	ink:       ColorInk,
}

pub(super) struct DecorationShadow {
	shape:  usize,
	ink:    TextInk,
	bounds: Rect,
}

enum ColorInk {
	Layers {
		layers:    Vec<ColorGlyphLayer>,
		paint_map: Affine2,
	},
	/// A bitmap glyph's pixels.
	Image {
		key:    ColorKey,
		bounds: Rect,
	},
	/// An OpenType SVG glyph's document, drawn as vectors.
	Svg {
		key:    ColorKey,
		bounds: Rect,
	},
}

impl Scratch {
	/// Records glyph runs and their decorations in paint order.
	pub(super) fn record_text(
		&mut self,
		content: &mut Content,
		step: &TextStep<'_, NodeId, Brush>,
		shaping: &mut LiveShaper<'_>,
	) {
		let bounds = step.bounds();
		merge(
			&mut content.bounds,
			map(Bounds { object: Some(bounds), ink: None }, step.placement.local),
		);
		let mut shadows = Content::default();
		let mut foreground = Content::default();
		self.decorations(&mut foreground, &mut shadows, step, true);
		for run in step.runs() {
			let span = run.span;
			let ink =
				TextInk::from_svg(span.ink.clone(), span.paint_order == PaintOrder::StrokeAndFill);
			if !span.visible
				|| span.opacity <= 0.0
				|| span.fill.is_none() && span.stroke.is_none() && ink.stroke().is_none()
			{
				continue;
			}
			let atlas = !step.clip_only
				&& step.rendering != TextRendering::GeometricPrecision
				&& span.stroke.is_none()
				&& ink.stroke().is_none()
				&& matches!(span.text_path, TextPath::Linear)
				&& span.fill.as_ref().is_some_and(|fill| match &fill.paint {
					Brush::Solid(_) => true,
					Brush::Gradient(g) => {
						matches!(g.geometry(), gfx::GradientGeometry::Linear { .. })
					},
					Brush::Pattern { .. } => false,
				})
				&& atlas_scale(step.placement.world).is_some()
				&& run
					.glyphs()
					.all(|glyph| glyph.placement.matrix2 == Affine2::IDENTITY.matrix2);
			let mut bounds = span.stroke.as_ref().map_or(bounds, |stroke| {
				let pad = stroke.style.width * stroke.style.miter_limit.max(1.0) * 0.5;
				bounds.outset(pad)
			});
			let geometry = if atlas {
				let first = self.glyphs.len();
				self.glyphs.extend(run.glyphs());
				TextGeometry::Glyphs(first..self.glyphs.len())
			} else if !step.clip_only && shaping.has_color(run.face) {
				let Some(geometry) = self.record_color_run(&run, shaping, &mut bounds) else {
					continue;
				};
				geometry
			} else {
				let mut path = PathBuilder::default();
				run.append_outlines(shaping, &mut path);
				let Some(path) = path.finish() else { continue };
				TextGeometry::Outline(path)
			};
			if ink.has_shadows() || ink.stroke().is_some() {
				match &geometry {
					TextGeometry::Glyphs(_) => bounds = bounds.outset(span.font_size),
					TextGeometry::Outline(path) => bounds = bounds.union(&path.bounds()),
					TextGeometry::Parts(parts) => {
						for part in &self.text_parts[parts.clone()] {
							if let TextPart::Outline(path) = part {
								bounds = bounds.union(&path.bounds());
							}
						}
					},
				}
				bounds = bounds.outset(ink.stroke_pad()).outset(1.0);
			}
			merge(
				&mut content.bounds,
				map(
					Bounds { object: None, ink: Some(ink.shadow_bounds(bounds)) },
					step.placement.local,
				),
			);
			let i = self.runs.len();
			self.runs.push(TextDraw {
				geometry,
				ink,
				face: run.face,
				size: span.font_size,
				fill: span.fill.clone(),
				stroke: span.stroke.clone(),
				order: span.paint_order,
				opacity: if step.clip_only { 1.0 } else { span.opacity },
				bounds,
				local: step.placement.local,
				node: run.source.node,
				edges: if step.rendering == TextRendering::OptimizeSpeed {
					gfx::Edges::Crisp
				} else {
					gfx::Edges::Smooth
				},
			});
			if self.runs[i].ink.has_shadows() {
				self.push(&mut shadows, Op::TextShadow(i));
			}
			self.push(&mut foreground, Op::Text(i));
		}
		self.decorations(&mut foreground, &mut shadows, step, false);
		self.chain(content, shadows.first, shadows.last);
		self.chain(content, foreground.first, foreground.last);
		merge(&mut content.bounds, shadows.bounds);
		merge(&mut content.bounds, foreground.bounds);
	}

	fn record_color_run(
		&mut self,
		run: &GlyphRun<'_, NodeId, Brush>,
		shaping: &mut LiveShaper<'_>,
		bounds: &mut Rect,
	) -> Option<TextGeometry> {
		let first = self.text_parts.len();
		let mut outline = PathBuilder::default();
		for contour in run.contours() {
			let glyph = contour.positioned;
			if let Some(color) = shaping.color_glyph(run.face, glyph.glyph, run.span.font_size) {
				let key = ColorKey::new(run.face, glyph.glyph, run.span.font_size);
				if let Some(draw) = ColorDraw::new(color, key, glyph, Some(&contour)) {
					if let Some(path) = mem::take(&mut outline).finish() {
						self.text_parts.push(TextPart::Outline(path));
					}
					*bounds = bounds.union(&draw.bounds());
					self.text_parts.push(TextPart::Color(draw));
				}
			} else {
				contour.outline(shaping, &mut outline);
			}
		}
		let last = outline.finish();
		if self.text_parts.len() == first {
			return last.map(TextGeometry::Outline);
		}
		if let Some(path) = last {
			self.text_parts.push(TextPart::Outline(path));
		}
		Some(TextGeometry::Parts(first..self.text_parts.len()))
	}

	fn decorations(
		&mut self,
		content: &mut Content,
		shadows: &mut Content,
		step: &TextStep<'_, NodeId, Brush>,
		before: bool,
	) {
		if step.clip_only {
			return;
		}
		for line in DecorationLine::ALL
			.into_iter()
			.filter(|line| line.before_glyphs() == before)
		{
			for (span, decoration) in step.decorations(line) {
				let (fill, stroke) = span.decoration_paint(line);
				if span.opacity <= 0.0 || (fill.is_none() && stroke.is_none()) {
					continue;
				}
				let mut path = PathBuilder::with_capacity(5);
				decoration.append_to(&mut path);
				let Some(path) = path.finish() else { continue };
				let mut bounds = path.tight_bounds();
				let mut stroke = stroke.cloned();
				if let Some(stroke) = &mut stroke {
					bounds = bounds.outset(stroke.style.width * 0.5);
					stroke.opacity *= span.opacity;
				}
				let mut fill = fill.cloned();
				if let Some(fill) = &mut fill {
					fill.opacity *= span.opacity;
				}
				merge(
					&mut content.bounds,
					map(Bounds { object: None, ink: Some(bounds) }, step.placement.local),
				);
				let i = self.shapes.len();
				self.shapes.push(ShapeDraw {
					path,
					fill,
					stroke,
					order: span.paint_order,
					edges: gfx::Edges::Smooth,
					local: step.placement.local,
				});
				self.push(content, Op::Shape(i));
				if !span.ink.shadows.is_empty() {
					let ink = TextInk::from_svg(span.ink.clone(), false);
					let bounds = bounds.outset(1.0);
					merge(
						&mut shadows.bounds,
						map(
							Bounds { object: None, ink: Some(ink.shadow_bounds(bounds)) },
							step.placement.local,
						),
					);
					let shadow = self.decoration_shadows.len();
					self
						.decoration_shadows
						.push(DecorationShadow { shape: i, ink, bounds });
					self.push(shadows, Op::DecorationShadow(shadow));
				}
			}
		}
	}

	pub(super) fn draw_decoration_shadow(
		&self,
		e: &mut Emitter<'_>,
		shadow: &DecorationShadow,
		parent: Affine2,
		frame: Frame,
	) {
		let shape = &self.shapes[shadow.shape];
		let placement = parent * shape.local;
		if let Some(fill) = &shape.fill
			&& matches!(&fill.paint, Brush::Solid(_))
			&& shape.stroke.is_none()
		{
			shadow.ink.draw_shadows(
				e.scene,
				shadow.bounds,
				placement,
				fill.opacity,
				|scene, shifted, color| {
					emit::draw_outlined(
						scene,
						&shape.path,
						fill.rule,
						None,
						shifted,
						&gfx::Paint::Solid(color),
						shape.edges,
					);
				},
			);
		} else {
			shadow
				.ink
				.draw_mask_shadows(e, shadow.bounds, placement, 1.0, |e, shift| {
					let frame = Frame { world: frame.world * placement, visible: None };
					self.outline(
						e,
						&shape.path,
						shape.fill.as_ref(),
						shape.stroke.as_ref(),
						shape.order,
						shift,
						frame,
						shape.edges,
						1.0,
					);
				});
		}
	}

	/// Draws a text run using the glyph atlas when its placement permits.
	pub(super) fn draw_text(
		&self,
		e: &mut Emitter<'_>,
		run: &TextDraw,
		parent: Affine2,
		frame: Frame,
		shadow: bool,
	) {
		let map = parent * run.local;
		if let TextGeometry::Glyphs(glyphs) = &run.geometry
			&& let Some(scale) = atlas_scale(map)
			&& let Some(fill) = &run.fill
			&& let Some(paint) = fill.paint.native(map, fill.opacity * run.opacity)
		{
			let style = &e.doc.node(run.node).style.computed;
			let keys = e.fonts.run_glyphs(
				run.face,
				run.size * e.scale * scale,
				convert::glyph_mask(style, &paint),
				style::text_snap(style),
			);
			e.glyphs.clear();
			for glyph in &self.glyphs[glyphs.clone()] {
				let p = map.transform_point2(glyph.placement.translation);
				let (key, x) = keys.key_for(glyph.glyph, p.x * e.scale + e.offset.x);
				e.glyphs.push(gfx::GlyphInstance {
					key: gfx::GlyphKey(key.0),
					x:   (x - e.offset.x) / e.scale,
					y:   e.snap_y(p.y),
				});
			}
			if shadow {
				run.ink.draw_glyph_shadows(
					e.scene,
					e.glyphs,
					&mut self.shadow_glyphs.borrow_mut(),
					run.bounds.transform(&map),
					scale,
					e.offset,
					run.opacity * fill.opacity,
					e.fonts.vector_face_has_color(run.face),
				);
			} else {
				e.scene.glyphs(e.glyphs, &paint);
			}
			return;
		}

		let current = e.doc.node(run.node).style.computed.color(Property::Color);
		if shadow {
			if let TextGeometry::Outline(path) = &run.geometry
				&& let Some(fill) = &run.fill
				&& matches!(&fill.paint, Brush::Solid(_))
				&& run.stroke.is_none()
				&& run.ink.stroke().is_none()
			{
				run.ink.draw_shadows(
					e.scene,
					run.bounds,
					map,
					run.opacity * fill.opacity,
					|scene, shifted, color| {
						emit::draw_outlined(
							scene,
							path,
							fill.rule,
							None,
							shifted,
							&gfx::Paint::Solid(color),
							run.edges,
						);
					},
				);
			} else {
				run.ink
					.draw_mask_shadows(e, run.bounds, map, run.opacity, |e, shift| {
						let frame = Frame { world: frame.world * map, visible: None };
						self.draw_text_geometry(e, run, shift, frame, current, 1.0);
					});
			}
			return;
		}
		let mut opacity = run.opacity;
		let layer = opacity < 1.0
			&& (run.ink.stroke().is_some()
				|| run.fill.is_some() && run.stroke.is_some()
				|| matches!(&run.geometry, TextGeometry::Parts(_))
				|| matches!(&run.geometry, TextGeometry::Glyphs(_))
					&& e.fonts.vector_face_has_color(run.face));
		if layer {
			let mut layer = gfx::Layer::new(run.bounds.transform(&map).outset(1.0));
			layer.opacity = opacity;
			e.scene.push_layer(layer);
			opacity = 1.0;
		}
		self.draw_text_geometry(e, run, map, frame, current, opacity);
		if layer {
			e.scene.pop_layer();
		}
	}

	fn draw_text_geometry(
		&self,
		e: &mut Emitter<'_>,
		run: &TextDraw,
		map: Affine2,
		frame: Frame,
		current: Rgba,
		opacity: f32,
	) {
		let css_stroke = |e: &mut Emitter<'_>, path: &Path| {
			if let Some((stroke, color)) = run.ink.stroke() {
				let stroke = gfx::prepare_stroke(path, stroke);
				emit::draw_outlined(
					e.scene,
					path,
					gfx::FillRule::NonZero,
					Some(&stroke),
					map,
					&gfx::Paint::Solid(color.fade(opacity)),
					run.edges,
				);
			}
		};
		let draw_outline = |e: &mut Emitter<'_>, path: &Path| {
			if run.ink.stroke_first() {
				css_stroke(e, path);
			}
			self.outline(
				e,
				path,
				run.fill.as_ref(),
				run.stroke.as_ref(),
				run.order,
				map,
				frame,
				run.edges,
				opacity,
			);
			if !run.ink.stroke_first() {
				css_stroke(e, path);
			}
		};
		match &run.geometry {
			TextGeometry::Outline(path) => draw_outline(e, path),
			TextGeometry::Parts(parts) => {
				for part in &self.text_parts[parts.clone()] {
					match part {
						TextPart::Outline(path) => draw_outline(e, path),
						TextPart::Color(color) => color.draw(e, map, current, run.edges),
					}
				}
			},
			TextGeometry::Glyphs(glyphs) => {
				// Tile replay can place an atlas run in a frame unknown at
				// evaluation.
				let has_color = e.fonts.vector_face_has_color(run.face);
				let mut outline = PathBuilder::default();
				for &glyph in &self.glyphs[glyphs.clone()] {
					let key = ColorKey::new(run.face, glyph.glyph, run.size);
					if has_color && let Some(color) = e.texts.color_glyph(e.fonts, key, e.frame) {
						if let Some(color) = ColorDraw::new(color, key, glyph, None) {
							if let Some(path) = mem::take(&mut outline).finish() {
								draw_outline(e, &path);
							}
							color.draw(e, map, current, run.edges);
						}
					} else {
						e.fonts.outline_glyph(
							run.face,
							glyph.glyph,
							run.size,
							glyph.placement,
							&mut outline,
						);
					}
				}
				if let Some(path) = outline.finish() {
					draw_outline(e, &path);
				}
			},
		}
	}
}

impl ColorDraw {
	fn new(
		color: ColorGlyph,
		key: ColorKey,
		glyph: PositionedGlyph,
		contour: Option<&GlyphContour<'_>>,
	) -> Option<Self> {
		let mut placement = glyph.placement;
		let ink = match color {
			ColorGlyph::Layers(mut layers) => {
				if let Some(contour) = contour {
					placement = contour.place_color_layers(&mut layers);
				}
				if layers.is_empty() {
					return None;
				}
				// Warped paths already live in text user space; their palette
				// gradients still follow the glyph's baseline frame.
				let paint_map = if placement == glyph.placement {
					Affine2::IDENTITY
				} else {
					glyph.placement
				};
				ColorInk::Layers { layers, paint_map }
			},
			ColorGlyph::Image { image: ImageKind::Svg(_), bounds } => ColorInk::Svg { key, bounds },
			ColorGlyph::Image { bounds, .. } => ColorInk::Image { key, bounds },
		};
		Some(Self { placement, ink })
	}

	fn bounds(&self) -> Rect {
		let bounds = match &self.ink {
			ColorInk::Layers { layers, .. } => layers
				.iter()
				.map(|layer| layer.path.bounds())
				.reduce(|a, b| a.union(&b))
				.expect("a color draw has at least one layer"),
			ColorInk::Image { bounds, .. } | ColorInk::Svg { bounds, .. } => *bounds,
		};
		bounds.transform(&self.placement)
	}

	fn draw(&self, e: &mut Emitter<'_>, map: Affine2, current: Rgba, edges: gfx::Edges) {
		let map = map * self.placement;
		match &self.ink {
			ColorInk::Layers { layers, paint_map } => {
				for layer in layers {
					if let Some(paint) = palette_paint(&layer.fill, *paint_map, current) {
						emit::draw_outlined(
							e.scene,
							&layer.path,
							layer.fill.rule,
							None,
							map,
							&paint,
							edges,
						);
					}
				}
			},
			ColorInk::Image { key, bounds } => {
				let Some(image) = e.texts.color_image(*key, e.gpu, e.renderer) else {
					return;
				};
				e.scene.retain_image(&image);
				placed(e.scene, map, *bounds, |scene, rect| {
					scene.image(rect, gfx::Radii::ZERO, image.id(), 1.0, gfx::Sampling::Linear);
				});
			},
			ColorInk::Svg { key, bounds } => {
				let Some(drawing) = e.texts.color_svg(*key) else {
					return;
				};
				// Its document fixed `currentColor` to black.
				placed(e.scene, map, *bounds, |scene, rect| {
					drawing.draw(scene, rect, &Look::default());
				});
			},
		}
	}
}

/// Draws glyph content of `bounds` (glyph space) through `map` with `draw`,
/// given its rect: mapped straight when `map` keeps it upright and
/// unmirrored, else in a layer carrying `map`.
fn placed(
	scene: &mut gfx::Scene,
	map: Affine2,
	bounds: Rect,
	draw: impl FnOnce(&mut gfx::Scene, Rect),
) {
	let x = map.matrix2.x_axis;
	let y = map.matrix2.y_axis;
	if x.y != 0.0 || y.x != 0.0 || x.x <= 0.0 || y.y <= 0.0 {
		let mut layer = gfx::Layer::new(bounds);
		layer.transform = mat4(&map);
		scene.push_layer(layer);
		draw(scene, bounds);
		scene.pop_layer();
	} else {
		draw(scene, bounds.transform(&map));
	}
}

fn palette_paint(fill: &Fill, map: Affine2, current: Rgba) -> Option<gfx::Paint> {
	let color = |color| match color {
		Color::Rgb(rgb) => Rgba::from(rgb),
		Color::Current => current,
	};
	let (base, kind) = match &fill.paint {
		Paint::Color(value) => return Some(gfx::Paint::Solid(color(*value).fade(fill.opacity))),
		Paint::LinearGradient(g) => {
			(&g.base, GradientKind::Linear(Vec2::new(g.x1, g.y1), Vec2::new(g.x2, g.y2)))
		},
		Paint::RadialGradient(g) => (&g.base, GradientKind::Radial {
			center: Vec2::new(g.cx, g.cy),
			radius: g.r,
			focus:  Vec2::new(g.fx, g.fy),
			fr:     g.fr,
		}),
		// OpenType palette fills are solid or gradients, never SVG patterns.
		Paint::Pattern(_) => return None,
	};
	let stops = base
		.stops
		.iter()
		.map(|stop| gfx::Stop {
			offset: stop.offset,
			color:  color(stop.color).fade(stop.opacity * fill.opacity),
		})
		.collect();
	Some(gfx::Paint::Gradient(emit::gradient(
		map * base.transform,
		kind,
		emit::spread(base.spread_method),
		base.color_interpolation,
		stops,
	)))
}

fn atlas_scale(map: Affine2) -> Option<f32> {
	let x = map.matrix2.x_axis;
	let y = map.matrix2.y_axis;
	(x.x > 0.0 && (x.x - y.y).abs() <= 1e-6 && x.y.abs() <= 1e-6 && y.x.abs() <= 1e-6).then_some(y.y)
}
