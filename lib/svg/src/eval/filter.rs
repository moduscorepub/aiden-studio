//! Filter templates and numerical operations, independent of the output sink.

use std::borrow::Cow;

use aiden_color::filter as matrix;
use aiden_css::Property as P;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_path::Scanner;

use super::{
	self as eval, Attr, Draw, Element, ElementRef, Evaluator, FilterSpec, GroupKind, Host, Sink,
	Style,
	walk::{Environment, Link, ReferenceScope, style_units},
};
use crate::{
	ImageRendering, PreserveAspectRatio,
	tree::{
		BlendMode, Color, ColorChannel, ColorInterpolation, ColorMatrixKind, CompositeOperator,
		EdgeMode, FilterInput, FilterKind, LightSource, MorphologyOperator, TransferFunction,
		TurbulenceKind,
	},
	units::{
		Axis, UnitsContext, parse_href_id, parse_length, parse_length_or_pct_bbox, parse_number,
		parse_preserve_aspect_ratio,
	},
};

/// The image source of an `feImage` operation.
pub enum FilterImage<I, C> {
	/// An embedded or host-resolved image.
	Image(I),
	/// A referenced SVG element already evaluated into this sink's content.
	Content(C),
	/// Slot for a retained sink to bind with its current frame's image or
	/// content.
	Binding(usize),
}

/// An SVG filter primitive, with image payloads supplied by the host and sink.
pub enum FilterOperation<I, C> {
	/// A numerical operation in the SVG filter vocabulary.
	Svg(FilterKind),
	/// An image or evaluated drawing used as a filter input.
	Image {
		/// How the image is fitted into the primitive region.
		aspect:    PreserveAspectRatio,
		/// The requested image sampling mode.
		rendering: ImageRendering,
		/// The image or referenced drawing.
		data:      FilterImage<I, C>,
	},
}

/// The evaluator inputs needed to rebind an `feImage` in a retained filter.
#[derive(Clone, Copy, Debug)]
pub struct FilterImageBinding<N> {
	node:        N,
	body:        N,
	viewport:    Rect,
	object_bbox: bool,
}

/// One primitive of a resolved SVG or CSS filter.
pub struct FilterPrimitive<I, C> {
	/// Primitive subregion in user space, before the enclosing filter clip for
	/// viewport-based sources such as `feImage` and `feTurbulence`.
	pub rect:                Rect,
	/// Color space for this operation.
	pub color_interpolation: ColorInterpolation,
	/// Optional authored name for this primitive's result; empty for the
	/// default.
	pub result:              String,
	/// Operation and explicit inputs.
	pub operation:           FilterOperation<I, C>,
}

/// A filter's named definition and operations in the target's local user space.
pub struct ResolvedFilter<N, I, C> {
	/// Definition, or `None` for a CSS filter function.
	pub node:           Option<N>,
	/// Output region of the complete filter.
	pub rect:           Rect,
	/// Primitives in execution order.
	pub primitives:     Vec<FilterPrimitive<I, C>>,
	/// Definition containing the primitive elements, when different from `node`.
	pub body:           Option<N>,
	/// Frame-local image sources to resolve after lowering a retained graph.
	pub image_bindings: Vec<FilterImageBinding<N>>,
}

impl<'doc, H: Host> Evaluator<'doc, H> {
	/// Resolves a filter list on a host box, in that box's local coordinates.
	pub fn filters_for_box<S: Sink<H>>(
		&self,
		sink: &mut S,
		shaping: Option<&mut S::Shaping<'_>>,
		property: P,
		bbox: Rect,
	) -> Vec<S::Filter> {
		let mut draw = Draw { sink, shaping };
		let filters = self.resolve_filters(
			&mut draw,
			self.root,
			property,
			bbox,
			self.box_environment(),
			eval::filters(&self.root_style, property),
		);
		if self.exhausted.get() {
			Vec::new()
		} else {
			filters
		}
	}

	pub(super) fn resolve_filters<'a, S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		target: H::Node,
		property: P,
		bbox: Rect,
		env: Environment<'_, S::Paint>,
		specs: impl IntoIterator<Item = (usize, FilterSpec<'a>)>,
	) -> Vec<S::Filter> {
		let mut filters = Vec::new();
		let mut region = bbox;
		for (index, spec) in specs {
			match spec {
				FilterSpec::Url(None) => return Vec::new(),
				FilterSpec::Url(Some(id)) => {
					// A broken filter reference invalidates the whole list.
					let Some(node) = self.host.lookup(id) else {
						return Vec::new();
					};
					if self.host.kind(node) != Element::Filter {
						return Vec::new();
					}
					let retained = draw.sink.defer_filter_images();
					let key = (property == P::Filter || retained)
						.then(|| {
							// A retained graph's topology is independent of context
							// paint. Its feImage content is always evaluated in the
							// real context.
							let context = if retained { None } else { env.context };
							self.resource_key(node, bbox, Environment { context, ..env })
						})
						.flatten();
					let cached = key.and_then(|key| draw.sink.cached_filter(self.host, key));
					let (mut filter, rect) = if let Some(cached) = cached {
						cached
					} else {
						let Some(scope) = self.references.enter(node, Link::Closing, self.host) else {
							return Vec::new();
						};
						let Some(filter) = self.filter_element(draw, target, node, &scope, bbox, env)
						else {
							return Vec::new();
						};
						let rect = filter.rect;
						let resolved = (draw.sink.filter(self.host, filter), rect);
						if let Some(key) = key {
							draw.sink.cache_filter(self.host, key, &resolved);
						}
						resolved
					};
					if retained
						&& self
							.bind_filter_images(draw, &mut filter, target, node, bbox, env)
							.is_none()
					{
						return Vec::new();
					}
					region = rect;
					filters.push(filter);
				},
				FilterSpec::Registered { .. } => filters.extend(
					draw
						.sink
						.registered_filter(self.host, target, property, index, spec, region),
				),
				_ => {
					if let Some(filter) = shorthand(spec, region) {
						region = filter.rect;
						filters.push(draw.sink.filter(self.host, filter));
					}
				},
			}
		}
		filters
	}

