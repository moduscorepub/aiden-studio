//! Menubars (`docs/src/elements/lists.md`): `menubar`, a row of menu titles
//! each opening a menu of commands below it, as an app's menu bar does.
//!
//! Variants: `strip` (the default), a quiet text strip for a head or the
//! dock, the open title on a soft pill; `pill`, a floating glass capsule
//! led by the app's `icon` whose open title takes an accent tint. The menus
//! are [`menu`]'s popovers and rows (icons, keys, checks, radios,
//! submenus, separators, headers).
//!
//! DOM: `div.sf.sf-menubar[data-variant=strip|pill][role=menubar][.open] >
//! [span.sf-mb-mark(aria-hidden) > svg.ico, span.sf-mb-menu.sf-menu-anchor
//! [.open][data-menu]… > [span.sf-mb-title[role=menuitem][aria-haspopup=menu]
//! (aria-expanded), div.sf-menu-pop…]]`: every menu's popover is drawn and
//! only the open one shows, so pointer switches need no redraw.
//!
//! Pointer acts locally (like `el` controls): a click on a title opens its
//! menu at once and sends `toggle {item, open: true}`; while one is open,
//! resting on another title switches to it (`toggle {item, open: true}`);
//! a click on the open title, or a press outside the open menu, closes it
//! (`toggle {item, open: false}`). A click on a row sends `action {act,
//! item, checked?}` (`item`: the menu's id; a check flips, a radio turns on
//! and its group's others off), closes the menu and sends its `toggle`.
//! A changed `open` prop (or any row's `checked`) wins over what the
//! pointer did. The program drives `open` and `active` (the open menu's
//! highlighted row); focused titles also support horizontal roving and
//! Down or Enter to open.

use std::{cell::RefCell, rc::Rc};

use serde_json::{Value, json};
use aiden_hash::HashMap;
use aiden_term::Node;
use aiden_ui::{
	Document, EventKind, NodeId, PointerButton, Tag,
	top_layer::{InputTrap, LayerTier},
};

use crate::{
	icons,
	kinds::{
		chips,
		menu::{self, Item, Opts, Variant},
	},
	props::Props,
	view::{Cx, Mounted, Pass, State},
};

/// One menu of the bar, as the props give it.
struct Menu {
	/// Its id: the `item` of its events, the `open` prop's value.
	id:    String,
	/// Its title.
	label: String,
	/// Its rows.
	items: Vec<Item>,
}

/// Reads the `menus` prop: objects with an `id` (others are skipped), a
/// `label` (default: the id) and `items` ([`menu::items`]).
fn parse_menus(p: Props<'_>) -> Vec<Menu> {
	p.arr("menus")
		.iter()
		.filter_map(|v| {
			let m = Props(v.as_object()?);
			let id = m.str("id").filter(|id| !id.is_empty())?;
			Some(Menu {
				id:    id.to_owned(),
				label: m.str("label").unwrap_or(id).to_owned(),
				items: menu::items(m.arr("items")),
			})
		})
		.collect()
}

/// A drawn title and the box its menu hangs from.
struct Part {
	/// The menu's id.
	id:    String,
	/// `span.sf-mb-menu`: the title and its popover.
	wrap:  NodeId,
	/// `span.sf-mb-title`.
	title: NodeId,
}

/// What the bar shows, shared with its handlers.
#[derive(Default)]
struct Local {
	/// The `open` prop last drawn: a change takes over from the pointer.
	prop:   Option<String>,
	/// The menu shown open.
	shown:  Option<String>,
	/// Check rows the pointer flipped, by menu id then row id.
	checks: HashMap<String, HashMap<String, bool>>,
	/// Radio groups' picked row, by menu id then group.
	radios: HashMap<String, HashMap<String, String>>,
	/// Every row's `checked` prop, depth first: a change drops the flips.
	marks:  Vec<Option<bool>>,
	/// The drawn titles, in order.
	parts:  Vec<Part>,
	/// The bar's element.
	root:   Option<NodeId>,
}

/// A drawn `menubar` node.
#[derive(Default)]
struct Bar {
	/// Shared with the handlers.
	local:     Rc<RefCell<Local>>,
	/// Whether the shared keyboard controller is installed.
	attached:  bool,
	/// Generation counter for rebuilding menu bar children.
	build_seq: u64,
}

/// Every row's `checked` prop, depth first.
fn marks(items: &[Item], out: &mut Vec<Option<bool>>) {
	for i in items {
		out.push(i.checked);
		marks(&i.items, out);
	}
}

/// Applies the pointer's flips in menu `id` to `items`.
fn apply(items: &mut [Item], local: &Local, id: &str) {
	let (checks, radios) = (local.checks.get(id), local.radios.get(id));
	for i in items.iter_mut() {
		if i.checked.is_some() {
			match &i.radio {
				Some(group) => {
					if let Some(picked) = radios.and_then(|r| r.get(group)) {
						i.checked = Some(*picked == i.act);
					}
				},
				None => {
					if let Some(&on) = checks.and_then(|c| c.get(&i.act)) {
						i.checked = Some(on);
					}
				},
			}
		}
		apply(&mut i.items, local, id);
	}
}

