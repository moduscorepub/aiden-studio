//! Form rows (`docs/src/elements/input.md`): `field`, a label beside or
//! above its control(s) (the node's children), with a help line that an
//! error or warning replaces.
//!
//! DOM: `div.sf-field[data-variant=stacked|row|grid][.bad|.warn][.req]
//! [.nolbl][.nonote](role=group, aria-labelledby, aria-describedby) >
//! [div.sf-field-lbl(id) > [span.sf-field-ic > svg, span.sf-field-t,
//! span.sf-field-req], div.sf-field-ctl (the children),
//! div.sf-field-note(id) > [span.sf-field-ic > svg, span.sf-field-msg]]`.
//! `stacked` stacks label, control and note; `row` is a settings row (label
//! over the note at the left, the control at the right, a hairline between
//! consecutive rows); `grid` puts a right-aligned label column
//! (`labelWidth`, the same in every row so consecutive fields align) before
//! the control and the note under it. The sheet rings any control kind
//! inside by `.bad`/`.warn`, so the controls need no prop of their own.
//!
//! The label is text, not an HTML `label`: a click on it does nothing, so
//! the program's focus (and its keys) stay where they are.

use aiden_kit::form::FormSlots;
use aiden_term::Node;
use aiden_ui::{NodeId, css::Property};
use aiden_studio_icons::Icon;

use crate::{
	kinds::chips,
	props::{Extent, Props},
	text::{self, Span},
	view::{Cx, Mounted, Pass},
};

/// The parts built once.
struct Parts {
	/// The label column.
	lbl:      NodeId,
	/// Its `id` (the group's `aria-labelledby`).
	lbl_id:   String,
	/// The label's own icon holder (shown in the `row` look).
	lbl_ic:   NodeId,
	/// The label text.
	lbl_text: NodeId,
	/// The required mark.
	req:      NodeId,
	/// The help, error or warning line.
	note:     NodeId,
	/// Its `id` (the group's `aria-describedby`).
	note_id:  String,
	/// The note's icon holder.
	note_ic:  NodeId,
	/// The note's text.
	msg:      NodeId,
	/// The icons show (an error or warning).
	icon:     bool,
}

/// A message prop: spans, or `true` for the state without a line.
fn message(p: Props<'_>, key: &str) -> Option<Vec<Span>> {
	match p.get(key)? {
		serde_json::Value::Bool(on) => on.then_some(Vec::new()),
		_ => Some(p.text(key)).filter(|spans| !text::plain(spans).trim().is_empty()),
	}
}

/// Builds or patches a `field` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let p = Props(node.props());
	if pass.first {
		let ids = format!("{}-{}", cx.st.scope, node.id());
		let ui = &mut *cx.ui;
		let slots = FormSlots::mount_into(ui, m.el, [
			"sf-field-lbl",
			"sf-field-ic",
			"sf-field-t",
			"sf-field-req",
			"sf-field-ctl",
			"sf-field-note",
			"sf-field-msg",
			"sf-hidden",
		]);
		let lbl = slots.label;
		let lbl_id = format!("{ids}-label");
		ui.set_attr(lbl, "id", lbl_id.clone());
		let lbl_ic = slots.label_icon;
		let lbl_text = slots.label_text;
		let req = slots.required;
		m.slot = Some(slots.control);
		let note = slots.note;
		let note_id = format!("{ids}-note");
		ui.set_attr(note, "id", note_id.clone());
		let note_ic = slots.note_icon;
		let msg = slots.message;
		*m.state::<Option<Parts>>() = Some(Parts {
			lbl,
			lbl_id,
			lbl_ic,
			lbl_text,
			req,
			note,
			note_id,
			note_ic,
			msg,
			icon: false,
		});
	}
	let ui = &mut *cx.ui;
	let el = m.el;
	let Some(parts) = m.state::<Option<Parts>>().as_mut() else {
		return;
	};
	let variant = match p.str("variant") {
		Some("row") => "row",
		Some("grid") => "grid",
		_ => "stacked",
	};
	ui.set_attr(el, "data-variant", variant);

	let label = p.text("label");
	text::render(ui, parts.lbl_text, &label);
	let has_label = !text::plain(&label).trim().is_empty();
	ui.toggle_class(el, "nolbl", !has_label);
	if has_label {
		ui.set_attr(el, "aria-labelledby", parts.lbl_id.clone());
	} else {
		ui.remove_attr(el, "aria-labelledby");
	}
	let required = p.flag("required");
	ui.toggle_class(el, "req", required);
	ui.toggle_class(parts.req, "sf-hidden", !required);

	// The label column's width: the grid look's, the same in every row.
	let width = p
		.get("labelWidth")
		.filter(|_| variant == "grid")
		.and_then(Extent::parse);
	Extent::apply(&mut ui.style(parts.lbl), Property::Width, width);

	// An error wins over a warning; either replaces the help line.
	let error = message(p, "error");
	let warning = error.is_none().then(|| message(p, "warning")).flatten();
	let bad = error.is_some();
	let warn = warning.is_some();
	ui.toggle_class(el, "bad", bad);
	ui.toggle_class(el, "warn", warn);
	let line = error.or(warning).unwrap_or_else(|| p.text("hint"));
	text::render(ui, parts.msg, &line);
	let shows = !text::plain(&line).trim().is_empty();
	ui.toggle_class(parts.note, "sf-hidden", !shows);
	ui.toggle_class(el, "nonote", !shows);
	if shows {
		ui.set_attr(el, "aria-describedby", parts.note_id.clone());
	} else {
		ui.remove_attr(el, "aria-describedby");
	}
	// An error or warning is announced as it appears.
	if bad || warn {
		ui.set_attr(parts.note, "role", "alert");
	} else {
		ui.remove_attr(parts.note, "role");
	}
	if parts.icon != (bad || warn) {
		parts.icon = bad || warn;
		let icon = parts.icon.then_some(Icon::Warn);
		for holder in [parts.lbl_ic, parts.note_ic] {
			chips::set_icon(ui, holder, icon);
			ui.toggle_class(holder, "sf-hidden", icon.is_none());
		}
	}
}
