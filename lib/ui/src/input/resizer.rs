//! Resizers: the grip a box whose `resize` takes shows in the bottom-right
//! corner of its padding box ([`crate::paint::scrollbar::Resizer`]). A
//! primary press there resizes the box instead of reaching the page: as the
//! pointer moves, the box's inline `width` and `height` (along the axes it
//! resizes) follow so its corner stays under the pointer, as in Chrome.
//! Neither goes below the box's padding and border plus the grip, which
//! stays in reach; `min-*` and `max-*` sizes apply as usual.

use super::{Cursor, Drag};
use crate::{
	Document, NodeId,
	css::{Keyword, Property},
	gfx,
	paint::{
		scrollbar::{Resizer, resizer_local},
		to_local,
	},
};

/// The resizer under viewport point `pos`: of the innermost box around
/// `hit` whose resizer holds the point, with the point in the box's local
/// coordinates.
pub(super) fn at(
	doc: &Document,
	hit: Option<NodeId>,
	pos: gfx::Vec2,
) -> Option<(NodeId, Resizer, gfx::Vec2)> {
	doc.inclusive_ancestors(hit?).find_map(|node| {
		let resizer = resizer_local(doc, node)?;
		let local = to_local(doc, node, pos.x, pos.y)?;
		resizer
			.hit
			.contains(local)
			.then_some((node, resizer, local))
	})
}

/// A primary press on the resizer of `node` at `local` (its border-box
/// coordinates): the drag that resizes it.
pub(super) fn press(doc: &Document, node: NodeId, resizer: Resizer, local: gfx::Vec2) -> Drag {
	let l = &doc.node(node).layout;
	tracing::debug!(id = ?node, axes = ?resizer.axes, "resize started");
	Drag::Resize { node, axes: resizer.axes, grab: local - gfx::Vec2::new(l.width, l.height) }
}

/// The pointer moved to viewport `pos` while resizing `node` along `axes`,
/// held `grab` from its bottom-right border corner: sets its inline `width`
/// and `height` so the corner follows.
pub(super) fn moved(
	doc: &mut Document,
	node: NodeId,
	axes: [bool; 2],
	grab: gfx::Vec2,
	pos: gfx::Vec2,
) {
	let _span = tracing::trace_span!("resize_drag", id = ?node).entered();
	if !doc.contains(node) {
		return;
	}
	let Some(local) = to_local(doc, node, pos.x, pos.y) else {
		return;
	};
	let n = doc.node(node);
	let l = &n.layout;
	let style = &n.style.computed;
	// Layout is in window px; a px length in the style is the box's own.
	let zoom = style.zoom();
	let border_box = style.is(Property::BoxSizing, Keyword::BorderBox);
	let edges =
		[l.padding.horizontal() + l.border.horizontal(), l.padding.vertical() + l.border.vertical()];
	let least = doc.host.scrollbars.grab;
	let corner = local - grab;
	let sizes = [0, 1].map(|axis| {
		axes[axis].then(|| {
			let outer = corner[axis].max(edges[axis] + least);
			let used = if border_box {
				outer
			} else {
				outer - edges[axis]
			};
			used / zoom
		})
	});
	let mut inline = doc.style(node);
	for (property, size) in [Property::Width, Property::Height].into_iter().zip(sizes) {
		if let Some(size) = size {
			inline.set(property, size);
		}
	}
}

/// The cursor over (and while dragging) a resizer of `axes`.
pub(super) const fn cursor(axes: [bool; 2]) -> Cursor {
	match axes {
		[true, false] => Cursor::EwResize,
		[false, true] => Cursor::NsResize,
		_ => Cursor::NwseResize,
	}
}
