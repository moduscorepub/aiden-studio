//! [`Whitespace::IgnoreFormatting`](crate::model::Whitespace) demotes
//! whitespace-only and import-only change blocks to context.
//!
//! An exact diff's blocks that only reflow whitespace (indentation, line
//! splits and joins, blank lines) or only touch import statements are
//! demoted, and hunks left without changes disappear.

use std::sync::LazyLock;

use regex::Regex;

use crate::model::{DiffDoc, DiffRow, RowKind};

/// Import-statement recognition for one language.
struct Imports {
	/// A line that begins an import statement.
	starter:      Regex,
	/// An inner or closing line of a multi-line import block.
	continuation: Regex,
	/// A self-contained import line that may be dropped before comparing a
	/// mixed block as a pure reflow.
	removable:    Regex,
}

/// Compiles a pattern known to be valid.
fn re(pattern: &str) -> Regex {
	Regex::new(pattern).expect("valid import pattern")
}

/// TypeScript / JavaScript.
static TS: LazyLock<Imports> = LazyLock::new(|| Imports {
	starter:      re(
		r#"^import\b|^export\s+(?:type\s+)?(?:\*(?:\s+as\s+[\w$]+)?|\{[^}]*\})\s*from\s*["']"#,
	),
	continuation: re(
		r#"^(?:type\s+)?[\w$]+(?:\s+as\s+[\w$]+)?\s*,?$|^\}\s*from\s*["'][^"']*["'](?:\s*with\s*\{[^}]*\})?\s*;?$"#,
	),
	removable:    re(
		r#"^import\b[^"']*["'][^"']*["'][^"']*$|^export\s+(?:type\s+)?(?:\*(?:\s+as\s+[\w$]+)?|\{[^}]*\})\s*from\s*["'][^"']*["']\s*;?$|^\}\s*from\s*["'][^"']*["'](?:\s*with\s*\{[^}]*\})?\s*;?$"#,
	),
});

/// Rust.
static RUST: LazyLock<Imports> = LazyLock::new(|| Imports {
	starter:      re(r"^(?:pub(?:\([^)]*\))?\s+)?use\b|^extern\s+crate\b"),
	continuation: re(r"^[\w:*{},\s]+;?$"),
	removable:    re(r"^(?:pub(?:\([^)]*\))?\s+)?use\b[^;]*;$|^extern\s+crate\s+[^;]+;$"),
});

