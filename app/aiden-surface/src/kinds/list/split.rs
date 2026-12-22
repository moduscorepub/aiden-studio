//! Split lists: a list Aiden draws as one action row ([`is_split`]). The first
//! item is the action; the items that start with its first word are its
//! variants, out of the row (`.more`) and in a menu its chevron opens
//! (`div.sf-menu.sf-list-more > button.sf-menu-trigger + div.sf-menu-pop`,
//! at the first item's end); the rest stay buttons of their own. A variant's
//! trailing `(…)` shows as a note at its menu row's end
//! (`span.sf-menu-note`). Picking a variant activates it, as a double click on
//! its row would; the keyboard's selection on a variant lights the chevron.

use serde_json::json;
use aiden_i18n::tr;
use aiden_term::{Document, Node};
use aiden_ui::{
	Document as UiDoc, Event, EventKind, NodeId, PointerButton, Tag,
	top_layer::{InputTrap, LayerTier},
};
use aiden_studio_icons::Icon;

use crate::{
	kinds::{chips, menu},
	props::Props,
	text,
	view::{Cx, State},
};

/// How an item of a list draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Part {
	/// A row: a button of its own in a split list.
	#[default]
	Row,
	/// The split's action.
	Lead,
	/// A variant of the action, in the chevron's menu.
	More,
}

/// Whether list props `p` draw as a split action row: omp's plan options
/// (`omp.plan.options`: Approve and execute, its variants, Refine, Save).
pub(super) fn is_split(p: Props<'_>) -> bool {
	p.str("role") == Some("omp.plan.options")
}

/// `label`'s first word.
fn verb(label: &str) -> &str {
	label.split_whitespace().next().unwrap_or_default()
}

/// Node `node`'s plain label.
fn label_of(node: &Node) -> String {
	text::plain(&Props(node.props()).text("label"))
}

/// Item `node`'s part in split list `list`.
pub(super) fn part(doc: &Document, list: &Node, node: &Node) -> Part {
	let Some(first) = list.children().first() else {
		return Part::Row;
	};
	if **first == *node.id() {
		return Part::Lead;
	}
	let lead = doc.get(first).map_or_default(label_of);
	let lead = verb(&lead);
	if !lead.is_empty() && verb(&label_of(node)) == lead {
		Part::More
	} else {
		Part::Row
	}
}

/// `label` without a trailing ` (…)`, and what the parentheses hold.
fn note(label: &str) -> (&str, Option<&str>) {
	label
		.strip_suffix(')')
		.and_then(|l| l.rsplit_once(" ("))
		.map_or((label, None), |(words, note)| (words, Some(note)))
}

/// A split list's chevron and its menu.
pub(super) struct More {
	/// `div.sf-menu.sf-list-more`, in the action's row.
	root:    NodeId,
	/// The chevron.
	trigger: NodeId,
	/// The menu drawn.
	pop:     Option<NodeId>,
	/// The variants drawn: item id and label.
	drawn:   Vec<(String, String)>,
}

/// Draws split list `node`'s chevron into its action's row `lead` (`None`:
/// no split, or no row yet), the menu listing `variants` (item id and plain
/// label), the chevron lit when `selected` is one of them.
pub(super) fn draw(
	cx: &mut Cx<'_>,
	node: &Node,
	more: &mut Option<More>,
	lead: Option<NodeId>,
	variants: Vec<(String, String)>,
	selected: Option<&str>,
) {
	let Some(lead) = lead.filter(|_| !variants.is_empty()) else {
		if let Some(old) = more.take() {
			cx.ui.remove(old.root);
		}
		return;
	};
	if more.as_ref().is_some_and(|m| !cx.ui.contains(m.root)) {
		*more = None;
	}
	let m = more.get_or_insert_with(|| build(cx));
	if cx.ui.parent(m.root) != Some(lead) {
		cx.ui.append(lead, m.root);
	}
	let lit = selected.is_some_and(|s| variants.iter().any(|(id, _)| id == s));
	cx.ui.toggle_class(m.trigger, "sel", lit);
	if m.pop.is_some() && m.drawn == variants {
		return;
	}
	if let Some(old) = m.pop.take() {
		cx.ui.remove(old);
	}
	let items: Vec<menu::Item> = variants
		.iter()
		.map(|(id, label)| menu::Item::new(id.clone(), note(label).0.to_owned()))
		.collect();
	let (list, root, trigger) = (node.id().to_owned(), m.root, m.trigger);
	let pick = move |st: &mut State, ui: &mut UiDoc, item: &str, _: Option<bool>| {
		let pop = ui
			.children(root)
			.iter()
			.copied()
			.find(|&c| ui.has_class(c, "sf-menu-pop"));
		show(ui, root, pop, trigger, false);
		st.event(json!({ "ev": "activate", "id": list, "item": item }));
		st.dirty = true;
	};
	let opts = menu::Opts { variant: menu::Variant::Default, active: None, end: false };
	let pop = menu::open(cx, root, &items, opts, pick);
	notes(cx.ui, pop, &variants);
	cx.on(pop, EventKind::Dismiss, move |st: &mut State, ui, ev| {
		if ev.target != pop {
			return;
		}
		ev.prevent();
		show(ui, root, Some(pop), trigger, false);
		st.dirty = true;
	});
	if cx.ui.has_class(root, "open") && cx.st.host.listens {
		show(cx.ui, root, Some(pop), trigger, true);
	}
	m.pop = Some(pop);
	m.drawn = variants;
}

