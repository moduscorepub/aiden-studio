//! Ordered, named-result-free filter graphs. Recorders resolve references
//! before recording.

use std::{
	hash::{Hash, Hasher},
	sync::Arc,
};

use aiden_color::Rgba;
use aiden_hash::ContentHasher;
use aiden_math::{Affine2, Vec2};

use crate::{BlendMode, Fragment, ImageId, Rect, damage::Feed, limits::MAX_KERNEL};

/// The color space of a primitive's color math. Geometry and alpha are
/// unchanged.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilterColorSpace {
	/// Gamma-encoded sRGB.
	Srgb,
	/// Linear-light sRGB.
	#[default]
	LinearRgb,
}

/// The source of a primitive input. Node references must point backwards.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilterInput {
	/// The filtered layer before any graph primitive runs.
	SourceGraphic,
	/// The original layer's alpha with RGB set to zero.
	SourceAlpha,
	/// Transparent black at every pixel.
	Transparent,
	/// The result at this zero-based index in [`FilterGraph::nodes`].
	Node(usize),
}

/// A primitive and its coordinate system in the filtered layer.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterNode {
	/// The operation producing the node's image.
	pub op:        FilterOp,
	/// The primitive subregion in layer-local logical px, before the graph's
	/// clip.
	pub region:    Rect,
	/// Maps primitive points and vectors to layer-local logical px.
	pub transform: Affine2,
	/// The working color space for this operation.
	pub space:     FilterColorSpace,
}

/// The immutable payload of [`crate::Filter::Graph`].
#[derive(Clone, Debug, PartialEq)]
pub struct FilterGraph {
	region:   Rect,
	nodes:    Vec<FilterNode>,
	output:   FilterInput,
	compiled: Option<Compiled>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compiled {
	order:        Vec<usize>,
	/// The result is pinned one past the last pass; `usize::MAX` marks nodes
	/// that don't contribute to the output.
	last_readers: Vec<usize>,
}

/// A function of one normalized, unpremultiplied color or alpha channel.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterTransfer {
	/// Leave the channel unchanged.
	Identity,
	/// Interpolate between samples spaced evenly across the input range.
	Table(Vec<f32>),
	/// Select one sample from equally sized bins across the input range.
	Discrete(Vec<f32>),
	/// Compute `slope * x + intercept` for input `x`.
	Linear {
		/// Multiplier on the input channel.
		slope:     f32,
		/// Output at zero input.
		intercept: f32,
	},
	/// Compute `amplitude * x^exponent + offset` for input `x`.
	Gamma {
		/// Multiplier on the power term.
		amplitude: f32,
		/// Power applied to the input channel.
		exponent:  f32,
		/// Value added after the power term.
		offset:    f32,
	},
}

/// How a source and backdrop combine in a composite primitive.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FilterComposite {
	/// Draw the source over the backdrop.
	Over,
	/// Keep the source only where the backdrop has coverage.
	In,
	/// Keep the source only where the backdrop lacks coverage.
	Out,
	/// Draw the source over the backdrop, preserving backdrop coverage.
	Atop,
	/// Keep each input only where the other lacks coverage.
	Xor,
	/// Add premultiplied channels, including alpha, with saturation.
	Lighter,
	/// Apply `k1 * a * b + k2 * a + k3 * b + k4` to each premultiplied
	/// channel, including alpha. Coefficients are `[k1, k2, k3, k4]`.
	Arithmetic([f32; 4]),
}

/// A channel of the displacement map, read before premultiplication.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilterChannel {
	/// Red.
	R,
	/// Green.
	G,
	/// Blue.
	B,
	/// Alpha (coverage).
	A,
}

/// The reduction over a morphology primitive's rectangular neighborhood.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilterMorphology {
	/// Take the minimum in each channel, shrinking opaque features.
	Erode,
	/// Take the maximum in each channel, growing opaque features.
	Dilate,
}

