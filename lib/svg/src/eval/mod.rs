//! One SVG traversal for the parsed XML host and the live `aiden-ui` DOM.
//!
//! The XML host computes styles from the SVG cascade and the live host reads
//! animated values from the UI cascade, re-inheriting through `use` instances.
//! Each [`Host`] provides node handles, attributes, and any retained geometry
//! or images. [`Evaluator`] resolves viewports, paint, text positioning, and
//! effects for both hosts.
//!
//! A [`Sink`] receives resolved draw steps and completed child content. The
//! static sink assembles a [`crate::Tree`]; the live sink emits to the UI
//! frame's scene without building a tree. [`BoundsSink`] and [`HitTestSink`]
//! use the same placements and interaction rules to answer geometry queries.
//! Clips, masks, patterns, and marker instances also use this protocol.
//!
//! For text, each host supplies a [`Shaper`] over its font engine. Sinks
//! receive positioned glyph runs, with outlines on demand and a glyph-atlas
//! route for upright solid fills in the live scene.

mod filter;
mod geometry;
mod names;
mod query;
mod resources;
mod static_tree;
mod style;
mod text_collect;
mod walk;

use std::{borrow::Cow, hash::Hash, sync::Arc};

use aiden_css::{Property, Value};
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_path::{Path, PathData, StrokeStyle};

// Geometry packet types; the formulas that produce them do not depend on either
// host.
pub use self::geometry::{GradientKind, Shape, positive_size, rect_transform};
use self::style::stroke_pen;
pub use self::{
	filter::{FilterImage, FilterImageBinding, FilterOperation, FilterPrimitive, ResolvedFilter},
	names::{Attr, Element},
	query::{BoundsContent, BoundsSink, HitContent, HitTestSink},
	style::*,
	text_collect::xml_space,
	walk::{Evaluator, MAX_DEPTH},
};
pub(crate) use self::{
	geometry::stroke_padding,
	static_tree::{build_tree, probe_root},
};
pub use crate::text::{
	GlyphRun, PositionedDecoration, PositionedGlyph, Shaper, TextCluster, TextSource, TextStep,
};
use crate::{
	ColorInterpolation, FillRule, ImageRendering, MaskType, Paint, PreserveAspectRatio,
	ShapeRendering, SpreadMethod, Stroke, units::UnitsContext,
};

/// The document, style, and retained paths read by an evaluation.
pub trait Host {
	/// An element or character-data handle; handles remain valid throughout an
	/// evaluation.
	type Node: Copy + Eq + Hash;
	/// A style, which may borrow the host when it does not need instancing.
	type Computed<'doc>: Style
	where
		Self: 'doc;
	/// The image payload passed to the sink, with dimensions supplied
	/// separately.
	type Image;

