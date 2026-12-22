//! The grid track sizing algorithm (<https://www.w3.org/TR/css-grid-1/#layout-algorithm>).
//! Gutters size as empty fixed-size tracks.

use super::{
	item::GridItem,
	types::{GridTrack, TrackCounts},
};
use crate::{
	align::child_first_baseline,
	geometry::{AbstractAxis, Line, Size},
	resolve::{MaybeMath, ResolveOrZero},
	style::{AlignContent, AvailableSpace, Calc, MaxTrack, MinTrack},
	tree::{LayoutTree, SizingMode},
};

/// Estimates the size of a track in the other axis than the one being sized,
/// for measuring items: from its max track sizing function on the first column
/// pass, else its base size.
pub(super) type TrackSizeEstimate<T> = fn(&GridTrack, Option<f32>, &T) -> Option<f32>;

/// Iterates batches of items sorted first by whether they cross a flexible
/// track (those that do not first) and then by span: each batch shares a span,
/// except the last, which holds every item crossing a flexible track.
struct ItemBatcher {
	/// The axis being sized.
	axis:            AbstractAxis,
	/// The start of the next batch.
	index_offset:    usize,
	/// The span of the current batch.
	current_span:    u16,
	/// Whether the current batch crosses flexible tracks.
	current_is_flex: bool,
}

impl ItemBatcher {
	/// A batcher over items in `axis`.
	const fn new(axis: AbstractAxis) -> Self {
		Self { index_offset: 0, axis, current_span: 1, current_is_flex: false }
	}

	/// The next batch of `items` and whether it crosses flexible tracks.
	fn next<'items, 'a>(
		&mut self,
		items: &'items mut [&'a mut GridItem],
	) -> Option<(&'items mut [&'a mut GridItem], bool)> {
		if self.current_is_flex || self.index_offset >= items.len() {
			return None;
		}

		let item = &items[self.index_offset];
		self.current_span = item.span(self.axis);
		self.current_is_flex = item.crosses_flexible_track(self.axis);

		let next_index_offset = if self.current_is_flex {
			items.len()
		} else {
			items
				.iter()
				.position(|item| {
					item.crosses_flexible_track(self.axis) || item.span(self.axis) > self.current_span
				})
				.unwrap_or(items.len())
		};

		let batch_range = self.index_offset..next_index_offset;
		self.index_offset = next_index_offset;

		let batch = &mut items[batch_range];
		Some((batch, self.current_is_flex))
	}
}

/// Measures items' intrinsic size contributions in one axis (margins included).
struct IntrinsicSizeMeasurer<'tree, 'oat, T: LayoutTree> {
	/// The tree.
	tree:                    &'tree mut T,
	/// The tracks of the other axis.
	other_axis_tracks:       &'oat [GridTrack],
	/// Estimates other-axis track sizes for the items' grid areas.
	get_track_size_estimate: TrackSizeEstimate<T>,
	/// The axis being sized.
	axis:                    AbstractAxis,
	/// The container's content-box size, where known.
	inner_node_size:         Size<Option<f32>>,
}

impl<T: LayoutTree> IntrinsicSizeMeasurer<'_, '_, T> {
	/// The item's grid area size, from the cache or estimated.
	fn grid_area_size(&self, item: &mut GridItem, axis_tracks: &[GridTrack]) -> Size<Option<f32>> {
		let tree: &T = &*self.tree;
		let estimate = self.get_track_size_estimate;
		item.grid_area_size_cached(
			self.axis,
			axis_tracks,
			self.other_axis_tracks,
			self.inner_node_size,
			|track, basis| estimate(track, basis, tree),
			&|c, b| tree.calc(c, b),
		)
	}

	/// Resolves `calc()` expression `calc` against `basis`.
	fn calc(&self, calc: Calc, basis: f32) -> f32 {
		self.tree.calc(calc, basis)
	}

	/// The item's min-content contribution plus its margins.
	fn min_content_contribution(&mut self, item: &mut GridItem, axis_tracks: &[GridTrack]) -> f32 {
		let grid_area_size = self.grid_area_size(item, axis_tracks);
		let available_space = grid_area_size.with(self.axis, None);
		let margin_axis_sums =
			item.margins_axis_sums_with_baseline_shims(available_space.width, &*self.tree);
		let contribution = item.min_content_contribution_cached(
			self.axis,
			&mut *self.tree,
			grid_area_size,
			available_space,
		);
		contribution + margin_axis_sums.get(self.axis)
	}

	/// The item's max-content contribution plus its margins.
	fn max_content_contribution(&mut self, item: &mut GridItem, axis_tracks: &[GridTrack]) -> f32 {
		let grid_area_size = self.grid_area_size(item, axis_tracks);
		let available_space = grid_area_size.with(self.axis, None);
		let margin_axis_sums =
			item.margins_axis_sums_with_baseline_shims(available_space.width, &*self.tree);
		let contribution = item.max_content_contribution_cached(
			self.axis,
			&mut *self.tree,
			grid_area_size,
			available_space,
		);
		contribution + margin_axis_sums.get(self.axis)
	}

	/// The item's minimum contribution (the smallest outer size it can have)
	/// plus its margins.
	fn minimum_contribution(&mut self, item: &mut GridItem, axis_tracks: &[GridTrack]) -> f32 {
		let grid_area_size = self.grid_area_size(item, axis_tracks);
		let available_space = grid_area_size.with(self.axis, None);
		let margin_axis_sums =
			item.margins_axis_sums_with_baseline_shims(available_space.width, &*self.tree);
		let contribution = item.minimum_contribution_cached(
			&mut *self.tree,
			self.axis,
			axis_tracks,
			grid_area_size,
			self.inner_node_size,
		);
		contribution + margin_axis_sums.get(self.axis)
	}
}

/// The size each inner gutter of `tracks` gains from content distribution
/// `alignment` when the container's size and every track's estimated size are
/// definite, added to items' estimated sizes in that axis while sizing the
/// other.
fn compute_alignment_gutter_adjustment(
	alignment: AlignContent,
	axis_inner_node_size: Option<f32>,
	get_track_size_estimate: impl Fn(&GridTrack, Option<f32>) -> Option<f32>,
	tracks: &[GridTrack],
) -> f32 {
	if tracks.len() <= 1 {
		return 0.0;
	}

	// As items never cross the outermost gutters in a grid, we can simplify our
	// calculations by treating Start and End the same.
	let outer_gutter_weight = match alignment {
		AlignContent::Start
		| AlignContent::FlexStart
		| AlignContent::End
		| AlignContent::FlexEnd
		| AlignContent::Center
		| AlignContent::SpaceAround
		| AlignContent::SpaceEvenly => 1,
		// Normal is resolved to Stretch before track sizing
		AlignContent::Normal | AlignContent::Stretch | AlignContent::SpaceBetween => 0,
	};

	let inner_gutter_weight = match alignment {
		AlignContent::FlexStart
		| AlignContent::Start
		| AlignContent::FlexEnd
		| AlignContent::End
		| AlignContent::Center
		| AlignContent::Normal
		| AlignContent::Stretch => 0,
		AlignContent::SpaceBetween | AlignContent::SpaceEvenly => 1,
		AlignContent::SpaceAround => 2,
	};

	if inner_gutter_weight == 0 {
		return 0.0;
	}

	if let Some(axis_inner_node_size) = axis_inner_node_size {
		let free_space = tracks
			.iter()
			.map(|track| get_track_size_estimate(track, Some(axis_inner_node_size)))
			.sum::<Option<f32>>()
			.map_or(0.0, |track_size_sum| f32::max(0.0, axis_inner_node_size - track_size_sum));

		let weighted_track_count =
			(((tracks.len() - 3) / 2) * inner_gutter_weight) + (2 * outer_gutter_weight);

		return (free_space / weighted_track_count as f32) * inner_gutter_weight as f32;
	}

	0.0
}

