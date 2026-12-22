use std::{cell::RefCell, num::NonZeroU32, ops::Range, sync::Arc};

use aiden_color::Rgba;
use aiden_hash::HashMap;
use aiden_math::{Affine2, Rect, Vec2};
use aiden_path::{Path, StrokeStyle};
use aiden_svg::{
	MaskType, PaintOrder,
	eval::{
		self, Bounds, ClipStep, GradientStep, GroupKind, GroupStep, ImageStep, MaskStep, PatternStep,
		Placement, PositionedGlyph, ResolvedFill, ResolvedFilter, ResolvedStroke, ResourceKey,
		ShapeStep, Sink, StyleColor, TextStep,
	},
};
use aiden_svg_gfx::emit::{self, Pattern};

use super::{
	super::url_image::UrlImage,
	Emitter,
	host::{Dom, FrameImages},
	mat4,
	shaper::{Cursor, LiveShaper},
};
use crate::{
	Document, NodeId,
	css::{FilterFn, Property},
	font_metrics::FontSource,
	gfx,
	tree::{FragmentReads, FragmentUse},
};

pub(super) mod filters;
mod glyphs;

fn box_units(
	doc: &Document,
	node: NodeId,
	border: Rect,
) -> aiden_svg::units::UnitsContext<'static> {
	let font_size = doc.node(node).style.computed.font_size();
	aiden_svg::units::UnitsContext {
		viewport: border.size(),
		dpi: 96.0,
		font_size,
		root_font_size: doc.node(doc.root()).style.computed.font_size(),
		x_height: font_size * 0.5,
		font_style: None,
		root_style: None,
	}
}

fn evaluate_box<R>(
	e: &mut Emitter<'_>,
	scratch: &mut Scratch,
	node: NodeId,
	border: Rect,
	reads: &FragmentReads,
	evaluate: impl FnOnce(&eval::Evaluator<'_, Dom<'_>>, &mut Scratch, &mut LiveShaper<'_>, Rect) -> R,
) -> R {
	let cursor = Cursor::default();
	e.texts.prepare(e.fonts);
	let images = FrameImages::new(e.fonts, e.urls, e.renderer, e.gpu, e.frame);
	let load = |href: &str| images.get(href);
	let mut host = Dom::new(e.doc, node, e.svg_paths, &cursor, FontSource::Paint(&images.fonts))
		.with_image_loader(&load)
		.with_fragment_reads(reads);
	host.box_resources = true;
	let svg = eval::Evaluator::for_box(&host, node, box_units(e.doc, node, border));
	let mut shaper =
		LiveShaper { cache: e.texts, cursor: &cursor, fonts: Some(&images.fonts), frame: e.frame };
	evaluate(&svg, scratch, &mut shaper, Rect::from_origin_size(Vec2::ZERO, border.size()))
}

fn with_scratch<R>(e: &mut Emitter<'_>, f: impl FnOnce(&mut Emitter<'_>, &mut Scratch) -> R) -> R {
	let mut scratch = std::mem::take(e.svg_scratch);
	let result = f(e, &mut scratch);
	scratch.clear();
	*e.svg_scratch = scratch;
	result
}

