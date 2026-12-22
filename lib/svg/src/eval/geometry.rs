//! SVG geometry formulas in the evaluator's attribute vocabulary.

#[cfg(test)]
mod tests;

use std::{
	borrow::Cow,
	f32::consts::{PI, SQRT_2},
	hash::Hash,
};

use aiden_css::Property as P;
use aiden_hash::HashSet;
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_path::{MarkerPosition, MarkerVertex, PathBuilder, Scanner, Seg};

use super::{Attr, Outline, Style, dimensions as computed_dimensions, length as computed_length};
use crate::{
	tree::{PreserveAspectRatio, SpreadMethod},
	units::{
		Axis, UnitsContext, parse_angle_deg, parse_href_id, parse_length, parse_length_or_pct_bbox,
		parse_number, parse_opacity, parse_preserve_aspect_ratio, parse_transform, parse_view_box,
		view_box_to_transform,
	},
};

/// The attribute storage accessed by geometry and resource formulas.
pub(super) trait Attrs {
	/// Returns the attribute's textual value, borrowing where storage permits.
	fn attr(&self, name: Attr) -> Option<Cow<'_, str>>;

	/// Reads numeric storage directly or parses the host's textual value.
	fn number_or(&self, name: Attr, parse: impl FnOnce(&str) -> Option<f32>) -> Option<f32> {
		self.attr(name).as_deref().and_then(parse)
	}
}

/// Resolves an attribute length against its axis and typography.
pub fn length(attrs: &impl Attrs, name: Attr, axis: Axis, units: &UnitsContext) -> Option<f32> {
	attrs.number_or(name, |s| parse_length(s, axis, units))
}

/// Supplies the default CSS-pixel and font-relative bases for live SVG lengths.
pub fn css_units(viewport: Size, font_size: f32) -> UnitsContext<'static> {
	UnitsContext {
		viewport,
		dpi: 96.0,
		font_size,
		root_font_size: font_size,
		x_height: font_size * 0.5,
		font_style: None,
		root_style: None,
	}
}

/// Resolves a local fragment, preferring unprefixed `href` over `xlink:href`.
pub fn local_href<T>(attrs: &impl Attrs, target: impl FnOnce(&str) -> Option<T>) -> Option<T> {
	let href = attrs
		.attr(Attr::Href)
		.or_else(|| attrs.attr(Attr::XlinkHref))?;
	target(parse_href_id(&href)?)
}

/// A shape whose geometry can be generated without either host's node type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
	/// A path's cascaded `d` value.
	Path,
	/// A possibly rounded rectangle.
	Rect,
	/// A circle with percentage radius relative to the normalized diagonal.
	Circle,
	/// An ellipse with independently resolved radii.
	Ellipse,
	/// A single line segment.
	Line,
	/// An open list of points.
	Polyline,
	/// A closed list of points.
	Polygon,
}

impl Shape {
	/// Lists the attributes read by an outline so hosts can retain paths across
	/// unrelated changes.
	pub const fn attrs(self) -> &'static [Attr] {
		use Attr::{Height, Points, Width, X1, X2, Y1, Y2};
		match self {
			Self::Circle | Self::Ellipse | Self::Path => &[],
			Self::Polyline | Self::Polygon => &[Points],
			Self::Rect => &[Width, Height],
			Self::Line => &[X1, Y1, X2, Y2],
		}
	}
}

