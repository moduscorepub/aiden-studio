//! `attachment`: action buttons send `action {act}`, a click elsewhere
//! opens `href`/`path`, inert surfaces send nothing.

use serde_json::{Value, json};
use aiden_ui::{Modifiers, NodeId};
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A pane showing attachment `a` with `props`.
fn pane(props: Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "a", "k": "attachment", "p": props},
	]}]]));
	pane.sync();
	pane
}

/// Attachment `a`'s action button `act`.
fn button(pane: &Pane, act: &str) -> NodeId {
	let found = pane
		.app
		.ui
		.query_all(&format!(".sf-attachment .att-act[data-act='{act}']"))
		.expect("selector");
	*found.first().unwrap_or_else(|| panic!("a {act} button"))
}

/// Clicks `el` and syncs; returns the outputs.
fn click(pane: &mut Pane, el: NodeId) -> Vec<Output> {
	pane.click(el);
	pane.sync();
	pane.view.take()
}

/// `{"ev": "action", "id": "a", "act": act}` as sent.
fn action(act: &str) -> Output {
	Output::Event(json!({"ev": "action", "id": "a", "act": act, "sf": "s1"}))
}

#[test]
fn action_buttons_send_their_act() {
	let mut p = pane(json!({"name": "report.pdf", "size": 2_400_000, "removable": true,
		"actions": [{"act": "download", "icon": "download", "title": "Download"}]}));
	let download = button(&p, "download");
	assert_eq!(click(&mut p, download), [action("download")]);
	let remove = button(&p, "remove");
	assert_eq!(click(&mut p, remove), [action("remove")]);
	let el = p.el("a").expect("drawn");
	assert!(p.app.ui.has_class(el, "removing"), "a removal shows at once");
}

#[test]
fn a_failed_upload_offers_retry() {
	for variant in ["chip", "pill"] {
		let mut p = pane(json!({"name": "runs.csv", "variant": variant, "state": "error",
			"error": "Network lost"}));
		let retry = button(&p, "retry");
		assert_eq!(click(&mut p, retry), [action("retry")], "{variant}");
	}
}

#[test]
fn a_tile_removes_from_its_corner() {
	let mut p = pane(json!({"name": "shot.png", "variant": "tile", "removable": true}));
	let x = button(&p, "remove");
	assert_eq!(click(&mut p, x), [action("remove")]);
}

#[test]
fn a_click_on_the_body_opens_its_path_or_does_nothing() {
	let mut p = pane(json!({"name": "spec.pdf", "path": "/tmp/spec.pdf"}));
	let el = p.el("a").expect("drawn");
	assert_eq!(click(&mut p, el), [Output::Open {
		target: "/tmp/spec.pdf".into(),
		mods:   Modifiers::default(),
	}]);
	let mut p = pane(json!({"name": "spec.pdf"}));
	let el = p.el("a").expect("drawn");
	assert_eq!(click(&mut p, el), [], "nothing to open");
}

#[test]
fn a_quiet_surface_sends_nothing() {
	let mut p = Pane::new();
	p.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	p.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				{"id": "a", "k": "attachment", "p": {"name": "a.pdf", "removable": true, "path": "/a.pdf"}},
			]}],
		]}),
	));
	p.sync();
	let remove = button(&p, "remove");
	assert_eq!(click(&mut p, remove), []);
	let el = p.el("a").expect("drawn");
	assert!(!p.app.ui.has_class(el, "removing"), "nothing flips");
	assert_eq!(click(&mut p, el), []);
}