/// How convolution samples beyond its input image's subregion.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilterEdge {
	/// Read transparent black.
	None,
	/// Repeat the nearest edge texel.
	Duplicate,
	/// Repeat the input as a tile.
	Wrap,
	/// Repeat the input in alternating reflected tiles.
	Mirror,
}

/// A two-dimensional convolution kernel and its sampling parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterKernel {
	/// Kernel dimensions as `[columns, rows]`.
	pub order:          [u32; 2],
	/// Coefficients in row-major order, rotated by convolution.
	pub values:         Vec<f32>,
	/// Nonzero value dividing the weighted sum.
	pub divisor:        f32,
	/// Amount added after division.
	pub bias:           f32,
	/// Zero-based `[column, row]` aligned with the output sample.
	pub target:         [u32; 2],
	/// `None` uses adjacent raster texels; an explicit value uses primitive
	/// units.
	pub unit:           Option<Vec2>,
	/// Sampling rule outside the input subregion.
	pub edge:           FilterEdge,
	/// Keep the input alpha and convolve only the straight color channels.
	pub preserve_alpha: bool,
}

/// A light illuminating the height field defined by an input's alpha.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FilterLight {
	/// Parallel rays with a fixed direction across the image.
	Distant {
		/// Angle from positive x toward positive y, in radians.
		azimuth:   f32,
		/// Angle above the x-y plane, in radians.
		elevation: f32,
	},
	/// A light radiating from a position in all directions.
	Point {
		/// Light position `[x, y, z]` in primitive units.
		position: [f32; 3],
	},
	/// A positional light aimed along an axis, optionally limited to a cone.
	Spot {
		/// Light position `[x, y, z]` in primitive units.
		position:   [f32; 3],
		/// Aim point `[x, y, z]` in primitive units.
		points_at:  [f32; 3],
		/// Power controlling falloff away from the beam axis.
		exponent:   f32,
		/// Optional cutoff angle from the beam axis, in radians.
		cone_angle: Option<f32>,
	},
}