/// Rebuilds the outline in reusable scratch, returning false for empty or
/// degenerate geometry.
pub fn outline(attrs: &impl Attrs, input: Outline<'_>, path: &mut PathBuilder) -> bool {
	let l = |name, axis| length(attrs, name, axis, &input.units).unwrap_or_default();
	let x = |name| l(name, Axis::X);
	let y = |name| l(name, Axis::Y);
	let radii = || {
		let [rx, ry] = input.radii;
		(rx.or(ry).unwrap_or_default(), ry.or(rx).unwrap_or_default())
	};
	path.clear();
	let Vec2 { x: px, y: py } = input.position;
	match input.shape {
		Shape::Path => {
			if let Some(data) = input.path_data() {
				data.append_to(path);
			}
		},
		Shape::Rect => {
			let (rx, ry) = radii();
			let [w, h] = input.size;
			let width = w.unwrap_or_else(|| x(Attr::Width));
			let height = h.unwrap_or_else(|| y(Attr::Height));
			path.push_rect(px, py, width, height, rx, ry);
		},
		Shape::Circle => path.push_circle(px, py, input.radius),
		Shape::Ellipse => {
			let (rx, ry) = radii();
			path.push_ellipse(px, py, rx, ry);
		},
		Shape::Line => path.push_line(x(Attr::X1), y(Attr::Y1), x(Attr::X2), y(Attr::Y2)),
		Shape::Polyline | Shape::Polygon => {
			let Some(points) = attrs.attr(Attr::Points) else {
				return false;
			};
			let mut scanner = Scanner { b: points.as_bytes(), i: 0 };
			let Some(first) = scanner.point() else {
				return false;
			};
			path.segs.push(Seg::Move(first));
			while let Some(next) = scanner.point() {
				path.segs.push(Seg::Line(next));
			}
			if input.shape == Shape::Polygon {
				path.segs.push(Seg::Close);
			}
		},
	}
	!path.segs.is_empty()
}

/// The optional viewBox and preserveAspectRatio of a viewport.
pub type View = Option<(Rect, PreserveAspectRatio)>;

/// Reads the `preserveAspectRatio` attribute, defaulting to `xMidYMid meet`.
pub fn aspect(attrs: &impl Attrs) -> PreserveAspectRatio {
	attrs
		.attr(Attr::PreserveAspectRatio)
		.map_or_else(Default::default, |s| parse_preserve_aspect_ratio(&s))
}

/// Reads the `viewBox` and preserveAspectRatio together for a viewport.
pub fn view(attrs: &impl Attrs) -> View {
	Some((parse_view_box(&attrs.attr(Attr::ViewBox)?)?, aspect(attrs)))
}

/// Resolves an SVG position in its parent's user space, using the viewport's
/// axes.
pub fn position(style: &impl Style, [x, y]: [P; 2]) -> Vec2 {
	let Size { w, h } = style.viewport();
	Vec2::new(
		computed_length(style, x, w).unwrap_or_default(),
		computed_length(style, y, h).unwrap_or_default(),
	)
}

/// Resolves viewport width and height, retaining a negative attribute that must
/// suppress the viewport.
pub fn dimensions(
	attrs: &impl Attrs,
	computed: [Option<f32>; 2],
	units: &UnitsContext,
) -> [Option<f32>; 2] {
	let [w, h] = computed;
	[(w, Attr::Width, Axis::X), (h, Attr::Height, Axis::Y)].map(|(value, name, axis)| {
		value.or_else(|| length(attrs, name, axis, units).filter(|v| *v < 0.0))
	})
}

/// Places a `use` and carries its optional viewport size overrides to the
/// target.
pub fn use_placement(
	attrs: &impl Attrs,
	style: &impl Style,
	units: &UnitsContext,
) -> (Affine2, [Option<f32>; 2]) {
	(
		Affine2::from_translation(position(style, [P::X, P::Y])),
		dimensions(attrs, computed_dimensions(style), units),
	)
}

/// Resolves a nested SVG or symbol viewport, with `use` overrides taking
/// precedence.
pub fn nested_rect(
	attrs: &impl Attrs,
	positioned: bool,
	style: &impl Style,
	overrides: [Option<f32>; 2],
	units: &UnitsContext,
) -> Rect {
	let computed = computed_dimensions(style);
	let computed = std::array::from_fn(|i| overrides[i].or(computed[i]));
	let [w, h] = dimensions(attrs, computed, units);
	let size = Size::new(w.unwrap_or(units.viewport.w), h.unwrap_or(units.viewport.h));
	let origin = if positioned {
		position(style, [P::X, P::Y])
	} else {
		Vec2::ZERO
	};
	Rect::from_origin_size(origin, size)
}

