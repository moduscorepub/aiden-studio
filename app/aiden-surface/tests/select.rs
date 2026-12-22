//! The `select` kind: the pointer opens and picks locally and reports it,
//! the program's `open` and `value` win when they change, and disabled or
//! quiet surfaces stay put.

use serde_json::{Value, json};
use aiden_math::Vec2;
use aiden_ui::NodeId;

use crate::support::{Pane, apc};

/// Three options, the middle one disabled.
fn options() -> Value {
	json!([
		{"value": "sonnet", "label": "Sonnet 4.5", "detail": "default"},
		{"value": "opus", "label": "Opus 4.1", "detail": "deep", "disabled": true},
		{"value": "haiku", "label": "Haiku 4.5", "detail": "fast"},
	])
}

/// A `select` node `s` with `props` over [`options`].
fn select(props: Value) -> Value {
	let mut p = json!({"options": options()});
	for (k, v) in props.as_object().expect("props") {
		p[k] = v.clone();
	}
	json!({"id": "s", "k": "select", "p": p})
}

impl Pane {
	/// The drawn descendants of node `id` with `class`, in document order.
	fn parts(&self, id: &str, class: &str) -> Vec<NodeId> {
		let ui = &self.app.ui;
		let mut out = Vec::new();
		let mut stack = vec![self.el(id).expect("drawn")];
		while let Some(n) = stack.pop() {
			if ui.has_class(n, class) {
				out.push(n);
			}
			stack.extend(ui.children(n).iter().rev());
		}
		out
	}

	/// Whether select `s` shows its menu (a menu playing its exit, `.closing`,
	/// is already closed).
	fn open(&self) -> bool {
		let open = self
			.parts("s", "sf-select-menu")
			.into_iter()
			.any(|m| !self.app.ui.has_class(m, "closing"));
		let btn = self.parts("s", "sf-select-btn")[0];
		let expanded = self
			.app
			.ui
			.attr(btn, "aria-expanded")
			.and_then(|v| v.text())
			.map(|v| v.into_owned());
		assert_eq!(expanded.as_deref(), Some(if open { "true" } else { "false" }));
		open
	}

	/// The text select `s`'s trigger shows as its value.
	fn trigger_text(&self) -> String {
		self.app.ui.text_content(self.parts("s", "sf-select-v")[0])
	}

	/// Clicks select `s`'s trigger and syncs.
	fn click_trigger(&mut self) {
		let btn = self.parts("s", "sf-select-btn")[0];
		self.click(btn);
		self.sync();
	}

	/// Clicks option `i` of select `s`'s open menu and syncs.
	fn click_option(&mut self, i: usize) {
		let row = self.parts("s", "sf-select-opt")[i];
		self.click(row);
		self.sync();
	}
}

/// The `toggle` event select `s` sends when its menu opens or closes.
fn toggle(open: bool) -> Value {
	json!({"ev": "toggle", "id": "s", "open": open, "sf": "s1"})
}

#[test]
fn a_click_opens_the_menu_and_a_pick_reports_the_change_and_closes_it() {
	let mut pane = Pane::new();
	pane.main(&[select(json!({"value": "sonnet"}))]);
	assert!(!pane.open());
	assert_eq!(pane.trigger_text(), "Sonnet 4.5");

	pane.click_trigger();
	assert!(pane.open(), "opened at once");
	assert_eq!(pane.events(), [toggle(true)]);

	pane.click_option(2);
	assert!(!pane.open(), "a pick closes the menu");
	assert_eq!(pane.trigger_text(), "Haiku 4.5", "the pick shows at once");
	assert_eq!(pane.events(), [
		json!({"ev": "change", "id": "s", "value": "haiku", "sf": "s1"}),
		toggle(false),
	]);
}

#[test]
fn the_current_or_a_disabled_option_sends_no_change() {
	let mut pane = Pane::new();
	pane.main(&[select(json!({"value": "sonnet"}))]);
	pane.click_trigger();
	pane.events();

	pane.click_option(1);
	assert!(pane.open(), "a disabled option is not picked");
	assert_eq!(pane.events(), [] as [Value; 0]);

	pane.click_option(0);
	assert!(!pane.open());
	assert_eq!(pane.events(), [toggle(false)], "the current value closes the menu only");
}

#[test]
fn a_changed_program_prop_wins_over_the_local_state() {
	let mut pane = Pane::new();
	pane.main(&[select(json!({"value": "sonnet"}))]);
	pane.click_trigger();
	pane.click_option(2);
	pane.events();

	// A frame that leaves `value` as drawn keeps the user's pick.
	pane.frame(json!([["set", "s", {"label": "Model"}]]));
	pane.sync();
	assert_eq!(pane.trigger_text(), "Haiku 4.5");
	// The program's new value wins (any option shows, disabled ones too).
	pane.frame(json!([["set", "s", {"value": "opus"}]]));
	pane.sync();
	assert_eq!(pane.trigger_text(), "Opus 4.1");

	// The program opens it; the user closes it; the program's next change of
	// `open` wins again.
	pane.frame(json!([["set", "s", {"open": true}]]));
	pane.sync();
	assert!(pane.open());
	pane.click_trigger();
	assert!(!pane.open());
	assert_eq!(pane.events(), [toggle(false)]);
	pane.frame(json!([["set", "s", {"open": false}]]));
	pane.sync();
	assert!(!pane.open());
	pane.frame(json!([["set", "s", {"open": true}]]));
	pane.sync();
	assert!(pane.open());
}

#[test]
fn a_press_outside_closes_the_menu() {
	let mut pane = Pane::new();
	pane.main(&[select(json!({"value": "sonnet"}))]);
	pane.click_trigger();
	pane.events();
	pane.press(Vec2::new(790.0, 590.0), 1);
	pane.release(Vec2::new(790.0, 590.0));
	pane.sync();
	assert!(!pane.open());
	assert_eq!(pane.events(), [toggle(false)]);
}

#[test]
fn a_disabled_select_or_a_quiet_surface_opens_nothing() {
	let mut pane = Pane::new();
	pane.main(&[select(json!({"value": "sonnet", "disabled": "Sign in to switch models"}))]);
	pane.click_trigger();
	assert!(!pane.open());
	assert_eq!(pane.events(), [] as [Value; 0]);
	// A program `open` does not open a disabled select either.
	pane.frame(json!([["set", "s", {"open": true}]]));
	pane.sync();
	assert!(!pane.open());

	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [select(json!({"value": "sonnet"}))]}],
		]}),
	));
	pane.sync();
	pane.click_trigger();
	assert!(!pane.open());
	assert_eq!(pane.events(), [] as [Value; 0]);
}