/// Numerical SVG filter primitives; all lengths, points, and vectors in a
/// primitive use its own coordinate system, except its node's output region.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterOp {
	/// Copy an input into the primitive subregion.
	Copy {
		/// Image to copy.
		input: FilterInput,
	},
	/// Apply an affine transform to the straight RGBA channels.
	ColorMatrix {
		/// Image to transform.
		input: FilterInput,
		/// One row per RGBA output: four RGBA coefficients followed by a bias.
		rows:  [[f32; 5]; 4],
	},
	/// Remap each straight RGBA channel independently.
	ComponentTransfer {
		/// Image to remap.
		input:    FilterInput,
		/// Transfer functions in red, green, blue, alpha order.
		channels: [FilterTransfer; 4],
	},
	/// Fill the primitive subregion with a constant color.
	Flood {
		/// Straight sRGB fill color, including opacity.
		color: Rgba,
	},
	/// Blend a source against a backdrop with a CSS blend mode.
	Blend {
		/// Source image.
		input:  FilterInput,
		/// Backdrop image.
		input2: FilterInput,
		/// Color blending equation.
		mode:   BlendMode,
	},
	/// Composite two inputs using their premultiplied channels.
	Composite {
		/// Source image.
		input:    FilterInput,
		/// Backdrop image.
		input2:   FilterInput,
		/// Equation for combining the two images.
		operator: FilterComposite,
	},
	/// Place an uploaded image in `rect`, with transparent pixels outside it.
	Image {
		/// Handle of the uploaded image.
		image: ImageId,
		/// Destination rectangle in primitive space.
		rect:  Rect,
	},
	/// Place a GPU-rastered retained recording in `rect`; origin is its own
	/// texel zero.
	Content {
		/// Retained drawing to rasterize.
		fragment: Arc<Fragment>,
		/// Destination rectangle in primitive space.
		rect:     Rect,
	},
	/// Distort an image using channels of a second image as offsets.
	Displacement {
		/// Image to sample at displaced coordinates.
		input:  FilterInput,
		/// Displacement map; a channel value of 0.5 causes no offset.
		input2: FilterInput,
		/// Multiplier on the centered channel values, in primitive units.
		scale:  f32,
		/// Map channel selecting the x offset.
		x:      FilterChannel,
		/// Map channel selecting the y offset.
		y:      FilterChannel,
	},
	/// Erode or dilate each premultiplied channel over a rectangular footprint.
	Morphology {
		/// Image to erode or dilate.
		input:    FilterInput,
		/// Horizontal and vertical half-widths in primitive units.
		radius:   Vec2,
		/// Whether to take the minimum or maximum over the footprint.
		operator: FilterMorphology,
	},
	/// Convolve an image with a matrix of sample weights.
	ConvolveMatrix {
		/// Image to sample.
		input:  FilterInput,
		/// Sample weights, spacing, and boundary treatment.
		kernel: FilterKernel,
	},
	/// Shade the input alpha as a height field with diffuse lighting.
	DiffuseLighting {
		/// Image supplying the height field through its alpha.
		input:         FilterInput,
		/// Height at full alpha, in primitive units.
		surface_scale: f32,
		/// Diffuse reflection coefficient.
		constant:      f32,
		/// Light color in sRGB; its alpha is ignored.
		color:         Rgba,
		/// Normal-sampling step in primitive units, or `None` for adjacent raster
		/// texels.
		unit:          Option<Vec2>,
		/// Light source and its geometry.
		light:         FilterLight,
	},
	/// Shade the input alpha as a height field with specular highlights.
	SpecularLighting {
		/// Image supplying the height field through its alpha.
		input:         FilterInput,
		/// Height at full alpha, in primitive units.
		surface_scale: f32,
		/// Specular reflection coefficient.
		constant:      f32,
		/// Shininess power controlling the width of the highlight.
		exponent:      f32,
		/// Light color in sRGB; its alpha is ignored.
		color:         Rgba,
		/// Normal-sampling step in primitive units, or `None` for adjacent raster
		/// texels.
		unit:          Option<Vec2>,
		/// Light source and its geometry.
		light:         FilterLight,
	},
	/// Translate an image.
	Offset {
		/// Image to translate.
		input:  FilterInput,
		/// Translation along the primitive's x and y axes.
		offset: Vec2,
	},
	/// Blur an image with a Gaussian along the primitive's axes.
	GaussianBlur {
		/// Image to blur.
		input: FilterInput,
		/// Horizontal and vertical Gaussian standard deviations in primitive
		/// units.
		sigma: Vec2,
	},
	/// Draw a tinted, blurred copy of the input's alpha behind the input.
	DropShadow {
		/// Image providing the shadow silhouette and the foreground.
		input:  FilterInput,
		/// Horizontal and vertical Gaussian standard deviations in primitive
		/// units.
		sigma:  Vec2,
		/// Shadow translation along the primitive's x and y axes.
		offset: Vec2,
		/// Straight sRGB shadow tint, including opacity.
		color:  Rgba,
	},
	/// Repeat an input's subregion to fill the primitive subregion.
	Tile {
		/// Image whose subregion defines the tile.
		input: FilterInput,
	},
	/// Generate procedural noise with independent RGBA channels.
	Turbulence {
		/// Base frequencies along the primitive axes, in cycles per primitive
		/// unit.
		frequency:   Vec2,
		/// Number of noise layers at successively doubled frequencies.
		octaves:     u32,
		/// Seed controlling the repeatable noise pattern.
		seed:        f32,
		/// Adjust the noise to repeat seamlessly across `stitch_rect`.
		stitch:      bool,
		/// Use signed fractal noise rather than absolute-value turbulence.
		fractal:     bool,
		/// Tile origin and repeat dimensions in primitive space.
		stitch_rect: Rect,
	},
	/// Source-over in drawing order (the last input is drawn on top).
	Merge {
		/// Images in back-to-front drawing order.
		inputs: Vec<FilterInput>,
	},
}

