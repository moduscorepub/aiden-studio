//! README HTML that spans blocks, in the rendered editor: a lone
//! `<div align="center">` … `</div>` aligns the Markdown blocks between its
//! tags, and a `<details><summary>…</summary>` whose `</details>` comes
//! blocks later folds them while it is closed, as GitHub draws a README
//! ([`markup::Markup::open`]).
//!
//! The HTML blocks draw their own parts ([`super::nodes`]: the summary line,
//! nothing for a lone tag); [`apply`], run when the document or a toggle
//! changed, classes the top-level blocks between: `.md-center` /
//! `.md-right` / `.md-left`, and `.md-shut` while a `<details>` around them
//! is closed.

use aiden_markdown::{
	Align,
	edit::{Node, NodeType, view::DocView},
	markup,
};
use aiden_ui::{Document, NodeId};

use super::nodes::descendants_with;

/// The classes aligning a block, by alignment.
const ALIGNS: [(Align, &str); 3] =
	[(Align::Left, "md-left"), (Align::Center, "md-center"), (Align::Right, "md-right")];

/// An element an HTML block left open over the blocks after it.
struct Wrap {
	/// The alignment it sets.
	align:   Option<Align>,
	/// A `<details>`: its drawn element (`div.md-details.md-fold`).
	details: Option<NodeId>,
}

/// Aligns and folds the top-level blocks of `doc` (drawn by `view`) that
/// README HTML blocks open and close elements around. `classed` holds the
/// blocks the last call classed; the rest of a document keeps no classes,
/// so only blocks inside an element or opening one are looked up in the view
/// (each lookup walks it: typing in a long document stays cheap).
pub(super) fn apply(ui: &mut Document, view: &DocView, doc: &Node, classed: &mut Vec<NodeId>) {
	let mut wraps: Vec<Wrap> = Vec::new();
	let mut wrapped = Vec::new();
	let mut pos = 0;
	for i in 0..doc.child_count() {
		let node = doc.child(i);
		let text = (node.kind() == NodeType::HtmlBlock).then(|| node.text_content());
		let drawn = text.as_deref().and_then(markup::html_block);
		if let Some(m) = &drawn {
			wraps.truncate(wraps.len().saturating_sub(m.closes));
		}
		let opens = drawn.as_ref().is_some_and(|m| !m.open.is_empty());
		let dom = (opens || !wraps.is_empty())
			.then(|| view.node_dom(pos))
			.flatten();
		if let Some(dom) = dom
			&& !wraps.is_empty()
		{
			let align = wraps.iter().rev().find_map(|w| w.align);
			for (a, class) in ALIGNS {
				ui.toggle_class(dom, class, align == Some(a));
			}
			let shut = wraps
				.iter()
				.any(|w| w.details.is_some_and(|d| !ui.has_class(d, "open")));
			ui.toggle_class(dom, "md-shut", shut);
			wrapped.push(dom);
		}
		if let Some(m) = drawn {
			let mut folds = dom
				.map_or_default(|dom| descendants_with(ui, dom, "md-fold"))
				.into_iter();
			for open in m.open {
				let details = if open.details { folds.next() } else { None };
				wraps.push(Wrap { align: open.align, details });
			}
		}
		pos += node.node_size();
	}
	for &dom in classed.iter() {
		if wrapped.contains(&dom) || !ui.contains(dom) {
			continue;
		}
		for (_, class) in ALIGNS {
			ui.toggle_class(dom, class, false);
		}
		ui.toggle_class(dom, "md-shut", false);
	}
	*classed = wrapped;
}
