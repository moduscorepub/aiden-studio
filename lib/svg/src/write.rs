//! Serializes a resolved SVG scene to XML without external resource references.

use std::{borrow::Cow, fmt::Write as _, sync::Arc};

use aiden_color::Rgba8;
use aiden_filetype::{Class, FileType};
use aiden_hash::{HashMap, HashSet};
use aiden_math::{Affine2, Rect, Size};
use aiden_path::{FillRule, LineCap, LineJoin};
use aiden_xml::{Escape, SVG_NS, Writer as XmlWriter, XLINK_NS};

use crate::{
	options::{Indent, WriteOptions},
	tree::{
		Align, BaseGradient, BlendMode, ClipPath, Color, ColorChannel, ColorInterpolation,
		ColorMatrixKind, CompositeOperator, EdgeMode, Filter, FilterImageKind, FilterInput,
		FilterKind, FilterPrimitive, Group, ImageKind, ImageNode, ImageRendering, LightSource,
		LinearGradient, Mask, MaskType, MorphologyOperator, Node, Paint, PathNode, Pattern,
		PreserveAspectRatio, RadialGradient, ShapeRendering, SpreadMethod, TextNode,
		TransferFunction, Tree, TurbulenceKind,
	},
};

/// Writes the resolved scene as a standalone SVG document.
///
/// Shared effects and paint servers are emitted once, and text is written as
/// vector outlines, so the resulting document does not require the original
/// fonts.
pub fn to_svg_string(tree: &Tree, opt: &WriteOptions) -> String {
	write_document(tree, opt, opt.indent, opt.background)
}

/// Appends resolved ink to an SVG, keeping its paint-server IDs distinct
/// from other fragments and writing directly into the caller's buffer.
pub(crate) fn append_group(out: &mut String, group: &Group, precision: u8) {
	let mut defs = Definitions::default();
	defs.group(group);
	defs.assign_ids();
	let opt = WriteOptions {
		id_prefix: (!defs.items.is_empty() || !defs.reserved_ids.is_empty())
			.then(|| format!("glyph{}-", out.len())),
		coordinates_precision: precision,
		transforms_precision: precision,
		indent: Indent::None,
		..WriteOptions::default()
	};
	let mut xml = XmlWriter::default();
	*xml.raw_mut() = std::mem::take(out);
	let mut w = Writer { xml, opt: &opt, defs: &defs };
	w.definitions();
	w.root(group);
	*out = w.xml.finish();
}

fn write_document(
	tree: &Tree,
	opt: &WriteOptions,
	indent: Indent,
	background: Option<Rgba8>,
) -> String {
	let mut defs = Definitions::default();
	defs.group(&tree.root);
	defs.assign_ids();
	let xml = XmlWriter::new(xml_indent(indent), xml_indent(opt.attributes_indent));
	let mut w = Writer { xml, opt, defs: &defs };
	w.start("svg");
	w.attr("xmlns", SVG_NS);
	if defs.has_xlink {
		w.attr("xmlns:xlink", XLINK_NS);
	}
	w.viewport(tree.size, tree.size);
	w.enter();
	w.definitions();
	if let Some(bg) = background {
		w.start("rect");
		w.nums(&[("width", tree.size.w), ("height", tree.size.h)]);
		w.display("fill", bg.rgb());
		if bg.a() < 255 {
			w.num("fill-opacity", f32::from(bg.a()) / 255.0);
		}
		w.empty();
	}
	w.root(&tree.root);
	w.end("svg");
	w.xml.finish()
}