/// Converts the items' origin-zero placements into track vector indexes.
pub(super) fn resolve_item_track_indexes(
	items: &mut [GridItem],
	column_counts: TrackCounts,
	row_counts: TrackCounts,
) {
	for item in items {
		item.column_indexes = item
			.column
			.map(|line| line.into_track_vec_index(column_counts) as u16);
		item.row_indexes = item
			.row
			.map(|line| line.into_track_vec_index(row_counts) as u16);
	}
}

/// Records on each item, per axis, whether it crosses flexible and intrinsic
/// tracks.
pub(super) fn determine_if_item_crosses_flexible_or_intrinsic_tracks(
	items: &mut [GridItem],
	columns: &[GridTrack],
	rows: &[GridTrack],
) {
	for item in items {
		item.crosses_flexible_column = item
			.track_range_excluding_lines(AbstractAxis::Inline)
			.any(|i| columns[i].is_flexible());
		item.crosses_intrinsic_column = item
			.track_range_excluding_lines(AbstractAxis::Inline)
			.any(|i| columns[i].has_intrinsic_sizing_function());
		item.crosses_flexible_row = item
			.track_range_excluding_lines(AbstractAxis::Block)
			.any(|i| rows[i].is_flexible());
		item.crosses_intrinsic_row = item
			.track_range_excluding_lines(AbstractAxis::Block)
			.any(|i| rows[i].has_intrinsic_sizing_function());
	}
}

/// Sizes the tracks of `axis`
/// (<https://www.w3.org/TR/css-grid-1/#algo-track-sizing>).
#[expect(clippy::too_many_arguments, reason = "the track sizing algorithm's inputs")]
pub(super) fn track_sizing_algorithm<T: LayoutTree>(
	tree: &mut T,
	axis: AbstractAxis,
	axis_min_size: Option<f32>,
	axis_max_size: Option<f32>,
	axis_alignment: AlignContent,
	other_axis_alignment: AlignContent,
	available_grid_space: Size<AvailableSpace>,
	inner_node_size: Size<Option<f32>>,
	axis_tracks: &mut [GridTrack],
	other_axis_tracks: &mut [GridTrack],
	items: &mut [GridItem],
	get_track_size_estimate: TrackSizeEstimate<T>,
	has_baseline_aligned_item: bool,
) {
	// 11.4 Initialise Track sizes
	// Initialize each track’s base size and growth limit.
	let percentage_basis = inner_node_size.get(axis).or(axis_min_size);
	initialize_track_sizes(tree, axis_tracks, percentage_basis);

	// 11.5.1 Shim item baselines
	if has_baseline_aligned_item {
		resolve_item_baselines(tree, axis, items, inner_node_size);
	}

	// If all tracks have a fixed min track sizing function and base_size =
	// growth_limit, then the track sizes are already final and we can skip
	// the rest of this function. Note that tracks with an intrinsic min track
	// sizing function can still grow beyond a fixed growth limit (e.g.
	// minmax(auto, 0px)), so they cannot be skipped.
	#[expect(clippy::float_cmp, reason = "a track whose growth limit is its base size is final")]
	let tracks_are_final = axis_tracks.iter().all(|track| {
		track.base_size == track.growth_limit
			&& track
				.min_track_sizing_function
				.definite_value(percentage_basis, |c, b| tree.calc(c, b))
				.is_some()
	});
	if tracks_are_final {
		return;
	}

	// Pre-computations for 11.5 Resolve Intrinsic Track Sizes

	// Compute an additional amount to add to each spanned gutter when computing
	// item's estimated size in the opposite axis based on the alignment,
	// container size, and estimated track sizes in that axis
	let gutter_alignment_adjustment = compute_alignment_gutter_adjustment(
		other_axis_alignment,
		inner_node_size.get(axis.other()),
		|track, basis| get_track_size_estimate(track, basis, &*tree),
		other_axis_tracks,
	);
	if other_axis_tracks.len() > 3 {
		let len = other_axis_tracks.len();
		let inner_gutter_tracks = other_axis_tracks[2..len].iter_mut().step_by(2);
		for track in inner_gutter_tracks {
			track.content_alignment_adjustment = gutter_alignment_adjustment;
		}
	}

	// 11.5 Resolve Intrinsic Track Sizes
	resolve_intrinsic_track_sizes(
		tree,
		axis,
		axis_tracks,
		other_axis_tracks,
		items,
		available_grid_space.get(axis),
		inner_node_size,
		get_track_size_estimate,
	);

	// 11.6. Maximise Tracks
	// Distributes free space (if any) to tracks with FINITE growth limits, up to
	// their limits.
	maximise_tracks(axis_tracks, available_grid_space.get(axis));

	// For the purpose of the final two expansion steps ("Expand Flexible Tracks"
	// and "Stretch auto Tracks"), we only want to expand into space generated
	// by the grid container's size (as defined by either it's preferred size
	// style or by it's parent node through something like stretch alignment),
	// not just any available space. To do this we map definite
	// available space to AvailableSpace::MaxContent in the case that
	// inner_node_size is None. A min-content constraint in the block axis is
	// also mapped to AvailableSpace::MaxContent, as the min-content block
	// size of a grid container is its max-content block size.
	let axis_available_space_for_expansion = if let Some(available_space) = inner_node_size.get(axis)
	{
		AvailableSpace::Definite(available_space)
	} else {
		match available_grid_space.get(axis) {
			AvailableSpace::MinContent if axis == AbstractAxis::Inline => AvailableSpace::MinContent,
			_ => AvailableSpace::MaxContent,
		}
	};

	// 11.7. Expand Flexible Tracks
	// This step sizes flexible tracks using the largest value it can assign to
	// an fr without exceeding the available space.
	expand_flexible_tracks(
		tree,
		axis,
		axis_tracks,
		other_axis_tracks,
		items,
		axis_min_size,
		axis_max_size,
		axis_available_space_for_expansion,
		inner_node_size,
		get_track_size_estimate,
	);

	// 11.8. Stretch auto Tracks
	// This step expands tracks that have an auto max track sizing function by
	// dividing any remaining positive, definite free space equally amongst
	// them.
	if axis_alignment == AlignContent::Stretch {
		stretch_auto_tracks(axis_tracks, axis_min_size, axis_available_space_for_expansion);
	}
}

/// Whether a minimum or a maximum size's space is distributed: it decides which
/// tracks grow beyond their limits (<https://www.w3.org/TR/css-grid-1/#extra-space>).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntrinsicContributionType {
	/// A minimum size's space.
	Minimum,
	/// A maximum size's space.
	Maximum,
}

/// Adds the planned base size increases to the base sizes and resets them.
fn flush_planned_base_size_increases(tracks: &mut [GridTrack]) {
	for track in tracks {
		track.base_size += track.base_size_planned_increase;
		track.base_size_planned_increase = 0.0;
	}
}