impl FilterOp {
	pub(crate) fn inputs(&self) -> impl Iterator<Item = FilterInput> + '_ {
		use FilterOp::*;
		let (fixed, many): (_, &[_]) = match self {
			Copy { input }
			| ColorMatrix { input, .. }
			| ComponentTransfer { input, .. }
			| Morphology { input, .. }
			| ConvolveMatrix { input, .. }
			| DiffuseLighting { input, .. }
			| SpecularLighting { input, .. }
			| Offset { input, .. }
			| GaussianBlur { input, .. }
			| DropShadow { input, .. }
			| Tile { input } => ([Some(*input), None], &[]),
			Blend { input, input2, .. }
			| Composite { input, input2, .. }
			| Displacement { input, input2, .. } => ([Some(*input), Some(*input2)], &[]),
			Merge { inputs } => ([None; 2], inputs),
			Flood { .. } | Image { .. } | Content { .. } | Turbulence { .. } => ([None; 2], &[]),
		};
		fixed.into_iter().flatten().chain(many.iter().copied())
	}

	fn valid(&self) -> bool {
		fn finite<const N: usize>(v: [f32; N]) -> bool {
			v.into_iter().all(f32::is_finite)
		}
		fn positive(v: Vec2) -> bool {
			v.is_finite() && v.x > 0.0 && v.y > 0.0
		}
		fn nonnegative(v: Vec2) -> bool {
			v.is_finite() && v.x >= 0.0 && v.y >= 0.0
		}
		fn valid_light(light: &FilterLight) -> bool {
			match *light {
				FilterLight::Distant { azimuth, elevation } => finite([azimuth, elevation]),
				FilterLight::Point { position } => finite(position),
				FilterLight::Spot { position, points_at, exponent, cone_angle } => {
					finite(position)
						&& finite(points_at)
						&& exponent.is_finite()
						&& cone_angle.is_none_or(f32::is_finite)
				},
			}
		}
		use FilterOp::*;
		match self {
			ColorMatrix { rows, .. } => rows.iter().copied().all(finite),
			ComponentTransfer { channels, .. } => channels.iter().all(|channel| match channel {
				FilterTransfer::Identity => true,
				FilterTransfer::Table(v) | FilterTransfer::Discrete(v) => {
					v.iter().all(|x| x.is_finite())
				},
				FilterTransfer::Linear { slope, intercept } => finite([*slope, *intercept]),
				FilterTransfer::Gamma { amplitude, exponent, offset } => {
					finite([*amplitude, *exponent, *offset])
				},
			}),
			Composite { operator: FilterComposite::Arithmetic(values), .. } => finite(*values),
			Blend { mode, .. } => (*mode as u8) <= 16,
			Flood { color } => finite(color.0),
			Image { rect, .. } => valid_rect(rect),
			Content { fragment, rect } => {
				valid_rect(rect) && positive(Vec2::new(fragment.size.w, fragment.size.h))
			},
			Displacement { scale, .. } => scale.is_finite(),
			Morphology { radius, .. } => nonnegative(*radius),
			ConvolveMatrix { kernel: k, .. } => {
				k.order[0]
					.checked_mul(k.order[1])
					.is_some_and(|n| n as usize == k.values.len() && n <= MAX_KERNEL)
					&& k.target[0] < k.order[0]
					&& k.target[1] < k.order[1]
					&& k.divisor != 0.0
					&& finite([k.divisor, k.bias])
					&& k.values.iter().all(|x| x.is_finite())
					&& k.unit.is_none_or(positive)
			},
			DiffuseLighting { surface_scale, constant, color, unit, light, .. } => {
				finite([*surface_scale, *constant])
					&& finite(color.0)
					&& unit.is_none_or(positive)
					&& valid_light(light)
			},
			SpecularLighting { surface_scale, constant, exponent, color, unit, light, .. } => {
				finite([*surface_scale, *constant, *exponent])
					&& finite(color.0)
					&& unit.is_none_or(positive)
					&& valid_light(light)
			},
			Offset { offset, .. } => offset.is_finite(),
			GaussianBlur { sigma, .. } => nonnegative(*sigma),
			DropShadow { sigma, offset, color, .. } => {
				nonnegative(*sigma) && offset.is_finite() && finite(color.0)
			},
			Turbulence { frequency, seed, stitch_rect, .. } => {
				nonnegative(*frequency) && seed.is_finite() && valid_rect(stitch_rect)
			},
			_ => true,
		}
	}
}

