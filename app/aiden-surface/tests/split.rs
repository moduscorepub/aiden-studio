//! The `split` kind: what a drag on a handle sends, the panes' minimums, a
//! double click's reset and the program's `sizes` winning over local drags.

use serde_json::{Value, json};
use aiden_math::Vec2;
use aiden_ui::NodeId;
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// Split `id` with `props` over two text panes.
fn split(id: &str, props: Value) -> Value {
	json!({"id": id, "k": "split", "p": props, "c": [
		{"id": format!("{id}-a"), "k": "text", "p": {"text": "left"}},
		{"id": format!("{id}-b"), "k": "text", "p": {"text": "right"}},
	]})
}

/// Shows `node` alone in `main`.
fn show(pane: &mut Pane, node: Value) {
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [node]}]]));
	pane.sync();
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

/// Split `id`'s box and its handles.
fn handles(pane: &Pane, id: &str) -> (NodeId, Vec<NodeId>) {
	let el = pane.el(id).expect("split drawn");
	let frame = pane.child(el, "sf-split-box");
	let ui = &pane.app.ui;
	let handles = ui
		.children(frame)
		.iter()
		.copied()
		.filter(|&c| ui.has_class(c, "sf-split-handle"))
		.collect();
	(frame, handles)
}

/// Presses handle `handle` in its middle, moves to `to` px along `frame` from
/// its start and releases there.
fn drag(pane: &mut Pane, frame: NodeId, handle: NodeId, to: f32) {
	let b = pane.app.ui.rect(frame).raw();
	let r = pane.app.ui.rect(handle).raw();
	let y = r.center().y;
	pane.press(Vec2::new(r.center().x, y), 1);
	pane.move_to(Vec2::new(b.x + to, y));
	pane.release(Vec2::new(b.x + to, y));
}

/// The share handle `handle` shows for the pane before it, in percent.
fn shown(pane: &Pane, handle: NodeId) -> String {
	pane
		.app
		.ui
		.attr(handle, "aria-valuenow")
		.and_then(|v| v.text())
		.map(|t| t.to_string())
		.expect("aria-valuenow")
}

/// The `value` of `change` event `ev`, checked against `want` within 0.01.
fn assert_value(ev: &Value, want: &[f64]) {
	assert_eq!(ev["ev"], "change", "{ev}");
	let got: Vec<f64> = ev["value"]
		.as_array()
		.expect("value array")
		.iter()
		.map(|v| v.as_f64().expect("fraction"))
		.collect();
	assert_eq!(got.len(), want.len(), "{ev}");
	for (g, w) in got.iter().zip(want) {
		assert!((g - w).abs() < 0.01, "{got:?} vs {want:?}");
	}
}

#[test]
fn a_drag_resizes_at_once_and_reports_the_fractions_on_release() {
	let mut pane = Pane::new();
	show(&mut pane, split("s", json!({})));
	let (frame, hs) = handles(&pane, "s");
	assert_eq!(hs.len(), 1, "one handle between two panes");
	assert_eq!(shown(&pane, hs[0]), "50", "equal panes by default");
	// The handle's 1px leaves the rest to the panes.
	let room = pane.app.ui.rect(frame).raw().w - 1.0;
	drag(&mut pane, frame, hs[0], 0.3 * room + 0.5);
	assert_eq!(shown(&pane, hs[0]), "30", "drawn before any sync");
	let ev = events(&mut pane);
	assert_eq!(ev.len(), 1, "{ev:?}");
	assert_eq!(ev[0]["id"], "s");
	assert_eq!(ev[0]["sf"], "s1");
	assert_value(&ev[0], &[0.3, 0.7]);
	// A press that does not move sends nothing.
	let r = pane.app.ui.rect(hs[0]).raw();
	let at = r.center().to_array();
	pane.press(Vec2::from(at), 1);
	pane.release(Vec2::from(at));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}

#[test]
fn three_panes_move_only_the_two_beside_the_handle() {
	let mut pane = Pane::new();
	show(
		&mut pane,
		json!({"id": "s", "k": "split", "p": {"sizes": [0.2, 0.3, 0.5]}, "c": [
			{"id": "a", "k": "text", "p": {"text": "a"}},
			{"id": "b", "k": "text", "p": {"text": "b"}},
			{"id": "c", "k": "text", "p": {"text": "c"}},
		]}),
	);
	let (frame, hs) = handles(&pane, "s");
	assert_eq!(hs.len(), 2);
	assert_eq!(shown(&pane, hs[0]), "20");
	assert_eq!(shown(&pane, hs[1]), "30");
	let room = pane.app.ui.rect(frame).raw().w - 2.0;
	// The second handle sits after the first pane, its handle and the second.
	drag(&mut pane, frame, hs[1], 0.6 * room + 1.5);
	let ev = events(&mut pane);
	assert_eq!(ev.len(), 1, "{ev:?}");
	assert_value(&ev[0], &[0.2, 0.4, 0.4]);
}

