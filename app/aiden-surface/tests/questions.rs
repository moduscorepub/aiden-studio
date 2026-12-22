//! The `questions` kind: picks, steps, required/skip rules and who owns the
//! state.

use serde_json::{Value, json};
use aiden_ui::NodeId;

use crate::support::{Pane, apc};

/// Three questions: a required single pick, an optional multi pick with an
/// Other field, a required single pick.
fn items() -> Value {
	json!([
		{"id": "dir", "prompt": "What next?", "required": true, "choices": [
			{"value": "deleg", "label": "Delegation", "detail": "Work moving to a specialist"},
			{"value": "ask", "label": "Question prompts"},
		]},
		{"id": "parts", "prompt": "Which parts?", "multi": true, "other": {"placeholder": "Another part…"},
			"choices": [{"value": "a", "label": "API"}, {"value": "b", "label": "Book"}]},
		{"id": "when", "prompt": "When?", "required": true, "choices": ["now", "later"]},
	])
}

impl Pane {
	/// Puts questionnaire `q` with `props` (and `children`) in `main`.
	fn questions(&mut self, props: Value, children: &[Value]) {
		let mut p = json!({"items": items()});
		for (k, v) in props.as_object().expect("props") {
			p[k] = v.clone();
		}
		let q = json!({"id": "q", "k": "questions", "p": p, "c": children});
		self.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [q]}]]));
		self.sync();
	}

	/// Clicks the part doing `kind` with `value` and syncs.
	fn hit(&mut self, kind: &str, value: &str) {
		let el = self
			.find(kind, value)
			.unwrap_or_else(|| panic!("no {kind} {value}"));
		self.click(el);
		self.sync();
	}

	/// The part doing `kind` with `value`.
	fn find(&self, kind: &str, value: &str) -> Option<NodeId> {
		let ui = &self.app.ui;
		ui.nodes.iter().find_map(|(nid, node)| {
			let attr = |n: &str| {
				node
					.attr(n.into())
					.and_then(|v| v.text())
					.map(|v| v.into_owned())
			};
			(ui.is_attached(nid)
				&& attr("data-qk").as_deref() == Some(kind)
				&& attr("data-qv").as_deref() == Some(value))
			.then_some(nid)
		})
	}

	/// Whether choice `value` is drawn picked.
	fn picked(&self, value: &str) -> bool {
		let el = self.find("choice", value).expect("choice drawn");
		self.app.ui.has_class(el, "on")
	}

	/// The step counter's text.
	fn count(&self) -> String {
		let ui = &self.app.ui;
		ui.nodes
			.iter()
			.find(|(nid, _)| ui.is_attached(*nid) && ui.has_class(*nid, "q-count"))
			.map_or_default(|(nid, _)| ui.text_content(nid))
	}
}

#[test]
fn a_pick_shows_at_once_and_reports_a_change() {
	let mut pane = Pane::new();
	pane.questions(json!({}), &[]);
	assert!(!pane.picked("deleg"));
	pane.hit("choice", "deleg");
	assert!(pane.picked("deleg"));
	assert!(!pane.picked("ask"));
	assert_eq!(pane.events(), [
		json!({"ev": "change", "id": "q", "item": "dir", "value": "deleg", "sf": "s1"})
	]);
	pane.hit("choice", "ask");
	assert!(pane.picked("ask") && !pane.picked("deleg"), "a single pick replaces the other");
	assert_eq!(pane.events(), [
		json!({"ev": "change", "id": "q", "item": "dir", "value": "ask", "sf": "s1"})
	]);
	pane.hit("choice", "ask");
	assert_eq!(pane.events(), [] as [Value; 0], "picking the picked one again changes nothing");
}

#[test]
fn a_multi_pick_flips_each_choice() {
	let mut pane = Pane::new();
	pane.questions(json!({"step": 1}), &[]);
	pane.hit("choice", "a");
	pane.hit("choice", "b");
	pane.hit("choice", "a");
	assert!(!pane.picked("a") && pane.picked("b"));
	assert_eq!(pane.events(), [
		json!({"ev": "change", "id": "q", "item": "parts", "value": ["a"], "sf": "s1"}),
		json!({"ev": "change", "id": "q", "item": "parts", "value": ["a", "b"], "sf": "s1"}),
		json!({"ev": "change", "id": "q", "item": "parts", "value": ["b"], "sf": "s1"}),
	]);
}

#[test]
fn next_waits_for_a_required_answer() {
	let mut pane = Pane::new();
	pane.questions(json!({}), &[]);
	assert_eq!(pane.count(), "1 of 3");
	assert!(pane.find("act", "skip").is_none(), "no Skip on a required question");
	pane.hit("act", "next");
	assert_eq!(pane.events(), [] as [Value; 0]);
	assert_eq!(pane.count(), "1 of 3");
	pane.hit("choice", "deleg");
	pane.events();
	pane.hit("act", "next");
	assert_eq!(pane.count(), "2 of 3", "moved at once");
	assert_eq!(pane.events(), [
		json!({"ev": "action", "id": "q", "act": "next", "item": "dir", "sf": "s1"})
	]);
}