fn coverage_scene(
	e: &mut Emitter<'_>,
	bounds: Rect,
	luminance: bool,
	draw: impl FnOnce(&mut Emitter<'_>),
) -> Arc<gfx::Scene> {
	let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
	if bounds.is_empty() {
		return Arc::new(scene);
	}
	std::mem::swap(e.scene, &mut scene);
	e.scene.push_mask(bounds, gfx::BlendMode::Normal, luminance);
	draw(e);
	e.scene.pop_layer();
	std::mem::swap(e.scene, &mut scene);
	Arc::new(scene)
}

/// Evaluates the union of the clip's shapes and intersects its nested
/// clips on the GPU. An empty but valid resource is transparent coverage.
pub(in crate::paint) fn fragment_clip(
	e: &mut Emitter<'_>,
	node: NodeId,
	id: &str,
	border: Rect,
) -> Option<Arc<gfx::Scene>> {
	let reads = FragmentReads::default();
	let result = with_scratch(e, |e, scratch| {
		let i = evaluate_box(e, scratch, node, border, &reads, |svg, sink, shaper, bbox| {
			svg.clip_for_box(sink, Some(shaper), id, bbox)
		})?;
		let clip = &scratch.clips[i];
		let placement = Affine2::from_translation(border.origin());
		let transform = placement * clip.step.transform;
		let bounds = clip
			.content
			.bounds
			.ink
			.map_or(Rect::ZERO, |ink| ink.transform(&transform).outset(1.0));
		let frame = Frame { world: Affine2::IDENTITY, visible: None };
		Some(coverage_scene(e, bounds, false, |e| {
			scratch.replay(e, clip.content, transform, frame);
			if let Some(i) = clip.step.nested {
				scratch.draw_clip(e, &scratch.clips[i], bounds, placement, frame);
			}
		}))
	});
	e.doc.record_fragment_reads(node, FragmentUse::Clip, reads);
	result
}

/// Tests the same SVG clip (ignoring masks), in the native layer's space.
pub(in crate::paint) fn fragment_clip_hit(
	doc: &Document,
	node: NodeId,
	id: &str,
	border: Rect,
	point: Vec2,
) -> Option<bool> {
	let cursor = Cursor::default();
	let mut host =
		Dom::new(doc, node, &doc.paint.caches.svg_paths, &cursor, FontSource::Document(&doc.fonts));
	host.box_resources = true;
	let svg = eval::Evaluator::for_box(&host, node, box_units(doc, node, border));
	let mut shaper =
		LiveShaper { cache: &doc.paint.caches.texts, cursor: &cursor, fonts: None, frame: 0 };
	let mut sink = eval::HitTestSink::new(point - border.origin());
	let bbox = Rect::from_origin_size(Vec2::ZERO, border.size());
	svg.clip_for_box(&mut sink, Some(&mut shaper), id, bbox)
}

/// Renders a mask source into alpha coverage. CSS `match-source` follows
/// the definition's mask type; an explicit mode overrides only this source.
pub(in crate::paint) fn fragment_mask(
	e: &mut Emitter<'_>,
	node: NodeId,
	id: &str,
	border: Rect,
	luminance: Option<bool>,
	reads: &FragmentReads,
) -> Option<Arc<gfx::Scene>> {
	with_scratch(e, |e, scratch| {
		let i = evaluate_box(e, scratch, node, border, reads, |svg, sink, shaper, bbox| {
			svg.mask_for_box(sink, Some(shaper), id, bbox)
		})?;
		let mask = &scratch.masks[i];
		let placement = Affine2::from_translation(border.origin());
		let bounds = mask.step.rect.transform(&placement);
		let frame = Frame { world: Affine2::IDENTITY, visible: None };
		let luminance = luminance.unwrap_or(mask.step.kind == MaskType::Luminance);
		Some(coverage_scene(e, bounds, luminance, |e| {
			scratch.draw_mask_content(e, mask, bounds, placement, frame);
		}))
	})
}

/// Converts a native CSS filter list. A list containing a URL uses the
/// shared evaluator and produces no effect if any reference is invalid.
/// Returns the required input allocation and the resolved output extent.
pub(in crate::paint) fn fragment_filter(
	e: &mut Emitter<'_>,
	node: NodeId,
	property: Property,
	border: Rect,
	bounds: Rect,
	out: &mut Vec<gfx::Filter>,
) -> (Rect, Option<Rect>) {
	let style = &*e.doc.node(node).style.computed;
	let list = super::super::convert::filter_list(style, property);
	if !list.iter().any(|f| matches!(f, FilterFn::Url(_))) {
		super::super::filters::filters(e, node, style, property, border.w, border.h, bounds, out);
		return (bounds, None);
	}
	let reads = FragmentReads::default();
	let resolved = with_scratch(e, |e, scratch| {
		let filters = evaluate_box(e, scratch, node, border, &reads, |svg, sink, shaper, bbox| {
			svg.filters_for_box(sink, Some(shaper), property, bbox)
		});
		let placement = Affine2::from_translation(border.origin());
		let frame = Frame { world: Affine2::IDENTITY, visible: None };
		let mut source = bounds.translate(-border.x, -border.y);
		let mut allocation = source;
		for filter in filters.iter().filter(|f| f.active(style)) {
			allocation = allocation.union(&filter.input_bounds(source));
			filter.emit(scratch, e, node, border.size(), source, placement, frame, out);
			source = filter.output(style, border.size(), source);
		}
		(allocation.translate(border.x, border.y), Some(source.translate(border.x, border.y)))
	});
	let scope = if property == Property::Filter {
		FragmentUse::Filter
	} else {
		FragmentUse::Backdrop
	};
	e.doc.record_fragment_reads(node, scope, reads);
	resolved
}

/// Measures graph spill for ancestor raster and recording bounds.
pub(in crate::paint) fn fragment_filter_bounds(
	doc: &Document,
	node: NodeId,
	bounds: Rect,
) -> Option<Rect> {
	let n = doc.node(node);
	let style = &*n.style.computed;
	let property = Property::Filter;
	let list = super::super::convert::filter_list(style, property);
	if !list.iter().any(|f| matches!(f, FilterFn::Url(_))) {
		return None;
	}
	let border = Rect::new(0.0, 0.0, n.layout.width, n.layout.height);
	let cursor = Cursor::default();
	let mut host =
		Dom::new(doc, node, &doc.paint.caches.svg_paths, &cursor, FontSource::Document(&doc.fonts));
	host.box_resources = true;
	let svg = eval::Evaluator::for_box(&host, node, box_units(doc, node, border));
	let mut sink = Scratch::default();
	let filters = svg.filters_for_box(&mut sink, None, property, border);
	let mut ink = bounds;
	let mut has_graph = false;
	for filter in filters.iter().filter(|f| f.active(style)) {
		has_graph |= filter.has_graph();
		ink = filter.output(style, border.size(), ink);
	}
	has_graph.then_some(ink)
}

/// Reusable arena for the live SVG sink's draws and resolved resources.
///
/// The evaluator completes groups bottom-up; the scene opens them before
/// drawing. Command lists concatenate in constant time without copying draws.
#[derive(Default)]
pub struct Scratch {
	entries:            Vec<Entry>,
	groups:             Vec<Group>,
	shapes:             Vec<ShapeDraw>,
	images:             Vec<ImageStep<UrlImage>>,
	clips:              Vec<Clip>,
	masks:              Vec<Mask>,
	patterns:           Vec<Tile>,
	glyphs:             Vec<PositionedGlyph>,
	shadow_glyphs:      RefCell<Vec<gfx::GlyphInstance>>,
	decoration_shadows: Vec<glyphs::DecorationShadow>,
	runs:               Vec<TextDraw>,
	text_parts:         Vec<TextPart>,
	paints:             HashMap<ResourceKey<NodeId>, (Brush, f32)>,
	clip_keys:          HashMap<ResourceKey<NodeId>, usize>,
	mask_keys:          HashMap<ResourceKey<NodeId>, usize>,
}

impl Scratch {
	/// Clears transient draws and resources while retaining their allocations.
	pub(super) fn clear(&mut self) {
		self.entries.clear();
		self.groups.clear();
		self.shapes.clear();
		self.images.clear();
		self.clips.clear();
		self.masks.clear();
		self.patterns.clear();
		self.glyphs.clear();
		self.runs.clear();
		self.text_parts.clear();
		self.decoration_shadows.clear();
		self.paints.clear();
		self.clip_keys.clear();
		self.mask_keys.clear();
	}

	fn push(&mut self, to: &mut Content, op: Op) {
		self.entries.push(Entry { next: None, op });
		let item = NonZeroU32::new(
			u32::try_from(self.entries.len()).expect("SVG evaluation limits the arena"),
		);
		self.chain(to, item, item);
	}

	fn chain(&mut self, to: &mut Content, first: Link, last: Link) {
		if first.is_none() {
			return;
		}
		if let Some(tail) = to.last {
			self.entries[idx(tail)].next = first;
		} else {
			to.first = first;
		}
		to.last = last;
	}

	/// Replays evaluated SVG content into the frame.
	pub(super) fn draw(&self, emitter: &mut Emitter<'_>, content: Content, visible: Option<Rect>) {
		self.replay(emitter, content, Affine2::IDENTITY, Frame { world: Affine2::IDENTITY, visible });
	}
}

type Link = Option<NonZeroU32>;

const fn idx(link: NonZeroU32) -> usize {
	link.get() as usize - 1
}

struct Entry {
	next: Link,
	op:   Op,
}

enum Op {
	Shape(usize),
	Image(usize),
	Group(usize),
	Text(usize),
	TextShadow(usize),
	DecorationShadow(usize),
}

/// A command list and its accumulated bounds.
#[derive(Clone, Copy, Default)]
pub(super) struct Content {
	first:  Link,
	last:   Link,
	bounds: Bounds,
}

/// Resolved paint in SVG user space.
#[derive(Clone)]
pub(super) enum Brush {
	/// A uniform color.
	Solid(Rgba),
	/// A gradient with its transform into the painted element's space.
	Gradient(gfx::Gradient),
	/// A repeating tile indexed in the scratch arena.
	Pattern { tile: usize, map: Affine2 },
}

impl Brush {
	// Shape paints remain in path coordinates; `map` is used only when
	// coverage is emitted in viewport space or to the glyph atlas.
	fn native(&self, map: Affine2, opacity: f32) -> Option<gfx::Paint> {
		Some(match self {
			Self::Solid(color) => gfx::Paint::Solid(color.with_alpha(opacity)),
			Self::Gradient(gradient) => {
				let mut gradient = gradient.faded(opacity);
				gradient.pre_transform(map);
				gfx::Paint::Gradient(gradient)
			},
			Self::Pattern { .. } => return None,
		})
	}
}

const fn color(color: StyleColor) -> Rgba {
	match color {
		StyleColor::Concrete(color) => color,
		StyleColor::Context => Rgba::BLACK,
	}
}

struct Tile {
	step:    PatternStep,
	content: Content,
}
struct Clip {
	step:    ClipStep<usize>,
	content: Content,
	basic:   bool,
}
struct Mask {
	step:    MaskStep<usize>,
	content: Content,
}

type Effects = GroupStep<usize, usize, filters::Filter>;
struct Group {
	node:       NodeId,
	step:       Effects,
	content:    Content,
	output_ink: Option<Rect>,
}

struct ShapeDraw {
	path:   Path,
	fill:   Option<ResolvedFill<Brush>>,
	stroke: Option<ResolvedStroke<Brush>>,
	order:  PaintOrder,
	edges:  gfx::Edges,
	local:  Affine2,
}

enum TextGeometry {
	Glyphs(Range<usize>),
	Outline(Path),
	Parts(Range<usize>),
}

enum TextPart {
	Outline(Path),
	Color(glyphs::ColorDraw),
}

struct TextDraw {
	geometry: TextGeometry,
	ink:      crate::paint::text::TextInk,
	face:     u32,
	size:     f32,
	fill:     Option<ResolvedFill<Brush>>,
	stroke:   Option<ResolvedStroke<Brush>>,
	order:    PaintOrder,
	opacity:  f32,
	bounds:   Rect,
	local:    Affine2,
	node:     NodeId,
	edges:    gfx::Edges,
}

impl Sink<Dom<'_>> for Scratch {
	type Clip = usize;
	type Content = Content;
	type Filter = filters::Filter;
	type Mask = usize;
	type Paint = Brush;
	type Shaping<'fonts> = LiveShaper<'fonts>;

	fn has_content(&self, content: &Content) -> bool {
		content.bounds.object.is_some() || content.first.is_some()
	}

	fn append(&mut self, parent: &mut Content, child: Content) {
		self.chain(parent, child.first, child.last);
		merge(&mut parent.bounds, child.bounds);
	}

	fn bounds(&mut self, content: &mut Content, _placement: Placement) -> Bounds {
		content.bounds
	}

	fn group(
		&mut self,
		host: &Dom<'_>,
		parent: &mut Content,
		node: NodeId,
		step: Effects,
		content: Content,
	) {
		let mut bounds = content.bounds;
		if step.kind == GroupKind::Resource {
			bounds.object = None;
		}
		if step.opacity <= 0.0 {
			bounds.ink = None;
		}
		let generates = step.filters.iter().any(filters::Filter::has_graph);
		if step.opacity > 0.0 && !step.filters.is_empty() && (bounds.ink.is_some() || generates) {
			let style = &host.doc.node(node).style.computed;
			let mut ink = bounds.ink.unwrap_or(Rect::ZERO);
			for filter in step.filters.iter().filter(|filter| filter.active(style)) {
				ink = filter.output(style, step.viewport, ink);
			}
			bounds.ink = Some(ink);
		}
		let output_ink = bounds.ink;
		if let Some(clip) = step.viewport_clip {
			bounds.ink = bounds.ink.map(|ink| ink.intersect(&clip));
		}
		merge(&mut parent.bounds, map(bounds, step.placement.local));
		if content.first.is_none() && !generates || step.opacity <= 0.0 {
			return;
		}
		let layer_shape = !matches!(step.kind, GroupKind::Root | GroupKind::Anonymous)
			&& !step.clip_only
			&& super::super::look::Look::of_node(host.doc.node(node))
				.shape
				.is_some();
		if step.placement.local == Affine2::IDENTITY
			&& !step.effect_scope
			&& step.viewport_clip.is_none()
			&& step.blend != eval::Blend::PlusLighter
			&& !layer_shape
		{
			self.chain(parent, content.first, content.last);
		} else {
			let index = self.groups.len();
			self.groups.push(Group { node, step, content, output_ink });
			self.push(parent, Op::Group(index));
		}
	}

	fn shape(&mut self, _: &Dom<'_>, content: &mut Content, _: NodeId, step: ShapeStep<Brush>) {
		merge(&mut content.bounds, step.source_bounds());
		if !step.visible || step.fill.is_none() && step.stroke.is_none() {
			return;
		}
		let index = self.shapes.len();
		let edges = emit::edges(step.rendering);
		self.shapes.push(ShapeDraw {
			path: step.path,
			fill: step.fill,
			stroke: step.stroke,
			order: step.order,
			edges,
			local: step.placement.local,
		});
		self.push(content, Op::Shape(index));
	}

	fn image(&mut self, _: &Dom<'_>, content: &mut Content, _: NodeId, step: ImageStep<UrlImage>) {
		let rect = Rect::from_origin_size(Vec2::ZERO, step.size);
		merge(
			&mut content.bounds,
			map(
				Bounds { object: Some(rect), ink: step.visible.then_some(rect) },
				step.placement.local,
			),
		);
		if step.visible {
			let index = self.images.len();
			self.images.push(step);
			self.push(content, Op::Image(index));
		}
	}

	fn solid(&mut self, paint: StyleColor) -> Brush {
		Brush::Solid(color(paint))
	}

	fn place_paint(&mut self, mut paint: Brush, placement: Affine2) -> Option<Brush> {
		match &mut paint {
			Brush::Solid(_) => {},
			Brush::Gradient(gradient) => gradient.pre_transform(placement),
			Brush::Pattern { map, .. } => *map = placement * *map,
		}
		Some(paint)
	}

	fn gradient(&mut self, _: &Dom<'_>, _: NodeId, step: GradientStep) -> Brush {
		let spread = emit::spread(step.spread);
		let stops = step
			.stops
			.into_iter()
			.map(|stop| gfx::Stop {
				offset: stop.offset,
				color:  color(stop.color).fade(stop.opacity),
			})
			.collect();
		Brush::Gradient(emit::gradient(
			step.transform,
			step.kind,
			spread,
			step.color_interpolation,
			stops,
		))
	}

	fn pattern(&mut self, _: &Dom<'_>, _: NodeId, step: PatternStep, content: Content) -> Brush {
		let tile = self.patterns.len();
		let map = step.transform;
		self.patterns.push(Tile { step, content });
		Brush::Pattern { tile, map }
	}

	fn clip(
		&mut self,
		host: &Dom<'_>,
		node: NodeId,
		step: ClipStep<usize>,
		content: Content,
	) -> usize {
		let index = self.clips.len();
		self.clips.push(Clip {
			step,
			content,
			basic: host.doc.node(node).tag() != Some(crate::Tag::SvgElement(eval::Element::ClipPath)),
		});
		index
	}

	fn mask(&mut self, _: &Dom<'_>, _: NodeId, step: MaskStep<usize>, content: Content) -> usize {
		let index = self.masks.len();
		self.masks.push(Mask { step, content });
		index
	}

	fn filter(
		&mut self,
		_: &Dom<'_>,
		filter: ResolvedFilter<NodeId, <Dom<'_> as eval::Host>::Image, Content>,
	) -> Self::Filter {
		filters::lower(filter)
	}

	fn cached_filter(
		&self,
		host: &Dom<'_>,
		key: ResourceKey<NodeId>,
	) -> Option<(Self::Filter, Rect)> {
		host.cached_filter(key)
	}

	fn cache_filter(
		&mut self,
		host: &Dom<'_>,
		key: ResourceKey<NodeId>,
		resolved: &(Self::Filter, Rect),
	) {
		host.cache_filter(key, resolved);
	}

	fn defer_filter_images(&self) -> bool {
		true
	}

	fn filter_image_bindings<'a>(
		&self,
		filter: &'a Self::Filter,
	) -> &'a [eval::FilterImageBinding<NodeId>] {
		filter.image_bindings()
	}

	fn bind_filter_images(&mut self, filter: &mut Self::Filter, images: filters::ImageBindings) {
		filter.bind_images(images);
	}

	fn registered_filter(
		&mut self,
		_: &Dom<'_>,
		_: NodeId,
		property: Property,
		index: usize,
		spec: eval::FilterSpec<'_>,
		_: Rect,
	) -> Option<Self::Filter> {
		filters::Filter::registered(property, index, spec)
	}

	fn registered_filters(&self) -> bool {
		true
	}

	fn backdrop_filters(&self) -> bool {
		true
	}

	fn cached_paint(&self, key: ResourceKey<NodeId>) -> Option<(Brush, f32)> {
		self.paints.get(&key).cloned()
	}

	fn cache_paint(&mut self, key: ResourceKey<NodeId>, paint: &(Brush, f32)) {
		self.paints.insert(key, paint.clone());
	}

	fn cached_clip(&self, key: ResourceKey<NodeId>) -> Option<usize> {
		self.clip_keys.get(&key).copied()
	}

	fn cache_clip(&mut self, key: ResourceKey<NodeId>, clip: &usize) {
		self.clip_keys.insert(key, *clip);
	}

	fn cached_mask(&self, key: ResourceKey<NodeId>) -> Option<usize> {
		self.mask_keys.get(&key).copied()
	}

	fn cache_mask(&mut self, key: ResourceKey<NodeId>, mask: &usize) {
		self.mask_keys.insert(key, *mask);
	}

	fn text(
		&mut self,
		_: &Dom<'_>,
		content: &mut Content,
		_: NodeId,
		step: &TextStep<'_, NodeId, Brush>,
		shaping: &mut LiveShaper<'_>,
	) {
		self.record_text(content, step, shaping);
	}
}

