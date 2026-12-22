//! `avatars`: how many faces a stack shows for `max`, and what its overflow
//! chip lists.

use serde_json::{Value, json};

use crate::support::Pane;

impl Pane {
	/// The stack's avatars: each one's text, `+N` for the overflow chip,
	/// and the chip's tooltip.
	fn stack(&self, id: &str) -> (Vec<String>, Option<String>) {
		let ui = &self.app.ui;
		let row = self.child(self.el(id).expect("drawn"), "av-stack");
		let mut shown = Vec::new();
		let mut tip = None;
		for &av in ui.children(row) {
			shown.push(ui.text_content(av));
			if ui.has_class(av, "more") {
				tip = ui
					.attr(av, "title")
					.and_then(|v| v.text())
					.map(|v| v.into_owned());
			}
		}
		(shown, tip)
	}
}

fn people(n: usize) -> Value {
	let names = ["Ann Lee", "Bo Kim", "Cy Ray", "Di Fox", "Ed Moe"];
	Value::Array(names[..n].iter().map(|t| json!({"text": t})).collect())
}

#[test]
fn max_folds_the_rest_into_a_chip_listing_them() {
	let mut pane = Pane::new();
	pane.main(&[json!({"id": "s", "k": "avatars", "p": {"items": people(5), "max": 2}})]);
	let (shown, tip) = pane.stack("s");
	assert_eq!(shown, ["An", "Bo", "+3"]);
	assert_eq!(tip.as_deref(), Some("Cy Ray\nDi Fox\nEd Moe"));
}

#[test]
fn one_hidden_avatar_shows_itself_instead_of_plus_one() {
	let mut pane = Pane::new();
	pane.main(&[json!({"id": "s", "k": "avatars", "p": {"items": people(3), "max": 2}})]);
	assert_eq!(pane.stack("s"), (vec!["An".into(), "Bo".into(), "Cy".into()], None));
}

#[test]
fn no_max_or_enough_room_shows_everyone() {
	let mut pane = Pane::new();
	pane.main(&[
		json!({"id": "a", "k": "avatars", "p": {"items": people(4)}}),
		json!({"id": "b", "k": "avatars", "p": {"items": people(2), "max": 5}}),
		json!({"id": "c", "k": "avatars", "p": {"items": []}}),
	]);
	assert_eq!(pane.stack("a").0.len(), 4);
	assert_eq!(pane.stack("b").0, ["An", "Bo"]);
	assert!(pane.stack("c").0.is_empty());
}
