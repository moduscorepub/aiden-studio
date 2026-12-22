//! Reusable, finite native compositions over the shared SDF, liquid glass
//! ([`gfx::Glass`]), field, perimeter and ripple primitives ([`crate::gpu`]).
//!
//! These are portable Aiden recipes, not
//! replicas of a particular operating-system shader or private control preset.
//!
//! Install on a decorative node behind content. Geometry is relative to that
//! node's content box. Trigger handles use document time, can be interrupted,
//! and request frames only until the current finite transition has completed.
//! Particle configurations live in [`crate::particles::ParticleConfig`].

use std::{cell::RefCell, rc::Rc, sync::Arc};

use aiden_color::Rgba;
use aiden_math::{Size, Vec2};
use aiden_ui::{Document, NodeId, PaintCx, Painted, css::Scheme, gfx};

use crate::gpu;

/// A real painter composition, not a CSS class or a permanent ambient loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
	/// Smooth-union neck joins a bud to its source, then pinches off.
	GlassBud,
	/// Reverses the bud's geometry, merging it back into its source.
	GlassAbsorb,
	/// Glass forms over the target surface.
	Materialize,
	/// Moving color anchors masked by glass, with a traveling rim.
	LivingColor,
	/// Traveling perimeter color with a blurred additive outer glow.
	RimGlow,
	/// Expanding, decaying distortion of content and the actual backdrop.
	PressRipple,
}

/// Parameters shared by the effect recipes. Colors are explicit so callers can
/// supply their theme's semantic colors rather than assuming one appearance.
#[derive(Clone, Debug)]
pub struct EffectConfig {
	/// Finite animation duration in seconds; reduced motion uses 150ms.
	pub duration:   f32,
	/// Source glass rectangle, normalized to the content box.
	pub parent:     gfx::Rect,
	/// Destination glass rectangle, normalized to the content box.
	pub target:     gfx::Rect,
	/// Glass corner radius, logical pixels.
	pub radius:     f32,
	/// Smooth-union joining distance, logical pixels.
	pub smoothness: f32,
	/// The color the glass blends toward, its alpha scaling how far
	/// ([`gfx::Glass::tint`]); opaque under Reduce Transparency.
	pub tint:       Rgba,
	/// Living field and traveling rim colors.
	pub colors:     [Rgba; 3],
	/// Ripple origin, normalized to the content box.
	pub center:     Vec2,
}

impl Default for EffectConfig {
	fn default() -> Self {
		Self {
			duration:   0.65,
			parent:     gfx::Rect::new(0.18, 0.1, 0.64, 0.24),
			target:     gfx::Rect::new(0.12, 0.48, 0.76, 0.44),
			radius:     16.0,
			smoothness: 20.0,
			tint:       Rgba::new(0.75, 0.82, 0.9, 0.16),
			colors:     [
				Rgba::new(0.2, 0.65, 1.0, 0.3),
				Rgba::new(0.75, 0.3, 0.85, 0.3),
				Rgba::new(1.0, 0.6, 0.25, 0.3),
			],
			center:     Vec2::splat(0.5),
		}
	}
}

#[derive(Clone, Copy)]
struct Run {
	kind:  EffectKind,
	start: f64,
	from:  f32,
	to:    f32,
}

struct State {
	config:      EffectConfig,
	run:         Option<Run>,
	// Anchors are only rebuilt on size changes; each frame's field paint
	// carries them at that frame's time.
	anchors:     Arc<[gpu::ColorAnchor]>,
	anchor_size: Size,
	shapes:      [Option<gfx::ShapeSet>; 2],
	perimeter:   gpu::Perimeter,
}

/// Cloneable controller of an installed effect painter. No document callback,
/// timer or source-node reference is retained by a transition.
#[derive(Clone)]
pub struct EffectController {
	node:  NodeId,
	state: Rc<RefCell<State>>,
}

