//! Layout transitions (`transition: "layout"`, `motionKey`): a keyed box
//! rebuilt under another parent glides there from where it showed, the
//! boxes it pushes glide too, an update mid-way starts from where they show,
//! a key that leaves fades out where it was, and nothing moves without the
//! opt-in or for a key drawn twice.

use serde_json::{Value, json};
use aiden_ui::{NodeId, gfx::Rect};

use crate::support::Pane;

/// A text box drawn as node `id`, known by `key`.
fn card(id: &str, key: &str) -> Value {
	json!({"id": id, "k": "text", "p": {"motionKey": key, "text": key}})
}

/// Shows a board with `props`: Attention (its head alone) over Working (its
/// head, then `working`).
fn board(pane: &mut Pane, props: Value, working: &[Value]) {
	let mut kids = vec![json!({"id": "working-head", "k": "text",
		"p": {"motionKey": "working", "text": "Working"}})];
	kids.extend_from_slice(working);
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "board", "k": "col", "p": props, "c": [
			{"id": "attention", "k": "col", "c": [
				{"id": "attention-head", "k": "text",
					"p": {"motionKey": "attention", "text": "Attention"}},
			]},
			{"id": "working", "k": "col", "c": kids},
		]},
	]}]]));
	pane.sync();
}

/// Moves card `c7` from Working to the end of Attention.
fn flag(pane: &mut Pane) {
	pane.frame(json!([["del", "w-c7"], ["add", "a-c7", "attention", null, card("a-c7", "c7")]]));
	pane.sync();
}

/// Lets `ms` of document time pass.
fn advance(pane: &mut Pane, ms: f64) {
	pane.now += ms;
	pane.app.ui.update(pane.now);
}

/// Element `id`'s box as shown (transforms included).
fn shown(pane: &mut Pane, id: &str) -> Rect {
	let el = pane.el(id).expect("drawn");
	pane.app.ui.rect(el).raw()
}

/// Whether `a` and `b` are the same box, to a px.
fn same(a: Rect, b: Rect) -> bool {
	[(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
		.iter()
		.all(|(a, b)| (a - b).abs() < 1.0)
}

#[test]
fn a_card_moved_to_another_parent_glides_there_with_the_head_it_pushes() {
	let mut pane = Pane::new();
	board(&mut pane, json!({"transition": "layout"}), &[card("w-c7", "c7"), card("w-c8", "c8")]);
	let card_was = shown(&mut pane, "w-c7");
	let head_was = shown(&mut pane, "working-head");
	flag(&mut pane);
	// The new element shows where the old one was; Working's head too,
	// though both are laid out where they go.
	assert!(same(shown(&mut pane, "a-c7"), card_was), "{:?}", shown(&mut pane, "a-c7"));
	assert!(same(shown(&mut pane, "working-head"), head_was));
	advance(&mut pane, 100.0);
	let mid = shown(&mut pane, "a-c7");
	assert!(mid.y < card_was.y - 1.0, "under way: {mid:?}");
	advance(&mut pane, 150.0);
	let card_now = shown(&mut pane, "a-c7");
	let head_now = shown(&mut pane, "working-head");
	assert!(card_now.y < mid.y, "landed above where it was: {card_now:?}");
	assert!(head_now.y > head_was.y, "the head it pushed down: {head_now:?}");
	assert!(same(shown(&mut pane, "a-c7"), card_now), "at rest");
}

#[test]
fn an_update_mid_way_starts_from_where_the_card_shows() {
	let mut pane = Pane::new();
	board(&mut pane, json!({"transition": "layout", "transitionMs": 400}), &[
		card("w-c7", "c7"),
		card("w-c8", "c8"),
	]);
	let home = shown(&mut pane, "w-c7");
	flag(&mut pane);
	advance(&mut pane, 60.0);
	let mid = shown(&mut pane, "a-c7");
	assert!(!same(mid, home), "under way: {mid:?}");
	// Back to Working before it lands: the third element starts where the
	// second showed, not where either layout put it.
	pane.frame(json!([["del", "a-c7"], ["add", "w-c7", "working", "w-c8", card("w-c7", "c7")]]));
	pane.sync();
	assert!(same(shown(&mut pane, "w-c7"), mid), "{:?} vs {mid:?}", shown(&mut pane, "w-c7"));
	advance(&mut pane, 450.0);
	assert!(same(shown(&mut pane, "w-c7"), home));
}

#[test]
fn a_key_that_leaves_fades_out_where_it_showed() {
	let mut pane = Pane::new();
	board(&mut pane, json!({"transition": "layout"}), &[card("w-c7", "c7"), card("w-c8", "c8")]);
	let was = shown(&mut pane, "w-c7");
	pane.frame(json!([["del", "w-c7"]]));
	pane.sync();
	let ui = &pane.app.ui;
	let ghosts: Vec<NodeId> = ui
		.nodes
		.iter()
		.filter(|&(id, _)| ui.is_attached(id) && ui.has_class(id, "sf-leaving"))
		.map(|(id, _)| id)
		.collect();
	assert_eq!(ghosts.len(), 1);
	let ghost = ghosts[0];
	assert!(ui.attr(ghost, "inert").is_some());
	assert!(same(pane.app.ui.rect(ghost).raw(), was), "{:?}", pane.app.ui.rect(ghost).raw());
	advance(&mut pane, 250.0);
	pane.view.tick(&mut pane.app.ui, pane.now);
	assert!(!pane.app.ui.contains(ghost), "gone once faded");
}

#[test]
fn nothing_moves_without_the_opt_in_or_for_a_duplicate() {
	let moved = |pane: &mut Pane| {
		let at = shown(pane, "a-c7");
		advance(pane, 250.0);
		!same(shown(pane, "a-c7"), at)
	};
	let mut plain = Pane::new();
	board(&mut plain, json!({}), &[card("w-c7", "c7"), card("w-c8", "c8")]);
	flag(&mut plain);
	assert!(!moved(&mut plain), "no transition");
	let mut twice = Pane::new();
	board(&mut twice, json!({"transition": "layout"}), &[card("w-c7", "c7"), card("w-c8", "c7")]);
	flag(&mut twice);
	assert!(!moved(&mut twice), "a key drawn twice");
	// The head it pushed is keyed once: it still glides.
	let head = shown(&mut twice, "working-head");
	twice.frame(json!([["del", "a-c7"], ["add", "w-c7", "working", "w-c8", card("w-c7", "c7")]]));
	twice.sync();
	assert!(same(shown(&mut twice, "working-head"), head));
}
