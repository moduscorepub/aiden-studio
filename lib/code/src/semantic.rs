//! A language server's semantic tokens around the shown lines, laid over
//! the grammar's highlighting ([`aiden_highlight::overlay`]) and mapped
//! through edits until the host's next answer replaces them.

use std::ops::Range;

use aiden_highlight::{Run, Token};
use aiden_textbuf::{Bias, ChangeSet};

use crate::{CodeView, Document};

/// A view's semantic tokens: document byte ranges, in order, not
/// overlapping, each within one line.
#[derive(Debug, Default)]
pub(crate) struct SemanticTokens {
	list: Vec<(Token, Range<usize>)>,
}

impl SemanticTokens {
	/// Replaces the tokens (sorted; empty ones, ones past `len` and ones
	/// overlapping an earlier one dropped).
	fn set(&mut self, mut list: Vec<(Token, Range<usize>)>, len: usize) {
		list.retain(|(_, r)| r.start < r.end && r.end <= len);
		list.sort_unstable_by_key(|(_, r)| r.start);
		let mut end = 0;
		list.retain(|(_, r)| {
			let keep = r.start >= end;
			if keep {
				end = r.end;
			}
			keep
		});
		self.list = list;
	}

	/// Maps the tokens through an edit: one the edit changed inside is
	/// dropped (the grammar's color shows until the next answer), the rest
	/// follow it; text typed right before or after a token stays out of it.
	pub(crate) fn map(&mut self, changes: &ChangeSet) {
		let edits = changes.edits();
		let mut e = 0;
		let mut mapper = changes.mapper();
		self.list.retain_mut(|(_, r)| {
			while edits.get(e).is_some_and(|x| x.range.end <= r.start) {
				e += 1;
			}
			if edits.get(e).is_some_and(|x| x.range.start < r.end) {
				return false;
			}
			*r = mapper.map(r.start, Bias::After)..mapper.map(r.end, Bias::Before);
			true
		});
	}

	/// Drops every token.
	pub(crate) fn clear(&mut self) {
		self.list.clear();
	}

	/// The tokens on the line spanning document bytes `line`, as runs
	/// relative to its start.
	pub(crate) fn line(&self, line: Range<usize>) -> impl Iterator<Item = Run> + '_ {
		let (start, end) = (line.start, line.end);
		let from = self.list.partition_point(|(_, r)| r.start < start);
		self.list[from..]
			.iter()
			.take_while(move |(_, r)| r.start < end)
			.map(move |(t, r)| (*t, (r.start - start) as u32..(r.end.min(end) - start) as u32))
	}
}

impl CodeView {
	/// Replaces the language server's semantic tokens the view lays over the
	/// grammar's highlighting (document byte ranges of the text shown; empty
	/// clears them).
	pub fn set_semantic_tokens(
		&mut self,
		ui: &mut aiden_ui::Document,
		doc: &Document,
		list: Vec<(Token, Range<usize>)>,
	) {
		self.catch_up(doc);
		if list.is_empty() && self.semantic.list.is_empty() {
			return;
		}
		self.semantic.set(list, doc.text.len());
		let mut frame = self.rows.frame.borrow_mut();
		for row in &mut frame.rows {
			if row.ghost.is_none() {
				row.line = usize::MAX;
			}
		}
		// The pinned scope lines refill at this version too.
		frame.sticky_version = u64::MAX;
		drop(frame);
		self.layout(ui, doc);
	}

	/// Whether the view lays any semantic tokens over its highlighting.
	#[must_use]
	pub fn has_semantic_tokens(&self) -> bool {
		!self.semantic.list.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn tokens(list: &[(Token, Range<usize>)]) -> SemanticTokens {
		let mut t = SemanticTokens::default();
		t.set(list.to_vec(), 100);
		t
	}

	#[test]
	fn edits_shift_the_tokens_after_them_and_drop_the_ones_they_change() {
		use Token::{Function, Property, Type};
		// `let x: Foo = bar.baz();` with `Foo`, `bar` and `baz` marked.
		let mut t = tokens(&[(Function, 17..20), (Type, 7..10), (Property, 13..16)]);
		// Typing right before `Foo` leaves it whole, after it too.
		t.map(&ChangeSet::insert(23, 7, "&"));
		t.map(&ChangeSet::insert(24, 11, "s"));
		assert_eq!(t.list, [(Type, 8..11), (Property, 15..18), (Function, 19..22)]);
		// Typing inside `bar` drops it until the server answers again.
		t.map(&ChangeSet::insert(25, 16, "e"));
		assert_eq!(t.list, [(Type, 8..11), (Function, 20..23)]);
		// Deleting over a token drops it too.
		t.map(&ChangeSet::delete(26, 9..12));
		assert_eq!(t.list, [(Function, 17..20)]);
	}

	#[test]
	fn a_line_reads_its_tokens_relative_to_its_start() {
		let t = tokens(&[(Token::Type, 2..4), (Token::Function, 12..15), (Token::Macro, 20..22)]);
		let runs: Vec<Run> = t.line(10..18).collect();
		assert_eq!(runs, [(Token::Function, 2..5)]);
		// Overlapping answers keep the first token.
		let t = tokens(&[(Token::Type, 2..6), (Token::Function, 4..8)]);
		assert_eq!(t.list, [(Token::Type, 2..6)]);
	}
}