#[test]
fn skip_and_back_move_the_step() {
	let mut pane = Pane::new();
	pane.questions(json!({"step": 1}), &[]);
	pane.hit("act", "skip");
	assert_eq!(pane.count(), "3 of 3");
	pane.hit("act", "back");
	assert_eq!(pane.count(), "2 of 3");
	pane.hit("act", "back");
	assert_eq!(pane.count(), "1 of 3");
	pane.hit("act", "back");
	assert_eq!(pane.count(), "1 of 3", "nothing before the first");
	assert_eq!(pane.events(), [
		json!({"ev": "action", "id": "q", "act": "skip", "item": "parts", "sf": "s1"}),
		json!({"ev": "action", "id": "q", "act": "back", "item": "when", "sf": "s1"}),
		json!({"ev": "action", "id": "q", "act": "back", "item": "parts", "sf": "s1"}),
	]);
}

#[test]
fn submit_waits_for_every_required_answer_and_sends_them() {
	let mut pane = Pane::new();
	pane.questions(json!({"step": 2, "answers": {"parts": ["b"]}}), &[]);
	assert!(pane.find("act", "next").is_none(), "Submit on the last step");
	pane.hit("choice", "now");
	pane.events();
	pane.hit("act", "submit");
	assert_eq!(pane.events(), [] as [Value; 0], "`dir` is still unanswered");
	pane.frame(json!([["set", "q", {"items": items(), "step": 2,
		"answers": {"dir": "deleg", "parts": ["b"]}}]]));
	pane.sync();
	pane.hit("act", "submit");
	assert_eq!(pane.events(), [json!({"ev": "action", "id": "q", "act": "submit",
		"value": {"dir": "deleg", "parts": ["b"], "when": "now"}, "sf": "s1"})]);
}

#[test]
fn the_programs_step_and_answers_win_when_they_change() {
	let mut pane = Pane::new();
	pane.questions(json!({"step": 1, "answers": {"parts": ["a"]}}), &[]);
	pane.hit("choice", "b");
	assert!(pane.picked("a") && pane.picked("b"));
	pane.hit("act", "next");
	assert_eq!(pane.count(), "3 of 3");
	// Unchanged props keep the user's state.
	pane.frame(json!([["set", "q", {"items": items(), "step": 1, "answers": {"parts": ["a"]},
		"variant": "steps"}]]));
	pane.sync();
	assert_eq!(pane.count(), "3 of 3");
	pane.frame(json!([["set", "q", {"items": items(), "step": 0, "answers": {"parts": []}}]]));
	pane.sync();
	assert_eq!(pane.count(), "1 of 3", "the program's step wins once it changes");
	pane.frame(json!([["set", "q", {"items": items(), "step": 1, "answers": {"parts": []}}]]));
	pane.sync();
	assert!(!pane.picked("a") && !pane.picked("b"), "the program's answer wins once it changes");
}

#[test]
fn a_list_opens_another_question_on_click() {
	let mut pane = Pane::new();
	pane.questions(json!({"variant": "list", "answers": {"parts": ["a"]}}), &[]);
	assert!(pane.find("choice", "a").is_none(), "only the current question shows its choices");
	pane.hit("open", "1");
	assert!(pane.picked("a"));
	assert_eq!(pane.events(), [json!({"ev": "select", "id": "q", "item": "parts", "sf": "s1"})]);
}

#[test]
fn the_other_input_sits_in_its_question() {
	let mut pane = Pane::new();
	let other = json!({"id": "q.o", "k": "input", "p": {"key": "parts.other", "placeholder": "Another part…"}});
	pane.questions(json!({}), &[other]);
	assert!(pane.el("q.o").is_none(), "hidden while its question is not shown");
	pane.frame(json!([["set", "q", {"items": items(), "step": 1}]]));
	pane.sync();
	let input = pane.el("q.o").expect("drawn");
	let slot = pane.app.ui.parent(input).expect("placed");
	assert!(pane.app.ui.has_class(slot, "q-other"));
	pane.hit("choice", "a");
	assert!(
		pane.app.ui.has_class(
			pane
				.app
				.ui
				.parent(pane.el("q.o").expect("kept"))
				.expect("placed"),
			"q-other"
		),
		"kept across a redraw"
	);
}

#[test]
fn a_closed_surface_neither_picks_nor_sends() {
	let mut pane = Pane::new();
	pane.questions(json!({}), &[]);
	pane
		.screen
		.feed(&apc("x", &json!({"id": "s1", "keep": true})));
	pane.sync();
	pane.events();
	pane.hit("choice", "deleg");
	assert!(!pane.picked("deleg"));
	pane.hit("act", "next");
	assert_eq!(pane.events(), [] as [Value; 0]);
	assert_eq!(pane.count(), "1 of 3");
}
