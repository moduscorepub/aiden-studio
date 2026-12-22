//! The resolved SVG scene: geometry, paint servers, images, text outlines, and
//! effects.

use std::{
	cell::OnceCell,
	fmt,
	ops::Deref,
	sync::{Arc, OnceLock},
};

use bytemuck::allocation::cast_vec;
use aiden_color::{PremulRgba8, Rgb8, Rgba8, filter, sampling::Sampling};
use aiden_math::{Affine2, Rect, Size};
use aiden_path::AxisPath;
use aiden_xml as xml;

use crate::{Error, FillRule, Options, ParseDepth, Path, StrokeStyle, WriteOptions, source_bytes};

/// The resolved, viewport-sized SVG scene.
#[derive(Clone, Debug)]
pub struct Tree {
	/// Intrinsic viewport size in CSS pixels.
	pub size: Size,
	/// Root of the visible scene.
	pub root: Group,
}

impl Tree {
	/// Parses a UTF-8 SVG source document, with bounded internal DTD entities.
	///
	/// # Errors
	///
	/// Returns an error for malformed XML, invalid SVG, or an exceeded parsing
	/// limit. Embedded SVG images that exceed the nesting limit are skipped.
	pub fn from_str(text: &str, opt: &Options<'_>) -> Result<Self, Error> {
		let _depth = ParseDepth::enter()?;
		Self::parse_str(text, opt)
	}

	fn parse_str(text: &str, opt: &Options<'_>) -> Result<Self, Error> {
		let xml_options = xml::ParsingOptions { allow_dtd: true, ..xml::ParsingOptions::default() };
		let doc =
			xml::Document::parse_with_options(text, xml_options).map_err(|error| match error {
				xml::Error::NodesLimitExceeded(_) => Error::ElementsLimitReached,
				_ => Error::Xml(error),
			})?;
		crate::eval::build_tree(&doc, opt)
	}

	/// Parses an SVG document from UTF-8 or gzip-compressed SVGZ bytes.
	///
	/// # Errors
	///
	/// Returns an error for invalid encoding, compression, or document content.
	pub fn from_data(data: &[u8], opt: &Options<'_>) -> Result<Self, Error> {
		let _depth = ParseDepth::enter()?;
		let data = source_bytes(data)?;
		let text = std::str::from_utf8(&data).map_err(|_| Error::NotAnUtf8Str)?;
		Self::parse_str(text, opt)
	}

	/// Resolves an already-parsed SVG XML document.
	///
	/// # Errors
	///
	/// Returns an error if the root is not an SVG, its size is invalid, or the
	/// conversion limit is exceeded.
	pub fn from_xml(doc: &xml::Document<'_>, opt: &Options<'_>) -> Result<Self, Error> {
		let _depth = ParseDepth::enter()?;
		crate::eval::build_tree(doc, opt)
	}

	/// Serializes the resolved tree to a standalone SVG document.
	pub fn to_svg_string(&self, opt: &WriteOptions) -> String {
		crate::write::to_svg_string(self, opt)
	}

	/// Returns the intrinsic viewport size in CSS pixels.
	pub const fn size(&self) -> Size {
		self.size
	}

	/// Returns the root of the visible scene.
	pub const fn root(&self) -> &Group {
		&self.root
	}

	/// Finds the first visible-scene descendant with a given nonempty ID.
	pub fn node_by_id(&self, id: &str) -> Option<&Node> {
		self.root.node_by_id(id)
	}
}

/// A node in a resolved scene, in document paint order.
#[derive(Clone, Debug)]
pub enum Node {
	/// A group that transforms or composites its descendants.
	Group(Box<Group>),
	/// A vector path, including basic shapes converted to paths.
	Path(Box<PathNode>),
	/// An embedded raster or vector image.
	Image(Box<ImageNode>),
	/// Shaped text with vector outlines.
	Text(Box<TextNode>),
}

impl Node {
	/// Returns the SVG ID, or an empty string if no ID was assigned.
	pub fn id(&self) -> &str {
		match self {
			Self::Group(node) => &node.id,
			Self::Path(node) => &node.id,
			Self::Image(node) => &node.id,
			Self::Text(node) => &node.id,
		}
	}

	/// Maps the node's local coordinates to document coordinates.
	pub fn abs_transform(&self) -> Affine2 {
		match self {
			Self::Group(node) => node.abs_transform,
			Self::Path(node) => node.abs_transform,
			Self::Image(node) => node.abs_transform,
			Self::Text(node) => node.flattened.abs_transform,
		}
	}

	/// Returns geometric bounds in local coordinates, excluding stroke and
	/// effects.
	pub fn bounding_box(&self) -> Rect {
		match self {
			Self::Group(node) => node.bounding_box,
			Self::Path(node) => node.bounding_box,
			Self::Image(node) => node.bounding_box,
			Self::Text(node) => node.bounding_box,
		}
	}

	/// Returns geometric bounds in document coordinates, excluding stroke and
	/// effects.
	pub fn abs_bounding_box(&self) -> Rect {
		match self {
			Self::Group(node) => node.abs_bounding_box,
			Self::Text(node) => node.abs_bounding_box,
			_ => self.bounding_box().transform(&self.abs_transform()),
		}
	}

	/// Returns bounds in local coordinates including stroke, but not effects.
	pub fn stroke_bounding_box(&self) -> Rect {
		match self {
			Self::Group(node) => node.stroke_bounding_box,
			Self::Path(node) => node.stroke_bounding_box,
			Self::Image(node) => node.bounding_box,
			Self::Text(node) => node.stroke_bounding_box,
		}
	}