/// Adds the planned growth limit increases to the growth limits and resets
/// them, marking the tracks that grew `set_infinitely_growable`.
fn flush_planned_growth_limit_increases(tracks: &mut [GridTrack], set_infinitely_growable: bool) {
	for track in tracks {
		if track.growth_limit_planned_increase > 0.0 {
			track.growth_limit = if track.growth_limit == f32::INFINITY {
				track.base_size + track.growth_limit_planned_increase
			} else {
				track.growth_limit + track.growth_limit_planned_increase
			};
			track.infinitely_growable = set_infinitely_growable;
		} else {
			track.infinitely_growable = false;
		}
		track.growth_limit_planned_increase = 0.0;
	}
}

/// 11.4 Initialise Track sizes: each track's base size and growth limit.
fn initialize_track_sizes(
	tree: &impl LayoutTree,
	axis_tracks: &mut [GridTrack],
	axis_inner_node_size: Option<f32>,
) {
	for track in axis_tracks.iter_mut() {
		// For each track, if the track’s min track sizing function is:
		//
		// - A fixed sizing function: Resolve to an absolute length and use that
		//   size as the track’s initial base size. Note: Indefinite lengths
		//   cannot occur, as they’re treated as auto.
		// - An intrinsic sizing function: Use an initial base size of zero.
		track.base_size = track
			.min_track_sizing_function
			.definite_value(axis_inner_node_size, |c, b| tree.calc(c, b))
			.unwrap_or(0.0);

		// For each track, if the track’s max track sizing function is:
		//
		// - A fixed sizing function: Resolve to an absolute length and use that
		//   size as the track’s initial growth limit.
		// - An intrinsic sizing function: Use an initial growth limit of
		//   infinity.
		// - A flexible sizing function: Use an initial growth limit of infinity.
		track.growth_limit = track
			.max_track_sizing_function
			.definite_value(axis_inner_node_size, |c, b| tree.calc(c, b))
			.unwrap_or(f32::INFINITY);

		// In all cases, if the growth limit is less than the base size, increase
		// the growth limit to match the base size.
		if track.growth_limit < track.base_size {
			track.growth_limit = track.base_size;
		}

		// A `fit-content()` growth limit stays within its argument (a
		// percentage of an unknown size limits nothing: it sizes like
		// `max-content`).
		track.fit_content_limit = match track.max_track_sizing_function {
			MaxTrack::FitContent(limit) => MaxTrack::from(limit)
				.definite_value(axis_inner_node_size, |c, b| tree.calc(c, b))
				.unwrap_or(f32::INFINITY),
			_ => f32::INFINITY,
		};
	}
}

/// 11.5.1 Shims baseline-aligned items (with a top margin) so their intrinsic
/// size contributions reflect their baseline alignment, row by row.
fn resolve_item_baselines(
	tree: &mut impl LayoutTree,
	axis: AbstractAxis,
	items: &mut [GridItem],
	inner_node_size: Size<Option<f32>>,
) {
	// Sort items by track in the other axis (row) start position so that we can
	// iterate items in groups which are in the same track in the other axis
	// (row)
	let other_axis = axis.other();
	let mut items: Vec<&mut GridItem> = items.iter_mut().collect();
	items.sort_by_key(|item| item.placement(other_axis).start);

	// Iterate over grid rows
	let mut remaining_items = &mut items[0..];
	while !remaining_items.is_empty() {
		// Get the row index of the current row
		let current_row = remaining_items[0].placement(other_axis).start;

		// Find the item index of the first item that is in a different row (or
		// None if we've reached the end of the list)
		let next_row_first_item = remaining_items
			.iter()
			.position(|item| item.placement(other_axis).start != current_row);

		// Split off the items (that start) in the current row
		let row_items = if let Some(index) = next_row_first_item {
			let (row_items, tail) = remaining_items.split_at_mut(index);
			remaining_items = tail;
			row_items
		} else {
			let row_items = remaining_items;
			remaining_items = &mut [];
			row_items
		};

		// If a row has one or zero items participating in baseline alignment then
		// baseline alignment is a no-op for those items and we skip further
		// computations for that row
		let row_baseline_item_count = row_items
			.iter()
			.filter(|item| item.participates_in_baseline_alignment())
			.count();
		if row_baseline_item_count <= 1 {
			continue;
		}

		// Compute the baselines of all items in the row participating in baseline
		// alignment
		for item in row_items.iter_mut() {
			if !item.participates_in_baseline_alignment() {
				continue;
			}

			let measured_size_and_baselines = tree.perform_child_layout(
				item.node,
				Size::NONE,
				inner_node_size,
				Size { width: AvailableSpace::MinContent, height: AvailableSpace::MinContent },
				SizingMode::InherentSize,
				Line::FALSE,
			);

			let height = measured_size_and_baselines.size.height;
			let baseline = child_first_baseline(
				measured_size_and_baselines.baselines.first,
				height,
				item.overflow.y,
			)
			.unwrap_or(height);

			item.baseline = Some(baseline);
		}

		// Items are aligned by the distance from the top of their margin box to
		// their baseline
		let margin_box_baseline = |item: &GridItem| {
			item.baseline.unwrap_or(0.0)
				+ item
					.margin
					.top
					.resolve_or_zero(inner_node_size.width, |c, b| tree.calc(c, b))
		};

		// Compute the max baseline of all items in the row participating in
		// baseline alignment
		let row_max_baseline = row_items
			.iter()
			.filter(|item| item.participates_in_baseline_alignment())
			.map(|item| margin_box_baseline(item))
			.max_by(f32::total_cmp)
			.expect("the row has baseline-aligned items");

		// Compute the baseline shim for each item in the row participating in
		// baseline alignment
		for item in row_items.iter_mut() {
			if item.participates_in_baseline_alignment() {
				item.baseline_shim = row_max_baseline - margin_box_baseline(item);
				item.known_dimensions_cache = None;
			}
		}
	}
}

/// The sum of the flex factors of the flexible tracks among `tracks`.
fn crossed_flex_factor_sum(tracks: &[GridTrack]) -> f32 {
	tracks
		.iter()
		.filter(|track| track.is_flexible())
		.map(GridTrack::flex_factor)
		.sum()
}

/// The base sizes of the inflexible tracks among `tracks`.
fn inflexible_track_sizes(tracks: &[GridTrack]) -> f32 {
	tracks
		.iter()
		.filter(|track| !track.is_flexible())
		.map(|track| track.base_size)
		.sum()
}

/// Whether a track has an `auto` min track sizing function and not a
/// `min-content` max one (to match Chrome; "if the max is less than the min,
/// then the max will be floored by the min", <https://www.w3.org/TR/css-grid-1/#track-sizes>).
fn has_auto_min_track_sizing_function(track: &GridTrack) -> bool {
	track.min_track_sizing_function == MinTrack::Auto
		&& track.max_track_sizing_function != MaxTrack::MinContent
}

/// Whether a track has a `max-content` min track sizing function.
fn has_max_content_min_track_sizing_function(track: &GridTrack) -> bool {
	track.min_track_sizing_function == MinTrack::MaxContent
}

