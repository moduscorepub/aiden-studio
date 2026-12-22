//! Tags closing as they're typed, in the languages that write them
//! ([`Tags`]: HTML, Markdown, XML, JSX).
//!
//! The `>` that finishes an opening tag adds its closing tag after the
//! caret, unless the tag closes itself (`/>`), is a void element (HTML's
//! `<br>`), or is already closed (closing tags of its name after it, at its
//! level and before one of another name ends the enclosing element, number
//! at least the elements of that name it opens and directly sits in). As
//! VS Code's HTML: `/` typed right after `<` completes the closing tag of
//! the innermost element still open; when that closing tag already follows
//! the caret (the one `>` added), it is typed over instead.
//!
//! No grammar is involved: the scans read the text [`super::BRACKET_SCAN`]
//! bytes each way, skip comments and declarations, let quoted attribute
//! values (and JSX's `{…}`) hold `>`, and in Markdown skip code spans and
//! fenced code, where nothing closes.

use std::ops::Range;

use aiden_highlight::Tags;
use aiden_textbuf::Rope;

/// The keywords a JSX element may follow (`return <div>`), where a `<`
/// after another word compares or starts type arguments.
const JSX_AFTER: &[&str] =
	&["return", "yield", "await", "case", "default", "else", "do", "in", "of", "void", "throw"];

/// The `<`s the typed `>` may finish a tag from, nearest first.
const CANDIDATES: usize = 16;

/// The longest tag the scans read, in bytes: a `<` with an unclosed quote
/// after it opens nothing.
const TAG_MAX: usize = 2048;

/// How far before its window Markdown is read for the fences open there.
const FENCE_SCAN: usize = 1 << 20;

/// What typing a character adds at a caret ([`typed`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Completion {
	/// `</name>` after the caret, for the `>` finishing `<name …`.
	After(String),
	/// `name>` before the caret, for the `/` after `<`.
	Before(String),
	/// For the `/` after `<` with the element's closing tag right after the
	/// caret: that many bytes of it, typed over (the `<` goes, the caret
	/// moves past them).
	Over(usize),
}

/// What typing `c` at caret `at` adds besides `c`, in a language with tags
/// `tags`, reading `limit` bytes each way.
pub fn typed(text: &Rope, at: usize, c: char, tags: Tags, limit: usize) -> Option<Completion> {
	if !matches!(c, '>' | '/') {
		return None;
	}
	let start = text.floor_char(at.saturating_sub(limit));
	let end = text.floor_char((at + limit).min(text.len()));
	let (s, tags) = if tags == Tags::Markdown {
		(markdown_prose(text, start..end, at)?, Tags::Html)
	} else {
		(text.text(start..end).into_owned(), tags)
	};
	let (before, after) = s.split_at(at - start);
	if c == '>' {
		close(before, after, tags).map(Completion::After)
	} else {
		complete(before, after, tags)
	}
}

/// The closing tag the `>` typed after `before` adds: `</name>` when it
/// finishes an opening tag that `after` does not close.
fn close(before: &str, after: &str, tags: Tags) -> Option<String> {
	let mut s = String::with_capacity(before.len() + 1);
	s.push_str(before);
	s.push('>');
	let end = s.len();
	let tag = s
		.match_indices('<')
		.rev()
		.take(CANDIDATES)
		.take_while(|&(lt, _)| end - lt <= TAG_MAX)
		.find_map(|(lt, _)| parse(&s, lt, tags).filter(|t| t.end == end))?;
	if tag.kind != TagKind::Open {
		return None;
	}
	let same = |a: &str, b: &str| same_name(a, b, tags);
	let open = open_elements(kinds(&s[..tag.start], tags), same);
	needs_closing(&open, tag.name, kinds(after, tags), same).then(|| format!("</{}>", tag.name))
}

