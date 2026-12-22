//! Alignment of the tracks in the container and final sizing and positioning of
//! the items.

use super::types::GridTrack;
use crate::{
	align::{apply_alignment_fallback, child_first_baseline, compute_alignment_offset},
	geometry::{AbsoluteAxis, InBothAbsAxis, Line, Point, Rect, Size},
	overflow,
	resolve::{MaybeMath, MaybeResolve, ResolveOrZero},
	style::{AlignContent, AlignItems, AvailableSpace, BoxSizing, OverflowAlignment},
	tree::{Layout, LayoutTree, NodeId, SizingMode},
};

/// Aligns the tracks of one axis in the container's content box by
/// `align-content` (rows) or `justify-content` (columns), setting each track's
/// (and gutter's) offset from the container's border box.
pub(super) fn align_tracks(
	grid_container_content_box_size: f32,
	padding: Line<f32>,
	border: Line<f32>,
	tracks: &mut [GridTrack],
	track_alignment_style: AlignContent,
	overflow: OverflowAlignment,
) {
	let used_size: f32 = tracks.iter().map(|track| track.base_size).sum();
	let free_space = grid_container_content_box_size - used_size;
	let origin = padding.start + border.start;

	// Count the number of non-collapsed tracks (not counting gutters)
	let num_tracks = tracks
		.iter()
		.skip(1)
		.step_by(2)
		.filter(|track| !track.is_collapsed)
		.count();

	// Grid layout treats gaps as full tracks rather than applying them at
	// alignment so we simply pass zero here. Grid layout is never reversed.
	let gap = 0.0;
	let layout_is_reversed = false;
	let track_alignment =
		apply_alignment_fallback(free_space, num_tracks, track_alignment_style, overflow);

	// If every track is collapsed then no track receives the alignment offset
	// below, but the grid's lines should still be aligned within the
	// container, so apply the offset to the origin instead.
	let empty_grid_offset = if num_tracks == 0 {
		compute_alignment_offset(
			free_space,
			num_tracks,
			gap,
			track_alignment,
			layout_is_reversed,
			true,
		)
	} else {
		0.0
	};

	// Compute offsets
	let mut total_offset = origin + empty_grid_offset;
	let mut seen_non_collapsed_track = false;
	for (i, track) in tracks.iter_mut().enumerate() {
		// Odd tracks are gutters (but slices are zero-indexed, so odd tracks have
		// even indices)
		let is_gutter = i % 2 == 0;
		let is_non_collapsed_track = !is_gutter && !track.is_collapsed;

		// Alignment offsets should be applied only to non-collapsed tracks.
		let is_first = is_non_collapsed_track && !seen_non_collapsed_track;

		let offset = if is_non_collapsed_track {
			compute_alignment_offset(
				free_space,
				num_tracks,
				gap,
				track_alignment,
				layout_is_reversed,
				is_first,
			)
		} else {
			0.0
		};

		track.offset = total_offset + offset;
		total_offset = total_offset + offset + track.base_size;
		if is_non_collapsed_track {
			seen_non_collapsed_track = true;
		}
	}
}

/// What positioning an item reports back to the container.
pub(super) struct PositionedItem {
	/// The scrollable overflow it adds to the container's, from the container's
	/// padding box.
	pub overflow_contribution: Rect<f32>,
	/// Its y position without relative offset (for the container's baseline).
	pub y_position:            f32,
	/// Its border-box height.
	pub height:                f32,
	/// Its first baseline.
	pub baseline:              Option<f32>,
}