/// 11.5 Resolve Intrinsic Track Sizes.
#[expect(clippy::too_many_arguments, reason = "the track sizing algorithm's inputs")]
#[expect(clippy::too_many_lines, reason = "one spec step, kept whole")]
fn resolve_intrinsic_track_sizes<T: LayoutTree>(
	tree: &mut T,
	axis: AbstractAxis,
	axis_tracks: &mut [GridTrack],
	other_axis_tracks: &[GridTrack],
	items: &mut [GridItem],
	axis_available_grid_space: AvailableSpace,
	inner_node_size: Size<Option<f32>>,
	get_track_size_estimate: TrackSizeEstimate<T>,
) {
	// Step 1. Shim baseline-aligned items so their intrinsic size contributions
	// reflect their baseline alignment: already done by
	// `resolve_item_baselines`.

	// Step 2.

	// The track sizing algorithm requires us to iterate through the items in
	// ascending order of the number of tracks they span (first items that
	// span 1 track, then items that span 2 tracks, etc). To avoid having to
	// do multiple iterations of the items, we pre-sort them into this order.
	//
	// Items that cross a flexible track are all processed together in a single
	// batch (regardless of their span), so they only need to be moved to the
	// end of the list (in reverse order). The remaining items only need to be
	// sorted if any of them span more than one track.
	let mut sorted_items: Vec<&mut GridItem> = Vec::with_capacity(items.len());
	let mut flex_items: Vec<&mut GridItem> = Vec::new();
	let mut needs_sort = false;
	for item in items.iter_mut() {
		if item.crosses_flexible_track(axis) {
			flex_items.push(item);
		} else {
			needs_sort |= item.span(axis) > 1;
			sorted_items.push(item);
		}
	}
	let non_flex_item_count = sorted_items.len();
	sorted_items.extend(flex_items.into_iter().rev());
	if needs_sort {
		sorted_items[..non_flex_item_count].sort_by_key(|item| item.span(axis));
	}
	let items = sorted_items.as_mut_slice();

	// Step 2, Step 3 and Step 4
	// 2 & 3. Iterate over items that don't cross a flex track. Items should have
	// already been sorted in ascending order of the number of tracks they
	// span. Step 2 is the 1 track case and has an optimised implementation.
	//
	// 4. Next, repeat the previous step instead considering (together, rather
	//    than grouped by span size) all items that do span a track with a
	//    flexible sizing function

	// Compute item's intrinsic (content-based) sizes
	// Note: For items with a specified minimum size of auto (the initial value),
	// the minimum contribution is usually equivalent to the min-content
	// contribution—but can differ in some cases, see §6.6 Automatic Minimum
	// Size of Grid Items. Also, minimum contribution <= min-content
	// contribution <= max-content contribution.

	let axis_inner_node_size = inner_node_size.get(axis);
	let mut item_sizer = IntrinsicSizeMeasurer {
		tree,
		other_axis_tracks,
		get_track_size_estimate,
		axis,
		inner_node_size,
	};

	let mut batched_item_iterator = ItemBatcher::new(axis);
	while let Some((batch, is_flex)) = batched_item_iterator.next(items) {
		// 2. Size tracks to fit non-spanning items: For each track with an
		//    intrinsic track sizing function and not a flexible sizing function,
		//    consider the items in it with a span of 1:
		let batch_span = batch[0].placement(axis).span();
		if !is_flex && batch_span == 1 {
			for item in batch.iter_mut() {
				let track_index = item.placement_indexes(axis).start + 1;
				let track = &axis_tracks[track_index as usize];

				// Handle base sizes
				let new_base_size = match track.min_track_sizing_function {
					MinTrack::MinContent => track
						.base_size
						.max(item_sizer.min_content_contribution(item, axis_tracks)),
					MinTrack::MaxContent => track
						.base_size
						.max(item_sizer.max_content_contribution(item, axis_tracks)),
					// If the container size is indefinite and has not yet been
					// resolved then percentage sized tracks are treated as auto
					min if min.behaves_as_auto(axis_inner_node_size) => {
						let space = match axis_available_grid_space {
							// QUIRK: The spec says that:
							//
							// > If the grid container is being sized under a min- or
							// > max-content constraint, use the items’ limited
							// > min-content contributions in place of their minimum
							// > contributions here.
							//
							// However, in practice browsers only seem to apply this
							// rule if the item is not a scroll container (note that
							// overflow:hidden counts as a scroll container), giving
							// the automatic minimum size of scroll containers (zero)
							// precedence over the min-content contributions.
							AvailableSpace::MinContent | AvailableSpace::MaxContent
								if !item.overflow.get(axis).is_scroll_container() =>
							{
								let axis_minimum_size = item_sizer.minimum_contribution(item, axis_tracks);
								let axis_min_content_size =
									item_sizer.min_content_contribution(item, axis_tracks);
								let limit = track
									.max_track_sizing_function
									.definite_value(axis_inner_node_size, |c, b| item_sizer.calc(c, b));
								axis_min_content_size
									.maybe_min(limit)
									.max(axis_minimum_size)
							},
							_ => item_sizer.minimum_contribution(item, axis_tracks),
						};
						track.base_size.max(space)
					},
					// Do nothing as it's not an intrinsic track sizing function
					_ => track.base_size,
				};
				axis_tracks[track_index as usize].base_size = new_base_size;

				// Handle growth limits
				//
				// Computing an item's contributions calls into the child, so they
				// are only computed if they are used. The min-content
				// contribution is computed for every item in an
				// intrinsic track (even where only the max-content contribution
				// determines the growth limit), as the check for whether track
				// sizing needs to be re-run compares each such item's
				// min-content contribution against the one cached here.
				let track = &axis_tracks[track_index as usize];
				let max_track_sizing_function = track.max_track_sizing_function;
				let min_content_contribution = if track.has_intrinsic_sizing_function() {
					Some(item_sizer.min_content_contribution(item, axis_tracks))
				} else {
					None
				};
				let planned_increase = if max_track_sizing_function.is_max_content_alike()
					|| (max_track_sizing_function.uses_percentage() && axis_inner_node_size.is_none())
				{
					// If the container size is indefinite and has not yet been
					// resolved then percentage sized tracks should be
					// treated as auto (this matches Chrome's
					// behaviour and seems sensible). A `fit-content()` maximum
					// clamps it to its argument.
					Some(
						item_sizer
							.max_content_contribution(item, axis_tracks)
							.min(track.fit_content_limit),
					)
				} else if max_track_sizing_function.is_intrinsic() {
					min_content_contribution
				} else {
					None
				};
				if let Some(planned_increase) = planned_increase {
					let track = &mut axis_tracks[track_index as usize];
					track.growth_limit_planned_increase =
						track.growth_limit_planned_increase.max(planned_increase);
				}
			}

			for track in axis_tracks.iter_mut() {
				if track.growth_limit_planned_increase > 0.0 {
					track.growth_limit = if track.growth_limit == f32::INFINITY {
						track.growth_limit_planned_increase
					} else {
						track.growth_limit.max(track.growth_limit_planned_increase)
					};
				}
				track.infinitely_growable = false;
				track.growth_limit_planned_increase = 0.0;
				if track.growth_limit < track.base_size {
					track.growth_limit = track.base_size;
				}
			}

			continue;
		}

		// 1. For intrinsic minimums:
		// First increase the base size of tracks with an intrinsic min track
		// sizing function
		for item in batch
			.iter_mut()
			.filter(|item| item.crosses_intrinsic_track(axis))
		{
			// ...by distributing extra space as needed to accommodate these items’
			// minimum contributions.
			//
			// QUIRK: The spec says that:
			//
			// > If the grid container is being sized under a min- or max-content
			// > constraint, use the items’ limited min-content contributions in
			// > place of their minimum contributions here.
			//
			// However, in practice browsers only seem to apply this rule if the
			// item is not a scroll container (note that overflow:hidden
			// counts as a scroll container), giving the automatic minimum
			// size of scroll containers (zero) precedence over the
			// min-content contributions.
			let space = match axis_available_grid_space {
				AvailableSpace::MinContent | AvailableSpace::MaxContent
					if !item.overflow.get(axis).is_scroll_container() =>
				{
					let axis_minimum_size = item_sizer.minimum_contribution(item, axis_tracks);
					let axis_min_content_size = item_sizer.min_content_contribution(item, axis_tracks);
					let limit =
						item.spanned_track_limit(axis, axis_tracks, axis_inner_node_size, &|c, b| {
							item_sizer.calc(c, b)
						});
					let limited_min_content = axis_min_content_size
						.maybe_min(limit)
						.max(axis_minimum_size);

					// For items crossing flexible tracks, browsers hand the
					// content-derived contribution to the flexible
					// tracks only in proportion to the crossed flex
					// factor sum, clamped at one (CSS Grid 2, 12.5: "if the sum is
					// less than one, distribute that proportion of
					// space"). The proportion applies to the space
					// left after covering the spanned inflexible tracks, and the
					// item's minimum contribution acts as a floor on
					// the result: a definite size still spreads
					// over `0fr` tracks in full. This is what lets a `0fr` track
					// holding a `min-height: 0` item collapse to
					// zero, which the `grid-template-rows: 0fr`
					// to `1fr` collapse animation pattern relies on.
					if is_flex {
						let spanned_tracks = &axis_tracks[item.track_range_excluding_lines(axis)];
						let inflexible_sizes = inflexible_track_sizes(spanned_tracks);
						let scale = f32::min(crossed_flex_factor_sum(spanned_tracks), 1.0);
						let excess = f32::max(limited_min_content - inflexible_sizes, 0.0);
						#[expect(clippy::suboptimal_flops, reason = "mul_add rounds differently")]
						let scaled = inflexible_sizes + excess * scale;
						f32::max(axis_minimum_size, scaled)
					} else {
						limited_min_content
					}
				},
				_ => item_sizer.minimum_contribution(item, axis_tracks),
			};
			let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
			if space > 0.0 {
				let has_intrinsic_min_track_sizing_function = |track: &GridTrack| {
					track
						.min_track_sizing_function
						.definite_value(axis_inner_node_size, |c, b| item_sizer.calc(c, b))
						.is_none()
				};
				distribute_item_space_to_base_size(
					is_flex,
					space,
					tracks,
					has_intrinsic_min_track_sizing_function,
					|track| track.growth_limit,
					IntrinsicContributionType::Minimum,
				);
			}
		}
		flush_planned_base_size_increases(axis_tracks);

		// 2. For content-based minimums:
		// Next continue to increase the base size of tracks with a min track
		// sizing function of min-content or max-content by distributing
		// extra space as needed to account for these items' min-content
		// contributions.
		let has_min_or_max_content_min_track_sizing_function =
			|track: &GridTrack| track.min_track_sizing_function.is_min_or_max_content();
		for item in batch.iter_mut() {
			if !item.spans_track_matching(
				axis,
				axis_tracks,
				has_min_or_max_content_min_track_sizing_function,
			) {
				continue;
			}
			let space = item_sizer.min_content_contribution(item, axis_tracks);
			let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
			if space > 0.0 {
				distribute_item_space_to_base_size(
					is_flex,
					space,
					tracks,
					has_min_or_max_content_min_track_sizing_function,
					|track| track.growth_limit,
					IntrinsicContributionType::Minimum,
				);
			}
		}
		flush_planned_base_size_increases(axis_tracks);

		// 3. For max-content minimums:

		// If the grid container is being sized under a max-content constraint,
		// continue to increase the base size of tracks with a min track
		// sizing function of auto or max-content by distributing extra
		// space as needed to account for these items' limited max-content
		// contributions.
		if axis_available_grid_space == AvailableSpace::MaxContent {
			for item in batch.iter_mut() {
				if !item.spans_track_matching(axis, axis_tracks, |track| {
					has_auto_min_track_sizing_function(track)
						|| has_max_content_min_track_sizing_function(track)
				}) {
					continue;
				}
				let axis_max_content_size = item_sizer.max_content_contribution(item, axis_tracks);
				let limit =
					item.spanned_track_limit(axis, axis_tracks, axis_inner_node_size, &|c, b| {
						item_sizer.calc(c, b)
					});
				let mut space = axis_max_content_size.maybe_min(limit);

				// As for the intrinsic minimums above: scale the space beyond the
				// spanned inflexible tracks by the crossed flex factor
				// sum, clamped at one. Anchoring at the inflexible
				// track sizes rather than the current base sizes keeps this pass
				// from compounding with the scaling already applied to the
				// min-content contribution.
				if is_flex {
					let spanned_tracks = &axis_tracks[item.track_range_excluding_lines(axis)];
					let inflexible_sizes = inflexible_track_sizes(spanned_tracks);
					let scale = f32::min(crossed_flex_factor_sum(spanned_tracks), 1.0);
					#[expect(clippy::suboptimal_flops, reason = "mul_add rounds differently")]
					let scaled = inflexible_sizes + f32::max(space - inflexible_sizes, 0.0) * scale;
					space = scaled;
				}
				let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
				if space > 0.0 {
					// If any of the tracks spanned by the item have a MaxContent min
					// track sizing function then distribute space
					// only to those tracks. Otherwise distribute
					// space to tracks with an Auto min track sizing function.
					//
					// Note: this prioritisation of MaxContent over Auto is not
					// mentioned in the spec (which suggests that we
					// ought to distribute space evenly between
					// MaxContent and Auto tracks). But it is implemented like this
					// in both Chrome and Firefox (and it does have a
					// certain logic to it), so we implement it too
					// for compatibility.
					//
					// See: https://www.w3.org/TR/css-grid-1/#track-size-max-content-min
					if tracks.iter().any(has_max_content_min_track_sizing_function) {
						distribute_item_space_to_base_size(
							is_flex,
							space,
							tracks,
							has_max_content_min_track_sizing_function,
							|_| f32::INFINITY,
							IntrinsicContributionType::Maximum,
						);
					} else {
						distribute_item_space_to_base_size(
							is_flex,
							space,
							tracks,
							has_auto_min_track_sizing_function,
							|track| track.growth_limit,
							IntrinsicContributionType::Maximum,
						);
					}
				}
			}
			flush_planned_base_size_increases(axis_tracks);
		}

		// In all cases, continue to increase the base size of tracks with a min
		// track sizing function of max-content by distributing extra space
		// as needed to account for these items' max-content contributions.
		for item in batch.iter_mut() {
			if !item.spans_track_matching(axis, axis_tracks, has_max_content_min_track_sizing_function)
			{
				continue;
			}
			let space = item_sizer.max_content_contribution(item, axis_tracks);
			let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
			if space > 0.0 {
				distribute_item_space_to_base_size(
					is_flex,
					space,
					tracks,
					has_max_content_min_track_sizing_function,
					|track| track.growth_limit,
					IntrinsicContributionType::Maximum,
				);
			}
		}
		flush_planned_base_size_increases(axis_tracks);

		// 4. If at this point any track’s growth limit is now less than its base
		//    size, increase its growth limit to match its base size.
		for track in axis_tracks.iter_mut() {
			if track.growth_limit < track.base_size {
				track.growth_limit = track.base_size;
			}
		}

		// If a track is a flexible track, then it has flexible max track sizing
		// function. It cannot also have an intrinsic max track sizing
		// function, so these steps do not apply.
		if !is_flex {
			// 5. For intrinsic maximums: Next increase the growth limit of tracks
			//    with an intrinsic max track sizing function by distributing extra
			//    space as needed to account for these items' min-content
			//    contributions.
			let has_intrinsic_max_track_sizing_function = |track: &GridTrack| {
				!track
					.max_track_sizing_function
					.has_definite_value(axis_inner_node_size)
			};
			for item in batch.iter_mut() {
				if !item.spans_track_matching(
					axis,
					axis_tracks,
					has_intrinsic_max_track_sizing_function,
				) {
					continue;
				}
				let space = item_sizer.min_content_contribution(item, axis_tracks);
				let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
				if space > 0.0 {
					distribute_item_space_to_growth_limit(
						space,
						tracks,
						has_intrinsic_max_track_sizing_function,
					);
				}
			}
			// Mark any tracks whose growth limit changed from infinite to finite
			// in this step as infinitely growable for the next step.
			flush_planned_growth_limit_increases(axis_tracks, true);

			// 6. For max-content maximums: Lastly continue to increase the growth
			//    limit of tracks with a max track sizing function of max-content
			//    by distributing extra space as needed to account for these items'
			//    max-content contributions.
			let has_max_content_max_track_sizing_function = |track: &GridTrack| {
				track.max_track_sizing_function.is_max_content_alike()
					|| (track.max_track_sizing_function.uses_percentage()
						&& axis_inner_node_size.is_none())
			};
			for item in batch.iter_mut() {
				if !item.spans_track_matching(
					axis,
					axis_tracks,
					has_max_content_max_track_sizing_function,
				) {
					continue;
				}
				let space = item_sizer.max_content_contribution(item, axis_tracks);
				let tracks = &mut axis_tracks[item.track_range_excluding_lines(axis)];
				if space > 0.0 {
					distribute_item_space_to_growth_limit(
						space,
						tracks,
						has_max_content_max_track_sizing_function,
					);
				}
			}
			flush_planned_growth_limit_increases(axis_tracks, false);
		}
	}

	// Step 5. If any track still has an infinite growth limit (because, for
	// example, it had no items placed in it or it is a flexible track), set
	// its growth limit to its base size. NOTE: this step is super-important
	// to ensure that the "Maximise Tracks" step doesn't affect flexible
	// tracks
	axis_tracks
		.iter_mut()
		.filter(|track| track.growth_limit == f32::INFINITY)
		.for_each(|track| track.growth_limit = track.base_size);
}

