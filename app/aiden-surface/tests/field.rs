//! `field`: its label and note never take clicks, and error, warning and hint
//! replace one another in that order.

use serde_json::{Value, json};

use crate::support::Pane;

/// A pane whose composer `ed` has the keys, with `field` in main around an
/// input `name`.
fn pane(field: Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([
		["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
			{"id": "ed", "k": "editor", "p": {"text": "draft", "cursor": 5}},
		]}],
		["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
			{"id": "f", "k": "field", "p": field, "c": [
				{"id": "name", "k": "input", "p": {"text": "users"}},
			]},
		]}],
		["focus", "ed"],
	]));
	pane.sync();
	pane
}

#[test]
fn a_click_on_the_label_leaves_the_keys_where_they_are() {
	for variant in ["stacked", "row", "grid"] {
		let mut pane = pane(json!({"label": "Name", "hint": "Unique", "variant": variant}));
		pane.view.take();
		let f = pane.el("f").expect("field drawn");
		let label = pane.child(f, "sf-field-lbl");
		pane.click(label);
		pane.click(pane.child(f, "sf-field-note"));
		pane.sync();
		assert!(pane.view.take().is_empty(), "{variant}: no focus asked, nothing sent");
	}
}

#[test]
fn an_error_replaces_a_warning_which_replaces_the_hint() {
	let mut pane = pane(json!({"label": "Replicas", "hint": "1 to 5", "warning": "Near quota"}));
	let f = pane.el("f").expect("field drawn");
	let ui = &pane.app.ui;
	assert!(ui.has_class(f, "warn") && !ui.has_class(f, "bad"));
	assert_eq!(pane.child_text(f, "sf-field-note"), "Near quota");

	pane.frame(json!([["set", "f", {"error": "Quota allows 2"}]]));
	pane.sync();
	let ui = &pane.app.ui;
	assert!(ui.has_class(f, "bad") && !ui.has_class(f, "warn"), "the error wins");
	assert_eq!(pane.child_text(f, "sf-field-note"), "Quota allows 2");

	// `true` keeps the state without a line of its own: the hint stays out.
	pane.frame(json!([["set", "f", {"error": true, "warning": null}]]));
	pane.sync();
	let ui = &pane.app.ui;
	let note = pane.child(f, "sf-field-note");
	assert!(ui.has_class(f, "bad"));
	assert!(ui.has_class(note, "sf-hidden"), "no line drawn");

	pane.frame(json!([["set", "f", {"error": null}]]));
	pane.sync();
	let ui = &pane.app.ui;
	assert!(!ui.has_class(f, "bad") && !ui.has_class(f, "warn"));
	assert_eq!(pane.child_text(f, "sf-field-note"), "1 to 5");
}