fn valid_rect(rect: &Rect) -> bool {
	[rect.x, rect.y, rect.right(), rect.bottom()]
		.into_iter()
		.all(f32::is_finite)
		&& rect.w >= 0.0
		&& rect.h >= 0.0
}

impl FilterGraph {
	/// Creates an immutable graph. Inputs may only refer to earlier nodes.
	/// A layer ignores the entire graph if any declaration is invalid.
	pub fn new(region: Rect, nodes: Vec<FilterNode>, output: FilterInput) -> Self {
		let mut graph = Self { region, nodes, output, compiled: None };
		if graph.valid_definition() {
			graph.compiled = Some(graph.compile());
		}
		graph
	}

	/// The filter region in layer-local logical px.
	pub const fn region(&self) -> Rect {
		self.region
	}

	/// Primitives in declaration order, including those unused by the output.
	pub fn nodes(&self) -> &[FilterNode] {
		&self.nodes
	}

	/// The image returned by the graph, clipped to its filter region.
	pub const fn output(&self) -> FilterInput {
		self.output
	}

	/// Whether the output depends on the specified primitive.
	pub fn reaches(&self, index: usize) -> bool {
		self
			.last_readers()
			.get(index)
			.is_some_and(|&last| last != usize::MAX)
	}

	pub(crate) const fn valid(&self) -> bool {
		self.compiled.is_some()
	}

	pub(crate) fn last_readers(&self) -> &[usize] {
		self
			.compiled
			.as_ref()
			.map_or(&[], |plan| plan.last_readers.as_slice())
	}

	pub(crate) fn live_nodes(
		&self,
	) -> impl ExactSizeIterator<Item = (usize, &FilterNode)> + DoubleEndedIterator {
		let order = self
			.compiled
			.as_ref()
			.map_or(&[][..], |plan| plan.order.as_slice());
		order.iter().map(|&i| (i, &self.nodes[i]))
	}

	fn compile(&self) -> Compiled {
		let FilterInput::Node(output) = self.output else {
			return Compiled::default();
		};
		let mut last = vec![usize::MAX; output + 1];
		let mut order = Vec::new();
		if !self.input_region(self.output).is_empty() {
			last[output] = output + 1;
		}
		for i in (0..=output).rev() {
			if last[i] == usize::MAX {
				continue;
			}
			order.push(i);
			for input in self.nodes[i].op.inputs() {
				if let FilterInput::Node(at) = input
					&& last[at] == usize::MAX
					&& !self.input_region(input).is_empty()
				{
					last[at] = i;
				}
			}
		}
		order.reverse();
		Compiled { order, last_readers: last }
	}

	fn valid_definition(&self) -> bool {
		const fn defined(input: FilterInput, at: usize) -> bool {
			!matches!(input, FilterInput::Node(i) if i >= at)
		}
		valid_rect(&self.region)
			&& defined(self.output, self.nodes.len())
			&& self.nodes.iter().enumerate().all(|(i, n)| {
				let det = n.transform.matrix2.determinant();
				valid_rect(&n.region)
					&& n.transform.is_finite()
					&& det.is_finite()
					&& det != 0.0
					&& n.transform.inverse().is_finite()
					&& n.op.valid()
					&& n.op.inputs().all(|input| defined(input, i))
			})
	}

	/// The output subregion in layer-local logical px, or empty if invalid.
	pub(crate) fn output_region(&self) -> Rect {
		if self.valid() {
			self.input_region(self.output)
		} else {
			Rect::ZERO
		}
	}