/// Every radio row's group, by row id.
fn radio_groups(items: &[Item], out: &mut HashMap<String, String>) {
	for i in items {
		if let (Some(_), Some(group)) = (i.checked, &i.radio) {
			out.insert(i.act.clone(), group.clone());
		}
		radio_groups(&i.items, out);
	}
}

/// Draws `local.shown` open and every other menu closed.
fn show(ui: &mut Document, local: &Local) {
	for part in &local.parts {
		let open = local.shown.as_deref() == Some(part.id.as_str());
		ui.toggle_class(part.wrap, "open", open);
		ui.set_attr(part.title, "aria-expanded", if open { "true" } else { "false" });
		if !open {
			ui.hide_top_layer(part.wrap);
		}
	}
	if let Some(root) = local.root {
		ui.toggle_class(root, "open", local.shown.is_some());
	}
}

/// Presents open menu box `wrap` in the popover top layer.
fn present(ui: &mut Document, wrap: NodeId) {
	ui.show_top_layer(wrap, LayerTier::Popover, InputTrap::None);
	ui.set_layer_light_dismiss(wrap, None);
}

/// The part of menu `id`.
fn part<'a>(local: &'a Local, id: &str) -> Option<&'a Part> {
	local.parts.iter().find(|p| p.id == id)
}

/// Queues `toggle {item, open}` for menubar `node`.
fn toggled(st: &mut State, node: &str, item: &str, open: bool) {
	st.event(json!({ "ev": "toggle", "id": node, "item": item, "open": open }));
	st.dirty = true;
}

/// Shows menu `id` open, as the pointer did: closes any other, and promotes
/// its box into the top layer for light dismiss.
fn open_menu(st: &mut State, ui: &mut Document, local: &Rc<RefCell<Local>>, node: &str, id: &str) {
	let wrap = {
		let mut l = local.borrow_mut();
		l.shown = Some(id.to_owned());
		show(ui, &l);
		part(&l, id).map(|p| p.wrap)
	};
	toggled(st, node, id, true);
	if let Some(wrap) = wrap {
		present(ui, wrap);
	}
}

/// Closes menu `id` when it is the one shown; whether it was.
fn close_menu(ui: &mut Document, local: &Rc<RefCell<Local>>, id: &str) -> bool {
	let mut l = local.borrow_mut();
	if l.shown.as_deref() != Some(id) {
		return false;
	}
	l.shown = None;
	show(ui, &l);
	true
}

/// Creates a detached `<tag class=class>`.
fn detached(ui: &mut Document, tag: Tag, class: &str) -> NodeId {
	let n = ui.create(tag);
	ui.add_class(n, class);
	n
}

/// Builds or patches a `menubar` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, _pass: Pass) {
	let root = m.el;
	let id = node.id();
	let p = Props(node.props());
	let mut bar = parse_menus(p);
	let state = m.state::<Bar>();
	state.build_seq = state.build_seq.wrapping_add(1);
	let seq = state.build_seq;
	let local = Rc::clone(&state.local);
	if !state.attached {
		state.attached = true;
		let (rc, local, node) = (Rc::clone(cx.rc), Rc::clone(&local), id.to_owned());
		aiden_kit::MenuBar::attach_with(cx.ui, root, move |ui, title| {
			let id = local
				.borrow()
				.parts
				.iter()
				.find(|part| part.title == title)
				.map(|part| part.id.clone());
			if let Some(id) = id
				&& local.borrow().shown.as_deref() != Some(id.as_str())
				&& let Ok(mut st) = rc.try_borrow_mut()
				&& st.host.listens
			{
				open_menu(&mut st, ui, &local, &node, &id);
			}
		});
	}
	settle(&mut local.borrow_mut(), p, &mut bar, root);

	cx.ui.set_attr(
		root,
		"data-variant",
		if p.str("variant") == Some("pill") {
			"pill"
		} else {
			"strip"
		},
	);
	cx.ui.set_attr(root, "role", "menubar");
	let mut children = Vec::with_capacity(bar.len() + 1);
	if let Some(icon) = p.str("icon").and_then(icons::named) {
		let mark = detached(cx.ui, Tag::Span, "sf-mb-mark");
		cx.ui.set_attr(mark, "aria-hidden", "true");
		chips::append_icon(cx.ui, mark, icon);
		children.push(mark);
	}
	for mb in &bar {
		children.push(draw_menu(cx, &local, id, mb, p.str("active")));
	}
	#[derive(Clone, Copy, PartialEq, Eq, Hash)]
	struct BarChild(u64, usize);
	cx.ui.reconcile_children(
		root,
		children
			.into_iter()
			.enumerate()
			.map(|(i, c)| (root, BarChild(seq, i), c)),
		|doc, parent, _, &child| {
			doc.append(parent, child);
			child
		},
		|_, _, _, _| {},
	);

	let shown_wrap = {
		let l = local.borrow();
		show(cx.ui, &l);
		l.shown.as_deref().and_then(|s| part(&l, s).map(|p| p.wrap))
	};
	if let Some(wrap) = shown_wrap
		&& cx.st.host.listens
	{
		if cx.ui.is_attached(wrap) {
			present(cx.ui, wrap);
		} else {
			// A newly built bar joins its parent after this walk. Bind light
			// dismissal on the first frame, even if the program sends no more
			// props.
			cx.ui.after_layout(wrap, move |ui| {
				if ui.has_class(wrap, "open") {
					present(ui, wrap);
				}
			});
		}
	}
}

