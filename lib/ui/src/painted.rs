//! Content an app draws itself into a node's box ([`Painted`]): a terminal
//! grid, a canvas, a chart.
//!
//! One value per node owns the content's state and answers every pass that
//! needs it: paint draws it, layout asks it for a leaf size, culling for its
//! ink and accessibility for its text. The document owns the value
//! ([`Document::set_painted`]); apps reach it typed
//! ([`Document::update_painted`], [`Document::painted`]) instead of sharing
//! it with a closure through `Rc<RefCell<…>>`.
//!
//! Storage is one `Rc<Slot<dyn Painted>>` per node: each paint is one
//! dynamic call and one `RefCell` borrow.

use std::{
	any::Any,
	cell::{Cell, Ref, RefCell, RefMut},
	rc::Rc,
};

use crate::{AccessibleText, Document, NodeId, PaintCx, gfx, layout::AvailableSpace};

/// Content an app draws itself into a node's box, installed with
/// [`Document::set_painted`]; every method but [`Painted::paint`] has a
/// default that leaves the node to CSS.
pub trait Painted: Any {
	/// Draws the content in the scene's current space (the node's transform,
	/// clip and layer applied) relative to [`PaintCx::content`], above the
	/// node's background and borders and below its children. Called on
	/// every build the node paints (not when culled or inside a reused
	/// recording); [`PaintCx::retained`] keeps costly parts across builds.
	fn paint(&mut self, cx: &mut PaintCx<'_>);

	/// The node's content-box size (width, height; CSS px) when it lays
	/// out as a leaf, given the border-box dimensions layout already knows
	/// (`None` where it asks) and the space available. Called by layout on
	/// leaf cache misses only. `None` (for every input) leaves the size to
	/// CSS: `width`/`height`, else [`Document::set_intrinsic`]. A node whose
	/// last measure answered relays out on [`Document::update_painted`].
	fn measure(
		&self,
		_doc: &Document,
		_node: NodeId,
		_known: [Option<f32>; 2],
		_avail: [AvailableSpace; 2],
	) -> Option<gfx::Size> {
		None
	}

	/// The bounds (scene space, like `border_box`) of what [`Self::paint`]
	/// draws, for culling: the node and its painting are skipped while
	/// they lie outside the clips around it. The default, the border box,
	/// suits content kept inside its box; content drawing past it returns
	/// more, and `None` paints wherever the node lies (never culled). Asked
	/// once per paint while culling applies and
	/// once per content change for its ancestors' extents.
	fn ink(
		&self,
		border_box: crate::PxRect<crate::LocalPx>,
	) -> Option<crate::PxRect<crate::LocalPx>> {
		Some(border_box)
	}

	/// Whether [`Self::paint`] draws nothing now (an effect layer between
	/// effects): such a node covers nothing, so a native view under it
	/// still shows live. `false` (the default): it may draw anywhere in
	/// its box.
	fn blank(&self) -> bool {
		false
	}

	/// The generation of the text [`Self::accessible_text`] returns,
	/// changing whenever that text would: `None` (the default) exposes the
	/// node's DOM content instead. Polled by the accessibility tree only
	/// while an assistive technology is active, at each
	/// [`Document::accessibility_pending`] and update; the text is read
	/// again only when it changed. Whether the node reports text at all is
	/// checked when it is set and on each [`Document::update_painted`].
	fn accessible_generation(&self) -> Option<u64> {
		None
	}

	/// The window of text node `node` shows assistive technologies (a
	/// read-only multi-line text box unless the author gives a role), its
	/// caret as the selection, as an edit context reports its own
	/// ([`Document::set_edit_text`]). Read only while
	/// [`Self::accessible_generation`] is `Some`.
	fn accessible_text(&self, _doc: &Document, _node: NodeId) -> AccessibleText {
		AccessibleText::default()
	}
}

/// A node's [`Painted`] with what layout learned of it.
pub struct Slot<P: ?Sized = dyn Painted> {
	/// Its last [`Painted::measure`] sized the node: changing it relays the
	/// node out.
	pub(crate) measures: Cell<bool>,
	/// The content, borrowed mutably while it paints.
	pub(crate) value:    RefCell<P>,
}

impl Document {
	/// Installs `painted` as `node`'s content (replacing any), for paint,
	/// layout, culling and assistive technologies; lays the node out and
	/// repaints it.
	pub fn set_painted<P: Painted>(&mut self, node: NodeId, painted: P) {
		if !self.contains(node) {
			return;
		}
		let slot: Rc<Slot> =
			Rc::new(Slot { measures: Cell::new(false), value: RefCell::new(painted) });
		self.a11y.painted(node, Some(&slot));
		self.nodes[node].painted = Some(slot);
		self.paint.forget_retained(node);
		self.mark_layout(node);
	}