	fn input_region(&self, input: FilterInput) -> Rect {
		match input {
			FilterInput::SourceGraphic | FilterInput::SourceAlpha => self.region,
			FilterInput::Transparent => Rect::ZERO,
			FilterInput::Node(i) => self.nodes[i].region.intersect(&self.region),
		}
	}

	/// All texels needed for the visible result, including samples from
	/// branches invisible in the parent and disjoint or non-local reads.
	pub(crate) fn working_region(&self, visible: Rect, one_texel: f32) -> Rect {
		let mut work = visible.intersect(&self.output_region());
		let FilterInput::Node(last) = self.output else {
			return work;
		};
		if work.is_empty() {
			return work;
		}
		let mut requested = vec![Rect::ZERO; last + 1];
		requested[last] = work;
		fn extend(out: &mut Rect, additional: Rect) {
			if !additional.is_empty() {
				*out = if out.is_empty() {
					additional
				} else {
					out.union(&additional)
				};
			}
		}
		for (i, node) in self.live_nodes().rev() {
			let want = requested[i];
			if want.is_empty() {
				continue;
			}
			for (index, input) in node.op.inputs().enumerate() {
				let available = self.input_region(input);
				if available.is_empty() {
					continue;
				}
				let axis_x = node.transform.matrix2.x_axis;
				let axis_y = node.transform.matrix2.y_axis;
				let halo = |radius: Vec2, extra: f32| {
					axis_x.abs() * radius.x + axis_y.abs() * radius.y + Vec2::splat(extra)
				};
				let expand = |rect: Rect, amount: Vec2| {
					Rect::new(
						rect.x - amount.x,
						rect.y - amount.y,
						rect.w + 2.0 * amount.x,
						rect.h + 2.0 * amount.y,
					)
				};
				use FilterOp::*;
				let read = match &node.op {
					Tile { .. } => available,
					Offset { offset, .. } => {
						(want - node.transform.transform_vector2(*offset)).outset(one_texel)
					},
					GaussianBlur { sigma, .. } => expand(want, halo(*sigma * 3.0, one_texel)),
					DropShadow { sigma, offset, .. } => {
						let shadow = want - node.transform.transform_vector2(*offset);
						want.union(&expand(shadow, halo(*sigma * 3.0, one_texel)))
					},
					Displacement { scale, .. } if index == 0 => {
						expand(want, halo(Vec2::splat(scale.abs() * 0.5), one_texel))
					},
					Morphology { radius, .. } => {
						let cardinal =
							(axis_x.y == 0.0 && axis_y.x == 0.0) || (axis_x.x == 0.0 && axis_y.y == 0.0);
						// Rounding the radii needs one pixel of slack. A rotated
						// lattice also resamples once on entry and once on exit.
						let pad = f64::from(one_texel) * if cardinal { 1.0 } else { 4.0 };
						let d = axis_x.as_dvec2().abs() * f64::from(radius.x)
							+ axis_y.as_dvec2().abs() * f64::from(radius.y)
							+ aiden_math::DVec2::splat(pad);
						// Clip before converting back; valid radii need not fit in
						// a device row or even a finite f32 intermediate extent.
						let lo = (want.origin().as_dvec2() - d).max(available.origin().as_dvec2());
						let hi = (want.max().as_dvec2() + d).min(available.max().as_dvec2());
						if lo.x < hi.x && lo.y < hi.y {
							Rect::from_corners(lo.as_vec2(), hi.as_vec2())
						} else {
							Rect::ZERO
						}
					},
					ConvolveMatrix { kernel, .. } => {
						let [w, h] = kernel.order;
						let [tx, ty] = kernel.target;
						let step = kernel.unit.unwrap_or_else(|| {
							Vec2::new(one_texel / axis_x.length(), one_texel / axis_y.length())
						});
						let farthest = Vec2::new(tx.max(w - 1 - tx) as f32, ty.max(h - 1 - ty) as f32);
						let reached = expand(want, halo(step * farthest, one_texel));
						match kernel.edge {
							FilterEdge::Wrap | FilterEdge::Mirror
								if !available.contains_rect(&reached) =>
							{
								available
							},
							FilterEdge::Duplicate => {
								let start = available.origin();
								let end = (available.max() - Vec2::splat(one_texel)).max(start);
								let lo = reached.origin().clamp(start, end);
								let hi = reached.max().clamp(start, available.max());
								Rect::new(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y).outset(one_texel)
							},
							_ => reached,
						}
					},
					DiffuseLighting { unit, .. } | SpecularLighting { unit, .. } => {
						expand(want, unit.map_or(Vec2::splat(one_texel * 2.0), |u| halo(u, one_texel)))
					},
					_ => want,
				}
				.intersect(&available);
				if let FilterInput::Node(at) = input {
					extend(&mut requested[at], read);
				}
				extend(&mut work, read);
			}
		}
		work
	}