/// Go.
static GO: LazyLock<Imports> = LazyLock::new(|| Imports {
	starter:      re(r"^import\b"),
	continuation: re(r#"^(?:[\w.]+\s+)?"[^"]+"\s*,?$|^[()]$"#),
	removable:    re(r#"^import\b.*$|^(?:[\w.]+\s+)?"[^"]+"$|^\)$"#),
});

/// The import rules for `path`'s extension.
fn imports_for(path: &str) -> Option<&'static Imports> {
	let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
	match ext.as_str() {
		"ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(&TS),
		"rs" => Some(&RUST),
		"go" => Some(&GO),
		_ => None,
	}
}

/// The lines concatenated without any whitespace, skipping lines that
/// `removable` matches (trimmed).
fn squash(lines: &[&str], removable: Option<&Regex>) -> String {
	lines
		.iter()
		.filter(|line| !removable.is_some_and(|r| r.is_match(line.trim())))
		.flat_map(|line| line.chars().filter(|c| !c.is_whitespace()))
		.collect()
}

/// Whether a change block (`old` removed lines, `new` added lines) is only
/// formatting or import churn for a file at `path`.
pub fn is_noise(old: &[&str], new: &[&str], path: &str) -> bool {
	if squash(old, None) == squash(new, None) {
		return true;
	}
	let Some(rules) = imports_for(path) else {
		return false;
	};
	let mut saw_import = false;
	let mut importish = |lines: &[&str]| {
		lines
			.iter()
			.map(|l| l.trim())
			.filter(|l| !l.is_empty())
			.all(|line| {
				if rules.starter.is_match(line) {
					saw_import = true;
					true
				} else {
					rules.continuation.is_match(line)
				}
			})
	};
	let (old_ok, new_ok) = (importish(old), importish(new));
	if old_ok && new_ok && saw_import {
		return true;
	}
	// Mixed block: whole-line imports dropped, the rest must be a reflow.
	squash(old, Some(&rules.removable)) == squash(new, Some(&rules.removable))
}

/// Demotes noise blocks of `doc` to context, drops hunks left without
/// changes and recounts additions and deletions.
pub fn demote(doc: &mut DiffDoc) {
	let path = doc.request.path.clone();
	let rows = &mut doc.rows;
	let mut i = 0;
	while i < rows.len() {
		if !is_change(rows[i].kind) {
			i += 1;
			continue;
		}
		let end = rows[i..]
			.iter()
			.position(|r| !is_change(r.kind))
			.map_or(rows.len(), |n| i + n);
		let block = &rows[i..end];
		let old: Vec<&str> = block
			.iter()
			.filter_map(|r| r.old.as_ref().map(|l| l.text.as_str()))
			.collect();
		let new: Vec<&str> = block
			.iter()
			.filter_map(|r| r.new.as_ref().map(|l| l.text.as_str()))
			.collect();
		if is_noise(&old, &new, &path) {
			for row in &mut rows[i..end] {
				row.kind = RowKind::Context;
				for line in [&mut row.old, &mut row.new].into_iter().flatten() {
					line.mark = None;
				}
			}
		}
		i = end;
	}

	// Drop hunks whose rows are all context now, re-indexing the rest.
	let mut kept_rows: Vec<DiffRow> = Vec::with_capacity(rows.len());
	let mut kept_hunks = Vec::with_capacity(doc.hunks.len());
	let starts: Vec<usize> = doc.hunks.iter().map(|h| h.row).collect();
	for (n, hunk) in doc.hunks.drain(..).enumerate() {
		let end = starts.get(n + 1).copied().unwrap_or(rows.len());
		let body = &rows[hunk.row..end];
		if body.iter().any(|r| is_change(r.kind)) {
			let mut hunk = hunk;
			hunk.row = kept_rows.len();
			kept_rows.extend_from_slice(body);
			kept_hunks.push(hunk);
		}
	}
	doc.rows = kept_rows;
	doc.hunks = kept_hunks;
	let count = |pick: fn(&DiffRow) -> bool| {
		u32::try_from(doc.rows.iter().filter(|r| pick(r)).count()).unwrap_or(u32::MAX)
	};
	doc.adds = count(|r| matches!(r.kind, RowKind::Changed | RowKind::Added) && r.new.is_some());
	doc.dels = count(|r| matches!(r.kind, RowKind::Changed | RowKind::Deleted) && r.old.is_some());
}

/// Whether a row kind is a change.
const fn is_change(kind: RowKind) -> bool {
	matches!(kind, RowKind::Changed | RowKind::Added | RowKind::Deleted)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reflows_are_noise() {
		// Re-indentation, a split call and a removed blank line.
		assert!(is_noise(&["  foo(a, b);", ""], &["foo(", "    a,", "    b);"], "x.c"));
		assert!(!is_noise(&["foo(a, b);"], &["foo(a, c);"], "x.c"));
	}

	#[test]
	fn import_only_blocks_are_noise_per_language() {
		assert!(is_noise(&["use std::fs;"], &["use std::{fs, io};"], "lib.rs"));
		assert!(is_noise(
			&["import { a } from \"x\";"],
			&["import {", "  a,", "  b,", "} from \"x\";"],
			"m.ts"
		));
		assert!(is_noise(
			&["import \"fmt\""],
			&["import (", "\t\"fmt\"", "\t\"os\"", ")"],
			"main.go"
		));
		// Not recognized for other languages, and a real change stays.
		assert!(!is_noise(&["use std::fs;"], &["use std::{fs, io};"], "notes.txt"));
		assert!(!is_noise(&["use std::fs;"], &["use std::fs;", "fn main() {}"], "lib.rs"));
		// Mixed: an import added beside a pure reflow.
		assert!(is_noise(&["let x = f(1,2);"], &["use a::b;", "let x = f(1, 2);"], "lib.rs"));
	}
}