	/// Removes `node`'s [`Painted`] content (and its retained recordings).
	pub fn clear_painted(&mut self, node: NodeId) {
		let Some(slot) = self.nodes.get_mut(node).and_then(|n| n.painted.take()) else {
			return;
		};
		self.a11y.painted(node, None);
		self.paint.forget_retained(node);
		if slot.measures.get() {
			self.mark_layout(node);
		} else {
			self.mark_paint(node);
		}
	}

	/// Makes `to` paint the very content `from` paints, one value shared by
	/// both (a `cloneNode` copy of app-drawn content), or clears `to`'s when
	/// `from` has none. Each node keeps its own retained recordings;
	/// [`Self::update_painted`] on either repaints only that node.
	pub fn share_painted(&mut self, from: NodeId, to: NodeId) {
		if !self.contains(to) {
			return;
		}
		let Some(slot) = self.nodes.get(from).and_then(|n| n.painted.clone()) else {
			self.clear_painted(to);
			return;
		};
		self.a11y.painted(to, Some(&slot));
		self.nodes[to].painted = Some(slot);
		self.paint.forget_retained(to);
		self.mark_layout(to);
	}

	/// Runs `f` on `node`'s content when it is a `P`, then repaints the node
	/// (and lays it out when its [`Painted::measure`] sized it); `None` when
	/// it has no `P` or the content is borrowed (painting).
	pub fn update_painted<P: Painted, R>(
		&mut self,
		node: NodeId,
		f: impl FnOnce(&mut P) -> R,
	) -> Option<R> {
		let slot = Rc::clone(self.nodes.get(node)?.painted.as_ref()?);
		let out = {
			let mut value = slot.value.try_borrow_mut().ok()?;
			let any: &mut dyn Any = &mut *value;
			f(any.downcast_mut::<P>()?)
		};
		if slot.measures.get() {
			self.mark_layout(node);
		} else {
			self.mark_paint(node);
		}
		self.a11y.painted_updated(node, &slot);
		Some(out)
	}

	/// `node`'s content when it is a `P`; `None` otherwise or while it is
	/// borrowed mutably (painting, [`Self::painted_mut`]).
	pub fn painted<P: Painted>(&self, node: NodeId) -> Option<Ref<'_, P>> {
		let slot = self.nodes[node].painted.as_deref()?;
		let value = slot.value.try_borrow().ok()?;
		Ref::filter_map(value, |v| {
			let any: &dyn Any = v;
			any.downcast_ref::<P>()
		})
		.ok()
	}

	/// `node`'s content when it is a `P`, mutably, marking nothing: for state
	/// a painter keeps for itself and for updates whose caller repaints
	/// ([`Self::mark_paint`]) only when what shows changed. A painter may
	/// reach another node's content through it while painting; `None` while
	/// that content is borrowed (its own, while it paints).
	pub fn painted_mut<P: Painted>(&self, node: NodeId) -> Option<RefMut<'_, P>> {
		let slot = self.nodes[node].painted.as_deref()?;
		let value = slot.value.try_borrow_mut().ok()?;
		RefMut::filter_map(value, |v| {
			let any: &mut dyn Any = v;
			any.downcast_mut::<P>()
		})
		.ok()
	}
}
