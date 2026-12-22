//! Stat tiles (`docs/src/elements/data.md`): `stats`, a flat strip of tiles
//! side by side, each a label over a large tabular value and an optional sub
//! line, with no box of its own.
//!
//! DOM: `div.sf-stats(role=list) > div.sf-stat[data-tone](role=listitem,
//! title) > [div.sf-stat-label, div.sf-stat-value, div.sf-stat-sub]`; the
//! sub line hidden (`.sf-hidden`) unless given. Tiles take their own width
//! (14ch to 280px, the sheet's) from the start, a hairline between, and wrap
//! rather than squeeze.
//!
//! Tiles are the document's keyed children of the strip, by place
//! ([`aiden_ui::Document::reconcile_children`]): a tile whose item did not
//! change keeps its element untouched, one that did is patched in place, and
//! only the tiles past a shorter list go.

use serde_json::{Map, Value};
use aiden_term::Node;
use aiden_ui::Tag;

use crate::{
	props::Props,
	text,
	view::{self, Cx, Mounted, Pass},
};

/// The items drawn, by place, to patch only the tiles that changed.
#[derive(Default)]
struct Drawn(view::KeyedDrawn<usize, Map<String, Value>>);

/// A tile's parts, in order.
const PARTS: [(&str, &str); 3] =
	[("label", "sf-stat-label"), ("value", "sf-stat-value"), ("sub", "sf-stat-sub")];

/// Builds or patches a `stats` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let ui = &mut *cx.ui;
	if pass.first {
		ui.set_attr(m.el, "role", "list");
	}
	let items: Vec<&Map<String, Value>> = Props(node.props())
		.arr("items")
		.iter()
		.filter_map(Value::as_object)
		.collect();
	let strip = m.el;
	let drawn = m.state::<Drawn>();
	// By place; the tiles to fill are the new ones and those whose item
	// changed.
	let rows = items
		.into_iter()
		.enumerate()
		.map(|(i, item)| (i, item.clone()));
	let due = view::keyed_children(ui, strip, rows, &mut drawn.0, |doc, _| {
		let tile = doc.create(Tag::Div);
		doc.add_class(tile, "sf-stat");
		doc.set_attr(tile, "role", "listitem");
		for (_, class) in PARTS {
			let part = doc.create(Tag::Div);
			doc.add_class(part, class);
			doc.append(tile, part);
		}
		tile
	});
	for (tile, item) in due {
		let item = Props(&item);
		match item.tone() {
			Some(tone) => ui.set_attr(tile, "data-tone", tone.to_owned()),
			None => ui.remove_attr(tile, "data-tone"),
		}
		match item.str("title") {
			Some(title) => ui.set_attr(tile, "title", title.to_owned()),
			None => ui.remove_attr(tile, "title"),
		}
		let parts = ui.children(tile).to_vec();
		for ((key, _), part) in PARTS.into_iter().zip(parts) {
			let spans = item.text(key);
			ui.toggle_class(part, "sf-hidden", key == "sub" && spans.is_empty());
			text::render(ui, part, &spans);
		}
	}
}
