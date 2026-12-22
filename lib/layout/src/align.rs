//! Box alignment shared by block, flex and grid layout
//! (<https://www.w3.org/TR/css-align-3/>).

use crate::style::{AlignContent, Overflow, OverflowAlignment};

/// The first baseline of a box as used to align it, given the baseline it
/// reported, its border-box height and its `overflow-y`. A scroll
/// container's baseline is clamped to its border box, and synthesized from
/// its bottom edge when it has none
/// (<https://github.com/w3c/csswg-drafts/issues/7660>).
#[inline]
pub fn child_first_baseline(
	baseline: Option<f32>,
	height: f32,
	overflow_y: Overflow,
) -> Option<f32> {
	if overflow_y.is_scroll_container() {
		Some(baseline.unwrap_or(height).min(height).max(0.0))
	} else {
		baseline
	}
}

/// The first baseline a block container takes from an in-flow child: the
/// child's own, clamped to its border box when it is a scroll container.
/// Nothing is synthesized: a child without one contributes none and the
/// search goes on to the next child (css-align-3 §9.1, as Blink does).
#[inline]
pub fn contributed_baseline(
	baseline: Option<f32>,
	height: f32,
	overflow_y: Overflow,
) -> Option<f32> {
	let clamp = overflow_y.is_scroll_container();
	baseline.map(|b| if clamp { b.min(height).max(0.0) } else { b })
}

/// The positional keyword `alignment` falls back to: distributed keywords
/// (`stretch`, `space-*`) with one item or no free space become
/// `flex-start` or `center`, and then, as they gain `safe` semantics,
/// `start` when the items overflow
/// (<https://www.w3.org/TR/css-align-3/#distribution-values>,
/// <https://github.com/w3c/csswg-drafts/issues/10154>), as does any keyword
/// whose `overflow` is `safe`. Callers resolve `normal` first (unresolved,
/// it acts as `stretch`).
pub fn apply_alignment_fallback(
	free_space: f32,
	num_items: usize,
	alignment: AlignContent,
	overflow: OverflowAlignment,
) -> AlignContent {
	debug_assert!(alignment != AlignContent::Normal, "normal resolves before content alignment");
	let mut keyword = match alignment {
		AlignContent::Normal => AlignContent::Stretch,
		keyword => keyword,
	};
	let mut safe = overflow == OverflowAlignment::Safe;
	if num_items <= 1 || free_space <= 0.0 {
		(keyword, safe) = match keyword {
			AlignContent::Stretch | AlignContent::SpaceBetween => (AlignContent::FlexStart, true),
			AlignContent::SpaceAround | AlignContent::SpaceEvenly => (AlignContent::Center, true),
			other => (other, safe),
		};
	}
	if free_space <= 0.0 && safe {
		keyword = AlignContent::Start;
	}
	keyword
}

/// The offset before an item from content alignment `alignment` (already
/// through [`apply_alignment_fallback`]) over `num_items` items sharing
/// `free_space`: before the first item when `is_first`, else between it and
/// the previous one, `gap` included (grid passes 0: its gaps are tracks).
/// `flex-start`/`flex-end` swap in a reversed flex container.
pub fn compute_alignment_offset(
	free_space: f32,
	num_items: usize,
	gap: f32,
	alignment: AlignContent,
	flex_reversed: bool,
	is_first: bool,
) -> f32 {
	if is_first {
		match alignment {
			AlignContent::Start
			| AlignContent::Normal
			| AlignContent::Stretch
			| AlignContent::SpaceBetween => 0.0,
			AlignContent::FlexStart => {
				if flex_reversed {
					free_space
				} else {
					0.0
				}
			},
			AlignContent::End => free_space,
			AlignContent::FlexEnd => {
				if flex_reversed {
					0.0
				} else {
					free_space
				}
			},
			AlignContent::Center => free_space / 2.0,
			AlignContent::SpaceAround => {
				if free_space >= 0.0 {
					(free_space / num_items as f32) / 2.0
				} else {
					free_space / 2.0
				}
			},
			AlignContent::SpaceEvenly => {
				if free_space >= 0.0 {
					free_space / (num_items + 1) as f32
				} else {
					free_space / 2.0
				}
			},
		}
	} else {
		let free_space = free_space.max(0.0);
		gap + match alignment {
			AlignContent::Start
			| AlignContent::FlexStart
			| AlignContent::End
			| AlignContent::FlexEnd
			| AlignContent::Center
			| AlignContent::Normal
			| AlignContent::Stretch => 0.0,
			AlignContent::SpaceBetween => free_space / (num_items - 1) as f32,
			AlignContent::SpaceAround => free_space / num_items as f32,
			AlignContent::SpaceEvenly => free_space / (num_items + 1) as f32,
		}
	}
}
