//! Elements: the agent side.
//!
//! Keeps the expanded set and flattens the expanded part of the inspected DOM
//! into [`Row`]s (opening tags, inline short text, text nodes,
//! `::before`/`::after`, closing tags), applies DOM edits undoably, searches,
//! copies, forces element states, and publishes the Layout, Event Listeners
//! and Properties panes for the selection.
//!
//! Publishing costs what the expanded tree shows: collapsed subtrees are
//! never visited, the overlay subtree is skipped, and while the document
//! changes on its own the tree republishes at most every [`THROTTLE`] ms.

pub mod selector;
pub mod view;

use std::{borrow::Cow, fmt::Write as _};

use aiden_hash::HashSet;
use aiden_math::Insets;
use aiden_ui::{
	AttrValue, Document, ElementState, EventKind, InlineStyle, NodeId, NodeKind, ScrollBlock,
	css::{self, Keyword, Property},
};
#[cfg(feature = "webview")]
use aiden_webview::WebDocument as _;

use crate::{
	agent::{Cx, Level},
	link::{SideTab, Tab, View},
	node,
	overlay::Mark,
};

/// Ms between republishes while the document changes on its own.
const THROTTLE: f64 = 100.0;

/// Text an element shows on its opening row (`<h1>Title</h1>`) at most.
const INLINE_TEXT: usize = 80;

/// Characters a text row or attribute value carries at most.
const TEXT_MAX: usize = 400;

/// The overlay layer of the Layout pane's container outlines.
const LAYOUT_LAYER: &str = "layout";

/// Outline colors of the Layout pane's containers, in turn.
const LAYOUT_COLORS: &[&str] = &["#a855f7", "#0ea5e9", "#ec4899", "#10b981", "#f59e0b", "#ef4444"];

/// What a [`Row`] shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RowKind {
	/// An element's opening tag (with its closing tag when it is inline or
	/// collapsed).
	Open,
	/// An open element's closing tag.
	Close,
	/// A text node.
	Text,
	/// A `::before` / `::after` box.
	Pseudo,
}

/// What a row's element is, as small pills after its tag.
#[derive(
	Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Badges(u8);

impl Badges {
	/// Every badge with its label, in pill order.
	pub const ALL: &[(Self, &'static str)] = &[
		(Self::FLEX, "flex"),
		(Self::GRID, "grid"),
		(Self::SCROLL, "scroll"),
		(Self::WEB, "web"),
		(Self::PAINTER, "painter"),
		(Self::ANIM, "anim"),
	];
	/// Animating (transitions or animations running).
	pub const ANIM: Self = Self(1 << 5);
	/// `display: flex` / `inline-flex`.
	pub const FLEX: Self = Self(1);
	/// `display: grid` / `inline-grid`.
	pub const GRID: Self = Self(1 << 1);
	/// Draws with a custom painter.
	pub const PAINTER: Self = Self(1 << 4);
	/// A scroll container (`overflow: auto | scroll`).
	pub const SCROLL: Self = Self(1 << 2);
	/// A web view slot.
	pub const WEB: Self = Self(1 << 3);

	/// Whether every flag in `other` is set.
	pub const fn contains(self, other: Self) -> bool {
		self.0 & other.0 == other.0
	}

	/// Sets `other`.
	const fn insert(&mut self, other: Self) {
		self.0 |= other.0;
	}

	/// Whether no badge is set.
	pub const fn is_empty(self) -> bool {
		self.0 == 0
	}
}

/// One line of the Elements tree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Row {
	/// The node it shows.
	pub node:         NodeId,
	/// Nesting level (`html` is 0).
	pub depth:        u16,
	/// What it shows.
	pub kind:         RowKind,
	/// The tag name (`::before` for pseudo rows, empty for text).
	#[serde(deserialize_with = "node::tag_name")]
	pub tag:          Cow<'static, str>,
	/// Attributes as shown: `id`, `class`, the rest in order, `style`.
	/// Presence-only attributes have an empty value.
	pub attrs:        Vec<(String, String)>,
	/// A text row's text, or an inline element's only text.
	pub text:         String,
	/// The element has children it can expand to.
	pub has_children: bool,
	/// It is expanded.
	pub open:         bool,
	/// Pills after the tag.
	pub badges:       Badges,
	/// `display: none` (dimmed).
	pub hidden:       bool,
}

/// A breadcrumb: an ancestor of the selection (or itself).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Crumb {
	/// The element.
	pub node:  NodeId,
	/// `div.class` as [`node::describe`] names it.
	pub label: String,
}

/// The search bar's state.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Search {
	/// The query.
	pub query:   String,
	/// How many nodes match.
	pub count:   usize,
	/// The match shown (0-based).
	pub current: Option<usize>,
}

/// A flex or grid container in the Layout pane.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Container {
	/// The element.
	pub node:  NodeId,
	/// `div.class`.
	pub label: String,
	/// A grid (else flex) container.
	pub grid:  bool,
	/// Its overlay outline shows, in this color.
	pub color: Option<Cow<'static, str>>,
}

/// The Layout pane.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Layout {
	/// Every flex and grid container, in document order.
	pub containers: Vec<Container>,
	/// The selection's layout facts (`display`, `gap`, …).
	pub facts:      Vec<(String, String)>,
}

/// One handler in the Event Listeners pane.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listener {
	/// The element it is on.
	pub node:    NodeId,
	/// `div.class`.
	pub label:   String,
	/// It runs in the capture phase.
	pub capture: bool,
}

/// Handlers of one event kind.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListenerGroup {
	/// The kind.
	pub kind:      EventKind,
	/// `click`, `pointerdown`, ….
	pub name:      String,
	/// Its handlers, innermost element first.
	pub listeners: Vec<Listener>,
}

/// The Event Listeners pane.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listeners {
	/// Ancestors' handlers are listed too.
	pub ancestors: bool,
	/// Handlers by kind.
	pub groups:    Vec<ListenerGroup>,
}

/// A titled group of the Properties pane.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Section {
	/// Its title.
	pub title: std::borrow::Cow<'static, str>,
	/// `name`, `value` pairs.
	pub rows:  Vec<(String, String)>,
}

/// What the Elements panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:     u64,
	/// Elements whose states are forced (`:hov`), with the forced flags.
	pub forced:      Vec<(NodeId, ElementState)>,
	/// The expanded tree, flattened.
	pub rows:        Vec<Row>,
	/// Bumped when the view should scroll [`Model::reveal_node`] into view.
	pub reveal:      u64,
	/// What to scroll into view.
	pub reveal_node: Option<NodeId>,
	/// The selection's ancestors, outermost first, and itself.
	pub crumbs:      Vec<Crumb>,
	/// The search.
	pub search:      Search,
	/// An edit can be undone.
	pub can_undo:    bool,
	/// An undone edit can be redone.
	pub can_redo:    bool,
	/// Overlay outlines show for these containers.
	pub overlays:    Vec<NodeId>,
	/// The Layout pane.
	pub layout:      Layout,
	/// The Event Listeners pane.
	pub listeners:   Listeners,
	/// The Properties pane.
	pub properties:  Vec<Section>,
}