impl EffectController {
	/// Installs an idle effect painter, replacing any painter already on `node`.
	pub fn attach(doc: &mut Document, node: NodeId, config: EffectConfig) -> Self {
		let perimeter = perimeter(config.colors);
		let state = Rc::new(RefCell::new(State {
			config,
			run: None,
			anchors: Arc::from([]),
			anchor_size: Size::new(-1.0, -1.0),
			shapes: [None, None],
			perimeter,
		}));
		doc.set_painted(node, EffectPainted(state.clone()));
		let timeline = Rc::downgrade(&state);
		doc.set_painter_timeline(
			node,
			Some(Rc::new(move |now, elapsed| {
				if let Some(state) = timeline.upgrade() {
					state.borrow_mut().seek(now, elapsed);
				}
			})),
		);
		Self { node, state }
	}

	/// Starts a finite effect. Bud/absorb reversals continue from their current
	/// geometric openness, so interrupting an opening does not snap fully open.
	pub fn trigger(&self, doc: &mut Document, kind: EffectKind) {
		if !doc.contains(self.node) {
			return;
		}
		let mut state = self.state.borrow_mut();
		let from = match (kind, state.run) {
			(EffectKind::GlassBud | EffectKind::GlassAbsorb, Some(run))
				if matches!(run.kind, EffectKind::GlassBud | EffectKind::GlassAbsorb) =>
			{
				state.sample(run, doc.now, doc.reduced_motion).1
			},
			(EffectKind::GlassAbsorb, _) => 1.0,
			_ => 0.0,
		};
		state.run = Some(Run {
			kind,
			start: doc.now,
			from,
			to: if kind == EffectKind::GlassAbsorb {
				0.0
			} else {
				1.0
			},
		});
		doc.mark_paint(self.node);
	}

	/// Clears the composition immediately; no more frames are requested.
	pub fn cancel(&self, doc: &mut Document) {
		self.state.borrow_mut().run = None;
		if doc.contains(self.node) {
			doc.mark_paint(self.node);
		}
	}

	/// Samples the retained transition at a local time in milliseconds. Backward
	/// seeking is supported even after completion; freeze the document for a
	/// shot.
	pub fn seek(&self, doc: &mut Document, ms: f64) {
		if !doc.contains(self.node) || !ms.is_finite() {
			return;
		}
		self.state.borrow_mut().seek(doc.now, ms);
		doc.mark_paint(self.node);
	}

	/// Whether the current finite transition still needs document frames.
	pub fn is_active(&self, doc: &Document) -> bool {
		doc.contains(self.node) && self.state.borrow().active(doc.now, doc.reduced_motion)
	}
}

/// The node's end of an effect: its controller's state, painted wherever the
/// effect reaches (never culled).
struct EffectPainted(Rc<RefCell<State>>);

impl Painted for EffectPainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		self.0.borrow_mut().paint(cx);
	}

	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

impl State {
	fn seek(&mut self, now: f64, elapsed: f64) {
		if elapsed.is_finite()
			&& let Some(run) = self.run.as_mut()
		{
			run.start = now - elapsed.max(0.0);
		}
	}

	fn duration(&self, reduced: bool) -> f64 {
		if reduced {
			150.0
		} else {
			f64::from(positive(self.config.duration).max(0.001)) * 1000.0
		}
	}

	fn sample(&self, run: Run, now: f64, reduced: bool) -> (f32, f32) {
		let t = ((now - run.start) / self.duration(reduced)).clamp(0.0, 1.0) as f32;
		let eased = t * t * (3.0 - 2.0 * t);
		(t, run.from + (run.to - run.from) * eased)
	}

