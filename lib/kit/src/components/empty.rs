//! Empty, loading and error states with an action slot.

use aiden_icons::{AnyIcon, IconHandle, IconSet};
use aiden_ui::{
	Document, Handle, NodeId, RetainedComponent, Sheet, Tag,
	css::{Length, Property as P},
	sheet,
};

/// The [`Empty`] component sheet (`:host`/`::part`).
pub const EMPTY_SHEET: Sheet = sheet!("kit-empty.css", "../../styles/empty.css");

/// The size and layout of an empty state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptySize {
	/// A centered state for a pane.
	#[default]
	Center,
	/// A compact inline message.
	Inline,
}

/// The kind of state announced to assistive technology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyKind {
	/// Nothing is available yet.
	#[default]
	Empty,
	/// Content is being loaded.
	Loading,
	/// Content could not be loaded.
	Error,
	/// A decorative state that should not announce itself.
	Presentation,
}

/// An empty, loading or error state; mount actions in [`EmptyHandle::actions`].
/// It builds in any document ([`Empty::mount`]), so document-owned slots
/// (a listbox's empty result) mount it as markup does.
#[derive(Default)]
pub struct Empty {
	icon:  Option<AnyIcon>,
	title: String,
	body:  String,
	size:  EmptySize,
	kind:  EmptyKind,
	skin:  EmptySkin,
	slots: bool,
}

impl Empty {
	/// Sets the decorative leading icon.
	pub fn icon(mut self, icon: impl IconSet) -> Self {
		self.icon = Some(icon.any());
		self
	}

	/// Sets the title.
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	/// Sets the explanatory text.
	pub fn body(mut self, body: impl Into<String>) -> Self {
		self.body = body.into();
		self
	}

	/// Selects the layout size.
	pub const fn size(mut self, size: EmptySize) -> Self {
		self.size = size;
		self
	}

	/// Selects the state and announcement semantics.
	pub const fn kind(mut self, kind: EmptyKind) -> Self {
		self.kind = kind;
		self
	}

	/// Applies host-specific classes to the empty state and its parts.
	pub const fn skin(mut self, skin: EmptySkin) -> Self {
		self.skin = skin;
		self
	}

	/// Creates all content slots, including those without initial content.
	#[must_use]
	pub const fn slots(mut self, slots: bool) -> Self {
		self.slots = slots;
		self
	}

	/// Builds the state inside an existing root node.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> EmptyHandle {
		let mut state = EmptyHandle {
			root,
			inner: root,
			copy: root,
			icon: None,
			title: None,
			body: None,
			actions: root,
			skin: EmptySkin::default(),
			slots: false,
		};
		self.apply(doc, &mut state);
		doc.attach_component::<Empty>(root, state);
		state
	}

	/// Creates the state under `parent`.
	pub fn mount(self, doc: &mut Document, parent: NodeId) -> EmptyHandle {
		let root = doc.create(Tag::Div);
		let handle = self.mount_into(doc, root);
		doc.append(parent, root);
		handle
	}
}

/// Host-specific classes for an empty state and its optional grouping
/// containers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EmptySkin {
	/// Root class.
	pub root:    &'static str,
	/// Optional inner wrapper class.
	pub inner:   &'static str,
	/// Icon class.
	pub icon:    &'static str,
	/// Optional copy wrapper class.
	pub copy:    &'static str,
	/// Title class.
	pub title:   &'static str,
	/// Body class.
	pub body:    &'static str,
	/// Actions class.
	pub actions: &'static str,
}

/// The arrangement of shapes in a loading placeholder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceholderShape {
	/// Ragged lines of text.
	Text(usize),
	/// An avatar and two lines of text.
	Avatar,
	/// Table-like rows.
	Rows(usize),
	/// Side-by-side statistic tiles.
	Card(usize),
	/// A single block filling its container.
	Block,
}

/// Nodes of a loading placeholder, available for layout-dependent effects.
pub struct PlaceholderHandle {
	/// Container holding the decorative shapes.
	pub inner:  NodeId,
	/// Decorative shapes in drawing order.
	pub shapes: Vec<NodeId>,
}

