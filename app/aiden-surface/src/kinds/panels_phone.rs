//! What omp's plan review, usage and sign-in panels add to the shared phone
//! sheet ([`super::phone_sheet`]).
//!
//! [`render`] runs after the overlay placed its children, whenever it draws
//! on a phone. Its parts are built once and carry `sf-deco` where they sit in
//! a slot, which placement leaves alone:
//!
//! - Every panel: the head's title and subtitle (`div.pp-ht`), a leading
//!   capsule (`button.pp-lead`), and a footer (`div.pp-bar`) with one white
//!   pill (`button.pp-go`), at most one quiet action (`button.pp-quiet`) or a ⋯
//!   circle (`button.pp-more`) opening a menu (`div.pp-menu`).
//! - Plan review: one reading column under section chips (`div.pp-chips`, ✎
//!   note counts) that jump to their section and tint while it is read; the
//!   plan's heading tops the column (`div.pp-h1`); a long press on a section
//!   offers Add note (omp's section note: the section selected, then `a`) and
//!   Copy; Approve and execute is the pill, the other exits and Copy plan sit
//!   behind ⋯; Later (Escape, which keeps the plan pending) ends the head.
//! - Usage: "Updated … ago" moves under the title; pulling the content down
//!   from its top (`div.pp-pull`, [`pull_to_refresh`]) or holding the title
//!   refreshes, beside omp's own Refresh; a provider row opens Details at its
//!   report.
//! - Sign-in: Cancel leads the head; a tap on the code copies it (`Copied` for
//!   2 s); the pill copies the code and opens the page at once, or is Continue
//!   while a field waits, a browser flow's field with a Paste button (the
//!   system paste menu at the field).
//!
//! Styles: `omp-phone-panels.css`.

use std::{
	cell::{Cell, RefCell},
	rc::{Rc, Weak},
};

use serde_json::json;
use aiden_i18n::tr;
use aiden_term::{Document, Kind, Node};
use aiden_ui::{
	Document as UiDoc, Event, EventKind, InlineStyle, Modifiers, NodeId, PointerButton,
	ScrollBehavior, ScrollBlock, Tag, css::Length, input::EditMenu,
};
use aiden_studio_icons::Icon;

use crate::{
	Haptic,
	kinds::chips,
	props::Props,
	text,
	view::{self, Cx, Output, State},
};

/// Rows the ⋯ and long-press menus hold at most.
const MENU_ROWS: usize = 6;
/// How far (px) a pull goes before its release refreshes.
const PULL: f32 = 72.0;
/// The most (px) the pull indicator opens.
const PULL_SHOWN: f32 = 52.0;
/// How long the device code says "Copied", in ms.
const COPIED_MS: f64 = 2000.0;
/// How long after selecting a plan section its note key follows, in ms
/// (the selection reaches omp first).
const NOTE_KEY_MS: f64 = 150.0;

/// A panel's phone state, kept by its overlay.
#[derive(Clone, Default)]
pub struct Panel(Rc<RefCell<Inner>>);

/// What a control of the panel does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
	/// `activate` item `item` of list `list` (a plan exit).
	Activate { list: String, item: String },
	/// Custom action `act` of node `id` (Copy plan, Refresh…).
	Action { id: String, act: String },
	/// A note on plan section `item` of Contents `toc`.
	Note { toc: String, item: String },
	/// Copy `text`, shown at node `node`.
	Copy { text: String, node: String },
	/// Copy device code `code` and open `href`.
	CopyOpen { code: String, href: String },
	/// Open `href`.
	Open { href: String },
	/// Escape for omp (Later).
	Escape,
	/// The system paste menu at element `field`.
	Paste { field: NodeId },
}

/// A menu row.
#[derive(Clone, Debug)]
struct Row {
	label:  String,
	detail: Option<String>,
	icon:   Option<Icon>,
	act:    Act,
}

/// A plan section as drawn.
#[derive(Clone, Debug)]
struct Section {
	/// Its element.
	el:   NodeId,
	/// Its chip, when Contents lists it.
	chip: Option<NodeId>,
}

/// The parts [`build`] adds.
#[derive(Clone, Copy, Debug)]
struct Parts {
	el:    NodeId,
	card:  NodeId,
	body:  NodeId,
	title: NodeId,
	sub:   NodeId,
	lead:  NodeId,
	trail: NodeId,
	chips: NodeId,
	h1:    NodeId,
	bar:   NodeId,
	more:  NodeId,
	quiet: NodeId,
	go:    NodeId,
	dim:   NodeId,
	menu:  NodeId,
	rows:  [NodeId; MENU_ROWS],
	paste: NodeId,
}

/// Everything a panel keeps between draws.
#[derive(Default)]
struct Inner {
	parts:    Option<Parts>,
	state:    Weak<RefCell<State>>,
	/// What the lead, trail, pill and quiet action do.
	lead:     Option<Act>,
	trail:    Option<Act>,
	go:       Option<Act>,
	quiet:    Option<Act>,
	/// The ⋯ menu's rows, and the open menu's.
	more:     Vec<Row>,
	menu:     Vec<Row>,
	/// Plan: the chip labels drawn, the sections, Contents and sections'
	/// note targets and texts by element.
	chips:    Vec<String>,
	sections: Vec<Section>,
	notes:    Vec<(NodeId, Option<Act>, Act)>,
	hooked:   Vec<NodeId>,
	/// Usage: Refresh, the tabs, the active tab and a report to scroll to.
	refresh:  Option<String>,
	tabs:     Option<String>,
	active:   Option<String>,
	reveal:   Option<String>,
	/// Sign-in: finished stages seen, the field Paste pastes into, and the
	/// device code a tap on it copies.
	done:     usize,
	field:    Option<NodeId>,
	code:     String,
}