	fn active(&self, now: f64, reduced: bool) -> bool {
		self
			.run
			.is_some_and(|run| now - run.start < self.duration(reduced))
	}

	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let Some(run) = self.run else {
			return;
		};
		let reduced = cx.doc.reduced_motion;
		let (t, openness) = self.sample(run, cx.now, reduced);
		if self.active(cx.now, reduced) {
			cx.request_frame();
		}
		if run.kind == EffectKind::PressRipple && t >= 1.0 {
			return;
		}
		let parent = relative(self.config.parent, cx.content.raw());
		let target = relative(self.config.target, cx.content.raw());
		let radius = positive(self.config.radius);
		let radii = gfx::Radii::all(radius);
		let mut opacity = 1.0;
		let mut material = 1.0;
		let mut source = None;
		let rect = match run.kind {
			EffectKind::GlassBud | EffectKind::GlassAbsorb => {
				source = Some(parent);
				if reduced {
					opacity = openness;
					target
				} else {
					let diameter = 16.0_f32.min(parent.h.max(1.0));
					let bud = gfx::Rect::new(
						parent.x + (parent.w - diameter) * 0.5,
						parent.bottom() - diameter,
						diameter,
						diameter,
					);
					lerp_rect(bud, target, openness)
				}
			},
			EffectKind::Materialize => {
				material = openness;
				target
			},
			_ => target,
		};
		// Reduced motion fades the child without shifting either piece of glass.
		if reduced && source.is_some() {
			let shape = self.shape_set(1, &[rounded(parent, radius)], 0.0);
			self.glass(cx, &shape, parent, 1.0, 1.0, 0.0, false);
			source = None;
		}
		let smoothness = if source.is_some() {
			positive(self.config.smoothness) * (1.0 - openness * openness)
		} else {
			0.0
		};
		let shape = if let Some(parent) = source {
			if openness <= 0.0 {
				self.shape_set(0, &[rounded(parent, radius)], 0.0)
			} else {
				self.shape_set(0, &[rounded(parent, radius), rounded(rect, radius)], smoothness)
			}
		} else {
			self.shape_set(0, &[rounded(rect, radius)], 0.0)
		};
		let bounds = shape.bounds();
		let time = if reduced {
			0.0
		} else {
			t * positive(self.config.duration)
		};
		if run.kind == EffectKind::PressRipple {
			self.ripple(cx, rect, radii, t, time, reduced);
			return;
		}
		let living = matches!(
			run.kind,
			EffectKind::LivingColor | EffectKind::GlassBud | EffectKind::GlassAbsorb
		);
		self.glass(cx, &shape, bounds, opacity, material, time, living);
		if matches!(run.kind, EffectKind::RimGlow | EffectKind::LivingColor) {
			self.rim(cx, rect, radii, if reduced { 0.0 } else { t }, run.kind == EffectKind::RimGlow);
		}
	}

	fn shape_set(&mut self, slot: usize, shapes: &[gfx::Shape], smoothness: f32) -> gfx::ShapeSet {
		let cached = &mut self.shapes[slot];
		if let Some(shape) = cached {
			if shape.shapes.as_ref() != shapes {
				if shape.shapes.len() == shapes.len() {
					Arc::make_mut(&mut shape.shapes).copy_from_slice(shapes);
				} else {
					shape.shapes = Arc::from(shapes);
				}
			}
			shape.smoothness = smoothness;
			return shape.clone();
		}
		let shape = gfx::ShapeSet::new(Arc::<[gfx::Shape]>::from(shapes), smoothness);
		*cached = Some(shape.clone());
		shape
	}

	fn field(&mut self, size: Size, time: f32) -> gfx::Paint {
		if self.anchor_size != size {
			self.anchor_size = size;
			self.anchors = Arc::from(std::array::from_fn::<_, 3, _>(|i| gpu::ColorAnchor {
				position:  Vec2::from(size) * Vec2::new(0.2 + i as f32 * 0.3, 0.5),
				radius:    size.w.max(size.h) * 0.65,
				color:     self.config.colors[i],
				amplitude: Vec2::from(size) * Vec2::new(0.18, 0.3),
				frequency: Vec2::new(1.7 + i as f32 * 0.4, 2.1 + i as f32 * 0.3),
				phase:     Vec2::new(i as f32 * 2.1, i as f32 * 1.7),
			}));
		}
		gpu::color_field(&gpu::ColorField { anchors: self.anchors.clone(), time })
	}

	/// Glass over the backdrop under `shape`, formed `material` of the way
	/// (its [`gfx::Glass::amount`]); `opacity` fades it with its contents.
	fn glass(
		&mut self,
		cx: &mut PaintCx<'_>,
		shape: &gfx::ShapeSet,
		bounds: gfx::Rect,
		opacity: f32,
		material: f32,
		time: f32,
		living: bool,
	) {
		if opacity <= 0.0 || material <= 0.0 || bounds.is_empty() {
			return;
		}
		let mut layer = gfx::Layer::new(bounds.outset(1.0));
		layer.opacity = opacity;
		layer.shape = Some(shape.clone());
		let opaque = opaque(cx.doc);
		if !opaque {
			layer.backdrop.push(gfx::Filter::Glass(gfx::Glass {
				frost:  if cx.doc.increased_contrast { 1.0 } else { 0.5 },
				dark:   cx.style.scheme() == Scheme::Dark,
				tint:   Some(self.config.tint),
				amount: material,
			}));
		}
		cx.scene.push_layer(layer);
		if opaque {
			let mut tint = self.config.tint;
			tint.0[3] = material;
			cx.scene.fill_shape(shape, &gfx::Paint::Solid(tint));
		}
		if living {
			let paint = self.field(bounds.size(), time);
			cx.scene.fill_shape(shape, &paint);
		}
		if cx.doc.increased_contrast {
			let light = self.config.tint.0[0] * 0.2126
				+ self.config.tint.0[1] * 0.7152
				+ self.config.tint.0[2] * 0.0722;
			let ink = if light > 0.5 { 0.0 } else { 1.0 };
			let paint = gfx::Paint::Solid(Rgba::new(ink, ink, ink, material));
			for item in shape.shapes.iter() {
				cx.scene.ring(item.rect, item.radii, 2.0, &paint);
			}
		}
		cx.scene.pop_layer();
	}

	fn rim(
		&mut self,
		cx: &mut PaintCx<'_>,
		rect: gfx::Rect,
		radii: gfx::Radii,
		phase: f32,
		glow: bool,
	) {
		self.perimeter.rect = gfx::Rect::from_origin_size(Vec2::ZERO, rect.size());
		self.perimeter.radii = radii;
		self.perimeter.phase = phase;
		let paint = &gpu::perimeter(&self.perimeter);
		if glow {
			let mut layer = gfx::Layer::new(rect.outset(18.0));
			layer.blend = gfx::BlendMode::Plus;
			layer.filters.push(gfx::Filter::Blur(5.0));
			cx.scene.push_layer(layer);
			cx.scene.ring(rect, radii, 5.0, paint);
			cx.scene.pop_layer();
		}
		if cx.doc.increased_contrast {
			let light = self.config.tint.0[0] * 0.2126
				+ self.config.tint.0[1] * 0.7152
				+ self.config.tint.0[2] * 0.0722;
			let ink = if light > 0.5 { 0.0 } else { 1.0 };
			cx.scene
				.ring(rect, radii, 3.0, &gfx::Paint::Solid(Rgba::new(ink, ink, ink, 1.0)));
		}
		cx.scene.ring(rect, radii, 1.5, paint);
	}

	fn ripple(
		&mut self,
		cx: &mut PaintCx<'_>,
		rect: gfx::Rect,
		radii: gfx::Radii,
		progress: f32,
		time: f32,
		reduced: bool,
	) {
		let shape = self.shape_set(0, &[rounded(rect, positive(self.config.radius))], 0.0);
		let mut layer = gfx::Layer::new(rect);
		layer.shape = Some(shape);
		layer.opacity = 1.0 - progress;
		if !reduced {
			let ripple = gpu::ripple(gpu::Ripple {
				center: Vec2::new(
					cx.content.raw().x + cx.content.raw().w * finite(self.config.center[0]),
					cx.content.raw().y + cx.content.raw().h * finite(self.config.center[1]),
				),
				time,
				amplitude: 7.0 * (1.0 - progress),
				frequency: 32.0,
				decay: 6.0,
				speed: rect.w.max(rect.h) * 3.0 / positive(self.config.duration).max(0.001),
			});
			if !opaque(cx.doc) {
				layer.backdrop.push(ripple.clone());
			}
			layer.filters.push(ripple);
		}
		cx.scene.push_layer(layer);
		if opaque(cx.doc) {
			let mut tint = self.config.tint;
			tint.0[3] = 1.0;
			cx.scene.fill(rect, radii, &gfx::Paint::Solid(tint));
		}
		let field = self.field(rect.size(), 0.0);
		cx.scene.fill(rect, radii, &field);
		self.rim(cx, rect, radii, 0.0, false);
		cx.scene.pop_layer();
	}
}