	/// Returns the document-space compositing bounds, if they have positive
	/// area.
	pub fn abs_layer_bounding_box(&self) -> Option<Rect> {
		match self {
			Self::Group(group) => group.abs_layer_bounding_box,
			_ => nonempty(self.stroke_bounding_box())
				.and_then(|bounds| nonempty(bounds.transform(&self.abs_transform()))),
		}
	}
}

/// A compositing and transformation container for scene nodes.
#[derive(Clone, Debug)]
pub struct Group {
	/// SVG ID, or an empty string if absent.
	pub id:                     String,
	/// Maps the group's local coordinates into its parent's coordinates.
	pub transform:              Affine2,
	/// Maps the group's local coordinates into document coordinates.
	pub abs_transform:          Affine2,
	/// Group opacity, between zero and one inclusive.
	pub opacity:                f32,
	/// Blending with the group's backdrop.
	pub blend_mode:             BlendMode,
	/// Whether the group explicitly requests an isolated backdrop.
	pub isolate:                bool,
	/// Optional clip applied when compositing the group.
	pub clip_path:              Option<Arc<ClipPath>>,
	/// Optional mask applied when compositing the group.
	pub mask:                   Option<Arc<Mask>>,
	/// Filters applied to the group in order.
	pub filters:                Vec<Arc<Filter>>,
	/// Geometric bounds of the descendants in local coordinates, excluding
	/// strokes.
	pub bounding_box:           Rect,
	/// Geometric bounds of the descendants in document coordinates, excluding
	/// strokes.
	pub abs_bounding_box:       Rect,
	/// Bounds including descendant strokes, excluding effects, in local
	/// coordinates.
	pub stroke_bounding_box:    Rect,
	/// Local bounds of the compositing layer, including effects.
	pub layer_bounding_box:     Rect,
	/// Document-space bounds of the compositing layer, if it has positive area.
	pub abs_layer_bounding_box: Option<Rect>,
	/// Children in paint order.
	pub children:               Vec<Node>,
}

impl Default for Group {
	fn default() -> Self {
		Self {
			id:                     String::new(),
			transform:              Affine2::IDENTITY,
			abs_transform:          Affine2::IDENTITY,
			opacity:                1.0,
			blend_mode:             BlendMode::Normal,
			isolate:                false,
			clip_path:              None,
			mask:                   None,
			filters:                Vec::new(),
			bounding_box:           Rect::ZERO,
			abs_bounding_box:       Rect::ZERO,
			stroke_bounding_box:    Rect::ZERO,
			layer_bounding_box:     Rect::ZERO,
			abs_layer_bounding_box: None,
			children:               Vec::new(),
		}
	}
}

impl Group {
	/// Returns whether this group contains any direct children.
	pub const fn has_children(&self) -> bool {
		!self.children.is_empty()
	}

	/// Returns whether this group needs a separate compositing layer.
	pub fn is_isolated(&self) -> bool {
		self.opacity < 1.0
			|| self.blend_mode != BlendMode::Normal
			|| self.isolate
			|| self.clip_path.is_some()
			|| self.mask.is_some()
			|| !self.filters.is_empty()
	}

	/// Finds the first descendant with the given ID, in depth-first paint order.
	/// Does not search embedded images or resource subtrees.
	pub fn node_by_id(&self, id: &str) -> Option<&Node> {
		if id.is_empty() {
			return None;
		}
		self.find_descendant(id)
	}

	/// Calls `f` with each text descendant, in depth-first paint order. Does
	/// not search embedded images or resource subtrees.
	pub fn for_each_text<'a>(&'a self, f: &mut impl FnMut(&'a TextNode)) {
		for child in &self.children {
			match child {
				Node::Group(group) => group.for_each_text(f),
				Node::Text(text) => f(text),
				Node::Path(_) | Node::Image(_) => {},
			}
		}
	}

	fn find_descendant(&self, id: &str) -> Option<&Node> {
		self.children.iter().find_map(|child| {
			if child.id() == id {
				return Some(child);
			}
			match child {
				Node::Group(group) => group.find_descendant(id),
				_ => None,
			}
		})
	}

	/// Recomputes geometric, stroke, and layer bounds from the children,
	/// bottom-up.
	///
	/// The node transforms and leaf bounds must already be resolved, as must the
	/// bounds of any shared clip path. This does not mutate referenced
	/// resources.
	pub fn recompute_bounds(&mut self) {
		self.update_bounds();
	}

	fn update_bounds(&mut self) -> bool {
		let mut geometric = None;
		let mut absolute = None;
		let mut stroke = None;
		let mut layer = None;
		let from_document = OnceCell::new();
		let to_document = self.abs_transform;
		for child in &mut self.children {
			let (has_geometry, to_group, child_layer) = if let Node::Group(group) = child {
				let has_geometry = group.update_bounds();
				(has_geometry, group.transform, group.layer_bounding_box)
			} else {
				if let Node::Text(text) = child {
					text.flattened.update_bounds();
				}
				let child_transform = child.abs_transform();
				let to_group = if child_transform == to_document {
					Affine2::IDENTITY
				} else if to_document == Affine2::IDENTITY {
					child_transform
				} else {
					from_document
						.get_or_init(|| {
							let inverse = to_document.inverse();
							inverse.is_finite().then_some(inverse)
						})
						.map_or(Affine2::IDENTITY, |inverse| inverse * child_transform)
				};
				(true, to_group, child.stroke_bounding_box())
			};
			let to_local = |rect: Rect| {
				if to_group == Affine2::IDENTITY {
					rect
				} else {
					rect.transform(&to_group)
				}
			};
			if has_geometry {
				include(&mut geometric, to_local(child.bounding_box()));
				include(&mut absolute, child.abs_bounding_box());
				include(&mut stroke, to_local(child.stroke_bounding_box()));
			}
			if let Some(bounds) = nonempty(child_layer) {
				include(&mut layer, to_local(bounds));
			}
		}

		let mut filter_region = None;
		for filter in &self.filters {
			include(&mut filter_region, filter.rect);
		}
		let layer = if let Some(region) = filter_region {
			// Filters run before clipping and may use their whole region.
			Some(region)
		} else if let Some(clip) = &self.clip_path {
			layer.map(|bounds| {
				bounds.intersect(&clip.root.stroke_bounding_box.transform(&clip.transform))
			})
		} else {
			layer
		};

		self.bounding_box = geometric.unwrap_or(Rect::ZERO);
		self.abs_bounding_box = absolute.unwrap_or(Rect::ZERO);
		self.stroke_bounding_box = stroke.unwrap_or(Rect::ZERO);
		self.layer_bounding_box = layer.unwrap_or(Rect::ZERO);
		self.abs_layer_bounding_box = layer
			.and_then(nonempty)
			.and_then(|bounds| nonempty(bounds.transform(&to_document)));
		geometric.is_some()
	}
}