/// Resolves the intrinsic SVG size, deriving an omitted dimension from an
/// available aspect ratio.
pub fn intrinsic_viewport_size(
	[width, height]: [Option<f32>; 2],
	view: View,
	initial: Size,
) -> Size {
	match (width, height, view.filter(|(vb, _)| positive_size(vb.size()))) {
		(Some(w), None, Some((vb, _))) => Size::new(w, w * (vb.h / vb.w)),
		(None, Some(h), Some((vb, _))) => Size::new(h * (vb.w / vb.h), h),
		(w, h, _) => Size::new(w.unwrap_or(initial.w), h.unwrap_or(initial.h)),
	}
}

/// A source viewport is valid only when both dimensions are finite and
/// positive.
pub fn positive_size(size: Size) -> bool {
	size.w > 0.0 && size.h > 0.0 && size.w.is_finite() && size.h.is_finite()
}

/// Placement and percentage space of SVG viewport content.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
	/// Maps content user coordinates into the parent space.
	pub transform: Affine2,
	/// The percentage basis in content user units.
	pub vp:        Size,
	/// Overflow clip in parent space, independent of the content's viewBox.
	pub clip:      Option<Rect>,
}

impl Viewport {
	/// Returns the overflow clip in content user space for renderers with local
	/// clip paths.
	pub fn clip_in_user_space(self) -> Option<Rect> {
		Some(self.clip?.transform(&self.transform.inverse()))
	}
}

/// Maps a viewBox (or unscaled user space at `zoom`) onto the destination
/// viewport.
pub fn viewport(view: View, rect: Rect, zoom: f32, clip: bool) -> Option<Viewport> {
	if !positive_size(rect.size()) {
		return None;
	}
	let (map, vp) = match view {
		Some((vb, aspect)) if positive_size(vb.size()) => {
			(view_box_to_transform(vb, aspect, rect.size()), vb.size())
		},
		Some(_) => return None,
		None => (Affine2::from_scale(Vec2::splat(zoom)), rect.size() / zoom),
	};
	let transform = Affine2::from_translation(rect.origin()) * map;
	transform
		.inverse()
		.is_finite()
		.then_some(Viewport { transform, vp, clip: clip.then_some(rect) })
}

/// Fits replaced SVG image content and clips it to the viewport only for
/// `slice`.
pub fn image_viewport(
	intrinsic: Size,
	bounds: Rect,
	aspect: PreserveAspectRatio,
) -> Option<(Rect, Option<Rect>)> {
	let object = Rect::from_origin_size(Vec2::ZERO, intrinsic);
	let view = viewport(Some((object, aspect)), bounds, 1.0, aspect.slice)?;
	let fitted = object.transform(&view.transform);
	positive_size(fitted.size()).then_some((fitted, view.clip))
}

/// A gradient or pattern template type, which determines compatible href
/// targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateKind {
	/// A linear gradient, which may inherit common attributes and stops from a
	/// radial gradient.
	Linear,
	/// A radial gradient, which may inherit common attributes and stops from a
	/// linear gradient.
	Radial,
	/// A pattern, which inherits only from other patterns.
	Pattern,
}

/// Collects a paint-server href chain after the active prefix, stopping at
/// incompatible targets or the first repeated definition.
pub fn template_chain<K: Copy + Eq + Hash, S: AsRef<[K]> + Extend<K>>(
	start: K,
	kind: TemplateKind,
	nodes: &mut S,
	mut href_target: impl FnMut(K) -> Option<(K, TemplateKind)>,
) -> Option<()> {
	let active = nodes.as_ref().len();
	if nodes.as_ref().contains(&start) {
		return None;
	}
	nodes.extend([start]);
	let mut current = start;
	let mut seen = HashSet::default();
	while let Some((next, _)) = href_target(current)
		.filter(|(_, other)| (kind == TemplateKind::Pattern) == (*other == TemplateKind::Pattern))
	{
		if next == start || nodes.as_ref()[..active].contains(&next) || !seen.insert(next) {
			break;
		}
		nodes.extend([next]);
		current = next;
	}
	Some(())
}