/// Panels with their own phone controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelKind {
	Plan,
	Usage,
	Login,
}

impl PanelKind {
	/// The panel `role` names.
	fn of(role: &str) -> Option<Self> {
		match role {
			"omp.overlay.planReview" => Some(Self::Plan),
			"omp.overlay.usage" => Some(Self::Usage),
			"omp.overlay.login" => Some(Self::Login),
			_ => None,
		}
	}
}

/// Draws the phone parts of overlay `node` (element `el`, card `card`,
/// head `head`, body `body`) if it has panel-specific controls.
pub fn render(cx: &mut Cx<'_>, node: &Node, panel: &Panel, [el, card, head, body]: [NodeId; 4]) {
	let Some(kind) = Props(node.props()).str("role").and_then(PanelKind::of) else {
		return;
	};
	let built = panel.0.borrow().parts;
	let p = if let Some(p) = built {
		p
	} else {
		let p = build(cx, &panel.0, [el, card, head, body]);
		let mut inner = panel.0.borrow_mut();
		inner.parts = Some(p);
		inner.state = Rc::downgrade(cx.rc);
		p
	};
	let mut inner = panel.0.borrow_mut();
	inner.lead = None;
	inner.trail = None;
	inner.go = None;
	inner.quiet = None;
	inner.more.clear();
	match kind {
		PanelKind::Plan => plan(cx, node, &panel.0, &mut inner, p),
		PanelKind::Usage => usage(cx, node, &panel.0, &mut inner, p),
		PanelKind::Login => login(cx, node, &panel.0, &mut inner, p),
	}
	let ui = &mut *cx.ui;
	show(ui, p.lead, inner.lead.is_some());
	show(ui, p.trail, inner.trail.is_some());
	show(ui, p.go, inner.go.is_some());
	show(ui, p.quiet, inner.quiet.is_some());
	show(ui, p.more, !inner.more.is_empty());
	show(ui, p.bar, inner.go.is_some());
	ui.toggle_class(card, "pp-foot", inner.go.is_some());
	if kind != PanelKind::Plan {
		show(ui, p.chips, false);
		show(ui, p.h1, false);
	}
	if kind != PanelKind::Login {
		show(ui, p.paste, false);
	}
}

/// Builds the parts into the card and hooks their controls.
fn build(cx: &mut Cx<'_>, rc: &Rc<RefCell<Inner>>, [el, card, head, body]: [NodeId; 4]) -> Parts {
	let ui = &mut *cx.ui;
	let div = |ui: &mut UiDoc, class: &str| {
		let d = ui.create(Tag::Div);
		ui.add_class(d, class);
		d
	};
	let button = |ui: &mut UiDoc, class: &str| {
		let b = ui.create(Tag::Button);
		ui.add_class(b, class);
		ui.add_class(b, "tp-press");
		ui.add_class(b, "tp-btn");
		ui.add_class(b, "sf-hidden");
		b
	};
	// The title over its subtitle: a button to the head's drag (one target
	// of both lines), so holding it reaches its own handler.
	let ht = div(ui, "pp-ht");
	ui.set_attr(ht, "role", "button");
	let title = ui.create(Tag::Span);
	ui.add_class(title, "pp-title");
	let sub = ui.create(Tag::Span);
	ui.add_class(sub, "pp-sub");
	ui.append(ht, title);
	ui.append(ht, sub);
	let lead = button(ui, "pp-lead");
	let trail = button(ui, "pp-trail");
	let first = ui.children(head).first().copied();
	ui.insert_before(head, lead, first);
	ui.append(head, ht);
	ui.append(head, trail);
	let chips = div(ui, "pp-chips");
	ui.add_class(chips, "sf-hidden");
	ui.insert_before(card, chips, Some(body));
	let pull = div(ui, "pp-pull");
	ui.set_attr(pull, "aria-hidden", "true");
	ui.insert_before(card, pull, Some(body));
	let h1 = div(ui, "pp-h1");
	ui.add_class(h1, "sf-deco");
	ui.add_class(h1, "sf-hidden");
	let bar = div(ui, "pp-bar");
	ui.add_class(bar, "sf-hidden");
	let more = button(ui, "pp-more");
	ui.set_attr(more, "aria-label", tr!("panels_phone.more"));
	chips::set_icon(ui, more, Some(Icon::More));
	let quiet = button(ui, "pp-quiet");
	let go = button(ui, "pp-go");
	ui.append(bar, more);
	ui.append(bar, quiet);
	ui.append(bar, go);
	ui.append(card, bar);
	let dim = div(ui, "pp-dim");
	ui.add_class(dim, "sf-hidden");
	let menu = div(ui, "pp-menu");
	ui.set_attr(menu, "role", "menu");
	ui.add_class(menu, "sf-hidden");
	let rows = std::array::from_fn(|_| {
		let r = ui.create(Tag::Button);
		ui.add_class(r, "pp-row");
		ui.add_class(r, "tp-press");
		ui.set_attr(r, "role", "menuitem");
		ui.append(menu, r);
		r
	});
	ui.append(card, dim);
	ui.append(card, menu);
	let paste = button(ui, "pp-paste");
	ui.add_class(paste, "sf-deco");
	ui.set_text(paste, &tr!("panels_phone.paste"));
	let p = Parts {
		el,
		card,
		body,
		title,
		sub,
		lead,
		trail,
		chips,
		h1,
		bar,
		more,
		quiet,
		go,
		dim,
		menu,
		rows,
		paste,
	};
	let pick = |f: fn(&Inner) -> Option<Act>| {
		let rc = Rc::clone(rc);
		move |st: &mut State, ui: &mut UiDoc, ev: &mut Event| {
			ev.stop();
			let act = f(&rc.borrow());
			if let Some(act) = act {
				run(st, ui, &rc, p, &act);
			}
		}
	};
	cx.on(lead, EventKind::Click, pick(|i| i.lead.clone()));
	cx.on(trail, EventKind::Click, pick(|i| i.trail.clone()));
	cx.on(go, EventKind::Click, pick(|i| i.go.clone()));
	cx.on(quiet, EventKind::Click, pick(|i| i.quiet.clone()));
	let r = Rc::clone(rc);
	cx.on(more, EventKind::Click, move |_st, ui, ev| {
		ev.stop();
		let rows = r.borrow().more.clone();
		open_menu(ui, &r, p, rows, None);
	});
	let r = Rc::clone(rc);
	cx.on(dim, EventKind::Click, move |_st, ui, ev| {
		ev.stop();
		close_menu(ui, &mut r.borrow_mut(), p);
	});
	for (i, row) in rows.into_iter().enumerate() {
		let r = Rc::clone(rc);
		cx.on(row, EventKind::Click, move |st, ui, ev| {
			ev.stop();
			let act = {
				let mut inner = r.borrow_mut();
				let act = inner.menu.get(i).map(|row| row.act.clone());
				close_menu(ui, &mut inner, p);
				act
			};
			if let Some(act) = act {
				run(st, ui, &r, p, &act);
			}
		});
	}
	pull_to_refresh(cx, rc, card, body, pull);
	// Holding the title refreshes (usage), as a pull does.
	let r = Rc::clone(rc);
	cx.on(ht, EventKind::PointerDown, move |st, _ui, ev| {
		if ev.button != PointerButton::Secondary {
			return;
		}
		let Some(id) = r.borrow().refresh.clone() else {
			return;
		};
		ev.stop();
		ev.prevent();
		st.event(json!({ "ev": "action", "id": id, "act": "refresh" }));
		st.out.push(Output::Haptic(Haptic::Light));
	});
	p
}

