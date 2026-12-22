//! Edits as operations on a tree ([`Op`]) answered by text splices
//! ([`Splice`]).

use std::ops::Range;

use crate::NodeId;

/// A replacement of source bytes: what [`crate::edit`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
	/// The bytes replaced (empty: an insertion).
	pub range: Range<usize>,
	/// What replaces them.
	pub text:  String,
}

/// A value to write.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum New<'a> {
	/// `null` (YAML `null`, TOML: unsupported).
	Null,
	/// A boolean.
	Bool(bool),
	/// An integer.
	Int(i64),
	/// A float.
	Float(f64),
	/// A string, quoted and escaped as the format and its neighbours do.
	Str(&'a str),
	/// A literal in the format's own syntax, as typed (`0x1F`, `'single'`,
	/// `[1, 2]`, `{ a = 1 }`), checked by parsing.
	Literal(&'a str),
	/// An empty map, in the layout its neighbours use.
	Map,
	/// An empty list, in the layout its neighbours use.
	List,
	/// A whole value (pasted JSON, a converted subtree), written in the
	/// format's syntax.
	Json(&'a serde_json::Value),
}

/// An edit on a tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op<'a> {
	/// Replace `node`'s value, keeping its key and comments.
	Set {
		/// The node.
		node:  NodeId,
		/// Its new value.
		value: New<'a>,
	},
	/// Rename map member `node`.
	Rename {
		/// The member.
		node: NodeId,
		/// Its new key.
		key:  &'a str,
	},
	/// Insert a child of `parent` at `index` (its child count appends).
	Insert {
		/// A map or list.
		parent: NodeId,
		/// Where among its children.
		index:  usize,
		/// The member's key (maps only).
		key:    Option<&'a str>,
		/// Its value.
		value:  New<'a>,
	},
	/// Remove `node` with its key, separators and comments.
	Remove {
		/// The node.
		node: NodeId,
	},
	/// Move `node` before the child at `index` of its parent, counted among
	/// the children before the move (`len` moves it last), comments
	/// travelling with it: in `[a, b, c]`, moving `b` to 3 gives
	/// `[a, c, b]`, to 0 gives `[b, a, c]`; its own index or the next one
	/// changes nothing.
	Move {
		/// The node.
		node:  NodeId,
		/// Where to.
		index: usize,
	},
	/// Set (`Some`) or remove (`None`) the comment above `node`'s entry;
	/// several lines make several comment lines.
	Comment {
		/// The node.
		node: NodeId,
		/// The comment's text, markers excluded.
		text: Option<&'a str>,
	},
}

/// Why an edit cannot be made.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
	/// The text has syntax errors: the tree may not match it.
	#[error("the text has syntax errors")]
	Broken,
	/// The format is read here only (binary formats).
	#[error("{0} files are read-only")]
	ReadOnly(&'static str),
	/// The node is not in the tree, or not a container where one is needed.
	#[error("no such value")]
	Missing,
	/// The format cannot express the edit (a comment in strict JSON, `null`
	/// in TOML).
	#[error("{0}")]
	Unsupported(&'static str),
	/// A literal that does not parse, or a key its map already has.
	#[error("{0}")]
	Invalid(String),
}

/// `text` with `splices` (sorted, not overlapping) applied.
pub fn apply(text: &str, splices: &[Splice]) -> String {
	let mut out =
		String::with_capacity(text.len() + splices.iter().map(|s| s.text.len()).sum::<usize>());
	let mut at = 0;
	for s in splices {
		out.push_str(&text[at..s.range.start]);
		out.push_str(&s.text);
		at = s.range.end;
	}
	out.push_str(&text[at..]);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn apply_keeps_the_rest() {
		let splices = [
			Splice { range: 0..1, text: "A".into() },
			Splice { range: 3..3, text: "+".into() },
			Splice { range: 5..6, text: String::new() },
		];
		assert_eq!(apply("abcdef", &splices), "Abc+de");
	}
}
