//! `rule` markers: the `end` child (a Restore button) draws inside the rule,
//! survives prop changes and sends its own events.

use serde_json::{Value, json};
use aiden_surface::Output;

use crate::support::Pane;

#[test]
fn a_checkpoint_rules_end_child_draws_inside_it_and_clicks() {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "cp", "k": "rule",
			"p": {"variant": "note", "label": "Checkpoint 3", "icon": "history", "time": "14:02", "end": "restore"},
			"c": [{"id": "restore", "k": "button", "p": {"text": "Restore", "actions": {"click": "restore:3"}}}]},
	]}]]));
	pane.sync();
	let rule = pane.el("cp").expect("rule drawn");
	let button = pane.el("restore").expect("end child drawn");
	assert!(pane.app.ui.inclusive_ancestors(button).any(|n| n == rule));
	let text = pane.app.ui.text_content(rule);
	assert!(
		text.contains("Checkpoint 3") && text.contains("14:02") && text.contains("Restore"),
		"{text}"
	);
	// A prop change keeps the same button in the rule.
	pane.frame(json!([["set", "cp", {"time": "14:05"}]]));
	pane.sync();
	assert_eq!(pane.el("restore"), Some(button));
	assert!(pane.app.ui.inclusive_ancestors(button).any(|n| n == rule));
	pane.click(button);
	pane.sync();
	let events: Vec<Value> = pane
		.view
		.take()
		.into_iter()
		.filter_map(|out| match out {
			Output::Event(ev) => Some(ev),
			_ => None,
		})
		.collect();
	assert_eq!(events, [json!({"ev": "action", "id": "restore", "act": "restore:3", "sf": "s1"})]);
	// Without `end` the child is no longer drawn.
	pane.frame(json!([["set", "cp", {"end": null}]]));
	pane.sync();
	assert!(
		pane
			.el("restore")
			.is_none_or(|b| !pane.app.ui.inclusive_ancestors(b).any(|n| n == rule))
	);
}