#[test]
fn a_drag_stops_at_each_panes_minimum() {
	let mut pane = Pane::new();
	// 20 and 10 cells of the harness's 7.2px.
	show(&mut pane, split("s", json!({"min": ["20ch", "10ch"]})));
	let (frame, hs) = handles(&pane, "s");
	let room = pane.app.ui.rect(frame).raw().w - 1.0;
	drag(&mut pane, frame, hs[0], 10.0);
	let ev = events(&mut pane);
	assert_eq!(ev.len(), 1, "{ev:?}");
	let first = f64::from(144.0 / room);
	assert_value(&ev[0], &[first, 1.0 - first]);
	drag(&mut pane, frame, hs[0], room - 5.0);
	let ev = events(&mut pane);
	assert_eq!(ev.len(), 1, "{ev:?}");
	let last = f64::from(72.0 / room);
	assert_value(&ev[0], &[1.0 - last, last]);
}

#[test]
fn a_double_click_resets_to_sizes() {
	let mut pane = Pane::new();
	show(&mut pane, split("s", json!({"sizes": [0.4, 0.6]})));
	let (frame, hs) = handles(&pane, "s");
	let room = pane.app.ui.rect(frame).raw().w - 1.0;
	drag(&mut pane, frame, hs[0], 0.7 * room + 0.5);
	assert_value(&events(&mut pane)[0], &[0.7, 0.3]);
	pane.sync();
	let r = pane.app.ui.rect(hs[0]).raw();
	let at = r.center().to_array();
	pane.press(Vec2::from(at), 1);
	pane.release(Vec2::from(at));
	pane.press(Vec2::from(at), 2);
	pane.release(Vec2::from(at));
	assert_eq!(shown(&pane, hs[0]), "40");
	let ev = events(&mut pane);
	assert_eq!(ev.len(), 1, "{ev:?}");
	assert_value(&ev[0], &[0.4, 0.6]);
	// Already there: nothing to tell.
	pane.press(Vec2::from(at), 1);
	pane.release(Vec2::from(at));
	pane.press(Vec2::from(at), 2);
	pane.release(Vec2::from(at));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}

#[test]
fn a_local_drag_is_kept_by_key_until_the_program_changes_sizes() {
	let mut pane = Pane::new();
	show(&mut pane, split("s", json!({"key": "body", "sizes": [0.5, 0.5]})));
	let (frame, hs) = handles(&pane, "s");
	let room = pane.app.ui.rect(frame).raw().w - 1.0;
	drag(&mut pane, frame, hs[0], 0.25 * room + 0.5);
	events(&mut pane);
	pane.sync();
	// Rebuilt under a new id with the same key: the drag stays.
	pane.frame(json!([["del", "s"], [
		"add",
		"t",
		"main",
		null,
		split("t", json!({"key": "body", "sizes": [0.5, 0.5]}))
	]]));
	pane.sync();
	let (_, hs) = handles(&pane, "t");
	assert_eq!(shown(&pane, hs[0]), "25");
	// Another prop changing leaves it too.
	pane.frame(json!([["set", "t", {"variant": "tiles"}]]));
	pane.sync();
	assert_eq!(shown(&pane, hs[0]), "25");
	// New sizes win.
	pane.frame(json!([["set", "t", {"sizes": [0.6, 0.4]}]]));
	pane.sync();
	assert_eq!(shown(&pane, hs[0]), "60");
	assert_eq!(events(&mut pane), [] as [Value; 0], "the program's change is not echoed");
}

#[test]
fn a_surface_that_does_not_listen_keeps_its_panes() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [split("s", json!({}))]}],
		]}),
	));
	pane.sync();
	let (frame, hs) = handles(&pane, "s");
	let room = pane.app.ui.rect(frame).raw().w - 1.0;
	drag(&mut pane, frame, hs[0], 0.3 * room);
	assert_eq!(shown(&pane, hs[0]), "50");
	let r = pane.app.ui.rect(hs[0]).raw();
	let at = r.center().to_array();
	pane.press(Vec2::from(at), 2);
	pane.release(Vec2::from(at));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
