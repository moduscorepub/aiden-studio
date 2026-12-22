//! `buttons`: each segment of a group sends its own action; disabled and busy
//! ones send nothing.

use serde_json::{Value, json};

use crate::support::Pane;

fn button(id: &str, props: Value) -> Value {
	json!({"id": id, "k": "button", "p": props})
}

impl Pane {
	fn group(&mut self, props: Value, kids: &[Value]) {
		let group = json!({"id": "g", "k": "buttons", "p": props, "c": kids});
		self.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [group]}]]));
		self.sync();
	}
}

#[test]
fn each_segment_sends_its_own_action() {
	let mut pane = Pane::new();
	pane.group(json!({"variant": "split"}), &[
		button("go", json!({"text": "Deploy", "variant": "primary", "actions": {"click": "deploy"}})),
		button(
			"more",
			json!({"icon": "chev", "title": "Options", "actions": {"click": "deploy-menu"}}),
		),
	]);
	pane.click_id("more");
	assert_eq!(pane.events(), [
		json!({"ev": "action", "id": "more", "act": "deploy-menu", "sf": "s1"})
	]);
	pane.click_id("go");
	assert_eq!(pane.events(), [json!({"ev": "action", "id": "go", "act": "deploy", "sf": "s1"})]);
}

#[test]
fn disabled_and_busy_segments_send_nothing() {
	let mut pane = Pane::new();
	pane.group(json!({}), &[
		button("a", json!({"text": "Commit", "disabled": "Nothing staged"})),
		button("b", json!({"text": "Saving", "busy": true})),
		button("c", json!({"text": "Keep"})),
	]);
	pane.click_id("a");
	pane.click_id("b");
	assert_eq!(pane.events(), [] as [Value; 0]);
	pane.click_id("c");
	assert_eq!(pane.events(), [json!({"ev": "action", "id": "c", "act": "click", "sf": "s1"})]);
}