	pub(crate) fn images(&self) -> impl Iterator<Item = ImageId> + '_ {
		self.live_nodes().filter_map(|(_, n)| match n.op {
			FilterOp::Image { image, rect } if !rect.is_empty() => Some(image),
			_ => None,
		})
	}

	pub(crate) fn contents(&self) -> impl Iterator<Item = (&Arc<Fragment>, Rect)> + '_ {
		self.live_nodes().filter_map(|(_, n)| match &n.op {
			FilterOp::Content { fragment, rect } if !rect.is_empty() => {
				Some((fragment, map_rect(n.transform, rect)))
			},
			_ => None,
		})
	}
}

/// Axis-aligned extent of a rectangle after a plane mapping.
pub fn map_rect(transform: Affine2, rect: &Rect) -> Rect {
	if rect.is_empty() {
		Rect::ZERO
	} else {
		rect.transform(&transform)
	}
}

impl Feed for FilterGraph {
	fn feed(&self, h: &mut ContentHasher) {
		self.region.feed(h);
		self.output.hash(h);
		let nodes = self.live_nodes();
		h.write_usize(nodes.len());
		for (_, node) in nodes {
			node.region.feed(h);
			node.transform.to_cols_array().feed(h);
			node.space.hash(h);
			node.op.feed(h);
		}
	}
}

impl Feed for FilterOp {
	fn feed(&self, h: &mut ContentHasher) {
		std::mem::discriminant(self).hash(h);
		for input in self.inputs() {
			input.hash(h);
		}
		use FilterOp::*;
		match self {
			Copy { .. } | Tile { .. } => {},
			Merge { inputs } => inputs.len().hash(h),
			ColorMatrix { rows, .. } => rows.feed(h),
			ComponentTransfer { channels, .. } => {
				for c in channels {
					c.feed(h);
				}
			},
			Flood { color } => color.feed(h),
			Blend { mode, .. } => mode.feed(h),
			Composite { operator, .. } => {
				std::mem::discriminant(operator).hash(h);
				if let FilterComposite::Arithmetic(v) = operator {
					v.feed(h);
				}
			},
			Image { image, rect } => {
				image.0.feed(h);
				rect.feed(h);
			},
			Content { fragment, rect } => {
				fragment.id.get().feed(h);
				fragment.version.feed(h);
				rect.feed(h);
			},
			Displacement { scale, x, y, .. } => {
				scale.feed(h);
				x.hash(h);
				y.hash(h);
			},
			Morphology { radius, operator, .. } => {
				radius.feed(h);
				operator.hash(h);
			},
			ConvolveMatrix { kernel: k, .. } => {
				k.order.hash(h);
				k.values.as_slice().feed(h);
				k.divisor.feed(h);
				k.bias.feed(h);
				k.target.hash(h);
				k.unit.feed(h);
				k.edge.hash(h);
				k.preserve_alpha.feed(h);
			},
			DiffuseLighting { surface_scale, constant, color, unit, light, .. } => {
				surface_scale.feed(h);
				constant.feed(h);
				color.feed(h);
				unit.feed(h);
				light.feed(h);
			},
			SpecularLighting { surface_scale, constant, exponent, color, unit, light, .. } => {
				surface_scale.feed(h);
				constant.feed(h);
				exponent.feed(h);
				color.feed(h);
				unit.feed(h);
				light.feed(h);
			},
			Offset { offset, .. } => offset.feed(h),
			GaussianBlur { sigma, .. } => sigma.feed(h),
			DropShadow { sigma, offset, color, .. } => {
				sigma.feed(h);
				offset.feed(h);
				color.feed(h);
			},
			Turbulence { frequency, octaves, seed, stitch, fractal, stitch_rect } => {
				frequency.feed(h);
				octaves.hash(h);
				seed.feed(h);
				stitch.feed(h);
				fractal.feed(h);
				stitch_rect.feed(h);
			},
		}
	}
}

