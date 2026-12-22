//! Where floating chrome goes: beside an anchor (the caret, a selection, a
//! block) and always inside the visible pane.
//!
//! The pane bounds account for overlay scrollbars.

use aiden_ui::{Document, NodeId, gfx::Rect};

/// The pane chrome stays inside: scroller `scroller`'s viewport rect less
/// the strips its overlay scrollbars take (the reach where the pointer
/// grabs them), so no popover covers a scrollbar.
pub(in crate::markdown) fn pane(doc: &Document, scroller: NodeId) -> Rect {
	let mut r = doc.rect_now(scroller).raw();
	let aiden_ui::gfx::Size { w: cw, h: ch } = doc.client_size(scroller);
	let aiden_ui::gfx::Size { w: sw, h: sh } = doc.scroll_size(scroller);
	let reach = doc.scrollbar_reach();
	if sh > ch + 0.5 {
		r.w = (r.w - reach).max(0.0);
	}
	if sw > cw + 0.5 {
		r.h = (r.h - reach).max(0.0);
	}
	r
}