/// 11.5.1. Distributes an item's `space` to the base sizes of the affected
/// `tracks` it spans (<https://www.w3.org/TR/css-grid-1/#extra-space>): across flexible tracks (for items
/// crossing them) in proportion to their flex factors, or equally when those
/// sum to zero.
fn distribute_item_space_to_base_size(
	is_flex: bool,
	space: f32,
	tracks: &mut [GridTrack],
	track_is_affected: impl Fn(&GridTrack) -> bool,
	track_limit: impl Fn(&GridTrack) -> f32,
	intrinsic_contribution_type: IntrinsicContributionType,
) {
	if is_flex {
		let filter = |track: &GridTrack| track.is_flexible() && track_is_affected(track);

		// If the sum of the flex factors of the affected tracks is greater than
		// zero, distribute space according to the ratios of the tracks'
		// flex factors. Otherwise distribute space equally.
		//
		// Note: the spec says to compute the sum over all flexible tracks spanned
		// by the item, and to blend flex-factor-proportional and equal
		// distribution when the sum is below one. But Chrome computes the
		// sum over only the affected tracks and uses pure flex-factor
		// ratios whenever that sum is non-zero, so we do the same for
		// compatibility.
		let flex_factor_sum: f32 = tracks
			.iter()
			.filter(|track| filter(track))
			.map(GridTrack::flex_factor)
			.sum();
		if flex_factor_sum > 0.0 {
			distribute_item_space_to_base_size_inner(
				space,
				tracks,
				filter,
				GridTrack::flex_factor,
				track_limit,
				intrinsic_contribution_type,
			);
		} else {
			distribute_item_space_to_base_size_inner(
				space,
				tracks,
				filter,
				|_| 1.0,
				track_limit,
				intrinsic_contribution_type,
			);
		}
	} else {
		distribute_item_space_to_base_size_inner(
			space,
			tracks,
			track_is_affected,
			|_| 1.0,
			track_limit,
			intrinsic_contribution_type,
		);
	}
}