/// The rest of the closing tag the `/` typed after `before` (ending in `<`)
/// starts, for the innermost element open there: `name>`, or its closing
/// tag right after the caret typed over. `None` when `after` closes it
/// further on or goes on with a name (`<|div` becoming `</div`).
fn complete(before: &str, after: &str, tags: Tags) -> Option<Completion> {
	let lt = before
		.len()
		.checked_sub(1)
		.filter(|&i| before.as_bytes()[i] == b'<')?;
	if !opens(before, lt, tags) || after.bytes().next().is_some_and(|c| is_name(c, tags)) {
		return None;
	}
	let same = |a: &str, b: &str| same_name(a, b, tags);
	let open = open_elements(kinds(&before[..lt], tags), same);
	let (name, outer) = open.split_last()?;
	if let Some(tag) = scan(after, tags).next()
		&& tag.start == 0
		&& tag.kind == TagKind::Close
		&& same(tag.name, name)
	{
		return Some(Completion::Over(tag.end));
	}
	needs_closing(outer, name, kinds(after, tags), same)
		.then(|| Completion::Before(format!("{name}>")))
}

/// The kinds and names of the tags of `s` ([`scan`]).
fn kinds(s: &str, tags: Tags) -> impl Iterator<Item = (TagKind, &str)> {
	scan(s, tags).map(|t| (t.kind, t.name))
}

/// A tag the scans read.
#[derive(Clone, Copy, Debug)]
struct Tag<'s> {
	/// Its `<`.
	start: usize,
	/// Past its `>`.
	end:   usize,
	/// Its name (empty: a JSX fragment).
	name:  &'s str,
	/// What it does.
	kind:  TagKind,
}

/// The tags of `s` in order, past comments, declarations and processing
/// instructions.
fn scan(s: &str, tags: Tags) -> impl Iterator<Item = Tag<'_>> {
	let mut at = 0;
	std::iter::from_fn(move || {
		loop {
			let lt = at + s.get(at..)?.find('<')?;
			let rest = &s[lt..];
			if rest.starts_with("<!--") {
				at = rest.find("-->").map_or(s.len(), |e| lt + e + 3);
			} else if rest.starts_with("<!") || rest.starts_with("<?") {
				at = rest.find('>').map_or(s.len(), |e| lt + e + 1);
			} else if let Some(tag) = parse(s, lt, tags) {
				at = tag.end;
				return Some(tag);
			} else {
				at = lt + 1;
			}
		}
	})
}

/// The tag starting at the `<` at `s[lt]`: `<` or `</`, a name, then
/// attributes up to the first `>` outside quotes (and JSX's braces), within
/// [`TAG_MAX`] bytes.
fn parse(s: &str, lt: usize, tags: Tags) -> Option<Tag<'_>> {
	if !opens(s, lt, tags) {
		return None;
	}
	let b = &s.as_bytes()[..s.len().min(lt + TAG_MAX)];
	let closing = b.get(lt + 1) == Some(&b'/');
	let start = lt + 1 + usize::from(closing);
	let len = b[start..].iter().take_while(|&&c| is_name(c, tags)).count();
	let first_ok = b
		.get(start)
		.is_some_and(|&c| c.is_ascii_alphabetic() || (!html(tags) && matches!(c, b'_' | b'$')));
	let fragment = len == 0 && tags == Tags::Jsx && b.get(start) == Some(&b'>');
	if !first_ok && !fragment {
		return None;
	}
	let name = &s[start..start + len];
	let mut i = start + len;
	// JSX type arguments: `<Component<T> …>`.
	if tags == Tags::Jsx && !closing && b.get(i) == Some(&b'<') {
		let mut depth = 0usize;
		while let Some(&c) = b.get(i) {
			i += 1;
			match c {
				b'<' => depth += 1,
				b'>' if depth == 1 => break,
				b'>' => depth -= 1,
				_ => {},
			}
		}
	}
	match b.get(i) {
		Some(c) if c.is_ascii_whitespace() || matches!(c, b'>' | b'/') => {},
		_ => return None,
	}
	let (mut quote, mut braces) = (None, 0usize);
	while let Some(&c) = b.get(i) {
		match (quote, c) {
			(Some(q), _) if c == q => quote = None,
			(Some(_), _) => {},
			(None, b'"' | b'\'') => quote = Some(c),
			(None, b'{') if tags == Tags::Jsx => braces += 1,
			(None, b'}') if braces > 0 => braces -= 1,
			(None, b'>') if braces == 0 => {
				let kind = if closing {
					TagKind::Close
				} else if s[start + len..i].trim_end().ends_with('/') || (html(tags) && is_void(name)) {
					TagKind::Empty
				} else {
					TagKind::Open
				};
				return Some(Tag { start: lt, end: i + 1, name, kind });
			},
			(None, b'<') if braces == 0 => return None,
			(None, _) => {},
		}
		i += 1;
	}
	None
}