/// What Copy puts on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Copy {
	/// The subtree as indented HTML-ish text.
	Element,
	/// [`selector::unique`].
	Selector,
	/// `$("…")` for the console.
	LuaPath,
}

/// What the Elements panel (and the Styles pane's `:hov` and `.cls`) ask of
/// the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Forces `flag` (`:hover`, `:active`, `:focus`, `:focus-visible`,
	/// `:focus-within`) on `node`, or stops forcing it.
	ForceState {
		/// The element.
		node: NodeId,
		/// One [`ElementState`] flag.
		flag: ElementState,
		/// Force it, or stop.
		on:   bool,
	},
	/// Adds or removes class `class` on `node`.
	ToggleClass {
		/// The element.
		node:  NodeId,
		/// The class.
		class: String,
		/// Add it, or remove it.
		on:    bool,
	},
	/// Expands or collapses `node`.
	Expand(NodeId, bool),
	/// Expands `node` and every descendant.
	ExpandRecursive(NodeId),
	/// Collapses every descendant of `node` (it stays open).
	CollapseChildren(NodeId),
	/// Sets attribute `name` (`class` and `style` too) to `value`.
	SetAttr {
		/// The element.
		node:  NodeId,
		/// The attribute.
		name:  String,
		/// Its new value.
		value: String,
	},
	/// Removes attribute `name`.
	RemoveAttr {
		/// The element.
		node: NodeId,
		/// The attribute.
		name: String,
	},
	/// Renames attribute `from` to `to`, keeping its value.
	RenameAttr {
		/// The element.
		node: NodeId,
		/// The old name.
		from: String,
		/// The new name.
		to:   String,
	},
	/// Replaces a text node's text, or an element's text content.
	SetText {
		/// The node.
		node: NodeId,
		/// The text.
		text: String,
	},
	/// Takes `node` out of the document (undoable).
	Remove(NodeId),
	/// Undoes the last edit.
	Undo,
	/// Redoes the last undone edit.
	Redo,
	/// Restores all Elements edits in one step.
	Reset,
	/// Toggles inline `visibility: hidden` (H).
	ToggleHidden(NodeId),
	/// Inserts a deep copy after `node` (handlers are not copied).
	Duplicate(NodeId),
	/// Moves `node` before its previous (`true`) or after its next sibling.
	Move(NodeId, bool),
	/// Scrolls the inspected window so `node` shows.
	ScrollIntoView(NodeId),
	/// Focuses `node` in the inspected window.
	Focus(NodeId),
	/// Finds nodes by text, tag, attribute or CSS selector.
	Search(String),
	/// Shows the next (`true`) or previous match.
	SearchStep(bool),
	/// Copies `node` as `what`.
	Copy(NodeId, Copy),
	/// Shows or hides `node`'s flex or grid overlay outline.
	LayoutOverlay(NodeId, bool),
	/// Lists ancestors' handlers in the Event Listeners pane, or not.
	ListenerAncestors(bool),
	/// Removes `node`'s handlers of `kind`.
	RemoveListeners(NodeId, EventKind),
}

impl Request {
	/// The target may have removed the node since the inspector displayed it.
	const fn node(&self) -> Option<NodeId> {
		match self {
			Self::ForceState { node, .. }
			| Self::ToggleClass { node, .. }
			| Self::SetAttr { node, .. }
			| Self::RemoveAttr { node, .. }
			| Self::RenameAttr { node, .. }
			| Self::SetText { node, .. }
			| Self::Expand(node, _)
			| Self::ExpandRecursive(node)
			| Self::CollapseChildren(node)
			| Self::Remove(node)
			| Self::ToggleHidden(node)
			| Self::Duplicate(node)
			| Self::Move(node, _)
			| Self::ScrollIntoView(node)
			| Self::Focus(node)
			| Self::Copy(node, _)
			| Self::LayoutOverlay(node, _)
			| Self::RemoveListeners(node, _) => Some(*node),
			Self::Undo
			| Self::Redo
			| Self::Reset
			| Self::Search(_)
			| Self::SearchStep(_)
			| Self::ListenerAncestors(_) => None,
		}
	}
}

/// An undoable DOM edit.
#[derive(Debug)]
enum Edit {
	/// An attribute changed (`None`: absent).
	Attr { node: NodeId, name: String, old: Option<AttrValue>, new: Option<AttrValue> },
	/// The class list changed.
	Classes { node: NodeId, old: Vec<String>, new: Vec<String> },
	/// The inline style changed.
	Style { node: NodeId, old: Box<Option<InlineStyle>>, new: Box<Option<InlineStyle>> },
	/// The text changed.
	Text { node: NodeId, old: String, new: String },
	/// The node moved: `(parent, next sibling)`, `None` while detached.
	Place { node: NodeId, from: Place, to: Place },
	/// Several edits as one step.
	Batch(Vec<Self>),
}

/// Where a node sits: its parent and the sibling it precedes; `None`
/// while detached.
type Place = Option<(NodeId, Option<NodeId>)>;