/// [`distribute_item_space_to_base_size`] with the distribution proportions
/// given.
fn distribute_item_space_to_base_size_inner(
	space: f32,
	tracks: &mut [GridTrack],
	track_is_affected: impl Fn(&GridTrack) -> bool,
	track_distribution_proportion: impl Fn(&GridTrack) -> f32,
	track_limit: impl Fn(&GridTrack) -> f32,
	intrinsic_contribution_type: IntrinsicContributionType,
) {
	/// Distribution beyond limits stops below this much space left, rather than
	/// at exactly zero, to avoid infinite loops from rounding errors.
	const THRESHOLD: f32 = 0.000_001;

	// Skip this distribution if there is either
	//   - no space to distribute
	//   - no affected tracks to distribute space to
	if space == 0.0 || !tracks.iter().any(&track_is_affected) {
		return;
	}

	// Define get_base_size function. This is passed to the
	// distribute_space_up_to_limits helper function to indicate that it is
	// the base size that is being distributed to.
	let get_base_size = |track: &GridTrack| track.base_size;

	// 1. Find the space to distribute
	let track_sizes: f32 = tracks.iter().map(|track| track.base_size).sum();
	let extra_space: f32 = f32::max(0.0, space - track_sizes);

	// 2. Distribute space up to limits:
	// Note: there are two exit conditions to this loop:
	//   - We run out of space to distribute (extra_space falls below THRESHOLD)
	//   - We run out of growable tracks to distribute to
	let extra_space = distribute_space_up_to_limits(
		extra_space,
		tracks,
		&track_is_affected,
		&track_distribution_proportion,
		get_base_size,
		&track_limit,
	);

	// 3. Distribute remaining span beyond limits (if any)
	if extra_space > THRESHOLD {
		// When accommodating minimum contributions or accommodating min-content
		// contributions:
		//
		// - any affected track that happens to also have an intrinsic max track
		//   sizing function;
		//
		// When accommodating max-content contributions:
		//
		// - any affected track that happens to also have a max-content max track
		//   sizing function
		let mut filter: fn(&GridTrack) -> bool = match intrinsic_contribution_type {
			IntrinsicContributionType::Minimum => {
				|track: &GridTrack| track.max_track_sizing_function.is_intrinsic()
			},
			IntrinsicContributionType::Maximum => {
				|track: &GridTrack| track.max_track_sizing_function == MaxTrack::MaxContent
			},
		};

		// If there are no such tracks (matching filter above), then use all
		// affected tracks.
		let number_of_tracks = tracks
			.iter()
			.filter(|track| track_is_affected(track))
			.filter(|track| filter(track))
			.count();
		if number_of_tracks == 0 {
			filter = |_| true;
		}

		// When distributing beyond limits, growth limits are ignored.
		distribute_space_up_to_limits(
			extra_space,
			tracks,
			|track| track_is_affected(track) && filter(track),
			&track_distribution_proportion,
			get_base_size,
			|_| f32::INFINITY,
		);
	}

	// 4. For each affected track, if the track’s item-incurred increase is
	//    larger than the track’s planned increase set the track’s planned
	//    increase to that value.
	for track in tracks.iter_mut() {
		if track.item_incurred_increase > track.base_size_planned_increase {
			track.base_size_planned_increase = track.item_incurred_increase;
		}

		// Reset the item_incurred increase ready for the next space distribution
		track.item_incurred_increase = 0.0;
	}
}

