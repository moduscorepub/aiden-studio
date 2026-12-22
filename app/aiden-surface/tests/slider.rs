//! `slider`: drags that follow the pointer, `change` on release with clamped,
//! stepped values, ranges kept in order, and the program's value winning
//! once it changes.

use serde_json::{Value, json};
use aiden_math::Vec2;
use aiden_ui::NodeId;
use aiden_surface::Output;

use crate::support::Pane;

/// A pane showing one slider `s` with `props`.
fn pane(props: Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "s", "k": "slider", "p": props},
	]}]]));
	pane.sync();
	pane
}

/// The slider's element.
fn slider(pane: &Pane) -> NodeId {
	pane.el("s").expect("slider drawn")
}

/// The point `t` (0–1, past the ends allowed) along the slider's rail.
fn at(pane: &mut Pane, t: f32) -> Vec2 {
	let track = pane.child(slider(pane), "sf-slider-track");
	let rail = pane.child(track, "sf-slider-rail");
	let r = pane.app.ui.rect(rail).raw();
	Vec2::new(r.x + t * r.w, r.center().y)
}

/// The value text the slider shows.
fn shown(pane: &Pane) -> String {
	pane.child_text(slider(pane), "sf-slider-value")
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

/// `change` of `s` with `value`.
fn change(value: Value) -> Value {
	json!({"ev": "change", "id": "s", "value": value, "sf": "s1"})
}

/// Presses and releases at `t` along the rail.
fn click(pane: &mut Pane, t: f32) {
	let p = at(pane, t);
	pane.press(p, 1);
	pane.release(p);
}

#[test]
fn a_drag_follows_the_pointer_and_changes_once_on_release() {
	let mut pane =
		pane(json!({"label": "Temperature", "min": 0, "max": 1, "step": 0.1, "value": 0.2}));
	assert_eq!(shown(&pane), "0.2");
	let p = at(&mut pane, 0.5);
	pane.press(p, 1);
	assert_eq!(shown(&pane), "0.5", "the press jumps there");
	let p = at(&mut pane, 0.73);
	pane.move_to(p);
	assert_eq!(shown(&pane), "0.7", "the drag follows in steps");
	assert!(events(&mut pane).is_empty(), "nothing is sent while dragging");
	let p = at(&mut pane, 1.4);
	pane.move_to(p);
	assert_eq!(shown(&pane), "1.0", "past the end clamps to max");
	pane.release(p);
	assert_eq!(events(&mut pane), [change(json!(1))]);
}

/// With `input`, the press and each new step of the drag send `input`, a
/// move within one step sends nothing, and the release still sends `change`.
#[test]
fn input_sends_each_new_value_while_dragging() {
	let input = |value: Value| json!({"ev": "input", "id": "s", "value": value, "sf": "s1"});
	let mut pane = pane(json!({"min": 0, "max": 10, "step": 1, "value": 2, "input": true}));
	let p = at(&mut pane, 0.5);
	pane.press(p, 1);
	assert_eq!(events(&mut pane), [input(json!(5))], "the press jumps there");
	let p = at(&mut pane, 0.52);
	pane.move_to(p);
	assert!(events(&mut pane).is_empty(), "the same step again sends nothing");
	let p = at(&mut pane, 0.7);
	pane.move_to(p);
	let p = at(&mut pane, 0.8);
	pane.move_to(p);
	assert_eq!(events(&mut pane), [input(json!(7)), input(json!(8))]);
	pane.release(p);
	assert_eq!(events(&mut pane), [change(json!(8))]);
}

#[test]
fn a_click_jumps_and_a_click_that_moves_nothing_sends_nothing() {
	let mut pane = pane(json!({"min": 0, "max": 100, "step": 5, "value": 10, "unit": "%"}));
	assert_eq!(shown(&pane), "10%");
	click(&mut pane, 0.62);
	assert_eq!(shown(&pane), "60%");
	assert_eq!(events(&mut pane), [change(json!(60))]);
	click(&mut pane, 0.61);
	assert_eq!(shown(&pane), "60%");
	assert!(events(&mut pane).is_empty());
	// The captured pointer may leave the track: before its start is min.
	let p = at(&mut pane, 0.3);
	pane.press(p, 1);
	let p = at(&mut pane, -0.5);
	pane.move_to(p);
	pane.release(p);
	assert_eq!(shown(&pane), "0%", "before the start clamps to min");
	assert_eq!(events(&mut pane), [change(json!(0))]);
}

#[test]
fn the_program_value_wins_once_it_changes() {
	let mut pane = pane(json!({"min": 0, "max": 100, "step": 1, "value": 10}));
	click(&mut pane, 0.6);
	assert_eq!(shown(&pane), "60");
	pane.sync();
	pane.frame(json!([["set", "s", {"label": "Opacity"}]]));
	pane.sync();
	assert_eq!(shown(&pane), "60", "another prop keeps the user's value");
	pane.frame(json!([["set", "s", {"value": 30}]]));
	pane.sync();
	assert_eq!(shown(&pane), "30", "a new value wins");
}

#[test]
fn program_values_are_clamped_and_stepped() {
	let mut pane = pane(json!({"min": 0, "max": 1, "step": 0.1, "value": 0.33}));
	assert_eq!(shown(&pane), "0.3");
	for (value, text) in [(json!(7), "1.0"), (json!(-2), "0.0"), (json!(0.66), "0.7")] {
		pane.frame(json!([["set", "s", {"value": value}]]));
		pane.sync();
		assert_eq!(shown(&pane), text);
	}
}

#[test]
fn a_range_keeps_its_ends_in_order() {
	let mut pane = pane(json!({
		"min": 0, "max": 2000, "step": 100, "value": [1200, 200], "format": "duration",
	}));
	assert_eq!(shown(&pane), "200 ms – 1.2 s", "the ends are put in order");
	// The press takes the nearer thumb; dragged past the other, it stops there.
	let p = at(&mut pane, 0.12);
	pane.press(p, 1);
	let p = at(&mut pane, 0.9);
	pane.move_to(p);
	assert_eq!(shown(&pane), "1.2 s – 1.2 s");
	pane.release(p);
	assert_eq!(events(&mut pane), [change(json!([1200, 1200]))]);
	// Thumbs together: the one that can move toward the press takes it.
	click(&mut pane, 0.95);
	assert_eq!(shown(&pane), "1.2 s – 1.9 s");
	assert_eq!(events(&mut pane), [change(json!([1200, 1900]))]);
	click(&mut pane, 0.2);
	assert_eq!(shown(&pane), "400 ms – 1.9 s");
	assert_eq!(events(&mut pane), [change(json!([400, 1900]))]);
}

#[test]
fn a_disabled_slider_does_not_move() {
	let mut pane = pane(json!({"min": 0, "max": 10, "step": 1, "value": 3, "disabled": true}));
	click(&mut pane, 0.9);
	assert_eq!(shown(&pane), "3");
	assert!(events(&mut pane).is_empty());
}
