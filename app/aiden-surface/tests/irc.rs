//! IRC messages (omp's `omp.irc.*` cards and the agent's IRC `write`
//! calls): one DOM for both, open as they land, folded by themselves a few
//! seconds later, and folded from the start when already old.

use serde_json::{Value, json};
use aiden_ui::NodeId;
use aiden_surface::irc::FOLD_MS;

use crate::support::Pane;

/// An incoming IRC card as omp sends it: its age row first, then the
/// message.
fn incoming(id: &str, age: f64) -> Value {
	json!({"id": id, "k": "card",
	"p": {"role": "omp.irc.incoming", "head": "IRC ← Peer", "collapsible": true},
	"c": [
		{"id": format!("{id}.age"), "k": "row", "p": {"gap": "xs"}, "c": [
			{"id": format!("{id}.elapsed"), "k": "elapsed", "p": {"age": age}},
			{"id": format!("{id}.ago"), "k": "text", "p": {"text": "ago"}},
		]},
		{"id": format!("{id}.md"), "k": "md", "p": {"text": "\n  Build is   green.\nDetails follow."}},
	]})
}

/// Lets `ms` of document time pass and runs the timers due, as a host's
/// frames do.
fn run(pane: &mut Pane, ms: f64) {
	pane.pass(ms);
	pane.app.ui.run_callbacks();
	pane.sync();
}

fn attr(pane: &Pane, el: NodeId, name: &str) -> Option<String> {
	pane
		.app
		.ui
		.node(el)
		.attr(name.into())
		.and_then(|v| v.text())
		.map(|v| v.to_string())
}

fn parent(pane: &Pane, el: NodeId) -> NodeId {
	pane
		.app
		.ui
		.inclusive_ancestors(el)
		.nth(1)
		.expect("a parent")
}

#[test]
fn a_live_incoming_message_lands_open_then_folds_to_its_line() {
	let mut pane = Pane::new();
	pane.main(&[incoming("m", 1000.0)]);
	let ui = &pane.app.ui;
	let card = pane.el("m").expect("card drawn");
	assert!(ui.has_class(card, "sf-irc"));
	assert_eq!(attr(&pane, card, "data-irc").as_deref(), Some("in"));
	assert!(!ui.has_class(card, "collapsed"), "lands open");
	let head = pane.child(card, "sf-card-head");
	let age = pane.el("m.age").expect("age row drawn");
	let slot = parent(&pane, age);
	assert!(ui.has_class(slot, "sf-irc-age"), "the age row reads on the head");
	assert_eq!(parent(&pane, slot), head);
	let preview = pane.child(head, "sf-irc-preview");
	assert!(!ui.has_class(preview, "sf-hidden"));
	assert_eq!(ui.text_content(preview), "Build is green.");

	run(&mut pane, FOLD_MS - 500.0);
	assert!(!pane.app.ui.has_class(card, "collapsed"), "still open before the fold");
	run(&mut pane, 600.0);
	let ui = &pane.app.ui;
	assert!(ui.has_class(card, "collapsed"), "folded by itself");
	assert!(ui.has_class(card, "nopreview"), "to its head line, never a clamp");
	assert!(pane.events().is_empty(), "the program hears no toggle");
}

#[test]
fn a_folded_message_opened_by_the_user_stays_open() {
	let mut pane = Pane::new();
	pane.main(&[incoming("m", 1000.0)]);
	run(&mut pane, FOLD_MS + 100.0);
	let card = pane.el("m").expect("card drawn");
	assert!(pane.app.ui.has_class(card, "collapsed"));
	let head = pane.child(card, "sf-card-head");
	pane.click(head);
	pane.sync();
	assert!(!pane.app.ui.has_class(card, "collapsed"), "opened");
	run(&mut pane, 5000.0);
	assert!(!pane.app.ui.has_class(card, "collapsed"), "the user's choice holds");
}

#[test]
fn an_old_message_mounts_folded() {
	let mut pane = Pane::new();
	pane.main(&[incoming("m", 60_000.0)]);
	let card = pane.el("m").expect("card drawn");
	assert!(pane.app.ui.has_class(card, "collapsed"), "history starts folded");
	assert!(pane.app.ui.has_class(card, "nopreview"));
}

#[test]
fn a_live_irc_send_lands_open_and_folds_once_done() {
	let mut pane = Pane::new();
	pane.main(&[json!({"id": "t", "k": "tool",
		"p": {"name": "write", "title": ["IRC", "Peer", "woken"], "status": "running", "collapsible": true},
		"c": [{"id": "t.body", "k": "text", "p": {"text": "Wake up,\n\tPeer"}}]})]);
	let tool = pane.el("t").expect("tool drawn");
	let ui = &pane.app.ui;
	assert!(ui.has_class(tool, "sf-irc"));
	assert_eq!(attr(&pane, tool, "data-irc").as_deref(), Some("out"));
	let line = pane.child(pane.child(tool, "sf-tool-head"), "sf-tool-line");
	let preview = pane.child(line, "sf-irc-preview");
	assert_eq!(ui.text_content(preview), "Wake up,");

	run(&mut pane, FOLD_MS + 100.0);
	assert!(!pane.app.ui.has_class(tool, "collapsed"), "open while it runs");
	pane.frame(json!([["set", "t", {"status": "done"}]]));
	pane.sync();
	assert!(!pane.app.ui.has_class(tool, "collapsed"), "lands open");
	run(&mut pane, FOLD_MS + 100.0);
	assert!(pane.app.ui.has_class(tool, "collapsed"), "folded by itself");
	assert!(pane.app.ui.has_class(tool, "nopreview"));
	assert!(pane.events().is_empty(), "the program hears no toggle");
}
