//! A command block's lens rows on a phone: a finger's tap opens a row
//! (`activate`) at once, without selecting it, and a double tap opens it
//! once; the mouse, and lists outside a block, keep select and activate.

use serde_json::{Value, json};
use aiden_ui::{InputEvent, Modifiers, NodeId, Pointer, PointerButton, PointerType};
use aiden_surface::Output;

use crate::support::Pane;

/// A finger.
const FINGER: Pointer =
	Pointer { kind: PointerType::Touch, id: 7, pressure: 0.5, ..Pointer::MOUSE };

impl Pane {
	/// A pane (`phone` or not) showing a finished command's block whose lens
	/// lists two files, and a list of its own outside any block.
	fn lens(phone: bool) -> Self {
		let mut pane = Self::new();
		pane.phone = phone;
		let item = |id: &str| json!({"id": id, "k": "item", "p": {"label": id}});
		pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
			{"id": "b", "k": "block", "p": {"cmd": "git status", "lens": "git.status", "state": "done"}, "c": [
				{"id": "native", "k": "list", "c": [item("lib.rs"), item("main.rs")]},
				{"id": "raw", "k": "ansi", "p": {"text": "raw"}},
			]},
			{"id": "own", "k": "list", "c": [item("other")]},
		]}]]));
		pane.sync();
		pane
	}

	/// Taps `el` with a finger, as tap `clicks` of a multi-tap.
	fn tap(&mut self, el: NodeId, clicks: u32) {
		let r = self.app.ui.rect(el).raw();
		let (x, y) = (r.x + 4.0, r.center().y);
		let (button, mods) = (PointerButton::Primary, Modifiers::default());
		self.app.ui.handle_input(InputEvent::PointerDown {
			x,
			y,
			button,
			clicks,
			pointer: FINGER,
			mods,
		});
		self
			.app
			.ui
			.handle_input(InputEvent::PointerUp { x, y, button, pointer: FINGER, mods });
	}

	/// The events sent since the last call.
	fn sent(&mut self) -> Vec<Value> {
		self
			.view
			.take()
			.into_iter()
			.filter_map(|out| match out {
				Output::Event(ev) => Some(ev),
				_ => None,
			})
			.collect()
	}
}

/// `ev` on list `list`'s item `item`.
fn ev(ev: &str, list: &str, item: &str) -> Value {
	json!({"ev": ev, "id": list, "item": item, "sf": "s1"})
}

#[test]
fn a_tap_on_a_lens_row_opens_it_on_the_phone() {
	let mut pane = Pane::lens(true);
	pane.sent();
	let row = pane.el("main.rs").expect("the lens row drawn");
	pane.tap(row, 1);
	assert_eq!(pane.sent(), [ev("activate", "native", "main.rs")]);
	// A double tap opens it once.
	pane.tap(row, 1);
	pane.tap(row, 2);
	assert_eq!(pane.sent(), [ev("activate", "native", "main.rs")]);
	// The mouse still selects.
	pane.click(row);
	assert_eq!(pane.sent(), [ev("select", "native", "main.rs")]);
	// A list outside a command block keeps its select.
	let other = pane.el("other").expect("the other list's row drawn");
	pane.tap(other, 1);
	assert_eq!(pane.sent(), [ev("select", "own", "other")]);
}

#[test]
fn a_tap_on_a_lens_row_selects_it_off_the_phone() {
	let mut pane = Pane::lens(false);
	pane.sent();
	let row = pane.el("lib.rs").expect("the lens row drawn");
	pane.tap(row, 1);
	assert_eq!(pane.sent(), [ev("select", "native", "lib.rs")]);
}
