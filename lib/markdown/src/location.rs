//! File locations written in text (`src/foo.ts:42`), which views draw as
//! chips opening the file at the line.
//!
//! LOCATION := PATH `:` LINE, then optionally `:` COL or `-` / `–` ENDLINE
//! (numbers of 1–7 digits, LINE ≥ 1). PATH is an optional `/`, `~/` or
//! repeated `./` / `../` prefix, then segments of `[A-Za-z0-9_.@+-]` joined
//! by `/`; it holds a `/`, or its last segment carries an extension (a `.`
//! after the segment's first character, then 1–12 of `[A-Za-z][A-Za-z0-9]*`).
//! So `foo.ts:42`, `src/foo.ts:42-50` and `./a/b.rs:3:7` are locations;
//! `Makefile:3`, `localhost:8080` and `0.0.0.0:3000` are not.
//!
//! A whole code span may be one; in text, one stands between a left
//! boundary (the start, whitespace, `(`, `[`, `"`, `'`) and a right one (the
//! end, whitespace, `)`, `]`, `"`, `'`, `,`, `.`, `;`, `:`, `!`, `?`), the
//! punctuation outside it.

use std::{borrow::Cow, fmt::Write as _, ops::Range};

use crate::is_artifact_path;

/// A file location: byte ranges of the text it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
	/// The path.
	pub path: Range<usize>,
	/// The line (1-based).
	pub line: u32,
	/// The column on that line (1-based).
	pub col:  Option<u32>,
	/// A range's last line.
	pub end:  Option<u32>,
}

impl Location {
	/// The in-app link to it, read from `text`: the path and its position
	/// as a fragment, `#L12`, `#L12C4` or `#L10-L20`, which hosts open at
	/// that line (a path holds no `%` or `#` to escape).
	pub fn href(&self, text: &str) -> String {
		let mut href = text[self.path.clone()].to_owned();
		let _ = write!(href, "#L{}", self.line);
		if let Some(col) = self.col {
			let _ = write!(href, "C{col}");
		} else if let Some(end) = self.end {
			let _ = write!(href, "-L{end}");
		}
		href
	}
}

/// `s` as a whole, when it is a location.
pub fn location(s: &str) -> Option<Location> {
	read(s, 0, |end| end == s.len())
}

/// Where in-app text `s` (a code span's or a link's) opens: a workspace
/// artifact path as written, a location as its [`Location::href`].
pub fn in_app_target(s: &str) -> Option<Cow<'_, str>> {
	if is_artifact_path(s) {
		return Some(Cow::Borrowed(s));
	}
	location(s).map(|loc| Cow::Owned(loc.href(s)))
}

/// The location starting at byte `at` of text `s` between a left and a
/// right boundary, with its end.
pub(crate) fn bare(s: &str, at: usize) -> Option<(Location, usize)> {
	let left = s[..at]
		.chars()
		.next_back()
		.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\''));
	if !left {
		return None;
	}
	let mut found = 0;
	let loc = read(s, at, |end| {
		let right = s[end..].chars().next().is_none_or(|c| {
			c.is_whitespace()
				|| matches!(c, ')' | ']' | '"' | '\'' | ',' | '.' | ';' | ':' | '!' | '?')
		});
		if right {
			found = end;
		}
		right
	})?;
	Some((loc, found))
}

/// Whether `b` may be in a path segment.
const fn is_path_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'@' | b'+' | b'-')
}

/// The digits (1–7) at `at` of `b` and their value.
fn number(b: &[u8], at: usize) -> Option<(u32, usize)> {
	let n = b[at.min(b.len())..]
		.iter()
		.take_while(|c| c.is_ascii_digit())
		.count();
	if !(1..=7).contains(&n) {
		return None;
	}
	let value = std::str::from_utf8(&b[at..at + n]).ok()?.parse().ok()?;
	Some((value, at + n))
}