/// Sizes in-flow item `node` in `grid_area` (relative to the container's border
/// box), aligns it there, lays it out and writes its layout.
#[expect(clippy::too_many_lines, reason = "one item's sizing, alignment and layout")]
pub(super) fn align_and_position_item(
	tree: &mut impl LayoutTree,
	node: NodeId,
	grid_area: Rect<f32>,
	container_alignment_styles: InBothAbsAxis<AlignItems>,
	baseline_shim: f32,
	container_border: Rect<f32>,
	container_is_scroll_container: bool,
) -> PositionedItem {
	let grid_area_size =
		Size { width: grid_area.right - grid_area.left, height: grid_area.bottom - grid_area.top };
	// Percentages of the item's styles resolve against its grid area.
	let containing_block_size = grid_area_size;

	let style = tree.flow_style(node);
	let item_overflow = style.overflow;
	let is_replaced = style.is_replaced();
	// Fall back to the container's justify-items/align-items if unset (`None`)
	let justify_self = style
		.justify_self
		.unwrap_or(container_alignment_styles.horizontal);
	let align_self = style
		.align_self
		.unwrap_or(container_alignment_styles.vertical);

	let calc = |c, b| tree.calc(c, b);
	let inset_horizontal = style
		.inset
		.horizontal_components()
		.map(|size| size.resolve_to_option(containing_block_size.width, calc));
	let inset_vertical = style
		.inset
		.vertical_components()
		.map(|size| size.resolve_to_option(containing_block_size.height, calc));
	let padding = style
		.padding
		.map(|p| p.resolve_or_zero(Some(containing_block_size.width), calc));
	let border = style
		.border
		.map(|p| p.resolve_or_zero(Some(containing_block_size.width), calc));
	let padding_border_size = (padding + border).sum_axes();

	let box_sizing_adjustment = if style.box_sizing == BoxSizing::ContentBox {
		padding_border_size
	} else {
		Size::ZERO
	};

	let size_style = style.size;
	let inherent_size = size_style
		.maybe_resolve(containing_block_size.map(Some), calc)
		.maybe_add(box_sizing_adjustment);
	let min_size = style
		.min_size
		.maybe_resolve(containing_block_size.map(Some), calc)
		.maybe_add(box_sizing_adjustment)
		.or(padding_border_size.map(Some))
		.maybe_max(padding_border_size);
	let max_size = style
		.max_size
		.maybe_resolve(containing_block_size.map(Some), calc)
		.maybe_add(box_sizing_adjustment);

	// Resolve `normal` alignment (the default if alignment is set on neither the
	// parent or the node itself): stretch, unless the item has a preferred
	// size in the axis or is replaced (sized as for `start`). See: https://www.w3.org/TR/css-grid-1/#grid-item-sizing
	let alignment_styles = InBothAbsAxis {
		horizontal: match justify_self {
			AlignItems::Normal => {
				if inherent_size.width.is_some() || size_style.width.is_sizing_keyword() || is_replaced
				{
					AlignItems::Start
				} else {
					AlignItems::Stretch
				}
			},
			_ => justify_self,
		},
		vertical:   match align_self {
			AlignItems::Normal => {
				if inherent_size.height.is_some()
					|| size_style.height.is_sizing_keyword()
					|| is_replaced
				{
					AlignItems::Start
				} else {
					AlignItems::Stretch
				}
			},
			_ => align_self,
		},
	};

	// Note: This is not a bug. It is part of the CSS spec that both horizontal
	// and vertical margins resolve against the WIDTH of the grid area.
	let margin = style
		.margin
		.map(|margin| margin.resolve_to_option(containing_block_size.width, calc));

	let grid_area_minus_item_margins_size = Size {
		width:  grid_area_size
			.width
			.maybe_sub(margin.left)
			.maybe_sub(margin.right)
			.max(0.0),
		height: (grid_area_size
			.height
			.maybe_sub(margin.top)
			.maybe_sub(margin.bottom)
			- baseline_shim)
			.max(0.0),
	};

	// A `min-content`/`max-content` size is resolved by measuring the item under
	// that constraint
	let keyword_width = if inherent_size.width.is_none() {
		size_style.width.sizing_keyword()
	} else {
		None
	};
	let keyword_height = if inherent_size.height.is_none() {
		size_style.height.sizing_keyword()
	} else {
		None
	};

	// If both axes need to be measured then resolve them with a single measure
	// call
	let keyword_measured_size: Size<Option<f32>> = match (keyword_width, keyword_height) {
		(Some(available_width), Some(available_height)) => tree
			.measure_child_size_both(
				node,
				Size::NONE,
				containing_block_size.map(Some),
				Size { width: available_width, height: available_height },
				SizingMode::InherentSize,
				Line::FALSE,
			)
			.map(Some),
		_ => Size::NONE,
	};

	let width = if let Some(width) = inherent_size.width {
		Some(width)
	} else if let Some(available_width) = keyword_width {
		Some(keyword_measured_size.width.unwrap_or_else(|| {
			tree.measure_child_size(
				node,
				Size::NONE,
				containing_block_size.map(Some),
				Size {
					width:  available_width,
					height: AvailableSpace::Definite(grid_area_minus_item_margins_size.height),
				},
				SizingMode::InherentSize,
				AbsoluteAxis::Horizontal,
				Line::FALSE,
			)
		}))
	} else if margin.left.is_some()
		&& margin.right.is_some()
		&& alignment_styles.horizontal == AlignItems::Stretch
	{
		// Stretch: the alignment is `stretch` and neither margin is `auto`
		Some(grid_area_minus_item_margins_size.width)
	} else {
		None
	};

	let height = if let Some(height) = inherent_size.height {
		Some(height)
	} else if let Some(available_height) = keyword_height {
		Some(keyword_measured_size.height.unwrap_or_else(|| {
			tree.measure_child_size(
				node,
				Size { width, height: None },
				containing_block_size.map(Some),
				Size {
					width:  width.map_or(
						AvailableSpace::Definite(grid_area_minus_item_margins_size.width),
						AvailableSpace::Definite,
					),
					height: available_height,
				},
				SizingMode::InherentSize,
				AbsoluteAxis::Vertical,
				Line::FALSE,
			)
		}))
	} else if margin.top.is_some()
		&& margin.bottom.is_some()
		&& alignment_styles.vertical == AlignItems::Stretch
	{
		// Stretch: the alignment is `stretch` and neither margin is `auto`
		Some(grid_area_minus_item_margins_size.height)
	} else {
		None
	};

	// Clamp size by min and max width/height
	let size = Size { width, height }.maybe_clamp(min_size, max_size);

	// Layout node
	let layout_output = tree.perform_child_layout(
		node,
		size,
		containing_block_size.map(Some),
		grid_area_minus_item_margins_size.map(AvailableSpace::Definite),
		SizingMode::InherentSize,
		Line::FALSE,
	);

	// Resolve final size
	let Size { width, height } = size
		.unwrap_or(layout_output.size)
		.maybe_clamp(min_size, max_size);

	let (x, x_margin) = align_item_within_area(
		Line { start: grid_area.left, end: grid_area.right },
		alignment_styles.horizontal,
		width,
		margin.horizontal_components(),
		0.0,
	);
	let (y_without_relative_offset, y_margin) = align_item_within_area(
		Line { start: grid_area.top, end: grid_area.bottom },
		alignment_styles.vertical,
		height,
		margin.vertical_components(),
		baseline_shim,
	);
	// A relative offset moves the item, but does not affect the container's
	// baseline (which is computed from the returned y position, without the
	// offset)
	let x = x + relative_offset(inset_horizontal);
	let y = y_without_relative_offset + relative_offset(inset_vertical);

	let resolved_margin = Rect {
		left:   x_margin.start,
		right:  x_margin.end,
		top:    y_margin.start,
		bottom: y_margin.end,
	};

	tree.set_layout(node, &Layout {
		location: Point { x, y },
		size: Size { width, height },
		scrollable_overflow: layout_output.scrollable_overflow,
		border,
		padding,
		margin: resolved_margin,
	});

	// Contributions to the container's scrollable overflow rect are measured
	// from the container's padding-box origin, matching the scrollable
	// overflow region.
	let overflow_contribution = overflow::contribution(
		Point { x: x - container_border.left, y: y - container_border.top },
		Size { width, height },
		layout_output.scrollable_overflow,
		item_overflow,
		container_is_scroll_container,
	);

	PositionedItem {
		overflow_contribution,
		y_position: y_without_relative_offset,
		height,
		baseline: child_first_baseline(layout_output.baselines.first, height, item_overflow.y),
	}
}

