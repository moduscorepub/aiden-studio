//! The fleet in the transcript: mention chips in prose that unfold an
//! item's thread, and an unfolded agent's thread (its reveal, Escape to fold
//! and the guarded Kill).

use serde_json::{Value, json};
use aiden_ui::{Key, NodeId};
use aiden_surface::Output;

use crate::support::Pane;

/// What the view sent and asked of the host since the last call: events,
/// and the ids it asked to reveal.
fn sent(p: &mut Pane) -> (Vec<Value>, Vec<String>) {
	let (mut events, mut reveals) = (Vec::new(), Vec::new());
	for out in p.view.take() {
		match out {
			Output::Event(ev) => events.push(ev),
			Output::Reveal { id, .. } => reveals.push(id),
			_ => {},
		}
	}
	(events, reveals)
}

/// Action events among `events`, as `(id, act, value)`.
fn acts(events: &[Value]) -> Vec<(String, String, String)> {
	events
		.iter()
		.filter(|e| e["ev"] == "action")
		.map(|e| {
			let s = |k: &str| e[k].as_str().unwrap_or_default().to_owned();
			(s("id"), s("act"), s("value"))
		})
		.collect()
}

/// The first element under the pane's document matching `selector`.
fn one(p: &Pane, selector: &str) -> Option<NodeId> {
	p.app
		.ui
		.query_all(selector)
		.expect("selector")
		.first()
		.copied()
}

#[test]
fn a_fleet_mention_is_a_live_chip_whose_click_unfolds_its_thread() {
	let mut p = Pane::new();
	p.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "say", "k": "md", "p": {
			"text": "Right now UxSettings is done while bg_4 failed, and UxDialogs runs.",
			"marks": [
				{"t": "UxSettings", "href": "agent://UxSettings", "status": "done"},
				{"t": "bg_4", "href": "job://bg_4", "status": "failed"},
				{"t": "UxDialogs", "href": "agent://UxDialogs"},
			],
		}},
	]}]]));
	p.sync();
	let ui = &p.app.ui;
	let phone = one(&p, ".sf-fleet[data-fleet='UxSettings']").expect("UxSettings's chip");
	assert_eq!(ui.text_content(phone), "UxSettings");
	assert_eq!(
		ui.attr(phone, "data-status")
			.and_then(|v| v.text())
			.as_deref(),
		Some("done")
	);
	assert!(
		one(&p, ".sf-fleet[data-fleet='UxSettings'] > .sf-fg[data-g='done']").is_some(),
		"its glyph"
	);
	assert!(one(&p, ".sf-fleet[data-fleet='bg_4'] > .sf-fg[data-g='failed']").is_some(), "a job's");
	// A mention whose state omp did not send is still a chip, with no glyph.
	let bare = one(&p, ".sf-fleet[data-fleet='UxDialogs']").expect("UxDialogs's chip");
	assert!(ui.attr(bare, "data-status").is_none());
	assert!(one(&p, ".sf-md .sf-link").is_none(), "no chip is a link to open");
	p.click(phone);
	p.sync();
	let (events, _) = sent(&mut p);
	assert_eq!(acts(&events), [("say".into(), "fleet.thread".into(), "UxSettings".into())]);
	let job = one(&p, ".sf-fleet[data-fleet='bg_4']").expect("bg_4's chip");
	p.click(job);
	p.sync();
	let (events, _) = sent(&mut p);
	assert_eq!(acts(&events), [("say".into(), "fleet.thread".into(), "bg_4".into())]);
}

/// A task card's agent row `a` (agent id `UxDialogs`) with `props`, and,
/// while open, its thread's actions.
fn agent(props: Value, open: bool) -> Value {
	let mut p = json!({"name": "UxDialogs", "agent": "task", "status": "running",
		"task": "Refactor dialog layout"});
	if let (Some(p), Some(more)) = (p.as_object_mut(), props.as_object()) {
		p.extend(more.clone());
	}
	let kids = if open {
		json!([{"id": "a.acts", "k": "row", "p": {"role": "omp.agent.acts"}, "c": [
			{"id": "a.view", "k": "button", "p": {"text": "View", "variant": "primary",
				"actions": {"click": "tray.open=UxDialogs"}}},
			{"id": "a.kill", "k": "button", "p": {"text": "Kill",
				"actions": {"click": "tray.kill=UxDialogs"}}},
			{"id": "a.fold", "k": "button", "p": {"text": "Fold",
				"actions": {"click": "agent.fold=UxDialogs"}}},
		]}])
	} else {
		json!([])
	};
	json!({"id": "a", "k": "agent", "p": p, "c": kids})
}