	/// Returns the node's SVG element kind, or its non-element kind.
	fn kind(&self, node: Self::Node) -> Element;
	/// Visits children in document order without building a list.
	fn children(&self, node: Self::Node) -> impl Iterator<Item = Self::Node> + '_;
	/// Returns the original parent for resolving styles of resource definitions.
	fn parent(&self, node: Self::Node) -> Option<Self::Node>;
	/// Compares two nodes in document order for deterministic resource cycle
	/// cuts. Called only when an actual reference cycle is encountered.
	fn compare_order(&self, a: Self::Node, b: Self::Node) -> std::cmp::Ordering;
	/// Reads an attribute, borrowing a string when the host can.
	fn attr(&self, node: Self::Node, name: Attr) -> Option<Cow<'_, str>>;
	/// Reads a number from numeric storage or parses the attribute's text.
	fn number_or(
		&self,
		node: Self::Node,
		name: Attr,
		parse: impl FnOnce(&str) -> Option<f32>,
	) -> Option<f32> {
		self.attr(node, name).as_deref().and_then(parse)
	}
	/// Selects the text element for a host whose shaping cache is keyed by
	/// element.
	fn begin_text(&self, _node: Self::Node) {}
	/// Borrows the character data of a text node.
	fn characters(&self, node: Self::Node) -> Option<&str>;
	/// Finds the first element in the host's document scope with the supplied
	/// ID.
	fn lookup(&self, id: &str) -> Option<Self::Node>;
	/// Lists the user's language preferences for SVG conditional processing.
	fn languages(&self) -> impl Iterator<Item = &str> + '_;
	/// The document root's typography in user units for an embedded SVG.
	/// Standalone SVG uses its own root.
	fn document_root_style(&self) -> Option<&dyn Style> {
		None
	}
	/// Produces the element's computed style, re-inheriting under `parent` in an
	/// instance. `None` means the root's host defaults; `instance` is true
	/// throughout an instantiated subtree. Include [`xml_space`] as a
	/// presentation hint for `white-space`, below authored CSS.
	fn style<'doc>(
		&'doc self,
		node: Self::Node,
		parent: Option<&Self::Computed<'doc>>,
		units: &UnitsContext,
		instance: bool,
	) -> Self::Computed<'doc>;
	/// Loads an image reference, which may retain encoded bytes or a host image
	/// handle.
	fn image(&self, node: Self::Node, href: &str) -> Option<(Self::Image, Size)>;
	/// Gives a winning SVG transform attribute if stored separately from CSS.
	fn attribute_transform(
		&self,
		_node: Self::Node,
		_style: &Self::Computed<'_>,
	) -> Option<Affine2> {
		None
	}
	/// Whether the host extends this element's authored transform.
	fn has_extension_transform(&self, _node: Self::Node) -> bool {
		false
	}
	/// Gives the host transform in SVG user space relative to a used origin.
	fn extension_transform(&self, _node: Self::Node, _origin: Vec2) -> Option<Affine2> {
		None
	}

	/// Returns a retained viewBox and aspect ratio, invoking `parse` when they
	/// are absent or stale.
	fn view(
		&self,
		_node: Self::Node,
		parse: impl FnOnce() -> Option<(Rect, PreserveAspectRatio)>,
	) -> Option<(Rect, PreserveAspectRatio)> {
		parse()
	}
	/// Returns tight geometry bounds, reusing them if the host retained the
	/// outline.
	fn tight_bounds(&self, _node: Self::Node, path: &Path) -> Rect {
		path.tight_bounds()
	}
	/// Returns a retained outline for these inputs, invoking `build` only when
	/// it is absent or stale.
	fn outline(
		&self,
		_node: Self::Node,
		_input: Outline<'_>,
		build: impl FnOnce() -> Option<Path>,
	) -> Option<Path> {
		build()
	}
}

/// The computed geometry and units a host should compare in addition to
/// [`Outline::attributes`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline<'a> {
	/// The kind of shape being outlined.
	pub shape: Shape,
	/// Computed width and height in local user units.
	pub size:  [Option<f32>; 2],
	/// Computed horizontal and vertical radii before the `auto` fallback.
	pub radii: [Option<f32>; 2],
	position:  Vec2,
	radius:    f32,
	data:      Option<&'a PathData>,
	/// The scale, font, and viewport bases of raw geometry attributes.
	pub units: UnitsContext<'a>,
}

impl<'a> Outline<'a> {
	/// Resolves cascaded geometry in the shape's current viewport.
	pub fn new(shape: Shape, style: &'a impl Style, units: UnitsContext<'a>) -> Self {
		use Property as P;
		let position = match shape {
			Shape::Rect => geometry::position(style, [P::X, P::Y]),
			Shape::Circle | Shape::Ellipse => geometry::position(style, [P::Cx, P::Cy]),
			_ => Vec2::ZERO,
		};
		let radius = if shape == Shape::Circle {
			let Size { w, h } = style.viewport();
			length(style, P::R, w.hypot(h) / std::f32::consts::SQRT_2)
				.unwrap_or_default()
				.max(0.0)
		} else {
			0.0
		};
		let data = if shape == Shape::Path
			&& let Value::SvgPath(path) = style.get(P::D)
		{
			Some(path)
		} else {
			None
		};
		Self {
			shape,
			size: if shape == Shape::Rect {
				dimensions(style)
			} else {
				[None; 2]
			},
			radii: if matches!(shape, Shape::Rect | Shape::Ellipse) {
				radii(style)
			} else {
				[None; 2]
			},
			position,
			radius,
			data,
			units,
		}
	}