/// Whether `tags` reads tags as HTML does: names in any case, void elements.
const fn html(tags: Tags) -> bool {
	matches!(tags, Tags::Html | Tags::Markdown)
}

/// Whether byte `c` continues a tag name.
const fn is_name(c: u8, tags: Tags) -> bool {
	c.is_ascii_alphanumeric()
		|| matches!(c, b'-' | b'_')
		|| (!html(tags) && matches!(c, b'.' | b':'))
		|| (matches!(tags, Tags::Jsx) && c == b'$')
}

/// Whether the `<` at `s[lt]` can open a tag: in JSX not after an operand
/// (`a < b`, `useRef<T>`) other than a keyword (`return <div>`).
fn opens(s: &str, lt: usize, tags: Tags) -> bool {
	if tags != Tags::Jsx {
		return true;
	}
	let before = s[..lt].trim_end();
	let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
	match before.chars().next_back() {
		Some(c) if word(c) => JSX_AFTER.contains(&&before[before.trim_end_matches(word).len()..]),
		Some(')' | ']') => false,
		_ => true,
	}
}

/// Whether tag names `a` and `b` name the same element (HTML ignores case).
fn same_name(a: &str, b: &str, tags: Tags) -> bool {
	if html(tags) {
		a.eq_ignore_ascii_case(b)
	} else {
		a == b
	}
}

/// The Markdown of `window` with its code spans and fenced code blanked out
/// (byte for byte, so offsets hold); `None` when caret `at` sits in code.
/// Fences are tracked from [`FENCE_SCAN`] bytes before the window.
fn markdown_prose(text: &Rope, window: Range<usize>, at: usize) -> Option<String> {
	let mut code = Vec::new();
	let mut fence: Option<(u8, usize)> = None;
	let first = text.byte_to_line(window.start.saturating_sub(FENCE_SCAN));
	for (start, line) in text.lines_at(first) {
		if start >= window.end {
			break;
		}
		let end = start + line.len();
		let caret = (start..=end).contains(&at);
		let trimmed = line.trim_start();
		let marker = fence_marker(trimmed);
		let fenced = if let Some((ch, len)) = fence {
			if marker.is_some_and(|(c, l)| c == ch && l >= len && trimmed[l..].trim().is_empty()) {
				fence = None;
			}
			true
		} else if let Some((ch, len)) = marker
			&& !(ch == b'`' && trimmed[len..].contains('`'))
		{
			fence = Some((ch, len));
			true
		} else {
			false
		};
		if fenced {
			if caret {
				return None;
			}
			code.push(start..end);
		} else if (end >= window.start || caret)
			&& code_spans(&line, start, caret.then_some(at), &mut code)
		{
			return None;
		}
	}
	let mut bytes = text.text(window.clone()).into_owned().into_bytes();
	for r in code {
		let lo = r.start.max(window.start) - window.start;
		let hi = r.end.min(window.end).saturating_sub(window.start);
		if lo < hi {
			bytes[lo..hi].fill(b' ');
		}
	}
	String::from_utf8(bytes).ok()
}

/// A fence's character and length when `line` (after its indentation)
/// opens or closes one: three or more backticks or tildes.
fn fence_marker(line: &str) -> Option<(u8, usize)> {
	let ch = *line
		.as_bytes()
		.first()
		.filter(|c| matches!(c, b'`' | b'~'))?;
	let len = line.bytes().take_while(|&c| c == ch).count();
	(len >= 3).then_some((ch, len))
}