/// Hooks pull to refresh on a panel's `body` (usage, while omp offers
/// Refresh): a press at the top of the scroll pulled down shows `pull`
/// (`.pp-pulling`, its height `--pp-pull` on `card`) saying what a release
/// does; armed past [`PULL`] (`.pp-armed`, a selection haptic), the release
/// runs Refresh, as its button in the head does.
///
/// A finger would pan the body instead (a pan cancels its press), so while
/// the body rests at its top it takes no vertical pans (`.pp-top`:
/// `touch-action: pan-x`) and a press's moves come here: down they pull,
/// up they scroll the body, which hands pans back to the engine once off
/// the top ([`pull_top`]).
fn pull_to_refresh(
	cx: &mut Cx<'_>,
	rc: &Rc<RefCell<Inner>>,
	card: NodeId,
	body: NodeId,
	pull: NodeId,
) {
	// Where a pull started (px), once it is one.
	let from: Rc<Cell<Option<f32>>> = Rc::new(Cell::new(None));
	let set = move |ui: &mut UiDoc, dy: f32| {
		let shown = (dy * 0.5).clamp(0.0, PULL_SHOWN);
		ui.style(card).var("--pp-pull", Length::Px(shown));
		ui.toggle_class(card, "pp-pulling", dy > 0.0);
		let armed = dy >= PULL;
		if ui.has_class(card, "pp-armed") != armed {
			ui.toggle_class(card, "pp-armed", armed);
			ui.set_text(
				pull,
				&if armed {
					tr!("panels_phone.release_to_refresh")
				} else {
					tr!("panels_phone.pull_to_refresh")
				},
			);
			return armed;
		}
		false
	};
	let (r, f) = (Rc::clone(rc), Rc::clone(&from));
	cx.on(body, EventKind::PointerDown, move |_st, ui, ev| {
		let at_top = ui.node(body).scroll[1] <= 0.5;
		if ev.button == PointerButton::Primary && at_top && r.borrow().refresh.is_some() {
			f.set(Some(ev.y));
			ui.set_text(pull, &tr!("panels_phone.pull_to_refresh"));
		}
	});
	let f = Rc::clone(&from);
	cx.on(body, EventKind::PointerMove, move |st, ui, ev| {
		let Some(y0) = f.get() else { return };
		let dy = (ev.y - y0) / st.zoom.max(0.01);
		if dy < 0.0 && !ui.has_class(card, "pp-pulling") {
			// Up: the content scrolls, by hand while the body takes no pans.
			if ui.has_class(body, "pp-top") {
				ev.prevent();
				ui.set_scroll(body, 0.0, -dy);
			} else {
				f.set(None);
			}
			return;
		}
		ev.prevent();
		if set(ui, dy.max(0.0)) {
			st.out.push(Output::Haptic(Haptic::Selection));
		}
	});
	let (r, f) = (Rc::clone(rc), Rc::clone(&from));
	cx.on(body, EventKind::Scroll, move |_st, ui, _ev| {
		// A press scrolling by hand keeps the body as it was until it lifts.
		if f.get().is_none() {
			pull_top(ui, body, r.borrow().refresh.is_some());
		}
	});
	for kind in [EventKind::PointerUp, EventKind::PointerCancel] {
		let (r, f) = (Rc::clone(rc), Rc::clone(&from));
		cx.on(body, kind, move |st, ui, ev| {
			if f.take().is_none() {
				return;
			}
			let armed = ui.has_class(card, "pp-armed");
			set(ui, 0.0);
			let id = r.borrow().refresh.clone();
			pull_top(ui, body, id.is_some());
			if ev.kind == EventKind::PointerUp
				&& armed
				&& let Some(id) = id
			{
				st.event(json!({ "ev": "action", "id": id, "act": "refresh" }));
				st.out.push(Output::Haptic(Haptic::Light));
			}
		});
	}
}