/// 11.5.1. Distributes an item's `space` to the growth limits of the affected
/// `tracks` it spans (<https://www.w3.org/TR/css-grid-1/#extra-space>).
fn distribute_item_space_to_growth_limit(
	space: f32,
	tracks: &mut [GridTrack],
	track_is_affected: impl Fn(&GridTrack) -> bool,
) {
	// Skip this distribution if there is either
	//   - no space to distribute
	//   - no affected tracks to distribute space to
	if space == 0.0 || !tracks.iter().any(&track_is_affected) {
		return;
	}

	// 1. Find the space to distribute
	let track_sizes: f32 = tracks
		.iter()
		.map(|track| {
			if track.growth_limit == f32::INFINITY {
				track.base_size
			} else {
				track.growth_limit
			}
		})
		.sum();
	let extra_space: f32 = f32::max(0.0, space - track_sizes);

	// 2. Distribute space up to limits:
	// For growth limits the limit is the growth limit itself unless the track is
	// marked infinitely growable (or its growth limit is still infinite), in
	// which case it is infinity. As the affected size of a track that isn't
	// growable is its growth limit, those tracks won't receive any space in
	// this step.
	let growth_limit_or_base_size = |track: &GridTrack| {
		if track.growth_limit == f32::INFINITY {
			track.base_size
		} else {
			track.growth_limit
		}
	};
	// A `fit-content()` track's growth limit stays within its argument.
	let extra_space = distribute_space_up_to_limits(
		extra_space,
		tracks,
		|track| {
			track_is_affected(track)
				&& (track.infinitely_growable || track.growth_limit == f32::INFINITY)
		},
		|_| 1.0,
		growth_limit_or_base_size,
		|track| track.fit_content_limit,
	);

	// 3. Distribute space beyond limits
	// If space remains after all tracks are frozen, unfreeze and continue to
	// distribute space to the item-incurred increase ...when handling any
	// intrinsic growth limit: all affected tracks.
	if extra_space > 0.0 {
		distribute_space_up_to_limits(
			extra_space,
			tracks,
			&track_is_affected,
			|_| 1.0,
			growth_limit_or_base_size,
			|track| track.fit_content_limit,
		);
	}

	// 4. For each affected track, if the track’s item-incurred increase is
	//    larger than the track’s planned increase set the track’s planned
	//    increase to that value.
	for track in tracks.iter_mut() {
		if track.item_incurred_increase > track.growth_limit_planned_increase {
			track.growth_limit_planned_increase = track.item_incurred_increase;
		}

		// Reset the item_incurred increase ready for the next space distribution
		track.item_incurred_increase = 0.0;
	}
}

/// 11.6 Maximise Tracks: distributes free space (if any) to tracks with finite
/// growth limits, up to their limits.
fn maximise_tracks(axis_tracks: &mut [GridTrack], axis_available_grid_space: AvailableSpace) {
	let used_space: f32 = axis_tracks.iter().map(|track| track.base_size).sum();
	let free_space = axis_available_grid_space.compute_free_space(used_space);
	if free_space == f32::INFINITY {
		for track in axis_tracks.iter_mut() {
			track.base_size = track.growth_limit;
		}
	} else if free_space > 0.0 {
		distribute_space_up_to_limits(
			free_space,
			axis_tracks,
			|_| true,
			|_| 1.0,
			|track| track.base_size,
			|track| track.growth_limit,
		);
		for track in axis_tracks.iter_mut() {
			track.base_size += track.item_incurred_increase;
			track.item_incurred_increase = 0.0;
		}
	}
}

/// 11.7. Expand Flexible Tracks: sizes flexible tracks with the largest fr that
/// does not exceed the available space.
#[expect(clippy::too_many_arguments, reason = "the track sizing algorithm's inputs")]
fn expand_flexible_tracks<T: LayoutTree>(
	tree: &mut T,
	axis: AbstractAxis,
	axis_tracks: &mut [GridTrack],
	other_axis_tracks: &[GridTrack],
	items: &mut [GridItem],
	axis_min_size: Option<f32>,
	axis_max_size: Option<f32>,
	axis_available_space_for_expansion: AvailableSpace,
	inner_node_size: Size<Option<f32>>,
	get_track_size_estimate: TrackSizeEstimate<T>,
) {
	let mut item_sizer = IntrinsicSizeMeasurer {
		tree,
		other_axis_tracks,
		get_track_size_estimate,
		axis,
		inner_node_size,
	};

	// First, find the grid’s used flex fraction:
	let flex_fraction = match axis_available_space_for_expansion {
		// If the free space is zero, the used flex fraction is zero.
		//
		// Otherwise, if the free space is a definite length, the used flex
		// fraction is the result of finding the size of an fr using all of the
		// grid tracks and a space to fill of the available grid space.
		AvailableSpace::Definite(available_space) => {
			let used_space: f32 = axis_tracks.iter().map(|track| track.base_size).sum();
			let free_space = available_space - used_space;
			if free_space <= 0.0 {
				0.0
			} else {
				find_size_of_fr(axis_tracks, available_space)
			}
		},
		// If ... sizing the grid container under a min-content constraint the
		// used flex fraction is zero.
		AvailableSpace::MinContent => 0.0,
		// Otherwise, if the free space is an indefinite length:
		AvailableSpace::MaxContent => {
			// The used flex fraction is the maximum of:
			let flex_fraction = f32::max(
				// For each flexible track, if the flexible track’s flex factor is
				// greater than one, the result of dividing the track’s base size by
				// its flex factor; otherwise, the track’s base size.
				axis_tracks
					.iter()
					.filter(|track| track.max_track_sizing_function.is_fr())
					.map(|track| {
						let flex_factor = track.flex_factor();
						if flex_factor > 1.0 {
							track.base_size / flex_factor
						} else {
							track.base_size
						}
					})
					.max_by(f32::total_cmp)
					.unwrap_or(0.0),
				// For each grid item that crosses a flexible track, the result of
				// finding the size of an fr using all the grid tracks that the item
				// crosses and a space to fill of the item’s max-content
				// contribution.
				items
					.iter_mut()
					.filter(|item| item.crosses_flexible_track(axis))
					.map(|item| {
						let max_content_contribution =
							item_sizer.max_content_contribution(item, axis_tracks);
						let tracks = &axis_tracks[item.track_range_excluding_lines(axis)];
						find_size_of_fr(tracks, max_content_contribution)
					})
					.max_by(f32::total_cmp)
					.unwrap_or(0.0),
			);

			// If using this flex fraction would cause the grid to be smaller than
			// the grid container’s min-width/height (or larger than the
			// grid container’s max-width/height), then redo this step,
			// treating the free space as definite and the available grid
			// space as equal to the grid container’s inner size when it’s
			// sized to its min-width/height (max-width/height).
			// (Note: min_size takes precedence over max_size)
			let hypothetical_grid_size: f32 = axis_tracks
				.iter()
				.map(|track| {
					if track.max_track_sizing_function.is_fr() {
						f32::max(track.base_size, track.flex_factor() * flex_fraction)
					} else {
						track.base_size
					}
				})
				.sum();
			let axis_min_size = axis_min_size.unwrap_or(0.0);
			let axis_max_size = axis_max_size.unwrap_or(f32::INFINITY);
			if hypothetical_grid_size < axis_min_size {
				find_size_of_fr(axis_tracks, axis_min_size)
			} else if hypothetical_grid_size > axis_max_size {
				find_size_of_fr(axis_tracks, axis_max_size)
			} else {
				flex_fraction
			}
		},
	};

	// For each flexible track, if the product of the used flex fraction and the
	// track’s flex factor is greater than the track’s base size, set its base
	// size to that product.
	for track in axis_tracks
		.iter_mut()
		.filter(|track| track.max_track_sizing_function.is_fr())
	{
		track.base_size = f32::max(track.base_size, track.flex_factor() * flex_fraction);
	}
}

