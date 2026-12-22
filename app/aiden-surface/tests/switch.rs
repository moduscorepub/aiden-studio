//! `switch`: a click flips at once and reports `change`, a segment click picks
//! its side, a changed `on` wins, and disabled or inert switches stay put.

use serde_json::{Value, json};

use crate::support::{Pane, apc};

fn switch(id: &str, props: Value) -> Value {
	json!({"id": id, "k": "switch", "p": props})
}

impl Pane {
	fn on(&self, id: &str) -> bool {
		let el = self.el(id).expect("drawn");
		let on = self.app.ui.has_class(el, "on");
		let aria = self
			.app
			.ui
			.attr(el, "aria-checked")
			.and_then(|v| v.text())
			.map(|v| v.into_owned());
		assert_eq!(aria.as_deref(), Some(if on { "true" } else { "false" }));
		on
	}
}

#[test]
fn a_click_flips_at_once_and_reports_change() {
	let mut pane = Pane::new();
	pane.main(&[switch("s", json!({"label": "Wrap"}))]);
	assert!(!pane.on("s"));
	let el = pane.el("s").expect("drawn");
	pane.click(el);
	assert!(pane.on("s"), "flipped before the sync");
	pane.sync();
	assert_eq!(pane.events(), [json!({"ev": "change", "id": "s", "value": true, "sf": "s1"})]);
	pane.click_id("s");
	assert!(!pane.on("s"));
	assert_eq!(pane.events(), [json!({"ev": "change", "id": "s", "value": false, "sf": "s1"})]);
}

#[test]
fn a_segment_click_picks_its_side() {
	let mut pane = Pane::new();
	pane.main(&[switch("s", json!({"variant": "segment", "on": true}))]);
	let el = pane.el("s").expect("drawn");
	let seg = pane.child(el, "sf-switch-seg");
	let kids = pane.app.ui.children(seg).to_vec();
	let (off, on) = (kids[1], kids[2]);
	pane.click(on);
	pane.sync();
	assert!(pane.on("s"));
	assert_eq!(pane.events(), [] as [Value; 0], "already on");
	pane.click(off);
	pane.sync();
	assert!(!pane.on("s"));
	assert_eq!(pane.events(), [json!({"ev": "change", "id": "s", "value": false, "sf": "s1"})]);
}

#[test]
fn a_changed_on_prop_wins_over_the_local_flip() {
	let mut pane = Pane::new();
	pane.main(&[switch("s", json!({"on": false}))]);
	pane.click_id("s");
	assert!(pane.on("s"));
	pane.events();
	// Same prop again: the local flip stands.
	pane.frame(json!([["set", "s", {"on": false, "label": "x"}]]));
	pane.sync();
	assert!(pane.on("s"), "an unchanged `on` keeps the user's flip");
	// The program turns it on, then off: each change wins.
	pane.frame(json!([["set", "s", {"on": true, "label": "x"}]]));
	pane.sync();
	assert!(pane.on("s"));
	pane.frame(json!([["set", "s", {"on": false, "label": "x"}]]));
	pane.sync();
	assert!(!pane.on("s"));
	assert_eq!(pane.events(), [] as [Value; 0]);
}

#[test]
fn disabled_and_quiet_switches_do_not_flip() {
	let mut pane = Pane::new();
	pane.main(&[switch("s", json!({"disabled": "Sign in first"}))]);
	pane.click_id("s");
	assert!(!pane.on("s"));
	assert_eq!(pane.events(), [] as [Value; 0]);

	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [switch("s", json!({}))]}],
		]}),
	));
	pane.sync();
	pane.click_id("s");
	assert!(!pane.on("s"));
	assert_eq!(pane.events(), [] as [Value; 0]);
}
