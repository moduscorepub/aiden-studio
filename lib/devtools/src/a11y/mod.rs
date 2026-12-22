//! Accessibility: the agent side.
//!
//! Publishes the document's accessibility
//! tree ([`aiden_ui::Document::accessibility_tree`], what `VoiceOver` and
//! Narrator read) as rows for the Accessibility panel, and the selected
//! element's node for the Elements sidebar's Accessibility pane.
//!
//! AccessKit ids of elements are their slotmap keys
//! ([`a11y::node_id`] / [`a11y::element`]), so a row maps back to its DOM
//! element and the selection to its node; an element the tree leaves out
//! (a generic `div`, `aria-hidden` content) reveals its nearest exposed
//! ancestor.

pub mod view;

use std::collections::{HashMap, HashSet};

use aiden_math::Rect;
use aiden_ui::{
	Document, NodeId,
	a11y::{
		self,
		accesskit::{self, Action, Node, Role, Toggled},
	},
};

use crate::{
	agent::Cx,
	link::{SideTab, Tab},
};

/// Republish interval while the document changes continuously, in ms.
const EVERY: f64 = 100.0;

/// One visible row of the tree (children of collapsed rows left out).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Row {
	/// The AccessKit id.
	pub key:    u64,
	/// The element it was made from (`None` for the window and text runs).
	pub node:   Option<NodeId>,
	/// Nesting depth (the window is 0).
	pub depth:  u16,
	/// The role (`Button`, `Heading`).
	pub role:   String,
	/// The accessible name (a text node's text).
	pub name:   String,
	/// Key states, space separated (`focusable expanded checked`).
	pub states: String,
	/// It has children.
	pub kids:   bool,
	/// Its children show.
	pub open:   bool,
}

/// An ancestor in [`Detail::path`].
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Crumb {
	/// The element it was made from.
	pub node: Option<NodeId>,
	/// The role.
	pub role: String,
	/// The accessible name.
	pub name: String,
}

/// The selected element's accessibility node (the Elements sidebar's
/// Accessibility pane).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Detail {
	/// The element.
	pub node:        Option<NodeId>,
	/// The element has a node of its own (else everything below describes
	/// nothing, and `path` ends at its nearest exposed ancestor).
	pub exposed:     bool,
	/// The role.
	pub role:        String,
	/// The accessible name.
	pub name:        String,
	/// The description.
	pub description: String,
	/// The value (fields, sliders, text).
	pub value:       String,
	/// States (`disabled`, `checked: true`, `level: 2`).
	pub states:      Vec<String>,
	/// Supported actions (`Click`, `Focus`).
	pub actions:     Vec<String>,
	/// The element's border box in viewport CSS px.
	pub bounds:      Option<Rect>,
	/// Exposed ancestors from the window down to the node (or its nearest
	/// exposed ancestor).
	pub path:        Vec<Crumb>,
}

/// What the Accessibility panel and pane show.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// The visible rows of the tree, in document order.
	pub rows:     Vec<Row>,
	/// The row of the selected element's node (or its nearest exposed
	/// ancestor).
	pub selected: Option<usize>,
	/// The selected element's node.
	pub detail:   Option<Detail>,
}

/// What the Accessibility panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Expands or collapses the row with AccessKit id `key`.
	Toggle {
		/// The row's AccessKit id.
		key:  u64,
		/// Expand (`true`) or collapse.
		open: bool,
	},
	/// Selects the element behind AccessKit id `key` (`$0`).
	Select(u64),
}

/// The agent's Accessibility state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// Collapsed rows' AccessKit ids.
	closed:   HashSet<u64>,
	/// A request changed what shows.
	dirty:    bool,
	/// The model may be out of date (it was hidden while the document
	/// changed).
	stale:    bool,
	/// The selection the model shows.
	selected: Option<NodeId>,
	/// When the model was last built (ms).
	last:     f64,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, _model: &mut Model, request: Request) {
	match request {
		Request::Toggle { key, open } => {
			if open {
				state.closed.remove(&key);
			} else {
				state.closed.insert(key);
			}
		},
		Request::Select(key) => {
			let node = a11y::element(cx.doc(), accesskit::NodeId(key));
			if node.is_some() {
				cx.select(node);
			}
		},
	}
	state.dirty = true;
}

