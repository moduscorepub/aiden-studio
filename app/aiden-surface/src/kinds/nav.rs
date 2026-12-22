//! `nav` (`docs/src/elements/lists.md`): a navigation bar whose items may
//! open a menu of sub-items.
//!
//! Two looks (`variant`): `pills` (the default), a well of pills with the
//! active one raised whose sub-items open a compact menu; `links`, text links
//! over a hairline with an accent underline that slides to the active one,
//! whose sub-items open a two-column panel of rich entries (icon tile, title,
//! description).
//!
//! DOM: `div.sf-nav[data-variant] > [div.sf-nav-bar(role=menubar) >
//! [div.sf-nav-item(role=menuitem, data-item, .on, .open, aria-current,
//! aria-haspopup, aria-expanded) > [span.sf-nav-ico?, span.sf-nav-label,
//! span.sf-nav-count?, span.sf-nav-chev?, div.sf-menu-pop?]…,
//! span.sf-nav-ink], div.sf-nav-pop(role=menu)? >
//! div.sf-nav-entry(role=menuitem, data-sub, .on) > [span.sf-nav-tile,
//! span.sf-nav-text > [span.sf-nav-title, span.sf-nav-detail?]]…]`. A `pills`
//! item's menu is the menu kind's ([`menu::open`]) under the item; a `links`
//! panel is the nav's own.
//!
//! Local state: a click on an item with sub-items opens (or closes) its
//! menu at once; a click on a plain item or a sub-item makes it active,
//! closes the menu and sends `select {item}`. The program's `active` / `open`
//! props win over the local choice as soon as they change from what was last
//! drawn. A surface that does not listen draws but never flips or sends.
//! A `pills` menu opens on the sync after the click (the menu helper draws
//! with the sync's context). The fit places the underline (`--ink-x`,
//! `--ink-w` on the bar) and the open panel (`--pop-x`) from the drawn items.

use serde_json::{Value, json};
use aiden_term::Node;
use aiden_ui::{Document, Event, EventKind, NodeId, Tag, css::Length};
use aiden_studio_icons::Icon;

use crate::{
	icons,
	kinds::{chips::append_icon, menu},
	props::Props,
	view::{Cx, FitWhen, Mounted, Pass, State},
};

/// A sub-item of a top item.
#[derive(Clone, PartialEq, Debug)]
struct Sub {
	id:     String,
	label:  String,
	detail: Option<String>,
	icon:   Option<String>,
}

/// A top item.
#[derive(Clone, PartialEq, Debug)]
struct Item {
	id:    String,
	label: String,
	icon:  Option<String>,
	count: Option<String>,
	subs:  Vec<Sub>,
}

/// What a `nav` drew, and the user's local choices.
#[derive(Default)]
struct Nav {
	/// The items drawn.
	items:     Vec<Item>,
	/// `variant` drawn: true for `links`.
	links:     bool,
	/// The item elements, in `items` order.
	els:       Vec<NodeId>,
	bar:       Option<NodeId>,
	/// The open menu, if any.
	pop:       Option<NodeId>,
	/// The program's `active` / `open` last drawn.
	active:    Option<String>,
	open:      Option<String>,
	/// The user's pick since, which the program's change of `active` drops.
	picked:    Option<String>,
	/// The user's open/close since, likewise.
	opened:    Opened,
	/// A `pills` menu waits for the next props pass to open (the menu
	/// helper draws with the sync's context).
	pending:   bool,
	/// `--ink-x` and `--ink-w` CSS px set on `bar`.
	ink:       Option<(f32, f32)>,
	/// `--pop-x` CSS px set on `pop`.
	pop_x:     Option<f32>,
	/// Generation counter for rebuilding `bar`.
	build_seq: u64,
}

impl Nav {
	/// The active item or sub-item id.
	fn active(&self) -> Option<&str> {
		self.picked.as_deref().or(self.active.as_deref())
	}

	/// The item whose menu shows.
	fn open(&self) -> Option<&str> {
		match &self.opened {
			Opened::Open(o) => Some(o),
			Opened::Closed => None,
			Opened::Program => self.open.as_deref(),
		}
	}
}

/// The user's open/close of a nav's menu.
#[derive(Default)]
enum Opened {
	/// None since the program's `open`: it shows.
	#[default]
	Program,
	/// The user opened this item's menu.
	Open(String),
	/// The user closed the menu.
	Closed,
}

/// A label-ish prop: a string, or a number as written.
fn text_of(v: Option<&Value>) -> Option<String> {
	match v? {
		Value::String(s) if !s.is_empty() => Some(s.clone()),
		Value::Number(n) => Some(n.to_string()),
		_ => None,
	}
}