impl Feed for FilterTransfer {
	fn feed(&self, h: &mut ContentHasher) {
		std::mem::discriminant(self).hash(h);
		match self {
			Self::Identity => {},
			Self::Table(v) | Self::Discrete(v) => v.as_slice().feed(h),
			Self::Linear { slope, intercept } => [*slope, *intercept].feed(h),
			Self::Gamma { amplitude, exponent, offset } => [*amplitude, *exponent, *offset].feed(h),
		}
	}
}

impl Feed for FilterLight {
	fn feed(&self, h: &mut ContentHasher) {
		std::mem::discriminant(self).hash(h);
		match self {
			Self::Distant { azimuth, elevation } => [*azimuth, *elevation].feed(h),
			Self::Point { position } => position.feed(h),
			Self::Spot { position, points_at, exponent, cone_angle } => {
				position.feed(h);
				points_at.feed(h);
				exponent.feed(h);
				cone_angle.feed(h);
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unused_graph_images_do_not_enter_scene_dependencies_or_the_graph_fingerprint() {
		let region = Rect::new(0.0, 0.0, 8.0, 8.0);
		let node = |op| FilterNode {
			op,
			region,
			space: FilterColorSpace::Srgb,
			transform: Affine2::IDENTITY,
		};
		let graph = |unused, live| {
			let fragment = Arc::new(Fragment {
				id:      crate::FragmentId::next(),
				version: 1,
				size:    region.size(),
				origin:  Vec2::ZERO,
				scene:   crate::Scene::new(aiden_color::Rgba8::TRANSPARENT),
			});
			Arc::new(FilterGraph::new(
				region,
				vec![
					node(FilterOp::Image { image: unused, rect: region }),
					node(FilterOp::Content { fragment, rect: region }),
					node(FilterOp::Image { image: live, rect: region }),
					node(FilterOp::Copy { input: FilterInput::Node(2) }),
				],
				FilterInput::Node(3),
			))
		};
		let first = graph(ImageId(1), ImageId(2));
		let next = graph(ImageId(3), ImageId(2));
		use crate::damage::hash_of;
		assert_eq!(hash_of(first.as_ref()), hash_of(next.as_ref()));
		assert_ne!(hash_of(first.as_ref()), hash_of(graph(ImageId(1), ImageId(3)).as_ref()));
		let mut scene = crate::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		let mut layer = crate::Layer::new(region);
		layer.filters.push(crate::Filter::Graph(first));
		scene.push_layer(layer);
		scene.pop_layer();
		assert!(scene.fragments().next().is_none());
		assert!(scene.image_dependencies().eq([ImageId(2)]));
	}

	#[test]
	fn an_unreachable_forward_reference_invalidates_the_whole_graph() {
		let region = Rect::new(0.0, 0.0, 8.0, 8.0);
		let node = |op| FilterNode {
			op,
			region,
			space: FilterColorSpace::Srgb,
			transform: Affine2::IDENTITY,
		};
		let graph = FilterGraph::new(
			region,
			vec![
				node(FilterOp::Flood { color: Rgba::WHITE }),
				node(FilterOp::Copy { input: FilterInput::Node(2) }),
				node(FilterOp::Copy { input: FilterInput::SourceGraphic }),
			],
			FilterInput::Node(0),
		);
		assert!(!graph.valid());
	}
}