/// The agent's Elements state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// Expanded elements.
	expanded:  HashSet<NodeId>,
	/// `html` and `body` were expanded.
	init:      bool,
	/// A request changed what shows: republish now.
	dirty:     bool,
	/// The document changed since the last republish.
	stale:     bool,
	/// When the tree last republished (ms).
	last:      f64,
	/// The selection last seen.
	selected:  Option<NodeId>,
	/// Bumped to reveal the selection.
	reveal:    u64,
	/// Edits to undo, oldest first.
	undo:      Vec<Edit>,
	/// Edits to redo, newest undone last.
	redo:      Vec<Edit>,
	/// The search query.
	query:     String,
	/// Its matches.
	matches:   Vec<NodeId>,
	/// The match shown.
	current:   Option<usize>,
	/// Forced element states.
	forced:    Vec<(NodeId, ElementState)>,
	/// Containers with overlay outlines.
	overlays:  Vec<NodeId>,
	/// The overlay outlines drew something last time.
	marked:    bool,
	/// The Event Listeners pane lists ancestors.
	ancestors: bool,
	/// What the front-end showed at the last publish.
	view:      Option<View>,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, _model: &mut Model, request: Request) {
	if request.node().is_some_and(|node| !cx.doc().contains(node)) {
		return;
	}
	state.dirty = true;
	match request {
		Request::ForceState { node, flag, on } => force(state, cx, node, flag, on),
		Request::ToggleClass { node, class, on } => {
			let doc = cx.doc();
			let old = classes(doc, node);
			let mut new = old.clone();
			new.retain(|c| *c != class);
			if on {
				new.push(class);
			}
			commit(state, cx, Edit::Classes { node, old, new });
		},
		Request::Expand(node, on) => {
			if on {
				state.expanded.insert(node);
			} else {
				state.expanded.remove(&node);
			}
		},
		Request::ExpandRecursive(node) => {
			let doc = cx.target.document();
			let skip = cx.core.overlay.root();
			let mut stack = vec![node];
			while let Some(at) = stack.pop() {
				if Some(at) == skip || doc.node(at).is_text() || doc.node(at).pseudo.is_some() {
					continue;
				}
				state.expanded.insert(at);
				stack.extend_from_slice(doc.children(at));
			}
		},
		Request::CollapseChildren(node) => {
			let doc = cx.target.document();
			let mut stack = doc.children(node).to_vec();
			while let Some(at) = stack.pop() {
				if state.expanded.remove(&at) {
					stack.extend_from_slice(doc.children(at));
				}
			}
		},
		Request::SetAttr { node, name, value } => set_attr(state, cx, node, &name, Some(&value)),
		Request::RemoveAttr { node, name } => set_attr(state, cx, node, &name, None),
		Request::RenameAttr { node, from, to } => rename_attr(state, cx, node, &from, &to),
		Request::SetText { node, text } => set_text(state, cx, node, text),
		Request::Remove(node) => remove(state, cx, node),
		Request::Undo => {
			if let Some(edit) = state.undo.pop() {
				apply(cx.doc(), &edit, false);
				state.redo.push(edit);
			}
		},
		Request::Redo => {
			if let Some(edit) = state.redo.pop() {
				apply(cx.doc(), &edit, true);
				state.undo.push(edit);
			}
		},
		Request::Reset => reset(state, cx.doc()),
		Request::ToggleHidden(node) => {
			let doc = cx.doc();
			if doc.node(node).is_text() {
				return;
			}
			let old = doc.node(node).inline.as_deref().cloned();
			if old.as_ref().is_some_and(has_visibility) {
				doc.style(node).clear(Property::Visibility);
			} else {
				doc.style(node).text(Property::Visibility, "hidden");
			}
			let new = doc.node(node).inline.as_deref().cloned();
			let old = Box::new(old);
			let new = Box::new(new);
			commit(state, cx, Edit::Style { node, old, new });
		},
		Request::Duplicate(node) => duplicate(state, cx, node),
		Request::Move(node, up) => move_sibling(state, cx, node, up),
		Request::ScrollIntoView(node) => cx.doc().scroll_into_view(node, ScrollBlock::Center),
		Request::Focus(node) => cx.doc().focus(node),
		Request::Search(query) => {
			let doc = cx.target.document();
			state.matches = search(doc, cx.core.overlay.root(), &query);
			state.query = query;
			state.current = (!state.matches.is_empty()).then_some(0);
			if let Some(node) = state.matches.first().copied() {
				cx.select(Some(node));
			}
		},
		Request::SearchStep(forward) => {
			let n = state.matches.len();
			if n > 0 {
				let at = state.current.map_or_default(|c| {
					if forward {
						(c + 1) % n
					} else {
						(c + n - 1) % n
					}
				});
				state.current = Some(at);
				cx.select(Some(state.matches[at]));
				state.reveal += 1;
			}
		},
		Request::Copy(node, what) => {
			let doc = cx.target.document();
			let text = match what {
				Copy::Element => {
					let mut out = String::new();
					outline(doc, cx.core.overlay.root(), node, 0, &mut out);
					out
				},
				Copy::Selector => selector::unique(doc, node),
				Copy::LuaPath => {
					let sel = selector::unique(doc, node);
					format!("$(\"{}\")", sel.replace('\\', "\\\\").replace('"', "\\\""))
				},
			};
			cx.target.copy(&text);
		},
		Request::LayoutOverlay(node, on) => {
			state.overlays.retain(|n| *n != node);
			if on {
				state.overlays.push(node);
			}
		},
		Request::ListenerAncestors(on) => state.ancestors = on,
		Request::RemoveListeners(node, kind) => cx.target.remove_listeners(node, kind),
	}
}

/// Brings `model` up to date.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	reapply_forced(state, cx.doc());
	if !state.init {
		state.init = true;
		let doc = cx.target.document();
		state.expanded.insert(doc.root());
		state.expanded.insert(doc.body());
		state.dirty = true;
	}
	let selected = cx.selected();
	if selected != state.selected || cx.core.selection_changed {
		state.selected = selected;
		if let Some(node) = selected {
			let doc = cx.target.document();
			for a in doc.ancestors(node) {
				state.expanded.insert(a);
			}
			state.reveal += 1;
		}
		state.dirty = true;
	}
	state.stale |= cx.changed;
	if state.view != Some(cx.view) {
		state.view = Some(cx.view);
		state.dirty = true;
	}
	let republish = state.dirty || (state.stale && cx.due(&mut state.last, THROTTLE));
	if !republish {
		return;
	}
	let shows = cx.view.tab == Tab::Elements;
	if state.dirty {
		state.last = cx.now;
	}
	state.dirty = false;
	draw_overlays(state, cx);
	if !shows {
		// Rebuilt once the panel shows again.
		state.stale = true;
		let changed = sync_small(state, model);
		if changed {
			cx.bump(&mut model.version);
		}
		return;
	}
	state.stale = false;
	let mut changed = sync_small(state, model);
	let doc = cx.target.document();
	let skip = cx.core.overlay.root();
	state.expanded.retain(|n| doc.contains(*n));
	let mut rows = Vec::with_capacity(model.rows.len().max(64));
	flatten(doc, skip, &state.expanded, &mut rows);
	if rows != model.rows {
		model.rows = rows;
		changed = true;
	}
	let crumbs = crumbs(doc, selected);
	if crumbs != model.crumbs {
		model.crumbs = crumbs;
		changed = true;
	}
	if model.reveal != state.reveal {
		model.reveal = state.reveal;
		model.reveal_node = selected;
		changed = true;
	}
	if cx.view.side_shows(SideTab::Layout) {
		let layout = layout(state, doc, skip, selected);
		if layout != model.layout {
			model.layout = layout;
			changed = true;
		}
	}
	if cx.view.side_shows(SideTab::Listeners) {
		let listeners = listeners(state, cx, selected);
		if listeners != model.listeners {
			model.listeners = listeners;
			changed = true;
		}
	}
	if cx.view.side_shows(SideTab::Properties) {
		let doc = cx.target.document();
		let props = selected.map_or_default(|n| properties(doc, n));
		if props != model.properties {
			model.properties = props;
			changed = true;
		}
	}
	if changed {
		cx.bump(&mut model.version);
	}
}

/// Restores Elements edits and clears forced states and layout outlines.
pub(crate) fn detach(state: &mut State, cx: &mut Cx<'_>) {
	let doc = cx.target.document();
	reset(state, doc);
	discard_redo(state, doc);
	for (node, flags) in state.forced.drain(..) {
		if doc.contains(node) {
			doc.node_mut(node).element_state.set(flags, false);
			doc.mark_style(node);
		}
	}
	state.overlays.clear();
	cx.core.overlay.marks(doc, LAYOUT_LAYER, &[]);
}

/// Copies the small model parts (search, undo, forced, overlays); returns
/// whether any changed.
fn sync_small(state: &State, model: &mut Model) -> bool {
	let mut changed = false;
	let search =
		Search { query: state.query.clone(), count: state.matches.len(), current: state.current };
	if search != model.search {
		model.search = search;
		changed = true;
	}
	let (undo, redo) = (!state.undo.is_empty(), !state.redo.is_empty());
	if (undo, redo) != (model.can_undo, model.can_redo) {
		model.can_undo = undo;
		model.can_redo = redo;
		changed = true;
	}
	if model.forced != state.forced {
		model.forced.clone_from(&state.forced);
		changed = true;
	}
	if model.overlays != state.overlays {
		model.overlays.clone_from(&state.overlays);
		changed = true;
	}
	changed
}

