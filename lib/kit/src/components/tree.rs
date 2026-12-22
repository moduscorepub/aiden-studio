//! Docked tree (`.tree`, `styles/tree.css`): the "docked tree" sidebar shape.
//! 24px rows indented 14px per level, 1px indent guides per ancestor level,
//! disclosure chevrons that rotate while children fold in and out, section
//! nodes, dimmed empty sections, meta on the right, and the neutral
//! selection plate (`--row-cur` while the tree has focus, `--fill-3`
//! otherwise; no accent tint, no leading bar). [`TreePane`] docks one flush
//! inside `#panel` (with `html.side-docked` dropping the page sidebar).
//!
//! DOM, one `.tree-node` per item:
//!
//! ```text
//! <div class="tree" role="tree">
//!   <div class="tree-node [shut]" role="treeitem" data-id aria-level aria-expanded
//!        aria-selected tabindex style="--d:<depth>">
//!     <div class="tree-row [sec] [dim] [cur] [on] [shut]">
//!       <svg class="ico tw"/> | <span class="tw"/>   disclosure column (10px)
//!       <svg class="ico"/>?  <span class="lbl"/>  <span class="meta"/>?  <span class="badge rv-count"/>?
//!     </div>
//!     <div class="tree-kids" role="group"><div>…child nodes…</div></div>
//!   </div>
//! </div>
//! ```
//!
//! Guides are drawn by each `.tree-kids > div` (a `::before` line at its
//! parent's chevron), so nested groups stack them without per-row
//! backgrounds; folding animates `grid-template-rows` 1fr → 0fr like
//! `.nav-items`. Open state and selection live in the DOM (classes), so the
//! handle is `Copy`; [`TreeHandle::set_items`] reconciles by id and only
//! rebuilds rows whose content changed.
//!
//! Keyboard (on the focused node, roving `tabindex`): ↑/↓ move, ←/→ collapse /
//! expand (or step to the parent / first child), Home/End jump, ⏎ activates a
//! leaf or toggles a parent.
//!
//! Large trees (file trees, thousands of refs) should not mount a node per
//! item: [`flatten`] the open items into an engine virtual container
//! (`aiden_ui::Document::set_uniform_items`, [`TREE_ROW`] px apart) whose
//! `.tree-row`s [`FlatRow::sync`] fills. Such flat rows draw their guides
//! themselves: one
//! `repeating-linear-gradient` background sized `--d × 14px` (`tree.css`), so
//! a row's depth is its only per-row guide state.

use std::hash::{Hash, Hasher};

use aiden_icons::{AnyIcon, IconSet};
use aiden_ui::{
	Document, EventKind, Handle, Key, NodeId, RetainedComponent, ScrollBlock, Sheet, Tag, sheet,
};

use super::{Selection, TypeAhead};

/// How a flat tree exposes its visible rows to assistive technology.
#[derive(Clone, Copy)]
pub enum TreeNodes<'a> {
	/// Mounted rows with a roving tab stop.
	Roving(&'a [NodeId]),
	/// Mounted rows with focus on the root.
	Active(&'a [NodeId]),
	/// An engine virtual container with focus on the root.
	Virtual(NodeId),
}

/// How movement affects the selected keys.
#[derive(Clone, Copy)]
pub enum TreeSelectMode {
	/// Select only the destination.
	Replace,
	/// Extend the range to the destination.
	Extend,
	/// Move the cursor without changing selection.
	Cursor,
}

/// Applies tree navigation to a mounted or virtual flat list.
///
/// Fold actions update the mounted disclosure state and are returned to the
/// caller, which owns and updates the underlying model before rebuilding rows.
pub struct TreeDriver<'a, K> {
	/// Focusable tree root.
	pub root:     NodeId,
	/// Actual scrolling viewport.
	pub scroller: NodeId,
	/// Row height in window pixels.
	pub stride:   f32,
	/// Mounted or virtual row access and focus scheme.
	pub nodes:    TreeNodes<'a>,
	/// Stable keys in visible row order.
	pub keys:     &'a [K],
	/// Visible row metadata in the same order.
	pub rows:     &'a [TreeNavRow<'a>],
	/// Selection behavior for movement.
	pub mode:     TreeSelectMode,
}

impl<K: Eq + Hash + Clone> TreeDriver<'_, K> {
	/// Returns the number of rows in the scroller's viewport.
	pub fn page(&self, ui: &Document) -> usize {
		((ui.client_size(self.scroller).h / self.stride).floor() as usize).max(1)
	}

	/// Applies an action to selection, focus, disclosure ARIA and reveal.
	pub fn apply(
		&self,
		ui: &mut Document,
		selection: &mut Selection<K>,
		action: TreeNavAction,
	) -> TreeNavAction {
		let at = match action {
			TreeNavAction::Move(at) => {
				let Some(key) = self.keys.get(at).cloned() else {
					return TreeNavAction::Handled;
				};
				match self.mode {
					TreeSelectMode::Replace => selection.select_only(key),
					TreeSelectMode::Extend => selection.extend_to(key, self.keys),
					TreeSelectMode::Cursor => selection.set_cursor(key),
				}
				at
			},
			TreeNavAction::Fold(open) => {
				if let Some(at) = selection
					.cursor()
					.and_then(|key| self.keys.iter().position(|k| k == key))
					&& let Some(node) = self.node(ui, at)
				{
					ui.set_attr(node, "aria-expanded", if open { "true" } else { "false" });
				}
				return action;
			},
			_ => return action,
		};
		if let TreeNodes::Virtual(container) = self.nodes {
			ui.pin_item(container, Some(at));
			ui.reveal_item(container, at, ScrollBlock::Nearest);
		}
		match self.nodes {
			TreeNodes::Roving(nodes) | TreeNodes::Active(nodes) => {
				for (i, &node) in nodes.iter().enumerate() {
					self.sync_row(ui, selection, i, node, at);
				}
			},
			TreeNodes::Virtual(container) => {
				for i in ui.mounted_items(container) {
					if let Some(node) = ui.item_element(container, i) {
						self.sync_row(ui, selection, i, node, at);
					}
				}
			},
		}
		match self.nodes {
			TreeNodes::Roving(nodes) => {
				if let Some(&node) = nodes.get(at) {
					ui.focus(node);
					ui.scroll_into_view(node, ScrollBlock::Nearest);
				}
			},
			TreeNodes::Active(nodes) => {
				if let Some(&node) = nodes.get(at) {
					ui.set_attr(
						self.root,
						"aria-activedescendant",
						format!("tree-{:?}-{at}", self.root),
					);
					ui.scroll_into_view(node, ScrollBlock::Nearest);
				}
			},
			TreeNodes::Virtual(_) => {
				ui.set_attr(self.root, "aria-activedescendant", format!("tree-{:?}-{at}", self.root));
			},
		}
		action
	}

	/// Updates one mounted row's selection, disclosure and focus attributes.
	fn sync_row(
		&self,
		ui: &mut Document,
		selection: &Selection<K>,
		i: usize,
		node: NodeId,
		at: usize,
	) {
		if !matches!(self.mode, TreeSelectMode::Cursor)
			&& let Some(key) = self.keys.get(i)
		{
			ui.set_attr(
				node,
				"aria-selected",
				if selection.contains(key) {
					"true"
				} else {
					"false"
				},
			);
		}
		if let Some(row) = self.rows.get(i) {
			if row.has_children {
				ui.set_attr(node, "aria-expanded", if row.open { "true" } else { "false" });
			} else if matches!(self.nodes, TreeNodes::Virtual(_)) {
				ui.remove_attr(node, "aria-expanded");
			}
		}
		if matches!(self.nodes, TreeNodes::Roving(_)) {
			ui.set_attr(node, "tabindex", if i == at { "0" } else { "-1" });
		} else {
			ui.set_attr(node, "id", format!("tree-{:?}-{i}", self.root));
		}
	}

	/// Finds the mounted node for a visible row.
	fn node(&self, ui: &Document, at: usize) -> Option<NodeId> {
		match self.nodes {
			TreeNodes::Roving(nodes) | TreeNodes::Active(nodes) => nodes.get(at).copied(),
			TreeNodes::Virtual(container) => ui.item_element(container, at),
		}
	}
}