/// The location at `at` of `s` whose end `ends` accepts, trying the longest
/// form first (with a column or range, then without).
fn read(s: &str, at: usize, mut ends: impl FnMut(usize) -> bool) -> Option<Location> {
	let b = s.as_bytes();
	let mut i = at;
	let mut slash = false;
	if b.get(i) == Some(&b'/') {
		i += 1;
		slash = true;
	} else if b[i..].starts_with(b"~/") {
		i += 2;
		slash = true;
	} else {
		while b[i..].starts_with(b"./") || b[i..].starts_with(b"../") {
			i += if b[i] == b'.' && b.get(i + 1) == Some(&b'.') {
				3
			} else {
				2
			};
			slash = true;
		}
	}
	// Segments joined by `/`.
	let mut segment;
	loop {
		segment = i;
		while b.get(i).is_some_and(|&c| is_path_byte(c)) {
			i += 1;
		}
		if i == segment {
			return None;
		}
		if b.get(i) == Some(&b'/') && b.get(i + 1).is_some_and(|&c| is_path_byte(c)) {
			i += 1;
			slash = true;
		} else {
			break;
		}
	}
	let name = &s[segment..i];
	let extension = name.rfind('.').filter(|&dot| dot > 0).is_some_and(|dot| {
		let ext = name[dot + 1..].as_bytes();
		(1..=12).contains(&ext.len())
			&& ext[0].is_ascii_alphabetic()
			&& ext.iter().all(u8::is_ascii_alphanumeric)
	});
	if !(slash || extension) {
		return None;
	}
	let path = at..i;
	if b.get(i) != Some(&b':') {
		return None;
	}
	let (line, after_line) = number(b, i + 1).filter(|&(line, _)| line >= 1)?;
	// A column, or a range's last line.
	let col = (b.get(after_line) == Some(&b':'))
		.then(|| number(b, after_line + 1))
		.flatten();
	let dash = if b.get(after_line) == Some(&b'-') {
		Some(1)
	} else if s[after_line..].starts_with('–') {
		Some('–'.len_utf8())
	} else {
		None
	};
	let end = dash.and_then(|len| number(b, after_line + len));
	if let Some((col, e)) = col
		&& ends(e)
	{
		return Some(Location { path, line, col: Some(col), end: None });
	}
	if let Some((last, e)) = end
		&& ends(e)
	{
		return Some(Location { path, line, col: None, end: Some(last) });
	}
	ends(after_line).then_some(Location { path, line, col: None, end: None })
}

#[cfg(test)]
mod tests {
	use super::{bare, in_app_target, location};

	#[test]
	fn whole_locations() {
		for yes in [
			"foo.ts:42",
			"src/foo.ts:42-50",
			"./a/b.rs:3:7",
			"../../x/y.py:1",
			"~/n.md:9",
			"/abs/Makefile:3",
			"a-b.c@2.rs:7–9",
			"src/Makefile:3",
		] {
			assert!(location(yes).is_some(), "{yes}");
		}
		for no in [
			"Makefile:3",
			"localhost:8080",
			"0.0.0.0:3000",
			"foo.ts:0",
			"foo.ts:12345678",
			"foo.ts:",
			"foo.ts",
			"src/:3",
			"a.1x:3",
			"a.toolongextension1:3",
			".bashrc:3",
			"foo.ts:4x",
		] {
			assert!(location(no).is_none(), "{no}");
		}
		let loc = location("./a/b.rs:3:7").expect("location");
		assert_eq!((loc.line, loc.col, loc.end), (3, Some(7), None));
		let range = location("src/foo.ts:42–50").expect("range");
		assert_eq!((range.line, range.end), (42, Some(50)));
	}

	#[test]
	fn hrefs_carry_the_position() {
		assert_eq!(in_app_target("src/a.rs:3:7").as_deref(), Some("src/a.rs#L3C7"));
		assert_eq!(in_app_target("src/foo.ts:42-50").as_deref(), Some("src/foo.ts#L42-L50"));
		assert_eq!(in_app_target("docs/a.md").as_deref(), Some("docs/a.md"));
		assert_eq!(in_app_target("Makefile:3"), None);
	}

	#[test]
	fn bare_locations_need_boundaries() {
		let s = "see (src/a.rs:3), x=b.rs:4 and c.rs:5:text.";
		let (loc, end) = bare(s, 5).expect("after (");
		assert_eq!((&s[loc.path.clone()], end), ("src/a.rs", 15));
		assert!(bare(s, 20).is_none(), "after =");
		// `path:line:text` keeps to the line, the `:` after it outside.
		let at = s.find("c.rs").expect("c.rs");
		let (loc, end) = bare(s, at).expect("grep form");
		assert_eq!((loc.line, loc.col, &s[at..end]), (5, None, "c.rs:5"));
	}
}