	fn filter_element<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		target: H::Node,
		node: H::Node,
		scope: &ReferenceScope<'_, H::Node>,
		bbox: Rect,
		env: Environment<'_, S::Paint>,
	) -> Option<ResolvedFilter<H::Node, H::Image, S::Content>> {
		let (attrs, body) = self.filter_template(node);
		let [filter_units, primitive_units, x, y, width, height] = attrs;
		let body = body.unwrap_or(node);
		let inherited_body = (body != node).then_some(body);
		let filter_bbox = filter_units.as_deref() != Some("userSpaceOnUse");
		let empty_filter = || {
			Some(ResolvedFilter {
				node:           Some(node),
				rect:           Rect::ZERO,
				primitives:     Vec::new(),
				body:           inherited_body,
				image_bindings: Vec::new(),
			})
		};
		if filter_bbox && bbox.is_empty() {
			return empty_filter();
		}
		let definition = |node| self.definition_style_with(node, env.units, style_units);
		let style = definition(node);
		let filter_space =
			Coordinates { bbox, object_bbox: filter_bbox, units: style_units(env.units, &style) };
		let w = f64::from(filter_space.extent(Axis::X));
		let h = f64::from(filter_space.extent(Axis::Y));
		// Avoid inflating integral edges before the rasterizer rounds the bounds
		// out.
		let defaults = Rect::new(
			(f64::from(filter_space.origin(Axis::X)) - 0.1 * w) as f32,
			(f64::from(filter_space.origin(Axis::Y)) - 0.1 * h) as f32,
			(1.2 * w) as f32,
			(1.2 * h) as f32,
		);
		let rect =
			filter_space.region([x, y, width, height].each_ref().map(Option::as_deref), defaults);
		if !finite_rect(rect) || rect.is_empty() {
			return empty_filter();
		}
		if body != node && !scope.push(body, Link::Closing, self.host) {
			return None;
		}

		let body_style = if body == node {
			style
		} else {
			definition(body)
		};
		let body_units = style_units(env.units, &body_style);
		let object_bbox = primitive_units.as_deref() == Some("objectBoundingBox");
		let retained = draw.sink.defer_filter_images();
		let mut primitives = Vec::new();
		let mut image_bindings = Vec::new();
		let mut named_regions = HashMap::default();
		let mut last_region = rect;
		for child in self
			.element(body)
			.children()
			.filter(|n| top_level_primitive(n.kind()))
		{
			let style = self.style(child.node, &body_style, &body_units, false);
			let coords = Coordinates { bbox, object_bbox, units: style_units(body_units, &style) };
			let (operation, default) = match child.kind() {
				Element::FeImage => (None, rect),
				Element::FeConvolveMatrix => {
					let input = input(child, Attr::In);
					let default = input_region(&input, rect, last_region, &named_regions);
					let kind = convolve_matrix(child, input, coords).unwrap_or_else(transparent);
					(Some(kind), default)
				},
				_ => {
					let kind = parse_primitive(child, &style, coords);
					let default = default_subregion(&kind, rect, last_region, &named_regions);
					(Some(kind), default)
				},
			};
			let attrs = [Attr::X, Attr::Y, Attr::Width, Attr::Height].map(|name| child.attr(name));
			let viewport = coords.region(attrs.each_ref().map(Option::as_deref), default);
			let region = if finite_rect(viewport) && !viewport.is_empty() {
				viewport.intersect(&rect)
			} else {
				Rect::ZERO
			};
			let (operation, primitive_rect) = if let Some(operation) = operation {
				let primitive_rect =
					if matches!(operation, FilterKind::Turbulence { .. }) && !region.is_empty() {
						viewport
					} else {
						region
					};
				(FilterOperation::Svg(operation), primitive_rect)
			} else if !region.is_empty()
				&& let Some(href) = child.href()
				&& let Some(image) = if retained {
					let index = image_bindings.len();
					image_bindings.push(FilterImageBinding {
						node: child.node,
						body,
						viewport,
						object_bbox,
					});
					Some(FilterImage::Binding(index))
				} else {
					self.filter_image(
						draw,
						target,
						child.node,
						href.trim(),
						&style,
						env,
						coords,
						viewport,
					)
				} {
				(
					FilterOperation::Image {
						aspect:    attr(child, Attr::PreserveAspectRatio)
							.as_deref()
							.map_or_else(Default::default, parse_preserve_aspect_ratio),
						rendering: eval::image_rendering(&style),
						data:      image,
					},
					viewport,
				)
			} else {
				(FilterOperation::Svg(transparent()), region)
			};
			let result = attr(child, Attr::Result).unwrap_or_default();
			let name = result.to_string();
			if !result.is_empty() {
				named_regions.insert(result, region);
			}
			last_region = region;
			primitives.push(FilterPrimitive {
				rect: primitive_rect,
				color_interpolation: eval::color_interpolation(&style, P::ColorInterpolationFilters),
				result: name,
				operation,
			});
		}
		Some(ResolvedFilter {
			node: Some(node),
			rect,
			primitives,
			body: inherited_body,
			image_bindings,
		})
	}

	#[expect(clippy::too_many_arguments, reason = "filter reference and image placement")]
	fn bind_filter_images<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		filter: &mut S::Filter,
		target: H::Node,
		node: H::Node,
		bbox: Rect,
		env: Environment<'_, S::Paint>,
	) -> Option<()> {
		let sources = draw.sink.filter_image_bindings(filter);
		let Some(first) = sources.first() else {
			return Some(());
		};
		let scope = self.references.enter(node, Link::Closing, self.host)?;
		let body = first.body;
		if body != node && !scope.push(body, Link::Closing, self.host) {
			return None;
		}
		let body_style = self.definition_style_with(body, env.units, style_units);
		let body_units = style_units(env.units, &body_style);
		let images = sources
			.iter()
			.map(|&binding| {
				let source = self.element(binding.node);
				let href = source.href()?;
				let style = self.style(binding.node, &body_style, &body_units, false);
				let coords = Coordinates {
					bbox,
					object_bbox: binding.object_bbox,
					units: style_units(body_units, &style),
				};
				self.filter_image(
					draw,
					target,
					binding.node,
					href.trim(),
					&style,
					env,
					coords,
					binding.viewport,
				)
			})
			.collect();
		draw.sink.bind_filter_images(filter, images);
		Some(())
	}

	/// Attributes and primitive body of `node` after its `href` chain; a
	/// reference cycle ends the chain where it closes, as browsers do.
	fn filter_template(&self, node: H::Node) -> ([Option<Cow<'doc, str>>; 6], Option<H::Node>) {
		const ATTRS: [Attr; 6] =
			[Attr::FilterUnits, Attr::PrimitiveUnits, Attr::X, Attr::Y, Attr::Width, Attr::Height];
		let mut values = [const { None }; 6];
		let mut body = None;
		let mut seen = HashSet::default();
		let mut current = node;
		loop {
			let element = self.element(current);
			for (value, name) in values.iter_mut().zip(ATTRS) {
				if value.is_none() {
					*value = attr(element, name);
				}
			}
			if body.is_none()
				&& element
					.children()
					.any(|child| top_level_primitive(child.kind()))
			{
				body = Some(current);
			}
			if body.is_some() && values.iter().all(Option::is_some) {
				break;
			}
			let Some(template) = self
				.href(current)
				.filter(|&node| self.host.kind(node) == Element::Filter)
			else {
				break;
			};
			if self.references.contains(template) || !seen.insert(template) {
				break;
			}
			current = template;
		}
		(values, body)
	}

	#[expect(clippy::too_many_arguments, reason = "referenced element and primitive space")]
	fn filter_image<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		filtered: H::Node,
		node: H::Node,
		href: &str,
		style: &H::Computed<'doc>,
		env: Environment<'_, S::Paint>,
		coords: Coordinates,
		viewport: Rect,
	) -> Option<FilterImage<H::Image, S::Content>> {
		let Some(id) = parse_href_id(href) else {
			return self
				.host
				.image(node, href)
				.map(|(image, _)| FilterImage::Image(image));
		};
		let target = self.host.lookup(id).filter(|&target| target != filtered)?;
		let _scope = self.references.enter(target, Link::Closing, self.host)?;
		let scale = if coords.object_bbox {
			Vec2::new(coords.bbox.w, coords.bbox.h)
		} else {
			Vec2::ONE
		};
		if scale.x <= 0.0 || scale.y <= 0.0 {
			return None;
		}
		let units = if coords.object_bbox {
			UnitsContext { viewport: Size::new(1.0, 1.0), ..coords.units }
		} else {
			coords.units
		};
		let transform = Affine2::from_scale(scale);
		let env = Environment { absolute: transform, world: transform, instance: true, units, ..env };
		let mut content = S::Content::default();
		self.convert(
			draw,
			&mut content,
			target,
			style,
			env,
			Some([Some(viewport.w / scale.x), Some(viewport.h / scale.y)]),
		);
		if !draw.sink.has_content(&content) {
			return None;
		}
		if transform != Affine2::IDENTITY {
			let mut root = S::Content::default();
			draw.sink.group(
				self.host,
				&mut root,
				node,
				Self::step::<S>(GroupKind::Anonymous, env.placement(transform)),
				content,
			);
			content = root;
		}
		Some(FilterImage::Content(content))
	}
}