	/// The retained computed path commands, if `d` is not `none`.
	pub const fn path_data(self) -> Option<&'a PathData> {
		self.data
	}

	/// Names of the raw attributes that affect this outline.
	pub const fn attributes(self) -> &'static [Attr] {
		self.shape.attrs()
	}
}

impl Outline<'_> {
	/// The owned key for the contextual inputs of an outline.
	/// Also compare [`Self::path_data`] and each raw geometry attribute.
	pub fn cache_key(self, attrs: [Option<&str>; 4]) -> OutlineKey {
		let units = self.units;
		OutlineKey {
			shape:       self.shape,
			size:        self.size,
			radii:       self.radii,
			position:    self.position,
			radius:      self.radius,
			bases:       [
				units.viewport.w,
				units.viewport.h,
				units.dpi,
				units.font_size,
				units.root_font_size,
				units.x_height,
			],
			style_bases: if matches!(self.shape, Shape::Rect | Shape::Line) {
				std::array::from_fn(|i| {
					let attr = attrs[i]?;
					let contextual = attr.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
						["ch", "ex", "cap", "ic", "lh", "rlh", "rem", "vi", "vb"]
							.iter()
							.any(|unit| word.eq_ignore_ascii_case(unit))
					});
					if !contextual {
						return None;
					}
					let axis = if i % 2 == 0 {
						crate::units::Axis::X
					} else {
						crate::units::Axis::Y
					};
					crate::units::parse_length(attr, axis, &units)
				})
			} else {
				[None; 4]
			},
		}
	}
}

/// The owned coordinate bases for retaining an outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineKey {
	shape:       Shape,
	size:        [Option<f32>; 2],
	radii:       [Option<f32>; 2],
	position:    Vec2,
	radius:      f32,
	bases:       [f32; 6],
	style_bases: [Option<f32>; 4],
}

/// Placement of root SVG content into a host-provided rectangle.
#[derive(Clone, Copy, Debug)]
pub struct RootViewport {
	/// Rectangle in the parent's coordinates into which the viewBox is fitted.
	pub rect:           Rect,
	/// Conversion from CSS px to parent space when there is no viewBox.
	pub zoom:           f32,
	/// Maps the parent space into the sink's output coordinates.
	pub world:          Affine2,
	/// Uses the root's authored transform in addition to its viewBox placement.
	pub transform_root: bool,
	/// Clips the content to the rectangle when an axis has nonvisible overflow.
	pub clip_root:      bool,
}

impl RootViewport {
	/// Places a standalone SVG at `rect`, including its authored transform.
	pub const fn new(rect: Rect) -> Self {
		Self { rect, zoom: 1.0, world: Affine2::IDENTITY, transform_root: true, clip_root: false }
	}
}

/// Geometric and painted bounds, in the coordinates of the content being
/// measured.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bounds {
	/// Geometry without stroke, clip, mask or filters, including degenerate
	/// shapes.
	pub object: Option<Rect>,
	/// Conservative painted area including stroke, markers and effects.
	pub ink:    Option<Rect>,
}

/// Maps one step from its user space to its parent, resource, and output
/// spaces.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
	/// Maps to the containing group's user space.
	pub local:    Affine2,
	/// Maps to the resource's own root space (the document for normal content).
	pub absolute: Affine2,
	/// Maps to the sink's output coordinates; clips carry their target's
	/// placement here.
	pub world:    Affine2,
}

/// The reason for a group boundary, for sinks preserving SVG names or
/// retargeting interactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
	/// The root SVG's viewport and effects.
	Root,
	/// A regular container or a nested viewport.
	Container,
	/// An instantiated subtree; hit results retarget to this `use` element.
	Instance,
	/// Content drawn only as part of a reference (a marker, tile, clip, mask, or
	/// filter image).
	Resource,
	/// Effects or placement wrapping one or more leaf drawing steps.
	Leaf,
	/// Internal placement or clipping with no SVG identity of its own.
	Anonymous,
}