/// Pushes the code spans of `line` (starting at byte `start`): runs of
/// backticks closed by a run as long. Whether `caret` (on this line) sits
/// in one, or after a run still open (the span being typed).
fn code_spans(
	line: &str,
	start: usize,
	caret: Option<usize>,
	code: &mut Vec<Range<usize>>,
) -> bool {
	let b = line.as_bytes();
	let inside =
		|from: usize, to: usize| caret.is_some_and(|at| start + from < at && at < start + to);
	let mut open: Option<(usize, usize)> = None;
	let mut i = 0;
	let mut in_span = false;
	while i < b.len() {
		if b[i] != b'`' {
			i += 1;
			continue;
		}
		let len = b[i..].iter().take_while(|&&c| c == b'`').count();
		match open {
			Some((from, l)) if l == len => {
				code.push(start + from..start + i + len);
				in_span |= inside(from, i + len);
				open = None;
			},
			Some(_) => {},
			None => open = Some((i, len)),
		}
		i += len;
	}
	in_span || open.is_some_and(|(from, _)| inside(from, b.len() + 1))
}

/// HTML's void elements: they take no closing tag.
const VOID: &[&str] = &[
	"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
	"track", "wbr",
];

/// What a tag does to the elements open around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagKind {
	/// `<name …>`: opens one.
	Open,
	/// `</name>`: closes one.
	Close,
	/// `<name … />` or a void element (`<br>`): opens nothing.
	Empty,
}

/// Whether `name` is one of HTML's void elements (`br`, `img`, …), which
/// take no closing tag; any case.
fn is_void(name: &str) -> bool {
	VOID.iter().any(|v| v.eq_ignore_ascii_case(name))
}

/// The elements open after `tags` (kinds and names in order), outermost
/// first: a closing tag closes the innermost open element `same` names
/// alike, and every element opened inside it.
fn open_elements<'a>(
	tags: impl IntoIterator<Item = (TagKind, &'a str)>,
	same: impl Fn(&str, &str) -> bool,
) -> Vec<&'a str> {
	let mut stack = Vec::new();
	for (kind, name) in tags {
		match kind {
			TagKind::Open => stack.push(name),
			TagKind::Close => {
				if let Some(i) = stack.iter().rposition(|n| same(n, name)) {
					stack.truncate(i);
				}
			},
			TagKind::Empty => {},
		}
	}
	stack
}

/// Whether element `name`, opened inside the elements `open`
/// ([`open_elements`], outermost first) and followed by the tags `after`,
/// still lacks its closing tag.
///
/// It does when the closing tags of its name that follow at its level,
/// before one of another name ends the element around them, number fewer
/// than it and the elements of its name it directly sits in. (Rendered
/// Markdown closes tags by the same count, in aiden-markdown's `tag`.)
fn needs_closing<'a>(
	open: &[&str],
	name: &str,
	after: impl IntoIterator<Item = (TagKind, &'a str)>,
	same: impl Fn(&str, &str) -> bool,
) -> bool {
	let nested = open.iter().rev().take_while(|n| same(n, name)).count();
	let mut stack = Vec::new();
	let mut closes = 0;
	for (kind, tag) in after {
		match kind {
			TagKind::Open => stack.push(tag),
			TagKind::Empty => {},
			TagKind::Close => {
				if let Some(i) = stack.iter().rposition(|n| same(n, tag)) {
					stack.truncate(i);
					continue;
				}
				// It closes an element opened before `after`.
				stack.clear();
				if !same(tag, name) {
					break;
				}
				closes += 1;
				if closes > nested {
					return false;
				}
			},
		}
	}
	true
}

#[cfg(test)]
mod tests {
	use super::*;

	/// What typing `c` at the `|` of `marked` adds, in `tags`.
	fn typing(marked: &str, c: char, tags: Tags) -> Option<Completion> {
		let at = marked.find('|').expect("a caret");
		let text = Rope::from(marked.replacen('|', "", 1).as_str());
		typed(&text, at, c, tags, 20_000)
	}

	fn closes(marked: &str, tags: Tags) -> Option<String> {
		match typing(marked, '>', tags) {
			Some(Completion::After(s)) => Some(s),
			other => {
				assert_eq!(other, None);
				None
			},
		}
	}

	fn completes(marked: &str, tags: Tags) -> Option<String> {
		match typing(marked, '/', tags) {
			Some(Completion::Before(s)) => Some(s),
			other => {
				assert_eq!(other, None);
				None
			},
		}
	}

