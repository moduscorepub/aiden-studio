//! Throwing a node (`actions.swipe`): a drag past the threshold toward a
//! side with an action flies the node off and then sends that action, as a
//! click would; a drag short of it, or toward a side without one, springs
//! it home and sends nothing; a click inside the node stays a click.

use serde_json::{Value, json};
use aiden_math::Vec2;

use crate::support::Pane;

/// Longer than the flight (`swipe::FLY_MS`).
const FLOWN_MS: f64 = 400.0;

impl Pane {
	/// The middle of node `id`'s element.
	fn mid(&mut self, id: &str) -> Vec2 {
		let el = self.el(id).expect("drawn");
		self.app.ui.rect(el).raw().center()
	}

	/// Node `id`'s `data-swipe`.
	fn swiping(&self, id: &str) -> Option<String> {
		let el = self.el(id).expect("drawn");
		self
			.app
			.ui
			.attr(el, "data-swipe")
			.and_then(|v| v.text())
			.map(|v| v.into_owned())
	}
}

/// A card thrown right (`yes`), left (`no`) or up (`skip`), holding a
/// title with a click action of its own.
fn show(pane: &mut Pane) {
	pane.main(&[json!({"id": "card", "k": "col", "p": {
		"actions": {"swipe": {"left": "no", "right": "yes", "up": "skip"}},
	}, "c": [
		{"id": "title", "k": "text", "p": {"text": "Dark mode by default?", "actions": {"click": "zoom-title"}}},
		{"id": "body", "k": "text", "p": {"text": "Follow the system until the user picks one."}},
	]})]);
	pane.view.take();
}

#[test]
fn a_drag_past_the_threshold_flies_off_then_sends_the_sides_action() {
	let mut pane = Pane::new();
	show(&mut pane);
	let from = pane.mid("body");
	pane.press(from, 1);
	pane.move_to(from + Vec2::new(40.0, 0.0));
	assert_eq!(pane.swiping("card"), None, "short of the threshold");
	pane.move_to(from + Vec2::new(220.0, 10.0));
	assert_eq!(pane.swiping("card").as_deref(), Some("right"));
	pane.release(from + Vec2::new(220.0, 10.0));
	assert_eq!(pane.events(), Vec::<Value>::new(), "nothing while it flies");
	// Still the right side's while it flies off.
	assert_eq!(pane.swiping("card").as_deref(), Some("right"));
	pane.pass(FLOWN_MS);
	assert_eq!(pane.events(), [json!({"ev": "action", "sf": "s1", "id": "card", "act": "yes"})]);
	pane.pass(FLOWN_MS);
	assert_eq!(pane.events(), Vec::<Value>::new(), "once");
}

#[test]
fn a_drag_short_of_the_threshold_or_toward_a_side_without_an_action_springs_home() {
	let mut pane = Pane::new();
	show(&mut pane);
	let from = pane.mid("body");
	// Short.
	pane.press(from, 1);
	pane.move_to(from + Vec2::new(-50.0, 0.0));
	pane.release(from + Vec2::new(-50.0, 0.0));
	// Down, far: no `down` action.
	pane.press(from, 1);
	pane.move_to(from + Vec2::new(0.0, 200.0));
	assert_eq!(pane.swiping("card"), None, "no side to throw toward");
	pane.release(from + Vec2::new(0.0, 200.0));
	pane.pass(3000.0);
	assert_eq!(pane.events(), Vec::<Value>::new());
	let card = pane.el("card").expect("drawn");
	assert!(!pane.app.ui.has_class(card, "sf-swiping"));
	assert!(!pane.app.ui.has_class(card, "sf-thrown"));
	// Thrown after all: the next drag still works.
	pane.press(from, 1);
	pane.move_to(from + Vec2::new(-220.0, 0.0));
	assert_eq!(pane.swiping("card").as_deref(), Some("left"));
	pane.release(from + Vec2::new(-220.0, 0.0));
	pane.pass(FLOWN_MS);
	assert_eq!(pane.events(), [json!({"ev": "action", "sf": "s1", "id": "card", "act": "no"})]);
}

#[test]
fn a_click_inside_stays_a_click_and_a_drag_from_there_sends_no_click() {
	let mut pane = Pane::new();
	show(&mut pane);
	let title = pane.mid("title");
	// A press that wobbles inside the dead zone is a click.
	pane.press(title, 1);
	pane.move_to(title + Vec2::new(2.0, 1.0));
	pane.release(title + Vec2::new(2.0, 1.0));
	pane.sync();
	assert_eq!(pane.events(), [
		json!({"ev": "action", "sf": "s1", "id": "title", "act": "zoom-title"})
	]);
	// A drag that starts on it throws the card, and clicks nothing.
	pane.press(title, 1);
	pane.move_to(title + Vec2::new(0.0, -120.0));
	assert_eq!(pane.swiping("card").as_deref(), Some("up"));
	pane.release(title + Vec2::new(0.0, -120.0));
	pane.pass(FLOWN_MS);
	assert_eq!(pane.events(), [json!({"ev": "action", "sf": "s1", "id": "card", "act": "skip"})]);
}

#[test]
fn a_thrown_node_the_program_keeps_comes_back() {
	let mut pane = Pane::new();
	show(&mut pane);
	let from = pane.mid("body");
	pane.press(from, 1);
	pane.move_to(from + Vec2::new(220.0, 0.0));
	pane.release(from + Vec2::new(220.0, 0.0));
	pane.pass(FLOWN_MS);
	assert_eq!(pane.events().len(), 1);
	let card = pane.el("card").expect("drawn");
	assert!(pane.app.ui.has_class(card, "sf-thrown"));
	pane.pass(2000.0);
	assert!(!pane.app.ui.has_class(card, "sf-thrown"), "back");
	assert_eq!(pane.swiping("card"), None);
}