/// Marks `body` `.pp-top` while it can pull (`refresh`) and rests at its
/// top: a finger's vertical moves come to [`pull_to_refresh`] there.
fn pull_top(ui: &mut UiDoc, body: NodeId, refresh: bool) {
	let top = refresh && ui.node(body).scroll[1] <= 0.5;
	if ui.has_class(body, "pp-top") != top {
		ui.toggle_class(body, "pp-top", top);
	}
}

/// Shows or hides `el`.
fn show(ui: &mut UiDoc, el: NodeId, on: bool) {
	ui.toggle_class(el, "sf-hidden", !on);
}

/// Sets the head's title and subtitle.
fn heading(ui: &mut UiDoc, p: Parts, title: &str, sub: &str) {
	if ui.text_content(p.title) != title {
		ui.set_text(p.title, title);
	}
	if ui.text_content(p.sub) != sub {
		ui.set_text(p.sub, sub);
	}
	show(ui, p.sub, !sub.is_empty());
}

/// Sets a control's label when it changed.
fn label(ui: &mut UiDoc, el: NodeId, text: &str) {
	if ui.text_content(el) != text {
		ui.set_text(el, text);
	}
}

/// Runs `act`.
fn run(st: &mut State, ui: &mut UiDoc, rc: &Rc<RefCell<Inner>>, p: Parts, act: &Act) {
	match act {
		Act::Activate { list, item } => {
			st.event(json!({ "ev": "activate", "id": list, "item": item }));
			st.out.push(Output::Haptic(Haptic::Success));
		},
		Act::Action { id, act } => {
			st.event(json!({ "ev": "action", "id": id, "act": act }));
		},
		Act::Note { toc, item } => {
			// omp notes the section its Contents has selected on `a`.
			st.event(json!({ "ev": "select", "id": toc, "item": item }));
			let weak = rc.borrow().state.clone();
			ui.after_for(p.el, NOTE_KEY_MS, move |ui| {
				if let Some(rc) = weak.upgrade()
					&& let Ok(mut st) = rc.try_borrow_mut()
				{
					st.out.push(Output::Typed("a".to_owned()));
					st.dirty = true;
				}
				let now = ui.now;
				ui.wake_at(now);
			});
		},
		Act::Copy { text, node } => {
			st.out
				.push(Output::Copy { text: text.clone(), node: Some(node.clone()) });
		},
		Act::CopyOpen { code, href } => {
			st.out.push(Output::Copy { text: code.clone(), node: None });
			st.out
				.push(Output::Open { target: href.clone(), mods: Modifiers::default() });
			st.out.push(Output::Haptic(Haptic::Success));
		},
		Act::Open { href } => {
			st.out
				.push(Output::Open { target: href.clone(), mods: Modifiers::default() });
		},
		Act::Escape => st.out.push(Output::Escape),
		Act::Paste { field } => {
			let zoom = st.zoom.max(0.01);
			let r = ui.rect_now(*field).raw();
			ui.show_edit_menu(EditMenu {
				rect: aiden_ui::gfx::Rect::from_origin_size(r.origin() / zoom, r.size() / zoom),
				paste: true,
				..EditMenu::default()
			});
		},
	}
}

/// Replaces `parent`'s children cleanly using `reconcile_children`.
fn replace_children(ui: &mut UiDoc, parent: NodeId, children: Vec<NodeId>) {
	#[derive(Clone, Copy, PartialEq, Eq, Hash)]
	struct Slot(u64, usize);
	struct Seq(u64);
	let seq = if let Some(s) = ui.state_mut::<Seq>(parent) {
		s.0 = s.0.wrapping_add(1);
		s.0
	} else {
		ui.set_state(parent, Seq(1));
		1
	};
	ui.reconcile_children(
		parent,
		children
			.into_iter()
			.enumerate()
			.map(|(i, c)| (parent, Slot(seq, i), c)),
		|doc, p, _, &c| {
			doc.append(p, c);
			c
		},
		|_, _, _, _| {},
	);
}

/// Opens the menu with `rows`: over the footer, or `top` CSS px down the
/// card (under a long press).
fn open_menu(ui: &mut UiDoc, rc: &Rc<RefCell<Inner>>, p: Parts, rows: Vec<Row>, top: Option<f32>) {
	if rows.is_empty() {
		return;
	}
	for (i, &el) in p.rows.iter().enumerate() {
		let row = rows.get(i);
		show(ui, el, row.is_some());
		let Some(row) = row else { continue };
		let mut parts = Vec::with_capacity(3);
		let label = ui.create(Tag::Span);
		ui.add_class(label, "pp-row-l");
		ui.set_text(label, &row.label);
		parts.push(label);
		if let Some(detail) = &row.detail {
			let d = ui.create(Tag::Span);
			ui.add_class(d, "pp-row-d");
			ui.set_text(d, detail);
			parts.push(d);
		}
		if let Some(icon) = row.icon {
			let ic = ui.create(Tag::Span);
			ui.add_class(ic, "pp-row-ic");
			chips::set_icon(ui, ic, Some(icon));
			parts.push(ic);
		}
		replace_children(ui, el, parts);
	}
	let style = top.map_or_else(InlineStyle::new, |top| {
		InlineStyle::new().with(aiden_ui::css::Property::Top, top.max(0.0))
	});
	ui.set_style(p.menu, style);
	ui.toggle_class(p.menu, "at-foot", top.is_none());
	show(ui, p.menu, true);
	show(ui, p.dim, true);
	rc.borrow_mut().menu = rows;
}

