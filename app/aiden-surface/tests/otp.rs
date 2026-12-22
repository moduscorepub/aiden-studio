//! `otp`: cell clicks, the caret's precedence and clamping.

use serde_json::{Value, json};
use aiden_ui::NodeId;

use crate::support::{Pane, apc};

impl Pane {
	/// Puts otp node `otp` with `props` in `main`.
	fn otp(&mut self, props: Value) {
		self.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
			{"id": "otp", "k": "otp", "p": props},
		]}]]));
		self.sync();
	}

	/// The otp's cells, in order.
	fn cells(&self) -> Vec<NodeId> {
		self
			.app
			.ui
			.query_all("[data-id='otp'] .sf-otp-cell")
			.expect("selector")
	}

	/// The index of the active cell, and whether it shows the caret.
	fn active(&self) -> Option<(usize, bool)> {
		let ui = &self.app.ui;
		let cells = self.cells();
		let i = cells.iter().position(|&c| ui.has_class(c, "on"))?;
		let caret = ui
			.children(cells[i])
			.iter()
			.any(|&c| ui.has_class(c, "sf-otp-caret"));
		Some((i, caret))
	}

	/// The characters the cells show.
	fn cells_text(&self) -> String {
		self
			.cells()
			.iter()
			.map(|&c| self.app.ui.text_content(c))
			.collect()
	}
}

/// `action` `focus` on cell `value`.
fn focus(value: usize) -> Value {
	json!({"ev": "action", "id": "otp", "act": "focus", "value": value, "sf": "s1"})
}

#[test]
fn a_click_moves_the_caret_and_names_the_cell() {
	let mut pane = Pane::new();
	pane.otp(json!({"text": "4812"}));
	assert_eq!(pane.active(), Some((4, true)), "after the text");
	let cells = pane.cells();

	pane.click(cells[1]);
	assert_eq!(pane.events(), [focus(1)]);
	assert_eq!(pane.active(), Some((1, false)), "a filled cell: ring, no caret");

	// Past the text: the first empty cell.
	pane.click(cells[5]);
	assert_eq!(pane.events(), [focus(4)]);
	assert_eq!(pane.active(), Some((4, true)));
}

#[test]
fn the_programs_text_or_cursor_wins_over_a_click() {
	let mut pane = Pane::new();
	pane.otp(json!({"text": "48"}));
	let cells = pane.cells();
	pane.click(cells[0]);
	pane.events();
	assert_eq!(pane.active(), Some((0, false)));

	// Another prop keeps the user's caret.
	pane.frame(json!([["set", "otp", {"hint": "Code sent"}]]));
	pane.sync();
	assert_eq!(pane.active(), Some((0, false)));

	// The program types: its caret again.
	pane.frame(json!([["set", "otp", {"text": "481"}]]));
	pane.sync();
	assert_eq!(pane.active(), Some((3, true)));

	pane.click(cells[1]);
	pane.events();
	pane.frame(json!([["set", "otp", {"cursor": 2}]]));
	pane.sync();
	assert_eq!(pane.active(), Some((2, false)));
}

#[test]
fn disabled_or_quiet_codes_send_nothing() {
	let mut pane = Pane::new();
	pane.otp(json!({"text": "12", "disabled": true}));
	assert_eq!(pane.active(), None, "no caret while disabled");
	let cells = pane.cells();
	pane.click(cells[0]);
	assert_eq!(pane.events(), [] as [Value; 0]);
	assert_eq!(pane.active(), None);

	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				{"id": "otp", "k": "otp", "p": {"text": "12"}},
			]}],
		]}),
	));
	pane.sync();
	let cells = pane.cells();
	pane.click(cells[0]);
	assert_eq!(pane.events(), [] as [Value; 0]);
	assert_eq!(pane.active(), Some((2, true)), "the caret stays");
}

#[test]
fn length_text_and_cursor_are_clamped() {
	let mut pane = Pane::new();
	pane.otp(json!({}));
	assert_eq!(pane.cells().len(), 6, "six by default");
	assert_eq!(pane.active(), Some((0, true)));

	pane.frame(json!([["set", "otp", {"length": 40, "text": "1234567890123456"}]]));
	pane.sync();
	assert_eq!(pane.cells().len(), 12, "at most twelve");
	assert_eq!(pane.cells_text(), "123456789012", "text past the length is cut");
	assert_eq!(pane.active(), None, "a full code has no active cell");

	pane.frame(json!([["set", "otp", {"length": 0, "text": "", "cursor": 3}]]));
	pane.sync();
	assert_eq!(pane.cells().len(), 1, "at least one");
	assert_eq!(pane.active(), Some((0, true)), "a cursor past the text: the first empty cell");

	pane.frame(json!([["set", "otp", {"length": 4, "text": "12", "cursor": 9}]]));
	pane.sync();
	assert_eq!(pane.active(), Some((2, true)));
	pane.frame(json!([["set", "otp", {"cursor": -1}]]));
	pane.sync();
	assert_eq!(pane.active(), None, "a negative cursor hides the caret");
	pane.frame(json!([["set", "otp", {"cursor": 1}]]));
	pane.sync();
	assert_eq!(pane.active(), Some((1, false)));
}

#[test]
fn a_masked_code_never_shows_its_characters() {
	let mut pane = Pane::new();
	pane.otp(json!({"text": "4812", "mask": true}));
	assert_eq!(pane.cells_text(), "", "dots, not digits");
	let labels: Vec<String> = pane
		.cells()
		.iter()
		.filter_map(|&c| {
			pane
				.app
				.ui
				.attr(c, "aria-label")
				.and_then(|v| v.text())
				.map(|v| v.into_owned())
		})
		.collect();
	assert_eq!(labels[..4], [
		"Character 1 of 6: filled",
		"Character 2 of 6: filled",
		"Character 3 of 6: filled",
		"Character 4 of 6: filled"
	]);
	assert_eq!(labels[4], "Character 5 of 6");
}