/// Takes the props into `local` before a redraw: a changed `open` wins
/// over the pointer, a changed `checked` drops its flips, which apply to
/// `bar`'s rows.
fn settle(l: &mut Local, p: Props<'_>, bar: &mut [Menu], root: NodeId) {
	l.root = Some(root);
	let prop = p.str("open").filter(|o| !o.is_empty());
	if prop != l.prop.as_deref() {
		l.prop = prop.map(str::to_owned);
		l.shown.clone_from(&l.prop);
	}
	if l
		.shown
		.as_deref()
		.is_some_and(|s| !bar.iter().any(|mb| mb.id == s))
	{
		l.shown = None;
	}
	let mut drawn = Vec::new();
	for mb in bar.iter() {
		marks(&mb.items, &mut drawn);
	}
	if drawn != l.marks {
		l.checks.clear();
		l.radios.clear();
		l.marks = drawn;
	}
	for mb in bar.iter_mut() {
		apply(&mut mb.items, l, &mb.id);
	}
	l.parts.clear();
}

/// Draws menu `mb`'s title and popover into a detached wrapper element with
/// its handlers; `active` is the open menu's highlighted row.
fn draw_menu(
	cx: &mut Cx<'_>,
	local: &Rc<RefCell<Local>>,
	node: &str,
	mb: &Menu,
	active: Option<&str>,
) -> NodeId {
	let ui = &mut *cx.ui;
	let wrap = detached(ui, Tag::Span, "sf-mb-menu");
	ui.set_attr(wrap, "data-menu", mb.id.clone());
	let title = ui.create(Tag::Span);
	ui.add_class(title, "sf-mb-title");
	ui.append(wrap, title);
	aiden_kit::MenuBar::title(ui, title, local.borrow().parts.is_empty());
	ui.append_text(title, &mb.label);
	local
		.borrow_mut()
		.parts
		.push(Part { id: mb.id.clone(), wrap, title });

	cx.on(title, EventKind::PointerDown, |_: &mut State, _ui, ev| {
		if ev.button == PointerButton::Primary {
			ev.keep_focus();
		}
	});
	let (tl, nid, mid) = (Rc::clone(local), node.to_owned(), mb.id.clone());
	cx.on(title, EventKind::Click, move |st, ui, ev| {
		ev.stop();
		if !st.host.listens {
			return;
		}
		if close_menu(ui, &tl, &mid) {
			toggled(st, &nid, &mid, false);
		} else {
			open_menu(st, ui, &tl, &nid, &mid);
		}
	});
	// Menubar tracking: while a menu is open, resting on another title
	// switches to it.
	let (tl, nid, mid) = (Rc::clone(local), node.to_owned(), mb.id.clone());
	cx.on(title, EventKind::PointerEnter, move |st, ui, _| {
		if !st.host.listens {
			return;
		}
		let switch = tl
			.borrow()
			.shown
			.as_deref()
			.is_some_and(|shown| shown != mid);
		if switch {
			open_menu(st, ui, &tl, &nid, &mid);
		}
	});
	let (tl, nid, mid) = (Rc::clone(local), node.to_owned(), mb.id.clone());
	cx.on(wrap, EventKind::Dismiss, move |st, ui, ev| {
		if ev.target != wrap {
			return;
		}
		ev.prevent();
		if close_menu(ui, &tl, &mid) {
			toggled(st, &nid, &mid, false);
		}
	});

	let mut groups = HashMap::default();
	radio_groups(&mb.items, &mut groups);
	let (pl, nid, mid) = (Rc::clone(local), node.to_owned(), mb.id.clone());
	let pick = move |st: &mut State, ui: &mut Document, act: &str, checked: Option<bool>| {
		if let Some(on) = checked {
			let mut l = pl.borrow_mut();
			match groups.get(act) {
				Some(group) => {
					l.radios
						.entry(mid.clone())
						.or_default()
						.insert(group.clone(), act.to_owned());
				},
				None => {
					l.checks
						.entry(mid.clone())
						.or_default()
						.insert(act.to_owned(), on);
				},
			}
		}
		let mut ev = json!({ "ev": "action", "id": nid, "act": act, "item": mid });
		if let Some(on) = checked {
			ev["checked"] = Value::Bool(on);
		}
		st.event(ev);
		if close_menu(ui, &pl, &mid) {
			toggled(st, &nid, &mid, false);
		}
		st.dirty = true;
	};
	let is_open = local.borrow().shown.as_deref() == Some(mb.id.as_str());
	let opts =
		Opts { variant: Variant::Default, active: active.filter(|_| is_open), end: false };
	menu::open(cx, wrap, &mb.items, opts, pick);
	wrap
}