/// Closes the menu.
fn close_menu(ui: &mut UiDoc, inner: &mut Inner, p: Parts) {
	show(ui, p.menu, false);
	show(ui, p.dim, false);
	inner.menu.clear();
}

/// The first node under `node` (itself included) whose role is `role`.
fn find<'a>(doc: &'a Document, node: &'a Node, role: &str) -> Option<&'a Node> {
	if Props(node.props()).str("role") == Some(role) {
		return Some(node);
	}
	doc.children(node).find_map(|kid| find(doc, kid, role))
}

/// Every node under `node` whose role is `role`, in document order.
fn find_all<'a>(doc: &'a Document, node: &'a Node, role: &str, out: &mut Vec<&'a Node>) {
	if Props(node.props()).str("role") == Some(role) {
		out.push(node);
	}
	for kid in doc.children(node) {
		find_all(doc, kid, role, out);
	}
}

/// The `omp.btn` under `node` whose click action is `act`.
fn button_for<'a>(doc: &'a Document, node: &'a Node, act: &str) -> Option<&'a Node> {
	let p = Props(node.props());
	if p.str("role") == Some("omp.btn") && p.obj("actions").and_then(|a| a.str("click")) == Some(act)
	{
		return Some(node);
	}
	doc.children(node).find_map(|kid| button_for(doc, kid, act))
}

/// The text a node shows: its spans or `text`, else its children's.
fn shown(doc: &Document, node: &Node) -> String {
	let own = text::plain(&Props(node.props()).spans_or_text());
	if !own.is_empty() {
		return own;
	}
	doc.children(node)
		.map(|kid| shown(doc, kid))
		.filter(|t| !t.is_empty())
		.collect::<Vec<_>>()
		.join(" ")
}

/// The element node `id` draws in, when drawn.
fn el_of(st: &State, id: &str) -> Option<NodeId> {
	st.nodes.get(id).map(|m| m.el)
}

/// The last `/`-separated part of an id.
fn leaf(id: &str) -> &str {
	id.rsplit('/').next().unwrap_or(id)
}

// ---------------------------------------------------------------- plan

/// The menu row an exit's label becomes: a parenthesized tail (`(~18k /
/// 200k)`) as its detail line, Refine with an ellipsis (it asks for more).
fn exit_row(label: &str, act: Act) -> Row {
	let (label, detail) = match label.strip_suffix(')').and_then(|l| l.rsplit_once(" (")) {
		Some((head, tail)) => (head.to_owned(), Some(tr!("panels_phone.plan_tokens", used = tail))),
		None => (label.to_owned(), None),
	};
	let label = if label.starts_with("Refine") {
		format!("{label}…")
	} else {
		label
	};
	let icon = label.starts_with("Refine").then_some(Icon::Pen);
	Row { label, detail, icon, act }
}

/// The plan prompt (`Plan mode — next step`) as the head's subtitle.
fn plan_sub(prompt: &str) -> String {
	prompt.replace(" — ", " · ").to_lowercase()
}

