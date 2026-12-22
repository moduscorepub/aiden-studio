//! The grid's temporary ink while a large jump binds across refreshes. The
//! rowgroup paints below its children; the item engine is the sole source of
//! truth about which positions are real, even when a new jump interrupts one.

use std::ops::Range;

use aiden_ui::{Document, NodeId, PaintCx, Painted, VarColor, css::Property, gfx};

/// The same three bar widths are used by an individual unloaded cell.
pub(super) const WIDTHS: [f32; 3] = [0.38, 0.56, 0.72];

/// Visit just the unmounted runs in the visible goal, splitting around any
/// pinned or parked row. A complete window takes two range reads, no walk.
pub(super) fn gaps(doc: &Document, items: NodeId, mut visit: impl FnMut(Range<usize>)) {
	let goal = doc.visible_items(items);
	let ready = doc.mounted_items(items);
	for range in [goal.start..goal.end.min(ready.start), goal.start.max(ready.end)..goal.end] {
		let mut start = range.start;
		for i in range.clone() {
			if doc.item_element(items, i).is_some() {
				if start < i {
					visit(start..i);
				}
				start = i + 1;
			}
		}
		if start < range.end {
			visit(start..range.end);
		}
	}
}

/// Read column boxes from the retained header ring, not a copy of every
/// model column. No geometry to refresh on a resize, zoom, drag or remap.
pub(super) struct PendingRows {
	root:     NodeId,
	scroller: NodeId,
	head:     NodeId,
	heads:    NodeId,
	frozen:   NodeId,
	corner:   NodeId,
	line:     VarColor,
	tops:     Vec<f32>,
}

impl PendingRows {
	pub(super) fn new(
		root: NodeId,
		scroller: NodeId,
		head: NodeId,
		heads: NodeId,
		frozen: NodeId,
		corner: NodeId,
	) -> Self {
		Self {
			root,
			scroller,
			head,
			heads,
			frozen,
			corner,
			line: VarColor::default(),
			tops: Vec::new(),
		}
	}

	fn gap(&mut self, cx: &mut PaintCx<'_>, rows: Range<usize>) {
		let doc = cx.doc;
		let z = cx.style.zoom();
		let scroll = doc.node(self.scroller).scroll;
		let viewport = doc.client_size(self.scroller);
		let left = cx.origin.x + scroll.x;
		// The group's origin is just under the header. Scrolled rows can
		// lie behind its sticky copy; don't record bars completely under it.
		let first = rows
			.start
			.max(doc.item_at(cx.node, scroll.y).unwrap_or(rows.start));
		if first >= rows.end {
			return;
		}
		let stride = doc.item_extent(cx.node, first).px;
		self.tops.clear();
		self
			.tops
			.extend((first..rows.end).map(|row| cx.origin.y + doc.item_top(cx.node, row)));
		let top = self.tops[0];
		let height = self.tops[self.tops.len() - 1] + stride - top;
		let bar: gfx::Paint = cx.style.color(Property::Fill).into();
		self.line.sync(cx.style, "--l1");
		let line = self.line.color().map(gfx::Paint::from);
		let number = doc.node(self.corner).layout();
		if number.has_box && number.width > 0.0 {
			let bg = doc
				.node(self.head)
				.style()
				.computed
				.color(Property::BackgroundColor);
			cx.scene.fill(
				gfx::Rect::new(left, top, number.width, height),
				gfx::Radii::ZERO,
				&bg.into(),
			);
		}
		if let Some(line) = &line {
			for &y in &self.tops {
				cx.scene.fill(
					gfx::Rect::new(left, y + stride - z, viewport.w, z),
					gfx::Radii::ZERO,
					line,
				);
			}
		}
		let bar_h = 8.0 * z;
		let dy = if doc.has_class(self.root, "wrap") {
			5.0 * z
		} else {
			(stride - bar_h) * 0.5
		};
		let pad = 8.0 * z;
		let sticky = doc.node(self.frozen).layout().width;
		for (header, origin, lo, hi) in [
			(self.frozen, left, left, left + sticky.min(viewport.w)),
			(self.heads, cx.origin.x, left + sticky, left + viewport.w),
		] {
			if hi <= lo {
				continue;
			}
			// The first scrolling column can be partly behind the sticky edge.
			cx.scene
				.push_clip(gfx::Rect::new(lo, top, hi - lo, height), gfx::Radii::ZERO);
			for &node in doc.children(header) {
				let cell = doc.node(node).layout();
				let x = origin + cell.x;
				if !cell.has_box || cell.width <= pad * 2.0 || x >= hi || x + cell.width <= lo {
					continue;
				}
				if let Some(line) = &line {
					cx.scene.fill(
						gfx::Rect::new(x + cell.width - z, top, z, height),
						gfx::Radii::ZERO,
						line,
					);
				}
				for (i, &y) in self.tops.iter().enumerate() {
					let w = (cell.width - 2.0 * pad) * WIDTHS[(first + i) % WIDTHS.len()];
					let x = if node == self.corner {
						x + cell.width - pad - w
					} else {
						x + pad
					};
					let rect = gfx::Rect::new(x, y + dy, w, bar_h);
					cx.scene
						.fill(rect, gfx::Radii::all(bar_h * 0.5).clamped(&rect), &bar);
				}
			}
			cx.scene.pop_clip();
		}
	}
}

impl Painted for PendingRows {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		gaps(cx.doc, cx.node, |rows| self.gap(cx, rows));
	}
}