#[derive(Clone, Copy)]
enum Definition<'a> {
	Linear(&'a Arc<LinearGradient>),
	Radial(&'a Arc<RadialGradient>),
	Pattern(&'a Arc<Pattern>),
	Clip(&'a Arc<ClipPath>),
	ClipGroup(&'a Group),
	Mask(&'a Arc<Mask>),
	Filter(&'a Arc<Filter>),
	FilterImage(&'a Group),
}

impl<'a> Definition<'a> {
	fn ptr(self) -> *const () {
		match self {
			Self::Linear(item) => Arc::as_ptr(item).cast(),
			Self::Radial(item) => Arc::as_ptr(item).cast(),
			Self::Pattern(item) => Arc::as_ptr(item).cast(),
			Self::Clip(item) => Arc::as_ptr(item).cast(),
			Self::Mask(item) => Arc::as_ptr(item).cast(),
			Self::Filter(item) => Arc::as_ptr(item).cast(),
			Self::FilterImage(item) | Self::ClipGroup(item) => std::ptr::from_ref(item).cast(),
		}
	}

	fn authored_id(self) -> &'a str {
		match self {
			Self::Linear(item) => &item.id,
			Self::Radial(item) => &item.id,
			Self::Pattern(item) => &item.id,
			Self::Clip(item) => &item.id,
			Self::Mask(item) => &item.id,
			Self::Filter(item) => &item.id,
			Self::FilterImage(item) => &item.id,
			Self::ClipGroup(_) => "",
		}
	}

	const fn numbering(self) -> (usize, &'static str) {
		match self {
			Self::Linear(_) => (0, "lg"),
			Self::Radial(_) => (1, "rg"),
			Self::Pattern(_) => (2, "pat"),
			Self::Clip(_) => (3, "cp"),
			Self::Mask(_) => (4, "m"),
			Self::Filter(_) => (5, "f"),
			Self::FilterImage(_) => (6, "fi"),
			Self::ClipGroup(_) => (7, "cg"),
		}
	}
}

#[derive(Default)]
struct Definitions<'a> {
	items:        Vec<(Definition<'a>, Cow<'a, str>)>,
	by_ptr:       HashMap<(usize, *const ()), usize>,
	reserved_ids: HashSet<&'a str>,
	has_xlink:    bool,
}

impl<'a> Definitions<'a> {
	fn add(&mut self, def: Definition<'a>) {
		let key = (def.numbering().0, def.ptr());
		let std::collections::hash_map::Entry::Vacant(entry) = self.by_ptr.entry(key) else {
			return;
		};
		entry.insert(self.items.len());
		self.items.push((def, Cow::Borrowed("")));
		match def {
			Definition::Pattern(pattern) => self.group(&pattern.root),
			Definition::Clip(clip) => {
				if let Some(inner) = &clip.clip_path {
					self.add(Definition::Clip(inner));
				}
				self.clip_group(&clip.root);
			},
			Definition::ClipGroup(group) => {
				if let Some(clip) = &group.clip_path {
					self.add(Definition::Clip(clip));
				}
				self.clip_children(group);
			},
			Definition::Mask(mask) => {
				if let Some(inner) = &mask.mask {
					self.add(Definition::Mask(inner));
				}
				self.group(&mask.root);
			},
			Definition::Filter(filter) => {
				for primitive in &filter.primitives {
					if let FilterKind::Image { data, .. } = &primitive.kind {
						self.has_xlink = true;
						if let FilterImageKind::Use(group) = data {
							self.add(Definition::FilterImage(group));
						}
					}
				}
			},
			Definition::FilterImage(group) => self.group_content(group),
			Definition::Linear(_) | Definition::Radial(_) => {},
		}
	}

	fn reserve_id(&mut self, id: &'a str) {
		if !id.is_empty() {
			self.reserved_ids.insert(id);
		}
	}

	fn group(&mut self, group: &'a Group) {
		self.reserve_id(&group.id);
		self.group_content(group);
	}

	fn group_content(&mut self, group: &'a Group) {
		if let Some(clip) = &group.clip_path {
			self.add(Definition::Clip(clip));
		}
		if let Some(mask) = &group.mask {
			self.add(Definition::Mask(mask));
		}
		for filter in &group.filters {
			self.add(Definition::Filter(filter));
		}
		for node in &group.children {
			match node {
				Node::Group(group) => self.group(group),
				Node::Path(path) => {
					self.reserve_id(&path.id);
					if let Some(fill) = &path.fill {
						self.paint(&fill.paint);
					}
					if let Some(stroke) = &path.stroke {
						self.paint(&stroke.paint);
					}
				},
				Node::Text(text) => {
					self.reserve_id(text_id(text));
					self.group_content(&text.flattened);
				},
				Node::Image(image) => {
					self.reserve_id(&image.id);
					match &image.kind {
						ImageKind::Svg(tree) => self.group(&tree.root),
						ImageKind::Raster(_) => self.has_xlink = true,
					}
				},
			}
		}
	}

	fn clip_group(&mut self, group: &'a Group) {
		self.reserve_id(&group.id);
		match (&group.clip_path, group.children.as_slice()) {
			(Some(clip), [Node::Path(path)]) => {
				self.add(Definition::Clip(clip));
				self.reserve_id(&path.id);
			},
			(Some(_), _) => self.add(Definition::ClipGroup(group)),
			(None, _) => self.clip_children(group),
		}
	}

	fn clip_children(&mut self, group: &'a Group) {
		for child in &group.children {
			match child {
				Node::Group(group) => self.clip_group(group),
				Node::Path(path) => self.reserve_id(&path.id),
				Node::Text(text) => self.clip_group(&text.flattened),
				Node::Image(_) => {},
			}
		}
	}

	fn paint(&mut self, paint: &'a Paint) {
		if let Some(def) = paint_definition(paint) {
			self.add(def);
		}
	}

	fn assign_ids(&mut self) {
		// Reserve authored IDs before generating any names: a later `lg1`
		// should not lose its name just because an anonymous gradient came first.
		for (def, id) in &mut self.items {
			let authored = def.authored_id();
			if !authored.is_empty() && self.reserved_ids.insert(authored) {
				*id = Cow::Borrowed(authored);
			}
		}
		let mut counters = [0_usize; 8];
		for (def, id) in &mut self.items {
			if id.is_empty() {
				let (kind, prefix) = def.numbering();
				loop {
					counters[kind] += 1;
					let candidate = format!("{prefix}{}", counters[kind]);
					if !self.reserved_ids.contains(candidate.as_str()) {
						*id = Cow::Owned(candidate);
						break;
					}
				}
			}
		}
	}

	fn id(&self, def: Definition<'_>) -> &str {
		&self.items[self.by_ptr[&(def.numbering().0, def.ptr())]].1
	}
}

struct Writer<'a, 'scene> {
	xml:  XmlWriter,
	opt:  &'a WriteOptions,
	defs: &'a Definitions<'scene>,
}

impl Writer<'_, '_> {
	fn start(&mut self, tag: &str) {
		self.xml.start(tag);
	}

	fn enter(&mut self) {
		self.xml.enter();
	}

	fn end(&mut self, tag: &str) {
		self.xml.end(tag);
	}

	fn empty(&mut self) {
		self.xml.empty();
	}

	fn attribute(&mut self, name: &str) {
		self.xml.attribute(name);
	}

	fn attr(&mut self, name: &str, value: &str) {
		self.xml.attr(name, value);
	}

	fn numbers(&mut self, name: &str, values: &[f32]) {
		self.attribute(name);
		write_numbers(self.xml.raw_mut(), values, self.opt.coordinates_precision);
		self.xml.raw_mut().push('"');
	}

	fn num(&mut self, name: &str, value: f32) {
		self.numbers(name, &[value]);
	}

	fn nums(&mut self, attrs: &[(&str, f32)]) {
		for &(name, value) in attrs {
			self.num(name, value);
		}
	}

	fn display(&mut self, name: &str, value: impl std::fmt::Display) {
		// Used only with numbers and Rgb8, whose Display output is XML-safe.
		self.attribute(name);
		write!(self.xml.raw_mut(), "{value}\"").expect("writing to a String cannot fail");
	}

	fn rect(&mut self, rect: Rect) {
		self.nums(&[("x", rect.x), ("y", rect.y), ("width", rect.w), ("height", rect.h)]);
	}

	fn viewport(&mut self, size: Size, view: Size) {
		self.nums(&[("width", size.w), ("height", size.h)]);
		self.numbers("viewBox", &[0.0, 0.0, view.w, view.h]);
	}

	fn definitions(&mut self) {
		if !self.defs.items.is_empty() {
			self.start("defs");
			self.enter();
			let defs = self.defs;
			for &(def, ref id) in &defs.items {
				self.definition(def, id);
			}
			self.end("defs");
		}
	}

	fn prefixed_id(&mut self, id: &str) {
		if let Some(prefix) = &self.opt.id_prefix {
			aiden_xml::escape(self.xml.raw_mut(), prefix, Escape::Attribute);
		}
		aiden_xml::escape(self.xml.raw_mut(), id, Escape::Attribute);
	}

	fn id(&mut self, id: &str) {
		if !id.is_empty() {
			self.attribute("id");
			self.prefixed_id(id);
			self.xml.raw_mut().push('"');
		}
	}

	fn url_value(&mut self, def: Definition<'_>) {
		self.xml.raw_mut().push_str("url(#");
		self.prefixed_id(self.defs.id(def));
		self.xml.raw_mut().push(')');
	}

	fn url(&mut self, name: &str, def: Definition<'_>) {
		self.attribute(name);
		self.url_value(def);
		self.xml.raw_mut().push('"');
	}

	fn transform(&mut self, name: &str, transform: Affine2) {
		if transform == Affine2::IDENTITY {
			return;
		}
		let values = transform.to_cols_array();
		let scale = [values[0], values[3]];
		let (function, args) = match values {
			[1.0, 0.0, 0.0, 1.0, _, _] => ("translate(", &values[4..]),
			[_, 0.0, 0.0, _, 0.0, 0.0] => ("scale(", scale.as_slice()),
			_ => ("matrix(", values.as_slice()),
		};
		self.attribute(name);
		self.xml.raw_mut().push_str(function);
		write_numbers(self.xml.raw_mut(), args, self.opt.transforms_precision);
		self.xml.raw_mut().push_str(")\"");
	}

	fn root(&mut self, group: &Group) {
		if group.id.is_empty()
			&& group.transform == Affine2::IDENTITY
			&& group.opacity == 1.0
			&& !group.is_isolated()
		{
			self.children(group);
		} else {
			self.group(group, &group.id);
		}
	}

	fn children(&mut self, group: &Group) {
		for node in &group.children {
			match node {
				Node::Group(group) => self.group(group, &group.id),
				Node::Path(path) => self.path(path),
				Node::Text(text) => self.group(&text.flattened, text_id(text)),
				Node::Image(image) => self.image(image),
			}
		}
	}

	fn group(&mut self, group: &Group, id: &str) {
		self.start("g");
		self.id(id);
		self.transform("transform", group.transform);
		if group.opacity != 1.0 {
			self.num("opacity", group.opacity);
		}
		let blend = group.blend_mode != BlendMode::Normal;
		if blend || group.isolate {
			self.attribute("style");
			if blend {
				self.xml.raw_mut().push_str("mix-blend-mode:");
				self.xml.raw_mut().push_str(blend_mode(group.blend_mode));
			}
			if group.isolate {
				if blend {
					self.xml.raw_mut().push(';');
				}
				self.xml.raw_mut().push_str("isolation:isolate");
			}
			self.xml.raw_mut().push('"');
		}
		if let Some(clip) = &group.clip_path {
			self.url("clip-path", Definition::Clip(clip));
		}
		if let Some(mask) = &group.mask {
			self.url("mask", Definition::Mask(mask));
		}
		if let Some((first, rest)) = group.filters.split_first() {
			self.attribute("filter");
			self.url_value(Definition::Filter(first));
			for filter in rest {
				self.xml.raw_mut().push(' ');
				self.url_value(Definition::Filter(filter));
			}
			self.xml.raw_mut().push('"');
		}
		if group.children.is_empty() {
			self.empty();
		} else {
			self.enter();
			self.children(group);
			self.end("g");
		}
	}

	fn clip_group(&mut self, group: &Group, parent: Affine2) {
		let transform = parent * group.transform;
		match (&group.clip_path, group.children.as_slice()) {
			(clip, [Node::Path(path)]) => {
				let id = if group.id.is_empty() {
					&path.id
				} else {
					&group.id
				};
				self.clip_outline(path, id, transform, clip.as_ref());
			},
			(Some(_), _) if !group.bounding_box.is_empty() => {
				// SVG forbids groups inside a clipPath. Clip an enclosing
				// rectangle to the group's already clipped silhouette.
				self.start("rect");
				self.id(&group.id);
				self.rect(group.bounding_box.outset(1.0));
				self.transform("transform", transform);
				self.url("clip-path", Definition::ClipGroup(group));
				self.empty();
			},
			(Some(_), _) => {},
			(None, _) => self.clip_children(group, transform),
		}
	}

	fn clip_children(&mut self, group: &Group, transform: Affine2) {
		for child in &group.children {
			match child {
				Node::Group(group) => self.clip_group(group, transform),
				Node::Path(path) => self.clip_outline(path, &path.id, transform, None),
				Node::Text(text) => self.clip_group(&text.flattened, transform),
				Node::Image(_) => {},
			}
		}
	}

	fn clip_outline(
		&mut self,
		path: &PathNode,
		id: &str,
		transform: Affine2,
		clip: Option<&Arc<ClipPath>>,
	) {
		if !path.visible {
			return;
		}
		self.start("path");
		self.id(id);
		self.transform("transform", transform);
		if let Some(clip) = clip {
			self.url("clip-path", Definition::Clip(clip));
		}
		if path
			.fill
			.as_ref()
			.is_some_and(|fill| fill.rule == FillRule::EvenOdd)
		{
			self.attr("clip-rule", "evenodd");
		}
		self.shape_rendering(path.rendering_mode);
		self.path_data(path);
		self.empty();
	}

	fn color(&mut self, attr: &str, color: Color) {
		match (color, self.opt.current_color) {
			(Color::Rgb(rgb), _) | (Color::Current, Some(rgb)) => self.display(attr, rgb),
			(Color::Current, None) => self.attr(attr, "currentColor"),
		}
	}

	fn paint(&mut self, attr: &str, paint: &Paint) {
		if let Paint::Color(color) = paint {
			self.color(attr, *color);
		} else if let Some(def) = paint_definition(paint) {
			self.url(attr, def);
		}
	}

	fn path(&mut self, path: &PathNode) {
		self.start("path");
		self.id(&path.id);
		if !path.visible {
			self.attr("visibility", "hidden");
		}
		if let Some(fill) = &path.fill {
			self.paint("fill", &fill.paint);
			if fill.opacity < 1.0 {
				self.num("fill-opacity", fill.opacity);
			}
			if fill.rule == FillRule::EvenOdd {
				self.attr("fill-rule", "evenodd");
			}
		} else {
			self.attr("fill", "none");
		}
		if let Some(stroke) = &path.stroke {
			self.paint("stroke", &stroke.paint);
			if stroke.opacity < 1.0 {
				self.num("stroke-opacity", stroke.opacity);
			}
			let style = &stroke.style;
			self.num("stroke-width", style.width);
			if style.cap != LineCap::Butt {
				self.attr("stroke-linecap", match style.cap {
					LineCap::Butt => "butt",
					LineCap::Round => "round",
					LineCap::Square => "square",
				});
			}
			if style.join != LineJoin::Miter {
				self.attr("stroke-linejoin", match style.join {
					LineJoin::Miter => "miter",
					LineJoin::MiterClip => "miter-clip",
					LineJoin::Round => "round",
					LineJoin::Bevel => "bevel",
				});
			}
			if style.miter_limit != 4.0 {
				self.num("stroke-miterlimit", style.miter_limit);
			}
			if let Some((lengths, offset)) = &style.dash {
				self.numbers("stroke-dasharray", lengths);
				if *offset != 0.0 {
					self.num("stroke-dashoffset", *offset);
				}
			}
		}
		if path.paint_order.stroke_first() {
			self.attr("paint-order", "stroke");
		}
		self.shape_rendering(path.rendering_mode);
		self.path_data(path);
		self.empty();
	}

	fn shape_rendering(&mut self, rendering: ShapeRendering) {
		self.attr("shape-rendering", match rendering {
			ShapeRendering::OptimizeSpeed => "optimizeSpeed",
			ShapeRendering::CrispEdges => "crispEdges",
			ShapeRendering::GeometricPrecision => "geometricPrecision",
		});
	}

	fn path_data(&mut self, path: &PathNode) {
		self.attribute("d");
		path
			.data
			.write_d(self.opt.coordinates_precision, self.xml.raw_mut());
		self.xml.raw_mut().push('"');
	}

	fn image(&mut self, image: &ImageNode) {
		let (svg, crop) = match &image.kind {
			ImageKind::Svg(tree) => (Some(tree), None),
			ImageKind::Raster(raster) => (None, raster.glyph_crop()),
		};
		if crop.is_some_and(|crop| crop.is_empty()) {
			return;
		}
		self.start(if svg.is_some() { "svg" } else { "image" });
		self.id(&image.id);
		if !image.visible {
			self.attr("visibility", "hidden");
		}
		self.attr("image-rendering", image_rendering(image.rendering_mode));
		self.attr("preserveAspectRatio", "none");
		if let Some(tree) = svg {
			self.viewport(image.size, tree.size);
			self.enter();
			self.root(&tree.root);
			self.end("svg");
		} else {
			let size = if let Some(crop) = crop {
				self.nums(&[("x", crop.x), ("y", crop.y)]);
				crop.size()
			} else {
				image.size
			};
			self.nums(&[("width", size.w), ("height", size.h)]);
			self.image_href(&image.kind);
			self.empty();
		}
	}

	fn image_href(&mut self, image: &ImageKind) {
		match image {
			ImageKind::Raster(raster) => {
				let bytes = raster.bytes();
				if !bytes.is_empty() {
					let mime = FileType::sniff(bytes)
						.filter(|kind| kind.class() == Class::Image)
						.map_or(aiden_filetype::mime::APPLICATION_OCTET_STREAM, FileType::mime);
					self.data_href(mime, bytes);
				}
			},
			ImageKind::Svg(tree) => {
				// Unlike an inline SVG node, feImage loads a standalone image
				// document, but only the exported root gets the backdrop.
				let svg = write_document(tree.as_ref(), self.opt, Indent::None, None);
				self.data_href(aiden_filetype::mime::IMAGE_SVG_XML, svg.as_bytes());
			},
		}
	}

	fn data_href(&mut self, mime: &str, data: &[u8]) {
		self.attribute("xlink:href");
		self.xml.raw_mut().push_str("data:");
		self.xml.raw_mut().push_str(mime);
		self.xml.raw_mut().push_str(";base64,");
		write_base64(self.xml.raw_mut(), data);
		self.xml.raw_mut().push('"');
	}

	fn definition(&mut self, def: Definition<'_>, id: &str) {
		match def {
			Definition::Linear(gradient) => {
				self.start("linearGradient");
				self.id(id);
				self.attr("gradientUnits", "userSpaceOnUse");
				self.nums(&[
					("x1", gradient.x1),
					("y1", gradient.y1),
					("x2", gradient.x2),
					("y2", gradient.y2),
				]);
				self.gradient(gradient);
				self.end("linearGradient");
			},
			Definition::Radial(gradient) => {
				self.start("radialGradient");
				self.id(id);
				self.attr("gradientUnits", "userSpaceOnUse");
				self.nums(&[
					("cx", gradient.cx),
					("cy", gradient.cy),
					("r", gradient.r),
					("fx", gradient.fx),
					("fy", gradient.fy),
					("fr", gradient.fr),
				]);
				self.gradient(gradient);
				self.end("radialGradient");
			},
			Definition::Pattern(pattern) => {
				self.start("pattern");
				self.id(id);
				self.attr("patternUnits", "userSpaceOnUse");
				self.rect(pattern.rect);
				self.transform("patternTransform", pattern.transform);
				self.enter();
				self.root(&pattern.root);
				self.end("pattern");
			},
			Definition::Clip(clip) => {
				self.start("clipPath");
				self.id(id);
				self.transform("transform", clip.transform);
				if let Some(inner) = &clip.clip_path {
					self.url("clip-path", Definition::Clip(inner));
				}
				self.enter();
				self.clip_group(&clip.root, Affine2::IDENTITY);
				self.end("clipPath");
			},
			Definition::ClipGroup(group) => {
				self.start("clipPath");
				self.id(id);
				if let Some(clip) = &group.clip_path {
					self.url("clip-path", Definition::Clip(clip));
				}
				self.enter();
				self.clip_children(group, Affine2::IDENTITY);
				self.end("clipPath");
			},
			Definition::Mask(mask) => {
				self.start("mask");
				self.id(id);
				self.attr("maskUnits", "userSpaceOnUse");
				self.rect(mask.rect);
				if mask.kind == MaskType::Alpha {
					self.attr("mask-type", "alpha");
				}
				if let Some(inner) = &mask.mask {
					self.url("mask", Definition::Mask(inner));
				}
				self.enter();
				self.root(&mask.root);
				self.end("mask");
			},
			Definition::Filter(filter) => {
				self.start("filter");
				self.id(id);
				self.attr("filterUnits", "userSpaceOnUse");
				self.rect(filter.rect);
				self.enter();
				for primitive in &filter.primitives {
					self.primitive(primitive);
				}
				self.end("filter");
			},
			Definition::FilterImage(group) => self.group(group, id),
		}
	}

	fn gradient(&mut self, gradient: &BaseGradient) {
		self.transform("gradientTransform", gradient.transform);
		if gradient.color_interpolation == ColorInterpolation::LinearRGB {
			self.attr("color-interpolation", "linearRGB");
		}
		self.attr("spreadMethod", match gradient.spread_method {
			SpreadMethod::Pad => "pad",
			SpreadMethod::Reflect => "reflect",
			SpreadMethod::Repeat => "repeat",
		});
		self.enter();
		for stop in &gradient.stops {
			self.start("stop");
			self.num("offset", stop.offset);
			self.color("stop-color", stop.color);
			self.num("stop-opacity", stop.opacity);
			self.empty();
		}
	}

	fn input(&mut self, name: &str, input: &FilterInput) {
		self.attr(name, match input {
			FilterInput::SourceGraphic => "SourceGraphic",
			FilterInput::SourceAlpha => "SourceAlpha",
			FilterInput::Reference(name) => name,
		});
	}

	fn inputs(&mut self, first: &FilterInput, second: &FilterInput) {
		self.input("in", first);
		self.input("in2", second);
	}

	fn flood(&mut self, color: Color, opacity: f32) {
		self.color("flood-color", color);
		self.num("flood-opacity", opacity);
	}

	fn primitive(&mut self, prim: &FilterPrimitive) {
		let tag = primitive_tag(&prim.kind);
		self.start(tag);
		self.rect(prim.rect);
		if prim.color_interpolation == ColorInterpolation::SRGB {
			self.attr("color-interpolation-filters", "sRGB");
		}
		if !prim.result.is_empty() {
			self.attr("result", &prim.result);
		}
		match &prim.kind {
			FilterKind::Blend { mode, input1, input2 } => {
				self.inputs(input1, input2);
				self.attr("mode", blend_mode(*mode));
			},
			FilterKind::ColorMatrix { input, kind } => {
				self.input("in", input);
				match kind {
					ColorMatrixKind::Matrix(values) => {
						self.attr("type", "matrix");
						self.numbers("values", values);
					},
					ColorMatrixKind::Saturate(saturation) => {
						self.attr("type", "saturate");
						self.num("values", *saturation);
					},
					ColorMatrixKind::HueRotate(angle) => {
						self.attr("type", "hueRotate");
						self.num("values", *angle);
					},
					ColorMatrixKind::LuminanceToAlpha => self.attr("type", "luminanceToAlpha"),
				}
			},
			FilterKind::ComponentTransfer { input, func_r, func_g, func_b, func_a } => {
				self.input("in", input);
				self.enter();
				self.transfer("feFuncR", func_r);
				self.transfer("feFuncG", func_g);
				self.transfer("feFuncB", func_b);
				self.transfer("feFuncA", func_a);
				self.end(tag);
				return;
			},
			FilterKind::Composite { operator, input1, input2 } => {
				self.inputs(input1, input2);
				self.attr("operator", match operator {
					CompositeOperator::Over => "over",
					CompositeOperator::In => "in",
					CompositeOperator::Out => "out",
					CompositeOperator::Atop => "atop",
					CompositeOperator::Xor => "xor",
					CompositeOperator::Lighter => "lighter",
					CompositeOperator::Arithmetic { .. } => "arithmetic",
				});
				if let CompositeOperator::Arithmetic { k1, k2, k3, k4 } = operator {
					self.nums(&[("k1", *k1), ("k2", *k2), ("k3", *k3), ("k4", *k4)]);
				}
			},
			FilterKind::ConvolveMatrix {
				input,
				order_x,
				order_y,
				kernel,
				kernel_unit_length,
				divisor,
				bias,
				target_x,
				target_y,
				edge_mode,
				preserve_alpha,
			} => {
				self.input("in", input);
				self.attribute("order");
				write!(self.xml.raw_mut(), "{order_x} {order_y}\"")
					.expect("writing to a String cannot fail");
				self.numbers("kernelMatrix", kernel);
				if let Some(unit) = kernel_unit_length {
					self.numbers("kernelUnitLength", unit);
				}
				self.nums(&[("divisor", *divisor), ("bias", *bias)]);
				self.display("targetX", target_x);
				self.display("targetY", target_y);
				self.attr("edgeMode", match edge_mode {
					EdgeMode::Duplicate => "duplicate",
					EdgeMode::Wrap => "wrap",
					EdgeMode::Mirror => "mirror",
					EdgeMode::None => "none",
				});
				if *preserve_alpha {
					self.attr("preserveAlpha", "true");
				}
			},
			FilterKind::DiffuseLighting {
				input,
				surface_scale,
				diffuse_constant,
				lighting_color,
				light_source,
			} => {
				self.input("in", input);
				self.nums(&[("surfaceScale", *surface_scale), ("diffuseConstant", *diffuse_constant)]);
				self.color("lighting-color", *lighting_color);
				self.enter();
				self.light(*light_source);
				self.end(tag);
				return;
			},
			FilterKind::SpecularLighting {
				input,
				surface_scale,
				specular_constant,
				specular_exponent,
				lighting_color,
				light_source,
			} => {
				self.input("in", input);
				self.nums(&[
					("surfaceScale", *surface_scale),
					("specularConstant", *specular_constant),
					("specularExponent", *specular_exponent),
				]);
				self.color("lighting-color", *lighting_color);
				self.enter();
				self.light(*light_source);
				self.end(tag);
				return;
			},
			FilterKind::DisplacementMap { input1, input2, scale, x_channel, y_channel } => {
				self.inputs(input1, input2);
				self.num("scale", *scale);
				self.attr("xChannelSelector", color_channel(*x_channel));
				self.attr("yChannelSelector", color_channel(*y_channel));
			},
			FilterKind::DropShadow { input, dx, dy, std_dev_x, std_dev_y, color, opacity } => {
				self.input("in", input);
				self.nums(&[("dx", *dx), ("dy", *dy)]);
				self.numbers("stdDeviation", &[*std_dev_x, *std_dev_y]);
				self.flood(*color, *opacity);
			},
			FilterKind::Flood { color, opacity } => self.flood(*color, *opacity),
			FilterKind::GaussianBlur { input, std_dev_x, std_dev_y } => {
				self.input("in", input);
				self.numbers("stdDeviation", &[*std_dev_x, *std_dev_y]);
			},
			FilterKind::Image { aspect, rendering_mode, data } => {
				self.aspect(*aspect);
				self.attr("image-rendering", image_rendering(*rendering_mode));
				match data {
					FilterImageKind::Image(image) => self.image_href(image),
					FilterImageKind::Use(group) => {
						self.attribute("xlink:href");
						self.xml.raw_mut().push('#');
						self.prefixed_id(self.defs.id(Definition::FilterImage(group)));
						self.xml.raw_mut().push('"');
					},
				}
			},
			FilterKind::Merge { inputs } => {
				self.enter();
				for input in inputs {
					self.start("feMergeNode");
					self.input("in", input);
					self.empty();
				}
				self.end(tag);
				return;
			},
			FilterKind::Morphology { input, operator, radius_x, radius_y } => {
				self.input("in", input);
				self.attr("operator", match operator {
					MorphologyOperator::Erode => "erode",
					MorphologyOperator::Dilate => "dilate",
				});
				self.numbers("radius", &[*radius_x, *radius_y]);
			},
			FilterKind::Offset { input, dx, dy } => {
				self.input("in", input);
				self.nums(&[("dx", *dx), ("dy", *dy)]);
			},
			FilterKind::Tile { input } => self.input("in", input),
			FilterKind::Turbulence {
				base_frequency_x,
				base_frequency_y,
				num_octaves,
				seed,
				stitch_tiles,
				kind,
			} => {
				self.numbers("baseFrequency", &[*base_frequency_x, *base_frequency_y]);
				self.display("numOctaves", num_octaves);
				self.display("seed", seed);
				if *stitch_tiles {
					self.attr("stitchTiles", "stitch");
				}
				self.attr("type", match kind {
					TurbulenceKind::FractalNoise => "fractalNoise",
					TurbulenceKind::Turbulence => "turbulence",
				});
			},
		}
		self.empty();
	}

	fn transfer(&mut self, tag: &str, function: &TransferFunction) {
		self.start(tag);
		match function {
			TransferFunction::Identity => self.attr("type", "identity"),
			TransferFunction::Table(values) => {
				self.attr("type", "table");
				self.numbers("tableValues", values);
			},
			TransferFunction::Discrete(values) => {
				self.attr("type", "discrete");
				self.numbers("tableValues", values);
			},
			TransferFunction::Linear { slope, intercept } => {
				self.attr("type", "linear");
				self.nums(&[("slope", *slope), ("intercept", *intercept)]);
			},
			TransferFunction::Gamma { amplitude, exponent, offset } => {
				self.attr("type", "gamma");
				self.nums(&[("amplitude", *amplitude), ("exponent", *exponent), ("offset", *offset)]);
			},
		}
		self.empty();
	}

	fn light(&mut self, light: LightSource) {
		match light {
			LightSource::Distant { azimuth, elevation } => {
				self.start("feDistantLight");
				self.nums(&[("azimuth", azimuth), ("elevation", elevation)]);
			},
			LightSource::Point { x, y, z } => {
				self.start("fePointLight");
				self.nums(&[("x", x), ("y", y), ("z", z)]);
			},
			LightSource::Spot {
				x,
				y,
				z,
				points_at_x,
				points_at_y,
				points_at_z,
				specular_exponent,
				limiting_cone_angle,
			} => {
				self.start("feSpotLight");
				self.nums(&[
					("x", x),
					("y", y),
					("z", z),
					("pointsAtX", points_at_x),
					("pointsAtY", points_at_y),
					("pointsAtZ", points_at_z),
					("specularExponent", specular_exponent),
				]);
				if let Some(angle) = limiting_cone_angle {
					self.num("limitingConeAngle", angle);
				}
			},
		}
		self.empty();
	}

	fn aspect(&mut self, aspect: PreserveAspectRatio) {
		self.attribute("preserveAspectRatio");
		if aspect.defer {
			self.xml.raw_mut().push_str("defer ");
		}
		self.xml.raw_mut().push_str(match aspect.align {
			Align::None => "none",
			Align::XMinYMin => "xMinYMin",
			Align::XMidYMin => "xMidYMin",
			Align::XMaxYMin => "xMaxYMin",
			Align::XMinYMid => "xMinYMid",
			Align::XMidYMid => "xMidYMid",
			Align::XMaxYMid => "xMaxYMid",
			Align::XMinYMax => "xMinYMax",
			Align::XMidYMax => "xMidYMax",
			Align::XMaxYMax => "xMaxYMax",
		});
		if aspect.align != Align::None && aspect.slice {
			self.xml.raw_mut().push_str(" slice");
		}
		self.xml.raw_mut().push('"');
	}
}

const fn paint_definition(paint: &Paint) -> Option<Definition<'_>> {
	match paint {
		Paint::Color(_) => None,
		Paint::LinearGradient(gradient) => Some(Definition::Linear(gradient)),
		Paint::RadialGradient(gradient) => Some(Definition::Radial(gradient)),
		Paint::Pattern(pattern) => Some(Definition::Pattern(pattern)),
	}
}

fn text_id(text: &TextNode) -> &str {
	if text.id.is_empty() {
		&text.flattened.id
	} else {
		&text.id
	}
}

const fn primitive_tag(kind: &FilterKind) -> &'static str {
	match kind {
		FilterKind::Blend { .. } => "feBlend",
		FilterKind::ColorMatrix { .. } => "feColorMatrix",
		FilterKind::ComponentTransfer { .. } => "feComponentTransfer",
		FilterKind::Composite { .. } => "feComposite",
		FilterKind::ConvolveMatrix { .. } => "feConvolveMatrix",
		FilterKind::DiffuseLighting { .. } => "feDiffuseLighting",
		FilterKind::SpecularLighting { .. } => "feSpecularLighting",
		FilterKind::DisplacementMap { .. } => "feDisplacementMap",
		FilterKind::DropShadow { .. } => "feDropShadow",
		FilterKind::Flood { .. } => "feFlood",
		FilterKind::GaussianBlur { .. } => "feGaussianBlur",
		FilterKind::Image { .. } => "feImage",
		FilterKind::Merge { .. } => "feMerge",
		FilterKind::Morphology { .. } => "feMorphology",
		FilterKind::Offset { .. } => "feOffset",
		FilterKind::Tile { .. } => "feTile",
		FilterKind::Turbulence { .. } => "feTurbulence",
	}
}

const fn blend_mode(mode: BlendMode) -> &'static str {
	match mode {
		BlendMode::Normal => "normal",
		BlendMode::PlusLighter => "plus-lighter",
		BlendMode::Multiply => "multiply",
		BlendMode::Screen => "screen",
		BlendMode::Overlay => "overlay",
		BlendMode::Darken => "darken",
		BlendMode::Lighten => "lighten",
		BlendMode::ColorDodge => "color-dodge",
		BlendMode::ColorBurn => "color-burn",
		BlendMode::HardLight => "hard-light",
		BlendMode::SoftLight => "soft-light",
		BlendMode::Difference => "difference",
		BlendMode::Exclusion => "exclusion",
		BlendMode::Hue => "hue",
		BlendMode::Saturation => "saturation",
		BlendMode::Color => "color",
		BlendMode::Luminosity => "luminosity",
	}
}

const fn color_channel(channel: ColorChannel) -> &'static str {
	match channel {
		ColorChannel::R => "R",
		ColorChannel::G => "G",
		ColorChannel::B => "B",
		ColorChannel::A => "A",
	}
}

const fn image_rendering(rendering: ImageRendering) -> &'static str {
	match rendering {
		ImageRendering::OptimizeQuality => "optimizeQuality",
		ImageRendering::OptimizeSpeed => "optimizeSpeed",
		ImageRendering::Smooth => "smooth",
		ImageRendering::HighQuality => "high-quality",
		ImageRendering::CrispEdges => "crisp-edges",
		ImageRendering::Pixelated => "pixelated",
	}
}

