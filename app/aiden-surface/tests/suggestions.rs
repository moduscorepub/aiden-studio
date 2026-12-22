//! `suggestions`: a click sends `activate` with the item id.

use serde_json::{Value, json};
use aiden_surface::Output;

use crate::support::{Pane, apc};

fn events(pane: &mut Pane) -> Vec<Value> {
	pane
		.view
		.take()
		.into_iter()
		.filter_map(|out| match out {
			Output::Event(ev) => Some(ev),
			_ => None,
		})
		.collect()
}

fn node(variant: &str) -> Value {
	json!({"id": "s", "k": "suggestions", "p": {"variant": variant, "items": [
		{"id": "explain", "text": "Explain this error"},
		{"id": "test", "text": "Write a test", "detail": "for resolveUser"},
	]}})
}

/// Item `n`'s element of node `s`.
fn item(pane: &Pane, n: usize) -> aiden_ui::NodeId {
	pane.app.ui.children(pane.el("s").expect("drawn"))[n]
}

#[test]
fn a_click_activates_its_item_in_every_variant() {
	for variant in ["chips", "rows", "cards"] {
		let mut pane = Pane::new();
		pane.frame(
			json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [node(variant)]}]]),
		);
		pane.sync();
		// A click on a part inside the item counts as the item.
		let second = item(&pane, 1);
		// Cards without an icon hold only the body.
		let text = *pane.app.ui.children(second).last().expect("body");
		pane.click(text);
		pane.sync();
		assert_eq!(
			events(&mut pane),
			[json!({"ev": "activate", "id": "s", "item": "test", "sf": "s1"})],
			"{variant}"
		);
	}
}

#[test]
fn an_item_without_id_activates_by_its_text_and_textless_items_are_skipped() {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "s", "k": "suggestions", "p": {"items": [{"id": "x"}, {"text": "Retry"}]}}
	]}]]));
	pane.sync();
	assert_eq!(pane.app.ui.children(pane.el("s").expect("drawn")).len(), 1);
	pane.click(item(&pane, 0));
	pane.sync();
	assert_eq!(events(&mut pane), [
		json!({"ev": "activate", "id": "s", "item": "Retry", "sf": "s1"})
	]);
}

#[test]
fn a_surface_that_does_not_listen_sends_nothing() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [["add", "main", "q", null, {"id": "main", "k": "col", "c": [node("chips")]}]]}),
	));
	pane.sync();
	pane.click(item(&pane, 0));
	pane.sync();
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
