//! Scrollable overflow (<https://www.w3.org/TR/css-overflow-3/#scrollable>)
//! a child adds to its parent's.

use crate::{
	geometry::{Point, Rect, Size},
	style::Overflow,
};

/// The rectangle a child adds to its parent's scrollable overflow: its
/// border box at `location` (from the parent's scroll origin), grown by its
/// own `scrollable_overflow` in each axis its `overflow` lets content
/// escape (`visible`, outside a scroll container; a scroll container adds
/// its border box only). Empty for an empty box, and inside a scroll
/// container (`parent_scrolls`) for one wholly before the scroll origin,
/// which scrolling can never reach.
#[inline]
pub fn contribution(
	location: Point<f32>,
	size: Size<f32>,
	scrollable_overflow: Rect<f32>,
	overflow: Point<Overflow>,
	parent_scrolls: bool,
) -> Rect<f32> {
	let scroll = overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
	let escapes = Point {
		x: !scroll && overflow.x == Overflow::Visible,
		y: !scroll && overflow.y == Overflow::Visible,
	};
	let end = Size {
		width:  if escapes.x {
			size.width.max(scrollable_overflow.right)
		} else {
			size.width
		},
		height: if escapes.y {
			size.height.max(scrollable_overflow.bottom)
		} else {
			size.height
		},
	};
	if end.width <= 0.0 || end.height <= 0.0 {
		return Rect::ZERO;
	}
	let start = Point {
		x: if escapes.x {
			scrollable_overflow.left.min(0.0)
		} else {
			0.0
		},
		y: if escapes.y {
			scrollable_overflow.top.min(0.0)
		} else {
			0.0
		},
	};
	let rect = Rect {
		left:   location.x + start.x,
		right:  location.x + end.width,
		top:    location.y + start.y,
		bottom: location.y + end.height,
	};
	if parent_scrolls && (rect.right <= 0.0 || rect.bottom <= 0.0) {
		Rect::ZERO
	} else {
		rect
	}
}
