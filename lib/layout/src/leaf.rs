//! Leaf layout: a box without children in the layout, sized by its style
//! and its content's measured size.

use crate::{
	geometry::{Rect, Size},
	resolve::{MaybeMath, MaybeResolve, ResolveOrZero},
	style::{AvailableSpace, BoxKind, BoxSizing, Calc, Position, Style},
	tree::{Baselines, CollapsibleMarginSet, LayoutInput, LayoutOutput, RunMode, SizingMode},
};

/// Lays out a leaf box with `style` for `input`.
///
/// `measure` returns the content-box size of its content given the known
/// border-box dimensions (none in a full layout) and the space available to
/// its content box. A definite `input.available_space` is the border box's,
/// margins already taken off by the caller.
///
/// # Panics
///
/// On a [`RunMode::PerformHiddenLayout`] request.
pub fn layout(
	input: LayoutInput,
	style: &Style,
	calc: impl Fn(Calc, f32) -> f32,
	measure: impl FnOnce(Size<Option<f32>>, Size<AvailableSpace>) -> Size<f32>,
) -> LayoutOutput {
	let LayoutInput {
		known_dimensions, parent_size, available_space, sizing_mode, run_mode, ..
	} = input;

	let padding = style
		.padding
		.resolve_or_zero(input.percentage_basis(), &calc);
	let border = style
		.border
		.resolve_or_zero(input.percentage_basis(), &calc);
	let padding_border = padding + border;
	let box_sizing_adjustment = if style.box_sizing == BoxSizing::ContentBox {
		padding_border.sum_axes()
	} else {
		Size::ZERO
	};

	// A content-size request ignores the box's size properties.
	let (node_size, node_min_size, node_max_size) = match sizing_mode {
		SizingMode::ContentSize => (known_dimensions, Size::NONE, Size::NONE),
		SizingMode::InherentSize => {
			let style_size = style
				.size
				.maybe_resolve(parent_size, &calc)
				.maybe_add(box_sizing_adjustment);
			let style_min_size = style
				.min_size
				.maybe_resolve(parent_size, &calc)
				.maybe_add(box_sizing_adjustment);
			let style_max_size = style
				.max_size
				.maybe_resolve(parent_size, &calc)
				.maybe_add(box_sizing_adjustment);
			(known_dimensions.or(style_size), style_min_size, style_max_size)
		},
	};

	// A replaced box whose width or max-width is a percentage is
	// compressible: its min-content contribution is zero (css-sizing-3
	// §5.2.2), so the table column or shrink-to-fit box holding it may squeeze
	// it, as Chrome does (fixture `table-intrinsic.html`).
	let (node_size, node_min_size, node_max_size) = if sizing_mode == SizingMode::InherentSize
		&& style.kind == BoxKind::Replaced
		&& known_dimensions.width.is_none()
		&& available_space.width == AvailableSpace::MinContent
		&& (style.size.width.uses_percentage() || style.max_size.width.uses_percentage())
	{
		let pb = Some(padding_border.horizontal_axis_sum());
		(
			Size { width: pb, height: node_size.height },
			Size { width: None, height: node_min_size.height },
			Size { width: None, height: node_max_size.height },
		)
	} else {
		(node_size, node_min_size, node_max_size)
	};

	let logical_padding = style.flow.edges(padding);
	let logical_border = style.flow.edges(border);
	let collapse_proof = !style.is_block()
		|| style.is_scroll_container()
		|| style.position == Position::Absolute
		|| logical_padding.top > 0.0
		|| logical_padding.bottom > 0.0
		|| logical_border.top > 0.0
		|| logical_border.bottom > 0.0
		|| matches!(style.flow.size(node_size).height, Some(h) if h > 0.0)
		|| matches!(style.flow.size(node_min_size).height, Some(h) if h > 0.0);

	// Both dimensions known: no need to measure.
	if run_mode == RunMode::ComputeSize
		&& collapse_proof
		&& let Size { width: Some(width), height: Some(height) } = node_size
	{
		let size = Size { width, height }
			.maybe_clamp(node_min_size, node_max_size)
			.maybe_max(padding_border.sum_axes().map(Some));
		return LayoutOutput::from_outer_size(size);
	}

	let content_space = Size {
		width:  known_dimensions
			.width
			.map_or(available_space.width, AvailableSpace::from)
			.maybe_set(node_size.width)
			.map_definite_value(|size| {
				size.maybe_clamp(node_min_size.width, node_max_size.width)
					- padding_border.horizontal_axis_sum()
			}),
		height: known_dimensions
			.height
			.map_or(available_space.height, AvailableSpace::from)
			.maybe_set(node_size.height)
			.map_definite_value(|size| {
				size.maybe_clamp(node_min_size.height, node_max_size.height)
					- padding_border.vertical_axis_sum()
			}),
	};

	let measured = measure(
		match run_mode {
			RunMode::ComputeSize => known_dimensions,
			RunMode::PerformLayout => Size::NONE,
			RunMode::PerformHiddenLayout => unreachable!("hidden boxes are not measured"),
		},
		content_space,
	);
	let clamped = known_dimensions
		.or(node_size)
		.unwrap_or(measured + padding_border.sum_axes())
		.maybe_clamp(node_min_size, node_max_size);
	let size = Size { width: clamped.width, height: clamped.height.max(0.0) }
		.maybe_max(padding_border.sum_axes().map(Some));

	// A scroll container's end padding is part of its scrollable overflow;
	// other boxes' is not.
	let scroll = style.is_scroll_container();
	let scrollable_overflow = Rect {
		left:   0.0,
		right:  padding.left + measured.width + if scroll { padding.right } else { 0.0 },
		top:    0.0,
		bottom: padding.top + measured.height + if scroll { padding.bottom } else { 0.0 },
	};

	LayoutOutput {
		size,
		scrollable_overflow,
		baselines: Baselines::NONE,
		top_margin: CollapsibleMarginSet::ZERO,
		bottom_margin: CollapsibleMarginSet::ZERO,
		margins_can_collapse_through: !collapse_proof
			&& style.flow.size(size).height == 0.0
			&& style.flow.size(measured).height == 0.0,
	}
}
