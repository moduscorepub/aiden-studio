//! SVG paint, filter and compositing helpers for retained drawings and live
//! painters.

use std::{
	borrow::Cow,
	collections::HashMap,
	sync::{Arc, LazyLock},
};

use aiden_color::{Rgb8, Rgba, filter as matrix};
use aiden_gfx::{
	AlphaInterpolation, BlendMode, Edges, FillRule, Filter, FilterChannel, FilterColorSpace,
	FilterComposite, FilterEdge, FilterGraph as GfxGraph, FilterInput as Input, FilterKernel,
	FilterLight, FilterMorphology, FilterNode, FilterOp, FilterTransfer, Fragment, FragmentId,
	Gradient, GradientColorSpace, GradientGeometry, Layer, Paint, Path, PathBuilder, PreparedStroke,
	Radii, Scene, Spread, Stop,
};
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_svg::{
	self as svg, Color, ColorInterpolation, ColorMatrixKind, FilterKind, ImageRendering,
	PreserveAspectRatio, ShapeRendering, SpreadMethod, TransferFunction,
	eval::{Blend, FilterImage, FilterOperation, GradientKind, ResolvedFilter, rect_transform},
	units::view_box_to_transform,
};

use super::rgba;

static UNIT_RECT: LazyLock<Path> =
	LazyLock::new(|| PathBuilder::from_rect(Rect::new(0.0, 0.0, 1.0, 1.0)).expect("unit rectangle"));

/// Selects edge sampling for an SVG shape rendering hint.
pub const fn edges(mode: ShapeRendering) -> Edges {
	match mode {
		ShapeRendering::CrispEdges | ShapeRendering::OptimizeSpeed => Edges::Crisp,
		ShapeRendering::GeometricPrecision => Edges::Smooth,
	}
}

/// Converts the way SVG extends a gradient beyond its stops.
pub const fn spread(method: SpreadMethod) -> Spread {
	match method {
		SpreadMethod::Pad => Spread::Pad,
		SpreadMethod::Repeat => Spread::Repeat,
		SpreadMethod::Reflect => Spread::Reflect,
	}
}

/// Converts an SVG blend mode.
pub const fn blend_mode(mode: svg::BlendMode) -> BlendMode {
	match mode {
		svg::BlendMode::Normal => BlendMode::Normal,
		svg::BlendMode::PlusLighter => BlendMode::Plus,
		svg::BlendMode::Multiply => BlendMode::Multiply,
		svg::BlendMode::Screen => BlendMode::Screen,
		svg::BlendMode::Overlay => BlendMode::Overlay,
		svg::BlendMode::Darken => BlendMode::Darken,
		svg::BlendMode::Lighten => BlendMode::Lighten,
		svg::BlendMode::ColorDodge => BlendMode::ColorDodge,
		svg::BlendMode::ColorBurn => BlendMode::ColorBurn,
		svg::BlendMode::HardLight => BlendMode::HardLight,
		svg::BlendMode::SoftLight => BlendMode::SoftLight,
		svg::BlendMode::Difference => BlendMode::Difference,
		svg::BlendMode::Exclusion => BlendMode::Exclusion,
		svg::BlendMode::Hue => BlendMode::Hue,
		svg::BlendMode::Saturation => BlendMode::Saturation,
		svg::BlendMode::Color => BlendMode::Color,
		svg::BlendMode::Luminosity => BlendMode::Luminosity,
	}
}

/// Converts an evaluator blend.
pub const fn eval_blend(blend: Blend) -> BlendMode {
	match blend {
		Blend::Standard(mode) => blend_mode(mode),
		Blend::PlusLighter => BlendMode::Plus,
	}
}

/// A compiled SVG graph and the image/content bindings its sink must draw.
/// A binding can itself record layers with further filter graphs.
#[derive(Debug)]
pub struct Graph<T> {
	graph:   Arc<GfxGraph>,
	images:  Vec<(usize, FilterImageView, T)>,
	current: Vec<usize>,
}

/// Fitting and clipping of a resolved `feImage` viewport.
#[derive(Clone, Copy, Debug)]
pub struct FilterImageView {
	/// The authored viewport, before the enclosing filter's clip.
	pub viewport:  Rect,
	/// Viewport fit of an embedded image. Referenced elements are not fitted.
	pub aspect:    PreserveAspectRatio,
	/// Sampling hint for raster images.
	pub rendering: ImageRendering,
}