/// The `items` prop.
fn items(p: Props<'_>) -> Vec<Item> {
	p.arr("items")
		.iter()
		.filter_map(|v| {
			let o = Props(v.as_object()?);
			let id = o.str("id")?.to_owned();
			let subs = o
				.arr("items")
				.iter()
				.filter_map(|s| {
					let s = Props(s.as_object()?);
					let id = s.str("id")?.to_owned();
					Some(Sub {
						label: s.str("label").unwrap_or(&id).to_owned(),
						detail: text_of(s.get("detail")),
						icon: s.str("icon").map(str::to_owned),
						id,
					})
				})
				.collect();
			Some(Item {
				label: o.str("label").unwrap_or(&id).to_owned(),
				icon: o.str("icon").map(str::to_owned),
				count: text_of(o.get("count")),
				subs,
				id,
			})
		})
		.collect()
}

/// A child span of `parent` with class `class`.
fn span(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = ui.create(Tag::Span);
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}

/// Appends `span.class > svg` for icon name `name` when Aiden has it.
fn icon(ui: &mut Document, parent: NodeId, class: &str, name: Option<&str>) {
	if let Some(icon) = name.and_then(icons::named) {
		let holder = span(ui, parent, class);
		append_icon(ui, holder, icon);
	}
}

/// Builds or patches a `nav` (see the module docs).
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let el = m.el;
	if pass.first {
		m.fit = Some(FitWhen { resize: true, ..FitWhen::default() });
		let id = node.id().to_owned();
		cx.on(el, EventKind::Click, move |st, ui, ev| click(st, ui, &id, ev));
	}
	let p = Props(node.props());
	let items = items(p);
	let links = p.str("variant") == Some("links");
	let active = p.str("active").map(str::to_owned);
	let open = p.str("open").map(str::to_owned);
	let nav = m.state::<Nav>();
	let ui = &mut *cx.ui;
	ui.set_attr(el, "data-variant", if links { "links" } else { "pills" });
	if nav.active != active {
		nav.picked = None;
		nav.active = active;
	}
	if nav.open != open {
		nav.opened = Opened::Program;
		nav.open = open;
	}
	if nav.bar.is_none() || nav.items != items || nav.links != links {
		nav.items = items;
		nav.links = links;
		build_bar(ui, el, nav);
	}
	draw(ui, el, nav);
	if std::mem::take(&mut nav.pending)
		&& let Some(i) = nav
			.open()
			.and_then(|o| nav.items.iter().position(|i| i.id == o))
	{
		let item = &nav.items[i];
		let entries: Vec<menu::Item> = item
			.subs
			.iter()
			.map(|s| {
				let mut e = menu::Item::new(s.id.clone(), s.label.clone());
				// A `detail` would make the menu's rich two-line row: the
				// compact menu shows it as a note at the row's end instead.
				e.icon.clone_from(&s.icon);
				e
			})
			.collect();
		let anchor = nav.els[i];
		let for_item = item.id.clone();
		let active = nav.active().map(str::to_owned);
		let id = node.id().to_owned();
		let on_pick = move |st: &mut State, ui: &mut Document, sub: &str, _: Option<bool>| {
			pick(st, ui, &id, sub);
		};
		let opts =
			menu::Opts { variant: menu::Variant::Default, active: active.as_deref(), end: false };
		let pop = menu::open(cx, anchor, &entries, opts, on_pick);
		cx.ui.set_attr(pop, "data-for", for_item);
		let mut stack = vec![pop];
		while let Some(n) = stack.pop() {
			let act = cx
				.ui
				.attr(n, "data-act")
				.and_then(|v| v.text())
				.map(|v| v.into_owned());
			if let Some(sub) = act.and_then(|a| nav.items[i].subs.iter().find(|s| s.id == a))
				&& let Some(detail) = &sub.detail
			{
				let note = span(cx.ui, n, "sf-nav-note");
				cx.ui.append_text(note, detail);
				continue;
			}
			stack.extend(cx.ui.children(n).iter().copied());
		}
		nav.pop = Some(pop);
		nav.pop_x = None;
		cx.ui.toggle_class(el, "has-pop", true);
	}
	cx.st.refit.push(node.id().to_owned());
}

