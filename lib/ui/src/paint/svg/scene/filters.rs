use std::{cell::RefCell, mem, rc::Rc};

use smallvec::SmallVec;
use aiden_color::Rgba;
use aiden_math::{Affine2, Rect, Size, Vec2};
use aiden_svg::eval::{
	FilterImage, FilterImageBinding, FilterOperation, FilterSpec, ResolvedFilter,
};
use aiden_svg_gfx::emit;

use super::{Content, Emitter, Frame, Scratch};
use crate::{
	ComputedStyle, NodeId,
	css::{FilterFnId, Property, Value},
	gfx,
	paint::{
		functions::{self, FilterCx},
		url_image::UrlImage,
	},
};

/// A native effect or registered CSS filter used by the live SVG sink.
#[derive(Clone)]
pub struct Filter {
	kind: Kind,
}

#[derive(Clone)]
enum Kind {
	Native(Option<gfx::Filter>),
	Graph {
		topology: Rc<Topology>,
		images:   Option<Rc<ImageBindings>>,
	},
	Registered {
		id:       FilterFnId,
		property: Property,
		index:    usize,
		args:     SmallVec<[Value; 4]>,
	},
}

pub(super) type ImageBindings = Vec<Option<FilterImage<UrlImage, Content>>>;

struct Topology {
	graph:   emit::Graph<usize>,
	body:    Option<NodeId>,
	sources: Vec<FilterImageBinding<NodeId>>,
	// A positioned graph without images is also stable across paints.
	bound:   RefCell<Option<(Affine2, Rgba, gfx::Filter)>>,
}

impl Filter {
	/// Resolves a registered CSS filter call.
	pub(super) fn registered(
		property: Property,
		index: usize,
		spec: FilterSpec<'_>,
	) -> Option<Self> {
		let FilterSpec::Registered { id, args } = spec else {
			return None;
		};
		functions::filter(id)?;
		Some(Self {
			kind: Kind::Registered { id, property, index, args: args.iter().cloned().collect() },
		})
	}

	pub(in crate::paint::svg) fn definition_body(&self) -> Option<NodeId> {
		match &self.kind {
			Kind::Graph { topology, .. } => topology.body,
			_ => None,
		}
	}

	pub(super) fn image_bindings(&self) -> &[FilterImageBinding<NodeId>] {
		match &self.kind {
			Kind::Graph { topology, .. } => &topology.sources,
			_ => &[],
		}
	}

	pub(super) fn bind_images(&mut self, bindings: ImageBindings) {
		let Kind::Graph { images, .. } = &mut self.kind else {
			unreachable!("only graph filters can bind images");
		};
		*images = Some(Rc::new(bindings));
	}

	/// Reports whether the effect applies to this style.
	pub(super) fn active(&self, style: &ComputedStyle) -> bool {
		match &self.kind {
			Kind::Native(filter) => filter.is_some(),
			Kind::Graph { .. } => true,
			Kind::Registered { id, args, .. } => {
				functions::filter(*id).is_some_and(|f| f.active(style, args))
			},
		}
	}

	/// Measures the output bounds in local coordinates.
	pub(super) fn output(&self, style: &ComputedStyle, viewport: Size, source: Rect) -> Rect {
		match &self.kind {
			Kind::Graph { topology, .. } => topology.graph.output(),
			Kind::Native(Some(gfx::Filter::Blur(sigma))) => source.outset(3.0 * sigma),
			Kind::Native(Some(gfx::Filter::DropShadow { offset, sigma, .. })) => {
				source.union(&source.outset(3.0 * sigma).translate(offset.x, offset.y))
			},
			Kind::Registered { id, args, .. } => functions::filter(*id)
				.and_then(|f| f.reach)
				.map_or(source, |reach| reach(style, args, viewport, source)),
			_ => source,
		}
	}

	/// Whether this filter may produce pixels without any source ink.
	pub(super) const fn has_graph(&self) -> bool {
		matches!(self.kind, Kind::Graph { .. })
	}