/// Effects and placement for one completed group.
pub struct GroupStep<C, M, F> {
	/// The group's semantic role.
	pub kind:             GroupKind,
	/// Where its content is drawn.
	pub placement:        Placement,
	/// The user-space viewport for host compositor effects; zero for internal
	/// wrappers without effects.
	pub viewport:         Size,
	/// Opacity applied after the group's content is composited.
	pub opacity:          f32,
	/// The source's blend with the backdrop.
	pub blend:            Blend,
	/// Whether the group explicitly requests an isolated backdrop.
	pub isolate:          bool,
	/// Resolved user-space clipping from a clip path or CSS shape.
	pub clip:             Option<C>,
	/// Optional viewport overflow clip in the group's own user space.
	pub viewport_clip:    Option<Rect>,
	/// Resolved mask.
	pub mask:             Option<M>,
	/// Filter operations, in application order.
	pub filters:          Vec<F>,
	/// Filter operations for the backdrop, when the sink draws one.
	pub backdrop_filters: Vec<F>,
	/// Whether the source requested group effects even if a link failed to
	/// resolve.
	pub effect_scope:     bool,
	/// The visibility of this node itself, not an override of its descendants.
	pub visible:          bool,
	/// Pointer interaction of an instance's outermost node.
	pub pointer_events:   PointerEvents,
	/// Whether this group contributes silhouettes only, independent of pointer
	/// interaction.
	pub clip_only:        bool,
}

/// A fill together with the winding rule and the full used opacity.
#[derive(Clone, Debug)]
pub struct ResolvedFill<P> {
	/// The resolved paint, retained in the sink's own format.
	pub paint:   P,
	/// The product of fill opacity and intrinsic paint alpha.
	pub opacity: f32,
	/// The rule for determining the path's interior.
	pub rule:    FillRule,
}

/// A stroke together with its used opacity and geometry.
#[derive(Clone, Debug)]
pub struct ResolvedStroke<P> {
	/// The resolved paint, retained in the sink's own format.
	pub paint:          P,
	/// The product of stroke opacity and intrinsic paint alpha.
	pub opacity:        f32,
	/// Width, joins, caps and normalized dashes; user-space unless
	/// `viewport_space` is true.
	pub style:          StrokeStyle,
	/// Stroke the path in viewport space, leaving width and dashes unscaled by
	/// its transform.
	pub viewport_space: bool,
}

impl ResolvedStroke<Paint> {
	/// Projects a viewport-space stroke onto the static tree's local-space
	/// stroke.
	pub(crate) fn into_tree(self, absolute: Affine2) -> Stroke {
		let mut style = self.style;
		if self.viewport_space {
			let scale = walk::stroke_scale(absolute, style.width);
			style.width *= scale;
			if scale != 1.0
				&& let Some((lengths, offset)) = &mut style.dash
			{
				let intervals = Arc::make_mut(lengths);
				for length in intervals.iter_mut() {
					*length *= scale;
				}
				*offset *= scale;
				if !offset.is_finite() {
					*offset = 0.0;
				}
				if intervals.iter().any(|length| !length.is_finite()) {
					style.dash = None;
				}
			}
		}
		Stroke { paint: self.paint, opacity: self.opacity, style }
	}
}

