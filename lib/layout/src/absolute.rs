//! Absolutely positioned boxes
//! (<https://www.w3.org/TR/css-position-3/#abspos-layout>).
//!
//! Every box is the containing block of its absolutely positioned children
//! (the host lays out the others after the flow), so a container's
//! algorithm ends its full layout by placing them with [`layout`], from the
//! static positions it found for them.

use crate::{
	geometry::{AbsoluteAxis, Line, Point, Rect, Size},
	overflow,
	resolve::{MaybeMath, MaybeResolve, ResolveOrZero},
	style::{AlignItems, AvailableSpace, BoxSizing, Dimension, Overflow},
	tree::{Bfc, Layout, LayoutInput, LayoutTree, NodeId, RequestedAxis, RunMode, SizingMode},
};

/// The edge of its static-position area a box's margin box aligns to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaticEdge {
	/// The left or top edge.
	Start,
	/// Centered.
	Center,
	/// The right or bottom edge.
	End,
}

/// A box's static position in one axis: the area its margin box would
/// align in had it been in flow, and how (flex and grid containers align
/// it; block layout gives a point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticPosition {
	/// The alignment area, relative to the container's border box.
	pub area: Line<f32>,
	/// The edge the margin box aligns to.
	pub edge: StaticEdge,
}

impl StaticPosition {
	/// A degenerate area at `anchor`.
	pub(crate) const fn at(anchor: f32, edge: StaticEdge) -> Self {
		Self { area: Line { start: anchor, end: anchor }, edge }
	}

	/// `area` aligned by self-alignment `alignment` (`auto` already resolved
	/// to the container's `*-items`): `center` centers, `end`/`flex-end` end,
	/// the rest start.
	pub(crate) const fn aligned(alignment: AlignItems, area: Line<f32>) -> Self {
		let edge = match alignment {
			AlignItems::Center => StaticEdge::Center,
			AlignItems::End | AlignItems::FlexEnd => StaticEdge::End,
			_ => StaticEdge::Start,
		};
		Self { area, edge }
	}
}

/// The area a box's insets resolve against, relative to its container's
/// border box: the container's padding box, or a grid item's grid area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
	/// Its size.
	pub size:   Size<f32>,
	/// Its origin.
	pub offset: Point<f32>,
}

/// An absolutely positioned child to place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
	/// The child.
	pub node:            NodeId,
	/// Where it would sit in flow.
	pub static_position: Point<StaticPosition>,
	/// The area its insets resolve against.
	pub area:            Area,
	/// The origin of the container's own positioning area (its padding
	/// box), which the child's scrollable overflow is measured from:
	/// `area.offset` unless a grid area replaces that area.
	pub origin:          Point<f32>,
}

/// Sizes and places `container`'s absolutely positioned children, writing
/// their layouts, and unions the scrollable overflow they add into the
/// container's `scrollable_overflow`. Without candidates it stays as it is:
/// a negative extent (from negative padding) is not grown to the origin.
pub fn layout(
	tree: &mut impl LayoutTree,
	container: NodeId,
	candidates: &[Candidate],
	scrollable_overflow: &mut Rect<f32>,
) {
	if candidates.is_empty() {
		return;
	}
	let mut absolute_overflow_rect = Rect::ZERO;

	let container_overflow = tree.flow_style(container).overflow;
	let is_scroll_container =
		container_overflow.x.is_scroll_container() || container_overflow.y.is_scroll_container();

	for candidate in candidates {
		let (layout, child_overflow) =
			place(tree, candidate.node, candidate.static_position, candidate.area, container_overflow);
		// Overflow is measured from the scroll origin.
		let relative_location = Point {
			x: layout.location.x - candidate.origin.x,
			y: layout.location.y - candidate.origin.y,
		};
		absolute_overflow_rect = absolute_overflow_rect.union(overflow::contribution(
			relative_location,
			layout.size,
			layout.scrollable_overflow,
			child_overflow,
			is_scroll_container,
		));
	}
	*scrollable_overflow = scrollable_overflow.union(absolute_overflow_rect);
}

