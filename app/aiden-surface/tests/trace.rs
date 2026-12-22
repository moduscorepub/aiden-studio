//! `trace`: opening lines and the head locally, the program's `open`
//! winning when it changes, inert surfaces, source chips.

use serde_json::{Value, json};
use aiden_ui::{Modifiers, NodeId};
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A rail trace whose second line has expanded content (`out`, keyed `l2`).
fn rail(open: Option<bool>) -> Value {
	let mut l2 = json!({"id": "l2", "icon": "terminal", "title": "Ran", "target": "git diff --stat", "status": "done", "took": 900});
	if let Some(open) = open {
		l2["open"] = json!(open);
	}
	json!({"id": "t", "k": "trace", "p": {"lines": [
		{"id": "l1", "title": "Thought for 5s", "status": "done"},
		l2,
		{"id": "l3", "title": "Used 2 sources", "status": "done", "sources": [
			{"title": "pnpm install", "href": "https://pnpm.io/cli/install", "site": "pnpm.io"},
		]},
	]}, "c": [
		{"id": "out", "k": "text", "p": {"key": "l2", "text": "1 file changed"}},
	]})
}

/// Puts `nodes` in `main` and syncs.
fn show(pane: &mut Pane, nodes: &[Value]) {
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": nodes}]]));
	pane.sync();
}

/// The elements matching `selector`.
fn all(pane: &Pane, selector: &str) -> Vec<NodeId> {
	pane.app.ui.query_all(selector).expect("selector")
}

/// Line `index`'s element (drawn in order: `l1`, `l2`, `l3`).
fn line(pane: &Pane, index: usize) -> NodeId {
	all(pane, ".sf-trace-line")[index]
}

/// The events queued since the last take.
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

/// Clicks line `index`'s row.
fn click_line(pane: &mut Pane, index: usize) {
	let row = all(pane, ".sf-trace-row")[index];
	pane.click(row);
}

#[test]
fn a_line_with_content_opens_in_place_and_tells_the_program() {
	let mut pane = Pane::new();
	show(&mut pane, &[rail(None)]);
	assert!(!pane.app.ui.has_class(line(&pane, 1), "open"), "lines start closed");
	click_line(&mut pane, 1);
	assert!(pane.app.ui.has_class(line(&pane, 1), "open"), "the click opens at once");
	assert_eq!(events(&mut pane), [
		json!({"ev": "toggle", "id": "t", "item": "l2", "open": true, "sf": "s1"})
	]);
	pane.sync();
	assert!(
		pane
			.app
			.ui
			.text_content(line(&pane, 1))
			.contains("1 file changed"),
		"the keyed child is the line's content"
	);
	// A line without content does not toggle.
	click_line(&mut pane, 0);
	assert_eq!(events(&mut pane), [] as [Value; 0]);
	click_line(&mut pane, 1);
	assert!(!pane.app.ui.has_class(line(&pane, 1), "open"));
	assert_eq!(events(&mut pane), [
		json!({"ev": "toggle", "id": "t", "item": "l2", "open": false, "sf": "s1"})
	]);
}

#[test]
fn the_summary_head_unfolds_the_list() {
	let mut pane = Pane::new();
	let mut node = rail(None);
	node["p"]["variant"] = json!("summary");
	node["p"]["status"] = json!("done");
	node["p"]["took"] = json!(12_000);
	show(&mut pane, &[node]);
	let trace = pane.el("t").expect("trace drawn");
	assert!(!pane.app.ui.has_class(trace, "open"), "a summary starts folded");
	let head = all(&pane, ".sf-trace-head")[0];
	assert!(pane.app.ui.text_content(head).contains("Worked for 12s"));
	pane.click(head);
	assert!(pane.app.ui.has_class(trace, "open"));
	assert_eq!(events(&mut pane), [json!({"ev": "toggle", "id": "t", "open": true, "sf": "s1"})]);
}

#[test]
fn a_changed_program_open_wins_over_the_local_choice() {
	let mut pane = Pane::new();
	show(&mut pane, &[rail(Some(false))]);
	click_line(&mut pane, 1);
	events(&mut pane);
	pane.sync();
	// A redraw for another prop keeps the user's choice.
	pane.frame(json!([["set", "t", {"title": "Steps"}]]));
	pane.sync();
	assert!(pane.app.ui.has_class(line(&pane, 1), "open"), "local choice kept");
	// The program mirrors it, then closes the line: its word wins.
	let set_open = |open: bool| {
		let mut node = rail(Some(open));
		node["p"]["title"] = json!("Steps");
		json!([["set", "t", node["p"].clone()]])
	};
	pane.frame(set_open(true));
	pane.sync();
	assert!(pane.app.ui.has_class(line(&pane, 1), "open"));
	pane.frame(set_open(false));
	pane.sync();
	assert!(!pane.app.ui.has_class(line(&pane, 1), "open"), "the program's change wins");
}

#[test]
fn an_inert_surface_neither_flips_nor_sends() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [["add", "main", "q", null, {"id": "main", "k": "col", "c": [rail(None)]}]]}),
	));
	pane.sync();
	click_line(&mut pane, 1);
	assert!(!pane.app.ui.has_class(line(&pane, 1), "open"));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}

#[test]
fn a_source_chip_opens_its_href() {
	let mut pane = Pane::new();
	show(&mut pane, &[rail(None)]);
	let chip = all(&pane, ".sf-trace-src")[0];
	pane.click(chip);
	assert_eq!(pane.view.take(), [Output::Open {
		target: "https://pnpm.io/cli/install".into(),
		mods:   Modifiers::default(),
	}]);
}