/// Reads each inherited paint-server field from the first source that provides
/// it.
pub struct Template<'a, K, F> {
	chain: &'a [K],
	get:   F,
}

impl<'a, K: Copy, A: Attrs, F: Fn(K) -> A> Template<'a, K, F> {
	/// Wraps the checked template chain in a host's attribute accessor without
	/// allocating.
	pub const fn new(chain: &'a [K], get: F) -> Self {
		Self { chain, get }
	}

	/// Finds the nearest valid inherited value or content source.
	pub fn find<T>(&self, mut f: impl FnMut(K, A) -> Option<T>) -> Option<T> {
		self
			.chain
			.iter()
			.copied()
			.find_map(|key| f(key, (self.get)(key)))
	}

	fn attr<T>(&self, name: Attr, f: impl Fn(&str) -> Option<T>) -> Option<T> {
		self.find(|_, a| f(&a.attr(name)?))
	}

	fn transform<'u>(
		&self,
		name: Attr,
		units: UnitsContext<'u>,
		resolve: impl FnOnce(UnitsContext<'u>, Affine2) -> Affine2,
	) -> Affine2 {
		self
			.attr(name, |s| Some(parse_transform(s)))
			.map_or(Affine2::IDENTITY, |matrix| resolve(units, matrix))
	}
}

fn bbox_units(s: &str) -> Option<bool> {
	match s.trim() {
		"objectBoundingBox" => Some(true),
		"userSpaceOnUse" => Some(false),
		_ => None,
	}
}

/// Identifies object-relative units, using the resource's default when absent
/// or invalid.
pub fn object_units(attrs: &impl Attrs, name: Attr, default: bool) -> bool {
	attrs
		.attr(name)
		.as_deref()
		.and_then(bbox_units)
		.unwrap_or(default)
}

/// Maps the unit square onto a rectangle, including its origin.
pub const fn rect_transform(rect: Rect) -> Affine2 {
	Affine2::from_cols_array(&[rect.w, 0.0, 0.0, rect.h, rect.x, rect.y])
}

/// Changes the basis of an object-box transform without introducing a
/// reciprocal into its diagonal coefficients.
fn rect_conjugate(rect: Rect, transform: Affine2) -> Affine2 {
	let [sx, ky, kx, sy, tx, ty] = transform.to_cols_array();
	let [x, y, w, h] = rect.to_array().map(f64::from);
	let ky = f64::from(ky) * h / w;
	let kx = f64::from(kx) * w / h;
	let tx = (1.0 - f64::from(sx)) * x - kx * y + w * f64::from(tx);
	let ty = (1.0 - f64::from(sy)) * y - ky * x + h * f64::from(ty);
	Affine2::from_cols_array(&[sx, ky as f32, kx as f32, sy, tx as f32, ty as f32])
}

#[cfg(test)]
#[test]
fn rect_conjugation_preserves_scale_and_changes_the_shear_basis() {
	let rect = Rect::from_origin_size(Vec2::new(4.0, -6.0), Size::new(8.0, 2.0));
	let transform = Affine2::from_cols_array(&[1.5, 2.0, -0.5, 0.5, 0.25, 1.0]);
	assert_eq!(rect_conjugate(rect, transform).to_cols_array(), [1.5, 0.5, -2.0, 0.5, -12.0, -3.0],);
}

fn nonempty_bbox(bbox: Option<Rect>) -> Option<Rect> {
	bbox.filter(|b| positive_size(b.size()))
}

/// Resolved coordinate system for clip, mask and pattern content.
#[derive(Clone, Copy, Debug)]
pub struct ContentSpace {
	/// Maps the content coordinates into the resource's target space.
	pub transform: Affine2,
	/// Percentage basis for the resource children.
	pub viewport:  Size,
}

fn content_space(
	object: bool,
	viewport: Size,
	bbox: impl FnOnce() -> Option<Rect>,
) -> Option<ContentSpace> {
	if object {
		Some(ContentSpace {
			transform: rect_transform(nonempty_bbox(bbox())?),
			viewport:  Size::splat(1.0),
		})
	} else {
		Some(ContentSpace { transform: Affine2::IDENTITY, viewport })
	}
}