/// Brings `model` up to date while the panel or the pane shows.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let shows = cx.view.tab == Tab::Accessibility || cx.view.side_shows(SideTab::Accessibility);
	if !shows {
		state.stale |= cx.changed;
		return;
	}
	let selected = cx.selected();
	let reselected = selected != state.selected;
	let due = state.dirty || state.stale || reselected || model.version == 0;
	if !(due || (cx.changed && cx.due(&mut state.last, EVERY))) {
		return;
	}
	state.dirty = false;
	state.stale = false;
	state.selected = selected;
	state.last = cx.now;
	let title = cx.target.title();
	let doc = cx.doc();
	let built = build(doc, &title, &mut state.closed, selected, reselected);
	if built.rows != model.rows || built.selected != model.selected || built.detail != model.detail {
		model.rows = built.rows;
		model.selected = built.selected;
		model.detail = built.detail;
		cx.bump(&mut model.version);
	}
}

/// What [`build`] makes.
struct Built {
	/// [`Model::rows`].
	rows:     Vec<Row>,
	/// [`Model::selected`].
	selected: Option<usize>,
	/// [`Model::detail`].
	detail:   Option<Detail>,
}

/// Builds the rows of `doc`'s tree (titled `title`) with `closed` rows
/// folded and the selected element's node; with `reveal`, unfolds the
/// selected node's ancestors first.
fn build(
	doc: &Document,
	title: &str,
	closed: &mut HashSet<u64>,
	selected: Option<NodeId>,
	reveal: bool,
) -> Built {
	let tree = doc.accessibility_tree(Some(title));
	let root = tree.tree.as_ref().map_or(a11y::WINDOW, |info| info.root);
	let nodes: HashMap<accesskit::NodeId, &Node> =
		tree.nodes.iter().map(|(id, n)| (*id, n)).collect();
	let mut parents: HashMap<accesskit::NodeId, accesskit::NodeId> = HashMap::new();
	for (id, node) in &tree.nodes {
		for child in node.children() {
			parents.insert(*child, *id);
		}
	}
	// The selected element's node, else its nearest exposed ancestor's.
	let target = selected.and_then(|sel| {
		doc.inclusive_ancestors(sel)
			.map(a11y::node_id)
			.find(|id| nodes.contains_key(id))
	});
	let chain = |from: accesskit::NodeId| {
		let mut chain = vec![from];
		let mut at = from;
		while let Some(&p) = parents.get(&at) {
			chain.push(p);
			at = p;
		}
		chain.reverse();
		chain
	};
	if reveal && let Some(target) = target {
		for id in chain(target) {
			if id != target {
				closed.remove(&id.0);
			}
		}
	}
	let mut rows = Vec::new();
	let mut stack = vec![(root, 0u16)];
	while let Some((id, depth)) = stack.pop() {
		let Some(node) = nodes.get(&id) else { continue };
		let kids: Vec<accesskit::NodeId> = node
			.children()
			.iter()
			.copied()
			.filter(|c| nodes.get(c).is_some_and(|n| n.role() != Role::TextRun))
			.collect();
		let open = !closed.contains(&id.0);
		rows.push(Row {
			key: id.0,
			node: a11y::element(doc, id),
			depth,
			role: format!("{:?}", node.role()),
			name: name(node),
			states: states(node).join(" "),
			kids: !kids.is_empty(),
			open,
		});
		if open {
			stack.extend(kids.iter().rev().map(|c| (*c, depth + 1)));
		}
	}
	let row = target.and_then(|t| rows.iter().position(|r| r.key == t.0));
	let detail = selected.map(|sel| {
		let path = target.map_or_default(chain);
		let path = path
			.iter()
			.filter_map(|id| nodes.get(id).map(|n| (id, n)))
			.map(|(id, n)| Crumb {
				node: a11y::element(doc, *id),
				role: format!("{:?}", n.role()),
				name: name(n),
			})
			.collect();
		let rect = doc.rect_now(sel).raw();
		let bounds = Some(rect);
		match nodes.get(&a11y::node_id(sel)) {
			Some(n) => Detail {
				node: Some(sel),
				exposed: true,
				role: format!("{:?}", n.role()),
				name: n.label().unwrap_or_default().to_owned(),
				description: n.description().unwrap_or_default().to_owned(),
				value: n.value().unwrap_or_default().to_owned(),
				states: states(n),
				actions: actions(n),
				bounds,
				path,
			},
			None => Detail { node: Some(sel), bounds, path, ..Detail::default() },
		}
	});
	Built { rows, selected: row, detail }
}

/// A node's accessible name: its label, else (text) its value.
fn name(node: &Node) -> String {
	node
		.label()
		.or_else(|| (node.role() == Role::Label).then(|| node.value()).flatten())
		.unwrap_or_default()
		.to_owned()
}

