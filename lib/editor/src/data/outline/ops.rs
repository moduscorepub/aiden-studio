//! Edits described by paths ([`Step`]), answered with splices ([`run`]).
//!
//! A path resolves against the tree the step applies to. Several steps (a
//! pasted object's members) run one after another on the text and come back as
//! one splice, so they undo as one.

use std::ops::Range;

use serde_json::Value as Json;
use aiden_data::{EditError, New, Op, Seg, Splice, Tree};

use super::model::Typed;

/// A value a step writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
	/// A typed scalar or literal.
	Typed(Typed),
	/// An empty map.
	Map,
	/// An empty list.
	List,
	/// A whole value.
	Json(Json),
}

impl Val {
	/// The edit value.
	fn as_new(&self) -> New<'_> {
		match self {
			Self::Typed(t) => t.as_new(),
			Self::Map => New::Map,
			Self::List => New::List,
			Self::Json(j) => New::Json(j),
		}
	}
}

/// One edit, by path.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
	/// Replace the value at `at`.
	Set {
		/// Where.
		at:    Vec<Seg>,
		/// The new value.
		value: Val,
	},
	/// Rename the member at `at`.
	Rename {
		/// Where.
		at:  Vec<Seg>,
		/// The new key.
		key: String,
	},
	/// Insert a child of `parent` at `index`.
	Insert {
		/// The container.
		parent: Vec<Seg>,
		/// Where among its children.
		index:  usize,
		/// Its key (maps).
		key:    Option<String>,
		/// Its value.
		value:  Val,
	},
	/// Remove the entry at `at`.
	Remove {
		/// Where.
		at: Vec<Seg>,
	},
	/// Move the entry at `at` to `index` (an insertion point among its
	/// parent's children before the move).
	Move {
		/// Where.
		at:    Vec<Seg>,
		/// Where to.
		index: usize,
	},
	/// Set or remove the comment above the entry at `at`.
	Comment {
		/// Where.
		at:   Vec<Seg>,
		/// The comment (`None`: remove it).
		text: Option<String>,
	},
}

/// The splices that carry out `steps` on `text` (parsed into `tree`).
///
/// # Errors
///
/// The first step's [`EditError`]; [`EditError::Missing`] for a path the
/// tree lacks.
pub fn run(tree: &Tree, text: &str, steps: &[Step]) -> Result<Vec<Splice>, EditError> {
	match steps {
		[] => Ok(Vec::new()),
		[one] => one_step(tree, text, one),
		_ => {
			let mut cur = text.to_owned();
			let mut parsed: Option<Tree> = None;
			for s in steps {
				let splices = one_step(parsed.as_ref().unwrap_or(tree), &cur, s)?;
				cur = aiden_data::apply(&cur, &splices);
				let next = aiden_data::parse(tree.format, &cur);
				if !next.errors.is_empty() {
					return Err(EditError::Broken);
				}
				parsed = Some(next);
			}
			Ok(diff(text, &cur).into_iter().collect())
		},
	}
}

/// The splices of one step.
fn one_step(tree: &Tree, text: &str, step: &Step) -> Result<Vec<Splice>, EditError> {
	let find = |path: &[Seg]| tree.find(path).ok_or(EditError::Missing);
	match step {
		Step::Set { at, value } => {
			aiden_data::edit(tree, text, &Op::Set { node: find(at)?, value: value.as_new() })
		},
		Step::Rename { at, key } => {
			aiden_data::edit(tree, text, &Op::Rename { node: find(at)?, key })
		},
		Step::Insert { parent, index, key, value } => aiden_data::edit(tree, text, &Op::Insert {
			parent: find(parent)?,
			index:  *index,
			key:    key.as_deref(),
			value:  value.as_new(),
		}),
		Step::Remove { at } => aiden_data::edit(tree, text, &Op::Remove { node: find(at)? }),
		Step::Move { at, index } => {
			aiden_data::edit(tree, text, &Op::Move { node: find(at)?, index: *index })
		},
		Step::Comment { at, text: comment } => {
			aiden_data::edit(tree, text, &Op::Comment { node: find(at)?, text: comment.as_deref() })
		},
	}
}

/// The one splice turning `a` into `b` (their common ends kept); `None`
/// when they are equal.
pub fn diff(a: &str, b: &str) -> Option<Splice> {
	if a == b {
		return None;
	}
	let mut pre = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
	while !a.is_char_boundary(pre) || !b.is_char_boundary(pre) {
		pre -= 1;
	}
	let max = a.len().min(b.len()) - pre;
	let mut suf = a
		.bytes()
		.rev()
		.zip(b.bytes().rev())
		.take(max)
		.take_while(|(x, y)| x == y)
		.count();
	while !a.is_char_boundary(a.len() - suf) || !b.is_char_boundary(b.len() - suf) {
		suf -= 1;
	}
	let range: Range<usize> = pre..a.len() - suf;
	Some(Splice { range, text: b[pre..b.len() - suf].to_owned() })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn diff_keeps_common_ends() {
		let s = diff("a = 1\nb = 2\n", "a = 1\nc = 3\nb = 2\n").expect("differs");
		assert_eq!(
			aiden_data::apply("a = 1\nb = 2\n", std::slice::from_ref(&s)),
			"a = 1\nc = 3\nb = 2\n"
		);
		assert!(s.range.is_empty());
		assert_eq!(diff("x", "x"), None);
		let s = diff("é1é", "é2é").expect("differs");
		assert_eq!((s.range, s.text.as_str()), (2..3, "2"));
		let s = diff("aé", "aè").expect("differs");
		assert_eq!(aiden_data::apply("aé", std::slice::from_ref(&s)), "aè");
	}
}