/// Lays out an absolutely positioned root against the initial containing
/// block of `icb` (the viewport), its static position at the origin, and
/// writes its layout.
pub fn root(tree: &mut impl LayoutTree, node: NodeId, icb: Size<f32>) {
	// The static position of the root places its margin box at the origin
	// of the initial containing block, which is not a scroll container.
	let origin = StaticPosition::at(0.0, StaticEdge::Start);
	let static_position = Point { x: origin, y: origin };
	place(tree, node, static_position, Area { size: icb, offset: Point::ZERO }, Point {
		x: Overflow::Visible,
		y: Overflow::Visible,
	});
}

/// Positions `size` in `container` aligned to `edge`.
fn align_in_line(container: Line<f32>, size: f32, edge: StaticEdge) -> f32 {
	match edge {
		StaticEdge::Start => container.start,
		StaticEdge::End => container.end - size,
		StaticEdge::Center => (container.start + container.end - size) / 2.0,
	}
}

/// The self-alignment of an absolutely positioned box in one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alignment {
	/// `normal` (or `auto`): stretch-fit sizing for non-replaced, non-table
	/// boxes; start alignment.
	Normal,
	/// `stretch`: stretch-fit sizing; start alignment.
	Stretch,
	/// Aligned to the start edge (`baseline` falls back to it).
	Start,
	/// Centered.
	Center,
	/// Aligned to the end edge.
	End,
}

impl Alignment {
	/// The alignment of `align-self`/`justify-self` value `alignment`.
	const fn new(alignment: AlignItems) -> Self {
		match alignment {
			AlignItems::Normal => Self::Normal,
			AlignItems::Stretch => Self::Stretch,
			AlignItems::Center => Self::Center,
			AlignItems::End | AlignItems::FlexEnd => Self::End,
			AlignItems::Start | AlignItems::FlexStart | AlignItems::Baseline => Self::Start,
		}
	}

	/// The edge of the containing block the margin box aligns to once its
	/// size is known: `normal` and `stretch` start.
	const fn edge(self) -> StaticEdge {
		match self {
			Self::Center => StaticEdge::Center,
			Self::End => StaticEdge::End,
			Self::Normal | Self::Stretch | Self::Start => StaticEdge::Start,
		}
	}
}

/// The inputs of the absolute positioning model in one axis, relative to
/// the start of the inset-resolution area.
#[derive(Clone, Copy, Debug)]
struct Axis {
	/// The containing block's size in this axis.
	cb_size:         f32,
	/// Resolved insets (`None`: `auto`).
	inset:           Line<Option<f32>>,
	/// Resolved margins (`None`: `auto`).
	margin:          Line<Option<f32>>,
	/// The static position, relative to the inset-resolution area.
	static_position: StaticPosition,
	/// Self-alignment in this axis.
	alignment:       Alignment,
	/// Whether this is the inline (horizontal) axis.
	is_inline:       bool,
	/// Whether the containing block scrolls in this axis.
	scrolls:         bool,
}

impl Axis {
	/// The inset-modified containing block (IMCB)
	/// <https://www.w3.org/TR/css-position-3/#resolving-insets>.
	fn inset_modified_containing_block(&self) -> Line<f32> {
		let (mut imcb, weaker_edge) = match (self.inset.start, self.inset.end) {
			(Some(start), Some(end)) => (Line { start, end: self.cb_size - end }, StaticEdge::End),
			// A lone auto inset resolves to zero, and is the weaker inset
			(Some(start), None) => (Line { start, end: self.cb_size }, StaticEdge::End),
			(None, Some(end)) => (Line { start: 0.0, end: self.cb_size - end }, StaticEdge::Start),
			// Both insets are auto: resolve them from the static position
			// rectangle and the alignment within it
			(None, None) => {
				let sp = self.static_position;
				let imcb = match sp.edge {
					StaticEdge::Start => Line { start: sp.area.start, end: self.cb_size },
					StaticEdge::End => Line { start: 0.0, end: sp.area.end },
					StaticEdge::Center => {
						// Center the IMCB on the static position rectangle's center,
						// bounded by the nearer edge of the
						// containing block
						let center = f32::midpoint(sp.area.start, sp.area.end);
						let start_distance = center;
						let end_distance = self.cb_size - center;
						if start_distance.abs() <= end_distance.abs() {
							Line { start: 0.0, end: 2.0 * start_distance }
						} else {
							Line { start: self.cb_size - 2.0 * end_distance, end: self.cb_size }
						}
					},
				};
				(imcb, StaticEdge::End)
			},
		};

		// Overconstrained insets: the weaker inset is reduced to bring the IMCB
		// size up to zero <https://www.w3.org/TR/css-position-3/#resolving-insets>
		if imcb.end < imcb.start {
			match weaker_edge {
				StaticEdge::Start => imcb.start = imcb.end,
				_ => imcb.end = imcb.start,
			}
		}
		imcb
	}