fn draw_image(e: &mut Emitter<'_>, step: &ImageStep<UrlImage>, parents: Affine2, frame: Frame) {
	let transform = parents * step.placement.local;
	let rect = Rect::from_origin_size(Vec2::ZERO, step.size);
	if frame
		.visible
		.is_some_and(|clip| !clip.intersects(&rect.transform(&(frame.world * transform))))
	{
		return;
	}
	let sampling = step.rendering.sampling();
	let x = transform.matrix2.x_axis;
	let y = transform.matrix2.y_axis;
	if x.y == 0.0 && y.x == 0.0 && x.x > 0.0 && y.y > 0.0 {
		step
			.image
			.draw(e.scene, rect.transform(&transform), sampling);
	} else if transform.inverse().is_finite() {
		let mut layer = gfx::Layer::new(rect);
		layer.transform = mat4(&transform);
		e.scene.push_layer(layer);
		step.image.draw(e.scene, rect, sampling);
		e.scene.pop_layer();
	}
}

fn merge(to: &mut Bounds, from: Bounds) {
	if let Some(r) = from.object {
		to.object = Some(to.object.map_or(r, |old| old.union(&r)));
	}
	if let Some(r) = from.ink {
		to.ink = Some(to.ink.map_or(r, |old| old.union(&r)));
	}
}