fn include(bounds: &mut Option<Rect>, rect: Rect) {
	*bounds = Some(bounds.map_or(rect, |bounds| bounds.union(&rect)));
}

fn nonempty(rect: Rect) -> Option<Rect> {
	(!rect.is_empty()).then_some(rect)
}

/// A resolved vector path or shape.
#[derive(Clone, Debug)]
pub struct PathNode {
	/// SVG ID, or an empty string if absent.
	pub id:                  String,
	/// Whether the path is visible under the computed `visibility` property.
	pub visible:             bool,
	/// Optional interior paint.
	pub fill:                Option<Fill>,
	/// Optional outline paint and styling.
	pub stroke:              Option<Stroke>,
	/// Relative order of the fill and stroke.
	pub paint_order:         PaintOrder,
	/// Rendering hint for the path.
	pub rendering_mode:      ShapeRendering,
	/// Path geometry in local coordinates.
	pub data:                Path,
	/// Optional preclassification for the unmasked solid CPU raster pass.
	pub axis_raster:         Option<AxisRaster>,
	/// Maps path coordinates into document coordinates.
	pub abs_transform:       Affine2,
	/// Geometric bounds in path coordinates, excluding stroke.
	pub bounding_box:        Rect,
	/// Bounds including stroke in path coordinates.
	pub stroke_bounding_box: Rect,
}

/// Tree-time classification for the direct axis-aligned CPU raster pass.
#[derive(Clone, Copy, Debug)]
pub struct AxisRaster {
	path_id:  u64,
	geometry: AxisPath,
}

impl AxisRaster {
	/// Preclassifies a resolved path and its paints for the solid axis-aligned
	/// CPU raster pass.
	pub fn classify(path: &Path, fill: Option<&Fill>, stroke: Option<&Stroke>) -> Option<Self> {
		let fill = fill.is_some_and(|f| matches!(f.paint, Paint::Color(_)));
		let stroke = stroke.is_some_and(Self::solid_stroke);
		if !fill && !stroke {
			return None;
		}
		let geometry = path.axis_path()?;
		if !stroke && !matches!(geometry, AxisPath::Rect(..)) {
			return None;
		}
		Some(Self { path_id: path.id(), geometry })
	}

	/// Returns the classification only while the original geometry is installed.
	pub fn geometry(self, path: &Path) -> Option<AxisPath> {
		(self.path_id == path.id()).then_some(self.geometry)
	}

	/// Whether the stroke's paint and style can use the unmasked fast pass.
	pub fn solid_stroke(stroke: &Stroke) -> bool {
		matches!(stroke.paint, Paint::Color(_))
			&& stroke.style.dash.is_none()
			&& stroke.style.width.is_finite()
			&& stroke.style.width >= 0.0
			&& stroke.style.miter_limit.is_finite()
			&& stroke.style.miter_limit >= 1.0
	}
}

/// An SVG fill paint and its coverage rule.
#[derive(Clone, Debug)]
pub struct Fill {
	/// The paint applied to the interior.
	pub paint:   Paint,
	/// Fill opacity, between zero and one inclusive.
	pub opacity: f32,
	/// Rule for determining the path interior.
	pub rule:    FillRule,
}

/// An SVG stroke paint and its outline geometry.
#[derive(Clone, Debug)]
pub struct Stroke {
	/// The paint applied to the stroke.
	pub paint:   Paint,
	/// Stroke opacity, between zero and one inclusive.
	pub opacity: f32,
	/// Used stroke geometry in path-local units, including the resolved effect
	/// of `vector-effect: non-scaling-stroke`.
	pub style:   StrokeStyle,
}

/// The color of a paint or filter, supplied by the SVG or by its drawing
/// context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
	/// A concrete sRGB color from the document.
	Rgb(Rgb8),
	/// `currentColor` whose value comes from outside the document.
	Current,
}

impl Color {
	/// Returns the authored color or substitutes the drawing context's current
	/// color.
	pub const fn resolve(self, current: Rgb8) -> Rgb8 {
		match self {
			Self::Rgb(color) => color,
			Self::Current => current,
		}
	}
}

/// A paint applied to fill or stroke a path.
#[derive(Clone, Debug)]
pub enum Paint {
	/// A flat color that may come from the drawing context.
	Color(Color),
	/// A gradient along a line.
	LinearGradient(Arc<LinearGradient>),
	/// A gradient interpolated between circles.
	RadialGradient(Arc<RadialGradient>),
	/// A repeating tile of vector content.
	Pattern(Arc<Pattern>),
}