/// Styling classes for a flat disclosure row and its content slots.
pub struct DisclosureClasses<'a> {
	/// Treeitem element.
	pub node:   &'a str,
	/// Row element.
	pub row:    &'a str,
	/// Disclosure button.
	pub toggle: &'a str,
	/// Leading icon slot.
	pub icon:   &'a str,
	/// Label slot.
	pub label:  &'a str,
	/// Child group.
	pub group:  &'a str,
	/// Class hiding an element.
	pub hidden: &'a str,
}

/// A flat treeitem with caller-owned icon and label slots.
pub struct DisclosureRow {
	/// Treeitem element.
	pub node:   NodeId,
	/// Row element.
	pub row:    NodeId,
	/// Disclosure button; the caller supplies its icon.
	pub toggle: NodeId,
	/// Leading icon slot.
	pub icon:   NodeId,
	/// Label slot.
	pub label:  NodeId,
	/// Child group.
	pub group:  NodeId,
}

impl DisclosureRow {
	/// Creates a detached treeitem, with its slots and accessible roles.
	pub fn new(ui: &mut Document, id: &str, classes: &DisclosureClasses<'_>) -> Self {
		let node = ui.create(Tag::Div);
		ui.add_class(node, classes.node);
		ui.set_attr(node, "role", "treeitem");
		ui.set_attr(node, "aria-level", "1");
		ui.style(node).var("--d", 0);
		let row = ui.create(Tag::Div);
		ui.add_class(row, classes.row);
		ui.add_class(row, "leaf");
		ui.set_attr(row, "data-key", id.to_owned());
		ui.append(node, row);
		let toggle = ui.create(Tag::Button);
		ui.add_class(toggle, classes.toggle);
		ui.set_attr(toggle, "data-key", id.to_owned());
		ui.set_attr(toggle, "tabindex", "-1");
		ui.set_attr(toggle, "aria-hidden", "true");
		ui.append(row, toggle);
		let icon = ui.create(Tag::Span);
		ui.add_class(icon, classes.icon);
		ui.add_class(icon, classes.hidden);
		ui.set_attr(icon, "aria-hidden", "true");
		ui.append(row, icon);
		let label = ui.create(Tag::Div);
		ui.add_class(label, classes.label);
		ui.append(row, label);
		let group = ui.create(Tag::Div);
		ui.add_class(group, classes.group);
		ui.add_class(group, classes.hidden);
		ui.set_attr(group, "role", "group");
		ui.append(node, group);
		Self { node, row, toggle, icon, label, group }
	}

	/// Updates depth and its accessible level.
	pub fn set_depth(&self, ui: &mut Document, depth: usize) {
		ui.style(self.node).var("--d", depth);
		ui.set_attr(self.node, "aria-level", (depth + 1).to_string());
	}

	/// Updates whether this row has a disclosure.
	pub fn set_parent(&self, ui: &mut Document, parent: bool, hidden: &str) {
		ui.toggle_class(self.row, "leaf", !parent);
		ui.toggle_class(self.group, hidden, !parent);
		if parent {
			ui.remove_attr(self.toggle, "tabindex");
			ui.remove_attr(self.toggle, "aria-hidden");
		} else {
			ui.set_attr(self.toggle, "tabindex", "-1");
			ui.set_attr(self.toggle, "aria-hidden", "true");
			ui.remove_attr(self.node, "aria-expanded");
		}
	}

	/// Updates disclosure state and the button's accessible name.
	pub fn set_open(&self, ui: &mut Document, open: bool) {
		ui.toggle_class(self.node, "shut", !open);
		ui.set_attr(self.node, "aria-expanded", if open { "true" } else { "false" });
		let label = if open {
			aiden_i18n::tr!("tree.collapse")
		} else {
			aiden_i18n::tr!("tree.expand")
		};
		ui.set_attr(self.toggle, "title", label.clone());
		ui.set_attr(self.toggle, "aria-label", label);
	}
}

/// A visible row supplied to [`TreeNav`], in depth-first order.
pub struct TreeNavRow<'a> {
	/// Nesting depth, with roots at zero.
	pub depth:        usize,
	/// Whether the row can be expanded.
	pub has_children: bool,
	/// Whether its children are currently visible.
	pub open:         bool,
	/// Accessible label used for type-ahead.
	pub label:        &'a str,
}

/// The result of a tree navigation key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeNavAction {
	/// Move the focus to this visible row.
	Move(usize),
	/// Set the current row's expansion state.
	Fold(bool),
	/// Activate the current row.
	Activate,
	/// The key was handled but no movement was possible.
	Handled,
	/// The key does not belong to the controller.
	Ignored,
}

/// Flatten-driven keyboard navigation for trees rendering their own rows.
///
/// Callers retain model state and use [`TreeDriver`] to apply the action.
/// The driver supports roving focus and root-focused active descendants.
#[derive(Clone, Debug, Default)]
pub struct TreeNav {
	type_ahead: TypeAhead,
	wrap:       bool,
}

impl TreeNav {
	/// Enables wrapping at the ends for arrow-key movement.
	#[must_use]
	pub const fn wrap(mut self, wrap: bool) -> Self {
		self.wrap = wrap;
		self
	}