/// Records an `feImage` viewport into a retained GPU fragment.
pub fn filter_image(region: Rect, draw: impl FnOnce(&mut Scene, Affine2)) -> FilterOp {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	draw(&mut scene, Affine2::from_translation(-region.origin()));
	FilterOp::Content {
		fragment: Arc::new(Fragment {
			id: FragmentId::next(),
			version: 1,
			size: region.size(),
			origin: Vec2::ZERO,
			scene,
		}),
		rect:     region,
	}
}

impl FilterImageView {
	/// Fits an embedded image, not a referenced element, into its viewport.
	pub fn fit(self, intrinsic: Size) -> Affine2 {
		let object = Rect::from_origin_size(Vec2::ZERO, intrinsic);
		Affine2::from_translation(self.viewport.origin())
			* view_box_to_transform(object, self.aspect, self.viewport.size())
	}
}

impl<T> Graph<T> {
	/// The filter's working region in the filtered target's local space.
	pub fn region(&self) -> Rect {
		self.graph.region()
	}

	/// The final primitive's clipped output region, or no ink for an empty
	/// graph.
	pub fn output(&self) -> Rect {
		match self.graph.output() {
			Input::Node(index) => self.graph.nodes()[index].region,
			_ => Rect::ZERO,
		}
	}

	/// Binds actual image/content draws and positions the graph in layer space.
	pub fn bind(
		&self,
		map: Affine2,
		current: Rgba,
		mut image: impl FnMut(&T, FilterImageView, Rect) -> FilterOp,
	) -> Filter {
		if map == Affine2::IDENTITY
			&& self.images.is_empty()
			&& (self.current.is_empty() || current == Rgba::BLACK)
		{
			return Filter::Graph(self.graph.clone());
		}
		let mut nodes = self.graph.nodes().to_vec();
		for &(index, view, ref data) in &self.images {
			if !nodes[index].region.is_empty() {
				nodes[index].op = image(data, view, nodes[index].region);
			}
		}
		for &index in &self.current {
			let color = match &mut nodes[index].op {
				FilterOp::Flood { color }
				| FilterOp::DropShadow { color, .. }
				| FilterOp::DiffuseLighting { color, .. }
				| FilterOp::SpecularLighting { color, .. } => color,
				_ => unreachable!("only color-producing operations bind currentColor"),
			};
			*color = current.fade(color.a());
		}
		let mut region = self.graph.region();
		if map != Affine2::IDENTITY {
			region = region.transform(&map);
			for node in &mut nodes {
				node.region = node.region.transform(&map);
				node.transform = map;
			}
		}
		Filter::Graph(Arc::new(GfxGraph::new(region, nodes, self.graph.output())))
	}
}

/// Recognizes source-independent noise, optionally followed by one color
/// matrix. The GPU noise producer implements Skia's sample phase, stitch
/// rounding and color quantization and retains its lattice independently of
/// each placement.
pub(super) fn noise(filter: &svg::Filter) -> Option<aiden_gfx::TurbulenceDesc> {
	let (first, rest) = filter.primitives.split_first()?;
	let FilterKind::Turbulence {
		base_frequency_x,
		base_frequency_y,
		num_octaves,
		seed,
		stitch_tiles,
		kind,
	} = &first.kind
	else {
		return None;
	};
	// The bounded noise pipeline resolves only the octaves that an 8-bit
	// result can represent; keep unusually deep programs on the graph path.
	if *num_octaves > 9 {
		return None;
	}
	let color_matrix = match rest {
		[] => None,
		[p] if p.rect == first.rect => {
			let FilterKind::ColorMatrix { input, kind } = &p.kind else {
				return None;
			};
			if !matches!(input, svg::FilterInput::Reference(name) if name.is_empty() || name == &first.result)
			{
				return None;
			}
			let rows = kind.rows();
			Some(aiden_gfx::TurbulenceColorMatrix {
				matrix: std::array::from_fn(|col| rows.map(|row| row[col])),
				bias:   rows.map(|row| row[4]),
				linear: p.color_interpolation == ColorInterpolation::LinearRGB,
			})
		},
		_ => return None,
	};
	let region = first.rect;
	let crop = region.intersect(&filter.rect);
	if crop.is_empty() {
		return None;
	}
	let tile = [region.w as u32, region.h as u32];
	Some(aiden_gfx::TurbulenceDesc {
		crop,
		frequency: Vec2::new(*base_frequency_x, *base_frequency_y),
		octaves: *num_octaves,
		seed: *seed,
		stitch_tile: (*stitch_tiles && tile[0] > 0 && tile[1] > 0).then_some(tile),
		fractal: *kind == svg::TurbulenceKind::FractalNoise,
		linear: first.color_interpolation == ColorInterpolation::LinearRGB,
		color_matrix,
	})
}