/// A color and opacity at a position along a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
	/// Position along the gradient, between zero and one inclusive.
	pub offset:  f32,
	/// Stop color, resolved against the drawing context when needed.
	pub color:   Color,
	/// Stop opacity, between zero and one inclusive.
	pub opacity: f32,
}

/// How to sample the gradient outside its stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpreadMethod {
	/// Extend with the nearest endpoint color.
	#[default]
	Pad,
	/// Mirror each repetition of the gradient.
	Reflect,
	/// Loop the gradient without mirroring.
	Repeat,
}

/// Shared properties of a linear or radial gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseGradient {
	/// SVG ID, or an empty string if absent.
	pub id:                  String,
	/// Maps gradient coordinates into the painted node's local coordinates.
	pub transform:           Affine2,
	/// Sampling outside the gradient's endpoints.
	pub spread_method:       SpreadMethod,
	/// The color space in which stop colors are interpolated.
	pub color_interpolation: ColorInterpolation,
	/// Stops in ascending offset order.
	pub stops:               Vec<Stop>,
}

/// A gradient along the line from `(x1, y1)` to `(x2, y2)`.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearGradient {
	/// Properties shared by both gradient kinds.
	pub base: BaseGradient,
	/// X coordinate of the start point.
	pub x1:   f32,
	/// Y coordinate of the start point.
	pub y1:   f32,
	/// X coordinate of the end point.
	pub x2:   f32,
	/// Y coordinate of the end point.
	pub y2:   f32,
}

impl Deref for LinearGradient {
	type Target = BaseGradient;

	fn deref(&self) -> &BaseGradient {
		&self.base
	}
}

/// A gradient between a focal circle and an outer circle.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialGradient {
	/// Properties shared by both gradient kinds.
	pub base: BaseGradient,
	/// X coordinate of the outer circle center.
	pub cx:   f32,
	/// Y coordinate of the outer circle center.
	pub cy:   f32,
	/// Outer radius.
	pub r:    f32,
	/// X coordinate of the focal circle center.
	pub fx:   f32,
	/// Y coordinate of the focal circle center.
	pub fy:   f32,
	/// Focal radius.
	pub fr:   f32,
}

impl Deref for RadialGradient {
	type Target = BaseGradient;

	fn deref(&self) -> &BaseGradient {
		&self.base
	}
}

/// A resolved repeating vector paint tile.
#[derive(Clone, Debug)]
pub struct Pattern {
	/// SVG ID, or an empty string if absent.
	pub id:        String,
	/// Maps pattern coordinates into the painted node's local coordinates.
	pub transform: Affine2,
	/// Bounds of one tile in pattern coordinates.
	pub rect:      Rect,
	/// Content drawn into each tile.
	pub root:      Group,
}

/// A group of shapes restricting the painted area of a node.
#[derive(Clone, Debug)]
pub struct ClipPath {
	/// SVG ID, or an empty string if absent.
	pub id:        String,
	/// Maps clip coordinates into the clipped group's local coordinates.
	pub transform: Affine2,
	/// An additional clip intersected with this clip.
	pub clip_path: Option<Arc<Self>>,
	/// Clip geometry.
	pub root:      Group,
}

/// How rendered mask pixels become a coverage value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskType {
	/// Use alpha multiplied by luminance.
	#[default]
	Luminance,
	/// Use the alpha channel alone.
	Alpha,
}

/// A resolved alpha or luminance mask.
#[derive(Clone, Debug)]
pub struct Mask {
	/// SVG ID, or an empty string if absent.
	pub id:   String,
	/// Region of the mask in the masked group's local coordinates.
	pub rect: Rect,
	/// How to extract coverage from rendered mask pixels.
	pub kind: MaskType,
	/// An optional mask applied to this mask.
	pub mask: Option<Arc<Self>>,
	/// Geometry painted to produce the mask.
	pub root: Group,
}

/// A tightly packed premultiplied RGBA image supplied by a codec or renderer.
#[derive(Clone, Debug)]
pub struct Pixels {
	/// Image width in pixels.
	pub width:  u32,
	/// Image height in pixels.
	pub height: u32,
	/// Premultiplied pixels in row-major order.
	pub data:   Vec<PremulRgba8>,
}

impl Pixels {
	/// Unpremultiplies the pixels in place and returns their straight-alpha
	/// representation.
	pub fn into_straight(mut self) -> Vec<Rgba8> {
		for pixel in &mut self.data {
			pixel.0 = pixel.unpremultiply().0;
		}
		cast_vec(self.data)
	}
}

/// Host image decoding, separate from loading the SVG scene.
pub trait Codec: fmt::Debug + Send + Sync {
	/// Reads intrinsic dimensions without decompressing the pixels.
	fn probe(&self, bytes: &[u8]) -> Option<[u32; 2]>;

	/// Decodes the image into premultiplied pixels, or returns `None` if
	/// unsupported.
	fn decode(&self, bytes: &[u8]) -> Option<Pixels>;
}

/// Resolved image content.
#[derive(Clone, Debug)]
pub enum ImageKind {
	/// A raster image whose pixels are loaded only when drawn.
	Raster(Arc<RasterImage>),
	/// An embedded SVG document, kept as vectors.
	Svg(Box<Tree>),
}

type LoadGlyph = dyn Fn() -> Option<(Pixels, Rect)> + Send + Sync;

enum RasterSource {
	Encoded(Arc<[u8]>, Arc<dyn Codec>),
	Glyph(Box<LoadGlyph>),
	Pixels,
}