/// Resolves clip-path coordinates, requesting target bounds only for
/// object-relative clips.
pub fn clip_space(
	object: bool,
	viewport: Size,
	bbox: impl FnOnce() -> Option<Rect>,
) -> Option<ContentSpace> {
	content_space(object, viewport, bbox)
}

const REGION_ATTRS: [(Attr, Axis); 4] =
	[(Attr::X, Axis::X), (Attr::Y, Axis::Y), (Attr::Width, Axis::X), (Attr::Height, Axis::Y)];

fn region(bbox: Option<Rect>, [mut x, mut y, w, h]: [f32; 4]) -> Option<Rect> {
	if let Some(bbox) = bbox {
		x += bbox.x;
		y += bbox.y;
	}
	(w >= 0.0 && h >= 0.0 && [x, y, w, h].into_iter().all(f32::is_finite))
		.then_some(Rect::new(x, y, w, h))
}

fn region_extent(bbox: Option<Rect>, units: &UnitsContext, axis: Axis) -> f32 {
	match bbox {
		Some(bbox) if matches!(axis, Axis::X) => bbox.w,
		Some(bbox) => bbox.h,
		None => units.percent_base(axis),
	}
}

fn region_length(
	attrs: &impl Attrs,
	name: Attr,
	axis: Axis,
	units: &UnitsContext,
	bbox: Option<Rect>,
) -> Option<f32> {
	if bbox.is_some() {
		attrs.number_or(name, |value| {
			parse_length_or_pct_bbox(value, region_extent(bbox, units, axis), axis, units, true)
		})
	} else {
		length(attrs, name, axis, units)
	}
}

/// A mask clipping region and the coordinate system of its children.
pub struct MaskGeometry {
	/// The region in target user units, outside which the mask is transparent.
	pub region:  Rect,
	/// The coordinate system of the mask children, independent of the region's
	/// units.
	pub content: ContentSpace,
}

/// Resolves the default mask region (`-10% -10% 120% 120%`) and its independent
/// content units.
pub fn mask_geometry(
	attrs: &impl Attrs,
	units: &UnitsContext,
	bbox: impl FnOnce() -> Option<Rect>,
) -> Option<MaskGeometry> {
	let object = object_units(attrs, Attr::MaskUnits, true);
	let bbox_content = object_units(attrs, Attr::MaskContentUnits, false);
	let bbox = (object || bbox_content).then(bbox).flatten();
	let region_bbox = if object {
		Some(nonempty_bbox(bbox)?)
	} else {
		None
	};
	let values = std::array::from_fn(|i| {
		let (name, axis) = REGION_ATTRS[i];
		region_length(attrs, name, axis, units, region_bbox)
			.unwrap_or_else(|| [-0.1, -0.1, 1.2, 1.2][i] * region_extent(region_bbox, units, axis))
	});
	let region = region(region_bbox, values)?;
	let content = content_space(bbox_content, units.viewport, || bbox)?;
	Some(MaskGeometry { region, content })
}

/// A pattern's repeat rectangle, placement and tile-local content coordinates.
pub struct PatternTile {
	/// The repeat rectangle in target user units, before the pattern transform.
	pub rect:      Rect,
	/// Pattern placement relative to the target.
	pub transform: Affine2,
	/// The origin-relative viewport of one copy of the pattern content.
	pub content:   Viewport,
}