/// One shape drawing step, in local coordinates; markers may divide its paint
/// phases.
pub struct ShapeStep<P> {
	/// The retained outline shared by its phases and resource queries.
	pub path:            Path,
	/// The kind of the authored shape.
	pub kind:            Shape,
	/// Where the outline is drawn; use absolute or world coordinates as
	/// appropriate to the sink.
	pub placement:       Placement,
	/// Tight bounds of the outline without a stroke or effects.
	pub bounds:          Rect,
	/// The resolved fill, if this phase paints one.
	pub fill:            Option<ResolvedFill<P>>,
	/// The resolved stroke, if this phase paints one.
	pub stroke:          Option<ResolvedStroke<P>>,
	/// Unpainted stroke geometry for hit modes that do not require a painted
	/// stroke.
	pub pen:             Option<StrokeStyle>,
	/// Whether the geometric stroke is in viewport space.
	pub viewport_stroke: bool,
	/// The winding rule, also for hit modes not requiring painted fill.
	pub rule:            FillRule,
	/// Relative fill and stroke order when both are in this step.
	pub order:           crate::PaintOrder,
	/// Shape rendering preference.
	pub rendering:       ShapeRendering,
	/// Whether this element is visible.
	pub visible:         bool,
	/// The SVG pointer-events mode.
	pub pointer_events:  PointerEvents,
	/// Whether the shape contributes only to a clip's geometry.
	pub clip_only:       bool,
}

impl<P> ShapeStep<P> {
	/// The geometry and conservative ink bounds in the containing group's
	/// coordinates.
	pub fn source_bounds(&self) -> Bounds {
		query::shape_bounds(self)
	}
}

/// An image fitted to its resolved dimensions, before viewport clipping.
pub struct ImageStep<I> {
	/// The loaded image or host image handle.
	pub image:          I,
	/// Where the image rectangle is drawn.
	pub placement:      Placement,
	/// Size of the fitted image rectangle.
	pub size:           Size,
	/// The image element's object box in the fitted rectangle's local space.
	pub object_box:     Rect,
	/// Whether the image is visible.
	pub visible:        bool,
	/// Requested image sampling behavior.
	pub rendering:      ImageRendering,
	/// The SVG pointer-events mode.
	pub pointer_events: PointerEvents,
}

/// A color stop after offset clamping and application of stop opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
	/// Monotone offset along the gradient.
	pub offset:  f32,
	/// The stop's color, including its intrinsic alpha.
	pub color:   StyleColor,
	/// Opacity independent of the color's alpha.
	pub opacity: f32,
}

/// Resolved gradient geometry and stops in the target's user space.
pub struct GradientStep {
	/// Maps gradient coordinates into the target's user space.
	pub transform:           Affine2,
	/// Linear or radial gradient geometry.
	pub kind:                GradientKind,
	/// Extension of the color outside the authored stops.
	pub spread:              SpreadMethod,
	/// The color space of the gradient element, independent of its stop source.
	pub color_interpolation: ColorInterpolation,
	/// Stops, preserving hard edges at duplicate offsets.
	pub stops:               Vec<GradientStop>,
}

/// Resolved repeating tile placement in its target's user space.
pub struct PatternStep {
	/// Maps the repeat rectangle into the target's user space.
	pub transform: Affine2,
	/// Rectangle of a single repeated tile.
	pub rect:      Rect,
	/// Where the evaluated content of the tile is drawn relative to its origin.
	pub content:   Placement,
}

/// A clip's placement and optional recursive intersection.
pub struct ClipStep<C> {
	/// Maps the clip geometry into the clipped target's local space.
	pub transform: Affine2,
	/// Clip applied to this definition in addition to its own geometry.
	pub nested:    Option<C>,
}

/// A resolved mask region and coverage interpretation.
pub struct MaskStep<M> {
	/// Rectangle of nonzero coverage in the target's coordinates.
	pub rect:    Rect,
	/// Alpha or luminance coverage.
	pub kind:    MaskType,
	/// Mask applied in addition to this definition's own content.
	pub nested:  Option<M>,
	/// The mask content's placement inside the target's user space.
	pub content: Placement,
}

/// A geometry/style cache key for an independent top-level resource reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceKey<N> {
	node:   N,
	coords: [u32; 10],
}

impl<N> ResourceKey<N> {
	/// Returns the definition denoted by the cache key.
	pub const fn node(&self) -> &N {
		&self.node
	}
}