fn map(bounds: Bounds, transform: Affine2) -> Bounds {
	if transform == Affine2::IDENTITY {
		return bounds;
	}
	Bounds {
		object: bounds.object.map(|r| r.transform(&transform)),
		ink:    bounds.ink.map(|r| r.transform(&transform)),
	}
}

#[derive(Clone, Copy)]
struct Frame {
	world:   Affine2,
	visible: Option<Rect>,
}

impl Frame {
	fn clip(self, rect: Rect, transform: Affine2) -> Self {
		let rect = rect.transform(&(self.world * transform));
		Self { visible: Some(self.visible.map_or(rect, |old| old.intersect(&rect))), ..self }
	}
}

impl Scratch {
	fn replay(&self, e: &mut Emitter<'_>, content: Content, m: Affine2, frame: Frame) {
		let mut next = content.first;
		while let Some(index) = next {
			let entry = &self.entries[idx(index)];
			next = if Some(index) == content.last {
				None
			} else {
				entry.next
			};
			match entry.op {
				Op::Group(i) => self.draw_group(e, &self.groups[i], m, frame),
				Op::Shape(i) => {
					let shape = &self.shapes[i];
					self.outline(
						e,
						&shape.path,
						shape.fill.as_ref(),
						shape.stroke.as_ref(),
						shape.order,
						m * shape.local,
						frame,
						shape.edges,
						1.0,
					);
				},
				Op::Text(i) => self.draw_text(e, &self.runs[i], m, frame, false),
				Op::TextShadow(i) => self.draw_text(e, &self.runs[i], m, frame, true),
				Op::DecorationShadow(i) => {
					self.draw_decoration_shadow(e, &self.decoration_shadows[i], m, frame);
				},
				Op::Image(i) => draw_image(e, &self.images[i], m, frame),
			}
		}
	}