/// Compiles a parsed SVG filter, retaining its sink-specific image sources.
pub fn static_graph<T>(
	filter: &svg::Filter,
	mut image: impl FnMut(&svg::FilterImageKind, FilterImageView) -> T,
) -> Graph<T> {
	let mut builder = GraphBuilder::new(filter.rect, filter.primitives.len());
	for primitive in &filter.primitives {
		let name = Cow::Borrowed(primitive.result.as_str());
		let rect = primitive.rect;
		let space = primitive.color_interpolation;
		match &primitive.kind {
			FilterKind::Image { aspect, rendering_mode, data } => {
				let view =
					FilterImageView { viewport: rect, aspect: *aspect, rendering: *rendering_mode };
				builder.image(rect, name, view, image(data, view));
			},
			kind => builder.operation(rect, space, name, kind),
		}
	}
	builder.finish()
}

/// Compiles an evaluator filter without converting its content into parsed SVG.
pub fn resolved_graph<N, I, C, T>(
	filter: ResolvedFilter<N, I, C>,
	mut image: impl FnMut(FilterImage<I, C>) -> T,
) -> Graph<T> {
	let mut builder = GraphBuilder::new(filter.rect, filter.primitives.len());
	for primitive in filter.primitives {
		let name = Cow::Owned(primitive.result);
		let rect = primitive.rect;
		match primitive.operation {
			FilterOperation::Svg(kind) => {
				builder.operation(rect, primitive.color_interpolation, name, &kind);
			},
			FilterOperation::Image { aspect, rendering, data } => {
				let view = FilterImageView { viewport: rect, aspect, rendering };
				builder.image(rect, name, view, image(data));
			},
		}
	}
	builder.finish()
}

struct GraphBuilder<'a, T> {
	region:  Rect,
	nodes:   Vec<FilterNode>,
	named:   HashMap<Cow<'a, str>, usize>,
	images:  Vec<(usize, FilterImageView, T)>,
	current: Vec<usize>,
}

impl<'a, T> GraphBuilder<'a, T> {
	fn new(region: Rect, count: usize) -> Self {
		Self {
			region,
			nodes: Vec::with_capacity(count),
			named: HashMap::new(),
			images: Vec::new(),
			current: Vec::new(),
		}
	}

	fn finish(mut self) -> Graph<T> {
		let output = self
			.nodes
			.len()
			.checked_sub(1)
			.map_or(Input::Transparent, Input::Node);
		let graph = Arc::new(GfxGraph::new(self.region, self.nodes, output));
		self.images.retain(|(i, ..)| graph.reaches(*i));
		self.current.retain(|&i| graph.reaches(i));
		Graph { graph, images: self.images, current: self.current }
	}

	fn image(&mut self, rect: Rect, name: Cow<'a, str>, view: FilterImageView, data: T) {
		self.images.push((self.nodes.len(), view, data));
		self.push(rect, ColorInterpolation::SRGB, name, FilterOp::Copy { input: Input::Transparent });
	}

	fn push(&mut self, rect: Rect, space: ColorInterpolation, name: Cow<'a, str>, op: FilterOp) {
		let index = self.nodes.len();
		let region = if rect.is_empty() || self.region.is_empty() {
			Rect::ZERO
		} else {
			rect.intersect(&self.region)
		};
		let space = match space {
			ColorInterpolation::SRGB => FilterColorSpace::Srgb,
			ColorInterpolation::LinearRGB => FilterColorSpace::LinearRgb,
		};
		self
			.nodes
			.push(FilterNode { op, region, transform: Affine2::IDENTITY, space });
		if !name.is_empty() {
			self.named.insert(name, index);
		}
	}

