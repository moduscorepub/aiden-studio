//! The `breadcrumb` kind: crumbs select, `max` folds the middle into a menu,
//! linked crumbs open on ⌘-click, long labels lose their middle, and a
//! surface that does not listen sends nothing.

use serde_json::{Value, json};
use aiden_ui::{Modifiers, NodeId};
use aiden_surface::Output;

use crate::support::{Pane, apc};

impl Pane {
	/// Every element matching `selector`.
	fn all(&self, selector: &str) -> Vec<NodeId> {
		self.app.ui.query_all(selector).expect("selector")
	}

	/// The one element matching `selector`.
	fn one(&self, selector: &str) -> NodeId {
		let found = self.all(selector);
		assert_eq!(found.len(), 1, "{selector}");
		found[0]
	}

	/// The `data-item` of every crumb shown, in order.
	fn crumbs(&self) -> Vec<String> {
		self
			.all(".sf-breadcrumb .bc-crumb")
			.into_iter()
			.map(|el| self.attr_of(el, "data-item").expect("data-item"))
			.collect()
	}

	/// Attribute `name` of `el`, as text.
	fn attr_of(&self, el: NodeId, name: &str) -> Option<String> {
		self
			.app
			.ui
			.attr(el, name)
			.and_then(|v| v.text())
			.map(|v| v.into_owned())
	}
}

/// A breadcrumb node `bc` over crumbs `ids` (each labeled by its id) with
/// extra `props`.
fn trail(ids: &[&str], props: Value) -> Value {
	let items: Vec<Value> = ids
		.iter()
		.map(|id| json!({"id": id, "label": id}))
		.collect();
	let mut p = json!({"items": items});
	for (k, v) in props.as_object().expect("props") {
		p[k] = v.clone();
	}
	json!({"id": "bc", "k": "breadcrumb", "p": p})
}

fn select(item: &str) -> Value {
	json!({"ev": "select", "id": "bc", "item": item, "sf": "s1"})
}

#[test]
fn a_click_on_a_crumb_selects_it_and_the_current_one_sends_nothing() {
	for variant in ["chevron", "path"] {
		let mut pane = Pane::new();
		pane.main(&[trail(&["acme", "infra", "prod"], json!({"variant": variant}))]);
		pane.click(pane.one(".bc-crumb[data-item=\"infra\"]"));
		pane.sync();
		assert_eq!(pane.events(), [select("infra")], "{variant}");
		// The last crumb is where the user is.
		let cur = pane.one(".bc-crumb[data-item=\"prod\"]");
		assert_eq!(pane.attr_of(cur, "aria-current").as_deref(), Some("page"));
		pane.click(cur);
		pane.sync();
		assert_eq!(pane.events(), [] as [Value; 0], "{variant}");
	}
}

#[test]
fn max_keeps_the_root_and_the_last_crumbs_and_folds_the_rest() {
	let ids = ["a", "b", "c", "d", "e", "f"];
	for (max, shown, folded) in [
		(json!(null), vec!["a", "b", "c", "d", "e", "f"], 0),
		(json!(6), vec!["a", "b", "c", "d", "e", "f"], 0),
		(json!(3), vec!["a", "e", "f"], 3),
		(json!(2), vec!["a", "f"], 4),
		(json!(1), vec!["f"], 5),
	] {
		let mut pane = Pane::new();
		pane.main(&[trail(&ids, json!({"max": max}))]);
		assert_eq!(pane.crumbs(), shown, "max {max}");
		let more = pane.all(".bc-more");
		let rows = pane.all(".bc-fold .sf-menu-item");
		assert_eq!(rows.len(), folded, "max {max}: the menu holds the folded crumbs");
		assert_eq!(more.len(), usize::from(folded > 0), "max {max}");
	}
}