	/// Resolves a key against visible rows, a focused index and page size.
	pub fn key(
		&mut self,
		key: Key,
		rows: &[TreeNavRow<'_>],
		cursor: Option<usize>,
		page: usize,
		now: f64,
	) -> TreeNavAction {
		let Some(last) = rows.len().checked_sub(1) else {
			return TreeNavAction::Ignored;
		};
		let at = cursor.unwrap_or(0).min(last);
		let row = &rows[at];
		let movement = match key {
			Key::Up => Some(if self.wrap && at == 0 {
				last
			} else {
				at.saturating_sub(1)
			}),
			Key::Down => Some(if self.wrap && at == last {
				0
			} else {
				(at + 1).min(last)
			}),
			Key::Home => Some(0),
			Key::End => Some(last),
			Key::PageUp => Some(at.saturating_sub(page.max(1))),
			Key::PageDown => Some(at.saturating_add(page.max(1)).min(last)),
			Key::Left if row.has_children && row.open => return TreeNavAction::Fold(false),
			Key::Left => (0..at).rev().find(|&i| rows[i].depth < row.depth),
			Key::Right if row.has_children && !row.open => return TreeNavAction::Fold(true),
			Key::Right if row.has_children && row.open => {
				(at < last && rows[at + 1].depth > row.depth).then_some(at + 1)
			},
			Key::Right => None,
			Key::Enter => return TreeNavAction::Activate,
			Key::Char(ch) if !ch.is_control() => {
				self.type_ahead.push(ch, now);
				self.type_ahead.find(rows.len(), at, |i| rows[i].label)
			},
			_ => return TreeNavAction::Ignored,
		};
		movement.map_or(TreeNavAction::Handled, TreeNavAction::Move)
	}
}

/// Row height in CSS px (`.tree-row`), the stride of a virtualized pool.
pub const TREE_ROW: f32 = 24.0;

/// Indent per depth level in CSS px (`--d * 14px`).
pub const TREE_INDENT: f32 = 14.0;

/// The trees' component sheet: a row's disclosure, icon, label, meta and
/// badge, the child group, and the pane's filter, body and foot as `::part()`
/// points. The `.tree`/`.tree-row` skin stays in `tree.css` for every caller
/// of the classes.
pub const TREE_SHEET: Sheet = sheet!("kit-tree-host.css", "../../styles/tree-host.css");

/// One node of a [`Tree`]: a leaf, a parent (non-empty `children`) or a
/// section head.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeItem {
	/// Stable id (`data-id`), unique among its siblings: the row's key and
	/// what a [`TreeAction`] names it by.
	pub id:       String,
	/// Row label (also the node's accessible name).
	pub label:    String,
	/// Leading icon; sections usually have none.
	pub icon:     Option<AnyIcon>,
	/// Mono meta on the right (counts, SHAs, `↑1 ↓0`); empty for none.
	pub meta:     String,
	/// Attention pill on the right (`.badge.rv-count`); empty for none.
	pub badge:    String,
	/// Section head (`.sec`, weight 500): always shows its chevron and dims
	/// while it has no children.
	pub section:  bool,
	/// Emphasised label (`.cur`: the checked-out branch, the open file).
	pub current:  bool,
	/// 6px of air above the node (`.gap`), separating runs of top-level rows.
	pub spaced:   bool,
	/// Whether the node starts open (applies when the node is created; later
	/// [`TreeHandle::set_items`] calls keep the user's toggles).
	pub open:     bool,
	/// Child nodes.
	pub children: Vec<Self>,
}

impl TreeItem {
	/// A leaf reading `label`.
	pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
		Self { id: id.into(), label: label.into(), ..Self::default() }
	}

	/// A section head reading `label`, open.
	pub fn section(id: impl Into<String>, label: impl Into<String>) -> Self {
		Self { section: true, open: true, ..Self::new(id, label) }
	}

	/// Sets the leading icon.
	#[must_use]
	pub fn icon(mut self, icon: impl IconSet) -> Self {
		self.icon = Some(icon.any());
		self
	}

	/// Sets the meta (a count, a size) on the right.
	#[must_use]
	pub fn meta(mut self, meta: impl Into<String>) -> Self {
		self.meta = meta.into();
		self
	}

	/// Sets the attention pill.
	#[must_use]
	pub fn badge(mut self, badge: impl Into<String>) -> Self {
		self.badge = badge.into();
		self
	}

	/// Emphasises the label (`.cur`).
	#[must_use]
	pub const fn current(mut self, current: bool) -> Self {
		self.current = current;
		self
	}

	/// Leaves 6px of air above the node.
	#[must_use]
	pub const fn spaced(mut self) -> Self {
		self.spaced = true;
		self
	}

	/// Sets whether the node starts open.
	#[must_use]
	pub const fn open(mut self, open: bool) -> Self {
		self.open = open;
		self
	}

	/// Sets the children.
	#[must_use]
	pub fn children(mut self, children: Vec<Self>) -> Self {
		self.children = children;
		self
	}

	/// Whether the row shows a disclosure chevron.
	const fn disclosure(&self) -> bool {
		self.section || !self.children.is_empty()
	}

	/// A hash of what the row paints (not state: selection, open).
	fn signature(&self) -> u64 {
		let mut h = aiden_hash::hasher();
		(self.icon, &self.label, &self.meta, &self.badge).hash(&mut h);
		(self.section, self.current, self.children.is_empty()).hash(&mut h);
		h.finish()
	}
}

/// A docked tree. Mount it into a scroll container (a [`TreePane`]'s body, or
/// any `overflow:auto` box).
///
/// Retained: the DOM is the tree's, its rows are keyed by [`TreeItem::id`] (a
/// row kept across a [`Document::patch_component`] keeps its node, its focus
/// and the user's fold), and what the user does leaves the root as a
/// [`TreeAction`]. Mount it with [`Tree::mount`].
pub struct Tree {
	/// The nodes.
	items:    Vec<TreeItem>,
	/// Accessible name of the tree.
	label:    String,
	/// Initially selected id.
	selected: Option<String>,
}

impl Default for Tree {
	fn default() -> Self {
		Self { items: Vec::new(), label: String::new(), selected: None }
	}
}

/// What a retained [`Tree`] emits from its root ([`Document::emit`]) for its
/// host: the selection moved, a leaf was activated, or a node's disclosure
/// changed. Owners receive it in the document
/// ([`Document::receive_action`]) or at the application edge
/// ([`aiden_ui::Document::on_action`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeAction {
	/// The selection moved to this node id (a click or a keyboard move).
	Select(String),
	/// This leaf was activated (⏎ or double click); parents fold instead.
	Activate(String),
	/// This node's disclosure changed, and whether it is now open.
	Toggle(String, bool),
}

impl Tree {
	/// Sets the nodes.
	#[must_use]
	pub fn items(mut self, items: Vec<TreeItem>) -> Self {
		self.items = items;
		self
	}

	/// Sets the tree's accessible name (`aria-label`).
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Selects the node `id` on mount.
	#[must_use]
	pub fn selected(mut self, id: impl Into<String>) -> Self {
		self.selected = Some(id.into());
		self
	}

	/// Mounts the tree under `parent` and returns its handle.
	pub fn mount(self, doc: &mut Document, parent: NodeId) -> TreeHandle {
		let root = doc.mount_component::<Self>(parent, self);
		*doc
			.component_state::<Self>(root)
			.expect("a just-mounted tree has state")
	}
}

/// A mounted [`Tree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeHandle {
	/// The `div.tree`.
	pub root: NodeId,
}

impl Handle for TreeHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl TreeHandle {
	/// Sets the nodes. Rows are keyed by [`TreeItem::id`]: a surviving node
	/// keeps its element (and the user's fold, focus and selection); a row
	/// whose content changed is refilled, an absent one removed.
	pub fn set_items(self, doc: &mut Document, items: &[TreeItem]) {
		sync_children(doc, self.root, items, 0);
		if self.selected_node(doc).is_none() {
			roving(doc, self.root, None);
		}
	}