const fn top_level_primitive(kind: Element) -> bool {
	kind.filter_primitive()
		&& !matches!(
			kind,
			Element::UnknownFilterPrimitive
				| Element::FeDistantLight
				| Element::FePointLight
				| Element::FeSpotLight
				| Element::FeFuncA
				| Element::FeFuncB
				| Element::FeFuncG
				| Element::FeFuncR
				| Element::FeMergeNode
		)
}

fn attr<H: Host>(node: ElementRef<'_, H>, name: Attr) -> Option<Cow<'_, str>> {
	Some(match node.attr(name)? {
		Cow::Borrowed(value) => Cow::Borrowed(value.trim()),
		Cow::Owned(value) if value.trim().len() == value.len() => Cow::Owned(value),
		Cow::Owned(value) => Cow::Owned(value.trim().to_owned()),
	})
}

#[derive(Clone, Copy)]
struct Coordinates<'a> {
	bbox:        Rect,
	object_bbox: bool,
	units:       UnitsContext<'a>,
}

impl Coordinates<'_> {
	const fn origin(self, axis: Axis) -> f32 {
		match (self.object_bbox, axis) {
			(true, Axis::X) => self.bbox.x,
			(true, Axis::Y) => self.bbox.y,
			_ => 0.0,
		}
	}

	fn extent(self, axis: Axis) -> f32 {
		if self.object_bbox {
			self.bbox_extent(axis)
		} else {
			self.units.percent_base(axis)
		}
	}

	fn bbox_extent(self, axis: Axis) -> f32 {
		match axis {
			Axis::X => self.bbox.w,
			Axis::Y => self.bbox.h,
			Axis::Other => self.bbox.w.hypot(self.bbox.h) / std::f32::consts::SQRT_2,
		}
	}

	fn length(self, value: &str, axis: Axis) -> Option<f32> {
		if self.object_bbox {
			parse_length_or_pct_bbox(value, self.bbox_extent(axis), axis, &self.units, true)
		} else {
			parse_length(value, axis, &self.units)
		}
	}

	fn number(self, value: f32, axis: Axis) -> f32 {
		if self.object_bbox {
			value * self.bbox_extent(axis)
		} else {
			value
		}
	}

	fn region(self, [x, y, width, height]: [Option<&str>; 4], defaults: Rect) -> Rect {
		let length = |value: Option<&str>, axis| value.and_then(|v| self.length(v, axis));
		Rect::new(
			length(x, Axis::X).map_or(defaults.x, |v| v + self.origin(Axis::X)),
			length(y, Axis::Y).map_or(defaults.y, |v| v + self.origin(Axis::Y)),
			length(width, Axis::X).unwrap_or(defaults.w),
			length(height, Axis::Y).unwrap_or(defaults.h),
		)
	}
}

fn finite_rect(rect: Rect) -> bool {
	[rect.x, rect.y, rect.w, rect.h, rect.right(), rect.bottom()]
		.into_iter()
		.all(f32::is_finite)
}

fn input<H: Host>(node: ElementRef<'_, H>, name: Attr) -> FilterInput {
	match attr(node, name).as_deref() {
		Some("SourceGraphic") => FilterInput::SourceGraphic,
		Some("SourceAlpha") => FilterInput::SourceAlpha,
		name => FilterInput::Reference(name.unwrap_or_default().to_owned()),
	}
}

fn input_region(
	input: &FilterInput,
	filter: Rect,
	last: Rect,
	named: &HashMap<Cow<'_, str>, Rect>,
) -> Rect {
	match input {
		FilterInput::Reference(name) => named.get(name.as_str()).copied().unwrap_or(last),
		FilterInput::SourceGraphic | FilterInput::SourceAlpha => filter,
	}
}