/// Plan review.
fn plan(cx: &mut Cx<'_>, node: &Node, rc: &Rc<RefCell<Inner>>, inner: &mut Inner, p: Parts) {
	let doc = cx.doc();
	let prompt = find(doc, node, "omp.plan.prompt").map(|n| shown(doc, n));
	heading(cx.ui, p, &tr!("panels_phone.plan"), &plan_sub(prompt.as_deref().unwrap_or_default()));
	inner.trail = Some(Act::Escape);
	label(cx.ui, p.trail, &tr!("panels_phone.later"));
	// The plan's own heading tops the reading column.
	let title = text::plain(&Props(node.props()).text("head"));
	label(cx.ui, p.h1, &title);
	show(cx.ui, p.h1, !title.is_empty());
	if ui_first(cx.ui, p.body) != Some(p.h1) {
		let first = cx.ui.children(p.body).first().copied();
		cx.ui.insert_before(p.body, p.h1, first);
	}
	// The exits: the first is the pill, the rest and Copy plan sit behind ⋯.
	if let Some(options) = find(doc, node, "omp.plan.options") {
		let list = options.id().to_owned();
		let exits: Vec<(String, String)> = doc
			.children(options)
			.filter(|n| !Props(n.props()).flag("disabled"))
			.map(|n| (n.id().to_owned(), text::plain(&Props(n.props()).text("label"))))
			.collect();
		if let Some(((first, hero), rest)) = exits.split_first() {
			inner.go = Some(Act::Activate { list: list.clone(), item: first.clone() });
			label(cx.ui, p.go, hero);
			inner.more = rest
				.iter()
				.map(|(item, l)| exit_row(l, Act::Activate { list: list.clone(), item: item.clone() }))
				.collect();
		}
		if let Some(copy) = button_for(doc, node, "copyPlan") {
			inner.more.push(Row {
				label:  tr!("panels_phone.copy_plan").into_owned(),
				detail: None,
				icon:   Some(Icon::Copy),
				act:    Act::Action { id: copy.id().to_owned(), act: "copyPlan".to_owned() },
			});
		}
	}
	// Chips for the Contents' top level, each with its ✎ count.
	let toc = find(doc, node, "omp.plan.toc");
	let items: Vec<(String, String, String)> = toc.map_or_default(|toc| {
		doc.children(toc)
			.filter(|n| Props(n.props()).str("role") == Some("omp.plan.toc.depth0"))
			.map(|n| {
				let p = Props(n.props());
				(n.id().to_owned(), text::plain(&p.text("label")), text::plain(&p.text("value")))
			})
			.collect()
	});
	let labels: Vec<String> = items
		.iter()
		.map(|(id, l, n)| format!("{id}\u{0}{l}\u{0}{n}"))
		.collect();
	let toc_id = toc.map(|t| t.id().to_owned());
	if labels != inner.chips {
		let mut els = Vec::with_capacity(items.len());
		for (_, l, n) in &items {
			let chip = cx.ui.create(Tag::Button);
			cx.ui.add_class(chip, "pp-chip");
			cx.ui.add_class(chip, "tp-press");
			cx.ui.add_class(chip, "tp-btn");
			let t = cx.ui.create(Tag::Span);
			cx.ui.set_text(t, l);
			cx.ui.append(chip, t);
			if !n.is_empty() {
				let c = cx.ui.create(Tag::Span);
				cx.ui.add_class(c, "pp-chip-n");
				cx.ui.set_text(c, n);
				cx.ui.append(chip, c);
			}
			els.push(chip);
		}
		replace_children(cx.ui, p.chips, els.clone());
		for (&chip, (item, ..)) in els.iter().zip(&items) {
			let r = Rc::clone(rc);
			let (toc, item) = (toc_id.clone(), item.clone());
			cx.on(chip, EventKind::Click, move |st, ui, ev| {
				ev.stop();
				let target = r
					.borrow()
					.sections
					.iter()
					.find(|s| s.chip == Some(chip))
					.map(|s| s.el);
				if let Some(el) = target {
					jump(ui, st.zoom, p, el);
				} else if let Some(toc) = &toc {
					// A `doc` body has no section elements: omp jumps the doc
					// to the heading its Contents selects.
					st.event(json!({ "ev": "select", "id": toc, "item": item }));
				}
			});
		}
		inner.chips = labels;
	}
	show(cx.ui, p.chips, !items.is_empty());
	// The sections: chips by their Contents item (`h<N>` lists `s<N>`).
	let chip_els = cx.ui.children(p.chips).to_vec();
	let body = find(doc, node, "omp.plan.body");
	let mut sections = Vec::new();
	let mut notes = Vec::new();
	if let Some(body) = body {
		for s in doc.children(body) {
			// A `doc` selects and offers Comment and Copy itself.
			if s.kind() == Kind::Doc {
				continue;
			}
			let Some(el) = el_of(cx.st, s.id()) else {
				continue;
			};
			let n = leaf(s.id()).strip_prefix('s');
			let at = items
				.iter()
				.position(|(id, ..)| n.is_some_and(|n| leaf(id).strip_prefix('h') == Some(n)));
			let note = at
				.zip(toc_id.as_ref())
				.map(|(at, toc)| Act::Note { toc: toc.clone(), item: items[at].0.clone() });
			let md = if s.kind() == Kind::Md {
				Some(s)
			} else {
				doc.children(s).find(|k| k.kind() == Kind::Md)
			};
			let copy =
				Act::Copy { text: md.map_or_default(|m| m.text().to_owned()), node: s.id().to_owned() };
			sections.push(Section { el, chip: at.and_then(|at| chip_els.get(at).copied()) });
			notes.push((el, note, copy));
		}
	}
	// A long press on a section: Add note · Copy.
	for &(el, ..) in &notes {
		if inner.hooked.contains(&el) {
			continue;
		}
		inner.hooked.push(el);
		cx.ui.add_class(el, "pp-holds");
		let r = Rc::clone(rc);
		cx.on(el, EventKind::PointerDown, move |st, ui, ev| {
			if ev.button != PointerButton::Secondary {
				return;
			}
			let rows = {
				let inner = r.borrow();
				let Some((_, note, copy)) = inner.notes.iter().find(|(e, ..)| *e == el) else {
					return;
				};
				let mut rows = Vec::with_capacity(2);
				if let Some(note) = note {
					rows.push(Row {
						label:  tr!("list.add_note").into_owned(),
						detail: None,
						icon:   Some(Icon::Pen),
						act:    note.clone(),
					});
				}
				rows.push(Row {
					label:  tr!("panels_phone.copy").into_owned(),
					detail: None,
					icon:   Some(Icon::Copy),
					act:    copy.clone(),
				});
				rows
			};
			ev.stop();
			ev.prevent();
			st.out.push(Output::Haptic(Haptic::Medium));
			let top = (ev.y - ui.rect_now(p.card).raw().y) / st.zoom.max(0.01);
			open_menu(ui, &r, p, rows, Some(top));
		});
	}
	inner
		.hooked
		.retain(|el| notes.iter().any(|(e, ..)| e == el));
	inner.sections = sections;
	inner.notes = notes;
	if !inner.hooked.is_empty() && !cx.ui.has_class(p.body, "pp-read") {
		cx.ui.add_class(p.body, "pp-read");
		let r = Rc::clone(rc);
		cx.on(p.body, EventKind::Scroll, move |_st, ui, ev| {
			if ev.target == p.body {
				reading(ui, &r.borrow(), p);
			}
		});
	}
	reading(cx.ui, inner, p);
}