/// An output target for evaluated SVG content, including content nested in a
/// resource.
pub trait Sink<H: Host> {
	/// A target for child drawing steps; the default represents no content.
	type Content: Default;
	/// The mutable shaping backend; a glyph-atlas sink may use a concrete
	/// font-system adapter.
	type Shaping<'fonts>: Shaper + ?Sized;
	/// A resolved reusable paint.
	type Paint: Clone;
	/// A resolved clip.
	type Clip: Clone;
	/// A resolved mask.
	type Mask: Clone;
	/// A resolved filter (or host filter function).
	type Filter: Clone;

	/// Tests whether a content target received any drawing steps.
	fn has_content(&self, content: &Self::Content) -> bool;
	/// Moves child steps into their parent's target in paint order.
	fn append(&mut self, parent: &mut Self::Content, child: Self::Content);
	/// Returns bounds in the given content's local space, before its own group
	/// effects.
	fn bounds(&mut self, content: &mut Self::Content, placement: Placement) -> Bounds;
	/// Inserts a finished group into an enclosing target.
	fn group(
		&mut self,
		host: &H,
		parent: &mut Self::Content,
		node: H::Node,
		step: GroupStep<Self::Clip, Self::Mask, Self::Filter>,
		content: Self::Content,
	);
	/// Draws a shape (or one of its paint phases) into `content`.
	fn shape(
		&mut self,
		host: &H,
		content: &mut Self::Content,
		node: H::Node,
		step: ShapeStep<Self::Paint>,
	);
	/// Draws a fitted image into `content`.
	fn image(
		&mut self,
		host: &H,
		content: &mut Self::Content,
		node: H::Node,
		step: ImageStep<H::Image>,
	);
	/// Creates a solid paint; the separate factor returned by evaluation carries
	/// intrinsic opacity.
	fn solid(&mut self, color: StyleColor) -> Self::Paint;
	/// Moves context paint from its original user space into the instance's user
	/// space.
	fn place_paint(&mut self, paint: Self::Paint, map: Affine2) -> Option<Self::Paint>;
	/// Creates the paint for a gradient definition with at least two stops.
	fn gradient(&mut self, host: &H, node: H::Node, step: GradientStep) -> Self::Paint;
	/// Creates a repeating paint from its evaluated tile.
	fn pattern(
		&mut self,
		host: &H,
		node: H::Node,
		step: PatternStep,
		content: Self::Content,
	) -> Self::Paint;
	/// Creates a clip from its evaluated silhouette.
	fn clip(
		&mut self,
		host: &H,
		node: H::Node,
		step: ClipStep<Self::Clip>,
		content: Self::Content,
	) -> Self::Clip;
	/// Creates a mask from its evaluated content.
	fn mask(
		&mut self,
		host: &H,
		node: H::Node,
		step: MaskStep<Self::Mask>,
		content: Self::Content,
	) -> Self::Mask;
	/// Receives the evaluator's filter definitions and expanded CSS filter
	/// functions.
	fn filter(
		&mut self,
		host: &H,
		filter: ResolvedFilter<H::Node, H::Image, Self::Content>,
	) -> Self::Filter;
	/// Optionally handles an application-registered CSS filter, retaining its
	/// original list index.
	fn registered_filter(
		&mut self,
		_host: &H,
		_node: H::Node,
		_property: Property,
		_index: usize,
		_filter: FilterSpec<'_>,
		_bounds: Rect,
	) -> Option<Self::Filter> {
		None
	}
	/// Whether this sink draws application-registered filter operations.
	fn registered_filters(&self) -> bool {
		false
	}
	/// Whether this sink composites backdrop filters in addition to SVG source
	/// filters.
	fn backdrop_filters(&self) -> bool {
		false
	}
	/// Reads a cached independent paint definition, when supported by the sink.
	fn cached_paint(&self, _key: ResourceKey<H::Node>) -> Option<(Self::Paint, f32)> {
		None
	}
	/// Shares a paint across consumers with the same independent inputs, when
	/// supported.
	fn cache_paint(&mut self, _key: ResourceKey<H::Node>, _paint: &(Self::Paint, f32)) {}
	/// Reads a cached independent clip definition, when supported by the sink.
	fn cached_clip(&self, _key: ResourceKey<H::Node>) -> Option<Self::Clip> {
		None
	}
	/// Shares a clip across consumers with the same independent inputs, when
	/// supported.
	fn cache_clip(&mut self, _key: ResourceKey<H::Node>, _clip: &Self::Clip) {}
	/// Reads a cached independent mask definition, when supported by the sink.
	fn cached_mask(&self, _key: ResourceKey<H::Node>) -> Option<Self::Mask> {
		None
	}
	/// Shares a mask across consumers with the same independent inputs, when
	/// supported.
	fn cache_mask(&mut self, _key: ResourceKey<H::Node>, _mask: &Self::Mask) {}
	/// Reads a cached independent filter definition, when supported by the sink.
	fn cached_filter(&self, _host: &H, _key: ResourceKey<H::Node>) -> Option<(Self::Filter, Rect)> {
		None
	}
	/// Shares a filter across consumers with the same independent inputs, when
	/// supported.
	fn cache_filter(
		&mut self,
		_host: &H,
		_key: ResourceKey<H::Node>,
		_filter: &(Self::Filter, Rect),
	) {
	}
	/// Keeps `feImage` inputs out of retained graph topology.
	fn defer_filter_images(&self) -> bool {
		false
	}
	/// Returns the retained filter's frame-local sources in binding order.
	fn filter_image_bindings<'a>(
		&self,
		_filter: &'a Self::Filter,
	) -> &'a [FilterImageBinding<H::Node>] {
		&[]
	}
	/// Replaces deferred `feImage` slots with this reference's current content.
	fn bind_filter_images(
		&mut self,
		_filter: &mut Self::Filter,
		_images: Vec<Option<FilterImage<H::Image, Self::Content>>>,
	) {
	}
	/// Returns whether queries require unpainted stroke geometry as well as
	/// visible paints.
	fn unpainted_strokes(&self) -> bool {
		false
	}
	/// Requests stroke contours even in a geometry-only traversal.
	fn reference_strokes(&self) -> bool {
		false
	}
	/// Returns whether the layout should retain unpainted typographic clusters
	/// for queries.
	fn text_clusters(&self) -> bool {
		false
	}
	/// Draws positioned glyph runs, using outlines only if the sink requires
	/// them.
	fn text(
		&mut self,
		host: &H,
		content: &mut Self::Content,
		node: H::Node,
		step: &TextStep<'_, H::Node, Self::Paint>,
		shaping: &mut Self::Shaping<'_>,
	);
}

