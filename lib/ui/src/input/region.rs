//! The window's input region ([`Document::set_input_region`]): the elements
//! a window takes pointer input over, letting it pass through to the
//! windows below elsewhere (a desktop pet over the desktop).

use crate::{Document, NodeId, gfx, paint};

impl Document {
	/// Makes the window take pointer input only over the border boxes of
	/// `nodes` (through transforms, rounded corners included), or over all
	/// of it (`None`, the default). The window runtime applies it after
	/// every event and frame: as the window's input region where the
	/// system has one (Linux: each box's bounding rect), else by letting
	/// clicks through while the cursor is off every box (macOS, Windows).
	pub fn set_input_region(&mut self, nodes: Option<Vec<NodeId>>) {
		self.input.input_region = nodes;
	}

	/// The elements of the input region ([`Self::set_input_region`]);
	/// `None` while the window takes input everywhere.
	pub fn input_region(&self) -> Option<&[NodeId]> {
		self.input.input_region.as_deref()
	}

	/// Pushes the viewport rects (CSS px) bounding the input region's
	/// laid-out boxes through transforms onto `out`; `false` (nothing
	/// pushed) while the window takes input everywhere. Reads the last
	/// layout.
	pub fn input_region_rects(&self, out: &mut Vec<gfx::Rect>) -> bool {
		let Some(nodes) = self.input_region() else {
			return false;
		};
		out.extend(
			nodes
				.iter()
				.filter(|&&node| self.contains(node) && self.node(node).layout.has_box)
				.map(|&node| paint::client_rect(self, node))
				.filter(|r| r.w > 0.0 && r.h > 0.0),
		);
		true
	}

	/// Whether viewport point `(x, y)` is in the input region: inside the
	/// border box (rounded corners and transforms included) of one of its
	/// laid-out elements, or anywhere while it is `None`. Reads the last
	/// layout.
	pub fn in_input_region(&self, x: f32, y: f32) -> bool {
		let Some(nodes) = self.input_region() else {
			return true;
		};
		nodes.iter().any(|&node| {
			if !self.contains(node) || !self.is_attached(node) {
				return false;
			}
			let n = self.node(node);
			if !n.layout.has_box {
				return false;
			}
			let Some(local) = paint::to_local(self, node, x, y) else {
				return false;
			};
			let (w, h) = (n.layout.width, n.layout.height);
			let border = gfx::Rect::new(0.0, 0.0, w, h);
			paint::contains_rounded(&border, &paint::radii(&n.style.computed, w, h), local.x, local.y)
		})
	}
}