fn default_subregion(
	kind: &FilterKind,
	filter: Rect,
	last: Rect,
	named: &HashMap<Cow<'_, str>, Rect>,
) -> Rect {
	use FilterKind::*;
	let resolve = |input: &FilterInput| input_region(input, filter, last, named);
	let union = |a: Rect, b: Rect| {
		if a.is_empty() {
			b
		} else if b.is_empty() {
			a
		} else {
			a.union(&b)
		}
	};
	match kind {
		Blend { input1, input2, .. }
		| Composite { input1, input2, .. }
		| DisplacementMap { input1, input2, .. } => union(resolve(input1), resolve(input2)),
		ColorMatrix { input, .. }
		| ComponentTransfer { input, .. }
		| ConvolveMatrix { input, .. }
		| DiffuseLighting { input, .. }
		| SpecularLighting { input, .. }
		| DropShadow { input, .. }
		| GaussianBlur { input, .. }
		| Morphology { input, .. }
		| Offset { input, .. } => resolve(input),
		Merge { inputs } => inputs.iter().map(resolve).reduce(union).unwrap_or(filter),
		Flood { .. } | Image { .. } | Tile { .. } | Turbulence { .. } => filter,
	}
}

const fn transparent() -> FilterKind {
	FilterKind::Flood { color: Color::Current, opacity: 0.0 }
}

fn parse_primitive<H: Host>(
	node: ElementRef<'_, H>,
	style: &impl Style,
	coords: Coordinates,
) -> FilterKind {
	use FilterKind::*;
	let number = |name, default| number_attr(node, name, default);
	let coordinate = |name, axis, default| coords.number(number(name, default), axis);
	let source = || input(node, Attr::In);
	let other = || input(node, Attr::In2);
	let pair = |name, default: f32| {
		let [x, y] = attr(node, name)
			.as_deref()
			.and_then(number_pair)
			.unwrap_or([default; 2]);
		if x < 0.0 || y < 0.0 {
			[0.0; 2]
		} else {
			[coords.number(x, Axis::X), coords.number(y, Axis::Y)]
		}
	};
	let flood = || {
		let (color, opacity) = eval::flood_color(style);
		let (color, alpha) = color.tree_color();
		(color, opacity * alpha)
	};
	match node.kind() {
		Element::FeGaussianBlur => {
			let [std_dev_x, std_dev_y] = pair(Attr::StdDeviation, 0.0);
			GaussianBlur { input: source(), std_dev_x, std_dev_y }
		},
		Element::FeDropShadow => {
			let (color, opacity) = flood();
			let [std_dev_x, std_dev_y] = pair(Attr::StdDeviation, 2.0);
			DropShadow {
				input: source(),
				dx: coordinate(Attr::Dx, Axis::X, 2.0),
				dy: coordinate(Attr::Dy, Axis::Y, 2.0),
				std_dev_x,
				std_dev_y,
				color,
				opacity,
			}
		},
		Element::FeOffset => Offset {
			input: source(),
			dx:    coordinate(Attr::Dx, Axis::X, 0.0),
			dy:    coordinate(Attr::Dy, Axis::Y, 0.0),
		},
		Element::FeFlood => {
			let (color, opacity) = flood();
			Flood { color, opacity }
		},
		Element::FeColorMatrix => ColorMatrix { input: source(), kind: color_matrix(node) },
		Element::FeComponentTransfer => {
			let mut functions = [const { TransferFunction::Identity }; 4];
			for child in node.children() {
				let index = match child.kind() {
					Element::FeFuncR => 0,
					Element::FeFuncG => 1,
					Element::FeFuncB => 2,
					Element::FeFuncA => 3,
					_ => continue,
				};
				functions[index] = transfer_function(child);
			}
			let [func_r, func_g, func_b, func_a] = functions;
			ComponentTransfer { input: source(), func_r, func_g, func_b, func_a }
		},
		Element::FeComposite => Composite {
			input1:   source(),
			input2:   other(),
			operator: match attr(node, Attr::Operator).as_deref() {
				Some("in") => CompositeOperator::In,
				Some("out") => CompositeOperator::Out,
				Some("atop") => CompositeOperator::Atop,
				Some("xor") => CompositeOperator::Xor,
				Some("lighter") => CompositeOperator::Lighter,
				Some("arithmetic") => CompositeOperator::Arithmetic {
					k1: number(Attr::K1, 0.0),
					k2: number(Attr::K2, 0.0),
					k3: number(Attr::K3, 0.0),
					k4: number(Attr::K4, 0.0),
				},
				_ => CompositeOperator::Over,
			},
		},
		Element::FeBlend => Blend {
			mode:   blend_mode(attr(node, Attr::Mode).as_deref()),
			input1: source(),
			input2: other(),
		},
		Element::FeMerge => Merge {
			inputs: node
				.children()
				.filter(|n| n.kind() == Element::FeMergeNode)
				.map(|n| input(n, Attr::In))
				.collect(),
		},
		Element::FeMorphology => {
			let [radius_x, radius_y] = pair(Attr::Radius, 0.0);
			let operator = if attr(node, Attr::Operator).as_deref() == Some("dilate") {
				MorphologyOperator::Dilate
			} else {
				MorphologyOperator::Erode
			};
			Morphology { input: source(), operator, radius_x, radius_y }
		},
		Element::FeDisplacementMap => DisplacementMap {
			input1:    source(),
			input2:    other(),
			scale:     coordinate(Attr::Scale, Axis::Other, 0.0),
			x_channel: color_channel(attr(node, Attr::XChannelSelector).as_deref()),
			y_channel: color_channel(attr(node, Attr::YChannelSelector).as_deref()),
		},
		Element::FeTurbulence => {
			let [x, y] = attr(node, Attr::BaseFrequency)
				.as_deref()
				.and_then(number_pair)
				.filter(|frequencies| frequencies.iter().all(|&f| f >= 0.0))
				.unwrap_or_default();
			Turbulence {
				base_frequency_x: x,
				base_frequency_y: y,
				// A negative count is zero octaves (nothing drawn), not the
				// default.
				num_octaves:      attr(node, Attr::NumOctaves)
					.as_deref()
					.and_then(|s| s.trim().parse::<i64>().ok())
					.map_or(1, |octaves| u32::try_from(octaves.max(0)).unwrap_or(u32::MAX)),
				seed:             number(Attr::Seed, 0.0) as i32,
				stitch_tiles:     attr(node, Attr::StitchTiles).as_deref() == Some("stitch"),
				kind:             if attr(node, Attr::Type).as_deref() == Some("fractalNoise") {
					TurbulenceKind::FractalNoise
				} else {
					TurbulenceKind::Turbulence
				},
			}
		},
		Element::FeTile => Tile { input: source() },
		Element::FeDiffuseLighting => {
			let Some(light_source) = light_source(node, coords) else {
				return transparent();
			};
			DiffuseLighting {
				input: source(),
				// Unlike light coordinates, surfaceScale is a height multiplier.
				surface_scale: number(Attr::SurfaceScale, 1.0),
				diffuse_constant: number(Attr::DiffuseConstant, 1.0).max(0.0),
				lighting_color: eval::lighting_color(style).tree_color().0,
				light_source,
			}
		},
		Element::FeSpecularLighting => {
			let Some(light_source) = light_source(node, coords) else {
				return transparent();
			};
			SpecularLighting {
				input: source(),
				surface_scale: number(Attr::SurfaceScale, 1.0),
				specular_constant: number(Attr::SpecularConstant, 1.0).max(0.0),
				specular_exponent: lighting_exponent(number(Attr::SpecularExponent, 1.0), true),
				lighting_color: eval::lighting_color(style).tree_color().0,
				light_source,
			}
		},
		_ => unreachable!("image and convolution primitives are resolved separately"),
	}
}