/// A node's key states, in a fixed order.
fn states(node: &Node) -> Vec<String> {
	let mut out = Vec::new();
	let mut flag = |on: bool, name: &str| {
		if on {
			out.push(name.to_owned());
		}
	};
	flag(node.supports_action(Action::Focus), &aiden_i18n::tr!("inspect.a11y.focusable"));
	flag(node.is_disabled(), &aiden_i18n::tr!("inspect.a11y.disabled"));
	flag(node.is_hidden(), &aiden_i18n::tr!("inspect.a11y.hidden"));
	flag(node.is_read_only(), &aiden_i18n::tr!("inspect.a11y.readonly"));
	flag(node.is_required(), &aiden_i18n::tr!("inspect.a11y.required"));
	flag(node.is_modal(), &aiden_i18n::tr!("inspect.a11y.modal"));
	flag(node.is_busy(), &aiden_i18n::tr!("inspect.a11y.busy"));
	if let Some(open) = node.is_expanded() {
		out.push(
			if open {
				aiden_i18n::tr!("inspect.a11y.expanded")
			} else {
				aiden_i18n::tr!("inspect.a11y.collapsed")
			}
			.into_owned(),
		);
	}
	if node.is_selected() == Some(true) {
		out.push(aiden_i18n::tr!("inspect.a11y.selected").into_owned());
	}
	match node.toggled() {
		Some(Toggled::True) => out.push(aiden_i18n::tr!("inspect.a11y.checked").into_owned()),
		Some(Toggled::Mixed) => out.push(aiden_i18n::tr!("inspect.a11y.mixed").into_owned()),
		Some(Toggled::False) => out.push(aiden_i18n::tr!("inspect.a11y.unchecked").into_owned()),
		None => {},
	}
	if let Some(level) = node.level() {
		out.push(aiden_i18n::tr!("inspect.a11y.level", level = level));
	}
	out
}

/// The actions a node supports that assistive technology offers.
fn actions(node: &Node) -> Vec<String> {
	[
		Action::Click,
		Action::Focus,
		Action::Expand,
		Action::Collapse,
		Action::Increment,
		Action::Decrement,
		Action::SetValue,
		Action::ScrollIntoView,
		Action::ShowContextMenu,
	]
	.into_iter()
	.filter(|a| node.supports_action(*a))
	.map(|a| format!("{a:?}"))
	.collect()
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Tag, a11y};
	use aiden_window::Driver as _;

	use super::Request;
	use crate::{Request as Top, SideTab, Tab, testing::Pair};

	#[test]
	fn rows_map_to_elements_and_selecting_either_side_reaches_the_other() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let body = doc.body();
		let nav = doc.create(Tag::Nav);
		doc.set_attr(nav, "aria-label", "Main");
		doc.append(body, nav);
		let save = doc.create(Tag::Button);
		doc.append_text(save, "Save");
		doc.append(nav, save);
		p.front.show(Tab::Accessibility);
		p.settle();
		let key = {
			let model = p.front.model();
			let row = model
				.a11y
				.rows
				.iter()
				.find(|r| r.node == Some(save))
				.expect("a row for the button");
			assert_eq!(row.role, "Button");
			assert_eq!(row.name, "Save");
			assert!(row.states.contains("focusable"));
			assert_eq!(row.key, a11y::node_id(save).0, "ids are the elements' keys");
			row.key
		};
		p.send(Top::A11y(Request::Select(key)));
		p.settle();
		let model = p.front.model();
		assert_eq!(model.selected, Some(save), "the row selects its element");
		let at = model.a11y.selected.expect("the selection's row");
		assert_eq!(model.a11y.rows[at].node, Some(save));
	}

	#[test]
	fn selecting_a_collapsed_descendant_reveals_it_and_unexposed_elements_say_so() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let body = doc.body();
		let nav = doc.create(Tag::Nav);
		doc.set_attr(nav, "aria-label", "Main");
		doc.append(body, nav);
		let wrap = doc.create(Tag::Div);
		doc.append(nav, wrap);
		let link = doc.create(Tag::Button);
		doc.append_text(link, "Home");
		doc.append(wrap, link);
		p.front.show(Tab::Accessibility);
		p.settle();
		let nav_key = a11y::node_id(nav).0;
		p.send(Top::A11y(Request::Toggle { key: nav_key, open: false }));
		p.settle();
		assert!(
			!p.front
				.model()
				.a11y
				.rows
				.iter()
				.any(|r| r.node == Some(link)),
			"folded"
		);
		p.send(Top::Select(Some(link)));
		p.settle();
		{
			let model = p.front.model();
			let at = model.a11y.selected.expect("revealed");
			assert_eq!(model.a11y.rows[at].node, Some(link));
		}
		p.front.show_side(SideTab::Accessibility);
		p.send(Top::Select(Some(wrap)));
		p.settle();
		let model = p.front.model();
		let detail = model.a11y.detail.as_ref().expect("detail");
		assert!(!detail.exposed, "a generic div is not exposed");
		assert_eq!(detail.path.last().map(|c| c.node), Some(Some(nav)), "nearest exposed ancestor");
	}
}
