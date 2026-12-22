//! `skeleton`: counts clamp to their bounds, widths hold still across
//! redraws, and a `block` fills the size `min` and `max` give it.

use serde_json::{Value, json};
use aiden_ui::NodeId;

use crate::support::Pane;

fn skeleton(id: &str, props: Value) -> Value {
	json!({"id": id, "k": "skeleton", "p": props})
}

impl Pane {
	/// The shapes skeleton `id` draws (`i.sk-b`), in document order.
	fn shapes(&self, id: &str) -> Vec<NodeId> {
		let ui = &self.app.ui;
		let mut shapes = Vec::new();
		let mut stack = vec![self.el(id).expect("drawn")];
		while let Some(n) = stack.pop() {
			if ui.has_class(n, "sk-b") {
				shapes.push(n);
			}
			stack.extend(ui.children(n).iter().rev().copied());
		}
		shapes
	}

	/// The laid-out widths of `id`'s shapes.
	fn widths(&self, id: &str) -> Vec<f32> {
		self
			.shapes(id)
			.iter()
			.map(|&n| self.app.ui.box_size(n).w)
			.collect()
	}
}

#[test]
fn counts_hold_to_their_bounds() {
	let mut pane = Pane::new();
	pane.main(&[
		skeleton("none", json!({"lines": 0})),
		skeleton("many", json!({"lines": 1000})),
		skeleton("plain", json!({})),
		skeleton("odd", json!({"shape": "hexagon", "lines": -2})),
		skeleton("rows", json!({"shape": "rows"})),
		skeleton("tiles", json!({"shape": "card", "tiles": 99})),
		skeleton("avatar", json!({"shape": "avatar", "lines": 9})),
	]);
	assert_eq!(pane.shapes("none").len(), 1, "at least one line");
	assert_eq!(pane.shapes("many").len(), 24, "at most 24 lines");
	assert_eq!(pane.shapes("plain").len(), 3, "three lines by default");
	assert_eq!(pane.shapes("odd").len(), 3, "an unknown shape draws text");
	// Each row a dot, a bar and a value; each tile a label, a value and a sub
	// line.
	assert_eq!(pane.shapes("rows").len(), 4 * 3);
	assert_eq!(pane.shapes("tiles").len(), 8 * 3);
	assert_eq!(pane.shapes("avatar").len(), 3, "a disc and two lines, whatever `lines`");
}

#[test]
fn widths_hold_still_across_redraws() {
	let mut pane = Pane::new();
	pane.main(&[skeleton("sk", json!({"lines": 4}))]);
	let first = pane.widths("sk");
	assert!(first.iter().all(|&w| w > 0.0), "{first:?}");
	assert!(first.windows(2).any(|w| (w[0] - w[1]).abs() > 0.5), "a ragged edge: {first:?}");
	// Another variant restyles the same shapes.
	let shapes = pane.shapes("sk");
	pane.frame(json!([["set", "sk", {"variant": "pulse"}]]));
	pane.sync();
	assert_eq!(pane.shapes("sk"), shapes);
	assert_eq!(pane.widths("sk"), first);
	// Drawn again from scratch, the node draws the same edge.
	pane.frame(json!([["del", "sk"], [
		"add",
		"sk",
		"main",
		null,
		skeleton("sk", json!({"lines": 4}))
	]]));
	pane.sync();
	assert_eq!(pane.widths("sk"), first);
}

#[test]
fn a_block_fills_the_size_min_and_max_give_it() {
	let mut pane = Pane::new();
	pane.main(&[
		skeleton("plain", json!({"shape": "block"})),
		skeleton("tall", json!({"shape": "block", "min": {"h": "8lines"}})),
		skeleton("short", json!({"shape": "block", "max": {"h": "2lines"}})),
	]);
	let height = |pane: &Pane, id: &str| pane.app.ui.box_size(pane.shapes(id)[0]).h;
	let node = |pane: &Pane, id: &str| pane.app.ui.box_size(pane.el(id).expect("drawn")).h;
	assert!((height(&pane, "plain") - 72.0).abs() < 0.5, "{}", height(&pane, "plain"));
	assert!(height(&pane, "tall") > 72.0, "{}", height(&pane, "tall"));
	assert!((height(&pane, "tall") - node(&pane, "tall")).abs() < 0.5);
	assert!(height(&pane, "short") < 72.0, "{}", height(&pane, "short"));
	assert!((height(&pane, "short") - node(&pane, "short")).abs() < 0.5);
}
