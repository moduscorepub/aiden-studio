//! Accessibility audit: unnamed controls and untitled icon-only buttons.
//!
//! Findings come from the accessibility tree
//! ([`aiden_ui::Document::accessibility_tree`]) the platform adapters get.
//!
//! [`audit`] checks one document.

use std::fmt;

pub use aiden_ui::a11y::audit::Problem;
use aiden_ui::{Document, a11y};

use crate::dump;

/// One control the audit flagged.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Finding {
	/// What is missing.
	pub problem: Problem,
	/// The AccessKit role (`Button`, `Tab`, …).
	pub role:    String,
	/// The element's class path from `<body>` (`div#topbar>button.tb-btn`).
	pub path:    String,
}

impl fmt::Display for Finding {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{} {}: {}", self.role, self.path, self.problem.describe())
	}
}

/// The findings of `doc`'s current accessibility tree, in document order
/// ([`aiden_ui::a11y::audit::audit`] with each element's class path).
pub fn audit(doc: &mut Document) -> Vec<Finding> {
	a11y::audit::audit(doc)
		.into_iter()
		.map(|f| Finding {
			problem: f.problem,
			role:    format!("{:?}", f.role),
			path:    dump::paths(doc, f.node).0,
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, Tag};

	use super::audit;

	#[test]
	fn audit_reports_unnamed_and_untitled_controls_by_class_path() {
		let mut doc = Document::new();
		let body = doc.body();
		let bar = doc.create(Tag::Div);
		doc.set_attr(bar, "id", "topbar");
		doc.append(body, bar);
		let bare = doc.create(Tag::Button);
		doc.add_class(bare, "tb-btn");
		doc.append(bar, bare);
		let named = doc.create(Tag::Button);
		doc.append_text(named, "Save");
		doc.append(bar, named);
		let lines: Vec<String> = audit(&mut doc).iter().map(ToString::to_string).collect();
		assert_eq!(lines, [
			"Button div#topbar>button.tb-btn: no accessible name",
			"Button div#topbar>button.tb-btn: icon-only, no title",
		]);
	}
}