fn scan_numbers(text: &str, mut emit: impl FnMut(f32) -> Option<()>) -> Option<()> {
	let text = text.trim_ascii();
	if text.ends_with(',') {
		return None;
	}
	let mut scan = Scanner { b: text.as_bytes(), i: 0 };
	while scan.i < scan.b.len() {
		emit(scan.number()?)?;
	}
	Some(())
}

fn fixed_numbers<const N: usize>(text: &str) -> Option<([f32; N], usize)> {
	let mut values = [0.0; N];
	let mut len = 0;
	scan_numbers(text, |n| {
		*values.get_mut(len)? = n;
		len += 1;
		Some(())
	})?;
	Some((values, len))
}

fn number_list(text: &str) -> Option<Vec<f32>> {
	let mut values = Vec::new();
	scan_numbers(text, |n| {
		values.push(n);
		Some(())
	})?;
	Some(values)
}

fn number_pair(text: &str) -> Option<[f32; 2]> {
	match fixed_numbers(text)? {
		([x, _], 1) => Some([x, x]),
		(pair, 2) => Some(pair),
		_ => None,
	}
}

fn number_attr<H: Host>(node: ElementRef<'_, H>, name: Attr, default: f32) -> f32 {
	attr(node, name)
		.as_deref()
		.and_then(parse_number)
		.unwrap_or(default)
}

fn color_matrix<H: Host>(node: ElementRef<'_, H>) -> ColorMatrixKind {
	match attr(node, Attr::Type).as_deref() {
		Some("saturate") => ColorMatrixKind::Saturate(number_attr(node, Attr::Values, 1.0)),
		Some("hueRotate") => ColorMatrixKind::HueRotate(number_attr(node, Attr::Values, 0.0)),
		Some("luminanceToAlpha") => ColorMatrixKind::LuminanceToAlpha,
		_ => ColorMatrixKind::Matrix(
			match attr(node, Attr::Values).as_deref().and_then(fixed_numbers) {
				Some((matrix, 20)) => matrix,
				_ => matrix::IDENTITY.as_flattened().try_into().unwrap(),
			},
		),
	}
}

fn transfer_function<H: Host>(node: ElementRef<'_, H>) -> TransferFunction {
	let samples = || {
		attr(node, Attr::TableValues)
			.as_deref()
			.and_then(number_list)
			.unwrap_or_default()
	};
	match attr(node, Attr::Type).as_deref() {
		Some("table") => TransferFunction::Table(samples()),
		Some("discrete") => TransferFunction::Discrete(samples()),
		Some("linear") => TransferFunction::Linear {
			slope:     number_attr(node, Attr::Slope, 1.0),
			intercept: number_attr(node, Attr::Intercept, 0.0),
		},
		Some("gamma") => TransferFunction::Gamma {
			amplitude: number_attr(node, Attr::Amplitude, 1.0),
			exponent:  number_attr(node, Attr::Exponent, 1.0),
			offset:    number_attr(node, Attr::Offset, 0.0),
		},
		_ => TransferFunction::Identity,
	}
}

fn blend_mode(name: Option<&str>) -> BlendMode {
	match name {
		Some("multiply") => BlendMode::Multiply,
		Some("screen") => BlendMode::Screen,
		Some("overlay") => BlendMode::Overlay,
		Some("darken") => BlendMode::Darken,
		Some("lighten") => BlendMode::Lighten,
		Some("color-dodge") => BlendMode::ColorDodge,
		Some("color-burn") => BlendMode::ColorBurn,
		Some("hard-light") => BlendMode::HardLight,
		Some("soft-light") => BlendMode::SoftLight,
		Some("difference") => BlendMode::Difference,
		Some("exclusion") => BlendMode::Exclusion,
		Some("hue") => BlendMode::Hue,
		Some("saturation") => BlendMode::Saturation,
		Some("color") => BlendMode::Color,
		Some("luminosity") => BlendMode::Luminosity,
		_ => BlendMode::Normal,
	}
}

fn color_channel(name: Option<&str>) -> ColorChannel {
	match name {
		Some("R") => ColorChannel::R,
		Some("G") => ColorChannel::G,
		Some("B") => ColorChannel::B,
		_ => ColorChannel::A,
	}
}