impl fmt::Debug for RasterSource {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Encoded(..) => f.write_str("Encoded"),
			Self::Glyph(_) => f.write_str("Glyph"),
			Self::Pixels => f.write_str("Pixels"),
		}
	}
}

#[derive(Debug)]
struct RasterPixels {
	pixels: Pixels,
	crop:   Option<Rect>,
}

#[derive(Debug)]
struct PixelEncoding {
	encode: fn(&Pixels) -> Vec<u8>,
	bytes:  OnceLock<Vec<u8>>,
}

/// A raster image with intrinsic dimensions and a decode cache shared by scene
/// clones.
#[derive(Debug)]
pub struct RasterImage {
	size:   [u32; 2],
	source: RasterSource,
	encode: Option<Box<PixelEncoding>>,
	pixels: OnceLock<Option<RasterPixels>>,
}

impl RasterImage {
	/// Probes the encoded payload now and retains the codec for lazy decoding.
	pub(crate) fn from_encoded(bytes: Arc<[u8]>, codec: &Arc<dyn Codec>) -> Option<Self> {
		let size = codec.probe(&bytes)?;
		Some(Self {
			size,
			source: RasterSource::Encoded(bytes, Arc::clone(codec)),
			encode: None,
			pixels: OnceLock::new(),
		})
	}

	/// Uses supplied premultiplied pixels without an encoded payload to
	/// serialize.
	pub fn from_pixels(pixels: Pixels) -> Self {
		Self {
			size:   [pixels.width, pixels.height],
			source: RasterSource::Pixels,
			encode: None,
			pixels: OnceLock::from(Some(RasterPixels { pixels, crop: None })),
		}
	}

	/// Retains a glyph's intrinsic dimensions and loads its pixels on demand.
	/// The loader also places the cropped pixels in the image's local units.
	pub fn from_glyph(
		size: [u32; 2],
		load: impl Fn() -> Option<(Pixels, Rect)> + Send + Sync + 'static,
		encode: fn(&Pixels) -> Vec<u8>,
	) -> Self {
		Self {
			size,
			source: RasterSource::Glyph(Box::new(load)),
			encode: None,
			pixels: OnceLock::new(),
		}
		.with_encoder(encode)
	}

	/// Supplies an encoder for a pixel-backed image when serialized as SVG.
	/// Drawing the image does not encode it.
	pub fn with_encoder(mut self, encode: fn(&Pixels) -> Vec<u8>) -> Self {
		self.encode = Some(Box::new(PixelEncoding { encode, bytes: OnceLock::new() }));
		self
	}

	/// Returns the original payload, or lazily encodes supplied pixels when an
	/// encoder was provided.
	pub fn bytes(&self) -> &[u8] {
		if let RasterSource::Encoded(bytes, _) = &self.source {
			return bytes;
		}
		let Some(encoding) = &self.encode else {
			return &[];
		};
		encoding
			.bytes
			.get_or_init(|| self.pixels().map_or_else(Vec::new, encoding.encode))
	}

	/// Returns the intrinsic dimensions in pixels without decoding.
	pub const fn size(&self) -> [u32; 2] {
		self.size
	}

	/// Returns premultiplied pixels, decoding once and caching failures.
	pub fn pixels(&self) -> Option<&Pixels> {
		Some(&self.load()?.pixels)
	}

	/// Returns the drawable extent of a cropped glyph, decoding it if needed.
	/// A failed or empty glyph has an empty extent; other images have no crop.
	pub fn glyph_crop(&self) -> Option<Rect> {
		if matches!(self.source, RasterSource::Glyph(_)) {
			Some(self.load().and_then(|image| image.crop).unwrap_or_default())
		} else {
			None
		}
	}

	fn load(&self) -> Option<&RasterPixels> {
		self
			.pixels
			.get_or_init(|| match &self.source {
				RasterSource::Encoded(bytes, codec) => {
					Some(RasterPixels { pixels: codec.decode(bytes)?, crop: None })
				},
				RasterSource::Glyph(load) => {
					let (pixels, bounds) = load()?;
					Some(RasterPixels { pixels, crop: Some(bounds) })
				},
				RasterSource::Pixels => None,
			})
			.as_ref()
	}
}

/// An image placed in the scene.
#[derive(Clone, Debug)]
pub struct ImageNode {
	/// SVG ID, or an empty string if absent.
	pub id:             String,
	/// Whether the image is visible under the computed `visibility` property.
	pub visible:        bool,
	/// Intrinsic size of the image.
	pub size:           Size,
	/// Sampling hint for the image.
	pub rendering_mode: ImageRendering,
	/// Resolved image content.
	pub kind:           ImageKind,
	/// Maps the image node's local coordinates into document coordinates.
	pub abs_transform:  Affine2,
	/// Bounds of the image in node-local coordinates.
	pub bounding_box:   Rect,
}

/// Shaped text, retained as outlines plus SVG text metrics.
#[derive(Clone, Debug)]
pub struct TextNode {
	/// SVG ID, or an empty string if absent.
	pub id:                  String,
	/// Local text bounds based on glyph metrics, excluding stroke.
	pub bounding_box:        Rect,
	/// Document-space text bounds based on glyph metrics, excluding stroke.
	pub abs_bounding_box:    Rect,
	/// Local outline bounds including stroke.
	pub stroke_bounding_box: Rect,
	/// The outlines and decorations painted in place of text.
	pub flattened:           Box<Group>,
}

