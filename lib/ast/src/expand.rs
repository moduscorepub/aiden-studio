//! AST-aware smart expand / shrink selection.
//!
//! Computes the strictly increasing chain of syntax node byte ranges enclosing
//! a caret or selection, inserting helpful intermediate steps for string
//! literal contents (without quotes) and delimited block contents (inside
//! `{}`, `()`, `[]`) so expansion steps naturally from identifier → expression
//! → argument → call → statement → block → function → file.

#[cfg(native)]
use std::ops::Range;

#[cfg(native)]
use crate::text::SourceText;

/// Returns the strictly increasing chain of enclosing AST byte ranges starting
/// above `range` up to the root of `tree`.
#[cfg(native)]
pub fn expand_chain(
	tree: &tree_sitter::Tree,
	text: &impl SourceText,
	range: Range<usize>,
) -> Vec<Range<usize>> {
	let len = text.len_bytes();
	let start = range.start.min(len);
	let end = range.end.min(len).max(start);
	let current = start..end;

	let root = tree.root_node();
	// For a collapsed caret, probe the byte just at `start` (and fallback to
	// `start - 1` when sitting at the right edge of an identifier/token).
	let mut node = if start == end {
		let at = root.descendant_for_byte_range(start, start);
		if start > 0
			&& at.is_some_and(|n| {
				!n.is_named() || n.start_byte() == n.end_byte() || is_whitespace_or_delim(n, text)
			}) {
			root.descendant_for_byte_range(start - 1, start - 1).or(at)
		} else {
			at
		}
	} else {
		root.descendant_for_byte_range(start, end)
	};

	let mut chain: Vec<Range<usize>> = Vec::new();
	let mut push_if_larger = |candidate: Range<usize>| {
		if candidate.start <= current.start
			&& current.end <= candidate.end
			&& candidate != current
			&& chain.last() != Some(&candidate)
			&& chain
				.last()
				.is_none_or(|prev| candidate.start <= prev.start && prev.end <= candidate.end)
		{
			chain.push(candidate);
		}
	};

	while let Some(n) = node {
		let full = n.start_byte()..n.end_byte();
		// Before expanding to a full delimited node (string literal or
		// bracketed/braced list/block), offer its inner content span if that
		// strictly encloses `current`.
		if let Some(inner) = inner_content_range(n, text) {
			push_if_larger(inner);
		}
		push_if_larger(full);
		node = n.parent();
	}

	if len > 0 {
		push_if_larger(0..len);
	}

	chain
}

/// Returns the next strictly larger AST selection range enclosing `range`, or
/// `None` if `range` already covers the entire syntax tree.
#[cfg(native)]
pub fn expand_selection(
	tree: &tree_sitter::Tree,
	text: &impl SourceText,
	range: Range<usize>,
) -> Option<Range<usize>> {
	expand_chain(tree, text, range).into_iter().next()
}

#[cfg(native)]
fn is_whitespace_or_delim(node: tree_sitter::Node<'_>, text: &impl SourceText) -> bool {
	let s = text.slice(node.start_byte()..node.end_byte());
	s.chars()
		.all(|c| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'))
}

#[cfg(native)]
fn inner_content_range(
	node: tree_sitter::Node<'_>,
	text: &impl SourceText,
) -> Option<Range<usize>> {
	let start = node.start_byte();
	let end = node.end_byte();
	if end <= start + 2 {
		return None;
	}
	let kind = node.kind();
	let slice = text.slice(start..end);
	let bytes = slice.as_bytes();
	let first = *bytes.first()?;
	let last = *bytes.last()?;

	// String literals: strip matching quotes.
	if kind.contains("string") || kind.contains("template") {
		if matches!((first, last), (b'"', b'"') | (b'\'', b'\'') | (b'`', b'`')) {
			return Some((start + 1)..(end - 1));
		}
		return None;
	}

	// Bracketed/braced containers: strip opening/closing delimiter if it has
	// meaningful content inside.
	let paired = matches!((first, last), (b'{', b'}') | (b'(', b')') | (b'[', b']'));
	if paired {
		let inner = (start + 1)..(end - 1);
		if inner.start < inner.end {
			return Some(inner);
		}
	}
	None
}