/// 11.7.1. Find the Size of an fr: the largest size an fr can be without the
/// tracks exceeding `space_to_fill`.
fn find_size_of_fr(tracks: &[GridTrack], space_to_fill: f32) -> f32 {
	// Handle the trivial case where there is no space to fill
	// Do not remove as otherwise the loop below will loop infinitely
	if space_to_fill == 0.0 {
		return 0.0;
	}

	// If the product of the hypothetical fr size (computed below) and any
	// flexible track’s flex factor is less than the track’s base size, then
	// we must restart this algorithm treating all such tracks as inflexible.
	// We therefore wrap the entire algorithm in a loop, with an
	// hypothetical_fr_size of INFINITY such that the above condition can never
	// be true for the first iteration.
	let mut hypothetical_fr_size = f32::INFINITY;
	let mut previous_iter_hypothetical_fr_size;
	// Every restart of the algorithm treats at least one more flexible track as
	// inflexible, so a valid hypothetical fr size is always found within
	// `tracks.len() + 1` iterations. Non-finite values break that invariant
	// as comparisons against `NaN` are always false, so we bound the
	// iteration count to guarantee termination.
	let max_iterations = tracks.len() + 1;
	for _ in 0..max_iterations {
		// Let leftover space be the space to fill minus the base sizes of the
		// non-flexible grid tracks. Let flex factor sum be the sum of the
		// flex factors of the flexible tracks. If this value is less than
		// 1, set it to 1 instead. We compute both of these in a single loop
		// to avoid iterating over the data twice
		let mut used_space = 0.0;
		let mut naive_flex_factor_sum = 0.0;
		for track in tracks {
			// Tracks for which flex_factor * hypothetical_fr_size <
			// track.base_size are treated as inflexible
			if track.max_track_sizing_function.is_fr()
				&& track.flex_factor() * hypothetical_fr_size >= track.base_size
			{
				naive_flex_factor_sum += track.flex_factor();
			} else {
				used_space += track.base_size;
			}
		}
		let leftover_space = space_to_fill - used_space;
		let flex_factor = f32::max(naive_flex_factor_sum, 1.0);

		// Let the hypothetical fr size be the leftover space divided by the flex
		// factor sum.
		previous_iter_hypothetical_fr_size = hypothetical_fr_size;
		hypothetical_fr_size = leftover_space / flex_factor;

		// If the product of the hypothetical fr size and a flexible track’s flex
		// factor is less than the track’s base size, restart this algorithm
		// treating all such tracks as inflexible. We keep track of the
		// hypothetical_fr_size
		let hypothetical_fr_size_is_valid = tracks.iter().all(|track| {
			if track.max_track_sizing_function.is_fr() {
				let flex_factor = track.flex_factor();
				flex_factor * hypothetical_fr_size >= track.base_size
					|| flex_factor * previous_iter_hypothetical_fr_size < track.base_size
			} else {
				true
			}
		});
		if hypothetical_fr_size_is_valid {
			break;
		}
	}

	// Return the hypothetical fr size.
	hypothetical_fr_size
}

/// 11.8. Stretch auto Tracks: divides remaining positive, definite free space
/// equally among the tracks with an `auto` max track sizing function.
fn stretch_auto_tracks(
	axis_tracks: &mut [GridTrack],
	axis_min_size: Option<f32>,
	axis_available_space_for_expansion: AvailableSpace,
) {
	let num_auto_tracks = axis_tracks
		.iter()
		.filter(|track| track.max_track_sizing_function == MaxTrack::Auto)
		.count();
	if num_auto_tracks > 0 {
		let used_space: f32 = axis_tracks.iter().map(|track| track.base_size).sum();

		// If the free space is indefinite, but the grid container has a definite
		// min-width/height use that size to calculate the free space for this
		// step instead.
		let free_space = if axis_available_space_for_expansion.is_definite() {
			axis_available_space_for_expansion.compute_free_space(used_space)
		} else {
			axis_min_size.map_or(0.0, |size| size - used_space)
		};
		if free_space > 0.0 {
			let extra_space_per_auto_track = free_space / num_auto_tracks as f32;
			for track in axis_tracks
				.iter_mut()
				.filter(|track| track.max_track_sizing_function == MaxTrack::Auto)
			{
				track.base_size += extra_space_per_auto_track;
			}
		}
	}
}

/// Distributes `space_to_distribute` to the affected tracks' item-incurred
/// increases in proportion to `track_distribution_proportion`, each up to its
/// `track_limit` of its `track_affected_property` (base size or growth limit);
/// returns the space left.
fn distribute_space_up_to_limits(
	space_to_distribute: f32,
	tracks: &mut [GridTrack],
	track_is_affected: impl Fn(&GridTrack) -> bool,
	track_distribution_proportion: impl Fn(&GridTrack) -> f32,
	track_affected_property: impl Fn(&GridTrack) -> f32,
	track_limit: impl Fn(&GridTrack) -> f32,
) -> f32 {
	/// Distribution stops below this much space left, rather than at exactly
	/// zero, to avoid infinite loops from rounding errors.
	const THRESHOLD: f32 = 0.01;

	// Each iteration freezes at least one track at its limit, so the loop always
	// completes within `tracks.len() + 1` iterations. Non-finite values can
	// prevent any space from being distributed, so we bound the iteration
	// count to guarantee termination.
	let max_iterations = tracks.len() + 1;

	let mut space_to_distribute = space_to_distribute;
	for _ in 0..max_iterations {
		if space_to_distribute <= THRESHOLD {
			break;
		}
		let track_distribution_proportion_sum: f32 = tracks
			.iter()
			.filter(|track| {
				track_affected_property(track) + track.item_incurred_increase < track_limit(track)
			})
			.filter(|track| track_is_affected(track))
			.map(&track_distribution_proportion)
			.sum();

		if track_distribution_proportion_sum == 0.0 {
			break;
		}

		// Compute item-incurred increase for this iteration
		let min_increase_limit = tracks
			.iter()
			.filter(|track| {
				track_affected_property(track) + track.item_incurred_increase < track_limit(track)
			})
			.filter(|track| track_is_affected(track))
			.map(|track| {
				(track_limit(track) - track_affected_property(track) - track.item_incurred_increase)
					/ track_distribution_proportion(track)
			})
			.min_by(f32::total_cmp)
			.expect("a positive proportion sum has an affected track");
		let iteration_item_incurred_increase =
			f32::min(min_increase_limit, space_to_distribute / track_distribution_proportion_sum);

		for track in tracks.iter_mut().filter(|track| track_is_affected(track)) {
			let increase = iteration_item_incurred_increase * track_distribution_proportion(track);
			if increase > 0.0
				&& track_affected_property(track) + track.item_incurred_increase + increase
					<= track_limit(track) + THRESHOLD
			{
				track.item_incurred_increase += increase;
				space_to_distribute -= increase;
			}
		}
	}

	space_to_distribute
}