/// A blend function applied to a source and its backdrop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
	/// Normal source-over compositing.
	#[default]
	Normal,
	/// Add premultiplied source and backdrop channels, clamping each to one.
	PlusLighter,
	/// Multiply source and backdrop channels.
	Multiply,
	/// Multiply the complements of source and backdrop, then invert.
	Screen,
	/// Multiply or screen depending on the backdrop.
	Overlay,
	/// Take the darker channel value.
	Darken,
	/// Take the lighter channel value.
	Lighten,
	/// Brighten the backdrop using the source.
	ColorDodge,
	/// Darken the backdrop using the source.
	ColorBurn,
	/// Multiply or screen depending on the source.
	HardLight,
	/// Apply a gentler darkening or lightening than hard light.
	SoftLight,
	/// Take the absolute difference of channel values.
	Difference,
	/// Apply a lower-contrast difference blend.
	Exclusion,
	/// Use source hue with backdrop saturation and luminosity.
	Hue,
	/// Use source saturation with backdrop hue and luminosity.
	Saturation,
	/// Use source hue and saturation with backdrop luminosity.
	Color,
	/// Use source luminosity with backdrop hue and saturation.
	Luminosity,
}

/// The order in which the interior and outline of a path are painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaintOrder {
	/// Paint the fill before the stroke.
	#[default]
	FillAndStroke,
	/// Paint the stroke before the fill.
	StrokeAndFill,
}

impl PaintOrder {
	/// Returns whether the stroke precedes the fill.
	pub const fn stroke_first(self) -> bool {
		matches!(self, Self::StrokeAndFill)
	}
}

/// Rendering hint for vector shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeRendering {
	/// Prefer rendering speed to accuracy.
	OptimizeSpeed,
	/// Prefer crisp edges, potentially without antialiasing.
	CrispEdges,
	/// Prefer geometric accuracy.
	#[default]
	GeometricPrecision,
}

/// Rendering hint for text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextRendering {
	/// Prefer rendering speed.
	OptimizeSpeed,
	/// Prefer text legibility.
	#[default]
	OptimizeLegibility,
	/// Prefer faithful glyph geometry.
	GeometricPrecision,
}

/// Sampling hint for images.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageRendering {
	/// Prefer higher-quality sampling.
	#[default]
	OptimizeQuality,
	/// Prefer faster sampling.
	OptimizeSpeed,
	/// Use smooth interpolation.
	Smooth,
	/// Use high-quality interpolation.
	HighQuality,
	/// Preserve sharp edges and avoid introducing new colors.
	CrispEdges,
	/// Preserve individual pixels when enlarging the image.
	Pixelated,
}

impl ImageRendering {
	/// The common CSS and SVG keyword mapping; an unspecified value is `auto`.
	pub const fn from_keyword(keyword: Option<aiden_css::Keyword>) -> Self {
		use aiden_css::Keyword as K;
		match keyword {
			Some(K::OptimizeSpeed) => Self::OptimizeSpeed,
			Some(K::Smooth) => Self::Smooth,
			Some(K::HighQuality) => Self::HighQuality,
			Some(K::CrispEdges) => Self::CrispEdges,
			Some(K::Pixelated) => Self::Pixelated,
			_ => Self::OptimizeQuality,
		}
	}

	/// Sampling policy for drawing the image.
	pub const fn sampling(self) -> Sampling {
		match self {
			Self::OptimizeSpeed | Self::CrispEdges | Self::Pixelated => Sampling::Nearest,
			Self::Smooth => Sampling::Linear,
			Self::OptimizeQuality | Self::HighQuality => Sampling::HighQuality,
		}
	}
}

/// How a source rectangle is fitted into a viewport of a different aspect
/// ratio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreserveAspectRatio {
	/// For an image, prefer aspect-ratio settings from the referenced SVG.
	pub defer: bool,
	/// Alignment of the fitted rectangle.
	pub align: Align,
	/// Cover the viewport and crop the source instead of fitting the whole
	/// source.
	pub slice: bool,
}

/// Alignment of a source rectangle inside a destination rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
	/// Stretch to fit without preserving the aspect ratio.
	None,
	/// Align to the left and top edges.
	XMinYMin,
	/// Center horizontally and align to the top edge.
	XMidYMin,
	/// Align to the right and top edges.
	XMaxYMin,
	/// Align to the left edge and center vertically.
	XMinYMid,
	/// Center on both axes.
	#[default]
	XMidYMid,
	/// Align to the right edge and center vertically.
	XMaxYMid,
	/// Align to the left and bottom edges.
	XMinYMax,
	/// Center horizontally and align to the bottom edge.
	XMidYMax,
	/// Align to the right and bottom edges.
	XMaxYMax,
}

/// The color space in which a gradient or filter primitive operates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorInterpolation {
	/// Encoded sRGB channels.
	SRGB,
	/// Linear-light sRGB channels.
	#[default]
	LinearRGB,
}

/// The source of a filter primitive's input pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterInput {
	/// The group's unfiltered rendering.
	SourceGraphic,
	/// The alpha channel of the unfiltered rendering.
	SourceAlpha,
	/// The named result of an earlier primitive.
	Reference(String),
}

/// A resolved filter chain applied to a group.
#[derive(Clone, Debug)]
pub struct Filter {
	/// SVG ID, or an empty string if absent.
	pub id:         String,
	/// Filter region in the filtered group's local coordinates.
	pub rect:       Rect,
	/// Primitives evaluated in order.
	pub primitives: Vec<FilterPrimitive>,
}

/// A single resolved operation in a filter chain.
#[derive(Clone, Debug)]
pub struct FilterPrimitive {
	/// Primitive subregion in the filtered group's local coordinates.
	pub rect:                Rect,
	/// Color space used to evaluate the operation.
	pub color_interpolation: ColorInterpolation,
	/// Name by which later primitives can refer to this result.
	pub result:              String,
	/// The operation to perform.
	pub kind:                FilterKind,
}