/// Whether `doc` asks for opaque materials (Reduce Transparency): no
/// backdrop sampling, an opaque tint. Never without the
/// `reduce-transparency` feature.
#[cfg_attr(
	not(feature = "reduce-transparency"),
	expect(unused_variables, reason = "the preference exists only with the feature")
)]
const fn opaque(doc: &Document) -> bool {
	#[cfg(feature = "reduce-transparency")]
	let opaque = doc.reduced_transparency;
	#[cfg(not(feature = "reduce-transparency"))]
	let opaque = false;
	opaque
}

fn rounded(rect: gfx::Rect, radius: f32) -> gfx::Shape {
	gfx::Shape { rect, radii: gfx::Radii::all(radius).clamped(&rect), exponent: 2.0 }
}

fn perimeter(colors: [Rgba; 3]) -> gpu::Perimeter {
	gpu::Perimeter {
		rect:  gfx::Rect::default(),
		radii: gfx::Radii::ZERO,
		stops: vec![
			gfx::Stop { offset: 0.0, color: colors[0] },
			gfx::Stop { offset: 1.0 / 3.0, color: colors[1] },
			gfx::Stop { offset: 2.0 / 3.0, color: colors[2] },
			gfx::Stop { offset: 1.0, color: colors[0] },
		],
		phase: 0.0,
	}
}