fn convolve_matrix<H: Host>(
	node: ElementRef<'_, H>,
	input: FilterInput,
	coords: Coordinates,
) -> Option<FilterKind> {
	let order = attr(node, Attr::Order)
		.as_deref()
		.map_or(Some([3.0; 2]), number_pair)?
		.map(f32::trunc);
	if !order
		.into_iter()
		.all(|n| n >= 1.0 && f64::from(n) <= f64::from(u32::MAX))
	{
		return None;
	}
	let [order_x, order_y] = order.map(|n| n as u32);
	let kernel = number_list(attr(node, Attr::KernelMatrix).as_deref()?)?;
	if (order_x as usize).checked_mul(order_y as usize) != Some(kernel.len()) {
		return None;
	}
	let target = |name, order| {
		attr(node, name)
			.as_deref()
			.map_or(Some(order / 2), |s| s.parse::<u32>().ok())
			.filter(|&n| n < order)
	};
	let divisor = attr(node, Attr::Divisor)
		.as_deref()
		.and_then(parse_number)
		.filter(|&n| n != 0.0)
		.unwrap_or_else(|| {
			// Sum with extra precision so cancellation (e.g. 8 × .1 − .8) does
			// not turn a zero-sum edge detector into an enormous multiplier.
			let sum = kernel.iter().copied().map(f64::from).sum::<f64>() as f32;
			if sum != 0.0 && sum.is_finite() {
				sum
			} else {
				1.0
			}
		});
	let kernel_unit_length = if let Some(value) = attr(node, Attr::KernelUnitLength) {
		let [x, y] = number_pair(&value)?;
		let unit = [coords.number(x, Axis::X), coords.number(y, Axis::Y)];
		if !unit.iter().all(|n| n.is_finite() && *n > 0.0) {
			return None;
		}
		Some(unit)
	} else {
		None
	};
	Some(FilterKind::ConvolveMatrix {
		input,
		order_x,
		order_y,
		kernel,
		kernel_unit_length,
		divisor,
		bias: number_attr(node, Attr::Bias, 0.0),
		target_x: target(Attr::TargetX, order_x)?,
		target_y: target(Attr::TargetY, order_y)?,
		edge_mode: match attr(node, Attr::EdgeMode).as_deref() {
			Some("wrap") => EdgeMode::Wrap,
			Some("mirror") => EdgeMode::Mirror,
			Some("none") => EdgeMode::None,
			_ => EdgeMode::Duplicate,
		},
		preserve_alpha: attr(node, Attr::PreserveAlpha).as_deref() == Some("true"),
	})
}

fn lighting_exponent(value: f32, allow_zero: bool) -> f32 {
	if value > 0.0 || (allow_zero && value == 0.0) {
		value
	} else {
		1.0
	}
}

fn light_source<H: Host>(node: ElementRef<'_, H>, coords: Coordinates) -> Option<LightSource> {
	for light in node.children() {
		let pos =
			|name, axis| coords.number(number_attr(light, name, 0.0), axis) + coords.origin(axis);
		return Some(match light.kind() {
			Element::FeDistantLight => LightSource::Distant {
				azimuth:   number_attr(light, Attr::Azimuth, 0.0),
				elevation: number_attr(light, Attr::Elevation, 0.0),
			},
			Element::FePointLight => LightSource::Point {
				x: pos(Attr::X, Axis::X),
				y: pos(Attr::Y, Axis::Y),
				z: pos(Attr::Z, Axis::Other),
			},
			Element::FeSpotLight => LightSource::Spot {
				x:                   pos(Attr::X, Axis::X),
				y:                   pos(Attr::Y, Axis::Y),
				z:                   pos(Attr::Z, Axis::Other),
				points_at_x:         pos(Attr::PointsAtX, Axis::X),
				points_at_y:         pos(Attr::PointsAtY, Axis::Y),
				points_at_z:         pos(Attr::PointsAtZ, Axis::Other),
				specular_exponent:   lighting_exponent(
					number_attr(light, Attr::SpecularExponent, 1.0),
					false,
				),
				limiting_cone_angle: attr(light, Attr::LimitingConeAngle)
					.as_deref()
					.and_then(parse_number),
			},
			_ => continue,
		});
	}
	None
}

