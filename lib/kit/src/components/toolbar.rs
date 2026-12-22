//! Pane toolbars with slots for location, actions and overflow controls.

use aiden_ui::{
	Document, EventKind, Handle, Key, NodeId, RetainedComponent, ScrollBlock, Sheet, Tag, sheet,
};

/// The [`Toolbar`] component sheet (`:host`/`::part`).
pub const TOOLBAR_SHEET: Sheet = sheet!("kit-toolbar.css", "../../styles/toolbar.css");

/// A toolbar shell whose children supply its location, actions and menu.
#[derive(Default)]
pub struct Toolbar {
	class: String,
	label: String,
}

impl Toolbar {
	/// Sets the toolbar's styling class.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = class.into();
		self
	}

	/// Names the toolbar for assistive technology.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Adds toolbar semantics and keyboard navigation to an existing slot
	/// container.
	pub fn attach(doc: &mut Document, root: NodeId) {
		doc.set_attr(root, "role", "toolbar");
		doc.bind_event::<ToolbarKeys, _>(root, EventKind::KeyDown, move |doc, ev| {
			if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
				return;
			}
			let mut controls = Vec::new();
			let mut stack: Vec<_> = doc.children(root).iter().rev().copied().collect();
			while let Some(node) = stack.pop() {
				if doc.attr(node, "hidden").is_some() || doc.attr(node, "inert").is_some() {
					continue;
				}
				if matches!(doc.node(node).tag(), Some(Tag::Input | Tag::Textarea | Tag::Button))
					&& doc.attr(node, "disabled").is_none()
				{
					let rect = doc.rect(node).raw();
					if rect.w > 0.0 || rect.h > 0.0 {
						controls.push(node);
					}
				} else {
					let children: Vec<_> = doc.children(node).iter().rev().copied().collect();
					stack.extend(children);
				}
			}
			let Some(at) = doc
				.focused()
				.and_then(|n| controls.iter().position(|&v| v == n))
			else {
				return;
			};
			// Text controls retain their editing keys.
			if matches!(doc.node(controls[at]).tag(), Some(Tag::Input | Tag::Textarea)) {
				return;
			}
			let next = match ev.key.as_ref() {
				Some(Key::Left) => at.checked_sub(1),
				Some(Key::Right) => (at + 1 < controls.len()).then_some(at + 1),
				Some(Key::Home) => Some(0),
				Some(Key::End) => controls.len().checked_sub(1),
				_ => None,
			};
			if let Some(next) = next {
				ev.prevent();
				ev.stop();
				for (index, &node) in controls.iter().enumerate() {
					doc.set_attr(node, "tabindex", if index == next { "0" } else { "-1" });
				}
				doc.focus(controls[next]);
				doc.scroll_into_view(controls[next], ScrollBlock::Nearest);
			}
		});
	}
}

/// The binding site of a toolbar's arrow-key navigation.
struct ToolbarKeys;

/// A mounted toolbar. Mount leading decoration, title/location, controls and
/// overflow menu under the corresponding slots, then call `refresh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarHandle {
	/// The toolbar element.
	pub root:    NodeId,
	/// Leading icon or decoration.
	pub lead:    NodeId,
	/// Title or location content.
	pub title:   NodeId,
	/// Action controls.
	pub actions: NodeId,
	/// Overflow menu control.
	pub menu:    NodeId,
}

impl Handle for ToolbarHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}
impl ToolbarHandle {
	/// Makes the first visible control the toolbar's Tab stop after layout.
	pub fn refresh(self, doc: &mut Document) {
		let controls = doc.tab_stops(self.root);
		for (index, node) in controls.into_iter().enumerate() {
			doc.set_attr(node, "tabindex", if index == 0 { "0" } else { "-1" });
		}
	}
}

impl Toolbar {
	/// Builds the toolbar shell under `parent` (the one body mount shares
	/// with the retained component).
	fn build(self, doc: &mut Document, parent: NodeId) -> (NodeId, ToolbarHandle) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "kit-toolbar");
		if !self.class.is_empty() {
			doc.add_class(root, &self.class);
		}
		if !self.label.is_empty() {
			doc.set_attr(root, "aria-label", self.label);
		}
		doc.append(parent, root);
		Self::attach(doc, root);
		let slot = |doc: &mut Document, class, part| {
			let node = doc.create(Tag::Span);
			doc.add_class(node, class);
			doc.set_attr(node, "part", part);
			doc.append(root, node);
			node
		};
		let lead = slot(doc, "kit-toolbar-lead", "lead");
		let title = slot(doc, "kit-toolbar-title", "title");
		let actions = slot(doc, "kit-toolbar-actions", "actions");
		let menu = slot(doc, "kit-toolbar-menu", "menu");
		(root, ToolbarHandle { root, lead, title, actions, menu })
	}

	/// Writes `props` into an existing toolbar root.
	fn sync(doc: &mut Document, root: NodeId, props: &Toolbar) {
		if !props.class.is_empty() {
			doc.add_class(root, &props.class);
		}
		if !props.label.is_empty() {
			doc.set_attr(root, "aria-label", props.label.clone());
		}
	}
}

impl RetainedComponent for Toolbar {
	type Action = std::convert::Infallible;
	type Props<'a> = Toolbar;
	type State = ToolbarHandle;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("toolbar", &TOOLBAR_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Toolbar) -> (NodeId, ToolbarHandle) {
		props.build(doc, parent)
	}

	fn patch(doc: &mut Document, root: NodeId, _state: &mut ToolbarHandle, props: Toolbar) {
		Self::sync(doc, root, &props);
	}
}