	fn operation(
		&mut self,
		rect: Rect,
		space: ColorInterpolation,
		name: Cow<'a, str>,
		kind: &FilterKind,
	) {
		use FilterKind::*;
		let input = |input: &svg::FilterInput| match input {
			svg::FilterInput::SourceGraphic => Input::SourceGraphic,
			svg::FilterInput::SourceAlpha => Input::SourceAlpha,
			svg::FilterInput::Reference(name) => self
				.named
				.get(name.as_str())
				.copied()
				.or_else(|| self.nodes.len().checked_sub(1))
				.map_or(Input::SourceGraphic, Input::Node),
		};
		let mut current = false;
		let mut color = |color: &Color, opacity| {
			current = opacity != 0.0 && matches!(color, Color::Current);
			rgba(color.resolve(Rgb8::BLACK), opacity)
		};
		let op = match kind {
			Blend { mode, input1, input2 } => FilterOp::Blend {
				input:  input(input1),
				input2: input(input2),
				mode:   blend_mode(*mode),
			},
			ColorMatrix { input: source, kind } => {
				FilterOp::ColorMatrix { input: input(source), rows: kind.rows() }
			},
			ComponentTransfer { input: source, func_r, func_g, func_b, func_a } => {
				FilterOp::ComponentTransfer {
					input:    input(source),
					channels: [func_r, func_g, func_b, func_a].map(transfer),
				}
			},
			Composite { operator, input1, input2 } => FilterOp::Composite {
				input:    input(input1),
				input2:   input(input2),
				operator: composite(*operator),
			},
			ConvolveMatrix {
				input: source,
				order_x,
				order_y,
				kernel,
				divisor,
				bias,
				target_x,
				target_y,
				edge_mode,
				preserve_alpha,
				kernel_unit_length,
			} => {
				let edge = match edge_mode {
					svg::EdgeMode::None => FilterEdge::None,
					svg::EdgeMode::Duplicate => FilterEdge::Duplicate,
					svg::EdgeMode::Wrap => FilterEdge::Wrap,
					svg::EdgeMode::Mirror => FilterEdge::Mirror,
				};
				FilterOp::ConvolveMatrix {
					input:  input(source),
					kernel: FilterKernel {
						order: [*order_x, *order_y],
						values: kernel.clone(),
						divisor: *divisor,
						bias: *bias,
						target: [*target_x, *target_y],
						unit: kernel_unit_length.map(Vec2::from_array),
						edge,
						preserve_alpha: *preserve_alpha,
					},
				}
			},
			DiffuseLighting {
				input: source,
				surface_scale,
				diffuse_constant,
				lighting_color,
				light_source,
			} => FilterOp::DiffuseLighting {
				input:         input(source),
				surface_scale: *surface_scale,
				constant:      *diffuse_constant,
				color:         color(lighting_color, 1.0),
				unit:          None,
				light:         light(*light_source),
			},
			SpecularLighting {
				input: source,
				surface_scale,
				specular_constant,
				specular_exponent,
				lighting_color,
				light_source,
			} => FilterOp::SpecularLighting {
				input:         input(source),
				surface_scale: *surface_scale,
				constant:      *specular_constant,
				exponent:      *specular_exponent,
				color:         color(lighting_color, 1.0),
				unit:          None,
				light:         light(*light_source),
			},
			DisplacementMap { input1, input2, scale, x_channel, y_channel } => {
				FilterOp::Displacement {
					input:  input(input1),
					input2: input(input2),
					scale:  *scale,
					x:      channel(*x_channel),
					y:      channel(*y_channel),
				}
			},
			DropShadow { input: source, dx, dy, std_dev_x, std_dev_y, color: tint, opacity } => {
				FilterOp::DropShadow {
					input:  input(source),
					sigma:  Vec2::new(*std_dev_x, *std_dev_y),
					offset: Vec2::new(*dx, *dy),
					color:  color(tint, *opacity),
				}
			},
			Flood { color: tint, opacity } => FilterOp::Flood { color: color(tint, *opacity) },
			GaussianBlur { input: source, std_dev_x, std_dev_y } => FilterOp::GaussianBlur {
				input: input(source),
				sigma: Vec2::new(*std_dev_x, *std_dev_y),
			},
			Image { .. } => unreachable!("feImage binds a sink-specific drawing"),
			Merge { inputs } => FilterOp::Merge { inputs: inputs.iter().map(input).collect() },
			Morphology { input: source, radius_x, radius_y, .. }
				if *radius_x < 0.0 || *radius_y < 0.0 =>
			{
				FilterOp::Copy { input: input(source) }
			},
			Morphology { input: source, operator, radius_x, radius_y } => FilterOp::Morphology {
				input:    input(source),
				radius:   Vec2::new(*radius_x, *radius_y),
				operator: match operator {
					svg::MorphologyOperator::Erode => FilterMorphology::Erode,
					svg::MorphologyOperator::Dilate => FilterMorphology::Dilate,
				},
			},
			Offset { input: source, dx, dy } => {
				FilterOp::Offset { input: input(source), offset: Vec2::new(*dx, *dy) }
			},
			Tile { input: source } => FilterOp::Tile { input: input(source) },
			Turbulence {
				base_frequency_x,
				base_frequency_y,
				num_octaves,
				seed,
				stitch_tiles,
				kind,
			} => FilterOp::Turbulence {
				frequency:   Vec2::new(*base_frequency_x, *base_frequency_y),
				octaves:     *num_octaves,
				seed:        *seed as f32,
				stitch:      *stitch_tiles,
				fractal:     matches!(kind, svg::TurbulenceKind::FractalNoise),
				stitch_rect: rect,
			},
		};
		if current {
			self.current.push(self.nodes.len());
		}
		self.push(rect, space, name, op);
	}
}

