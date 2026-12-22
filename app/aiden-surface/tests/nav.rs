//! `nav`: picking items and sub-items, the program's props winning over the
//! user's local choice, and inert surfaces.

use serde_json::{Value, json};
use aiden_ui::NodeId;
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A nav `nav` with props `p` under a column.
fn nav(p: Value) -> Value {
	json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "nav", "k": "nav", "p": p},
	]}]])
}

fn items() -> Value {
	json!([
		{"id": "overview", "label": "Overview"},
		{"id": "deploys", "label": "Deploys", "items": [
			{"id": "production", "label": "Production", "icon": "rocket"},
			{"id": "previews", "label": "Previews", "detail": 12, "icon": "eye"},
		]},
		{"id": "usage", "label": "Usage", "count": 3},
	])
}

/// The element under nav `nav` whose attribute `attr` is `value`.
fn part(pane: &Pane, attr: &str, value: &str) -> Option<NodeId> {
	let ui = &pane.app.ui;
	let mut stack = vec![pane.el("nav").expect("nav drawn")];
	while let Some(n) = stack.pop() {
		if ui.attr(n, attr).and_then(|v| v.text()).as_deref() == Some(value) {
			return Some(n);
		}
		stack.extend(ui.children(n).iter().copied());
	}
	None
}

/// The open menu's or panel's row whose text starts with `label` (a
/// `pills` menu is the menu helper's, a `links` panel the nav's own).
fn entry(pane: &Pane, label: &str) -> Option<NodeId> {
	let ui = &pane.app.ui;
	let mut stack = vec![pane.el("nav").expect("nav drawn")];
	while let Some(n) = stack.pop() {
		let row = ui
			.attr(n, "role")
			.and_then(|v| v.text())
			.is_some_and(|r| r.starts_with("menuitem"));
		if row
			&& !ui.has_class(n, "sf-nav-item")
			&& ui.text_content(n).trim_start().starts_with(label)
		{
			return Some(n);
		}
		stack.extend(ui.children(n).iter().copied());
	}
	None
}

fn item(pane: &Pane, id: &str) -> NodeId {
	part(pane, "data-item", id).expect("item drawn")
}

fn on(pane: &Pane, id: &str) -> bool {
	pane.app.ui.has_class(item(pane, id), "on")
}

fn events(pane: &mut Pane) -> Vec<Value> {
	pane
		.view
		.take()
		.into_iter()
		.filter_map(|o| match o {
			Output::Event(e) => Some(e),
			_ => None,
		})
		.collect()
}

#[test]
fn a_click_picks_an_item_at_once_and_sends_select() {
	for variant in ["pills", "links"] {
		let mut pane = Pane::new();
		pane.frame(nav(json!({"variant": variant, "items": items(), "active": "overview"})));
		pane.sync();
		assert!(on(&pane, "overview"));
		pane.click(item(&pane, "usage"));
		assert!(on(&pane, "usage"), "{variant}: the pick shows before the program answers");
		assert!(!on(&pane, "overview"));
		assert_eq!(events(&mut pane), [
			json!({"ev": "select", "id": "nav", "item": "usage", "sf": "s1"})
		]);
	}
}

#[test]
fn an_item_with_sub_items_opens_its_menu_and_a_sub_item_is_picked() {
	for variant in ["pills", "links"] {
		let mut pane = Pane::new();
		pane.frame(nav(json!({"variant": variant, "items": items(), "active": "overview"})));
		pane.sync();
		assert!(entry(&pane, "Previews").is_none());
		pane.click(item(&pane, "deploys"));
		assert_eq!(events(&mut pane), [] as [Value; 0], "{variant}: opening sends nothing");
		pane.sync();
		let sub = entry(&pane, "Previews").expect("the menu opened");
		pane.click(sub);
		assert_eq!(events(&mut pane), [
			json!({"ev": "select", "id": "nav", "item": "previews", "sf": "s1"})
		]);
		assert!(entry(&pane, "Previews").is_none(), "{variant}: a pick closes the menu");
		assert!(on(&pane, "deploys"), "{variant}: the parent of the active sub-item is active");
		// A second click on the item closes a menu it opened.
		pane.sync();
		pane.click(item(&pane, "deploys"));
		pane.sync();
		assert!(entry(&pane, "Production").is_some());
		pane.click(item(&pane, "deploys"));
		pane.sync();
		assert!(entry(&pane, "Production").is_none());
	}
}

#[test]
fn the_programs_change_of_active_or_open_wins_over_the_users_pick() {
	let mut pane = Pane::new();
	pane.frame(nav(json!({"items": items(), "active": "overview"})));
	pane.sync();
	pane.click(item(&pane, "usage"));
	pane.sync();
	// The same `active` again keeps the user's pick.
	pane
		.frame(json!([["set", "nav", {"items": items(), "active": "overview", "aria": "Sections"}]]));
	pane.sync();
	assert!(on(&pane, "usage"));
	// A changed `active` wins.
	pane.frame(json!([["set", "nav", {"items": items(), "active": "deploys"}]]));
	pane.sync();
	assert!(on(&pane, "deploys"));
	assert!(!on(&pane, "usage"));
	// `open` opens a menu; the user's close holds until `open` changes.
	pane.frame(json!([["set", "nav", {"items": items(), "active": "deploys", "open": "deploys"}]]));
	pane.sync();
	assert!(entry(&pane, "Production").is_some());
	pane.click(item(&pane, "deploys"));
	pane.sync();
	assert!(entry(&pane, "Production").is_none());
	pane.frame(json!([["set", "nav", {"items": items(), "active": "production", "open": null}]]));
	pane.sync();
	assert!(entry(&pane, "Production").is_none());
	pane.frame(
		json!([["set", "nav", {"items": items(), "active": "production", "open": "deploys"}]]),
	);
	pane.sync();
	assert!(entry(&pane, "Production").is_some(), "the program reopened it");
	assert!(on(&pane, "deploys"), "a sub-item's parent shows active");
}

#[test]
fn a_surface_that_does_not_listen_neither_flips_nor_sends() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [["add", "main", "q", null, {"id": "main", "k": "col", "c": [
			{"id": "nav", "k": "nav", "p": {"items": items(), "active": "overview"}},
		]}]]}),
	));
	pane.sync();
	pane.click(item(&pane, "usage"));
	pane.click(item(&pane, "deploys"));
	pane.sync();
	assert!(on(&pane, "overview"));
	assert!(!on(&pane, "usage"));
	assert!(entry(&pane, "Production").is_none());
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