const fn xml_indent(indent: Indent) -> aiden_xml::Indent {
	match indent {
		Indent::None => aiden_xml::Indent::None,
		Indent::Spaces(width) => aiden_xml::Indent::Spaces(width),
		Indent::Tabs => aiden_xml::Indent::Tabs,
	}
}

fn write_numbers(out: &mut String, values: &[f32], precision: u8) {
	let precision = usize::from(precision);
	for (i, value) in values.iter().enumerate() {
		if i != 0 {
			out.push(' ');
		}
		let start = out.len();
		write!(out, "{value:.precision$}").expect("writing to a String cannot fail");
		let number = &out[start..];
		let number = if precision == 0 {
			number
		} else {
			number.trim_end_matches('0').trim_end_matches('.')
		};
		if number == "-0" {
			out.truncate(start);
			out.push('0');
		} else {
			out.truncate(start + number.len());
		}
	}
}

fn write_base64(out: &mut String, data: &[u8]) {
	const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let digit = |n: u8| char::from(ALPHABET[usize::from(n)]);
	out.reserve(data.len().div_ceil(3) * 4);
	let (chunks, remainder) = data.as_chunks::<3>();
	for &[a, b, c] in chunks {
		out.push(digit(a >> 2));
		out.push(digit((a & 3) << 4 | b >> 4));
		out.push(digit((b & 15) << 2 | c >> 6));
		out.push(digit(c & 63));
	}
	match *remainder {
		[a, b] => {
			out.push(digit(a >> 2));
			out.push(digit((a & 3) << 4 | b >> 4));
			out.push(digit((b & 15) << 2));
			out.push('=');
		},
		[a] => {
			out.push(digit(a >> 2));
			out.push(digit((a & 3) << 4));
			out.push_str("==");
		},
		_ => {},
	}
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgb8;
	use aiden_path::PathBuilder;
	use aiden_xml::Document;

	use super::*;
	use crate::tree::{Fill, PaintOrder, Stop};

	fn shape(id: &str, paint: Paint) -> Node {
		let mut data = PathBuilder::default();
		data.parse("M1.234 -0.004L8 9L5 10Z");
		let bounds = data.tight_bounds().unwrap();
		let data = data.finish().unwrap();
		let fill = Fill { paint, opacity: 1.0, rule: FillRule::NonZero };
		let axis_raster = crate::AxisRaster::classify(&data, Some(&fill), None);
		Node::Path(Box::new(PathNode {
			axis_raster,
			id: id.into(),
			visible: true,
			fill: Some(fill),
			stroke: None,
			paint_order: PaintOrder::FillAndStroke,
			rendering_mode: ShapeRendering::GeometricPrecision,
			data,
			abs_transform: Affine2::IDENTITY,
			bounding_box: bounds,
			stroke_bounding_box: bounds,
		}))
	}

	fn tree(children: Vec<Node>) -> Tree {
		Tree { size: Size::new(12.345, 20.0), root: Group { children, ..Group::default() } }
	}

	fn gradient(id: &str) -> Paint {
		Paint::LinearGradient(Arc::new(LinearGradient {
			base: BaseGradient {
				id:                  id.into(),
				transform:           Affine2::IDENTITY,
				spread_method:       SpreadMethod::Pad,
				color_interpolation: ColorInterpolation::SRGB,
				stops:               vec![
					Stop { offset: 0.0, color: Color::Rgb(Rgb8::new(255, 0, 0)), opacity: 1.0 },
					Stop { offset: 1.0, color: Color::Rgb(Rgb8::new(0, 0, 255)), opacity: 1.0 },
				],
			},
			x1:   0.0,
			y1:   0.0,
			x2:   10.0,
			y2:   0.0,
		}))
	}

	#[test]
	fn serialized_xml_round_trips_attributes_at_requested_precision() {
		let mut tree = tree(vec![shape("a<&>\"'", Paint::Color(Color::Rgb(Rgb8::new(1, 2, 3))))]);
		tree.root.transform = Affine2::from_cols_array(&[1.0, 0.0, 0.0, 1.0, -0.004, 2.678]);
		let options = WriteOptions {
			coordinates_precision: 2,
			transforms_precision: 1,
			..WriteOptions::default()
		};
		let svg = to_svg_string(&tree, &options);
		let doc = Document::parse(&svg).unwrap();
		let root = doc.root_element();
		assert_eq!(root.tag_name().namespace(), Some(SVG_NS));
		assert_eq!(root.attribute("viewBox"), Some("0 0 12.35 20"));
		let group = root.children().find(|node| node.has_tag_name("g")).unwrap();
		assert_eq!(group.attribute("transform"), Some("translate(0 2.7)"));
		let path = group
			.children()
			.find(|node| node.has_tag_name("path"))
			.unwrap();
		assert_eq!(path.attribute("id"), Some("a<&>\"'"));
		assert_eq!(path.attribute("fill"), Some("#010203"));
		assert_eq!(path.attribute("d"), Some("M1.23 0L8 9L5 10Z"));
	}

	#[test]
	fn standalone_output_can_supply_its_host_color() {
		let tree = tree(vec![
			shape("host", Paint::Color(Color::Current)),
			shape("authored", Paint::Color(Color::Rgb(Rgb8::new(1, 2, 3)))),
		]);
		let assert_fills = |options, host| {
			let svg = to_svg_string(&tree, &options);
			let doc = Document::parse(&svg).unwrap();
			let mut paths = doc.descendants().filter(|n| n.has_tag_name("path"));
			assert_eq!(paths.next().unwrap().attribute("fill"), Some(host));
			assert_eq!(paths.next().unwrap().attribute("fill"), Some("#010203"));
		};
		assert_fills(WriteOptions::default(), "currentColor");
		assert_fills(
			WriteOptions { current_color: Some(Rgb8::new(4, 5, 6)), ..WriteOptions::default() },
			"#040506",
		);
	}

	#[test]
	fn backdrop_fills_the_root_viewbox_between_defs_and_content() {
		let mut tree = tree(vec![shape("content", gradient(""))]);
		tree.size = Size::new(12.5, 20.0);
		for (alpha, opacity) in [
			(None, None),
			(Some(255), None),
			(Some(128), Some(128.0_f32 / 255.0)),
			(Some(0), Some(0.0)),
		] {
			let options = alpha.map_or_else(WriteOptions::default, |alpha| WriteOptions {
				background: Some(Rgba8::new(4, 5, 6, alpha)),
				..WriteOptions::default()
			});
			let svg = to_svg_string(&tree, &options);
			let doc = Document::parse(&svg).unwrap();
			let root = doc.root_element();
			let mut children = root.children().filter(|node| node.is_element());
			assert!(children.next().unwrap().has_tag_name("defs"));
			if alpha.is_some() {
				let rect = children.next().unwrap();
				assert!(rect.has_tag_name("rect"));
				assert_eq!(rect.attribute("width"), Some("12.5"));
				assert_eq!(rect.attribute("height"), Some("20"));
				assert_eq!(rect.attribute("fill"), Some("#040506"));
				assert_eq!(
					rect
						.attribute("fill-opacity")
						.map(|value| value.parse::<f32>().unwrap()),
					opacity
				);
			}
			let content = children.next().unwrap();
			assert!(content.has_tag_name("path"));
			assert_eq!(content.attribute("id"), Some("content"));
			assert!(children.next().is_none());
		}
	}

	#[test]
	fn definition_ids_are_prefixed_shared_and_do_not_shadow_authored_ids() {
		let generated = gradient("");
		let authored = gradient("lg1");
		let tree =
			tree(vec![shape("lg2", generated.clone()), shape("", generated), shape("", authored)]);
		let svg = to_svg_string(&tree, &WriteOptions {
			id_prefix: Some("p-".into()),
			..WriteOptions::default()
		});
		let doc = Document::parse(&svg).unwrap();
		let ids: Vec<_> = doc
			.descendants()
			.filter(|n| n.has_tag_name("linearGradient"))
			.map(|n| n.attribute("id").unwrap())
			.collect();
		let fills: Vec<_> = doc
			.descendants()
			.filter(|n| n.has_tag_name("path"))
			.map(|n| n.attribute("fill").unwrap())
			.collect();
		assert_eq!(ids, ["p-lg3", "p-lg1"]);
		assert_eq!(fills, ["url(#p-lg3)", "url(#p-lg3)", "url(#p-lg1)"]);
	}

	#[test]
	fn compact_xml_stays_on_one_line_even_with_attribute_indentation() {
		let tree = tree(vec![shape("line\nbreak", gradient(""))]);
		let svg = to_svg_string(&tree, &WriteOptions {
			indent: Indent::None,
			attributes_indent: Indent::Tabs,
			..WriteOptions::default()
		});
		assert!(!svg.contains(['\n', '\r', '\t']));
		let doc = Document::parse(&svg).unwrap();
		let path = doc.descendants().find(|n| n.has_tag_name("path")).unwrap();
		assert_eq!(path.attribute("id"), Some("line\nbreak"));
		assert_eq!(path.parent_element(), Some(doc.root_element()));
	}

	#[test]
	fn text_writes_an_outline_group_without_text_elements() {
		let text = Node::Text(Box::new(TextNode {
			id:                  "label".into(),
			bounding_box:        Rect::ZERO,
			abs_bounding_box:    Rect::ZERO,
			stroke_bounding_box: Rect::ZERO,
			flattened:           Box::new(Group {
				children: vec![shape("", Paint::Color(Color::Rgb(Rgb8::new(0, 0, 0))))],
				..Group::default()
			}),
		}));
		let svg = to_svg_string(&tree(vec![text]), &WriteOptions::default());
		assert!(!svg.contains("<text"));
		let doc = Document::parse(&svg).unwrap();
		let path = doc.descendants().find(|n| n.has_tag_name("path")).unwrap();
		let group = path.parent_element().unwrap();
		assert!(group.has_tag_name("g"));
		assert_eq!(group.attribute("id"), Some("label"));
	}
}
