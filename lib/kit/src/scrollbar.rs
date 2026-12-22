//! Geometry of the overlay scrollbar and the selection auto-scroll: pure
//! functions scrolling views (terminal grids, file blocks) use.
//!
//! The track runs the view's height; the thumb's length is the viewport's
//! share of the content (never shorter than [`MIN_THUMB`]) and its top
//! sits in proportion to the scroll offset. Content sizes are `f64` in any
//! one unit (lines, px), so a million-line file keeps sub-row precision.
//! Views anchored to their end (a terminal's live screen) use the
//! `*_back` forms, which measure the position back from the end.

/// Shortest thumb (px), so it stays grabbable over long content.
pub const MIN_THUMB: f32 = 28.0;

/// The thumb's (top, length) in a `track` px track for a `view` tall
/// viewport over `total` of content scrolled `offset` from its top; `None`
/// when it all fits.
#[must_use]
pub fn thumb(track: f32, view: f64, total: f64, offset: f64) -> Option<(f32, f32)> {
	let scrollable = total - view;
	if scrollable <= 0.0 || view <= 0.0 || track <= 0.0 {
		return None;
	}
	let track = f64::from(track);
	let len = (track * view / total).max(f64::from(MIN_THUMB)).min(track);
	let at = (offset / scrollable).clamp(0.0, 1.0);
	Some((px((track - len) * at), px(len)))
}

/// [`thumb`] for a view `back` short of its content's end.
#[must_use]
pub fn thumb_back(track: f32, view: f64, total: f64, back: f64) -> Option<(f32, f32)> {
	thumb(track, view, total, total - view - back)
}

/// The scroll offset from the content's top (in [`thumb`]'s unit) the
/// thumb's top at `top` in a `track` px track with a `len` px thumb puts
/// the view at, over `scrollable` of travel.
#[must_use]
pub fn offset_at(track: f32, len: f32, top: f32, scrollable: f64) -> f64 {
	let travel = f64::from(track) - f64::from(len);
	if travel <= 0.0 {
		return scrollable.max(0.0);
	}
	(f64::from(top) / travel).clamp(0.0, 1.0) * scrollable
}

/// How far short of the content's end [`offset_at`]'s thumb position puts
/// the view.
#[must_use]
pub fn back_at(track: f32, len: f32, top: f32, scrollable: f64) -> f64 {
	scrollable - offset_at(track, len, top, scrollable)
}

/// Lines one auto-scroll tick moves for a drag `beyond` px past an edge.
///
/// With `row` px rows: one line just past the view's top or bottom edge,
/// faster the further the pointer goes, at most eight.
#[must_use]
pub fn auto_lines(beyond: f32, row: f32) -> usize {
	if beyond <= 0.0 || row <= 0.0 {
		return 0;
	}
	whole((beyond / row).floor() + 1.0).min(8)
}

/// A track-sized length as a px float.
#[expect(clippy::cast_possible_truncation, reason = "track-sized values")]
const fn px(v: f64) -> f32 {
	v as f32
}

/// A non-negative float rounded to a line count.
#[expect(
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss,
	reason = "clamped non-negative, rounded"
)]
const fn whole(v: f32) -> usize {
	v.max(0.0).round() as usize
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn thumb_is_the_viewport_share_and_sits_at_the_bottom_when_live() {
		// 25 rows over 75 lines of history: a quarter of a 400 px track.
		assert_eq!(thumb_back(400.0, 25.0, 100.0, 0.0), Some((300.0, 100.0)));
		assert_eq!(thumb_back(400.0, 25.0, 100.0, 75.0), Some((0.0, 100.0)));
		assert_eq!(thumb_back(400.0, 25.0, 100.0, 30.0), Some((180.0, 100.0)));
		// Past the end clamps to the top; content that fits has no thumb.
		assert_eq!(thumb_back(400.0, 25.0, 100.0, 500.0), Some((0.0, 100.0)));
		assert_eq!(thumb_back(400.0, 25.0, 25.0, 0.0), None);
		assert_eq!(thumb_back(400.0, 400.0, 300.0, 0.0), None);
		// Huge content keeps a grabbable thumb.
		assert_eq!(thumb(400.0, 25.0, 200_025.0, 0.0).map(|(_, len)| len), Some(MIN_THUMB));
	}

	#[test]
	fn offset_from_the_top_is_precise_over_a_million_lines() {
		let total = 1_000_000.0;
		let (top, len) = thumb(800.0, 50.0, total, 499_975.0).expect("thumb");
		assert!((top - (800.0 - MIN_THUMB) / 2.0).abs() < 1e-3);
		let back = offset_at(800.0, len, top, total - 50.0);
		assert!((back - 499_975.0).abs() < 2.0, "{back}");
	}

	#[test]
	fn dragging_the_thumb_maps_back_to_the_position() {
		for back in [0.0, 1.0, 30.0, 74.0, 75.0] {
			let (top, len) = thumb_back(400.0, 25.0, 100.0, back).expect("thumb");
			assert!((back_at(400.0, len, top, 75.0) - back).abs() < 1e-3, "{back}");
		}
		// Dragged past either end.
		assert_eq!(back_at(400.0, 100.0, -40.0, 75.0), 75.0);
		assert_eq!(back_at(400.0, 100.0, 900.0, 75.0), 0.0);
		assert_eq!(back_at(100.0, 100.0, 0.0, 75.0), 0.0);
	}

	#[test]
	fn auto_scroll_speeds_up_with_distance() {
		assert_eq!(auto_lines(0.0, 16.0), 0);
		assert_eq!(auto_lines(3.0, 16.0), 1);
		assert_eq!(auto_lines(40.0, 16.0), 3);
		assert_eq!(auto_lines(4000.0, 16.0), 8);
	}
}