	fn draw_group(&self, e: &mut Emitter<'_>, group: &Group, parent: Affine2, frame: Frame) {
		let Group { node, step, content, output_ink } = group;
		let m = parent * step.placement.local;
		if !m.inverse().is_finite() {
			return;
		}
		let clip = step.clip.map(|i| &self.clips[i]);
		let basic = clip.filter(|c| c.basic).and_then(|c| self.single_clip(c));
		let mask_clip = clip.filter(|_| basic.is_none());
		let blend = emit::eval_blend(step.blend);
		let doc = e.doc;
		let style = &*doc.node(*node).style.computed;
		let active = |filter: &&filters::Filter| filter.active(style);
		let filters = || step.filters.iter().filter(active);
		let backdrop = || step.backdrop_filters.iter().filter(active);
		let has_backdrop = step.visible && backdrop().next().is_some();
		let has_filters = has_backdrop || filters().next().is_some();
		let look = super::super::look::Look::of_node(e.doc.node(*node));
		let inside = !matches!(step.kind, GroupKind::Root | GroupKind::Anonymous) && !step.clip_only;
		let graph = filters().any(filters::Filter::has_graph);
		let local =
			graph || basic.is_some() && has_filters || inside && (look.local_space || has_backdrop);
		let effects = mask_clip.is_some() || step.mask.is_some();
		let opacity = step.opacity;
		let bounds = content.bounds.ink;
		let folded = opacity < 1.0 && !has_filters && !effects && !local && blend == gfx::BlendMode::Normal
			&& !step.isolate && step.viewport_clip.is_none() && basic.is_none()
			&& content.first == content.last && content.first.is_some_and(|id| {
				matches!(self.entries[idx(id)].op, Op::Shape(i) if self.shapes[i].stroke.is_none() || self.shapes[i].fill.is_none())
			});
		if folded {
			let Op::Shape(i) = self.entries[idx(content.first.expect("a single shape"))].op else {
				unreachable!()
			};
			let shape = &self.shapes[i];
			self.outline(
				e,
				&shape.path,
				shape.fill.as_ref(),
				shape.stroke.as_ref(),
				shape.order,
				m * shape.local,
				frame,
				shape.edges,
				opacity,
			);
			return;
		}
		let need_layer = has_filters
			|| effects
			|| local
			|| opacity < 1.0
			|| blend != gfx::BlendMode::Normal
			|| step.isolate;
		let Some(source) = bounds.or_else(|| graph.then_some(Rect::ZERO)) else {
			return;
		};
		let padded = |r: Rect, m| r.transform(&m).outset(1.0);
		let inner = if local { Affine2::IDENTITY } else { m };
		let frame = Frame {
			world:   if local { frame.world * m } else { frame.world },
			// A spatial graph may move or repeat ink outside the output view.
			visible: if graph { None } else { frame.visible },
		};
		let allocation =
			filters().fold(source, |bounds, filter| bounds.union(&filter.input_bounds(source)));
		let source_bounds = padded(allocation, inner);
		let mut outer_bounds = source_bounds;
		if need_layer {
			outer_bounds = padded(output_ink.unwrap_or(source), inner);
			let separate_filter = effects && has_filters;
			let mut layer = gfx::Layer::new(if separate_filter {
				outer_bounds
			} else {
				source_bounds
			});
			layer.blend = blend;
			layer.opacity = opacity;
			if local {
				layer.transform = mat4(&m);
			}
			if let Some((path, rule, transform)) = basic {
				let clip_transform = inner * transform;
				let path = if clip_transform == Affine2::IDENTITY {
					Some(path.clone())
				} else {
					path.transformed(&clip_transform)
				};
				layer.output_clip = path.map(|path| gfx::LayerOutputClip::Path(path, rule));
				if !separate_filter {
					layer.backdrop_scope = gfx::BackdropScope::Isolate;
				}
			}
			if separate_filter {
				e.scene.push_layer(layer);
				layer = gfx::Layer::new(source_bounds);
				if basic.is_some() {
					layer.backdrop_scope = gfx::BackdropScope::Isolate;
				}
			}
			if inside && look.shape.is_some() {
				layer.shape = super::super::filters::layer_shape(
					e.doc,
					*node,
					style,
					step.viewport.w,
					step.viewport.h,
				);
			}
			for filter in filters() {
				filter.emit(self, e, *node, step.viewport, source, inner, frame, &mut layer.filters);
			}
			if has_backdrop {
				let border = Rect::from_origin_size(Vec2::ZERO, step.viewport);
				for filter in backdrop() {
					filter.emit(
						self,
						e,
						*node,
						step.viewport,
						border,
						inner,
						frame,
						&mut layer.backdrop,
					);
				}
				if !layer.backdrop.is_empty() {
					layer.backdrop_shape =
						Some((border, super::super::convert::radii(style, border.w, border.h)));
				}
			}
			e.scene.push_layer(layer);
		}
		let direct_clip = !need_layer && basic.is_some();
		if direct_clip && let Some((path, rule, transform)) = basic {
			e.scene.push_path_clip(path, rule, inner * transform);
		}
		let body_frame = if let Some(rect) = step.viewport_clip {
			emit::push_rect_clip(e.scene, rect, inner);
			frame.clip(rect, inner)
		} else {
			frame
		};
		self.replay(e, *content, inner, body_frame);
		if step.viewport_clip.is_some() {
			e.scene.pop_clip();
		}
		if direct_clip {
			e.scene.pop_clip();
		}
		if effects && has_filters {
			e.scene.pop_layer();
		}
		if let Some(clip) = mask_clip {
			self.draw_clip(e, clip, outer_bounds, inner, frame);
		}
		if let Some(i) = step.mask {
			self.draw_mask(e, &self.masks[i], outer_bounds, inner, frame);
		}
		if need_layer {
			e.scene.pop_layer();
		}
	}

