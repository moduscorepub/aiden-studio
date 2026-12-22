//! Uniform virtual rows and cached row renderers.
//!
//! Strides passed to the engine are window pixels: sheet row height times zoom.
//! A cached row's CSS height is converted back to local pixels using the
//! scroller's zoom.

use std::{convert::Infallible, ops::Range};

use aiden_ui::{
	Document, InlineStyle, Items, NodeId, RetainedComponent, ScrollBlock, Sheet, Tag, css::Property,
	sheet,
};

/// The `data-component` identity of a [`Rows`] virtual row container.
pub const ROWS_HOST: &str = "rows";

/// The [`Rows`] component sheet (`:host`/`::part`).
pub const ROWS_SHEET: Sheet = sheet!("kit-rows.css", "../../styles/rows.css");

/// Props for mounting a uniform virtual [`Rows`] container.
#[derive(Clone, Copy, Debug)]
pub struct RowsProps<'a> {
	/// Number of rows.
	pub len:    usize,
	/// Row height in window pixels (sheet height times zoom).
	pub stride: f32,
	/// CSS class for the rows container.
	pub class:  &'a str,
}

/// Retained component host for virtual rows ([`container`], [`VirtualList`]).
pub struct Rows;

impl RetainedComponent for Rows {
	type Action = Infallible;
	type Props<'a> = RowsProps<'a>;
	type State = RowsPropsState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some((ROWS_HOST, &ROWS_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: RowsProps<'_>) -> (NodeId, RowsPropsState) {
		let rows = doc.create(Tag::Div);
		if !props.class.is_empty() {
			doc.add_class(rows, props.class);
		}
		doc.set_style(rows, "position:relative;flex:none;width:100%");
		doc.append(parent, rows);
		doc.set_uniform_items(rows, aiden_ui::ItemSelection::Widget, props.len, props.stride);
		(rows, RowsPropsState { stride: props.stride })
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut RowsPropsState, props: RowsProps<'_>) {
		state.stride = props.stride;
		doc.set_uniform_items(root, aiden_ui::ItemSelection::Widget, props.len, props.stride);
	}
}

/// Stored stride on a retained [`Rows`] node.
#[derive(Clone, Copy, Debug)]
pub struct RowsPropsState {
	stride: f32,
}

/// Appends a virtual container using the sheet's `rows` class.
pub fn container(doc: &mut Document, scroller: NodeId, len: usize, stride: f32) -> NodeId {
	doc.mount_component::<Rows>(scroller, RowsProps { len, stride, class: "rows" })
}

/// Creates a detached row with the caller's class for an engine mount callback.
pub fn row(doc: &mut Document, class: &str) -> NodeId {
	let node = doc.create(Tag::Div);
	doc.add_class(node, class);
	doc.set_attr(node, "part", "row");
	node
}

/// Returns the last laid out range intersecting the scroller viewport.
pub fn visible(ui: &Document, rows: NodeId, scroller: NodeId) -> Range<usize> {
	let top = ui.node(scroller).scroll[1] - ui.offset_in(rows, scroller)[1];
	let bottom = top + ui.client_size(scroller).h;
	match (ui.item_at(rows, top), ui.item_at(rows, (bottom - 0.5).max(top))) {
		(Some(first), Some(last)) => first..last + 1,
		_ => 0..0,
	}
}

/// Rendering cache lives with the row, not in an app-owned parallel slot array.
struct Cache<S>(Option<S>);
/// Updates a cached row to show an item.
pub type Fill<S> = fn(&mut Document, NodeId, &mut S, usize);

/// Refills an existing slot, leaving its renderer available for later patches.
fn refill_slot<S: 'static>(doc: &mut Document, node: NodeId, index: usize, fill: Fill<S>) -> bool {
	let Some(mut slot) = doc.state_mut::<Cache<S>>(node).and_then(|s| s.0.take()) else {
		return false;
	};
	fill(doc, node, &mut slot, index);
	if let Some(s) = doc.state_mut::<Cache<S>>(node) {
		s.0 = Some(slot);
	}
	true
}

/// A virtual list handle. Row state and measurement lifetime belong to its
/// document.
#[derive(Clone, Copy)]
pub struct VirtualList {
	/// The virtual container.
	pub el: NodeId,
	stride: f32,
}

impl VirtualList {
	/// Appends a cached list; `stride` is in window pixels, including zoom.
	pub fn mount<S: 'static>(
		doc: &mut Document,
		scroller: NodeId,
		stride: f32,
		class: &str,
		row_class: &str,
		create: impl Fn(&mut Document, NodeId) -> S + 'static,
		fill: Fill<S>,
	) -> Self {
		let el = doc.mount_component::<Rows>(scroller, RowsProps { len: 0, stride, class });
		let height = doc.zoom_of(scroller).at_least(f32::EPSILON).local(stride);
		let row_class = row_class.to_owned();
		doc.set_item_overscan(el, 2);
		doc.set_rebinding_items(
			el,
			Items {
				mount:   Box::new(move |doc, i| {
					let node = row(doc, &row_class);
					doc.set_style(node, InlineStyle::from("flex:none").with(Property::Height, height));
					let mut slot = create(doc, node);
					fill(doc, node, &mut slot, i);
					doc.set_state(node, Cache(Some(slot)));
					node
				}),
				unmount: Box::new(|doc, _, node| doc.remove(node)),
			},
			move |doc, i, node| refill_slot(doc, node, i, fill),
		);
		Self { el, stride }
	}

	/// Updates the item count for the next settle.
	pub fn set_len(&self, ui: &mut Document, len: usize) {
		ui.set_uniform_items(self.el, aiden_ui::ItemSelection::Widget, len, self.stride);
	}

	/// Returns the index containing a mounted node.
	pub fn row_at(&self, ui: &Document, node: NodeId) -> Option<usize> {
		ui.item_index(self.el, node)
	}

	/// Returns the mounted node for an item, if any.
	pub fn node(&self, ui: &Document, i: usize) -> Option<NodeId> {
		ui.item_element(self.el, i)
	}

	/// Reveals an item in the nearest scroller.
	pub fn reveal(&self, ui: &mut Document, i: usize, block: ScrollBlock) {
		ui.reveal_item(self.el, i, block);
	}

	/// Keeps an item mounted outside the viewport.
	pub fn pin(&self, ui: &mut Document, i: Option<usize>) {
		ui.pin_item(self.el, i);
	}

	/// Returns the number of rows that fit in the viewport.
	pub fn page(&self, ui: &Document, scroller: NodeId) -> usize {
		(ui.client_size(scroller).h / self.stride).ceil() as usize
	}

	/// Refills each mounted row after the data changes.
	pub fn refill<S: 'static>(self, doc: &mut Document, fill: Fill<S>) {
		for at in 0..doc.children(self.el).len() {
			let Some(&node) = doc.children(self.el).get(at) else {
				break;
			};
			let Some(i) = doc.item_index(self.el, node) else {
				continue;
			};
			refill_slot(doc, node, i, fill);
		}
	}
}
