//! A long draft in a phone's composer scrolls within its share of the pane:
//! scrolled away from the caret it stays where the finger put it as the
//! pane's height changes under it (the keyboard's height, a banner), until
//! the caret moves; left at the caret it keeps the caret in view.

use serde_json::json;
use aiden_ui::{NodeId, ScrollBehavior};

use crate::support::Pane;

/// A phone pane whose dock holds a focused composer with a 30-line draft,
/// the caret at its end, in a pane 600 px tall.
fn draft() -> (Pane, String) {
	let mut p = Pane::new();
	p.phone = true;
	let text = (1..=30)
		.map(|i| format!("line {i}"))
		.collect::<Vec<_>>()
		.join("\n");
	p.frame(json!([
		["add", "main", "s1", null, {"id": "main", "k": "col"}],
		["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
			{"id": "n", "k": "col", "p": {"role": "omp.editor"}, "c": [
				{"id": "n.line", "k": "row", "p": {"role": "omp.composer.line"}, "c": [
					{"id": "n.input", "k": "editor", "p": {"text": text, "cursor": text.len(), "maxLines": 18}},
				]},
				{"id": "n.bar", "k": "row", "p": {"role": "omp.composer.bar"}, "c": [
					{"id": "n.usage", "k": "text", "p": {"role": "omp.composer.usage", "text": "$0.37"}},
				]},
			]},
		]}],
		["focus", "n.input"],
	]));
	pane_height(&mut p, 600.0);
	p.sync();
	(p, text)
}

/// Gives the dock a pane `h` px tall (termview's `--tv-h`), as the
/// keyboard's height does on a phone, and lets the view fit.
fn pane_height(p: &mut Pane, h: f32) {
	let dock = p.app.ui.children(p.app.ui.body())[1];
	p.app
		.ui
		.set_style(dock, format!("position:absolute;left:0;right:0;bottom:0;--tv-h:{h}px"));
	p.sync();
}

/// The draft's scroller.
fn scroller(p: &Pane) -> NodeId {
	let ed = p.el("n.input").expect("editor drawn");
	p.app.ui.children(ed)[0]
}

/// The draft's scroll offset and its furthest.
fn offset(p: &mut Pane) -> (f32, f32) {
	p.app.ui.update(p.now);
	let s = scroller(p);
	(p.app.ui.node(s).scroll[1], p.app.ui.max_scroll(s)[1])
}

/// The finger scrolls the draft to `top`.
fn scroll(p: &mut Pane, top: f32) {
	let s = scroller(p);
	p.app.ui.scroll_to(s, 0.0, top, ScrollBehavior::Instant);
	p.sync();
}

#[test]
fn a_draft_scrolled_away_from_its_caret_stays_put_as_the_pane_changes_height() {
	let (mut p, _) = draft();
	let (top, max) = offset(&mut p);
	assert!(max > 0.0 && (top - max).abs() < 0.5, "the caret at the end is in view: {top} of {max}");
	scroll(&mut p, 24.37);
	for h in [560.0, 523.5, 600.0, 480.0] {
		pane_height(&mut p, h);
		let (top, _) = offset(&mut p);
		assert!((top - 24.37).abs() < 0.5, "a {h} px pane keeps the draft where it was put: {top}");
	}
	// omp sends what it has unchanged (a frame while it works).
	p.frame(json!([["set", "n.usage", {"text": "$0.38"}]]));
	p.sync();
	assert!((offset(&mut p).0 - 24.37).abs() < 0.5, "a frame keeps it too");
}

#[test]
fn moving_the_caret_brings_a_scrolled_draft_back_to_it() {
	let (mut p, text) = draft();
	scroll(&mut p, 0.0);
	pane_height(&mut p, 560.0);
	p.frame(json!([["set", "n.input", {"cursor": text.len() - 1}]]));
	p.sync();
	let (top, max) = offset(&mut p);
	assert!((top - max).abs() < 0.5, "the caret on the last line is in view: {top} of {max}");
}

#[test]
fn a_draft_left_at_its_caret_keeps_it_in_view_as_the_pane_shrinks() {
	let (mut p, _) = draft();
	for h in [500.0, 600.0, 450.0] {
		pane_height(&mut p, h);
		let (top, max) = offset(&mut p);
		assert!((top - max).abs() < 0.5, "a {h} px pane shows the caret at the end: {top} of {max}");
	}
}