fn relative(rect: gfx::Rect, bounds: gfx::Rect) -> gfx::Rect {
	gfx::Rect::new(
		bounds.x + finite(rect.x) * bounds.w,
		bounds.y + finite(rect.y) * bounds.h,
		positive(rect.w) * bounds.w,
		positive(rect.h) * bounds.h,
	)
}

fn lerp_rect(from: gfx::Rect, to: gfx::Rect, t: f32) -> gfx::Rect {
	gfx::Rect::new(
		from.x + (to.x - from.x) * t,
		from.y + (to.y - from.y) * t,
		from.w + (to.w - from.w) * t,
		from.h + (to.h - from.h) * t,
	)
}

const fn finite(value: f32) -> f32 {
	if value.is_finite() { value } else { 0.0 }
}
const fn positive(value: f32) -> f32 {
	finite(value).max(0.0)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reversing_a_bud_starts_at_its_current_geometry_and_finishes() {
		let config = EffectConfig::default();
		let perimeter = perimeter(config.colors);
		let state = State {
			config,
			run: None,
			anchors: Arc::from([]),
			anchor_size: Size::new(-1.0, -1.0),
			shapes: [None, None],
			perimeter,
		};
		let open = Run { kind: EffectKind::GlassBud, start: 1000.0, from: 0.0, to: 1.0 };
		let (_, current) = state.sample(open, 1250.0, false);
		let close = Run { kind: EffectKind::GlassAbsorb, start: 1250.0, from: current, to: 0.0 };
		assert_eq!(state.sample(close, 1250.0, false).1, current);
		assert_eq!(state.sample(close, 2000.0, false), (1.0, 0.0));
		assert_eq!(state.sample(open, 1150.0, true), (1.0, 1.0));
	}
}