impl Empty {
	/// Builds decorative loading shapes in a root, using a stable
	/// caller-provided seed.
	///
	/// The caller owns the root's skin and accessible label.
	pub fn placeholder(
		ui: &mut Document,
		root: NodeId,
		shape: PlaceholderShape,
		seed: u64,
	) -> PlaceholderHandle {
		ui.set_attr(root, "role", "status");
		ui.set_attr(root, "aria-busy", "true");
		let inner = placeholder_div(ui, root, "sk-in");
		ui.set_attr(inner, "aria-hidden", "true");
		let mut seed = PlaceholderSeed(seed);
		let mut shapes = Vec::new();
		match shape {
			PlaceholderShape::Text(lines) => {
				for i in 0..lines {
					let line = placeholder_div(ui, inner, "sk-line");
					let b = placeholder_bar(ui, line, "sk-t");
					let pct = if lines == 1 {
						seed.between(56.0, 88.0)
					} else if i + 1 == lines {
						seed.between(36.0, 64.0)
					} else {
						seed.between(84.0, 100.0)
					};
					ui.style(b).set(P::Width, Length::Percent(pct));
					shapes.push(b);
				}
			},
			PlaceholderShape::Avatar => {
				shapes.push(placeholder_bar(ui, inner, "sk-av"));
				let col = placeholder_div(ui, inner, "sk-col");
				for (class, lo, hi) in [("sk-name", 46.0, 66.0), ("sk-meta", 26.0, 40.0)] {
					let line = placeholder_div(ui, col, "sk-line");
					let b = placeholder_bar(ui, line, class);
					ui.style(b)
						.set(P::Width, Length::Percent(seed.between(lo, hi)));
					shapes.push(b);
				}
			},
			PlaceholderShape::Rows(rows) => {
				for _ in 0..rows {
					let row = placeholder_div(ui, inner, "sk-row");
					shapes.push(placeholder_bar(ui, row, "sk-dot"));
					let b = placeholder_bar(ui, row, "sk-bar");
					ui.style(b)
						.set(P::Width, Length::Percent(seed.between(28.0, 62.0)));
					shapes.push(b);
					let end = placeholder_bar(ui, row, "sk-end");
					ui.style(end)
						.set(P::Width, Length::Px(seed.between(28.0, 64.0).round()));
					shapes.push(end);
				}
			},
			PlaceholderShape::Card(tiles) => {
				for _ in 0..tiles {
					let tile = placeholder_div(ui, inner, "sk-tile");
					for (class, lo, hi) in
						[("sk-lbl", 36.0, 58.0), ("sk-val", 48.0, 76.0), ("sk-sub", 26.0, 46.0)]
					{
						let b = placeholder_bar(ui, tile, class);
						ui.style(b)
							.set(P::Width, Length::Percent(seed.between(lo, hi)));
						shapes.push(b);
					}
				}
			},
			PlaceholderShape::Block => shapes.push(placeholder_bar(ui, inner, "sk-blk")),
		}
		PlaceholderHandle { inner, shapes }
	}
}

fn placeholder_bar(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = ui.create(Tag::I);
	ui.add_class(el, "sk-b");
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}

fn placeholder_div(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let el = ui.create(Tag::Div);
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}

struct PlaceholderSeed(u64);

impl PlaceholderSeed {
	fn between(&mut self, lo: f32, hi: f32) -> f32 {
		self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
		z ^= z >> 31;
		#[expect(clippy::cast_precision_loss, reason = "24 bits of a uniform draw")]
		let unit = (z >> 40) as f32 / (1u64 << 24) as f32;
		(lo + (hi - lo) * unit).round()
	}
}

