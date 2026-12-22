//! Diff fences (```` ```diff ````, ```` ```patch ````) read into file
//! sections of classed lines, for views to draw as diffs.
//!
//! A section starts at each `diff ` line, and at a `--- ` line right before
//! a `+++ ` one after a hunk. Before a section's first hunk, `diff `,
//! `index `, `--- `, `+++ `, `new file`, `deleted file`, `similarity` and
//! `rename` lines are its header. Then `@@ … @@` starts a hunk (its old and
//! new start lines read when written), `+` adds, `-` deletes, `\` notes,
//! and anything else is context (a leading space dropped). Lines before any
//! `@@` start a hunk of unknown lines.
//!
//! A section's path: the info string's second word (the first section's
//! only), else its `+++ ` path (`b/` stripped; for `/dev/null`, the `--- `
//! path, `a/` stripped), else the `b/` path of its `diff --git a/X b/Y`.

/// One file's part of a diff fence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffFile<'a> {
	/// The file's path, when the fence names it.
	pub path:   Option<&'a str>,
	/// Its header lines.
	pub header: Vec<&'a str>,
	/// Its hunks.
	pub hunks:  Vec<DiffHunk<'a>>,
}

/// One hunk of a [`DiffFile`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffHunk<'a> {
	/// Its `@@ … @@` line; `None` for lines before any.
	pub header:    Option<&'a str>,
	/// The old side's first line, when the header gives it.
	pub old_start: Option<u32>,
	/// The new side's first line, when the header gives it.
	pub new_start: Option<u32>,
	/// Its lines.
	pub lines:     Vec<DiffLine<'a>>,
}

/// One body line of a [`DiffHunk`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffLine<'a> {
	/// What it is.
	pub kind: DiffLineKind,
	/// Its text after the marker (a context line's leading space dropped).
	pub text: &'a str,
	/// Its old line number, when the hunk's start is known.
	pub old:  Option<u32>,
	/// Its new line number, when the hunk's start is known.
	pub new:  Option<u32>,
}

/// The class of a [`DiffLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffLineKind {
	/// On both sides.
	Context,
	/// Added (`+`).
	Add,
	/// Deleted (`-`).
	Del,
	/// A note (`\ No newline at end of file`).
	Note,
}

/// Whether `line` is a header line.
fn is_header(line: &str) -> bool {
	["diff ", "index ", "--- ", "+++ ", "new file", "deleted file", "similarity", "rename"]
		.iter()
		.any(|p| line.starts_with(p))
}

/// The path a `--- ` / `+++ ` line names (`prefix` stripped), its
/// timestamp after a tab dropped.
fn header_path<'a>(line: &'a str, marker: &str, prefix: &str) -> Option<&'a str> {
	let path = line.strip_prefix(marker)?.split('\t').next()?.trim_end();
	let path = path.strip_prefix(prefix).unwrap_or(path);
	(!path.is_empty()).then_some(path)
}

/// The path a section's header names.
fn section_path<'a>(header: &[&'a str]) -> Option<&'a str> {
	let plus = header.iter().find_map(|l| header_path(l, "+++ ", "b/"));
	match plus {
		Some("/dev/null") => header.iter().find_map(|l| header_path(l, "--- ", "a/")),
		Some(path) => Some(path),
		None => header.iter().find_map(|l| {
			let rest = l.strip_prefix("diff --git ")?;
			let at = rest.rfind(" b/")?;
			Some(&rest[at + 3..]).filter(|p| !p.is_empty())
		}),
	}
}

/// The `@@ -a,b +c,d @@` starts of hunk header `line`.
fn hunk_starts(line: &str) -> (Option<u32>, Option<u32>) {
	let inner = line
		.strip_prefix("@@")
		.and_then(|r| r.split_once("@@"))
		.map_or_default(|(inner, _)| inner);
	let start = |sign: char| {
		inner
			.split_whitespace()
			.find_map(|w| w.strip_prefix(sign))
			.and_then(|w| w.split(',').next())
			.and_then(|n| n.parse().ok())
	};
	(start('-'), start('+'))
}

