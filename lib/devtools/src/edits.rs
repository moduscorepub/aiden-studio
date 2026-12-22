//! [`Edits`]: stylesheet edits made through the devtools (Styles, Sources),
//! with each sheet's text from before the first one, for the Changes drawer
//! and reverting.

use std::rc::Rc;

use aiden_ui::{Document, css::ParseError};

/// Edited sheets and their original text.
#[derive(Debug, Default)]
pub struct Edits {
	/// `(sheet name, text before the first edit)`, in first-edit order.
	originals:   Vec<(String, Rc<str>)>,
	/// Bumped on every edit or revert.
	pub version: u64,
}

impl Edits {
	/// Replaces sheet `name` in `doc` with `source` (in its cascade slot),
	/// remembering the text it had before the first edit. Returns the parse
	/// errors (invalid rules and declarations are dropped, the rest applies).
	pub fn replace(&mut self, doc: &mut Document, name: &str, source: &str) -> Vec<ParseError> {
		if !self.originals.iter().any(|(n, _)| n == name) {
			let before = doc
				.sheets()
				.into_iter()
				.find(|s| s.name == name)
				.map_or_else(|| Rc::from(""), |s| Rc::from(s.source));
			self.originals.push((name.to_owned(), before));
		}
		self.version += 1;
		doc.replace_sheet(name, source)
	}

	/// Restores sheet `name`'s original text (dropping a sheet the devtools
	/// added). Returns whether it was edited.
	pub fn revert(&mut self, doc: &mut Document, name: &str) -> bool {
		let Some(at) = self.originals.iter().position(|(n, _)| n == name) else {
			return false;
		};
		let (_, original) = self.originals.remove(at);
		if original.is_empty() {
			doc.remove_sheet(name);
		} else {
			doc.replace_sheet(name, &original);
		}
		self.version += 1;
		true
	}

	/// The text sheet `name` had before its first edit, when edited.
	pub fn original(&self, name: &str) -> Option<&str> {
		self
			.originals
			.iter()
			.find(|(n, _)| n == name)
			.map(|(_, text)| &**text)
	}

	/// Edited sheet names with their original text, in first-edit order.
	pub fn edited(&self) -> impl Iterator<Item = (&str, &str)> {
		self.originals.iter().map(|(n, t)| (n.as_str(), &**t))
	}
}