/// Nodes of a mounted [`Empty`], including the action slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmptyHandle {
	/// The state container.
	pub root:    NodeId,
	/// The inner grouping container (the root when the skin names none).
	inner:       NodeId,
	/// The copy grouping container (the inner when the skin names none).
	copy:        NodeId,
	/// The decorative icon slot, when present.
	pub icon:    Option<NodeId>,
	/// The title slot, when present.
	pub title:   Option<NodeId>,
	/// The body slot, when present.
	pub body:    Option<NodeId>,
	/// The action slot for buttons or other children.
	pub actions: NodeId,
	/// The skin applied last, so a changed alias replaces the old class.
	skin:        EmptySkin,
	/// Whether the last apply created the caller-owned `slots()` parts.
	slots:       bool,
}
impl Handle for EmptyHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl Empty {
	/// Applies these props to an existing handle, creating, reusing or
	/// removing only the parts that changed. Children a caller mounted in the
	/// action slot stay attached with their nodes, focus and events.
	fn apply(self, ui: &mut Document, state: &mut EmptyHandle) {
		let root = state.root;
		let old_skin = state.skin;
		// Whether this apply moves a part between Kit-owned and caller-owned.
		let flipped = state.slots != self.slots;
		ui.add_class(root, "kit-empty");
		ui.toggle_class(root, "standard", self.skin.root.is_empty());
		ui.toggle_class(root, "inline", self.size == EmptySize::Inline);
		swap_class(ui, root, old_skin.root, self.skin.root);
		ui.set_attr(root, "role", match self.kind {
			EmptyKind::Presentation => "presentation",
			EmptyKind::Error => "alert",
			EmptyKind::Empty | EmptyKind::Loading => "status",
		});
		ui.toggle_class(root, "error", self.kind == EmptyKind::Error);
		if self.kind == EmptyKind::Loading {
			ui.set_attr(root, "aria-busy", "true");
		} else {
			ui.remove_attr(root, "aria-busy");
		}

		// The inner grouping: the skin's wrapper under the root, or the root.
		let inner = if self.skin.inner.is_empty() {
			if state.inner != root && ui.contains(state.inner) {
				let stale = state.inner;
				let kids: Vec<NodeId> = ui.children(stale).to_vec();
				for kid in kids {
					ui.insert_before(root, kid, None);
				}
				ui.remove(stale);
				state.inner = root;
			}
			root
		} else if state.inner != root && ui.contains(state.inner) {
			swap_class(ui, state.inner, old_skin.inner, self.skin.inner);
			state.inner
		} else {
			let node = ui.create(Tag::Div);
			ui.add_class(node, self.skin.inner);
			ui.append(root, node);
			state.inner = node;
			node
		};

		// The copy grouping: the skin's wrapper inside the inner, or the inner.
		let copy = if self.skin.copy.is_empty() {
			if state.copy != root && state.copy != inner && ui.contains(state.copy) {
				let stale = state.copy;
				let kids: Vec<NodeId> = ui.children(stale).to_vec();
				let before =
					(state.actions != root && ui.contains(state.actions)).then_some(state.actions);
				for kid in kids {
					ui.insert_before(inner, kid, before);
				}
				ui.remove(stale);
			}
			state.copy = inner;
			inner
		} else if state.copy != root && state.copy != inner && ui.contains(state.copy) {
			swap_class(ui, state.copy, old_skin.copy, self.skin.copy);
			state.copy
		} else {
			let node = ui.create(Tag::Div);
			ui.add_class(node, self.skin.copy);
			ui.append(inner, node);
			state.copy = node;
			node
		};

		// The parts: the icon, title and body follow the props; the action
		// slot is the caller's, so it is only created and kept in place.
		state.icon = part_node(
			ui,
			state.icon,
			self.icon.is_some() || self.slots,
			Tag::Span,
			old_skin.icon,
			self.skin.icon,
			"kit-empty-icon",
			"icon",
		);
		state.title = part_node(
			ui,
			state.title,
			!self.title.is_empty() || self.slots,
			Tag::Div,
			old_skin.title,
			self.skin.title,
			"kit-empty-title",
			"title",
		);
		state.body = part_node(
			ui,
			state.body,
			!self.body.is_empty() || self.slots,
			Tag::Div,
			old_skin.body,
			self.skin.body,
			"kit-empty-body",
			"body",
		);
		let current = (state.actions != root).then_some(state.actions);
		state.actions = part_node(
			ui,
			current,
			true,
			Tag::Div,
			old_skin.actions,
			self.skin.actions,
			"kit-empty-actions",
			"actions",
		)
		.expect("the action slot always exists");
		if let Some(node) = state.icon {
			ui.set_attr(node, "aria-hidden", "true");
		}

		// The skin's grouping order: icon, copy (or title and body), actions.
		// Stacked, no allocation, and only a misplaced part moves.
		let mut inner_want = [None; 4];
		let mut n = 0;
		if let Some(node) = state.icon {
			inner_want[n] = Some(node);
			n += 1;
		}
		if copy == inner {
			if let Some(node) = state.title {
				inner_want[n] = Some(node);
				n += 1;
			}
			if let Some(node) = state.body {
				inner_want[n] = Some(node);
				n += 1;
			}
		} else {
			inner_want[n] = Some(copy);
			n += 1;
		}
		inner_want[n] = Some(state.actions);
		order(ui, inner, &inner_want[..=n]);
		if copy != inner {
			let mut copy_want = [None; 2];
			let mut n = 0;
			if let Some(node) = state.title {
				copy_want[n] = Some(node);
				n += 1;
			}
			if let Some(node) = state.body {
				copy_want[n] = Some(node);
				n += 1;
			}
			order(ui, copy, &copy_want[..n]);
		}

		// Content the component owns: written only when the props carry it or
		// the part just changed owner, so a leaf change never clears external
		// content and a Kit-owned part never keeps a stale caller's.
		if let Some(node) = state.icon {
			if flipped {
				for child in ui.children(node).to_vec() {
					ui.remove(child);
				}
			}
			if let Some(icon) = self.icon {
				match ui.children(node).first().copied() {
					Some(svg) => {
						let handle = IconHandle { root: svg };
						if handle.current(ui) != Some(icon) {
							handle.show(ui, icon);
						}
					},
					None => {
						super::decorative_icon(ui, icon, node);
					},
				}
			}
		}
		if let Some(node) = state.title {
			if flipped {
				for child in ui.children(node).to_vec() {
					ui.remove(child);
				}
			}
			if !self.title.is_empty() && ui.text_content(node) != self.title {
				ui.set_text(node, &self.title);
			}
		}
		if let Some(node) = state.body {
			if flipped {
				for child in ui.children(node).to_vec() {
					ui.remove(child);
				}
			}
			if !self.body.is_empty() && ui.text_content(node) != self.body {
				ui.set_text(node, &self.body);
			}
		}

		state.skin = self.skin;
		state.slots = self.slots;
	}
}