	/// Selects the node `id` (`None` clears), without emitting.
	pub fn select(self, doc: &mut Document, id: Option<&str>) {
		let node = id.and_then(|id| find(doc, self.root, id));
		select_node(doc, self.root, node);
	}

	/// The selected node's id.
	pub fn selected(self, doc: &Document) -> Option<String> {
		self.selected_node(doc).map(|n| node_id(doc, n))
	}

	/// Opens or closes the node `id`, without emitting.
	pub fn set_open(self, doc: &mut Document, id: &str, open: bool) {
		if let Some(node) = find(doc, self.root, id) {
			set_open(doc, node, open);
		}
	}

	/// Whether the node `id` is open.
	pub fn is_open(self, doc: &Document, id: &str) -> bool {
		find(doc, self.root, id).is_some_and(|n| is_parent(doc, n) && !doc.has_class(n, "shut"))
	}

	/// Filters by label (case-insensitive substring; empty clears): matches
	/// stay with their ancestors, a matching parent keeps its subtree, and
	/// every parent shows open while filtering.
	pub fn set_filter(self, doc: &mut Document, query: &str) {
		let query = query.trim().to_lowercase();
		doc.toggle_class(self.root, "filtering", !query.is_empty());
		filter(doc, self.root, &query);
	}

	/// Focuses the selected node (or the first visible one).
	pub fn focus(self, doc: &mut Document) {
		let node = self
			.selected_node(doc)
			.or_else(|| visible(doc, self.root).first().copied());
		if let Some(node) = node {
			doc.focus(node);
		}
	}

	/// The selected `.tree-node`.
	fn selected_node(self, doc: &Document) -> Option<NodeId> {
		nodes(doc, self.root)
			.into_iter()
			.find(|&n| doc.has_class(row(doc, n), "on"))
	}
}

impl RetainedComponent for Tree {
	type Action = TreeAction;
	type Props<'a> = Self;
	type State = TreeHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("tree", &TREE_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, TreeHandle) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "tree");
		doc.set_attr(root, "role", "tree");
		doc.set_attr(root, "part", "tree");
		if !props.label.is_empty() {
			doc.set_attr(root, "aria-label", props.label.clone());
		}
		doc.append(parent, root);
		let handle = TreeHandle { root };
		doc.set_state(root, TreeNav::default());
		sync_children(doc, root, &props.items, 0);
		handle.select(doc, props.selected.as_deref());
		wire(doc, root, parent);
		(root, handle)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut TreeHandle, props: Self) {
		if props.label.is_empty() {
			doc.remove_attr(root, "aria-label");
		} else if doc
			.attr(root, "aria-label")
			.and_then(|v| v.text())
			.as_deref()
			!= Some(props.label.as_str())
		{
			doc.set_attr(root, "aria-label", props.label.clone());
		}
		// `set_items` keeps every surviving row (and its fold and selection);
		// the prop's selection seeds a tree the user has not chosen in yet.
		state.set_items(doc, &props.items);
		if state.selected(doc).is_none()
			&& let Some(id) = props.selected.as_deref()
		{
			state.select(doc, Some(id));
		}
	}
}

/// Wires a tree's root handlers: click selects and folds, double click and ⏎
/// activate a leaf, and the keyboard follows [`TreeNav`] over the visible
/// rows. Every effect leaves the tree as a [`TreeAction`].
fn wire(doc: &mut Document, root: NodeId, scroller: NodeId) {
	let handle = TreeHandle { root };
	doc.on_event(root, EventKind::Click, move |doc, ev| {
		let Some(node) = node_of(doc, root, ev.target) else {
			return;
		};
		let changed = handle.selected_node(doc) != Some(node);
		select_node(doc, root, Some(node));
		doc.focus(node);
		let id = node_id(doc, node);
		let fold = is_parent(doc, node).then(|| {
			let open = doc.has_class(node, "shut");
			set_open(doc, node, open);
			open
		});
		if let Some(open) = fold {
			doc.emit(root, TreeAction::Toggle(id.clone(), open));
		}
		if changed {
			doc.emit(root, TreeAction::Select(id));
		}
	});
	doc.on_event(root, EventKind::DblClick, move |doc, ev| {
		let Some(node) = node_of(doc, root, ev.target) else {
			return;
		};
		if is_parent(doc, node) {
			return;
		}
		doc.emit(root, TreeAction::Activate(node_id(doc, node)));
	});
	doc.on_event(root, EventKind::KeyDown, move |doc, ev| {
		if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
			return;
		}
		let Some(key) = ev.key else { return };
		let Some(node) = node_of(doc, root, ev.target) else {
			return;
		};
		let shown = visible(doc, root);
		let at = shown.iter().position(|&n| n == node);
		let labels: Vec<String> = shown.iter().map(|&n| label(doc, n)).collect();
		let rows: Vec<_> = shown
			.iter()
			.enumerate()
			.map(|(i, &n)| TreeNavRow {
				depth:        doc
					.attr(n, "aria-level")
					.and_then(|v| v.text()?.parse::<usize>().ok())
					.unwrap_or(1),
				has_children: is_parent(doc, n),
				open:         !doc.has_class(n, "shut"),
				label:        &labels[i],
			})
			.collect();
		let keys: Vec<String> = shown.iter().map(|&n| node_id(doc, n)).collect();
		let driver = TreeDriver {
			root,
			scroller,
			stride: doc.zoom_of(root).window(TREE_ROW),
			nodes: TreeNodes::Roving(&shown),
			keys: &keys,
			rows: &rows,
			mode: TreeSelectMode::Replace,
		};
		let page = driver.page(doc);
		let Some(nav) = doc.state_mut::<TreeNav>(root) else {
			return;
		};
		let action = nav.key(key, &rows, at, page, ev.time);
		if action == TreeNavAction::Ignored {
			return;
		}
		ev.prevent();
		ev.stop();
		let action = if action == TreeNavAction::Activate && is_parent(doc, node) {
			TreeNavAction::Fold(doc.has_class(node, "shut"))
		} else {
			action
		};
		let mut selection = Selection::new();
		selection.select_only(node_id(doc, node));
		let selected = handle.selected_node(doc);
		let action = driver.apply(doc, &mut selection, action);
		if let TreeNavAction::Fold(open) = action {
			set_open(doc, node, open);
			doc.emit(root, TreeAction::Toggle(node_id(doc, node), open));
			return;
		}
		if action == TreeNavAction::Activate {
			doc.emit(root, TreeAction::Activate(node_id(doc, node)));
			return;
		}
		let TreeNavAction::Move(to) = action else {
			return;
		};
		let next = shown[to];
		select_node(doc, root, Some(next));
		if selected != Some(next) {
			doc.emit(root, TreeAction::Select(node_id(doc, next)));
		}
	});
}

/// A flush tree pane for `#panel`, the docked sidebar shape.
///
/// A borderless 40px filter header, the scrolling [`Tree`], and a foot slot
/// (branch summary, status). Pair it with `html.side-docked` on the root,
/// which drops the page sidebar (`--side` becomes the 8px gutter);
/// `html.side-collapsed` slides the pane out of the panel.
///
/// ```text
/// <nav class="tree-pane"><label class="tree-filter"><svg/><input/></label>
///   <div class="tree-body">tree</div><div class="tree-foot"></div></nav>
/// ```
pub struct TreePane {
	/// Filter placeholder (and accessible name).
	placeholder: String,
	/// The tree.
	tree:        Tree,
}

