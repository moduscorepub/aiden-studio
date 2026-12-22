use std::{
	borrow::Cow,
	cell::{Cell, OnceCell, RefCell},
};

use aiden_hash::HashMap;
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_path::{Path, PathData};
use aiden_svg::{
	PreserveAspectRatio,
	eval::{Attr, Element, Host, Outline, OutlineKey, ResourceKey, Style, StyleColor},
	units::{UnitsContext, parse_url_id},
};

use super::{
	super::url_image::{UrlCache, UrlImage},
	scene::filters::Filter,
	shaper::Cursor,
};
use crate::{
	Atom, AttrValue, ComputedStyle, Document, Node, NodeId, NodeKind,
	css::{FontLengthMetrics, Keyword, LengthContext, Property as P, Value},
	font_metrics::{self, FontSource, LengthSource},
	gfx, style,
	text::FontSystem,
};

#[cfg(test)]
mod tests;

thread_local! {
	/// The atom of every SVG attribute, indexed by its discriminant.
	static ATOMS: Box<[Atom]> = Attr::TEXTS.iter().map(|&text| Atom::new(text)).collect();
}

/// The stored value, used as the dependency key of retained SVG geometry.
fn attr_value(node: &Node, name: Attr) -> Option<&AttrValue> {
	node.attr(ATOMS.with(|atoms| atoms[name as usize]))
}

/// The geometry cached per DOM node, dropped with that node.
#[derive(Default)]
pub struct CachedPath {
	shape:   Option<KeptShape>,
	view:    Option<([Option<AttrValue>; 2], View)>,
	filters: Option<Box<FilterCache>>,
}

type View = Option<(Rect, PreserveAspectRatio)>;

#[derive(Default)]
struct FilterCache {
	entries: HashMap<ResourceKey<NodeId>, CachedFilter>,
	swept:   u64,
}

struct CachedFilter {
	resolved:   (Filter, Rect),
	generation: [u64; 4],
	used:       Cell<u64>,
}

struct KeptShape {
	attrs:  [Option<AttrValue>; 4],
	input:  OutlineKey,
	data:   Option<PathData>,
	path:   Option<Path>,
	bounds: Rect,
}

/// SVG nodes' geometry, shared by paint and read-only document queries.
pub type Paths = RefCell<HashMap<NodeId, CachedPath>>;

/// Short reborrows of the frame resources shared by evaluator callbacks.
pub(super) struct FrameImages<'a> {
	pub(super) fonts: RefCell<&'a mut FontSystem>,
	upload:           RefCell<(&'a mut UrlCache, &'a mut gfx::Renderer)>,
	gpu:              &'a gfx::Gpu,
	frame:            u64,
}

impl<'a> FrameImages<'a> {
	pub(super) const fn new(
		fonts: &'a mut FontSystem,
		urls: &'a mut UrlCache,
		renderer: &'a mut gfx::Renderer,
		gpu: &'a gfx::Gpu,
		frame: u64,
	) -> Self {
		Self { fonts: RefCell::new(fonts), upload: RefCell::new((urls, renderer)), gpu, frame }
	}

	pub(super) fn get(&self, href: &str) -> Option<UrlImage> {
		let mut upload = self.upload.borrow_mut();
		let (urls, renderer) = &mut *upload;
		urls.get(href, None, &mut self.fonts.borrow_mut(), self.gpu, renderer, self.frame)
	}
}

type LoadImage<'a> = dyn Fn(&str) -> Option<UrlImage> + 'a;

enum Images<'a> {
	Cached(&'a UrlCache),
	Loading(&'a LoadImage<'a>),
}

/// Exposes a live SVG subtree to the evaluator.
pub(super) struct Dom<'a> {
	/// Document supplying nodes and computed styles.
	pub(super) doc:           &'a Document,
	/// SVG viewport being drawn, or the box using an SVG resource.
	pub(super) root:          NodeId,
	/// Native effects resolve against the target box, including an outer svg.
	pub(super) box_resources: bool,
	/// Per-node geometry cache.
	pub(super) paths:         &'a Paths,
	/// Current text subtree shared with the shaper.
	pub(super) text:          &'a Cursor,
	images:                   Images<'a>,
	reads:                    Option<&'a crate::tree::FragmentReads>,
	source:                   LengthSource<'a>,
	root_style:               UsedStyle<'a>,
}

