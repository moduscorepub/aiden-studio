//! A finger held in the focused field: the field's own, not the pane's
//! context menu. Held still, it puts the caret under it and its lift asks for
//! the field's menu; dragged on, it moves the caret and asks for nothing.
//! Held on the composer around the field, it asks for that menu too.

use serde_json::json;
use aiden_math::Vec2;
use aiden_surface::Output;

use crate::support::Pane;

impl Pane {
	/// Where the caret of the focused field is drawn, as `(left, middle)`.
	fn caret_at(&mut self) -> Vec2 {
		let caret = self.app.ui.query_all(".sf-caret").expect("selector")[0];
		let r = self.app.ui.rect(caret).raw();
		Vec2::new(r.x, r.center().y)
	}
}

/// The carets (UTF-16) the caret-moving `edit` events among `out` put, in
/// order.
fn carets(out: &[Output]) -> Vec<u64> {
	out.iter()
		.filter_map(|o| match o {
			Output::Event(ev) if ev["ev"] == "edit" && ev["from"] == ev["to"] => ev["cursor"].as_u64(),
			_ => None,
		})
		.collect()
}

/// Whether `out` asks for the field's menu.
fn field_menu(out: &[Output]) -> bool {
	out.iter().any(|o| matches!(o, Output::FieldMenu { .. }))
}

#[test]
fn a_long_press_in_the_focused_input_opens_its_field_menu_not_the_panes() {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
		{"id": "in", "k": "input", "p": {"text": "hello world", "cursor": 0}},
	]}], ["focus", "in"]]));
	pane.sync();
	let caret = pane.caret_at();
	let start = caret + Vec2::new(2.0, 0.0);
	pane.frame(json!([["set", "in", {"cursor": 11}]]));
	pane.sync();
	let caret = pane.caret_at();
	let end = caret - Vec2::new(2.0, 0.0);
	pane.view.take();
	let pane_menu = pane.pane_menu();

	// Held still: the caret goes under the finger, the lift asks for the
	// field's menu.
	pane.hold_at(start);
	pane.lift(start);
	let out = pane.view.take();
	assert!(!pane_menu.get(), "the pane's menu stays shut");
	assert!(matches!(carets(&out)[..], [0 | 1]), "{out:?}");
	assert!(field_menu(&out), "{out:?}");
	assert!(!out.iter().any(|o| matches!(o, Output::Menu { .. })));

	// Dragged on: the caret follows the finger, and no menu.
	pane.hold_at(start);
	pane.drag_to(end);
	pane.lift(end);
	let out = pane.view.take();
	assert!(!pane_menu.get(), "the pane's menu stays shut");
	assert!(matches!(carets(&out)[..], [10 | 11]), "{out:?}");
	assert!(!field_menu(&out), "{out:?}");

	// A field without the focus leaves the hold to the pane.
	pane.frame(json!([["focus", null]]));
	pane.sync();
	pane.view.take();
	pane.hold_at(start);
	pane.lift(start);
	assert!(pane_menu.get(), "the pane's context menu");
	assert!(!field_menu(&pane.view.take()));
}