/// A pane with a task card holding [`agent`] row `a`, folded, and a
/// composer with the keyboard.
fn task() -> Pane {
	let mut p = Pane::new();
	p.frame(json!([
		["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
			{"id": "t", "k": "tool", "p": {"name": "task", "title": "Task", "status": "running"},
				"c": [agent(json!({}), false)]},
		]}],
		["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
			{"id": "n", "k": "col", "p": {"role": "omp.editor"}, "c": [
				{"id": "n.input", "k": "editor", "p": {"text": ""}},
			]},
		]}],
		["focus", "n.input"],
	]));
	p.sync();
	p
}

/// Unfolds row `a` with `reveal` bumped to `reveal`.
fn unfold(p: &mut Pane, reveal: u32) {
	p.frame(json!([["del", "a"], [
		"add",
		"a",
		"t",
		null,
		agent(json!({"open": true, "reveal": reveal}), true)
	],]));
	p.sync();
}

#[test]
fn a_revealed_thread_takes_focus_and_escape_folds_it_and_gives_focus_back() {
	let mut p = task();
	let _ = sent(&mut p);
	let editor = p.app.ui.focused();
	// Unfolded in a later frame with its reveal bumped.
	p.frame(json!([
		["set", "a", {"open": true, "reveal": 1}],
		["add", "a.acts", "a", null, {"id": "a.acts", "k": "row", "p": {"role": "omp.agent.acts"}, "c": [
			{"id": "a.fold", "k": "button", "p": {"text": "Fold",
				"actions": {"click": "agent.fold=UxDialogs"}}},
		]}],
	]));
	p.sync();
	let (_, reveals) = sent(&mut p);
	assert_eq!(reveals, ["a"], "the host scrolls the row into view");
	let row = one(&p, ".sf-agent.open > .sf-agent-row").expect("the thread's head");
	assert_eq!(p.app.ui.focused(), Some(row), "the thread has the keyboard");
	assert!(p.view.thread_focused(&p.app.ui), "and holds it from the host");
	assert!(
		one(&p, ".sf-agent.open .sf-agent-g[data-status='running'] > .w").is_some(),
		"its state, worded"
	);
	// The same reveal again moves nothing.
	p.frame(json!([["set", "a", {"task": "Refactor the dialog layout", "reveal": 1}]]));
	p.sync();
	assert!(sent(&mut p).1.is_empty());
	p.key(Key::Escape);
	p.sync();
	let (events, _) = sent(&mut p);
	assert_eq!(acts(&events), [("a.fold".into(), "agent.fold".into(), "UxDialogs".into())]);
	assert_eq!(p.app.ui.focused(), editor, "the keyboard went back where it was");
	assert!(!p.view.thread_focused(&p.app.ui));
}

#[test]
fn kill_in_a_thread_goes_only_on_a_second_press_within_three_seconds() {
	let mut p = task();
	unfold(&mut p, 1);
	let _ = sent(&mut p);
	let kill = p.el("a.kill").expect("Kill");
	assert_eq!(
		p.app
			.ui
			.attr(kill, "data-click")
			.and_then(|v| v.text())
			.as_deref(),
		Some("tray.kill")
	);
	p.click(kill);
	p.sync();
	assert!(acts(&sent(&mut p).0).is_empty(), "the first press only asks");
	assert!(p.app.ui.has_class(kill, "armed"));
	// Past the guard a press asks again.
	p.now += 3100.0;
	p.app.ui.update(p.now);
	p.click(kill);
	p.sync();
	assert!(acts(&sent(&mut p).0).is_empty(), "a late press asks again");
	p.now += 1000.0;
	p.app.ui.update(p.now);
	p.click(kill);
	p.sync();
	let (events, _) = sent(&mut p);
	assert_eq!(acts(&events), [("a.kill".into(), "tray.kill".into(), "UxDialogs".into())]);
	assert!(!p.app.ui.has_class(kill, "armed"));
}