	#[test]
	fn the_gt_finishing_an_opening_tag_closes_it_as_zed_does() {
		use Tags::{Html, Jsx};
		let some = |s: &str| Some(s.to_owned());
		assert_eq!(closes("<div|", Jsx), some("</div>"));
		assert_eq!(closes("<div|foobar", Jsx), some("</div>"));
		// Nested in one of its name, one closing tag is the outer one's.
		assert_eq!(closes("<div><div|</div>", Jsx), some("</div>"));
		assert_eq!(closes("<div><div|</div></div>", Jsx), None);
		assert_eq!(closes("<div><div|</div></span>", Jsx), some("</div>"));
		assert_eq!(closes("<p><b|</p>", Html), some("</b>"));
		// Re-typing the `>` of a closed element with content.
		assert_eq!(closes("<ul class=\"x\"|\n  <li>a</li>\n</ul>", Html), None);
		assert_eq!(closes("</div|", Jsx), None);
		assert_eq!(closes("<div /|", Jsx), None);
		assert_eq!(closes("<br|", Html), None);
		assert_eq!(closes("<IMG src=\"x\"|", Html), None);
		assert_eq!(closes("<!DOCTYPE html|", Html), None);
		assert_eq!(closes("<!-- comment --|", Html), None);
		// Quoted values and JSX expressions may hold `>` and tags.
		assert_eq!(closes("<a title=\"x>y\"|", Html), some("</a>"));
		assert_eq!(closes("<div attr={</div>}|", Jsx), some("</div>"));
		assert_eq!(closes("<div attr={1 |", Jsx), None);
		assert_eq!(closes("<Component<T> attr={on}|", Jsx), some("</Component>"));
		assert_eq!(closes("<Component.Foo|", Jsx), some("</Component.Foo>"));
		assert_eq!(closes("<|", Jsx), some("</>"));
		// A `<` after an operand compares or starts type arguments.
		assert_eq!(closes("const r = useRef<HTMLElement|", Jsx), None);
		assert_eq!(closes("if (a <b|", Jsx), None);
		assert_eq!(closes("return <div|", Jsx), some("</div>"));
		assert_eq!(closes("x = y =|", Jsx), None);
	}

	#[test]
	fn slash_after_lt_completes_the_innermost_open_element() {
		use Tags::Html;
		let some = |s: &str| Some(s.to_owned());
		assert_eq!(completes("<div><p>text<|", Html), some("p>"));
		assert_eq!(completes("<div><p>text</p><|", Html), some("div>"));
		assert_eq!(completes("<div><br><|", Html), some("div>"));
		// The closing tag `>` added, right after the caret, is typed over.
		assert_eq!(typing("<p>x<|</p></div>", '/', Html), Some(Completion::Over(4)));
		assert_eq!(typing("<p>x<|</P >", '/', Html), Some(Completion::Over(5)));
		assert_eq!(completes("<div><| </div>", Html), None, "closed further on");
		assert_eq!(completes("<div><|span>", Html), None, "an opening tag being typed");
		assert_eq!(completes("text <|", Html), None, "nothing open");
	}

	#[test]
	fn markdown_closes_tags_in_prose_but_not_in_code() {
		use Tags::Markdown;
		let some = |s: &str| Some(s.to_owned());
		assert_eq!(closes("Prompt:\n\n<done|", Markdown), some("</done>"));
		assert_eq!(closes("<rules_for_every_agent|", Markdown), some("</rules_for_every_agent>"));
		assert_eq!(closes("```rust\nlet v: Vec<String|\n```", Markdown), None);
		assert_eq!(closes("Use `Vec<String|", Markdown), None);
		assert_eq!(closes("Use `Vec<String>` and <kbd|", Markdown), some("</kbd>"));
		// Code before the caret neither opens nor closes elements.
		assert_eq!(completes("<done>\n```rust\nVec<String>\n```\n<|", Markdown), some("done>"));
		assert_eq!(completes("<done>\n`<b>` text <|", Markdown), some("done>"));
		assert_eq!(closes("<https://x.y|", Markdown), None);
	}
}