	/// The IMCB's size: the space available to the margin box.
	fn inset_modified_containing_block_size(&self) -> f32 {
		let imcb = self.inset_modified_containing_block();
		imcb.end - imcb.start
	}

	/// The stretch-fit border-box size: the IMCB minus the non-auto margins
	/// <https://www.w3.org/TR/css-position-3/#abspos-auto-size>.
	fn stretch_fit_size(&self) -> f32 {
		let non_auto_margin_sum = self.margin.start.unwrap_or(0.0) + self.margin.end.unwrap_or(0.0);
		(self.inset_modified_containing_block_size() - non_auto_margin_sum).max(0.0)
	}

	/// Whether an `auto` size is the stretch-fit size rather than
	/// fit-content <https://www.w3.org/TR/css-position-3/#abspos-auto-size>.
	const fn is_stretch_sized(&self, is_replaced: bool, is_table: bool) -> bool {
		let no_auto_inset = self.inset.start.is_some() && self.inset.end.is_some();
		no_auto_inset
			&& match self.alignment {
				Alignment::Stretch => true,
				Alignment::Normal => !is_replaced && !is_table,
				_ => false,
			}
	}

	/// The margins, `auto` ones resolved for border-box size `size`
	/// <https://www.w3.org/TR/css-position-3/#abspos-margins>.
	fn resolve_margins(&self, size: f32) -> Line<f32> {
		let both_insets = self.inset.start.is_some() && self.inset.end.is_some();
		let imcb = self.inset_modified_containing_block();
		let free_space = imcb.end - imcb.start - size;
		match (self.margin.start, self.margin.end) {
			(Some(start), Some(end)) => Line { start, end },
			// If either inset is auto then auto margins resolve to zero
			_ if !both_insets => {
				Line { start: self.margin.start.unwrap_or(0.0), end: self.margin.end.unwrap_or(0.0) }
			},
			(Some(start), None) => Line { start, end: free_space - start },
			(None, Some(end)) => Line { start: free_space - end, end },
			(None, None) => {
				// In the inline axis, negative free space is absorbed entirely by
				// the end margin
				if free_space < 0.0 && self.is_inline {
					Line { start: 0.0, end: free_space }
				} else {
					Line { start: free_space / 2.0, end: free_space / 2.0 }
				}
			},
		}
	}

	/// The start of the border box for border-box size `size` and margins
	/// `margin` <https://www.w3.org/TR/css-position-3/#abspos-alignment>.
	fn position(&self, size: f32, margin: Line<f32>) -> f32 {
		let imcb = self.inset_modified_containing_block();
		match (self.inset.start, self.inset.end) {
			// Both insets are auto: static alignment
			(None, None) => {
				let sp = self.static_position;
				let margin_box_size = size + margin.start + margin.end;
				align_in_line(sp.area, margin_box_size, sp.edge) + margin.start
			},
			// One auto inset: the margin box is aligned to the edge of the
			// stronger inset
			(Some(_), None) => imcb.start + margin.start,
			(None, Some(_)) => imcb.end - size - margin.end,
			(Some(_), Some(_)) => {
				// Auto margins have already absorbed all of the free space
				if self.margin.start.is_none() || self.margin.end.is_none() {
					return imcb.start + margin.start;
				}

				let margin_box_size = size + margin.start + margin.end;
				let imcb_size = imcb.end - imcb.start;
				let edge = self.alignment.edge();
				// Default overflow alignment for absolutely positioned boxes:
				// <https://www.w3.org/TR/css-align-3/#auto-safety-position>
				let margin_box_start =
					if margin_box_size <= imcb_size || self.alignment == Alignment::Normal {
						// 1. Fits within the IMCB: align as specified
						align_in_line(imcb, margin_box_size, edge)
					} else {
						// The overflow limit rect is the bounding rect of the IMCB
						// and the containing block, extended to infinity in
						// the scrollable direction of a scroll container
						let mut limit =
							Line { start: imcb.start.min(0.0), end: imcb.end.max(self.cb_size) };
						if self.scrolls {
							limit.end = f32::INFINITY;
						}
						if margin_box_size <= limit.end - limit.start {
							// 2. Fits within the overflow limit rect: cover the IMCB
							//    and align as specified as far as possible without
							//    overflowing the limit
							let start = align_in_line(imcb, margin_box_size, edge);
							start.min(limit.end - margin_box_size).max(limit.start)
						} else {
							// 3. Start-align within the overflow limit rect
							align_in_line(limit, margin_box_size, StaticEdge::Start)
						}
					};
				margin_box_start + margin.start
			},
		}
	}
}