/// Supported SVG filter operations and their resolved parameters.
#[derive(Clone, Debug)]
pub enum FilterKind {
	/// Blend one input with another (`feBlend`).
	Blend {
		/// Blend function.
		mode:   BlendMode,
		/// Source pixels.
		input1: FilterInput,
		/// Backdrop pixels.
		input2: FilterInput,
	},
	/// Linearly transform pixel channels (`feColorMatrix`).
	ColorMatrix {
		/// Pixels to transform.
		input: FilterInput,
		/// Matrix or predefined transformation.
		kind:  ColorMatrixKind,
	},
	/// Adjust each pixel channel independently (`feComponentTransfer`).
	ComponentTransfer {
		/// Pixels to transform.
		input:  FilterInput,
		/// Red channel mapping.
		func_r: TransferFunction,
		/// Green channel mapping.
		func_g: TransferFunction,
		/// Blue channel mapping.
		func_b: TransferFunction,
		/// Alpha channel mapping.
		func_a: TransferFunction,
	},
	/// Composite two inputs (`feComposite`).
	Composite {
		/// Compositing operation.
		operator: CompositeOperator,
		/// Source pixels.
		input1:   FilterInput,
		/// Destination pixels.
		input2:   FilterInput,
	},
	/// Convolve pixels with a kernel (`feConvolveMatrix`).
	ConvolveMatrix {
		/// Pixel source.
		input:              FilterInput,
		/// Number of columns in the kernel.
		order_x:            u32,
		/// Number of rows in the kernel.
		order_y:            u32,
		/// Kernel coefficients in row-major order.
		kernel:             Vec<f32>,
		/// Tap spacing in local user units, or one raster texel per axis when
		/// omitted.
		kernel_unit_length: Option<[f32; 2]>,
		/// Divisor applied to the convolution sum.
		divisor:            f32,
		/// Value added after division.
		bias:               f32,
		/// Horizontal location of the kernel origin.
		target_x:           u32,
		/// Vertical location of the kernel origin.
		target_y:           u32,
		/// Sampling mode beyond the input edges.
		edge_mode:          EdgeMode,
		/// Whether the input alpha channel is copied unchanged.
		preserve_alpha:     bool,
	},
	/// Compute diffuse lighting on a height field (`feDiffuseLighting`).
	DiffuseLighting {
		/// The input whose alpha channel defines the surface.
		input:            FilterInput,
		/// Height of the surface at full alpha.
		surface_scale:    f32,
		/// Diffuse reflection coefficient.
		diffuse_constant: f32,
		/// Color of the light.
		lighting_color:   Color,
		/// The light illuminating the surface.
		light_source:     LightSource,
	},
	/// Compute specular lighting on a height field (`feSpecularLighting`).
	SpecularLighting {
		/// The input whose alpha channel defines the surface.
		input:             FilterInput,
		/// Height of the surface at full alpha.
		surface_scale:     f32,
		/// Specular reflection coefficient.
		specular_constant: f32,
		/// Shininess of the surface.
		specular_exponent: f32,
		/// Color of the light.
		lighting_color:    Color,
		/// The light illuminating the surface.
		light_source:      LightSource,
	},
	/// Remap source coordinates using a second input (`feDisplacementMap`).
	DisplacementMap {
		/// Pixels to remap.
		input1:    FilterInput,
		/// Displacement map.
		input2:    FilterInput,
		/// Scale of the displacement.
		scale:     f32,
		/// Channel supplying horizontal offsets.
		x_channel: ColorChannel,
		/// Channel supplying vertical offsets.
		y_channel: ColorChannel,
	},
	/// Paint a blurred, offset shadow beneath the input (`feDropShadow`).
	DropShadow {
		/// Pixels casting the shadow.
		input:     FilterInput,
		/// Horizontal offset.
		dx:        f32,
		/// Vertical offset.
		dy:        f32,
		/// Horizontal blur standard deviation.
		std_dev_x: f32,
		/// Vertical blur standard deviation.
		std_dev_y: f32,
		/// Shadow color.
		color:     Color,
		/// Shadow opacity.
		opacity:   f32,
	},
	/// Fill a region with a constant color (`feFlood`).
	Flood {
		/// Fill color.
		color:   Color,
		/// Fill opacity.
		opacity: f32,
	},
	/// Blur an input with a Gaussian kernel (`feGaussianBlur`).
	GaussianBlur {
		/// Pixels to blur.
		input:     FilterInput,
		/// Horizontal standard deviation.
		std_dev_x: f32,
		/// Vertical standard deviation.
		std_dev_y: f32,
	},
	/// Fit an image or referenced SVG element into the primitive region
	/// (`feImage`).
	Image {
		/// Viewport fit and alignment.
		aspect:         PreserveAspectRatio,
		/// Image sampling hint.
		rendering_mode: ImageRendering,
		/// Image or referenced group to render.
		data:           FilterImageKind,
	},
	/// Composite a sequence of inputs in order (`feMerge`).
	Merge {
		/// Inputs in paint order, starting with the backmost.
		inputs: Vec<FilterInput>,
	},
	/// Erode or dilate an image (`feMorphology`).
	Morphology {
		/// Pixels to erode or dilate.
		input:    FilterInput,
		/// Operation performed on each neighborhood.
		operator: MorphologyOperator,
		/// Horizontal radius of the neighborhood.
		radius_x: f32,
		/// Vertical radius of the neighborhood.
		radius_y: f32,
	},
	/// Offset an input (`feOffset`).
	Offset {
		/// Pixels to offset.
		input: FilterInput,
		/// Horizontal offset.
		dx:    f32,
		/// Vertical offset.
		dy:    f32,
	},
	/// Repeat an input across the primitive region (`feTile`).
	Tile {
		/// Pixels used as the repeating tile.
		input: FilterInput,
	},
	/// Generate procedural noise (`feTurbulence`).
	Turbulence {
		/// Horizontal base frequency.
		base_frequency_x: f32,
		/// Vertical base frequency.
		base_frequency_y: f32,
		/// Number of noise octaves.
		num_octaves:      u32,
		/// Seed for the pseudo-random noise function.
		seed:             i32,
		/// Whether to stitch opposite edges for seamless tiling.
		stitch_tiles:     bool,
		/// Noise function to evaluate.
		kind:             TurbulenceKind,
	},
}

