//! Nested stacks in a transcript lay their children out only near the
//! viewport.
//!
//! A child stacked vertically below `main` ([`stacks`]: in a `col`, or in
//! the body of a `section`, `card` or framed `tool`; not one of `main`'s
//! own blocks, the items of its virtual container) is a
//! `content-visibility: auto` box: while far from its clip viewport its
//! contents are skipped and it stands in at its last laid-out height, else
//! at an estimate from its content rows ([`view::content_rows`]). A column
//! of thousands of rows so costs the layout of the few on screen, and a
//! preview-clamped tool body (its own clip viewport) the layout of the
//! children its clamp shows, with every child mounted in order. A `row`'s
//! children stay laid out: skipped, they would lose their widths and a
//! wrapping row its lines.

use aiden_term::{Kind, Node};
use aiden_ui::{
	InlineStyle,
	css::{Keyword, Length, Property, Value},
};

use crate::{
	props::Props,
	view::{self, Cx},
};

/// Adds to `style` (node `node`'s inline style) the skipping of its
/// contents while far from view, when its parent below `main` stacks it
/// ([`stacks`]): `content-visibility: auto` with its content rows as the
/// intrinsic height until laid out.
pub fn skippable(cx: &Cx<'_>, node: &Node, style: InlineStyle) -> InlineStyle {
	// A hover card floats in the layer, in view whenever it is drawn.
	if node.is_card() {
		return style;
	}
	let doc = cx.doc();
	let Some(parent) = node
		.parent()
		.filter(|&p| p != "main")
		.and_then(|p| doc.get(p))
	else {
		return style;
	};
	if !stacks(parent, node.id()) {
		return style;
	}
	let mut at = parent.parent();
	while let Some(id) = at.filter(|&id| id != "main") {
		at = doc.get(id).and_then(Node::parent);
	}
	if at.is_none() {
		return style;
	}
	let main = cx.st.regions[0];
	let cols = cx.cols(cx.ui.node(main).layout().width);
	let px = cx
		.st
		.css(view::content_rows(doc, node, cols).max(1.0) * cx.st.text_line());
	style
		.with(Property::ContentVisibility, Keyword::Auto)
		.with(Property::ContainIntrinsicHeight, remembered_height(px))
}

/// `auto <estimate>px`: keep the measured height once laid out.
pub(crate) const fn remembered_height(estimate: f32) -> Value {
	Value::Remembered(Some(Length::Px(estimate)))
}

/// Whether `parent` lays its child `child` out in a single vertical stack
/// (a block column the sheets keep at full width), so skipping the child's
/// contents keeps its place: a `col`'s children; a `section`'s or `card`'s
/// body children (`.sf-section-body`, `.sf-card-body`), not the `head`
/// child drawn in the head row; a framed `tool`'s body children
/// (`.sf-tool-body`), where omp puts tool output. An inline tool's body is
/// a wrapping row of pills in the reader sheet, and a `row` or any other
/// kind places its children otherwise.
fn stacks(parent: &Node, child: &str) -> bool {
	let p = Props(parent.props());
	match parent.kind() {
		Kind::Col => true,
		Kind::Section | Kind::Card => p.str("head") != Some(child),
		Kind::Tool => p.str("frame") != Some("inline"),
		_ => false,
	}
}