/// Forces or releases `flag` on `node`.
fn force(state: &mut State, cx: &mut Cx<'_>, node: NodeId, flag: ElementState, on: bool) {
	let doc = cx.doc();
	if !doc.contains(node) || doc.node(node).is_text() {
		return;
	}
	let at = state.forced.iter().position(|(n, _)| *n == node);
	let mut flags = at.map_or_default(|i| state.forced[i].1);
	flags.set(flag, on);
	match at {
		Some(i) if flags == ElementState::default() => {
			state.forced.remove(i);
		},
		Some(i) => state.forced[i].1 = flags,
		None if on => state.forced.push((node, flags)),
		None => {},
	}
	doc.node_mut(node).element_state.set(flag, on);
	doc.mark_style(node);
}

/// Sets forced flags input cleared again (the pointer moved, a press
/// ended), dropping removed nodes.
fn reapply_forced(state: &mut State, doc: &mut Document) {
	state.forced.retain(|(n, _)| doc.contains(*n));
	for &(node, flags) in &state.forced {
		if !doc.node(node).element_state.contains(flags) {
			doc.node_mut(node).element_state.set(flags, true);
			doc.mark_style(node);
		}
	}
}

/// Applies `edit` and remembers it for undo.
fn commit(state: &mut State, cx: &mut Cx<'_>, edit: Edit) {
	let doc = cx.doc();
	apply(doc, &edit, true);
	state.undo.push(edit);
	discard_redo(state, doc);
}

/// Rolls back live edits in reverse order, keeping the reset redoable as one
/// step.
fn reset(state: &mut State, doc: &mut Document) {
	if state.undo.is_empty() {
		return;
	}
	for edit in state.undo.iter().rev() {
		apply(doc, edit, false);
	}
	let edit = if state.undo.len() == 1 {
		state.undo.pop().unwrap()
	} else {
		Edit::Batch(std::mem::take(&mut state.undo))
	};
	state.redo.push(edit);
}

/// Releases detached nodes created by edits that are no longer redoable.
fn discard_redo(state: &mut State, doc: &mut Document) {
	fn discard(doc: &mut Document, edit: Edit) {
		match edit {
			Edit::Place { node, from: None, .. }
				if doc.contains(node) && doc.parent(node).is_none() =>
			{
				doc.remove(node);
			},
			Edit::Batch(edits) => {
				for edit in edits {
					discard(doc, edit);
				}
			},
			_ => {},
		}
	}

	for edit in state.redo.drain(..) {
		discard(doc, edit);
	}
}

/// Applies `edit` forward, or reverts it.
fn apply(doc: &mut Document, edit: &Edit, forward: bool) {
	/// The side of an edit to apply.
	const fn pick<'a, T>(forward: bool, old: &'a T, new: &'a T) -> &'a T {
		if forward { new } else { old }
	}
	match edit {
		Edit::Attr { node, .. }
		| Edit::Classes { node, .. }
		| Edit::Style { node, .. }
		| Edit::Text { node, .. }
		| Edit::Place { node, .. }
			if !doc.contains(*node) => {},
		Edit::Attr { node, name, old, new } => match pick(forward, old, new) {
			Some(value) => doc.set_attr(*node, name, value.clone()),
			None => doc.remove_attr(*node, name),
		},
		Edit::Classes { node, old, new } => {
			set_classes(doc, *node, pick::<Vec<String>>(forward, old, new));
		},
		Edit::Style { node, old, new } => {
			doc.set_style(*node, (**pick(forward, old, new)).clone().unwrap_or_default());
		},
		Edit::Text { node, old, new } => doc.set_text(*node, pick::<String>(forward, old, new)),
		Edit::Place { node, from, to } => place(doc, *node, *pick(forward, from, to)),
		Edit::Batch(edits) => {
			if forward {
				for e in edits {
					apply(doc, e, true);
				}
			} else {
				for e in edits.iter().rev() {
					apply(doc, e, false);
				}
			}
		},
	}
}

/// Puts `node` at `at` (detached for `None`).
fn place(doc: &mut Document, node: NodeId, at: Place) {
	if at.is_some_and(|(parent, _)| !doc.contains(parent)) {
		return;
	}
	if doc.parent(node).is_some() {
		doc.detach(node);
	}
	if let Some((parent, next)) = at {
		let next = next.filter(|n| doc.contains(*n) && doc.parent(*n) == Some(parent));
		doc.insert_before(parent, node, next);
	}
}

/// `node`'s classes.
fn classes(doc: &Document, node: NodeId) -> Vec<String> {
	doc.node(node)
		.classes
		.iter()
		.map(|c| c.text().to_string())
		.collect()
}

/// Replaces `node`'s class list with `list`.
fn set_classes(doc: &mut Document, node: NodeId, list: &[String]) {
	for old in classes(doc, node) {
		if !list.contains(&old) {
			doc.remove_class(node, &old);
		}
	}
	for class in list {
		doc.add_class(node, class);
	}
}

/// Whether `style` declares `visibility`.
fn has_visibility(style: &InlineStyle) -> bool {
	style
		.declarations()
		.iter()
		.any(|d| d.property == Property::Visibility)
}

/// The edit that sets attribute `name` of `node` to `value` (`None`
/// removes it); `None` when nothing would change or the value is invalid.
fn attr_edit(cx: &mut Cx<'_>, node: NodeId, name: &str, value: Option<&str>) -> Option<Edit> {
	let doc = cx.target.document();
	if !doc.contains(node) || doc.node(node).is_text() || name.is_empty() {
		return None;
	}
	match name {
		"class" => {
			let old = classes(doc, node);
			let new: Vec<String> = value
				.unwrap_or_default()
				.split_whitespace()
				.map(str::to_owned)
				.collect();
			(old != new).then_some(Edit::Classes { node, old, new })
		},
		"style" => {
			let old = doc.node(node).inline.as_deref().cloned();
			let new = match value.map(str::trim).filter(|v| !v.is_empty()) {
				Some(src) => {
					let mut errors = Vec::new();
					let declarations = css::parse_inline(src, Some(&mut errors));
					if let Some(e) = errors.first() {
						cx.log(Level::Warn, "elements", format!("style=\"{src}\": {}", e.message));
						return None;
					}
					Some(InlineStyle::from(declarations))
				},
				None => None,
			};
			(old != new).then_some(Edit::Style { node, old: Box::new(old), new: Box::new(new) })
		},
		_ => {
			let old = doc.attr(node, name).cloned();
			let new = value.map(|v| AttrValue::from(v.to_owned()));
			(old != new).then_some(Edit::Attr { node, name: name.to_owned(), old, new })
		},
	}
}