/// A channel transformation for `feColorMatrix`.
#[derive(Clone, Debug)]
pub enum ColorMatrixKind {
	/// Arbitrary row-major 4×5 RGBA matrix, including one bias column.
	Matrix([f32; 20]),
	/// Scale color saturation.
	Saturate(f32),
	/// Rotate hue by an angle in degrees.
	HueRotate(f32),
	/// Convert input luminance to an alpha channel.
	LuminanceToAlpha,
}

impl ColorMatrixKind {
	/// The operation's straight RGBA matrix, in output row order with bias last.
	pub fn rows(&self) -> filter::Matrix {
		match *self {
			Self::Matrix(values) => values.as_chunks::<5>().0.try_into().unwrap(),
			Self::Saturate(amount) => filter::saturate(amount),
			Self::HueRotate(degrees) => filter::hue_rotate(degrees),
			Self::LuminanceToAlpha => filter::LUMINANCE_TO_ALPHA,
		}
	}
}

/// A single-channel transfer function for `feComponentTransfer`.
#[derive(Clone, Debug, Default)]
pub enum TransferFunction {
	/// Return the input value unchanged.
	#[default]
	Identity,
	/// Interpolate linearly between successive samples.
	Table(Vec<f32>),
	/// Choose a table entry from equal-width input intervals.
	Discrete(Vec<f32>),
	/// Scale the input and add a constant.
	Linear {
		/// Input multiplier.
		slope:     f32,
		/// Additive offset.
		intercept: f32,
	},
	/// Raise the input to a power, scale it, and add a constant.
	Gamma {
		/// Multiplier after exponentiation.
		amplitude: f32,
		/// Input exponent.
		exponent:  f32,
		/// Additive offset.
		offset:    f32,
	},
}

/// A compositing operation for `feComposite`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CompositeOperator {
	/// Draw the source over the destination.
	#[default]
	Over,
	/// Keep the portion of the source inside the destination.
	In,
	/// Keep the portion of the source outside the destination.
	Out,
	/// Draw the source over the destination, restricted to destination coverage.
	Atop,
	/// Keep the non-overlapping portions of both inputs.
	Xor,
	/// Add the two premultiplied inputs, saturating each channel.
	Lighter,
	/// Compute `k1 * source * dest + k2 * source + k3 * dest + k4`.
	Arithmetic {
		/// Product coefficient.
		k1: f32,
		/// Source coefficient.
		k2: f32,
		/// Destination coefficient.
		k3: f32,
		/// Additive constant.
		k4: f32,
	},
}

/// Sampling behavior outside the input edges of a convolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeMode {
	/// Extend the closest edge pixel.
	#[default]
	Duplicate,
	/// Repeat the input as a tile.
	Wrap,
	/// Reflect the input at each edge.
	Mirror,
	/// Sample transparent black.
	None,
}

/// A light source for diffuse or specular lighting.
#[derive(Clone, Copy, Debug)]
pub enum LightSource {
	/// A directional light with rays parallel across the surface.
	Distant {
		/// Direction in the surface plane, in degrees.
		azimuth:   f32,
		/// Elevation from the surface plane, in degrees.
		elevation: f32,
	},
	/// An omnidirectional light located at a point.
	Point {
		/// Horizontal position.
		x: f32,
		/// Vertical position.
		y: f32,
		/// Height above the surface plane.
		z: f32,
	},
	/// A spotlight located at a point and directed at a target.
	Spot {
		/// Horizontal position of the light.
		x:                   f32,
		/// Vertical position of the light.
		y:                   f32,
		/// Height of the light.
		z:                   f32,
		/// Horizontal position of the target.
		points_at_x:         f32,
		/// Vertical position of the target.
		points_at_y:         f32,
		/// Height of the target.
		points_at_z:         f32,
		/// Concentration of the light around its central axis.
		specular_exponent:   f32,
		/// Optional cone angle limit from the central axis, in degrees.
		limiting_cone_angle: Option<f32>,
	},
}

/// A channel selected by a displacement map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorChannel {
	/// Red.
	R,
	/// Green.
	G,
	/// Blue.
	B,
	/// Alpha.
	#[default]
	A,
}

/// Content supplied to an `feImage` primitive.
#[derive(Clone, Debug)]
pub enum FilterImageKind {
	/// An embedded SVG or raster image.
	Image(ImageKind),
	/// The resolved scene of a referenced SVG element.
	Use(Box<Group>),
}

/// The neighborhood operation for `feMorphology`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MorphologyOperator {
	/// Select the minimum value of each channel over the neighborhood.
	#[default]
	Erode,
	/// Select the maximum value of each channel over the neighborhood.
	Dilate,
}

/// The noise function for `feTurbulence`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurbulenceKind {
	/// Sum signed noise over the specified octaves.
	FractalNoise,
	/// Sum absolute noise over the specified octaves.
	#[default]
	Turbulence,
}