impl Default for TreePane {
	fn default() -> Self {
		Self {
			placeholder: aiden_i18n::tr!("field.filter").into_owned(),
			tree:        Tree::default(),
		}
	}
}

impl TreePane {
	/// Sets the filter placeholder (default `Filter`).
	#[must_use]
	pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
		self.placeholder = placeholder.into();
		self
	}

	/// Sets the tree.
	#[must_use]
	pub fn tree(mut self, tree: Tree) -> Self {
		self.tree = tree;
		self
	}

	/// Mounts the pane under `parent` and returns its handle.
	pub fn mount(self, doc: &mut Document, parent: NodeId) -> TreePaneHandle {
		let root = doc.mount_component::<Self>(parent, self);
		*doc
			.component_state::<Self>(root)
			.expect("a just-mounted pane has state")
	}
}

/// A mounted [`TreePane`]; its [`Handle::slot`] is the foot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreePaneHandle {
	/// The `nav.tree-pane`.
	pub root:  NodeId,
	/// The filter `<input>`.
	pub input: NodeId,
	/// The scrolling `div.tree-body`.
	pub body:  NodeId,
	/// The `div.tree-foot` slot.
	pub foot:  NodeId,
	/// The tree.
	pub tree:  TreeHandle,
}

impl TreePaneHandle {
	/// Clears the filter field and the tree's filter.
	pub fn clear_filter(self, doc: &mut Document) {
		doc.set_input_value(self.input, "");
		self.tree.set_filter(doc, "");
	}
}

impl Handle for TreePaneHandle {
	fn root(&self) -> NodeId {
		self.root
	}

	fn slot(&self) -> NodeId {
		self.foot
	}
}

impl RetainedComponent for TreePane {
	type Action = TreeAction;
	type Props<'a> = Self;
	type State = TreePaneHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("treepane", &TREE_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, TreePaneHandle) {
		let root = doc.create(Tag::Nav);
		doc.add_class(root, "tree-pane");
		doc.set_attr(root, "part", "pane");
		let head = doc.create(Tag::Label);
		doc.add_class(head, "tree-filter");
		doc.append(root, head);
		super::decorative_glyph(doc, |g| g.filter, head);
		let input = doc.create(Tag::Input);
		doc.set_attr(input, "placeholder", props.placeholder.clone());
		doc.set_attr(input, "aria-label", props.placeholder);
		doc.set_attr(input, "autocomplete", "off");
		doc.set_attr(input, "spellcheck", "false");
		doc.set_attr(input, "part", "filter");
		doc.append(head, input);
		let body = doc.create(Tag::Div);
		doc.add_class(body, "tree-body");
		doc.set_attr(body, "part", "body");
		doc.append(root, body);
		let foot = doc.create(Tag::Div);
		doc.add_class(foot, "tree-foot");
		doc.set_attr(foot, "part", "foot");
		doc.append(root, foot);
		doc.append(parent, root);
		let tree = TreeHandle { root: doc.mount_component::<Tree>(body, props.tree) };
		let handle = TreePaneHandle { root, input, body, foot, tree };
		doc.on_event(input, EventKind::Input, move |doc, _| {
			let query = doc.input_value(input).to_owned();
			tree.set_filter(doc, &query);
		});
		doc.on_event(input, EventKind::KeyDown, move |doc, ev| match ev.key {
			Some(Key::Escape) => {
				handle.clear_filter(doc);
				ev.prevent();
				ev.stop();
			},
			Some(Key::Down) => {
				tree.focus(doc);
				ev.prevent();
				ev.stop();
			},
			_ => {},
		});
		(root, handle)
	}

	fn slot(_doc: &Document, _root: NodeId, state: &Self::State) -> NodeId {
		state.foot
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut TreePaneHandle, props: Self) {
		if doc
			.attr(state.input, "placeholder")
			.and_then(|v| v.text())
			.as_deref()
			!= Some(props.placeholder.as_str())
		{
			doc.set_attr(state.input, "aria-label", props.placeholder.clone());
			doc.set_attr(state.input, "placeholder", props.placeholder);
		}
		// The live query is the input's value, not a prop: read it, patch the
		// tree in place (kept keys keep their node, fold, selection and focus),
		// then re-apply the query so rows the new items add respect the filter.
		let query = doc.input_value(state.input).to_owned();
		doc.patch_component::<Tree>(state.tree.root, props.tree);
		if !query.trim().is_empty() || doc.has_class(state.tree.root, "filtering") {
			state.tree.set_filter(doc, &query);
		}
	}
}

/// One visible row of a flattened tree (see [`flatten`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatRow<'a> {
	/// The item.
	pub item:  &'a TreeItem,
	/// Its depth (0 at the top level).
	pub depth: usize,
	/// Whether it shows open.
	pub open:  bool,
}

impl FlatRow<'_> {
	/// Fills a flat `.tree-row` element (`div`, a virtual container's item
	/// [`TREE_ROW`] px tall) with this row: content, `--d` and `.shut`. `--d`
	/// also sizes the row's indent
	/// guides (`tree.css`: one 1px line per ancestor level). Selection (`.on`)
	/// stays the caller's.
	pub fn sync(&self, ui: &mut Document, row: NodeId) {
		ui.add_class(row, "tree-row");
		ui.style(row).var("--d", self.depth);
		fill_row(ui, row, self.item);
		let shut = self.item.disclosure() && !self.open;
		ui.toggle_class(row, "shut", shut);
	}
}

/// The rows a tree shows, in order: every item whose ancestors are all open.
///
/// `open` decides per parent (e.g. `|item| item.open`, or a lookup in the
/// app's open set). Virtualized trees fill their pool from this.
pub fn flatten<'a>(items: &'a [TreeItem], open: &dyn Fn(&TreeItem) -> bool) -> Vec<FlatRow<'a>> {
	let mut rows = Vec::new();
	let mut stack: Vec<(&[TreeItem], usize)> = vec![(items, 0)];
	while let Some((level, depth)) = stack.pop() {
		let Some((item, rest)) = level.split_first() else {
			continue;
		};
		stack.push((rest, depth));
		let is_open = !item.children.is_empty() && open(item);
		rows.push(FlatRow { item, depth, open: is_open });
		if is_open {
			stack.push((&item.children, depth + 1));
		}
	}
	rows
}

/// Reconciles the `.tree-node` children of `container` with `items`, keyed by
/// [`TreeItem::id`]: a kept key keeps its element (focus, fold and selection
/// with it), a gone key unmounts its node, a new one mounts.
fn sync_children(ui: &mut Document, container: NodeId, items: &[TreeItem], depth: usize) {
	ui.reconcile_children(
		container,
		items.iter().map(|item| (container, item.id.clone(), item)),
		|ui, _, _, item| {
			let node = create_node(ui, item, depth);
			sync_node(ui, node, item, depth);
			node
		},
		|ui, node, _, item| sync_node(ui, node, item, depth),
	);
}