/// Sets or removes an attribute undoably.
fn set_attr(state: &mut State, cx: &mut Cx<'_>, node: NodeId, name: &str, value: Option<&str>) {
	if let Some(edit) = attr_edit(cx, node, name.trim(), value) {
		commit(state, cx, edit);
	}
}

/// Renames attribute `from` to `to` undoably.
fn rename_attr(state: &mut State, cx: &mut Cx<'_>, node: NodeId, from: &str, to: &str) {
	let to = to.trim();
	if from == to {
		return;
	}
	let doc = cx.target.document();
	let value = attr_text(doc, node, from).unwrap_or_default();
	let mut batch = Vec::new();
	if let Some(e) = attr_edit(cx, node, from, None) {
		apply(cx.doc(), &e, true);
		batch.push(e);
	}
	if !to.is_empty()
		&& let Some(e) = attr_edit(cx, node, to, Some(&value))
	{
		apply(cx.doc(), &e, true);
		batch.push(e);
	}
	if !batch.is_empty() {
		state.undo.push(Edit::Batch(batch));
		discard_redo(state, cx.doc());
	}
}

/// Replaces text without destroying the original children or their handlers.
fn set_text(state: &mut State, cx: &mut Cx<'_>, node: NodeId, text: String) {
	let overlay = cx.core.overlay.root();
	let doc = cx.doc();
	let target = match doc.children(node) {
		[only] if doc.node(*only).is_text() && doc.node(*only).pseudo.is_none() => *only,
		_ => node,
	};
	if let NodeKind::Text(old) = &doc.node(target).kind {
		if *old != text {
			let edit = Edit::Text { node: target, old: old.clone(), new: text };
			commit(state, cx, edit);
		}
		return;
	}
	if doc.text_content(node) == text {
		return;
	}
	let children = doc.children(node);
	let mut edits = Vec::with_capacity(children.len() + 1);
	for (i, &child) in children.iter().enumerate() {
		if doc.node(child).pseudo.is_none() && Some(child) != overlay {
			let from = Some((node, children.get(i + 1).copied()));
			edits.push(Edit::Place { node: child, from, to: None });
		}
	}
	if !text.is_empty() {
		let child = doc.create_text(&text);
		edits.push(Edit::Place { node: child, from: None, to: Some((node, None)) });
	}
	commit(state, cx, Edit::Batch(edits));
}

/// Attribute `name` as text (`class` and `style` too).
fn attr_text(doc: &Document, node: NodeId, name: &str) -> Option<String> {
	match name {
		"class" => Some(classes(doc, node).join(" ")).filter(|c| !c.is_empty()),
		"style" => doc.node(node).inline.as_deref().map(inline_text),
		_ => doc
			.attr(node, name)
			.and_then(AttrValue::text)
			.map(Cow::into_owned),
	}
}

/// Inline declarations as CSS text (`color: red; gap: 4px`).
fn inline_text(style: &InlineStyle) -> String {
	let mut out = String::new();
	for d in style.declarations() {
		if !out.is_empty() {
			out.push_str("; ");
		}
		let _ = write!(out, "{d}");
	}
	out
}

/// The element-like siblings of `node` (no pseudo boxes, no overlay).
fn siblings(doc: &Document, skip: Option<NodeId>, parent: NodeId) -> Vec<NodeId> {
	doc.children(parent)
		.iter()
		.copied()
		.filter(|c| doc.node(*c).pseudo.is_none() && Some(*c) != skip)
		.collect()
}

/// Where `node` sits now.
fn place_of(doc: &Document, node: NodeId) -> Place {
	let parent = doc.parent(node)?;
	let kids = doc.children(parent);
	let at = kids.iter().position(|c| *c == node)?;
	Some((parent, kids.get(at + 1).copied()))
}

/// Takes `node` out undoably, selecting its next sibling (or previous, or
/// parent).
fn remove(state: &mut State, cx: &mut Cx<'_>, node: NodeId) {
	let doc = cx.target.document();
	let skip = cx.core.overlay.root();
	if !doc.contains(node)
		|| node == doc.root()
		|| node == doc.body()
		|| doc.node(node).pseudo.is_some()
		|| Some(node) == skip
	{
		return;
	}
	let Some(from) = place_of(doc, node) else {
		return;
	};
	let parent = from.0;
	let sibs = siblings(doc, skip, parent);
	let at = sibs.iter().position(|c| *c == node).unwrap_or(0);
	let next = sibs
		.get(at + 1)
		.or_else(|| at.checked_sub(1).and_then(|i| sibs.get(i)))
		.copied()
		.unwrap_or(parent);
	commit(state, cx, Edit::Place { node, from: Some(from), to: None });
	if cx.core.selected == Some(node) {
		cx.select(Some(next));
	}
}

/// Inserts a deep copy of `node` after it, undoably, and selects it.
fn duplicate(state: &mut State, cx: &mut Cx<'_>, node: NodeId) {
	let doc = cx.target.document();
	if node == doc.root() || node == doc.body() || doc.node(node).pseudo.is_some() {
		return;
	}
	let Some((parent, next)) = place_of(doc, node) else {
		return;
	};
	let copy = deep_copy(doc, node);
	commit(state, cx, Edit::Place { node: copy, from: None, to: Some((parent, next)) });
	cx.select(Some(copy));
}

/// A detached deep copy of `node`: tag, classes, attributes, inline style
/// and text (no handlers, no pseudo boxes).
fn deep_copy(doc: &mut Document, node: NodeId) -> NodeId {
	let n = doc.node(node);
	let tag = match &n.kind {
		NodeKind::Text(text) => {
			let text = text.clone();
			return doc.create_text(&text);
		},
		NodeKind::Element(tag) => *tag,
	};
	let classes = classes(doc, node);
	let attrs: Vec<_> = n
		.attrs
		.iter()
		.map(|(k, v)| (k.text().to_string(), v.clone()))
		.collect();
	let inline = n.inline.as_deref().cloned();
	let intrinsic = n.intrinsic;
	let kids: Vec<NodeId> = n
		.children
		.iter()
		.copied()
		.filter(|c| doc.node(*c).pseudo.is_none())
		.collect();
	let copy = doc.create(tag);
	for class in &classes {
		doc.add_class(copy, class);
	}
	for (name, value) in attrs {
		doc.set_attr(copy, &name, value);
	}
	if let Some(style) = inline {
		doc.set_style(copy, style);
	}
	if intrinsic.is_some() {
		doc.set_intrinsic(copy, intrinsic);
	}
	for kid in kids {
		let k = deep_copy(doc, kid);
		doc.append(copy, k);
	}
	copy
}

/// Moves `node` one sibling up or down, undoably.
fn move_sibling(state: &mut State, cx: &mut Cx<'_>, node: NodeId, up: bool) {
	let doc = cx.target.document();
	let skip = cx.core.overlay.root();
	let Some(from) = place_of(doc, node) else {
		return;
	};
	if doc.node(node).pseudo.is_some() || node == doc.body() {
		return;
	}
	let sibs = siblings(doc, skip, from.0);
	let Some(at) = sibs.iter().position(|c| *c == node) else {
		return;
	};
	let next = if up {
		let Some(i) = at.checked_sub(1) else {
			return;
		};
		Some(sibs[i])
	} else {
		if at + 1 >= sibs.len() {
			return;
		}
		sibs.get(at + 2).copied()
	};
	commit(state, cx, Edit::Place { node, from: Some(from), to: Some((from.0, next)) });
	state.reveal += 1;
}