fn transfer(function: &TransferFunction) -> FilterTransfer {
	match function {
		TransferFunction::Identity => FilterTransfer::Identity,
		TransferFunction::Table(values) => FilterTransfer::Table(values.clone()),
		TransferFunction::Discrete(values) => FilterTransfer::Discrete(values.clone()),
		TransferFunction::Linear { slope, intercept } => {
			FilterTransfer::Linear { slope: *slope, intercept: *intercept }
		},
		TransferFunction::Gamma { amplitude, exponent, offset } => {
			FilterTransfer::Gamma { amplitude: *amplitude, exponent: *exponent, offset: *offset }
		},
	}
}

const fn composite(operator: svg::CompositeOperator) -> FilterComposite {
	use svg::CompositeOperator::*;
	match operator {
		Over => FilterComposite::Over,
		In => FilterComposite::In,
		Out => FilterComposite::Out,
		Atop => FilterComposite::Atop,
		Xor => FilterComposite::Xor,
		Lighter => FilterComposite::Lighter,
		Arithmetic { k1, k2, k3, k4 } => FilterComposite::Arithmetic([k1, k2, k3, k4]),
	}
}

const fn channel(channel: svg::ColorChannel) -> FilterChannel {
	match channel {
		svg::ColorChannel::R => FilterChannel::R,
		svg::ColorChannel::G => FilterChannel::G,
		svg::ColorChannel::B => FilterChannel::B,
		svg::ColorChannel::A => FilterChannel::A,
	}
}

fn light(source: svg::LightSource) -> FilterLight {
	match source {
		svg::LightSource::Distant { azimuth, elevation } => {
			FilterLight::Distant { azimuth: azimuth.to_radians(), elevation: elevation.to_radians() }
		},
		svg::LightSource::Point { x, y, z } => FilterLight::Point { position: [x, y, z] },
		svg::LightSource::Spot {
			x,
			y,
			z,
			points_at_x,
			points_at_y,
			points_at_z,
			specular_exponent,
			limiting_cone_angle,
		} => FilterLight::Spot {
			position:   [x, y, z],
			points_at:  [points_at_x, points_at_y, points_at_z],
			exponent:   specular_exponent,
			cone_angle: limiting_cone_angle.map(f32::to_radians),
		},
	}
}

/// Builds a scene gradient from resolved geometry and stops.
pub fn gradient(
	transform: Affine2,
	kind: GradientKind,
	spread: Spread,
	color_interpolation: ColorInterpolation,
	stops: Arc<[Stop]>,
) -> Gradient {
	let geometry = match kind {
		GradientKind::Linear(start, end) => GradientGeometry::Linear { start, end },
		GradientKind::Radial { center, radius, focus, fr } => {
			GradientGeometry::Focal { center, radius, focus, focus_radius: fr }
		},
	};
	let color_space = match color_interpolation {
		ColorInterpolation::SRGB => GradientColorSpace::Srgb,
		ColorInterpolation::LinearRGB => GradientColorSpace::LinearSrgb,
	};
	Gradient::new(geometry, stops)
		.with_transform(transform)
		.with_spread(spread)
		.with_interpolation(AlphaInterpolation::Straight, color_space)
		.with_later_hard_stops()
}