/// A new, empty `.tree-node` for `item` (its row and children come from
/// [`sync_node`]).
fn create_node(ui: &mut Document, item: &TreeItem, depth: usize) -> NodeId {
	let node = ui.create(Tag::Div);
	ui.add_class(node, "tree-node");
	ui.set_attr(node, "role", "treeitem");
	ui.set_attr(node, "data-id", item.id.clone());
	ui.set_attr(node, "aria-level", (depth + 1).to_string());
	ui.set_attr(node, "aria-selected", "false");
	ui.set_attr(node, "tabindex", "-1");
	ui.style(node).var("--d", depth);
	let row = ui.create(Tag::Div);
	ui.add_class(row, "tree-row");
	ui.set_attr(row, "part", "row");
	ui.append(node, row);
	ui.toggle_class(node, "shut", !item.open);
	node
}

/// Brings an existing `node` up to date with `item`: row content, name,
/// spacing, children, and the open classes.
fn sync_node(ui: &mut Document, node: NodeId, item: &TreeItem, depth: usize) {
	let row = row(ui, node);
	fill_row(ui, row, item);
	if ui
		.attr(node, "aria-label")
		.and_then(|v| v.text())
		.as_deref()
		!= Some(item.label.as_str())
	{
		ui.set_attr(node, "aria-label", item.label.clone());
	}
	ui.toggle_class(node, "gap", item.spaced);
	let kids = ui.children(node).get(1).copied();
	match (kids, item.children.is_empty()) {
		(Some(kids), true) => ui.remove(kids),
		(None, false) => {
			let kids = ui.create(Tag::Div);
			ui.add_class(kids, "tree-kids");
			ui.set_attr(kids, "role", "group");
			ui.set_attr(kids, "part", "group");
			let inner = ui.create(Tag::Div);
			ui.append(kids, inner);
			ui.append(node, kids);
			sync_children(ui, inner, &item.children, depth + 1);
		},
		(Some(kids), false) => {
			let inner = ui.children(kids)[0];
			sync_children(ui, inner, &item.children, depth + 1);
		},
		(None, true) => {},
	}
	let open = !ui.has_class(node, "shut");
	set_open(ui, node, open);
}

/// Rebuilds `row`'s content and static classes from `item` when what it
/// paints changed (`data-sig`).
fn fill_row(ui: &mut Document, row: NodeId, item: &TreeItem) {
	let sig = item.signature().to_string();
	if ui.attr(row, "data-sig").and_then(|v| v.text()).as_deref() == Some(sig.as_str()) {
		return;
	}
	ui.set_attr(row, "data-sig", sig);
	for child in ui.children(row).to_vec() {
		ui.remove(child);
	}
	if item.disclosure() {
		let chev = super::decorative_glyph(ui, |g| g.chev, row);
		ui.add_class(chev, "tw");
		ui.set_attr(chev, "part", "toggle");
	} else {
		let spacer = ui.create(Tag::Span);
		ui.add_class(spacer, "tw");
		ui.append(row, spacer);
	}
	if let Some(icon) = item.icon {
		let svg = super::decorative_icon(ui, icon, row);
		ui.set_attr(svg, "part", "icon");
	}
	let lbl = ui.create(Tag::Span);
	ui.add_class(lbl, "lbl");
	ui.set_attr(lbl, "part", "label");
	ui.append_text(lbl, &item.label);
	ui.append(row, lbl);
	for (text, class, part) in
		[(&item.meta, "meta", "meta"), (&item.badge, "badge rv-count", "badge")]
	{
		if !text.is_empty() {
			let span = ui.create(Tag::Span);
			for c in class.split(' ') {
				ui.add_class(span, c);
			}
			ui.set_attr(span, "part", part);
			ui.append_text(span, text);
			ui.append(row, span);
		}
	}
	ui.toggle_class(row, "sec", item.section);
	ui.toggle_class(row, "dim", item.section && item.children.is_empty());
	ui.toggle_class(row, "cur", item.current);
}

/// Opens or closes `node`: `.shut` on the node records the intent (and folds
/// its children), `.shut` on the row turns the chevron, `aria-expanded` for
/// parents. An empty section's chevron shows shut but keeps the intent, so it
/// opens once children arrive.
fn set_open(ui: &mut Document, node: NodeId, open: bool) {
	let parent = is_parent(ui, node);
	let row = row(ui, node);
	ui.toggle_class(node, "shut", !open);
	let shut = if parent {
		!open
	} else {
		ui.has_class(row, "sec")
	};
	ui.toggle_class(row, "shut", shut);
	if parent {
		ui.set_attr(node, "aria-expanded", if open { "true" } else { "false" });
	} else {
		ui.remove_attr(node, "aria-expanded");
	}
}

/// Moves the selection to `node` (`None` clears): `.on` on its row,
/// `aria-selected`, and the roving `tabindex`.
fn select_node(ui: &mut Document, root: NodeId, node: Option<NodeId>) {
	for n in nodes(ui, root) {
		let on = Some(n) == node;
		let r = row(ui, n);
		if ui.has_class(r, "on") != on {
			ui.toggle_class(r, "on", on);
			ui.set_attr(n, "aria-selected", if on { "true" } else { "false" });
		}
	}
	roving(ui, root, node);
}

/// Makes `node` (or, without one, the first node) the tree's single
/// `tabindex="0"` stop.
fn roving(ui: &mut Document, root: NodeId, node: Option<NodeId>) {
	let all = nodes(ui, root);
	let stop = node.or_else(|| all.first().copied());
	for n in all {
		let index = if Some(n) == stop { "0" } else { "-1" };
		if ui.attr(n, "tabindex").and_then(|v| v.text()).as_deref() != Some(index) {
			ui.set_attr(n, "tabindex", index);
		}
	}
}

/// Hides nodes not matching `query` under `container`; returns whether any
/// stayed visible.
#[expect(clippy::needless_collect, reason = "the loop mutates the nodes it walks")]
fn filter(ui: &mut Document, container: NodeId, query: &str) -> bool {
	let mut any = false;
	for node in child_nodes(ui, container).collect::<Vec<_>>() {
		let hit = query.is_empty() || label(ui, node).to_lowercase().contains(query);
		let kids = ui
			.children(node)
			.get(1)
			.map(|&k| ui.children(k)[0])
			.is_some_and(|inner| filter(ui, inner, if hit { "" } else { query }));
		let show = hit || kids;
		ui.toggle_class(node, "hide", !show);
		any |= show;
	}
	any
}

/// Every `.tree-node` under `container`, in document order.
fn nodes(ui: &Document, container: NodeId) -> Vec<NodeId> {
	let mut out = Vec::new();
	walk(ui, container, &mut out, &|_, _| true);
	out
}

/// The nodes a user sees under `root`, in order: not filtered out, and every
/// ancestor open (or the tree filtering).
fn visible(ui: &Document, root: NodeId) -> Vec<NodeId> {
	let filtering = ui.has_class(root, "filtering");
	let mut out = Vec::new();
	walk(ui, root, &mut out, &|ui, n| {
		!ui.has_class(n, "hide") && (filtering || !ui.has_class(n, "shut"))
	});
	out.retain(|&n| !ui.has_class(n, "hide"));
	out
}