/// Whether a text node shows nothing but whitespace.
fn blank(text: &str) -> bool {
	text.chars().all(char::is_whitespace)
}

/// `text` cut to `max` characters with `…`.
fn clip(text: &str, max: usize) -> String {
	let text = text.trim();
	match text.char_indices().nth(max) {
		Some((i, _)) => format!("{}…", &text[..i]),
		None => text.to_owned(),
	}
}

/// One step of [`flatten`]'s walk.
enum Step {
	/// Visit a node.
	Enter(NodeId, u16),
	/// Emit an open element's closing row.
	Close(NodeId, u16, &'static str),
}

/// Whether the tree shows a row for `pseudo` (`::before`, `::after`).
const fn shows_pseudo(pseudo: css::PseudoElement) -> bool {
	matches!(pseudo, css::PseudoElement::Before | css::PseudoElement::After)
}

/// Appends the rows of the expanded tree from `<html>` to `out`, skipping
/// `skip` (the overlay).
fn flatten(doc: &Document, skip: Option<NodeId>, expanded: &HashSet<NodeId>, out: &mut Vec<Row>) {
	let mut stack = vec![Step::Enter(doc.root(), 0)];
	while let Some(step) = stack.pop() {
		let (node, depth) = match step {
			Step::Enter(node, depth) => (node, depth),
			Step::Close(node, depth, tag) => {
				out.push(Row {
					node,
					depth,
					kind: RowKind::Close,
					tag: tag.into(),
					attrs: Vec::new(),
					text: String::new(),
					has_children: true,
					open: true,
					badges: Badges::default(),
					hidden: false,
				});
				continue;
			},
		};
		if Some(node) == skip {
			continue;
		}
		let n = doc.node(node);
		let tag = match &n.kind {
			NodeKind::Text(text) => {
				if !blank(text) {
					out.push(Row {
						node,
						depth,
						kind: RowKind::Text,
						tag: "".into(),
						attrs: Vec::new(),
						text: clip(text, TEXT_MAX),
						has_children: false,
						open: false,
						badges: Badges::default(),
						hidden: false,
					});
				}
				continue;
			},
			NodeKind::Element(tag) => *tag,
		};
		let display = n.style().computed.keyword(Property::Display);
		let hidden = display == Some(Keyword::None);
		if let Some(pseudo) = n.pseudo {
			if !shows_pseudo(pseudo) {
				continue;
			}
			out.push(Row {
				node,
				depth,
				kind: RowKind::Pseudo,
				tag: node::pseudo_name(pseudo).into(),
				attrs: Vec::new(),
				text: String::new(),
				has_children: false,
				open: false,
				badges: Badges::default(),
				hidden,
			});
			continue;
		}
		let mut shown = 0;
		let mut pseudo = false;
		let mut only_text: Option<&str> = None;
		for &c in &n.children {
			if Some(c) == skip {
				continue;
			}
			let cn = doc.node(c);
			match &cn.kind {
				_ if cn.pseudo.is_some() => pseudo |= cn.pseudo.is_some_and(shows_pseudo),
				NodeKind::Text(t) if blank(t) => {},
				NodeKind::Text(t) => {
					shown += 1;
					only_text = Some(t);
				},
				NodeKind::Element(_) => {
					shown += 1;
					only_text = None;
				},
			}
		}
		let inline = !pseudo
			&& (shown == 0
				|| (shown == 1 && only_text.is_some_and(|t| t.trim().chars().count() <= INLINE_TEXT)));
		let has_children = !inline;
		let open = has_children && expanded.contains(&node);
		out.push(Row {
			node,
			depth,
			kind: RowKind::Open,
			tag: tag.name().into(),
			attrs: row_attrs(doc, node),
			text: if inline {
				only_text.map_or_default(|t| t.trim().to_owned())
			} else {
				String::new()
			},
			has_children,
			open,
			badges: badges(doc, node),
			hidden,
		});
		if open {
			stack.push(Step::Close(node, depth, tag.name()));
			for &c in n.children.iter().rev() {
				stack.push(Step::Enter(c, depth + 1));
			}
		}
	}
}

/// An element's attributes as its row shows them.
fn row_attrs(doc: &Document, node: NodeId) -> Vec<(String, String)> {
	let n = doc.node(node);
	let mut out = Vec::with_capacity(n.attrs.len() + 2);
	let id = n.attrs.iter().find(|(k, _)| &*k.text() == "id");
	if let Some((_, v)) = id
		&& let Some(t) = v.text()
	{
		out.push(("id".to_owned(), clip(&t, TEXT_MAX)));
	}
	if !n.classes.is_empty() {
		let mut list = String::new();
		for (i, c) in n.classes.iter().enumerate() {
			if i > 0 {
				list.push(' ');
			}
			list.push_str(&c.text());
		}
		out.push(("class".to_owned(), list));
	}
	for (k, v) in &n.attrs {
		let k = k.text();
		if &*k == "id" {
			continue;
		}
		if let Some(t) = v.text() {
			out.push((k.to_string(), clip(&t, TEXT_MAX)));
		}
	}
	if let Some(style) = n.inline.as_deref() {
		out.push(("style".to_owned(), clip(&inline_text(style), TEXT_MAX)));
	}
	out
}

/// An element's badges.
fn badges(doc: &Document, node: NodeId) -> Badges {
	let n = doc.node(node);
	let style = &n.style().computed;
	let mut b = Badges::default();
	match style.keyword(Property::Display) {
		Some(Keyword::Flex | Keyword::InlineFlex) => b.insert(Badges::FLEX),
		Some(Keyword::Grid | Keyword::InlineGrid) => b.insert(Badges::GRID),
		_ => {},
	}
	let scrolls = |p| matches!(style.keyword(p), Some(Keyword::Auto | Keyword::Scroll));
	if n.layout().has_box && (scrolls(Property::OverflowX) || scrolls(Property::OverflowY)) {
		b.insert(Badges::SCROLL);
	}
	#[cfg(feature = "webview")]
	if doc.web_slot(node).is_some() {
		b.insert(Badges::WEB);
	}
	if n.has_painted() {
		b.insert(Badges::PAINTER);
	}
	if !n.anim().overlay().is_empty() {
		b.insert(Badges::ANIM);
	}
	b
}

/// The breadcrumbs for `selected`.
fn crumbs(doc: &Document, selected: Option<NodeId>) -> Vec<Crumb> {
	let Some(node) = selected else {
		return Vec::new();
	};
	let mut out: Vec<Crumb> = doc
		.inclusive_ancestors(node)
		.filter(|n| !doc.node(*n).is_text())
		.map(|n| Crumb { node: n, label: node::describe(doc, n) })
		.collect();
	out.reverse();
	out
}

/// Nodes matching `query` in document order: by text, tag name, attribute
/// name or value (case-insensitive), or as a CSS selector. Text matches
/// count for their element.
fn search(doc: &Document, skip: Option<NodeId>, query: &str) -> Vec<NodeId> {
	let query = query.trim();
	if query.is_empty() {
		return Vec::new();
	}
	let tag_only = query.starts_with('<');
	let q = query.trim_start_matches('<').to_lowercase();
	let selected: HashSet<NodeId> = doc
		.query_all(query)
		.map_or_default(|v| v.into_iter().collect());
	let hit = |s: &str| s.to_lowercase().contains(&q);
	let mut out = Vec::new();
	let mut stack = vec![doc.root()];
	while let Some(node) = stack.pop() {
		if Some(node) == skip {
			continue;
		}
		let n = doc.node(node);
		if n.pseudo.is_some() {
			continue;
		}
		match &n.kind {
			NodeKind::Text(t) => {
				if hit(t)
					&& let Some(p) = n.parent
					&& out.last() != Some(&p)
				{
					out.push(p);
				}
			},
			NodeKind::Element(tag) => {
				let matched = if tag_only {
					tag.name().to_lowercase().starts_with(&q)
				} else {
					selected.contains(&node)
						|| hit(tag.name())
						|| n.classes.iter().any(|c| hit(&c.text()))
						|| n
							.attrs
							.iter()
							.any(|(k, v)| hit(&k.text()) || v.text().is_some_and(|t| hit(&t)))
				};
				if matched {
					out.push(node);
				}
				stack.extend(n.children.iter().rev());
			},
		}
	}
	out
}

/// Appends `node`'s subtree as indented HTML-ish text.
fn outline(doc: &Document, skip: Option<NodeId>, node: NodeId, depth: usize, out: &mut String) {
	if Some(node) == skip {
		return;
	}
	let n = doc.node(node);
	let pad = "  ".repeat(depth);
	match &n.kind {
		NodeKind::Text(t) => {
			if !blank(t) {
				let _ = writeln!(out, "{pad}{}", t.trim());
			}
		},
		NodeKind::Element(tag) => {
			if n.pseudo.is_some() {
				return;
			}
			let _ = write!(out, "{pad}<{}", tag.name());
			for (k, v) in row_attrs(doc, node) {
				if v.is_empty() {
					let _ = write!(out, " {k}");
				} else {
					let _ = write!(out, " {k}=\"{}\"", v.replace('"', "&quot;"));
				}
			}
			out.push('>');
			let kids: Vec<NodeId> = n
				.children
				.iter()
				.copied()
				.filter(|c| {
					let k = doc.node(*c);
					k.pseudo.is_none() && !matches!(&k.kind, NodeKind::Text(t) if blank(t))
				})
				.collect();
			if let [only] = kids[..]
				&& let NodeKind::Text(t) = &doc.node(only).kind
			{
				let _ = writeln!(out, "{}</{}>", t.trim(), tag.name());
				return;
			}
			if kids.is_empty() {
				let _ = writeln!(out, "</{}>", tag.name());
				return;
			}
			out.push('\n');
			for kid in kids {
				outline(doc, skip, kid, depth + 1, out);
			}
			let _ = writeln!(out, "{pad}</{}>", tag.name());
		},
	}
}

/// Draws the Layout pane's container outlines (or removes them).
fn draw_overlays(state: &mut State, cx: &mut Cx<'_>) {
	let doc = cx.target.document();
	state.overlays.retain(|n| doc.contains(*n));
	if state.overlays.is_empty() {
		if state.marked {
			cx.core.overlay.marks(doc, LAYOUT_LAYER, &[]);
			state.marked = false;
		}
		return;
	}
	let mut marks = Vec::new();
	for (i, &node) in state.overlays.iter().enumerate() {
		let color = LAYOUT_COLORS[i % LAYOUT_COLORS.len()];
		let r = doc.rect_now(node).raw();
		marks.push(Mark {
			rect:    r,
			fill:    None,
			outline: Some(Cow::Borrowed(color)),
			dashed:  false,
			label:   Some(node::describe(doc, node)),
			round:   false,
		});
		for &kid in doc.children(node) {
			let k = doc.node(kid);
			if k.is_text() || !k.layout().has_box {
				continue;
			}
			let r = doc.rect_now(kid).raw();
			marks.push(Mark {
				rect:    r,
				fill:    Some(Cow::Owned(format!("rgb(from {color} r g b/8%)"))),
				outline: Some(Cow::Borrowed(color)),
				dashed:  true,
				label:   None,
				round:   false,
			});
		}
	}
	cx.core.overlay.marks(doc, LAYOUT_LAYER, &marks);
	state.marked = true;
}

/// The Layout pane.
fn layout(state: &State, doc: &Document, skip: Option<NodeId>, selected: Option<NodeId>) -> Layout {
	let mut containers = Vec::new();
	let mut stack = vec![doc.root()];
	while let Some(node) = stack.pop() {
		if Some(node) == skip {
			continue;
		}
		let n = doc.node(node);
		if n.is_text() || n.pseudo.is_some() {
			continue;
		}
		let grid = match n.style().computed.keyword(Property::Display) {
			Some(Keyword::Flex | Keyword::InlineFlex) => Some(false),
			Some(Keyword::Grid | Keyword::InlineGrid) => Some(true),
			_ => None,
		};
		if let Some(grid) = grid {
			let color = state
				.overlays
				.iter()
				.position(|o| *o == node)
				.map(|i| Cow::Borrowed(LAYOUT_COLORS[i % LAYOUT_COLORS.len()]));
			containers.push(Container { node, label: node::describe(doc, node), grid, color });
		}
		stack.extend(n.children.iter().rev());
	}
	let facts = selected
		.filter(|n| !doc.node(*n).is_text())
		.map_or_default(|node| {
			let style = &doc.node(node).style().computed;
			let display = style.keyword(Property::Display);
			let mut props = vec![Property::Display];
			match display {
				Some(Keyword::Flex | Keyword::InlineFlex) => {
					props.extend([Property::FlexDirection, Property::FlexWrap]);
				},
				Some(Keyword::Grid | Keyword::InlineGrid) => {
					props.extend([
						Property::GridTemplateColumns,
						Property::GridTemplateRows,
						Property::GridAutoFlow,
						Property::GridAutoColumns,
						Property::GridAutoRows,
					]);
				},
				_ => {},
			}
			props.extend([
				Property::JustifyContent,
				Property::AlignItems,
				Property::RowGap,
				Property::ColumnGap,
			]);
			props
				.into_iter()
				.map(|p| (p.name().to_owned(), style.get(p).css(p).to_string()))
				.collect()
		});
	Layout { containers, facts }
}

/// The Event Listeners pane for `selected` (and its ancestors when asked).
fn listeners(state: &State, cx: &mut Cx<'_>, selected: Option<NodeId>) -> Listeners {
	let mut groups: Vec<ListenerGroup> = Vec::new();
	if let Some(node) = selected {
		let doc = cx.target.document();
		let chain: Vec<NodeId> = if state.ancestors {
			doc.inclusive_ancestors(node).collect()
		} else {
			vec![node]
		};
		for at in chain {
			let label = node::describe(cx.target.document(), at);
			for (kind, capture) in cx.target.listeners(at) {
				let listener = Listener { node: at, label: label.clone(), capture };
				match groups.iter_mut().find(|g| g.kind == kind) {
					Some(g) => g.listeners.push(listener),
					None => groups.push(ListenerGroup {
						kind,
						name: event_name(kind),
						listeners: vec![listener],
					}),
				}
			}
		}
	}
	groups.sort_by(|a, b| a.name.cmp(&b.name));
	Listeners { ancestors: state.ancestors, groups }
}

/// `pointerdown` for [`EventKind::PointerDown`].
fn event_name(kind: EventKind) -> String {
	format!("{kind:?}").to_lowercase()
}

/// `x, y` with one decimal at most.
fn pair(a: f32, b: f32) -> String {
	format!("{}, {}", num(a), num(b))
}

/// A px number without trailing zeros.
fn num(v: f32) -> String {
	let r = (v * 10.0).round() / 10.0;
	if r.fract() == 0.0 {
		format!("{r:.0}")
	} else {
		format!("{r:.1}")
	}
}

/// `top right bottom left`.
fn sides(s: Insets) -> String {
	format!("{} {} {} {}", num(s.top), num(s.right), num(s.bottom), num(s.left))
}

/// The Properties pane for `node`.
fn properties(doc: &Document, node: NodeId) -> Vec<Section> {
	if !doc.contains(node) {
		return Vec::new();
	}
	let n = doc.node(node);
	let row = |k: &str, v: String| (k.to_owned(), v);
	let mut ident = vec![
		row("nodeId", format!("{node:?}")),
		row(&aiden_i18n::tr!("inspect.elements.property_kind"), match &n.kind {
			NodeKind::Text(_) => aiden_i18n::tr!("inspect.elements.text_node").into_owned(),
			NodeKind::Element(t) => aiden_i18n::tr!("inspect.elements.element_kind", tag = t.name()),
		}),
		row(
			&aiden_i18n::tr!("inspect.elements.property_parent"),
			n.parent.map_or_else(
				|| aiden_i18n::tr!("inspect.elements.none").into_owned(),
				|p| node::describe(doc, p),
			),
		),
	];
	let (mut el, mut tx, mut ps) = (0, 0, 0);
	for &c in &n.children {
		let k = doc.node(c);
		if k.pseudo.is_some() {
			ps += 1;
		} else if k.is_text() {
			tx += 1;
		} else {
			el += 1;
		}
	}
	ident.push(row(
		&aiden_i18n::tr!("inspect.elements.property_children"),
		aiden_i18n::tr!("inspect.elements.children_summary", elements = el, text = tx, pseudo = ps),
	));
	if let Some(p) = n.pseudo {
		ident.push(row(
			&aiden_i18n::tr!("inspect.elements.property_pseudo"),
			node::pseudo_name(p).to_owned(),
		));
	}
	if let NodeKind::Text(t) = &n.kind {
		ident.push(row(
			&aiden_i18n::tr!("inspect.elements.property_length"),
			t.chars().count().to_string(),
		));
	}
	let mut out = vec![Section { title: aiden_i18n::tr!("inspect.elements.node"), rows: ident }];
	if n.is_text() {
		return out;
	}
	let mut attrs = Vec::new();
	if !n.classes.is_empty() {
		attrs.push(row("classList", classes(doc, node).join(" ")));
	}
	for (k, v) in &n.attrs {
		if let Some(t) = v.text() {
			attrs.push(row(&k.text(), t.into_owned()));
		}
	}
	if let Some(style) = n.inline.as_deref() {
		attrs.push(row("style", inline_text(style)));
	}
	if !attrs.is_empty() {
		out.push(Section { title: aiden_i18n::tr!("inspect.elements.attributes"), rows: attrs });
	}
	let mut flags = Vec::new();
	for (flag, name) in STATES {
		if n.element_state.contains(*flag) {
			flags.push(*name);
		}
	}
	let mut st = vec![
		row(
			&aiden_i18n::tr!("inspect.elements.property_state"),
			if flags.is_empty() {
				aiden_i18n::tr!("inspect.elements.none").into_owned()
			} else {
				flags.join(" ")
			},
		),
		row(
			&aiden_i18n::tr!("inspect.elements.property_focused"),
			(doc.focused() == Some(node)).to_string(),
		),
	];
	if n.tag().is_some_and(aiden_ui::Tag::is_text_field) {
		st.push(row(
			&aiden_i18n::tr!("inspect.elements.property_value"),
			n.input().value().to_owned(),
		));
	}
	out.push(Section { title: aiden_i18n::tr!("inspect.elements.state"), rows: st });
	let l = n.layout();
	let r = doc.rect_now(node).raw();
	let mut lay = vec![
		row("hasBox", l.has_box.to_string()),
		row(&aiden_i18n::tr!("inspect.elements.property_offset"), pair(l.x, l.y)),
		row(&aiden_i18n::tr!("inspect.elements.property_box_size"), pair(l.width, l.height)),
		row(&aiden_i18n::tr!("inspect.elements.property_client_size"), {
			let aiden_ui::gfx::Size { w, h } = doc.client_size(node);
			pair(w, h)
		}),
		row(
			&aiden_i18n::tr!("inspect.elements.property_client_rect"),
			format!("{} {} {} {}", num(r.x), num(r.y), num(r.w), num(r.h)),
		),
		row(&aiden_i18n::tr!("inspect.elements.property_border"), sides(l.border)),
		row(&aiden_i18n::tr!("inspect.elements.property_padding"), sides(l.padding)),
		row(&aiden_i18n::tr!("inspect.elements.property_scroll"), pair(n.scroll[0], n.scroll[1])),
		row(&aiden_i18n::tr!("inspect.elements.property_scroll_size"), {
			let aiden_ui::gfx::Size { w, h } = doc.scroll_size(node);
			pair(w, h)
		}),
	];
	if let Some(aiden_math::Size { w, h }) = n.intrinsic {
		lay.push(row(&aiden_i18n::tr!("inspect.elements.property_intrinsic"), pair(w, h)));
	}
	lay.push(row(
		&aiden_i18n::tr!("inspect.elements.property_painter"),
		if n.has_painted() {
			aiden_i18n::tr!("inspect.elements.custom")
		} else {
			aiden_i18n::tr!("inspect.elements.none")
		}
		.into_owned(),
	));
	#[cfg(feature = "webview")]
	if let Some(slot) = doc.web_slot(node) {
		lay.push(row(&aiden_i18n::tr!("inspect.elements.property_web_view"), slot.url.clone()));
	}
	out.push(Section { title: aiden_i18n::tr!("inspect.elements.layout"), rows: lay });
	out
}

/// The forceable states with their pseudo-class names.
pub const STATES: &[(ElementState, &str)] = &[
	(ElementState::HOVER, ":hover"),
	(ElementState::ACTIVE, ":active"),
	(ElementState::FOCUS, ":focus"),
	(ElementState::FOCUS_VISIBLE, ":focus-visible"),
	(ElementState::FOCUS_WITHIN, ":focus-within"),
];

#[cfg(test)]
mod tests;