/// Replaces a retained part's skin alias when a changed skin names another,
/// so no stale selector is left behind.
fn swap_class(ui: &mut Document, node: NodeId, old: &str, new: &str) {
	if old == new {
		return;
	}
	if !old.is_empty() {
		ui.remove_class(node, old);
	}
	if !new.is_empty() {
		ui.add_class(node, new);
	}
}

/// Places `want` in order under `parent`, moving a child only when its parent
/// or position differs, so a stable slot keeps its node (and focus).
fn order(ui: &mut Document, parent: NodeId, want: &[Option<NodeId>]) {
	for (i, node) in want.iter().flatten().copied().enumerate() {
		let at = ui.children(parent).get(i).copied();
		if at == Some(node) {
			continue;
		}
		ui.insert_before(parent, node, at);
	}
}

/// The part node `current` when it is still mounted, else a fresh `tag` node
/// carrying the `new_class` alias, `kit_class` and `part=part`. A reused node
/// swaps its old alias for the new one.
fn part_node(
	ui: &mut Document,
	current: Option<NodeId>,
	want: bool,
	tag: Tag,
	old_class: &str,
	new_class: &str,
	kit_class: &str,
	part: &'static str,
) -> Option<NodeId> {
	if !want {
		if let Some(node) = current.filter(|&n| ui.contains(n)) {
			ui.remove(node);
		}
		return None;
	}
	if let Some(node) = current.filter(|&n| ui.contains(n)) {
		swap_class(ui, node, old_class, new_class);
		return Some(node);
	}
	let node = ui.create(tag);
	if !new_class.is_empty() {
		ui.add_class(node, new_class);
	}
	ui.add_class(node, kit_class);
	if !part.is_empty() {
		ui.set_attr(node, "part", part);
	}
	Some(node)
}

impl RetainedComponent for Empty {
	type Action = std::convert::Infallible;
	type Props<'a> = Empty;
	type State = EmptyHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("empty", &EMPTY_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Empty) -> (NodeId, EmptyHandle) {
		let root = doc.create(Tag::Div);
		let mut state = EmptyHandle {
			root,
			inner: root,
			copy: root,
			icon: None,
			title: None,
			body: None,
			actions: root,
			skin: EmptySkin::default(),
			slots: false,
		};
		props.apply(doc, &mut state);
		doc.append(parent, root);
		(root, state)
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut EmptyHandle, props: Empty) {
		props.apply(doc, state);
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, Tag};

	use super::{Empty, EmptyKind};

	#[test]
	fn a_patch_reuses_the_action_slot_and_keeps_an_authored_child() {
		let mut doc = Document::new();
		let body = doc.body();
		let root = doc.mount_component::<Empty>(body, Empty::default().title("first"));
		let actions = doc.component_state::<Empty>(root).unwrap().actions;
		let action = doc.create(Tag::Button);
		doc.append(actions, action);
		doc.focus(action);
		assert_eq!(doc.focused(), Some(action));

		doc.patch_component::<Empty>(root, Empty::default().title("second").kind(EmptyKind::Error));

		let state = doc.component_state::<Empty>(root).unwrap();
		assert_eq!(state.actions, actions, "the action slot keeps its node");
		assert_eq!(doc.parent(action), Some(actions), "an authored action stays put");
		assert_eq!(doc.focused(), Some(action), "and keeps focus");
		assert_eq!(doc.text_content(state.title.unwrap()), "second", "the title patches");
	}
}