/// The position of an item of `resolved_size` aligned by `alignment_style` (not
/// `normal`) in `grid_area` along one axis, and its margins, `auto` ones
/// sharing the free space.
fn align_item_within_area(
	grid_area: Line<f32>,
	alignment_style: AlignItems,
	resolved_size: f32,
	margin: Line<Option<f32>>,
	baseline_shim: f32,
) -> (f32, Line<f32>) {
	// Calculate grid area dimension in the axis
	let non_auto_margin =
		Line { start: margin.start.unwrap_or(0.0) + baseline_shim, end: margin.end.unwrap_or(0.0) };
	let grid_area_size = f32::max(grid_area.end - grid_area.start, 0.0);
	let free_space = f32::max(grid_area_size - resolved_size - non_auto_margin.sum(), 0.0);

	// Expand auto margins to fill available space
	let auto_margin_count = u8::from(margin.start.is_none()) + u8::from(margin.end.is_none());
	let auto_margin_size = if auto_margin_count > 0 {
		free_space / f32::from(auto_margin_count)
	} else {
		0.0
	};
	let resolved_margin = Line {
		start: margin.start.unwrap_or(auto_margin_size) + baseline_shim,
		end:   margin.end.unwrap_or(auto_margin_size),
	};

	// Compute offset in the axis
	let alignment_based_offset = match alignment_style {
		// Baseline alignment positions as `start` (the baseline shim, a margin,
		// does the rest)
		AlignItems::Start | AlignItems::FlexStart | AlignItems::Baseline | AlignItems::Stretch => {
			resolved_margin.start
		},
		AlignItems::End | AlignItems::FlexEnd => grid_area_size - resolved_size - resolved_margin.end,
		AlignItems::Center => {
			(grid_area_size - resolved_size + resolved_margin.start - resolved_margin.end) / 2.0
		},
		AlignItems::Normal => unreachable!("`normal` resolves before alignment"),
	};

	(grid_area.start + alignment_based_offset, resolved_margin)
}

/// The relative offset an in-flow item's insets give it along one axis: the
/// start inset, else the negated end inset.
fn relative_offset(inset: Line<Option<f32>>) -> f32 {
	inset
		.start
		.or_else(|| inset.end.map(|pos| -pos))
		.unwrap_or(0.0)
}