/// The file sections of diff fence `text`; `path` is the info string's
/// second word. Empty when the text holds no hunk line and no added or
/// deleted line (a view draws the fence as code then).
pub fn diff_files<'a>(path: Option<&'a str>, text: &'a str) -> Vec<DiffFile<'a>> {
	let lines: Vec<&str> = text.lines().collect();
	let mut files: Vec<DiffFile<'a>> = Vec::new();
	let mut file = DiffFile::default();
	let (mut old, mut new) = (None::<u32>, None::<u32>);
	let mut changed = false;
	for (k, &line) in lines.iter().enumerate() {
		let in_hunk = !file.hunks.is_empty();
		let next_plus = lines.get(k + 1).is_some_and(|l| l.starts_with("+++ "));
		let starts_file =
			line.starts_with("diff ") || (in_hunk && line.starts_with("--- ") && next_plus);
		if starts_file && (in_hunk || !file.header.is_empty()) {
			files.push(std::mem::take(&mut file));
		}
		if starts_file || (!in_hunk && is_header(line)) {
			file.header.push(line);
			continue;
		}
		if line.starts_with("@@") {
			let (o, n) = hunk_starts(line);
			(old, new) = (o, n);
			changed = true;
			file.hunks.push(DiffHunk {
				header:    Some(line),
				old_start: o,
				new_start: n,
				lines:     Vec::new(),
			});
			continue;
		}
		if file.hunks.is_empty() {
			file.hunks.push(DiffHunk::default());
		}
		let (kind, body) = match line.as_bytes().first() {
			Some(b'+') => (DiffLineKind::Add, &line[1..]),
			Some(b'-') => (DiffLineKind::Del, &line[1..]),
			Some(b'\\') => (DiffLineKind::Note, &line[1..]),
			_ => (DiffLineKind::Context, line.strip_prefix(' ').unwrap_or(line)),
		};
		changed |= matches!(kind, DiffLineKind::Add | DiffLineKind::Del);
		let (o, n) = match kind {
			DiffLineKind::Context => (old, new),
			DiffLineKind::Add => (None, new),
			DiffLineKind::Del => (old, None),
			DiffLineKind::Note => (None, None),
		};
		if matches!(kind, DiffLineKind::Context | DiffLineKind::Del) {
			old = old.map(|n| n + 1);
		}
		if matches!(kind, DiffLineKind::Context | DiffLineKind::Add) {
			new = new.map(|n| n + 1);
		}
		let hunk = file.hunks.last_mut().expect("a hunk");
		hunk
			.lines
			.push(DiffLine { kind, text: body, old: o, new: n });
	}
	files.push(file);
	if !changed {
		return Vec::new();
	}
	files.retain(|f| !f.hunks.is_empty() || !f.header.is_empty());
	for (i, f) in files.iter_mut().enumerate() {
		f.path = path.filter(|_| i == 0).or_else(|| section_path(&f.header));
	}
	files
}

#[cfg(test)]
mod tests {
	use super::{DiffLineKind, diff_files};

	#[test]
	fn paths_take_the_info_string_then_plus_then_git() {
		let git = "diff --git a/old.rs b/new.rs\nindex 1..2\n--- a/old.rs\n+++ b/plus.rs\n@@ -1 +1 \
		           @@\n-a\n+b";
		assert_eq!(diff_files(Some("info.rs"), git)[0].path, Some("info.rs"));
		assert_eq!(diff_files(None, git)[0].path, Some("plus.rs"));
		let deleted = "--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-a";
		assert_eq!(diff_files(None, deleted)[0].path, Some("gone.rs"));
		let bare_git = "diff --git a/x/y.rs b/x/y.rs\n@@ -3 +3 @@\n-a\n+b";
		assert_eq!(diff_files(None, bare_git)[0].path, Some("x/y.rs"));
		assert_eq!(diff_files(None, "-a\n+b")[0].path, None);
	}

	#[test]
	fn sections_hunks_and_line_numbers() {
		let text = "--- a/a.rs\n+++ b/a.rs\n@@ -10,2 +10,3 @@ fn f\n ctx\n-old\n+new\n+more\n\\ No \
		            newline\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-x\n+y";
		let files = diff_files(None, text);
		assert_eq!(files.len(), 2);
		assert_eq!((files[0].path, files[1].path), (Some("a.rs"), Some("b.rs")));
		let hunk = &files[0].hunks[0];
		assert_eq!((hunk.old_start, hunk.new_start), (Some(10), Some(10)));
		let kinds: Vec<_> = hunk
			.lines
			.iter()
			.map(|l| (l.kind, l.text, l.old, l.new))
			.collect();
		assert_eq!(kinds, [
			(DiffLineKind::Context, "ctx", Some(10), Some(10)),
			(DiffLineKind::Del, "old", Some(11), None),
			(DiffLineKind::Add, "new", None, Some(11)),
			(DiffLineKind::Add, "more", None, Some(12)),
			(DiffLineKind::Note, " No newline", None, None),
		]);
	}

	#[test]
	fn no_hunk_header_is_one_hunk_of_unknown_lines() {
		let files = diff_files(None, " keep\n-gone\n+here");
		assert_eq!(files.len(), 1);
		assert_eq!(files[0].hunks.len(), 1);
		assert_eq!(files[0].hunks[0].header, None);
		assert!(
			files[0].hunks[0]
				.lines
				.iter()
				.all(|l| l.old.is_none() && l.new.is_none())
		);
		// Nothing added or deleted: not a diff.
		assert!(diff_files(None, "just text\nmore").is_empty());
	}
}