/// Depth-first walk of the nodes under `container`, descending into a node's
/// children when `descend` says so.
fn walk(
	ui: &Document,
	container: NodeId,
	out: &mut Vec<NodeId>,
	descend: &dyn Fn(&Document, NodeId) -> bool,
) {
	for node in child_nodes(ui, container) {
		out.push(node);
		if !descend(ui, node) {
			continue;
		}
		if let Some(&kids) = ui.children(node).get(1) {
			walk(ui, ui.children(kids)[0], out, descend);
		}
	}
}

/// The `.tree-node` with `data-id == id` under `container`.
fn find(ui: &Document, container: NodeId, id: &str) -> Option<NodeId> {
	nodes(ui, container)
		.into_iter()
		.find(|&n| ui.attr(n, "data-id").and_then(|v| v.text()).as_deref() == Some(id))
}

/// The `.tree-node` children of `container` (skipping generated boxes such as
/// the guide's `::before`).
fn child_nodes(ui: &Document, container: NodeId) -> impl Iterator<Item = NodeId> + '_ {
	ui.children(container)
		.iter()
		.copied()
		.filter(|&n| ui.has_class(n, "tree-node"))
}

/// The `.tree-node` containing `target`, below `root`.
fn node_of(ui: &Document, root: NodeId, target: NodeId) -> Option<NodeId> {
	std::iter::successors(Some(target), |&n| ui.parent(n))
		.take_while(|&n| n != root)
		.find(|&n| ui.has_class(n, "tree-node"))
}

/// The node's `.tree-row`.
fn row(ui: &Document, node: NodeId) -> NodeId {
	ui.children(node)[0]
}

/// Whether the node has children.
fn is_parent(ui: &Document, node: NodeId) -> bool {
	ui.children(node).len() > 1
}

/// The node's `data-id`.
fn node_id(ui: &Document, node: NodeId) -> String {
	ui.attr(node, "data-id")
		.and_then(|v| v.text())
		.map_or_default(|v| v.into_owned())
}

/// The node's label (`aria-label`).
fn label(ui: &Document, node: NodeId) -> String {
	ui.attr(node, "aria-label")
		.and_then(|v| v.text())
		.map_or_default(|v| v.into_owned())
}

#[cfg(test)]
mod tests {
	use std::{cell::RefCell, rc::Rc};

	use aiden_ui::{Document, InputEvent, Key, Modifiers, NodeId, Pointer, PointerButton, Tag};

	use super::{
		Tree, TreeAction, TreeHandle, TreeItem, TreeNav, TreeNavAction, TreeNavRow, TreePane,
		TreePaneHandle, flatten,
	};

	#[test]
	fn navigation_respects_depth_and_fold_boundaries() {
		let rows = [
			TreeNavRow {
				depth:        0,
				has_children: true,
				open:         true,
				label:        "root",
			},
			TreeNavRow {
				depth:        1,
				has_children: false,
				open:         false,
				label:        "child",
			},
			TreeNavRow {
				depth:        0,
				has_children: false,
				open:         false,
				label:        "other",
			},
		];
		let mut nav = TreeNav::default();
		assert_eq!(nav.key(Key::Left, &rows, Some(1), 2, 0.0), TreeNavAction::Move(0));
		assert_eq!(nav.key(Key::Left, &rows, Some(0), 2, 0.0), TreeNavAction::Fold(false));
		assert_eq!(nav.key(Key::Right, &rows, Some(0), 2, 0.0), TreeNavAction::Move(1));
		assert_eq!(nav.key(Key::PageDown, &rows, Some(1), 2, 0.0), TreeNavAction::Move(2));
	}

	/// History · Branches (feature ▸ x, main) · empty Remotes.
	fn items() -> Vec<TreeItem> {
		vec![
			TreeItem::new("history", "History"),
			TreeItem::section("branches", "Branches").children(vec![
				TreeItem::new("feature", "feature").children(vec![TreeItem::new("feature/x", "x")]),
				TreeItem::new("main", "main"),
			]),
			TreeItem::section("remotes", "Remotes"),
		]
	}

	/// Mounts `items`, logging every typed action, styled by `tree.css` (whose
	/// guide `::before` boxes sit among the nodes).
	fn mount(items: Vec<TreeItem>) -> (Document, TreeHandle, Rc<RefCell<Vec<String>>>) {
		let mut doc = Document::new();
		let log: Rc<RefCell<Vec<String>>> = Rc::default();
		let errors = doc.add_sheet("tree.css", include_str!("../../styles/tree.css"));
		assert!(errors.is_empty(), "{errors:?}");
		doc.set_viewport(240.0, 400.0, 1.0);
		let body = doc.body();
		let handle = Tree::default().items(items).mount(&mut doc, body);
		let actions = Rc::clone(&log);
		doc.on_action::<TreeAction>(handle.root, move |_, action| {
			let mut log = actions.borrow_mut();
			match action {
				TreeAction::Select(id) => log.push(format!("select:{id}")),
				TreeAction::Activate(id) => log.push(format!("activate:{id}")),
				TreeAction::Toggle(id, open) => {
					log.push(format!("{}:{id}", if *open { "open" } else { "shut" }));
				},
			}
			true
		});
		doc.update(0.0);
		(doc, handle, log)
	}

	/// Clicks the centre of the visible row `id`.
	fn click(doc: &mut Document, tree: TreeHandle, id: &str) {
		let node = super::find(doc, tree.root, id).expect("the row is mounted");
		let row = super::row(doc, node);
		let r = doc.rect(row).raw();
		let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
		for event in [
			InputEvent::PointerDown {
				x:       at.0,
				y:       at.1,
				button:  PointerButton::Primary,
				clicks:  1,
				pointer: Pointer::MOUSE,
				mods:    Modifiers::default(),
			},
			InputEvent::PointerUp {
				x:       at.0,
				y:       at.1,
				button:  PointerButton::Primary,
				pointer: Pointer::MOUSE,
				mods:    Modifiers::default(),
			},
		] {
			doc.handle_input(event);
		}
	}

	/// Presses `key` on the focused node.
	fn press(doc: &mut Document, key: Key) {
		let event = InputEvent::KeyDown {
			key,
			mods: Modifiers::default(),
			repeat: false,
			physical: Default::default(),
		};
		doc.handle_input(event);
	}

	#[test]
	fn keys_walk_visible_rows_and_fold() {
		let (mut doc, tree, log) = mount(items());
		tree.select(&mut doc, Some("history"));
		tree.focus(&mut doc);
		for key in [
			Key::Down,  // branches
			Key::Down,  // feature (closed: x is skipped)
			Key::Down,  // main
			Key::Up,    // feature
			Key::Right, // opens feature
			Key::Right, // x
			Key::Left,  // back to feature
			Key::Left,  // closes feature
			Key::End,   // remotes
			Key::Down,  // nothing below
			Key::Up,    // main
			Key::Enter, // activates the leaf
		] {
			press(&mut doc, key);
		}
		assert_eq!(*log.borrow(), [
			"select:branches",
			"select:feature",
			"select:main",
			"select:feature",
			"open:feature",
			"select:feature/x",
			"select:feature",
			"shut:feature",
			"select:remotes",
			"select:main",
			"activate:main",
		]);
		assert_eq!(tree.selected(&doc).as_deref(), Some("main"));
	}