impl<'a> Dom<'a> {
	pub(super) fn new(
		doc: &'a Document,
		root: NodeId,
		paths: &'a Paths,
		text: &'a Cursor,
		fonts: FontSource<'a>,
	) -> Self {
		let source = LengthSource { memos: &doc.styles.length_memos, fonts };
		let css = &*doc.node(doc.root()).style.computed;
		let root_style = UsedStyle {
			doc,
			scope: root,
			css: Cow::Borrowed(css),
			viewport: doc.viewport,
			root: false,
			zoom: css.zoom(),
			mask: None,
			source,
			metrics: OnceCell::new(),
		};
		Self {
			doc,
			root,
			paths,
			text,
			images: Images::Cached(&doc.paint.caches.urls),
			box_resources: false,
			reads: None,
			source,
			root_style,
		}
	}

	pub(super) const fn with_fragment_reads(
		mut self,
		reads: &'a crate::tree::FragmentReads,
	) -> Self {
		self.reads = Some(reads);
		self
	}

	pub(super) const fn with_cached_images(mut self, urls: &'a UrlCache) -> Self {
		self.images = Images::Cached(urls);
		self
	}

	fn filter_generation(&self, definition: NodeId, body: Option<NodeId>) -> [u64; 4] {
		let fonts = match self.source.fonts {
			FontSource::Document(fonts) => fonts.cascade_generation(),
			FontSource::Paint(fonts) => fonts.borrow_fonts().cascade_generation(),
		};
		[
			// Includes filter href/ID changes, attributes, and definition styles.
			self.doc.structure_generation(),
			// Also detect paint-only animations, which need not change document
			// generation.
			self.doc.node(definition).paint.generation,
			body
				.filter(|&node| self.doc.contains(node))
				.map_or(0, |node| self.doc.node(node).paint.generation),
			fonts,
		]
	}

	pub(super) fn cached_filter(&self, key: ResourceKey<NodeId>) -> Option<(Filter, Rect)> {
		let definition = *key.node();
		let paths = self.paths.borrow();
		let cached = paths
			.get(&definition)?
			.filters
			.as_ref()?
			.entries
			.get(&key)?;
		let generation = self.filter_generation(definition, cached.resolved.0.definition_body());
		if cached.generation != generation {
			return None;
		}
		cached.used.set(self.doc.paint.frame);
		Some(cached.resolved.clone())
	}

	pub(super) fn cache_filter(&self, key: ResourceKey<NodeId>, resolved: &(Filter, Rect)) {
		let definition = *key.node();
		let generation = self.filter_generation(definition, resolved.0.definition_body());
		let frame = self.doc.paint.frame;
		let mut paths = self.paths.borrow_mut();
		let cache = paths
			.entry(definition)
			.or_default()
			.filters
			.get_or_insert_with(Default::default);
		if cache.swept != frame {
			cache.entries.retain(|_, entry| {
				entry.generation == generation && entry.used.get().saturating_add(1) >= frame
			});
			cache.swept = frame;
		}
		cache.entries.insert(key, CachedFilter {
			resolved: resolved.clone(),
			generation,
			used: Cell::new(frame),
		});
	}

	pub(super) const fn with_image_loader(mut self, load: &'a LoadImage<'a>) -> Self {
		self.images = Images::Loading(load);
		self
	}
}

/// Computed style and SVG-specific context for an evaluated node.
pub(super) struct UsedStyle<'doc> {
	doc:      &'doc Document,
	scope:    NodeId,
	css:      Cow<'doc, ComputedStyle>,
	viewport: Size,
	root:     bool,
	zoom:     f32,
	mask:     Option<&'doc str>,
	source:   LengthSource<'doc>,
	metrics:  OnceCell<FontLengthMetrics>,
}