/// Resolves inherited pattern units, tile dimensions, viewBox and transform.
pub fn pattern_tile<'u, K: Copy, A: Attrs, F: Fn(K) -> A>(
	template: &Template<'_, K, F>,
	bbox: Option<Rect>,
	units: UnitsContext<'u>,
	resolve_transform: impl FnOnce(UnitsContext<'u>, Affine2) -> Affine2,
) -> Option<PatternTile> {
	let object = template
		.attr(Attr::PatternUnits, bbox_units)
		.unwrap_or(true);
	let tile_bbox = if object {
		Some(nonempty_bbox(bbox)?)
	} else {
		None
	};
	let values = REGION_ATTRS.map(|(name, axis)| {
		template
			.find(|_, a| {
				region_length(&a, name, axis, &units, tile_bbox).or_else(|| a.attr(name).map(|_| 0.0))
			})
			.unwrap_or_default()
	});
	let rect = region(tile_bbox, values)?;
	let box_rect = template.attr(Attr::ViewBox, parse_view_box);
	let view = box_rect.map(|vb| {
		let aspect = template
			.attr(Attr::PreserveAspectRatio, |s| Some(parse_preserve_aspect_ratio(s)))
			.unwrap_or_default();
		(vb, aspect)
	});
	let mut content = viewport(view, Rect::from_origin_size(Vec2::ZERO, rect.size()), 1.0, true)?;
	if view.is_none() {
		let object = template
			.attr(Attr::PatternContentUnits, bbox_units)
			.unwrap_or(false);
		if object {
			let bbox = nonempty_bbox(bbox)?;
			content.transform = Affine2::from_scale(bbox.size().into());
			content.vp = Size::splat(1.0);
		} else {
			content.vp = units.viewport;
		}
	}
	let transform = if let Some(bbox) = tile_bbox {
		let unit = UnitsContext { viewport: Size::splat(1.0), ..units };
		let transform = template.transform(Attr::PatternTransform, unit, resolve_transform);
		if transform == Affine2::IDENTITY {
			transform
		} else {
			rect_conjugate(bbox, transform)
		}
	} else {
		template.transform(Attr::PatternTransform, units, resolve_transform)
	};
	transform
		.inverse()
		.is_finite()
		.then_some(PatternTile { rect, transform, content })
}

/// Linear or radial gradient coordinates in the gradient's own coordinate
/// system.
#[derive(Clone, Copy, Debug)]
pub enum GradientKind {
	/// The projection from start to end.
	Linear(Vec2, Vec2),
	/// The interpolation from a focal circle to an outer circle.
	Radial {
		/// Center of the outer circle.
		center: Vec2,
		/// Radius of the outer circle.
		radius: f32,
		/// Center of the focal circle.
		focus:  Vec2,
		/// Radius of the focal circle.
		fr:     f32,
	},
}

/// The mapping, geometry and spread of a gradient before applying paint
/// opacity.
#[derive(Clone, Copy, Debug)]
pub struct GradientGeometry {
	/// Maps gradient coordinates into the target's user space.
	pub transform: Affine2,
	/// The gradient coordinates, or none when degenerate and fixed at the last
	/// stop.
	pub kind:      Option<GradientKind>,
	/// How the gradient extends outside its first and last stops.
	pub spread:    SpreadMethod,
}

/// Whether gradient coordinates are fractions of the painted object's bounds.
pub(super) fn gradient_uses_bbox<K: Copy, A: Attrs, F: Fn(K) -> A>(
	template: &Template<'_, K, F>,
) -> bool {
	template
		.attr(Attr::GradientUnits, bbox_units)
		.unwrap_or(true)
}