	#[test]
	fn click_selects_and_folds() {
		let (mut doc, tree, log) = mount(items());
		click(&mut doc, tree, "history");
		click(&mut doc, tree, "feature"); // shut parent: unfolds, then selects
		click(&mut doc, tree, "main"); // leaf: selects
		click(&mut doc, tree, "main"); // same row: nothing
		click(&mut doc, tree, "branches"); // open parent: folds
		assert_eq!(*log.borrow(), [
			"select:history",
			"open:feature",
			"select:feature",
			"select:main",
			"shut:branches",
			"select:branches",
		]);
		assert!(tree.is_open(&doc, "feature"), "the shut parent unfolded");
		assert!(!tree.is_open(&doc, "branches"), "the open parent folded");
		assert_eq!(tree.selected(&doc).as_deref(), Some("branches"));
	}

	#[test]
	fn set_items_keeps_toggles_and_selection() {
		let (mut doc, tree, _) = mount(items());
		tree.set_open(&mut doc, "branches", false);
		tree.select(&mut doc, Some("main"));
		let kept = super::find(&doc, tree.root, "main").expect("main");
		let mut next = items();
		next[1].children[1].label = "main*".to_owned();
		next[1].children.push(TreeItem::new("dev", "dev"));
		tree.set_items(&mut doc, &next);
		assert_eq!(super::find(&doc, tree.root, "main"), Some(kept), "a kept key keeps its node");
		assert!(!tree.is_open(&doc, "branches"), "the user's fold survives");
		assert_eq!(tree.selected(&doc).as_deref(), Some("main"));
		let main = super::find(&doc, tree.root, "main").expect("main");
		assert_eq!(doc.text_content(super::row(&doc, main)), "main*");

		next[1].children.remove(1);
		tree.set_items(&mut doc, &next);
		assert_eq!(tree.selected(&doc), None);
		assert!(super::find(&doc, tree.root, "dev").is_some());
		let first = doc.children(tree.root)[0];
		assert_eq!(
			doc.attr(first, "tabindex")
				.and_then(|v| v.text())
				.as_deref(),
			Some("0")
		);
	}

	#[test]
	fn empty_section_opens_when_children_arrive() {
		let (mut doc, tree, _) = mount(items());
		assert!(!tree.is_open(&doc, "remotes"));
		let mut next = items();
		next[2].children.push(TreeItem::new("origin", "origin"));
		tree.set_items(&mut doc, &next);
		assert!(tree.is_open(&doc, "remotes"));
		let remotes = super::find(&doc, tree.root, "remotes").expect("remotes");
		assert!(!doc.has_class(super::row(&doc, remotes), "shut"));
		assert!(!doc.has_class(super::row(&doc, remotes), "dim"));
	}

	#[test]
	fn filter_keeps_matches_with_their_ancestors() {
		let (mut doc, tree, _) = mount(items());
		let hidden = |doc: &Document| {
			super::nodes(doc, tree.root)
				.into_iter()
				.filter(|&n| doc.has_class(n, "hide"))
				.map(|n| super::node_id(doc, n))
				.collect::<Vec<_>>()
		};
		tree.set_filter(&mut doc, "X");
		assert_eq!(hidden(&doc), ["history", "main", "remotes"]);
		assert_eq!(
			super::visible(&doc, tree.root)
				.into_iter()
				.map(|n| super::node_id(&doc, n))
				.collect::<Vec<_>>(),
			["branches", "feature", "feature/x"],
			"closed parents show open while filtering"
		);
		tree.set_filter(&mut doc, "");
		assert!(hidden(&doc).is_empty());
	}

	/// Mounts a `TreePane` with `items` and a child mounted into its foot slot.
	fn mount_pane(items: Vec<TreeItem>) -> (Document, TreePaneHandle, NodeId) {
		let mut doc = Document::new();
		doc.set_viewport(240.0, 400.0, 1.0);
		let body = doc.body();
		let pane = TreePane::default()
			.tree(Tree::default().items(items))
			.mount(&mut doc, body);
		let foot_child = doc.create(Tag::Span);
		doc.append(pane.foot, foot_child);
		doc.update(0.0);
		(doc, pane, foot_child)
	}

	#[test]
	fn patch_keeps_fold_selection_query_and_foot() {
		let (mut doc, pane, foot_child) = mount_pane(items());
		// The user folds a section, selects another row and types a query.
		pane.tree.set_open(&mut doc, "branches", false);
		pane.tree.select(&mut doc, Some("main"));
		doc.set_input_value(pane.input, "x");
		pane.tree.set_filter(&mut doc, "x");
		let kept = super::find(&doc, pane.tree.root, "main").expect("main");
		let foot = pane.foot;

		let mut next = items();
		next[1].children[1].label = "main*".to_owned();
		next[1].children.push(TreeItem::new("dev", "dev"));
		next.push(TreeItem::new("extra", "extra x"));
		doc.patch_component::<TreePane>(
			pane.root,
			TreePane::default()
				.placeholder("Find")
				.tree(Tree::default().items(next).selected("history")),
		);

		assert_eq!(pane.foot, foot, "the foot slot stays the same node");
		assert!(doc.contains(foot_child) && doc.parent(foot_child) == Some(foot));
		assert_eq!(
			doc.attr(pane.input, "placeholder")
				.and_then(|v| v.text())
				.as_deref(),
			Some("Find")
		);
		assert_eq!(
			doc.attr(pane.input, "aria-label")
				.and_then(|v| v.text())
				.as_deref(),
			Some("Find")
		);
		assert_eq!(doc.input_value(pane.input), "x", "the query survives");
		assert_eq!(super::find(&doc, pane.tree.root, "main"), Some(kept), "kept node");
		assert_eq!(doc.text_content(super::row(&doc, kept)), "main*", "the kept row refills");
		assert!(!pane.tree.is_open(&doc, "branches"), "the user's fold survives");
		assert_eq!(
			pane.tree.selected(&doc).as_deref(),
			Some("main"),
			"the user's selection survives the patch"
		);
		let hidden: Vec<String> = super::nodes(&doc, pane.tree.root)
			.into_iter()
			.filter(|&n| doc.has_class(n, "hide"))
			.map(|n| super::node_id(&doc, n))
			.collect();
		assert!(hidden.contains(&"dev".to_owned()), "a new non-match is filtered out");
		assert!(!hidden.contains(&"extra".to_owned()), "a new match stays visible");
	}

	#[test]
	fn flatten_skips_closed_subtrees() {
		let items = items();
		let rows = flatten(&items, &|item| item.open);
		let ids: Vec<_> = rows.iter().map(|r| (r.item.id.as_str(), r.depth)).collect();
		assert_eq!(ids, [
			("history", 0),
			("branches", 0),
			("feature", 1),
			("main", 1),
			("remotes", 0)
		]);
	}
}