/// Sizes, lays out and positions absolutely positioned `node` against
/// `area` of a container whose `overflow` is `container_overflow`, and
/// writes its layout; returns that layout and the box's `overflow`.
#[expect(clippy::too_many_lines, reason = "one pass of the absolute positioning model")]
fn place(
	tree: &mut impl LayoutTree,
	node: NodeId,
	static_position: Point<StaticPosition>,
	area: Area,
	container_overflow: Point<Overflow>,
) -> (Layout, Point<Overflow>) {
	let Area { size: area_size, offset: area_offset } = area;
	let area_width = area_size.width;
	let area_height = area_size.height;

	let style = tree.flow_style(node);
	let calc = |c, basis| tree.calc(c, basis);
	let margin = style
		.margin
		.map(|margin| margin.resolve_to_option(area_width, calc));
	let padding = style.padding.resolve_or_zero(Some(area_width), calc);
	let border = style.border.resolve_or_zero(Some(area_width), calc);
	let padding_border_sum = (padding + border).sum_axes();
	let box_sizing_adjustment = if style.box_sizing == BoxSizing::ContentBox {
		padding_border_sum
	} else {
		Size::ZERO
	};

	// Resolve inset
	let left = style.inset.left.maybe_resolve(area_width, calc);
	let right = style.inset.right.maybe_resolve(area_width, calc);
	let top = style.inset.top.maybe_resolve(area_height, calc);
	let bottom = style.inset.bottom.maybe_resolve(area_height, calc);

	// Compute known dimensions from min/max/inherent size styles
	let size_style = style.size;
	let style_size = size_style
		.maybe_resolve(area_size, calc)
		.maybe_add(box_sizing_adjustment);
	let mut min_size = style
		.min_size
		.maybe_resolve(area_size, calc)
		.maybe_add(box_sizing_adjustment)
		.or(padding_border_sum.map(Some))
		.maybe_max(padding_border_sum);
	let max_size = style
		.max_size
		.maybe_resolve(area_size, calc)
		.maybe_add(box_sizing_adjustment);
	let mut known_dimensions = style_size.maybe_clamp(min_size, max_size);

	let is_replaced = style.is_replaced();
	let is_table = style.is_table();
	// `auto` behaves as `normal` for absolutely positioned boxes: it does not
	// defer to the `*-items` properties of the containing block.
	let justify_self = style.justify_self.unwrap_or(AlignItems::Normal);
	let align_self = style.align_self.unwrap_or(AlignItems::Normal);
	let overflow = style.overflow;

	// Static positions are relative to the containing block's border box: make
	// them relative to the inset-resolution area
	let static_position = Point {
		x: StaticPosition {
			area: static_position.x.area.map(|v| v - area_offset.x),
			edge: static_position.x.edge,
		},
		y: StaticPosition {
			area: static_position.y.area.map(|v| v - area_offset.y),
			edge: static_position.y.edge,
		},
	};

	let horizontal = Axis {
		cb_size:         area_width,
		inset:           Line { start: left, end: right },
		margin:          Line { start: margin.left, end: margin.right },
		static_position: static_position.x,
		alignment:       Alignment::new(justify_self),
		is_inline:       true,
		scrolls:         container_overflow.x.is_scroll_container(),
	};
	let vertical = Axis {
		cb_size:         area_height,
		inset:           Line { start: top, end: bottom },
		margin:          Line { start: margin.top, end: margin.bottom },
		static_position: static_position.y,
		alignment:       Alignment::new(align_self),
		is_inline:       false,
		scrolls:         container_overflow.y.is_scroll_container(),
	};
	let stretch_fit_size =
		Size { width: horizontal.stretch_fit_size(), height: vertical.stretch_fit_size() };
	// The space available to the box's border box is its stretch-fit size (the
	// IMCB minus its non-auto margins). The available space for a table never
	// exceeds that of the containing block (minus the margins) <https://www.w3.org/TR/css-tables-3/#abspos>
	let mut available_space = stretch_fit_size;
	if is_table {
		let non_auto_margin = margin.map(|m| m.unwrap_or(0.0));
		available_space = available_space.f32_min(Size {
			width:  (area_width - non_auto_margin.horizontal_axis_sum()).max(0.0),
			height: (area_height - non_auto_margin.vertical_axis_sum()).max(0.0),
		});
	}
	let available_space = available_space
		.maybe_clamp(min_size, max_size)
		.map(AvailableSpace::Definite);

	// Resolve `min-content`/`max-content` sizes. An explicitly sized axis takes
	// precedence over the automatic size below.
	if size_style.width.is_sizing_keyword() || size_style.height.is_sizing_keyword() {
		resolve_sizing_keywords(
			tree,
			node,
			&mut known_dimensions,
			size_style,
			area_size,
			Rect { left, right, top, bottom },
			margin,
		);
		known_dimensions = known_dimensions.maybe_clamp(min_size, max_size);
	}

	// Resolve automatic sizes <https://www.w3.org/TR/css-position-3/#abspos-auto-size>
	//
	// An auto size is the stretch-fit size (the IMCB minus margins) if the
	// self-alignment in that axis is `stretch` (or `normal` for a
	// non-replaced, non-table box) and neither inset is auto. Otherwise it is
	// the fit-content size, which is measured below.
	let stretch_width =
		known_dimensions.width.is_none() && horizontal.is_stretch_sized(is_replaced, is_table);
	let stretch_height =
		known_dimensions.height.is_none() && vertical.is_stretch_sized(is_replaced, is_table);
	if stretch_width {
		if is_table {
			// A table cannot be stretched smaller than its content: stretch-fit is
			// a minimum
			min_size.width = Some(min_size.width.unwrap_or(0.0).max(stretch_fit_size.width));
		} else {
			known_dimensions.width = Some(stretch_fit_size.width);
			known_dimensions = known_dimensions.maybe_clamp(min_size, max_size);
		}
	}
	if known_dimensions.height.is_none() && stretch_height {
		if is_table {
			min_size.height = Some(min_size.height.unwrap_or(0.0).max(stretch_fit_size.height));
		} else {
			known_dimensions.height = Some(stretch_fit_size.height);
			known_dimensions = known_dimensions.maybe_clamp(min_size, max_size);
		}
	}

	// The fit-content width first, then the height of the box laid out at that
	// width (CSS 2 §10.3.7, then §10.6.4). Measured together, a column flex
	// container reports its items' heights at the available width while its
	// width comes out wider (an item's min-content exceeds it), so a box
	// centered by `translate(-50%, -50%)` sat off center.
	let final_size =
		if let (Some(width), Some(height)) = (known_dimensions.width, known_dimensions.height) {
			Size { width, height }
		} else {
			let width = known_dimensions.width.unwrap_or_else(|| {
				tree.measure_child_size(
					node,
					known_dimensions,
					area_size.map(Some),
					available_space,
					SizingMode::ContentSize,
					AbsoluteAxis::Horizontal,
					Line::FALSE,
				)
			});
			let known_dimensions = Size { width: Some(width), height: known_dimensions.height }
				.maybe_clamp(min_size, max_size);
			let height = known_dimensions.height.unwrap_or_else(|| {
				tree.measure_child_size(
					node,
					known_dimensions,
					area_size.map(Some),
					available_space,
					SizingMode::ContentSize,
					AbsoluteAxis::Vertical,
					Line::FALSE,
				)
			});
			Size { width: known_dimensions.width.unwrap_or(width), height }
		}
		.maybe_clamp(min_size, max_size);

	let layout_input = LayoutInput {
		run_mode: RunMode::PerformLayout,
		sizing_mode: SizingMode::ContentSize,
		axis: RequestedAxis::Both,
		known_dimensions: final_size.map(Some),
		known_dimensions_are_definite: Size { width: true, height: true },
		parent_size: area_size.map(Some),
		available_space,
		percentage_axis: AbsoluteAxis::Horizontal,
		vertical_margins_are_collapsible: Line::FALSE,
	};
	let output = tree.layout_child(node, layout_input, Bfc::Own);

	// Resolve auto margins <https://www.w3.org/TR/css-position-3/#abspos-margins>
	let horizontal_margin = horizontal.resolve_margins(final_size.width);
	let vertical_margin = vertical.resolve_margins(final_size.height);
	let resolved_margin = Rect {
		left:   horizontal_margin.start,
		right:  horizontal_margin.end,
		top:    vertical_margin.start,
		bottom: vertical_margin.end,
	};

	// Align the margin box within the IMCB <https://www.w3.org/TR/css-position-3/#abspos-alignment>
	let location = Point {
		x: horizontal.position(final_size.width, horizontal_margin) + area_offset.x,
		y: vertical.position(final_size.height, vertical_margin) + area_offset.y,
	};

	let layout = Layout {
		location,
		size: final_size,
		scrollable_overflow: output.scrollable_overflow,
		border,
		padding,
		margin: resolved_margin,
	};
	tree.set_layout(node, &layout);
	(layout, overflow)
}

