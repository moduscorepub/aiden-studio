//! Button groups (`docs/src/elements/input.md`): `buttons`, a row of `button`
//! children drawn as one control.
//!
//! DOM: `div.sf.sf-buttons[data-variant=joined|split|toolbar]
//! [data-size=md|sm](role=group|toolbar, aria-label) > button.sf-button…`.
//! The children are ordinary `button` nodes (their clicks, tooltips, `on`,
//! `busy` and `disabled` are theirs); the group only restyles them from its
//! sheet: `joined` puts one ring around all with hairline dividers, `split`
//! is an action and its menu part (a primary pair shares one gradient),
//! `toolbar` is a soft well of bare 26px icon buttons. The group's `size`
//! wins over the children's.

use aiden_term::Node;

use crate::{
	props::Props,
	view::{Cx, Mounted, Pass},
};

/// Builds or patches a `buttons` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, _pass: Pass) {
	let p = Props(node.props());
	let variant = match p.str("variant") {
		Some("split") => "split",
		Some("toolbar") => "toolbar",
		_ => "joined",
	};
	let size = if p.str("size") == Some("sm") {
		"sm"
	} else {
		"md"
	};
	let ui = &mut *cx.ui;
	ui.set_attr(m.el, "data-variant", variant);
	ui.set_attr(m.el, "data-size", size);
	ui.set_attr(
		m.el,
		"role",
		if variant == "toolbar" {
			"toolbar"
		} else {
			"group"
		},
	);
	match p.str("label") {
		Some(label) if !label.is_empty() => ui.set_attr(m.el, "aria-label", label.to_owned()),
		_ => ui.remove_attr(m.el, "aria-label"),
	}
}