struct Draw<'sink, 'borrow, 'fonts, H: Host, S: Sink<H>> {
	sink:    &'sink mut S,
	shaping: Option<&'borrow mut <S as Sink<H>>::Shaping<'fonts>>,
}

struct ElementRef<'a, H: Host> {
	host: &'a H,
	node: H::Node,
}

impl<H: Host> Copy for ElementRef<'_, H> {}
impl<H: Host> Clone for ElementRef<'_, H> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<'a, H: Host> ElementRef<'a, H> {
	fn attr(self, name: Attr) -> Option<Cow<'a, str>> {
		self.host.attr(self.node, name)
	}

	fn href(self) -> Option<Cow<'a, str>> {
		self.attr(Attr::Href).or_else(|| self.attr(Attr::XlinkHref))
	}

	fn kind(self) -> Element {
		self.host.kind(self.node)
	}

	fn children(self) -> impl Iterator<Item = Self> + 'a {
		self
			.host
			.children(self.node)
			.map(move |node| Self { host: self.host, node })
	}
}

impl<H: Host> geometry::Attrs for ElementRef<'_, H> {
	fn attr(&self, name: Attr) -> Option<Cow<'_, str>> {
		self.host.attr(self.node, name)
	}

	fn number_or(&self, name: Attr, parse: impl FnOnce(&str) -> Option<f32>) -> Option<f32> {
		self.host.number_or(self.node, name, parse)
	}
}