/// Fills the `known_dimensions` axes whose size style is `min-content` or
/// `max-content` by measuring the box under that constraint, against
/// containing block `area_size`; the other axis' available space is the
/// stretch size (the area minus the insets and margins).
fn resolve_sizing_keywords(
	tree: &mut impl LayoutTree,
	node: NodeId,
	known_dimensions: &mut Size<Option<f32>>,
	size_style: Size<Dimension>,
	area_size: Size<f32>,
	inset: Rect<Option<f32>>,
	margin: Rect<Option<f32>>,
) {
	let stretch_size = Size {
		width:  (area_size.width
			- inset.left.unwrap_or(0.0)
			- inset.right.unwrap_or(0.0)
			- margin.left.unwrap_or(0.0)
			- margin.right.unwrap_or(0.0))
		.max(0.0),
		height: (area_size.height
			- inset.top.unwrap_or(0.0)
			- inset.bottom.unwrap_or(0.0)
			- margin.top.unwrap_or(0.0)
			- margin.bottom.unwrap_or(0.0))
		.max(0.0),
	};

	let keyword_width = if known_dimensions.width.is_none() {
		size_style.width.sizing_keyword()
	} else {
		None
	};
	let keyword_height = if known_dimensions.height.is_none() {
		size_style.height.sizing_keyword()
	} else {
		None
	};

	match (keyword_width, keyword_height) {
		// If both axes need to be measured then resolve them with a single
		// measure call
		(Some(available_width), Some(available_height)) => {
			let measured_size = tree.measure_child_size_both(
				node,
				Size::NONE,
				area_size.map(Some),
				Size { width: available_width, height: available_height },
				SizingMode::ContentSize,
				Line::FALSE,
			);
			*known_dimensions = measured_size.map(Some);
		},
		(keyword_width, keyword_height) => {
			if let Some(available_width) = keyword_width {
				known_dimensions.width = Some(tree.measure_child_size(
					node,
					*known_dimensions,
					area_size.map(Some),
					Size {
						width:  available_width,
						height: AvailableSpace::Definite(stretch_size.height),
					},
					SizingMode::ContentSize,
					AbsoluteAxis::Horizontal,
					Line::FALSE,
				));
			}
			if let Some(available_height) = keyword_height {
				known_dimensions.height = Some(tree.measure_child_size(
					node,
					*known_dimensions,
					area_size.map(Some),
					Size {
						width:  AvailableSpace::Definite(
							known_dimensions.width.unwrap_or(stretch_size.width),
						),
						height: available_height,
					},
					SizingMode::ContentSize,
					AbsoluteAxis::Vertical,
					Line::FALSE,
				));
			}
		},
	}
}