/// Resolves gradient template attributes, allowing only same-kind coordinate
/// inheritance.
pub fn gradient_geometry<'u, K: Copy, A: Attrs, F: Fn(K) -> A>(
	template: &Template<'_, K, F>,
	kind: TemplateKind,
	bbox: Option<Rect>,
	units: UnitsContext<'u>,
	matches_kind: impl Fn(&A) -> bool,
	resolve_transform: impl FnOnce(UnitsContext<'u>, Affine2) -> Affine2,
) -> Option<GradientGeometry> {
	let object = gradient_uses_bbox(template);
	let units = UnitsContext {
		viewport: if object {
			Size::splat(1.0)
		} else {
			units.viewport
		},
		..units
	};
	let transform = template.transform(Attr::GradientTransform, units, resolve_transform);
	let transform = if object {
		rect_transform(nonempty_bbox(bbox)?) * transform
	} else {
		transform
	};
	if !transform.inverse().is_finite() {
		return None;
	}
	let l = |name, axis, default| {
		template
			.find(|_, a| {
				if !matches_kind(&a) {
					return None;
				}
				length(&a, name, axis, &units).or_else(|| a.attr(name).map(|_| default))
			})
			.unwrap_or(default)
	};
	let x = units.viewport.w;
	let y = units.viewport.h;
	let kind = match kind {
		TemplateKind::Linear => {
			let start = Vec2::new(l(Attr::X1, Axis::X, 0.0), l(Attr::Y1, Axis::Y, 0.0));
			let end = Vec2::new(l(Attr::X2, Axis::X, x), l(Attr::Y2, Axis::Y, 0.0));
			(start != end).then_some(GradientKind::Linear(start, end))
		},
		TemplateKind::Radial => {
			let center = Vec2::new(l(Attr::Cx, Axis::X, x * 0.5), l(Attr::Cy, Axis::Y, y * 0.5));
			let diagonal = if object { 1.0 } else { units.diag() };
			let radius = l(Attr::R, Axis::Other, diagonal * 0.5);
			(radius > 0.0).then(|| {
				let focus = Vec2::new(l(Attr::Fx, Axis::X, center.x), l(Attr::Fy, Axis::Y, center.y));
				let fr = l(Attr::Fr, Axis::Other, 0.0).max(0.0);
				GradientKind::Radial { center, radius, focus, fr }
			})
		},
		TemplateKind::Pattern => return None,
	};
	let spread = template
		.attr(Attr::SpreadMethod, |s| match s.trim() {
			"pad" => Some(SpreadMethod::Pad),
			"repeat" => Some(SpreadMethod::Repeat),
			"reflect" => Some(SpreadMethod::Reflect),
			_ => None,
		})
		.unwrap_or_default();
	Some(GradientGeometry { transform, kind, spread })
}

/// Reads a gradient stop offset, where only a number or percentage is valid.
pub fn stop_offset(attrs: &impl Attrs) -> f32 {
	attrs
		.number_or(Attr::Offset, parse_opacity)
		.unwrap_or_default()
}

/// A gradient paint after resolving the number of stops and degenerate
/// geometry.
pub enum Gradient<C, S> {
	/// One stop, or a degenerate gradient with the color of its last stop.
	Solid(C),
	/// Geometry with at least two monotonically ordered stops.
	Paint {
		/// Maps gradient coordinates into the target.
		transform: Affine2,
		/// The resolved linear or radial coordinates.
		kind:      GradientKind,
		/// Extension of the gradient outside its stops.
		spread:    SpreadMethod,
		/// Stops, collected directly in the host's storage type.
		stops:     S,
	},
}

/// Uses no geometry for a single stop and clamps offsets without sorting or
/// discarding hard edges.
pub fn gradient<C, S: FromIterator<T>, T>(
	mut stops: impl Iterator<Item = (f32, C)>,
	geometry: impl FnOnce() -> Option<GradientGeometry>,
	mut stop: impl FnMut(f32, C) -> T,
) -> Option<Gradient<C, S>> {
	let first = stops.next()?;
	let Some(second) = stops.next() else {
		return Some(Gradient::Solid(first.1));
	};
	let GradientGeometry { transform, kind, spread } = geometry()?;
	let Some(kind) = kind else {
		return Some(Gradient::Solid(stops.last().unwrap_or(second).1));
	};
	let mut last = 0.0_f32;
	let stops = [first, second]
		.into_iter()
		.chain(stops)
		.map(|(offset, color)| {
			last = last.max(offset.clamp(0.0, 1.0));
			stop(last, color)
		})
		.collect();
	Some(Gradient::Paint { transform, kind, spread, stops })
}

/// Index into the start, mid and end marker definitions of the marked path.
pub const fn marker_index(position: MarkerPosition) -> usize {
	match position {
		MarkerPosition::Start => 0,
		MarkerPosition::Mid => 1,
		MarkerPosition::End => 2,
	}
}

/// Marker viewport geometry, reusable at every vertex selecting the definition.
pub struct Marker {
	/// Placement of marker content, including its optional viewport clip.
	pub viewport:          Viewport,
	unit_scale:            f32,
	orient:                Orient,
	reference_in_viewport: Vec2,
}