fn shorthand<N, I, C>(spec: FilterSpec<'_>, mut rect: Rect) -> Option<ResolvedFilter<N, I, C>> {
	let input = FilterInput::SourceGraphic;
	let color_matrix = |kind| FilterKind::ColorMatrix { input: FilterInput::SourceGraphic, kind };
	let rows = |m: matrix::Matrix| {
		color_matrix(ColorMatrixKind::Matrix(m.as_flattened().try_into().unwrap()))
	};
	let kind = match spec {
		FilterSpec::Url(_) | FilterSpec::Registered { .. } => return None,
		FilterSpec::Blur(std_dev) => {
			rect = rect.outset(3.0 * std_dev);
			FilterKind::GaussianBlur { input, std_dev_x: std_dev, std_dev_y: std_dev }
		},
		FilterSpec::DropShadow { dx, dy, std_dev, color } => {
			let (color, opacity) = color.tree_color();
			rect = rect.union(&rect.outset(3.0 * std_dev).translate(dx, dy));
			FilterKind::DropShadow {
				input,
				dx,
				dy,
				std_dev_x: std_dev,
				std_dev_y: std_dev,
				color,
				opacity,
			}
		},
		FilterSpec::Brightness(value) => rows(matrix::brightness(value)),
		FilterSpec::Contrast(value) => rows(matrix::contrast(value)),
		FilterSpec::Grayscale(value) => rows(matrix::grayscale(value)),
		FilterSpec::HueRotate(value) => color_matrix(ColorMatrixKind::HueRotate(value)),
		FilterSpec::Invert(value) => rows(matrix::invert(value)),
		FilterSpec::Opacity(value) => rows(matrix::opacity(value)),
		FilterSpec::Saturate(value) => color_matrix(ColorMatrixKind::Saturate(value)),
		FilterSpec::Sepia(value) => rows(matrix::sepia(value)),
	};
	if !finite_rect(rect) || rect.is_empty() {
		return None;
	}
	let primitive = FilterPrimitive {
		rect,
		color_interpolation: ColorInterpolation::SRGB,
		result: String::new(),
		operation: FilterOperation::Svg(kind),
	};
	Some(ResolvedFilter {
		node: None,
		rect,
		primitives: vec![primitive],
		body: None,
		image_bindings: Vec::new(),
	})
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgb8;

	use super::*;
	use crate::{Filter, Node, Options, Tree, WriteOptions};

	fn parse(source: &str) -> Tree {
		Tree::from_str(source, &Options::default()).unwrap()
	}

	fn target_filter(tree: &Tree) -> &Filter {
		let Some(Node::Group(target)) = tree.node_by_id("target") else {
			panic!("expected a filtered target")
		};
		&target.filters[0]
	}

	#[test]
	fn spot_falloff_defaults_for_nonpositive_exponents_but_specular_lighting_accepts_zero() {
		for (authored, spot, lighting) in [(-10, 1.0, 1.0), (0, 1.0, 0.0), (2, 2.0, 2.0)] {
			let tree = parse(&format!(
				r#"<svg width="20" height="20">
					<filter id="f">
						<feSpecularLighting specularExponent="{authored}">
							<feSpotLight specularExponent="{authored}"/>
						</feSpecularLighting>
					</filter>
					<rect id="target" width="10" height="10" filter="url(#f)"/>
				</svg>"#
			));
			let FilterKind::SpecularLighting {
				specular_exponent,
				light_source: LightSource::Spot { specular_exponent: spot_exponent, .. },
				..
			} = &target_filter(&tree).primitives[0].kind
			else {
				panic!("expected specular lighting with a spot light");
			};
			assert_eq!((*spot_exponent, *specular_exponent), (spot, lighting));
		}
	}

	#[test]
	fn bounding_box_lights_use_offsets_and_normalized_diagonal() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f" primitiveUnits="objectBoundingBox">
					<feDiffuseLighting surfaceScale="2">
						<fePointLight x=".5" y=".25" z=".5"/>
					</feDiffuseLighting>
					<feDiffuseLighting>
						<feSpotLight x=".5" y=".25" z=".5"
							pointsAtX=".75" pointsAtY=".5" pointsAtZ=".25"/>
					</feDiffuseLighting>
				</filter>
				<rect id="target" x="10" y="20" width="30" height="40" filter="url(#f)"/>
			</svg>"#,
		);
		let [point, spot] = target_filter(&tree).primitives.as_slice() else {
			panic!("expected two lighting primitives");
		};
		let diagonal = 50.0 / std::f32::consts::SQRT_2;
		let FilterKind::DiffuseLighting {
			surface_scale,
			light_source: LightSource::Point { x, y, z },
			..
		} = &point.kind
		else {
			panic!("expected point lighting");
		};
		assert_eq!((*surface_scale, *x, *y, *z), (2.0, 25.0, 30.0, diagonal * 0.5));
		let FilterKind::DiffuseLighting {
			light_source: LightSource::Spot { x, y, z, points_at_x, points_at_y, points_at_z, .. },
			..
		} = &spot.kind
		else {
			panic!("expected spot lighting");
		};
		assert_eq!((*x, *y, *z), (25.0, 30.0, diagonal * 0.5));
		assert_eq!((*points_at_x, *points_at_y, *points_at_z), (32.5, 40.0, diagonal * 0.25));
	}

	#[test]
	fn valid_empty_filters_and_invalid_regions_do_not_fall_back_to_source_graphic() {
		for width in ["120%", "-2", "0"] {
			let primitive = if width == "120%" { "" } else { "<feFlood/>" };
			let tree = parse(&format!(
				r#"<svg width="100" height="100">
					<filter id="f" width="{width}">{primitive}</filter>
					<rect id="target" width="10" height="10" filter="url(#f)"/>
				</svg>"#
			));
			assert!(target_filter(&tree).primitives.is_empty());
		}
	}

	#[test]
	fn fe_image_viewport_is_resolved_before_the_filter_clip() {
		let tree = parse(
			r##"<svg width="100" height="100">
				<defs><rect id="image" width="2" height="2"/></defs>
				<filter id="f" x="0" y="0" width="10" height="10" filterUnits="userSpaceOnUse">
					<feImage href="#image" x="4" y="5" width="20" height="30"/>
				</filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"##,
		);
		let filter = target_filter(&tree);
		assert_eq!(filter.rect, Rect::new(0.0, 0.0, 10.0, 10.0));
		assert_eq!(filter.primitives[0].rect, Rect::new(4.0, 5.0, 20.0, 30.0));
	}

	#[test]
	fn primitive_color_and_interpolation_follow_the_filter_definition() {
		let tree = parse(
			r##"<svg width="100" height="80">
				<g color="#ad2329" color-interpolation-filters="sRGB">
					<filter id="f" filterUnits="userSpaceOnUse" x="10%" y="25%">
						<feFlood flood-color="currentColor" width="30%"/>
						<feColorMatrix/>
					</filter>
				</g>
				<rect id="target" width="20" height="20" color="blue" filter="url(#f)"/>
			</svg>"##,
		);
		let filter = target_filter(&tree);
		assert_eq!([filter.rect.x, filter.rect.y], [10.0, 20.0]);
		assert!((filter.rect.w - 120.0).abs() < 0.0001);
		assert!((filter.rect.h - 96.0).abs() < 0.0001);
		let [flood, matrix] = filter.primitives.as_slice() else {
			panic!("expected a flood feeding a color matrix")
		};
		assert!(matches!(flood.kind, FilterKind::Flood { color: Color::Rgb(c), .. }
			if c == Rgb8::new(173, 35, 41)));
		assert_eq!([flood.rect.x, flood.rect.y], [10.0, 20.0]);
		assert!((flood.rect.w - 30.0).abs() < 0.0001);
		assert!((flood.rect.h - 96.0).abs() < 0.0001);
		assert_eq!(matrix.rect, flood.rect);
		assert_eq!(matrix.color_interpolation, ColorInterpolation::SRGB);
	}

	#[test]
	fn convolution_truncates_order_and_defaults_divisor_after_cancellation() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f">
					<feConvolveMatrix order="3.9 3.1" divisor="0"
						kernelMatrix=".1 .1 .1 .1 .1 .1 .1 .1 -.8"/>
					<feConvolveMatrix order="2 1" kernelMatrix="2 4" divisor="0"/>
				</filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"#,
		);
		let primitives = &target_filter(&tree).primitives;
		assert!(matches!(primitives[0].kind, FilterKind::ConvolveMatrix {
			order_x: 3,
			order_y: 3,
			target_x: 1,
			target_y: 1,
			divisor: 1.0,
			..
		}));
		assert!(matches!(primitives[1].kind, FilterKind::ConvolveMatrix { divisor: 6.0, .. }));
	}

	#[test]
	fn compositing_and_convolution_edge_modes_survive_svg_roundtrip() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f">
					<feComposite in="SourceGraphic" in2="SourceGraphic" operator="lighter"/>
					<feConvolveMatrix order="1" kernelMatrix="1" edgeMode="mirror"/>
				</filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"#,
		);
		let tree = parse(&tree.to_svg_string(&WriteOptions::default()));
		let primitives = &target_filter(&tree).primitives;
		assert!(matches!(primitives[0].kind, FilterKind::Composite {
			operator: CompositeOperator::Lighter,
			..
		}));
		assert!(matches!(primitives[1].kind, FilterKind::ConvolveMatrix {
			edge_mode: EdgeMode::Mirror,
			..
		}));
	}

	#[test]
	fn child_only_elements_do_not_replace_an_inherited_filter_body() {
		let tree = parse(
			r##"<svg width="100" height="100">
				<filter id="base"><feFlood flood-color="red"/></filter>
				<filter id="f" href="#base"><feDistantLight/></filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"##,
		);
		let primitives = &target_filter(&tree).primitives;
		let [primitive] = primitives.as_slice() else {
			panic!("expected the inherited flood only");
		};
		assert!(matches!(primitive.kind, FilterKind::Flood { color: Color::Rgb(c), .. }
			if c == Rgb8::new(255, 0, 0)));
	}

	#[test]
	fn invalid_convolution_produces_transparent_black_in_its_subregion() {
		for attributes in [
			"order='0' kernelMatrix='1'",
			"order='-1' kernelMatrix='1'",
			"order='1 -1' kernelMatrix='1'",
			"order='0.5' kernelMatrix='1'",
			"order='' kernelMatrix='1 1 1 1 1 1 1 1 1'",
			"order='1'",
			"order='1' kernelMatrix=''",
			"order='2 1' kernelMatrix='1'",
			"order='1' kernelMatrix='1 2'",
			"order='1' kernelMatrix='1' targetX='1'",
			"order='1' kernelMatrix='1' targetX='-1'",
			"order='1' kernelMatrix='1' targetY='1'",
			"order='1' kernelMatrix='1' targetY='-1'",
		] {
			let tree = parse(&format!(
				r#"<svg width="100" height="100">
					<filter id="f">
						<feFlood x="2" y="3" width="4" height="5" result="paint"/>
						<feConvolveMatrix in="paint" result="reused" {attributes}/>
					</filter>
					<rect id="target" width="10" height="10" filter="url(#f)"/>
				</svg>"#
			));
			let primitive = &target_filter(&tree).primitives[1];
			assert_eq!(primitive.result, "reused");
			assert_eq!(primitive.rect, Rect::new(2.0, 3.0, 4.0, 5.0), "{attributes}");
			assert!(matches!(&primitive.kind, FilterKind::Flood { opacity: 0.0, .. }), "{attributes}");
		}
	}

	#[test]
	fn object_bounding_box_filter_region_is_empty_for_lines() {
		for (x2, y2) in [(20, 80), (80, 20)] {
			for units in ["objectBoundingBox", "userSpaceOnUse"] {
				let tree = parse(&format!(
					r#"<svg width="100" height="100">
						<filter id="f" filterUnits="{units}"><feOffset/></filter>
						<line id="target" x1="20" y1="20" x2="{x2}" y2="{y2}"
							stroke="red" stroke-width="10" filter="url(#f)"/>
					</svg>"#
				));
				let filter = target_filter(&tree);
				let empty = units == "objectBoundingBox";
				assert_eq!(filter.rect.is_empty(), empty, "{x2} {y2} {units}");
				assert_eq!(filter.primitives.is_empty(), empty, "{x2} {y2} {units}");
			}
		}
	}

	#[test]
	fn svg_numeric_offsets_do_not_resolve_percentages_and_negative_blur_disables_both_axes() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f">
					<feOffset dx="50%" dy="-3"/>
					<feDropShadow dx="25%" dy="-4"/>
					<feGaussianBlur stdDeviation="-2 4"/>
					<feDisplacementMap scale="25%"/>
				</filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"#,
		);
		let primitives = &target_filter(&tree).primitives;
		assert!(matches!(primitives[0].kind, FilterKind::Offset { dx: 0.0, dy: -3.0, .. }));
		assert!(matches!(primitives[1].kind, FilterKind::DropShadow { dx: 2.0, dy: -4.0, .. }));
		assert!(matches!(primitives[2].kind, FilterKind::GaussianBlur {
			std_dev_x: 0.0,
			std_dev_y: 0.0,
			..
		}));
		assert!(matches!(primitives[3].kind, FilterKind::DisplacementMap { scale: 0.0, .. }));
	}

	#[test]
	fn svg_saturation_accepts_values_outside_the_css_function_range() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f">
					<feColorMatrix type="saturate" values="-2"/>
					<feColorMatrix type="saturate" values="10"/>
				</filter>
				<rect id="target" width="10" height="10" filter="url(#f)"/>
			</svg>"#,
		);
		let primitives = &target_filter(&tree).primitives;
		assert!(matches!(primitives[0].kind, FilterKind::ColorMatrix {
			kind: ColorMatrixKind::Saturate(-2.0),
			..
		}));
		assert!(matches!(primitives[1].kind, FilterKind::ColorMatrix {
			kind: ColorMatrixKind::Saturate(10.0),
			..
		}));
	}

	#[test]
	fn turbulence_frequencies_are_unitless_and_fractional_seeds_truncate() {
		let tree = parse(
			r#"<svg width="100" height="100">
				<filter id="f" primitiveUnits="objectBoundingBox">
					<feTurbulence baseFrequency="2 3" numOctaves="2" seed="-3.9" stitchTiles="stitch"
						x="-.5" width="2"/>
					<feTurbulence baseFrequency="2 -1"/>
				</filter>
				<rect id="target" width="4" height="8" filter="url(#f)"/>
			</svg>"#,
		);
		let primitives = &target_filter(&tree).primitives;
		assert!(matches!(primitives[0].kind, FilterKind::Turbulence {
			base_frequency_x: 2.0,
			base_frequency_y: 3.0,
			seed: -3,
			num_octaves: 2,
			stitch_tiles: true,
			..
		}));
		assert_eq!([primitives[0].rect.x, primitives[0].rect.w], [-2.0, 8.0]);
		assert!(matches!(primitives[1].kind, FilterKind::Turbulence {
			base_frequency_x: 0.0,
			base_frequency_y: 0.0,
			..
		}));
	}
}