/// (Re)builds the bar's items.
fn build_bar(ui: &mut Document, el: NodeId, nav: &mut Nav) {
	let bar = *nav.bar.get_or_insert_with(|| {
		let bar = ui.create(Tag::Div);
		ui.add_class(bar, "sf-nav-bar");
		ui.set_attr(bar, "role", "menubar");
		ui.append(el, bar);
		bar
	});
	// A `pills` menu hangs inside its item: gone before the items go.
	if let Some(pop) = nav.pop.take() {
		ui.remove(pop);
		nav.pop_x = None;
	}
	nav.build_seq = nav.build_seq.wrapping_add(1);
	let seq = nav.build_seq;
	nav.ink = None;
	nav.els.clear();
	let mut children = Vec::with_capacity(nav.items.len() + 1);
	for item in &nav.items {
		let it = ui.create(Tag::Div);
		ui.add_class(it, "sf-nav-item");
		ui.set_attr(it, "role", "menuitem");
		ui.set_attr(it, "data-item", item.id.clone());
		icon(ui, it, "sf-nav-ico", item.icon.as_deref());
		let label = span(ui, it, "sf-nav-label");
		ui.append_text(label, &item.label);
		if let Some(count) = &item.count {
			let c = span(ui, it, "sf-nav-count");
			ui.append_text(c, count);
		}
		if !item.subs.is_empty() {
			ui.set_attr(it, "aria-haspopup", "menu");
			let chev = span(ui, it, "sf-nav-chev");
			append_icon(ui, chev, Icon::Chev);
		}
		children.push(it);
		nav.els.push(it);
	}
	let ink = ui.create(Tag::Span);
	ui.add_class(ink, "sf-nav-ink");
	ui.set_attr(ink, "aria-hidden", "true");
	children.push(ink);
	#[derive(Clone, Copy, PartialEq, Eq, Hash)]
	struct NavChild(u64, usize);
	ui.reconcile_children(
		bar,
		children
			.into_iter()
			.enumerate()
			.map(|(i, c)| (bar, NavChild(seq, i), c)),
		|doc, parent, _, &child| {
			doc.append(parent, child);
			child
		},
		|_, _, _, _| {},
	);
}

/// Draws the active item, the open state and the open menu.
fn draw(ui: &mut Document, el: NodeId, nav: &mut Nav) {
	let active = nav.active().map(str::to_owned);
	let open = nav
		.open()
		.filter(|o| nav.items.iter().any(|i| i.id == *o && !i.subs.is_empty()))
		.map(str::to_owned);
	for (item, &it) in nav.items.iter().zip(&nav.els) {
		let on = active
			.as_deref()
			.is_some_and(|a| item.id == a || item.subs.iter().any(|s| s.id == a));
		ui.toggle_class(it, "on", on);
		if on {
			ui.set_attr(it, "aria-current", "page");
		} else {
			ui.remove_attr(it, "aria-current");
		}
		if !item.subs.is_empty() {
			let is_open = open.as_deref() == Some(item.id.as_str());
			ui.toggle_class(it, "open", is_open);
			ui.set_attr(it, "aria-expanded", if is_open { "true" } else { "false" });
		}
	}
	let drawn = nav.pop.and_then(|p| {
		ui.attr(p, "data-for")
			.and_then(|v| v.text())
			.map(|v| v.into_owned())
	});
	if drawn != open {
		if let Some(pop) = nav.pop.take() {
			ui.remove(pop);
			nav.pop_x = None;
		}
		if let Some(item) = open
			.as_deref()
			.and_then(|o| nav.items.iter().find(|i| i.id == o))
		{
			if nav.links {
				nav.pop = Some(build_panel(ui, el, item));
				nav.pop_x = None;
			} else {
				nav.pending = true;
			}
		}
	}
	if nav.links
		&& let (Some(pop), Some(item)) = (
			nav.pop,
			open
				.as_deref()
				.and_then(|o| nav.items.iter().find(|i| i.id == o)),
		) {
		let entries = ui.children(pop).len();
		for (i, sub) in item.subs.iter().enumerate().take(entries) {
			let entry = ui.children(pop)[i];
			let on = active.as_deref() == Some(sub.id.as_str());
			ui.toggle_class(entry, "on", on);
			if on {
				ui.set_attr(entry, "aria-current", "page");
			} else {
				ui.remove_attr(entry, "aria-current");
			}
		}
	}
	ui.toggle_class(el, "has-pop", nav.pop.is_some());
}

/// The `links` panel of `item`'s sub-items.
fn build_panel(ui: &mut Document, el: NodeId, item: &Item) -> NodeId {
	let pop = ui.create(Tag::Div);
	ui.add_class(pop, "sf-nav-pop");
	ui.set_attr(pop, "role", "menu");
	ui.set_attr(pop, "aria-label", item.label.clone());
	ui.set_attr(pop, "data-for", item.id.clone());
	for sub in &item.subs {
		let entry = ui.create(Tag::Div);
		ui.add_class(entry, "sf-nav-entry");
		ui.set_attr(entry, "role", "menuitem");
		ui.set_attr(entry, "data-sub", sub.id.clone());
		let tile = span(ui, entry, "sf-nav-tile");
		if let Some(icon) = sub.icon.as_deref().and_then(icons::named) {
			append_icon(ui, tile, icon);
		}
		let text = span(ui, entry, "sf-nav-text");
		let title = span(ui, text, "sf-nav-title");
		ui.append_text(title, &sub.label);
		if let Some(detail) = &sub.detail {
			let d = span(ui, text, "sf-nav-detail");
			ui.append_text(d, detail);
		}
		ui.append(pop, entry);
	}
	ui.append(el, pop);
	pop
}