	fn single_clip<'a>(&'a self, clip: &Clip) -> Option<(&'a Path, gfx::FillRule, Affine2)> {
		if clip.step.nested.is_some() || clip.content.first != clip.content.last {
			return None;
		}
		let Op::Shape(i) = self.entries[idx(clip.content.first?)].op else {
			return None;
		};
		let shape = &self.shapes[i];
		Some((&shape.path, shape.fill.as_ref()?.rule, clip.step.transform * shape.local))
	}

	fn draw_clip(&self, e: &mut Emitter<'_>, clip: &Clip, bounds: Rect, m: Affine2, frame: Frame) {
		e.scene
			.push_mask(bounds, gfx::BlendMode::DestinationIn, false);
		self.replay(e, clip.content, m * clip.step.transform, frame);
		if let Some(i) = clip.step.nested {
			self.draw_clip(e, &self.clips[i], bounds, m, frame);
		}
		e.scene.pop_layer();
	}

	fn draw_mask(&self, e: &mut Emitter<'_>, mask: &Mask, bounds: Rect, m: Affine2, frame: Frame) {
		e.scene.push_mask(
			bounds,
			gfx::BlendMode::DestinationIn,
			mask.step.kind == MaskType::Luminance,
		);
		self.draw_mask_content(e, mask, bounds, m, frame);
		e.scene.pop_layer();
	}

	fn draw_mask_content(
		&self,
		e: &mut Emitter<'_>,
		mask: &Mask,
		bounds: Rect,
		m: Affine2,
		frame: Frame,
	) {
		let region = mask.step.rect;
		if region.transform(&m).intersects(&bounds) {
			emit::push_rect_clip(e.scene, region, m);
			self.replay(e, mask.content, m * mask.step.content.local, frame.clip(region, m));
			if let Some(i) = mask.step.nested {
				self.draw_mask(e, &self.masks[i], bounds, m, frame);
			}
			e.scene.pop_clip();
		}
	}

	#[expect(
		clippy::too_many_arguments,
		reason = "resolved SVG coverage, placement and paint order"
	)]
	fn outline(
		&self,
		e: &mut Emitter<'_>,
		path: &Path,
		fill: Option<&ResolvedFill<Brush>>,
		stroke: Option<&ResolvedStroke<Brush>>,
		order: PaintOrder,
		m: Affine2,
		frame: Frame,
		edges: gfx::Edges,
		opacity: f32,
	) {
		let fill = |e: &mut Emitter<'_>| {
			if let Some(fill) = fill {
				self.coverage(
					e,
					path,
					fill.rule,
					None,
					m,
					Affine2::IDENTITY,
					frame,
					&fill.paint,
					fill.opacity * opacity,
					edges,
				);
			}
		};
		let stroke = |e: &mut Emitter<'_>| {
			if let Some(stroke) = stroke {
				let transformed;
				let (path, placement, paint_map) = if stroke.viewport_space {
					let world = frame.world * m;
					let Some(path) = path.transformed(&world) else {
						return;
					};
					transformed = path;
					(&transformed, frame.world.inverse(), world)
				} else {
					(path, m, Affine2::IDENTITY)
				};
				self.coverage(
					e,
					path,
					gfx::FillRule::NonZero,
					Some(&stroke.style),
					placement,
					paint_map,
					frame,
					&stroke.paint,
					stroke.opacity * opacity,
					edges,
				);
			}
		};
		match order {
			PaintOrder::FillAndStroke => {
				fill(e);
				stroke(e);
			},
			PaintOrder::StrokeAndFill => {
				stroke(e);
				fill(e);
			},
		}
	}

	#[expect(clippy::too_many_arguments, reason = "resolved SVG coverage and paint placement")]
	fn coverage(
		&self,
		e: &mut Emitter<'_>,
		path: &Path,
		rule: gfx::FillRule,
		stroke: Option<&StrokeStyle>,
		m: Affine2,
		paint_map: Affine2,
		frame: Frame,
		brush: &Brush,
		opacity: f32,
		edges: gfx::Edges,
	) {
		if opacity <= 0.0 {
			return;
		}
		let prepared = stroke.map(|stroke| gfx::prepare_stroke(path, stroke));
		let draw = |scene: &mut gfx::Scene, paint: &gfx::Paint| {
			emit::draw_outlined(scene, path, rule, prepared.as_ref(), m, paint, edges);
		};
		if let Brush::Pattern { tile, map } = brush {
			let bounds = prepared
				.as_ref()
				.map_or_else(|| path.bounds(), |stroke| stroke.bounds(path));
			self.pattern_draw(
				e,
				&self.patterns[*tile],
				m * paint_map * *map,
				bounds.transform(&m),
				frame,
				opacity,
				draw,
			);
		} else if let Some(paint) = brush.native(paint_map, opacity) {
			draw(e.scene, &paint);
		}
	}

	#[expect(clippy::too_many_arguments, reason = "resolved pattern tile and coverage packet")]
	fn pattern_draw(
		&self,
		e: &mut Emitter<'_>,
		tile: &Tile,
		m: Affine2,
		mut bounds: Rect,
		frame: Frame,
		opacity: f32,
		coverage: impl FnOnce(&mut gfx::Scene, &gfx::Paint),
	) {
		let inverse = m.inverse();
		if !inverse.is_finite() || tile.content.first.is_none() {
			return;
		}
		if let Some(visible) = frame.visible {
			bounds = bounds.intersect(&visible.transform(&frame.world.inverse()));
		}
		let pattern = Pattern {
			bounds,
			coverage: bounds.transform(&inverse),
			tile: tile.step.rect,
			transform: m,
			opacity,
			tile_clip: None,
		};
		if let Some(tiles) = pattern.begin(e.scene) {
			for placement in tiles.placements() {
				let rect = tiles.push_clip(e.scene, placement);
				self.replay(
					e,
					tile.content,
					placement * tile.step.content.local,
					frame.clip(rect, placement),
				);
				e.scene.pop_clip();
			}
			tiles.finish(e.scene, coverage);
		}
	}
}