/// Lowers an evaluator CSS shorthand, skipping inactive effects.
pub fn css_filter(kind: &FilterKind) -> Option<Filter> {
	match kind {
		FilterKind::GaussianBlur { std_dev_x, .. } if *std_dev_x > 0.0 => {
			Some(Filter::Blur(*std_dev_x))
		},
		FilterKind::DropShadow { dx, dy, std_dev_x, color, opacity, .. } if *opacity > 0.0 => {
			Some(Filter::DropShadow {
				offset: Vec2::new(*dx, *dy),
				sigma:  *std_dev_x,
				color:  rgba(color.resolve(Rgb8::BLACK), *opacity),
			})
		},
		FilterKind::ColorMatrix { kind, .. } => match kind {
			ColorMatrixKind::Matrix(values) if values == matrix::IDENTITY.as_flattened() => None,
			ColorMatrixKind::Saturate(amount) => (*amount != 1.0).then_some(Filter::Saturate(*amount)),
			ColorMatrixKind::HueRotate(degrees) => {
				let degrees = degrees % 360.0;
				(degrees != 0.0).then(|| Filter::ColorMatrix(matrix::hue_rotate(degrees)))
			},
			_ => Some(Filter::ColorMatrix(kind.rows())),
		},
		_ => None,
	}
}

/// Scales spatial filter radii and maps shadow offsets into layer coordinates.
pub fn scale_filter(filter: &Filter, scale: f32, map_offset: impl FnOnce(Vec2) -> Vec2) -> Filter {
	match *filter {
		Filter::Blur(sigma) => Filter::Blur(sigma * scale),
		Filter::DropShadow { offset, sigma, color } => {
			Filter::DropShadow { offset: map_offset(offset), sigma: sigma * scale, color }
		},
		_ => filter.clone(),
	}
}

/// Draws a prepared stroke or, if absent, fills the path with the given rule.
pub fn draw_outlined(
	scene: &mut Scene,
	path: &Path,
	rule: FillRule,
	stroke: Option<&PreparedStroke>,
	transform: Affine2,
	paint: &Paint,
	edges: Edges,
) {
	if let Some(stroke) = stroke {
		scene.stroke_prepared_edges(path, stroke, transform, paint, edges);
	} else {
		scene.fill_path_edges(path, rule, transform, paint, edges);
	}
}

/// Draws a mask or clip silhouette, including nested masks, over the full
/// source bounds so transparent pixels also erase.
pub fn with_mask(scene: &mut Scene, bounds: Rect, luminance: bool, draw: impl FnOnce(&mut Scene)) {
	scene.push_mask(bounds, BlendMode::DestinationIn, luminance);
	draw(scene);
	scene.pop_layer();
}

/// Pushes the mask region's retained outline or a transformed unit square until
/// [`Scene::pop_clip`].
pub fn push_region(scene: &mut Scene, path: Option<&Path>, transform: Affine2) {
	scene.push_path_clip(path.unwrap_or_else(|| &UNIT_RECT), FillRule::NonZero, transform);
}

/// Limits drawing to a mask region until its callback returns.
pub fn with_region(
	scene: &mut Scene,
	path: Option<&Path>,
	transform: Affine2,
	draw: impl FnOnce(&mut Scene),
) {
	push_region(scene, path, transform);
	draw(scene);
	scene.pop_clip();
}

/// Pushes a transformed viewport clip, using a path only when the rectangle is
/// not axis aligned.
pub fn push_rect_clip(scene: &mut Scene, rect: Rect, transform: Affine2) {
	if transform == Affine2::IDENTITY {
		scene.push_clip(rect, Radii::ZERO);
	} else if transform.matrix2.x_axis.y.abs() < 1e-6 && transform.matrix2.y_axis.x.abs() < 1e-6 {
		scene.push_clip(rect.transform(&transform), Radii::ZERO);
	} else {
		push_region(scene, None, transform * rect_transform(rect));
	}
}

