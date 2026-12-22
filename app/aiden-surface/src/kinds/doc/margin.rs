//! The margin's geometry, apart from the DOM: where a comment's quote is
//! in the text ([`anchor`]) and where each card sits ([`stack`]).

use std::ops::Range;

use crate::kinds::editor::utf16_to_byte;

/// The byte range of `quote` in `text`: at UTF-16 offset `at` when the text
/// holds the quote there, else its first occurrence; `None` when the text
/// no longer holds it (an orphaned comment) or the quote is empty.
pub fn anchor(text: &str, quote: &str, at: Option<usize>) -> Option<Range<usize>> {
	if quote.is_empty() {
		return None;
	}
	if let Some(at) = at {
		let b = utf16_to_byte(text, at);
		if text[b..].starts_with(quote) {
			return Some(b..b + quote.len());
		}
	}
	text.find(quote).map(|b| b..b + quote.len())
}

/// The tops (px) of cards whose anchors' tops are `anchors` (ascending)
/// and whose heights are `heights`, so none overlaps the next and `gap`
/// px part them: each card sits at its anchor unless the one before pushes
/// it down. Card `active` keeps its anchor: those after it shift down,
/// those before it up, and only when the first would go above 0 do they
/// all move down again from there.
pub fn stack(anchors: &[f32], heights: &[f32], active: Option<usize>, gap: f32) -> Vec<f32> {
	debug_assert_eq!(anchors.len(), heights.len(), "one height per card");
	let mut top = anchors.to_vec();
	let down = |top: &mut [f32], from: usize| {
		for i in from.max(1)..top.len() {
			top[i] = top[i].max(top[i - 1] + heights[i - 1] + gap);
		}
	};
	let Some(active) = active.filter(|&a| a < top.len()) else {
		if let Some(first) = top.first_mut() {
			*first = first.max(0.0);
		}
		down(&mut top, 1);
		return top;
	};
	down(&mut top, active + 1);
	for i in (0..active).rev() {
		top[i] = top[i].min(top[i + 1] - gap - heights[i]);
	}
	if top.first().is_some_and(|&t| t < 0.0) {
		top[0] = 0.0;
		down(&mut top, 1);
	}
	top
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn anchor_prefers_at_then_first_occurrence() {
		let text = "one two one";
		assert_eq!(anchor(text, "one", Some(8)), Some(8..11));
		// `at` no longer holds the quote: its first occurrence.
		assert_eq!(anchor(text, "one", Some(4)), Some(0..3));
		assert_eq!(anchor(text, "three", Some(0)), None);
		assert_eq!(anchor(text, "", Some(0)), None);
	}

	#[test]
	fn anchor_reads_utf16_offsets() {
		// `é` is one UTF-16 unit and two bytes; `😀` two units, four bytes.
		let text = "é😀 note";
		assert_eq!(anchor(text, "note", Some(4)), Some(7..11));
	}

	#[test]
	fn stack_pushes_cards_down_without_an_active_one() {
		let tops = stack(&[0.0, 10.0, 100.0], &[40.0, 40.0, 40.0], None, 8.0);
		assert_eq!(tops, vec![0.0, 48.0, 100.0]);
	}

	#[test]
	fn stack_keeps_the_active_card_on_its_line() {
		let tops = stack(&[50.0, 60.0, 70.0], &[30.0, 30.0, 30.0], Some(1), 8.0);
		assert_eq!(tops, vec![22.0, 60.0, 98.0]);
	}

	#[test]
	fn stack_moves_everything_down_when_the_first_card_would_leave_the_top() {
		let tops = stack(&[0.0, 10.0], &[30.0, 30.0], Some(1), 8.0);
		assert_eq!(tops, vec![0.0, 38.0]);
	}
}