impl Style for UsedStyle<'_> {
	fn get(&self, property: P) -> &Value {
		const NONE: Value = Value::Keyword(Keyword::None);
		const NORMAL: Value = Value::Keyword(Keyword::Normal);
		const OPAQUE: Value = Value::Number(1.0);
		// The outer node is also a CSS box. Its box layer already applies these
		// effects; fragment clip/mask references still address its SVG content.
		if self.root {
			match property {
				P::Opacity => return &OPAQUE,
				P::MixBlendMode | P::Isolation => return &NORMAL,
				P::Filter | P::BackdropFilter => return &NONE,
				P::ClipPath if matches!(self.css.get(property), Value::ClipPath(_)) => return &NONE,
				P::MaskImage if !super::super::background::svg_content_mask(&self.css) => return &NONE,
				_ => {},
			}
		}
		if property == P::PointerEvents && self.css.is(property, Keyword::AidenWheel) {
			return &NONE;
		}
		self.css.get(property)
	}

	fn local_reference(&self, property: P) -> Option<&str> {
		if property == P::MaskImage {
			self.mask.and_then(parse_url_id)
		} else {
			None
		}
	}

	fn viewport(&self) -> Size {
		self.viewport
	}

	fn font_size(&self) -> f32 {
		self.css.font_size() / self.zoom
	}

	fn font_length_metrics(&self) -> FontLengthMetrics {
		*self.metrics.get_or_init(|| {
			self
				.doc
				.styles
				.svg_font_readers
				.borrow_mut()
				.insert(self.scope);
			self
				.source
				.resolve(style::upright_zero(|p| self.css.get(p)), || {
					let mut face = style::font_selection(|p| self.css.get(p));
					face.size = self.font_size();
					face
				})
		})
	}

	fn note_root_length(&self) {
		self
			.doc
			.styles
			.svg_root_readers
			.borrow_mut()
			.insert(self.scope);
	}

	fn explicit_line_height(&self) -> Option<f32> {
		font_metrics::line_height(&self.css).map(|height| height / self.zoom)
	}

	fn current_color(&self) -> StyleColor {
		StyleColor::Concrete(self.css.color(P::Color))
	}

	fn text_ink(&self) -> aiden_svg::eval::TextInk {
		super::super::text::TextInk::new(&self.css).into_svg()
	}

	fn length_context(&self, percent_base: f32) -> LengthContext {
		let root = &self.doc.node(self.doc.root()).style.computed;
		LengthContext {
			em: self.font_size(),
			rem: root.font_size() / root.zoom(),
			line_height: self.explicit_line_height(),
			root_line_height: font_metrics::line_height(root).map(|height| height / root.zoom()),
			viewport_vertical: style::text_writing_mode(root).is_vertical(),
			viewport_width: self.viewport.w,
			viewport_height: self.viewport.h,
			percent_base,
		}
	}
}