	/// Includes the working region of a graph, which can read outside its
	/// output.
	pub(super) fn input_bounds(&self, source: Rect) -> Rect {
		let Kind::Graph { topology, .. } = &self.kind else {
			return source;
		};
		let region = topology.graph.region();
		if source.is_empty() {
			region
		} else if region.is_empty() {
			source
		} else {
			source.union(&region)
		}
	}

	/// Appends the effect in the scene's coordinate space.
	#[expect(clippy::too_many_arguments, reason = "effect, source and recording coordinates")]
	pub(super) fn emit(
		&self,
		scratch: &Scratch,
		e: &mut Emitter<'_>,
		node: NodeId,
		size: Size,
		bounds: Rect,
		map: Affine2,
		frame: Frame,
		out: &mut Vec<gfx::Filter>,
	) {
		match &self.kind {
			Kind::Native(Some(filter)) => {
				let scale = map.matrix2.determinant().abs().sqrt();
				out.push(emit::scale_filter(filter, scale, |offset| map.transform_vector2(offset)));
			},
			Kind::Native(None) => {},
			Kind::Graph { topology, images } => {
				let current = e.doc.node(node).style.computed.color(Property::Color);
				if topology.sources.is_empty() {
					let mut bound = topology.bound.borrow_mut();
					let filter = if let Some((at, color, filter)) = &*bound
						&& *at == map
						&& *color == current
					{
						filter.clone()
					} else {
						let filter = topology.graph.bind(map, current, |_, _, _| {
							unreachable!("an image-free graph needs no images")
						});
						*bound = Some((map, current, filter.clone()));
						filter
					};
					out.push(filter);
				} else {
					let images = images
						.as_ref()
						.expect("frame-local filter images are bound");
					out.push(topology.graph.bind(map, current, |&index, view, rect| {
						let Some(data) = &images[index] else {
							return gfx::FilterOp::Copy { input: gfx::FilterInput::Transparent };
						};
						emit::filter_image(rect, |scene, translation| match data {
							FilterImage::Content(content) => {
								let to_world = frame.world * map;
								let image_frame = Frame {
									world:   to_world * Affine2::from_translation(rect.origin()),
									visible: Some(rect.transform(&to_world)),
								};
								mem::swap(e.scene, scene);
								scratch.replay(
									e,
									*content,
									translation * Affine2::from_translation(view.viewport.origin()),
									image_frame,
								);
								mem::swap(e.scene, scene);
							},
							FilterImage::Image(image) => {
								let size = image.size();
								let fitted = Rect::from_origin_size(Vec2::ZERO, size)
									.transform(&(translation * view.fit(size)));
								image.draw(scene, fitted, view.rendering.sampling());
							},
							FilterImage::Binding(_) => unreachable!("frame images have been resolved"),
						})
					}));
				}
			},
			Kind::Registered { id, property, index, args } => {
				let f = functions::filter(*id).expect("registered filter");
				let style = &*e.doc.node(node).style.computed;
				let mut cx = FilterCx {
					doc: e.doc,
					node,
					style,
					property: *property,
					index: *index,
					size,
					bounds,
					scale: e.scale,
					function: *id,
					scene: e.scene,
					fonts: e.fonts,
					gpu: e.gpu,
					renderer: e.renderer,
					urls: e.urls,
					frame: e.frame,
				};
				(f.to_gfx)(&mut cx, args, out);
			},
		}
	}
}

/// Lowers SVG definitions to graphs and keeps the native CSS shorthand path.
pub(super) fn lower(mut filter: ResolvedFilter<NodeId, UrlImage, Content>) -> Filter {
	if filter.node.is_some() {
		let body = filter.body;
		let sources = mem::take(&mut filter.image_bindings);
		let graph = emit::resolved_graph(filter, |source| match source {
			FilterImage::Binding(index) => index,
			_ => unreachable!("live filter images are deferred"),
		});
		let topology = Rc::new(Topology { graph, body, sources, bound: RefCell::new(None) });
		return Filter { kind: Kind::Graph { topology, images: None } };
	}
	let kind = filter.primitives.into_iter().next().and_then(|primitive| {
		let FilterOperation::Svg(kind) = primitive.operation else {
			return None;
		};
		emit::css_filter(&kind)
	});
	Filter { kind: Kind::Native(kind) }
}