/// Builds the chevron and its handlers.
fn build(cx: &mut Cx<'_>) -> More {
	let ui = &mut *cx.ui;
	let root = ui.create(Tag::Div);
	ui.add_class(root, "sf-menu");
	ui.add_class(root, "sf-list-more");
	let trigger = ui.create(Tag::Button);
	ui.add_class(trigger, "sf-menu-trigger");
	ui.set_attr(trigger, "aria-haspopup", "menu");
	ui.set_attr(trigger, "aria-expanded", "false");
	ui.set_attr(trigger, "title", tr!("list.more_actions"));
	ui.set_attr(trigger, "aria-label", tr!("list.more_actions"));
	chips::append_icon(ui, trigger, Icon::Chev);
	ui.append(root, trigger);
	// The action's row never hears what happens in its chevron and menu.
	for kind in [EventKind::Click, EventKind::DblClick] {
		cx.on(root, kind, |_: &mut State, _ui, e: &mut Event| e.stop());
	}
	cx.on(trigger, EventKind::PointerDown, |_: &mut State, _ui, e: &mut Event| {
		if e.button == PointerButton::Primary {
			e.keep_focus();
		}
	});
	cx.on(trigger, EventKind::Click, move |st: &mut State, ui, e: &mut Event| {
		e.stop();
		if !st.host.listens {
			return;
		}
		let open = !ui.has_class(root, "open");
		let pop = ui
			.children(root)
			.iter()
			.copied()
			.find(|&c| ui.has_class(c, "sf-menu-pop"));
		show(ui, root, pop, trigger, open);
	});
	More { root, trigger, pop: None, drawn: Vec::new() }
}

/// Shows or hides the menu under `root`.
fn show(ui: &mut UiDoc, root: NodeId, pop: Option<NodeId>, trigger: NodeId, open: bool) {
	ui.toggle_class(root, "open", open);
	ui.set_attr(trigger, "aria-expanded", if open { "true" } else { "false" });
	if let Some(pop) = pop {
		if open {
			ui.show_top_layer(pop, LayerTier::Popover, InputTrap::None);
			ui.set_layer_light_dismiss(pop, Some(trigger));
		} else {
			ui.hide_top_layer(pop);
		}
	}
}

/// Writes each variant's `(…)` note at the end of its menu row in `pop`.
fn notes(ui: &mut UiDoc, pop: NodeId, variants: &[(String, String)]) {
	let mut stack = vec![pop];
	while let Some(n) = stack.pop() {
		let act = ui
			.attr(n, "data-act")
			.and_then(|v| v.text())
			.map(|v| v.into_owned());
		if let Some(act) = act
			&& let Some(note) = variants
				.iter()
				.find(|(id, _)| *id == act)
				.and_then(|(_, label)| note(label).1)
		{
			let span = ui.create(Tag::Span);
			ui.add_class(span, "sf-menu-note");
			ui.append_text(span, note);
			ui.append(n, span);
			continue;
		}
		stack.extend(ui.children(n).iter().copied());
	}
}