/// The body's first child.
fn ui_first(ui: &UiDoc, el: NodeId) -> Option<NodeId> {
	ui.children(el).first().copied()
}

/// Scrolls the reading column to section `el`.
fn jump(ui: &mut UiDoc, zoom: f32, p: Parts, el: NodeId) {
	// A section just drawn has no committed layout: take its place up once
	// the frame lays out, then read the boxes the host published.
	ui.after_layout(p.body, move |ui| {
		let top = ui.offset_in(el, p.body)[1] - 8.0 * zoom;
		ui.scroll_to(p.body, 0.0, top.max(0.0), ScrollBehavior::Smooth);
	});
}

/// Tints the chip of the section being read: the last one whose top is
/// above a third of the column.
fn reading(ui: &mut UiDoc, inner: &Inner, p: Parts) {
	let b = ui.rect_now(p.body).raw();
	let line = b.y + b.h / 3.0;
	let at = inner
		.sections
		.iter()
		.filter(|s| s.chip.is_some())
		.take_while(|s| ui.rect_now(s.el).raw().y <= line)
		.last()
		.or_else(|| inner.sections.iter().find(|s| s.chip.is_some()))
		.and_then(|s| s.chip);
	for chip in ui.children(p.chips).to_vec() {
		let on = Some(chip) == at;
		if ui.has_class(chip, "on") != on {
			ui.toggle_class(chip, "on", on);
			if on {
				ui.scroll_into_view(chip, ScrollBlock::Nearest);
			}
		}
	}
}

// ---------------------------------------------------------------- usage

/// Usage and quotas.
fn usage(cx: &mut Cx<'_>, node: &Node, rc: &Rc<RefCell<Inner>>, inner: &mut Inner, p: Parts) {
	let doc = cx.doc();
	// The subtitle holds omp's own freshness row (it ticks), not text.
	label(cx.ui, p.title, &tr!("panels_phone.usage"));
	let head = find(doc, node, "omp.usage.head");
	inner.refresh = head
		.and_then(|h| button_for(doc, h, "refresh"))
		.map(|n| n.id().to_owned());
	pull_top(cx.ui, p.body, inner.refresh.is_some());
	if let Some(ht) = cx.ui.parent(p.title) {
		cx.ui.toggle_class(ht, "pp-holds", inner.refresh.is_some());
	}
	// "Updated … ago" (or the refresh under way) moves under the title.
	let checked = head
		.and_then(|h| doc.children(h).find(|n| leaf(n.id()) == "checked"))
		.and_then(|n| el_of(cx.st, n.id()));
	if let Some(el) = checked
		&& cx.ui.parent(el) != Some(p.sub)
	{
		cx.ui.append(p.sub, el);
	}
	show(cx.ui, p.sub, checked.is_some());
	// A switch of the segmented control ticks.
	let tabs = head.and_then(|h| doc.children(h).find(|n| n.kind() == Kind::Tabs));
	inner.tabs = tabs.map(|t| t.id().to_owned());
	let active = tabs
		.and_then(|t| Props(t.props()).str("active"))
		.map(str::to_owned);
	if inner.active.is_some() && inner.active != active {
		cx.st.out.push(Output::Haptic(Haptic::Selection));
	}
	inner.active = active;
	// Provider rows open Details at their report.
	let mut providers = Vec::new();
	find_all(doc, node, "omp.usage.provider", &mut providers);
	for prov in providers {
		let Some(el) = el_of(cx.st, prov.id()) else {
			continue;
		};
		if inner.hooked.contains(&el) {
			continue;
		}
		inner.hooked.push(el);
		cx.ui.add_class(el, "pp-prov");
		cx.ui.add_class(el, "tp-press");
		let report = format!("{}/{}", tabs_root(prov.id()), leaf(prov.id()));
		let r = Rc::clone(rc);
		cx.on(el, EventKind::Click, move |st, _ui, ev| {
			let mut inner = r.borrow_mut();
			let Some(tabs) = inner.tabs.clone() else {
				return;
			};
			ev.stop();
			st.event(json!({ "ev": "select", "id": tabs, "item": "detail" }));
			inner.reveal = Some(report.clone());
		});
	}
	if let Some(id) = inner.reveal.clone()
		&& let Some(el) = el_of(cx.st, &id)
	{
		inner.reveal = None;
		let zoom = cx.st.zoom;
		jump(cx.ui, zoom, p, el);
	}
}

/// The Details report id of an Overview provider row id
/// (`0.overview/quotas/anthropic` → `0.detail`).
fn tabs_root(provider: &str) -> String {
	let root = provider.split('/').next().unwrap_or(provider);
	let base = root.rsplit_once('.').map_or(root, |(b, _)| b);
	format!("{base}.detail")
}

// ---------------------------------------------------------------- sign-in

/// The provider a sign-in head names (`Sign in to GitHub Copilot`).
fn provider(head: &str) -> &str {
	head.strip_prefix("Sign in to ").unwrap_or(head)
}

