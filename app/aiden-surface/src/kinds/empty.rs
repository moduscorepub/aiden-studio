//! Empty states (`docs/src/elements/layout.md`): `empty`, what a list, table
//! or pane shows when it has nothing yet, with the actions that fill it as
//! its children.
//!
//! DOM: `div.sf-empty[data-variant=center|inline|drop][data-tone][.framed]
//! [.over](role=status) > div.sf-empty-in > [span.sf-empty-ic > svg,
//! div.sf-empty-copy > [div.sf-empty-title, div.sf-empty-text],
//! div.sf-empty-acts]`; the children (buttons, keycaps) go in
//! `.sf-empty-acts`. Title and text only when given. `center` stacks it all
//! in the middle under an icon well, `inline` is one row with the actions
//! at its end, `drop` is a dashed zone that lights up while `over`.

use aiden_kit::{Empty, EmptySkin};
use aiden_term::Node;
use aiden_ui::Tag;

use crate::{
	icons,
	kinds::chips,
	props::Props,
	text::{self, Span},
	view::{Cx, Mounted, Pass},
};

/// The rich spans last drawn into the title and body slots.
#[derive(Default)]
struct Drawn {
	title: Vec<Span>,
	body:  Vec<Span>,
	seq:   [u64; 2],
}

/// Builds or patches an `empty` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let ui = &mut *cx.ui;
	let p = Props(node.props());
	let skin = EmptySkin {
		root:    "sf-empty",
		inner:   "sf-empty-in",
		icon:    "sf-empty-ic",
		copy:    "sf-empty-copy",
		title:   "sf-empty-title",
		body:    "sf-empty-text",
		actions: "sf-empty-acts",
	};
	// The kit component owns the structure; on patch it reconciles the parts
	// in place, so the action slot (the node's children) stays attached.
	if pass.first {
		let slots = Empty::default().skin(skin).slots(true).mount_into(ui, m.el);
		m.slot = Some(slots.actions);
	} else {
		ui.patch_component::<Empty>(m.el, Empty::default().skin(skin).slots(true));
	}
	let variant = match p.str("variant") {
		Some("inline") => "inline",
		Some("drop") => "drop",
		_ => "center",
	};
	// `title` is the heading here, not the common tooltip the view set.
	ui.remove_attr(m.el, "title");
	ui.set_attr(m.el, "data-variant", variant);
	// `data-tone` is a common prop the view sets.
	let tone = p.tone();
	ui.toggle_class(m.el, "framed", p.flag("frame"));
	ui.toggle_class(m.el, "over", variant == "drop" && p.flag("over"));
	let glyph = match p.str("icon") {
		Some("") => None,
		Some(name) => icons::named(name),
		None => icons::named(match (tone, variant) {
			(Some("error" | "warning"), _) => "warn",
			(_, "inline") => "info",
			(_, "drop") => "file-plus",
			_ => "inbox",
		}),
	};
	let Some(slots) = ui.component_state::<Empty>(m.el).copied() else {
		return;
	};
	let (Some(ic), Some(title), Some(line)) = (slots.icon, slots.title, slots.body) else {
		return;
	};
	chips::set_icon(ui, ic, glyph);
	ui.toggle_class(ic, "none", glyph.is_none());
	// The wire spans are parsed once, at the edge: patch the rich text only
	// when it actually changed.
	let drawn = m.state::<Drawn>();
	let mut idx = 0usize;
	for (el, key, last) in [(title, "title", &mut drawn.title), (line, "text", &mut drawn.body)] {
		let spans = p.text(key);
		ui.toggle_class(el, "none", spans.is_empty());
		if spans != *last {
			drawn.seq[idx] = drawn.seq[idx].wrapping_add(1);
			let seq = drawn.seq[idx];
			let staging = ui.create(Tag::Div);
			text::append(ui, staging, &spans);
			let kids = ui.children(staging).to_vec();
			for &c in &kids {
				ui.detach(c);
			}
			ui.remove(staging);
			#[derive(Clone, Copy, PartialEq, Eq, Hash)]
			struct SpanPart(u64, usize);
			ui.reconcile_children(
				el,
				kids
					.into_iter()
					.enumerate()
					.map(|(i, c)| (el, SpanPart(seq, i), c)),
				|doc, parent, _, &c| {
					doc.append(parent, c);
					c
				},
				|_, _, _, _| {},
			);
			*last = spans;
		}
		idx += 1;
	}
}
