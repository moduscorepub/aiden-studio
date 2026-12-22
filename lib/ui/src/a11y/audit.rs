//! Accessibility audit of the exposed tree: interactive controls without an
//! accessible name, and icon-only buttons, tabs and links without a `title`
//! tooltip.

use std::borrow::Cow;

use accesskit::{Node, Role};
use aiden_hash::HashMap;

use crate::{Document, NodeId};

/// What a control is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Problem {
	/// An interactive element with no accessible name.
	Unnamed,
	/// A button, tab or link with no visible text and no `title` (no
	/// tooltip says what it does).
	Untitled,
}

impl Problem {
	/// What is missing, in words (`no accessible name`).
	pub fn describe(self) -> Cow<'static, str> {
		match self {
			Self::Unnamed => aiden_i18n::tr!("accessibility.unnamed"),
			Self::Untitled => aiden_i18n::tr!("accessibility.untitled"),
		}
	}
}

/// One control [`audit`] flagged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Finding {
	/// What is missing.
	pub problem: Problem,
	/// The control's AccessKit role.
	pub role:    Role,
	/// The element.
	pub node:    NodeId,
}

/// Whether `role` is an interactive control that needs a name.
pub const fn interactive(role: Role) -> bool {
	matches!(
		role,
		Role::Button
			| Role::DefaultButton
			| Role::Link
			| Role::TextInput
			| Role::MultilineTextInput
			| Role::SearchInput
			| Role::PasswordInput
			| Role::EmailInput
			| Role::NumberInput
			| Role::PhoneNumberInput
			| Role::UrlInput
			| Role::ComboBox
			| Role::CheckBox
			| Role::RadioButton
			| Role::Switch
			| Role::Tab
			| Role::MenuItem
			| Role::MenuItemCheckBox
			| Role::MenuItemRadio
			| Role::Slider
			| Role::SpinButton
	)
}

/// Whether `role` is a control that shows only an icon when it has no text,
/// and so needs a `title` tooltip.
const fn titled(role: Role) -> bool {
	matches!(role, Role::Button | Role::DefaultButton | Role::Link | Role::Tab)
}

/// The findings of `doc`'s current accessibility tree, in document order.
/// Flushes style and layout first.
pub fn audit(doc: &mut Document) -> Vec<Finding> {
	doc.flush();
	let tree = doc.accessibility_tree(None);
	let root = tree.tree.as_ref().map_or(super::WINDOW, |info| info.root);
	let nodes: HashMap<accesskit::NodeId, &Node> =
		tree.nodes.iter().map(|(id, node)| (*id, node)).collect();
	let mut out = Vec::new();
	let mut stack = vec![root];
	while let Some(id) = stack.pop() {
		let Some(node) = nodes.get(&id) else { continue };
		stack.extend(node.children().iter().rev());
		let role = node.role();
		if !interactive(role) {
			continue;
		}
		let Some(el) = super::element(doc, id) else {
			continue;
		};
		if node.label().is_none_or(|l| l.trim().is_empty()) {
			out.push(Finding { problem: Problem::Unnamed, role, node: el });
		}
		let untitled = doc
			.attr(el, "title")
			.and_then(|t| t.text())
			.is_none_or(|t| t.trim().is_empty());
		if titled(role) && untitled && doc.text_content(el).trim().is_empty() {
			out.push(Finding { problem: Problem::Untitled, role, node: el });
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::{Problem, audit};
	use crate::{Document, Tag};

	#[test]
	fn flags_unnamed_and_untitled_controls_and_passes_named_ones() {
		let mut doc = Document::new();
		doc.set_viewport(400.0, 300.0, 1.0);
		let body = doc.body();
		let named = doc.create(Tag::Button);
		doc.append_text(named, "Save");
		doc.append(body, named);
		let labelled = doc.create(Tag::Button);
		doc.set_attr(labelled, "aria-label", "Close");
		doc.append(body, labelled);
		let icon = doc.create(Tag::Button);
		doc.set_attr(icon, "aria-label", "Settings");
		doc.set_attr(icon, "title", "Settings");
		doc.append(body, icon);
		let bare = doc.create(Tag::Button);
		doc.append(body, bare);
		let found = audit(&mut doc);
		let at = |node| {
			let mut p: Vec<Problem> = found
				.iter()
				.filter(|f| f.node == node)
				.map(|f| f.problem)
				.collect();
			p.sort_by_key(|p| *p as u8);
			p
		};
		assert_eq!(at(named), []);
		assert_eq!(at(icon), []);
		assert_eq!(at(labelled), [Problem::Untitled], "named but icon-only without a tooltip");
		assert_eq!(at(bare), [Problem::Unnamed, Problem::Untitled]);
	}
}