/// What a thumb holds a composer for is Paste, wherever on it the thumb
/// lands: on a chip of its bar, or on the caption it folds to. The pane's
/// menu (splits, Close) never opens there. + is a button: held, it asks for
/// nothing.
#[test]
fn a_finger_held_on_the_composer_asks_for_its_menu_not_the_panes() {
	let mut pane = Pane::new();
	pane.attach = true;
	pane.frame(json!([["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
		{"id": "n", "k": "col", "p": {"role": "omp.editor"}, "c": [
			{"id": "line", "k": "row", "p": {"role": "omp.composer.line"}, "c": [
				{"id": "ed", "k": "editor", "p": {"text": "draft", "cursor": 5}},
			]},
			{"id": "bar", "k": "row", "p": {"role": "omp.composer.bar"}, "c": [
				{"id": "model", "k": "text", "p": {"role": "omp.composer.model", "text": "opus"}},
				{"id": "usage", "k": "text", "p": {"role": "omp.composer.usage", "text": "9%"}},
			]},
		]},
	]}], ["focus", "ed"]]));
	pane.sync();
	pane.view.take();
	let pane_menu = pane.pane_menu();
	let asked_at = |out: &[Output]| {
		out.iter().find_map(|o| match o {
			Output::FieldMenu { x, y } => Some(aiden_math::Vec2::new(*x, *y)),
			_ => None,
		})
	};

	let chip = pane.middle(pane.el("model").expect("the model chip"));
	pane.hold_at(chip);
	pane.lift(chip);
	let out = pane.view.take();
	assert_eq!(asked_at(&out), Some(chip), "where the thumb is: {out:?}");
	assert!(!pane_menu.get(), "the pane's menu stays shut");

	let plus = pane.app.ui.query_all(".sf-attach").expect("selector")[0];
	let plus = pane.middle(plus);
	pane.hold_at(plus);
	pane.lift(plus);
	let out = pane.view.take();
	assert_eq!(asked_at(&out), None, "{out:?}");
	assert!(!out.iter().any(|o| matches!(o, Output::Attach { .. })), "a hold is no tap: {out:?}");
	assert!(!pane_menu.get(), "the pane's menu stays shut");

	// Folded (the pane lost the focus): the caption stands for the composer.
	pane.focused = false;
	pane.sync();
	pane.now += 400.0;
	pane.app.ui.update(pane.now);
	pane.sync();
	pane.view.take();
	let docks = pane
		.app
		.ui
		.query_all(".sf-dock.sf-folded")
		.expect("selector");
	assert_eq!(docks.len(), 1, "the composer folded");
	let folded = pane.middle(pane.el("n").expect("the composer"));
	pane.hold_at(folded);
	pane.lift(folded);
	let out = pane.view.take();
	assert_eq!(asked_at(&out), Some(folded), "{out:?}");
	assert!(!pane_menu.get(), "the pane's menu stays shut");
}

/// Without native editing (its `hello` lists no `edit`) the hold leaves the
/// caret to the program and still opens the field's menu (Paste).
#[test]
fn a_long_press_without_native_editing_only_asks_for_the_menu() {
	let mut pane = Pane::for_program(&[]);
	pane.frame(json!([["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
		{"id": "in", "k": "input", "p": {"text": "hello world", "cursor": 11}},
	]}], ["focus", "in"]]));
	pane.sync();
	let caret = pane.caret_at();
	let at = caret - Vec2::new(30.0, 0.0);
	pane.view.take();
	pane.hold_at(at);
	pane.drag_to(caret - Vec2::new(60.0, 0.0));
	pane.drag_to(at);
	pane.lift(at);
	let out = pane.view.take();
	assert!(carets(&out).is_empty(), "{out:?}");
	assert!(!field_menu(&out), "a drag asks for no menu: {out:?}");
	pane.hold_at(at);
	pane.lift(at);
	let out = pane.view.take();
	assert!(carets(&out).is_empty(), "{out:?}");
	assert!(field_menu(&out), "{out:?}");
}

/// Where the host's text system selects under a finger (Android's long
/// press and double tap select the word there), the finger's lift is that
/// selection's: it keeps it for the edit menu the host offers, instead of
/// placing the caret where it lifts.
#[test]
fn a_finger_lifting_from_the_hosts_selection_keeps_it() {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "dock", "s1", null, {"id": "dock", "k": "col", "c": [
		{"id": "in", "k": "input", "p": {"text": "hello world", "cursor": 0}},
	]}], ["focus", "in"]]));
	pane.sync();
	let at = pane.caret_at() + Vec2::new(2.0, 0.0);
	pane.frame(json!([["set", "in", {"cursor": 11}]]));
	pane.sync();
	pane.view.take();

	pane.touch_down(at);
	pane
		.view
		.host_select(&mut pane.app.ui, 6, 11)
		.expect("selects");
	pane.lift(at);
	let out = pane.view.take();
	assert!(carets(&out).is_empty(), "{out:?}");
	let host = pane
		.view
		.host_text(&mut pane.app.ui, true)
		.expect("published");
	assert_eq!(host.selection, (6, 11), "\"world\" stays selected");

	// A tap still places the caret.
	pane.tap_at(at);
	assert!(matches!(carets(&pane.view.take())[..], [0 | 1]));
}