/// Provider sign-in.
fn login(cx: &mut Cx<'_>, node: &Node, rc: &Rc<RefCell<Inner>>, inner: &mut Inner, p: Parts) {
	let doc = cx.doc();
	let head = text::plain(&Props(node.props()).text("head"));
	let who = provider(&head).to_owned();
	heading(cx.ui, p, &tr!("panels_phone.sign_in"), &who);
	inner.lead =
		Some(button_for(doc, node, "cancel").map_or(Act::Escape, |c| Act::Action {
			id:  c.id().to_owned(),
			act: "cancel".to_owned(),
		}));
	label(cx.ui, p.lead, &tr!("panels_phone.cancel"));
	let open = button_for(doc, node, "open")
		.and_then(|n| Props(n.props()).str("href"))
		.map(str::to_owned);
	let code = find(doc, node, "omp.login.code");
	let submit = button_for(doc, node, "submit");
	if let Some(submit) = submit {
		inner.go = Some(Act::Action { id: submit.id().to_owned(), act: "submit".to_owned() });
		label(cx.ui, p.go, &tr!("panels_phone.continue"));
		if let Some(href) = &open {
			inner.quiet = Some(Act::Open { href: href.clone() });
			label(cx.ui, p.quiet, &tr!("panels_phone.open_page"));
		}
	} else if let Some(href) = &open {
		let (text, act) = match code.and_then(|c| Props(c.props()).str("href")) {
			Some(code) => {
				let short = who.split_whitespace().next().unwrap_or("page");
				(tr!("panels_phone.copy_open_code", site = short), Act::CopyOpen {
					code: code.to_owned(),
					href: href.clone(),
				})
			},
			None => {
				(tr!("panels_phone.open_sign_in_page").into_owned(), Act::Open { href: href.clone() })
			},
		};
		inner.go = Some(act);
		label(cx.ui, p.go, &text);
	}
	// A tap on the code copies it (what omp's `copy` does) and says so under
	// it for 2 s: the one confirmation, so the copy skips the host's chip
	// (`node: None`) and the code's own handler.
	if let Some(code) = code {
		inner.code = Props(code.props())
			.str("href")
			.map_or_else(|| view::copy_text(doc, code), str::to_owned);
	}
	if let Some(code) = code
		&& let Some(el) = el_of(cx.st, code.id())
		&& !inner.hooked.contains(&el)
	{
		inner.hooked.push(el);
		cx.ui.add_class(el, "tp-press");
		let weak = Rc::downgrade(rc);
		cx.on_capture(el, EventKind::Click, move |st, ui, ev| {
			let Some(r) = weak.upgrade() else { return };
			ev.stop();
			let text = r.borrow().code.clone();
			st.out.push(Output::Copy { text, node: None });
			st.out.push(Output::Haptic(Haptic::Success));
			ui.add_class(el, "pp-copied");
			ui.after_for(el, COPIED_MS, move |ui| {
				if ui.contains(el) {
					ui.remove_class(el, "pp-copied");
				}
			});
		});
	}
	// A browser flow's field gets a Paste button beside its label.
	let field = open
		.as_ref()
		.and_then(|_| find(doc, node, "omp.login.prompt"))
		.and_then(|prompt| {
			let input = find_kind(doc, prompt, Kind::Input)?;
			Some((el_of(cx.st, prompt.id())?, el_of(cx.st, input.id())?))
		});
	inner.field = field.map(|(_, input)| input);
	match field {
		Some((prompt, _)) => {
			if cx.ui.parent(p.paste) != Some(prompt) {
				cx.ui.append(prompt, p.paste);
			}
			show(cx.ui, p.paste, true);
			if !inner.hooked.contains(&p.paste) {
				inner.hooked.push(p.paste);
				let r = Rc::clone(rc);
				cx.on(p.paste, EventKind::Click, move |st, ui, ev| {
					ev.stop();
					let field = r.borrow().field;
					if let Some(field) = field {
						run(st, ui, &r, p, &Act::Paste { field });
					}
				});
			}
		},
		None => show(cx.ui, p.paste, false),
	}
	// A stage that finished well ticks.
	let mut done = Vec::new();
	find_all(doc, node, "omp.login.done", &mut done);
	let ok = done
		.iter()
		.filter(|n| Props(n.props()).str("tone").is_none())
		.count();
	if ok > inner.done {
		cx.st.out.push(Output::Haptic(Haptic::Success));
	}
	inner.done = ok;
}

/// The first node of `kind` under `node`.
fn find_kind<'a>(doc: &'a Document, node: &'a Node, kind: Kind) -> Option<&'a Node> {
	if node.kind() == kind {
		return Some(node);
	}
	doc.children(node).find_map(|kid| find_kind(doc, kid, kind))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn exit_rows_split_their_detail_and_mark_refine() {
		let act = Act::Escape;
		let keep = exit_row("Approve and keep context (~18k / 200k)", act.clone());
		assert_eq!(keep.label, "Approve and keep context");
		assert_eq!(keep.detail.as_deref(), Some("~18k / 200k tokens"));
		let refine = exit_row("Refine plan", act.clone());
		assert_eq!(refine.label, "Refine plan…");
		assert_eq!(refine.icon, Some(Icon::Pen));
		assert_eq!(exit_row("Save and quit", act).detail, None);
	}

	#[test]
	fn plan_prompt_reads_as_a_mono_subtitle() {
		assert_eq!(plan_sub("Plan mode — next step"), "plan mode · next step");
	}

	#[test]
	fn provider_rows_find_their_report() {
		assert_eq!(tabs_root("0.overview/quotas/anthropic"), "0.detail");
		assert_eq!(provider("Sign in to GitHub Copilot"), "GitHub Copilot");
	}
}
