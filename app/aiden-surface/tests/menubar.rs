//! `menubar`: titles open their menus, hovering switches while one is open,
//! picks and outside presses close it, and a changed `open` wins.

use serde_json::{Value, json};
use aiden_ui::NodeId;

use crate::support::{Pane, apc};

/// A File / Edit / View bar.
fn bar(props: Value) -> Value {
	let mut p = json!({"menus": [
		{"id": "file", "label": "File", "items": [
			{"id": "new", "label": "New", "keys": ["cmd", "N"]},
			{"id": "open", "label": "Open…"},
		]},
		{"id": "edit", "label": "Edit", "items": [{"id": "undo", "label": "Undo"}]},
		{"id": "view", "label": "View", "items": [
			{"id": "sidebar", "label": "Sidebar", "checked": true},
			{"id": "zoom", "label": "Zoom in"},
		]},
	]});
	if let (Some(p), Some(extra)) = (p.as_object_mut(), props.as_object()) {
		p.extend(extra.clone());
	}
	json!({"id": "bar", "k": "menubar", "p": p})
}

/// A line above the bar: somewhere outside its menus to press.
fn above() -> Value {
	json!({"id": "t", "k": "text", "p": {"text": "elsewhere"}})
}

impl Pane {
	/// Menu `menu`'s box (`span.sf-mb-menu`).
	fn wrap(&self, menu: &str) -> NodeId {
		let ui = &self.app.ui;
		let bar = self.el("bar").expect("bar drawn");
		ui.children(bar)
			.iter()
			.copied()
			.find(|&n| ui.attr(n, "data-menu").and_then(|v| v.text()).as_deref() == Some(menu))
			.expect("menu drawn")
	}

	fn title(&self, menu: &str) -> NodeId {
		self.child(self.wrap(menu), "sf-mb-title")
	}

	/// The menus drawn open.
	fn open_menus(&self) -> Vec<String> {
		let ui = &self.app.ui;
		let bar = self.el("bar").expect("bar drawn");
		ui.children(bar)
			.iter()
			.copied()
			.filter(|&n| ui.has_class(n, "open"))
			.filter_map(|n| {
				ui.attr(n, "data-menu")
					.and_then(|v| v.text())
					.map(|v| v.to_string())
			})
			.collect()
	}

	fn hover(&mut self, el: NodeId) {
		let r = self.app.ui.rect(el).raw();
		self.move_to(r.center());
	}
}

fn toggle(item: &str, open: bool) -> Value {
	json!({"ev": "toggle", "id": "bar", "item": item, "open": open, "sf": "s1"})
}

#[test]
fn a_title_opens_its_menu_and_a_row_sends_its_action() {
	let mut pane = Pane::new();
	pane.main(&[bar(json!({}))]);
	assert!(pane.open_menus().is_empty());
	let file = pane.title("file");
	pane.click(file);
	assert_eq!(pane.open_menus(), ["file"], "open before the sync");
	pane.sync();
	assert_eq!(pane.events(), [toggle("file", true)]);
	let new = pane.row("new");
	pane.click(new);
	assert!(pane.open_menus().is_empty(), "a pick closes the menu");
	pane.sync();
	assert_eq!(pane.events(), [
		json!({"ev": "action", "id": "bar", "act": "new", "item": "file", "sf": "s1"}),
		toggle("file", false),
	]);
}

#[test]
fn a_check_row_reports_its_new_state() {
	let mut pane = Pane::new();
	pane.main(&[bar(json!({"open": "view"}))]);
	let row = pane.row("sidebar");
	pane.click(row);
	pane.sync();
	assert_eq!(
		pane.events()[0],
		json!({
			"ev": "action", "id": "bar", "act": "sidebar", "item": "view", "checked": false, "sf": "s1"
		})
	);
}

#[test]
fn while_a_menu_is_open_hovering_another_title_switches_to_it() {
	let mut pane = Pane::new();
	pane.main(&[bar(json!({}))]);
	let (file, edit) = (pane.title("file"), pane.title("edit"));
	pane.hover(edit);
	assert!(pane.open_menus().is_empty(), "hover alone opens nothing");
	pane.click(file);
	pane.sync();
	pane.events();
	pane.hover(edit);
	assert_eq!(pane.open_menus(), ["edit"]);
	pane.sync();
	assert_eq!(pane.events(), [toggle("edit", true)]);
	// A click on the open menu's title closes it.
	pane.click(edit);
	assert!(pane.open_menus().is_empty());
	pane.sync();
	assert_eq!(pane.events(), [toggle("edit", false)]);
}

#[test]
fn a_press_outside_the_open_menu_closes_it() {
	let mut pane = Pane::new();
	pane.main(&[above(), bar(json!({}))]);
	let view = pane.title("view");
	pane.click(view);
	pane.sync();
	pane.events();
	let t = pane.el("t").expect("text drawn");
	pane.click(t);
	assert!(pane.open_menus().is_empty());
	pane.sync();
	assert_eq!(pane.events(), [toggle("view", false)]);
}

#[test]
fn a_changed_open_prop_wins_over_the_pointer() {
	let mut pane = Pane::new();
	pane.main(&[above(), bar(json!({"open": "view"}))]);
	assert_eq!(pane.open_menus(), ["view"], "the program opens a menu");
	let t = pane.el("t").expect("text drawn");
	pane.click(t);
	pane.sync();
	assert!(pane.open_menus().is_empty(), "the pointer closed it");
	// Another prop changes, `open` does not: the pointer's choice stands.
	pane.frame(json!([["set", "bar", {"variant": "pill"}]]));
	pane.sync();
	assert!(pane.open_menus().is_empty());
	// The program moves `open`: it wins.
	pane.frame(json!([["set", "bar", {"open": "edit"}]]));
	pane.sync();
	assert_eq!(pane.open_menus(), ["edit"]);
	// The pointer opens another, then the program closes the bar.
	let file = pane.title("file");
	pane.click(file);
	assert_eq!(pane.open_menus(), ["file"]);
	pane.frame(json!([["set", "bar", {"open": null}]]));
	pane.sync();
	assert!(pane.open_menus().is_empty());
	// An `open` naming no menu opens nothing.
	pane.frame(json!([["set", "bar", {"open": "help"}]]));
	pane.sync();
	assert!(pane.open_menus().is_empty());
}

#[test]
fn a_quiet_surface_draws_its_menus_but_does_not_open_them() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [bar(json!({}))]}],
		]}),
	));
	pane.sync();
	let file = pane.title("file");
	pane.click(file);
	assert!(pane.open_menus().is_empty());
	pane.sync();
	assert_eq!(pane.events(), [] as [Value; 0]);
}