impl Host for Dom<'_> {
	type Computed<'doc>
		= UsedStyle<'doc>
	where
		Self: 'doc;
	type Image = UrlImage;
	type Node = NodeId;

	fn kind(&self, node: NodeId) -> Element {
		match &self.doc.node(node).kind {
			NodeKind::Text(_) => Element::Characters,
			NodeKind::Element(tag) => tag.svg_element().unwrap_or(Element::Foreign),
		}
	}

	fn children(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
		self.doc.children(node).iter().copied()
	}

	fn parent(&self, node: NodeId) -> Option<NodeId> {
		(self.root != node).then(|| self.doc.parent(node)).flatten()
	}

	fn compare_order(&self, a: NodeId, b: NodeId) -> std::cmp::Ordering {
		self.doc.compare_tree_order(a, b)
	}

	fn attr(&self, node: NodeId, name: Attr) -> Option<Cow<'_, str>> {
		attr_value(self.doc.node(node), name)?.text()
	}

	fn number_or(
		&self,
		node: NodeId,
		name: Attr,
		parse: impl FnOnce(&str) -> Option<f32>,
	) -> Option<f32> {
		match attr_value(self.doc.node(node), name)? {
			#[expect(clippy::cast_possible_truncation, reason = "SVG lengths use f32 coordinates")]
			AttrValue::Num(n) => Some(*n as f32),
			AttrValue::Str(s) => parse(s),
			AttrValue::Bool(_) => None,
		}
	}

	fn begin_text(&self, node: NodeId) {
		self.text.begin(node);
	}

	fn characters(&self, node: NodeId) -> Option<&str> {
		let NodeKind::Text(text) = &self.doc.node(node).kind else {
			return None;
		};
		Some(text)
	}

	fn lookup(&self, id: &str) -> Option<NodeId> {
		if let Some(reads) = self.reads {
			reads.id(self.doc, id);
		}
		self.doc.get_element_by_id(id)
	}

	fn languages(&self) -> impl Iterator<Item = &str> + '_ {
		let language = self
			.doc
			.node(self.doc.root())
			.attr(crate::Atom::new("lang"));
		match language {
			Some(AttrValue::Str(lang)) => Some(lang.as_ref()),
			_ => None,
		}
		.into_iter()
	}

	fn document_root_style(&self) -> Option<&dyn Style> {
		Some(&self.root_style)
	}

	fn style<'doc>(
		&'doc self,
		node: NodeId,
		parent: Option<&UsedStyle<'doc>>,
		units: &UnitsContext,
		instance: bool,
	) -> UsedStyle<'doc> {
		let n = self.doc.node(node);
		let css = match parent.filter(|parent| {
			instance || n.style.computed.reads_viewport || matches!(parent.css, Cow::Owned(_))
		}) {
			Some(parent) => Cow::Owned(style::svg_instance_style(
				self.doc,
				node,
				&parent.css,
				units.viewport,
				self.source,
			)),
			None => Cow::Borrowed(&*n.style.computed),
		};
		let mask = match attr_value(n, Attr::Mask) {
			Some(AttrValue::Str(value)) => Some(value.as_ref()),
			_ => None,
		};
		let root = node == self.root && !self.box_resources;
		let zoom = if root { css.zoom() } else { 1.0 };
		UsedStyle {
			doc: self.doc,
			scope: self.root,
			css,
			viewport: units.viewport,
			root,
			zoom,
			mask,
			source: self.source,
			metrics: OnceCell::new(),
		}
	}

	fn image(&self, _node: NodeId, href: &str) -> Option<(UrlImage, Size)> {
		let href = href.trim();
		if href.is_empty() || href.starts_with('#') {
			return None;
		}
		if let Some(reads) = self.reads {
			reads.url(self.doc, href);
		}
		let image = match self.images {
			Images::Cached(urls) => urls.cached(href),
			Images::Loading(load) => load(href),
		}?;
		let size = image.size();
		Some((image, size))
	}

	fn has_extension_transform(&self, node: NodeId) -> bool {
		super::super::look::Look::of_node(self.doc.node(node)).transforms != 0
	}

	fn extension_transform(&self, node: NodeId, origin: Vec2) -> Option<Affine2> {
		let set = super::super::look::Look::of_node(self.doc.node(node)).transforms;
		crate::extension::transform(self.doc, node, origin, set).and_then(super::affine)
	}

	fn view(&self, node: NodeId, parse: impl FnOnce() -> View) -> View {
		let n = self.doc.node(node);
		let values = [attr_value(n, Attr::ViewBox), attr_value(n, Attr::PreserveAspectRatio)];
		values[0]?;
		let mut paths = self.paths.borrow_mut();
		let entry = paths.entry(node).or_default();
		if let Some((last, view)) = &entry.view
			&& last.each_ref().map(Option::as_ref) == values
		{
			return *view;
		}
		let view = parse();
		entry.view = Some((values.map(|value| value.cloned()), view));
		view
	}

	fn tight_bounds(&self, node: NodeId, path: &Path) -> Rect {
		self
			.paths
			.borrow()
			.get(&node)
			.and_then(|entry| entry.shape.as_ref())
			.map_or_else(|| path.tight_bounds(), |shape| shape.bounds)
	}

	fn outline(
		&self,
		node: NodeId,
		input: Outline<'_>,
		build: impl FnOnce() -> Option<Path>,
	) -> Option<Path> {
		let n = self.doc.node(node);
		let names = input.attributes();
		let values: [_; 4] = std::array::from_fn(|i| {
			let &name = names.get(i)?;
			match name {
				Attr::Width if input.size[0].is_some() => None,
				Attr::Height if input.size[1].is_some() => None,
				_ => attr_value(n, name),
			}
		});
		let data = input.path_data();
		let input = input.cache_key(values.map(|value| match value {
			Some(AttrValue::Str(value)) => Some(value.as_ref()),
			_ => None,
		}));
		let mut paths = self.paths.borrow_mut();
		let entry = paths.entry(node).or_default();
		if let Some(kept) = &entry.shape
			&& kept.input == input
			&& kept.data.as_ref() == data
			&& kept.attrs.each_ref().map(Option::as_ref) == values
		{
			return kept.path.clone();
		}
		let path = build();
		let kept = entry.shape.get_or_insert_with(|| KeptShape {
			attrs: [None, None, None, None],
			input,
			data: None,
			path: None,
			bounds: Rect::ZERO,
		});
		kept.attrs = values.map(|value| value.cloned());
		kept.input = input;
		kept.data = data.cloned();
		if path.as_ref().map(Path::segs) != kept.path.as_ref().map(Path::segs) {
			kept.bounds = path.as_ref().map_or(Rect::ZERO, Path::tight_bounds);
			kept.path = path;
		}
		kept.path.clone()
	}
}