/// A click inside nav `id`: opens or closes an item's menu, or picks an
/// item or sub-item (see the module docs).
fn click(st: &mut State, ui: &mut Document, id: &str, ev: &mut Event) {
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let el = m.el;
	// Rows of a `pills` menu are the menu helper's (it calls [`pick`]).
	if ui
		.inclusive_ancestors(ev.target)
		.take_while(|&n| n != el)
		.any(|n| ui.has_class(n, "sf-menu-pop"))
	{
		return;
	}
	let hit = ui
		.inclusive_ancestors(ev.target)
		.take_while(|&n| n != el)
		.find_map(|n| {
			let attr = |name| {
				ui.attr(n, name)
					.and_then(|v| v.text())
					.map(|v| v.into_owned())
			};
			attr("data-item")
				.map(|v| (v, false))
				.or_else(|| attr("data-sub").map(|v| (v, true)))
		});
	let Some((target, sub)) = hit else {
		return;
	};
	ev.stop();
	if !st.host.listens {
		return;
	}
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let nav = m.state::<Nav>();
	let has_subs = !sub
		&& nav
			.items
			.iter()
			.any(|i| i.id == target && !i.subs.is_empty());
	let picked = if has_subs {
		nav.opened = if nav.open() == Some(target.as_str()) {
			Opened::Closed
		} else {
			Opened::Open(target)
		};
		None
	} else {
		nav.picked = Some(target.clone());
		nav.opened = Opened::Closed;
		Some(target)
	};
	draw(ui, el, nav);
	if nav.pending {
		// Rendered again on the next sync, where the menu opens.
		m.version = None;
		st.redraw(id);
	}
	if let Some(item) = picked {
		st.event(json!({ "ev": "select", "id": id, "item": item }));
	}
	st.refit.push(id.to_owned());
	st.dirty = true;
}

/// Sub-item `sub` picked in nav `id`'s `pills` menu: it becomes active, the
/// menu closes and `select` follows.
fn pick(st: &mut State, ui: &mut Document, id: &str, sub: &str) {
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let el = m.el;
	let nav = m.state::<Nav>();
	nav.picked = Some(sub.to_owned());
	nav.opened = Opened::Closed;
	draw(ui, el, nav);
	st.event(json!({ "ev": "select", "id": id, "item": sub }));
	st.refit.push(id.to_owned());
	st.dirty = true;
}

/// Places the underline under the active item and the open menu under its
/// item, from their drawn boxes.
pub fn fit(cx: &mut Cx<'_>, _node: &Node, m: &mut Mounted) {
	let el = m.el;
	let nav = m.state::<Nav>();
	let Some(bar) = nav.bar else {
		return;
	};
	let ui = &mut *cx.ui;
	let base = ui.rect_now(el).raw();
	let bar_r = ui.rect_now(bar).raw();
	let on = nav.els.iter().copied().find(|&it| ui.has_class(it, "on"));
	let (x, w) = on.map_or((0.0, 0.0), |it| {
		let r = ui.rect_now(it).raw();
		(r.x - bar_r.x, r.w)
	});
	let st = &*cx.st;
	let ix = st.css(x);
	let iw = st.css(w);
	if nav.ink != Some((ix, iw)) {
		ui.style(bar)
			.var("--ink-x", Length::Px(ix))
			.var("--ink-w", Length::Px(iw));
		nav.ink = Some((ix, iw));
	}
	ui.toggle_class(bar, "inked", on.is_some());
	// A `pills` menu hangs under its item (the menu helper's anchor).
	let Some(pop) = nav.pop.filter(|_| nav.links) else {
		return;
	};
	let Some(item) = ui
		.attr(pop, "data-for")
		.and_then(|v| v.text())
		.and_then(|o| nav.items.iter().position(|i| i.id == *o))
		.and_then(|i| nav.els.get(i).copied())
	else {
		return;
	};
	let r = ui.rect_now(item).raw();
	let pop_w = ui.rect_now(pop).raw().w;
	// Under its item, kept inside the nav's box when it fits there; the
	// panel starts a little left of its link, as its tiles' inset.
	let mut left = r.x - base.x - 12.0;
	if pop_w <= base.w {
		left = left.min(base.w - pop_w);
	}
	let left = left.max(0.0);
	if nav.pop_x != Some(st.css(left)) {
		ui.style(pop).var("--pop-x", Length::Px(st.css(left)));
		nav.pop_x = Some(st.css(left));
	}
}