#[test]
fn the_fold_menu_opens_and_selects_a_hidden_crumb() {
	let mut pane = Pane::new();
	pane.main(&[trail(&["a", "b", "c", "d", "e"], json!({"max": 3}))]);
	let more = pane.one(".bc-more");
	let fold = pane.one(".bc-fold");
	pane.click(more);
	pane.sync();
	assert!(pane.app.ui.has_class(fold, "open"), "the click opens the menu at once");
	assert_eq!(pane.attr_of(more, "aria-expanded").as_deref(), Some("true"));
	assert_eq!(pane.events(), [] as [Value; 0], "opening is local");
	pane.click(pane.one(".bc-fold .sf-menu-item[data-act=\"c\"]"));
	pane.sync();
	assert_eq!(pane.events(), [select("c")]);
	assert!(!pane.app.ui.has_class(fold, "open"), "a pick closes it");
	assert_eq!(pane.attr_of(more, "aria-expanded").as_deref(), Some("false"));
}

#[test]
fn the_open_prop_wins_over_the_pointer_once_it_changes() {
	let mut pane = Pane::new();
	pane.main(&[trail(&["a", "b", "c", "d"], json!({"max": 2, "open": true, "active": "c"}))]);
	let open = |pane: &Pane| pane.app.ui.has_class(pane.one(".bc-fold"), "open");
	assert!(open(&pane), "the program opens it");
	let row = pane.one(".bc-fold .sf-menu-item[data-act=\"c\"]");
	assert!(pane.app.ui.has_class(row, "active"), "its cursor row is highlighted");
	pane.click(pane.one(".bc-more"));
	pane.sync();
	assert!(!open(&pane), "the pointer closes it");
	// Other props changing keep the pointer's choice.
	pane.frame(json!([["set", "bc", {"active": "b"}]]));
	pane.sync();
	assert!(!open(&pane));
	pane.frame(json!([["set", "bc", {"open": false}]]));
	pane.sync();
	pane.frame(json!([["set", "bc", {"open": true}]]));
	pane.sync();
	assert!(open(&pane), "a changed prop takes over");
	assert_eq!(pane.events(), [] as [Value; 0]);
}

#[test]
fn a_cmd_click_on_a_linked_crumb_opens_the_link_instead() {
	let mut pane = Pane::new();
	pane.main(&[json!({"id": "bc", "k": "breadcrumb", "p": {"items": [
		{"id": "docs", "label": "Docs", "href": "https://example.com/docs"},
		{"id": "api", "label": "API"},
	]}})]);
	let docs = pane.one(".bc-crumb[data-item=\"docs\"]");
	pane.click_with(docs, Modifiers { primary: true, ..Modifiers::default() });
	pane.sync();
	let out = pane.view.take();
	assert!(
		out.iter()
			.any(|o| matches!(o, Output::Open { target, .. } if target == "https://example.com/docs")),
		"{out:?}"
	);
	assert!(!out.iter().any(|o| matches!(o, Output::Event(_))), "{out:?}");
	// A plain click still selects it.
	pane.click(docs);
	pane.sync();
	assert_eq!(pane.events(), [select("docs")]);
}

#[test]
fn a_long_label_loses_its_middle_and_keeps_both_ends() {
	let long = "production-eu-west-1-cluster-with-a-rather-long-name-indeed";
	let mut pane = Pane::new();
	pane.main(&[json!({"id": "bc", "k": "breadcrumb", "p": {"items": [
		{"id": "a", "label": long},
		{"id": "b", "label": "pods"},
	]}})]);
	let crumb = pane.one(".bc-crumb[data-item=\"a\"]");
	let label = pane.app.ui.text_content(crumb);
	assert!(label.contains('…'), "{label}");
	assert!(label.starts_with("prod") && label.ends_with("indeed"), "{label}");
	assert!(label.chars().count() < long.chars().count(), "{label}");
	assert_eq!(pane.attr_of(crumb, "title").as_deref(), Some(long), "the full label is the tooltip");
	let short = pane.one(".bc-crumb[data-item=\"b\"]");
	assert_eq!(pane.app.ui.text_content(short), "pods");
}

#[test]
fn a_surface_that_does_not_listen_neither_selects_nor_opens_the_menu() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				trail(&["a", "b", "c", "d"], json!({"max": 2})),
			]}],
		]}),
	));
	pane.sync();
	pane.click(pane.one(".bc-crumb[data-item=\"a\"]"));
	pane.click(pane.one(".bc-more"));
	pane.sync();
	assert!(!pane.app.ui.has_class(pane.one(".bc-fold"), "open"));
	assert_eq!(pane.events(), [] as [Value; 0]);
}