/// The geometry and opacity of a pattern fill or stroke, before repeating its
/// tile.
pub struct Pattern<'a> {
	/// Bounds of the visible coverage in scene coordinates, which limit the
	/// output layer.
	pub bounds:    Rect,
	/// Bounds of the visible coverage in pattern coordinates, which limit the
	/// tile count.
	pub coverage:  Rect,
	/// The first tile's rectangle in pattern coordinates, defining the
	/// repetition origin and step.
	pub tile:      Rect,
	/// Maps pattern coordinates into the scene.
	pub transform: Affine2,
	/// Opacity applied to the tiled result after coverage masking.
	pub opacity:   f32,
	/// Optional retained origin-relative clip, reused for every tile instead of
	/// rebuilding its outline.
	pub tile_clip: Option<&'a Path>,
}

impl<'a> Pattern<'a> {
	/// Opens a tiled pattern layer, allowing callers that own the scene in their
	/// own state to emit tiles between scene borrows.
	pub fn begin(self, scene: &mut Scene) -> Option<Tiles<'a>> {
		if self.coverage.is_empty() || self.tile.is_empty() {
			return None;
		}
		let x0 = ((self.coverage.x - self.tile.x) / self.tile.w).floor() as i64;
		let y0 = ((self.coverage.y - self.tile.y) / self.tile.h).floor() as i64;
		let x1 = ((self.coverage.right() - self.tile.x) / self.tile.w).ceil() as i64;
		let y1 = ((self.coverage.bottom() - self.tile.y) / self.tile.h).ceil() as i64;
		let mut layer = Layer::new(self.bounds);
		layer.opacity = self.opacity;
		scene.push_layer(layer);
		Some(Tiles { pattern: self, indices: [x0, y0, x1, y1] })
	}
}

/// An open pattern layer, with its visible tile placements and final coverage
/// mask.
#[must_use = "finish the tiles to close the pattern layer"]
pub struct Tiles<'a> {
	pattern: Pattern<'a>,
	indices: [i64; 4],
}

impl Tiles<'_> {
	/// Returns the affine placements of visible tiles in row-major paint order.
	pub fn placements(&self) -> impl Iterator<Item = Affine2> + '_ {
		let [x0, y0, x1, y1] = self.indices;
		let step = Vec2::from(self.pattern.tile.size());
		let origin = self.pattern.tile.origin();
		let transform = self.pattern.transform;
		(y0..y1).flat_map(move |y| {
			(x0..x1).map(move |x| {
				let offset = origin + step * Vec2::new(x as f32, y as f32);
				transform * Affine2::from_translation(offset)
			})
		})
	}

	/// Pushes a tile's clip and returns its origin-relative rectangle for
	/// content culling.
	pub fn push_clip(&self, scene: &mut Scene, placement: Affine2) -> Rect {
		let clip = Rect::from_origin_size(Vec2::ZERO, self.pattern.tile.size());
		if let Some(path) = self.pattern.tile_clip {
			scene.push_path_clip(path, FillRule::NonZero, placement);
		} else {
			push_rect_clip(scene, clip, placement);
		}
		clip
	}

	/// Masks the repeated tiles to an opaque fill or stroke silhouette and
	/// closes the pattern layer.
	pub fn finish(self, scene: &mut Scene, draw_coverage: impl FnOnce(&mut Scene, &Paint)) {
		with_mask(scene, self.pattern.bounds, false, |scene| {
			draw_coverage(scene, &Paint::Solid(Rgba::WHITE));
		});
		scene.pop_layer();
	}
}

/// Emits clipped pattern tiles through a content callback, then masks them to
/// the caller's fill or stroke coverage.
pub fn draw_pattern(
	scene: &mut Scene,
	pattern: Pattern<'_>,
	mut draw_tile: impl FnMut(&mut Scene, Affine2, Rect),
	draw_coverage: impl FnOnce(&mut Scene, &Paint),
) {
	let Some(tiles) = pattern.begin(scene) else {
		return;
	};
	for placement in tiles.placements() {
		let clip = tiles.push_clip(scene, placement);
		draw_tile(scene, placement, clip);
		scene.pop_clip();
	}
	tiles.finish(scene, draw_coverage);
}