enum Orient {
	Auto,
	AutoStartReverse,
	Angle(f32),
}

/// Resolves a marker definition's size, viewBox, reference point and
/// orientation.
pub fn marker(
	attrs: &impl Attrs,
	stroke_width: f32,
	mut units: UnitsContext,
	clip: bool,
) -> Option<Marker> {
	let unit_scale = if attrs
		.attr(Attr::MarkerUnits)
		.as_deref()
		.is_some_and(|s| s.trim() == "userSpaceOnUse")
	{
		1.0
	} else {
		stroke_width
	};
	if unit_scale <= 0.0 {
		return None;
	}
	let size = Size::new(
		length(attrs, Attr::MarkerWidth, Axis::X, &units).unwrap_or(3.0),
		length(attrs, Attr::MarkerHeight, Axis::Y, &units).unwrap_or(3.0),
	);
	let view = view(attrs);
	let viewport = viewport(view, Rect::from_origin_size(Vec2::ZERO, size), 1.0, clip)?;
	let outer_units = units;
	units.viewport = viewport.vp;
	// Percentages use the viewBox when present. Without a viewBox the
	// length uses the referencing SVG viewport, as it does for marker size.
	let percent_units = if view.is_some() { &units } else { &outer_units };
	let origin = view.map_or(Vec2::ZERO, |(vb, _)| vb.origin());
	let reference = |name, axis, origin, low, high| {
		attrs
			.number_or(name, |value| match value.trim() {
				s if s == low => Some(origin),
				"center" => Some(origin + units.percent_base(axis) * 0.5),
				s if s == high => Some(origin + units.percent_base(axis)),
				s if s.ends_with('%') => {
					parse_length(s, axis, percent_units).map(|offset| origin + offset)
				},
				s => parse_length(s, axis, &units),
			})
			.unwrap_or_default()
	};
	let reference = Vec2::new(
		reference(Attr::RefX, Axis::X, origin.x, "left", "right"),
		reference(Attr::RefY, Axis::Y, origin.y, "top", "bottom"),
	);
	let orient = match attrs.attr(Attr::Orient).as_deref().map(str::trim) {
		Some("auto") => Orient::Auto,
		Some("auto-start-reverse") => Orient::AutoStartReverse,
		angle => Orient::Angle(angle.and_then(parse_angle_deg).map_or(0.0, f32::to_radians)),
	};
	Some(Marker {
		viewport,
		unit_scale,
		orient,
		reference_in_viewport: viewport.transform.transform_point2(reference),
	})
}

impl Marker {
	/// Places the marker viewport at a vertex, leaving its clip in viewport
	/// coordinates.
	pub fn place(&self, vertex: MarkerVertex) -> Affine2 {
		let angle = match self.orient {
			Orient::AutoStartReverse if vertex.position == MarkerPosition::Start => {
				vertex.angle_rad + PI
			},
			Orient::Auto | Orient::AutoStartReverse => vertex.angle_rad,
			Orient::Angle(angle) => angle,
		};
		Affine2::from_scale_angle_translation(Vec2::splat(self.unit_scale), angle, vertex.point)
			* Affine2::from_translation(-self.reference_in_viewport)
	}
}

/// Converts dashes to output units, measuring the outline in user units only
/// for a positive `pathLength`.
pub fn dash_scale(attrs: &impl Attrs, scale: f32, measure: impl FnOnce() -> f32) -> f32 {
	let length = attrs.number_or(Attr::PathLength, parse_number);
	match length {
		Some(n) if n > 0.0 => measure() / n * scale,
		_ => scale,
	}
}

/// The conservative stroke pad in the coordinate space in which the stroke is
/// expanded.
pub fn stroke_padding(width: f32, square_cap: bool, miter_limit: Option<f32>) -> f32 {
	let cap = if square_cap { SQRT_2 } else { 1.0 };
	width * 0.5 * miter_limit.unwrap_or(1.0).max(cap)
}
