//! Vim text objects: `iw`/`aw`, `iW`/`aW`, `i"`/`a"`, `i'`/`a'`, ``i` ``/``a`
//! ``, `i(`/`)`/`ib`/`ab`, `i[`/`]`, `i{`/`}`/`iB`/`aB`, `i<`/`>`, `it`/`at`
//! (XML/HTML tags), and `ip`/`ap` (paragraphs).

use std::ops::Range;

use aiden_textbuf::Rope;

use crate::motion::{
	MotionKind, char_at, line_span_with_break, next_char_boundary, prev_char_boundary,
};

/// Kind of Vim text object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextObjKind {
	/// `w`: word.
	Word,
	/// `W`: whitespace-delimited WORD.
	BigWord,
	/// `"`, `'`, or `` ` ``.
	Quote(char),
	/// Delimited pair: `()`, `[]`, `{}`, `<>`.
	Pair(char, char),
	/// `t`: XML / HTML tag pair (`<tag>...</tag>`).
	Tag,
	/// `p`: paragraph.
	Paragraph,
}

/// A parsed text object (`inner` vs `around`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextObj {
	/// `a` (`true`) vs `i` (`false`).
	pub around: bool,
	/// Which object.
	pub kind:   TextObjKind,
}

impl TextObj {
	/// Parses the second character of a text object after `i` or `a`.
	#[must_use]
	pub const fn from_char(around: bool, c: char) -> Option<Self> {
		let kind = match c {
			'w' => TextObjKind::Word,
			'W' => TextObjKind::BigWord,
			'"' | '\'' | '`' => TextObjKind::Quote(c),
			'(' | ')' | 'b' => TextObjKind::Pair('(', ')'),
			'[' | ']' => TextObjKind::Pair('[', ']'),
			'{' | '}' | 'B' => TextObjKind::Pair('{', '}'),
			'<' | '>' => TextObjKind::Pair('<', '>'),
			't' => TextObjKind::Tag,
			'p' => TextObjKind::Paragraph,
			_ => return None,
		};
		Some(Self { around, kind })
	}
}

/// Resolves `obj` at byte offset `at` (with optional nesting/repetition
/// `count`).
#[must_use]
pub fn resolve(
	rope: &Rope,
	at: usize,
	obj: TextObj,
	count: usize,
) -> Option<(Range<usize>, MotionKind)> {
	if rope.is_empty() {
		return None;
	}
	let at = rope.floor_char(at.min(rope.len()));
	let count = count.max(1);
	match obj.kind {
		TextObjKind::Word => {
			word_obj(rope, at, obj.around, false).map(|r| (r, MotionKind::CharwiseExclusive))
		},
		TextObjKind::BigWord => {
			word_obj(rope, at, obj.around, true).map(|r| (r, MotionKind::CharwiseExclusive))
		},
		TextObjKind::Quote(q) => {
			quote_obj(rope, at, q, obj.around).map(|r| (r, MotionKind::CharwiseExclusive))
		},
		TextObjKind::Pair(open, close) => pair_obj(rope, at, open, close, obj.around, count)
			.map(|r| (r, MotionKind::CharwiseExclusive)),
		TextObjKind::Tag => {
			tag_obj(rope, at, obj.around, count).map(|r| (r, MotionKind::CharwiseExclusive))
		},
		TextObjKind::Paragraph => {
			Some((paragraph_obj(rope, at, obj.around, count), MotionKind::Linewise))
		},
	}
}

/// Finds the enclosing delimiter pair's `(open_range, close_range)` for
/// `ds`/`cs` surround.
#[must_use]
pub fn enclosing_surround(
	rope: &Rope,
	at: usize,
	target: char,
) -> Option<(Range<usize>, Range<usize>)> {
	let at = rope.floor_char(at.min(rope.len()));
	match target {
		'"' | '\'' | '`' => {
			let outer = quote_obj(rope, at, target, true)?;
			let qlen = target.len_utf8();
			if outer.len() >= 2 * qlen {
				Some((outer.start..outer.start + qlen, outer.end - qlen..outer.end))
			} else {
				None
			}
		},
		'(' | ')' | 'b' => enclosing_pair_bytes(rope, at, '(', ')'),
		'[' | ']' => enclosing_pair_bytes(rope, at, '[', ']'),
		'{' | '}' | 'B' => enclosing_pair_bytes(rope, at, '{', '}'),
		'<' | '>' => enclosing_pair_bytes(rope, at, '<', '>'),
		't' => enclosing_tag_ranges(rope, at, 1),
		_ => None,
	}
}

fn enclosing_pair_bytes(
	rope: &Rope,
	at: usize,
	open: char,
	close: char,
) -> Option<(Range<usize>, Range<usize>)> {
	let outer = pair_obj(rope, at, open, close, true, 1)?;
	let olen = open.len_utf8();
	let clen = close.len_utf8();
	if outer.len() >= olen + clen {
		Some((outer.start..outer.start + olen, outer.end - clen..outer.end))
	} else {
		None
	}
}

fn word_obj(rope: &Rope, at: usize, around: bool, big_word: bool) -> Option<Range<usize>> {
	let line = rope.byte_to_line(at);
	let line_range = rope.line_range(line);
	if line_range.is_empty() {
		return None;
	}
	let at = at.min(prev_char_boundary(rope, line_range.end).max(line_range.start));
	let c = char_at(rope, at)?;
	let cls = |ch: char| -> u8 {
		if ch == ' ' || ch == '\t' {
			0
		} else if big_word || ch.is_alphanumeric() || ch == '_' {
			1
		} else {
			2
		}
	};
	let target_cls = cls(c);
	let mut start = at;
	while start > line_range.start {
		let prev = prev_char_boundary(rope, start);
		if char_at(rope, prev).is_some_and(|pc| cls(pc) == target_cls) {
			start = prev;
		} else {
			break;
		}
	}
	let mut end = next_char_boundary(rope, at);
	while end < line_range.end {
		if char_at(rope, end).is_some_and(|nc| cls(nc) == target_cls) {
			end = next_char_boundary(rope, end);
		} else {
			break;
		}
	}
	if around {
		if target_cls == 0 {
			// On whitespace: include the following word.
			if end < line_range.end {
				let next_cls = char_at(rope, end).map_or(0, cls);
				while end < line_range.end {
					if char_at(rope, end).is_some_and(|nc| cls(nc) == next_cls) {
						end = next_char_boundary(rope, end);
					} else {
						break;
					}
				}
			}
		} else {
			// Include trailing inline spaces; if none, include leading inline
			// spaces.
			let mut trail = end;
			while trail < line_range.end
				&& char_at(rope, trail).is_some_and(|ch| ch == ' ' || ch == '\t')
			{
				trail = next_char_boundary(rope, trail);
			}
			if trail > end {
				end = trail;
			} else {
				while start > line_range.start {
					let prev = prev_char_boundary(rope, start);
					if char_at(rope, prev).is_some_and(|ch| ch == ' ' || ch == '\t') {
						start = prev;
					} else {
						break;
					}
				}
			}
		}
	}
	Some(start..end)
}

fn quote_obj(rope: &Rope, at: usize, quote: char, around: bool) -> Option<Range<usize>> {
	let line = rope.byte_to_line(at);
	let line_range = rope.line_range(line);
	let text = rope.text(line_range.clone());
	let rel = at.saturating_sub(line_range.start).min(text.len());

	// Collect unescaped quote byte offsets on the line.
	let mut quotes = Vec::new();
	let mut escaped = false;
	for (i, ch) in text.char_indices() {
		if escaped {
			escaped = false;
			continue;
		}
		if ch == '\\' {
			escaped = true;
			continue;
		}
		if ch == quote {
			quotes.push(i);
		}
	}
	if quotes.len() < 2 {
		return None;
	}

	// Find pair enclosing `rel`, else the next pair to the right on the same
	// line.
	let mut chosen = None;
	for pair in quotes.as_chunks::<2>().0 {
		let (a, b) = (pair[0], pair[1]);
		if rel >= a && rel <= b {
			chosen = Some((a, b));
			break;
		}
		if a > rel {
			chosen = Some((a, b));
			break;
		}
	}
	// Fallback: if cursor is between an even/odd boundary (e.g. odd count),
	// check adjacent quotes around rel.
	if chosen.is_none() {
		for w in quotes.windows(2) {
			if rel >= w[0] && rel <= w[1] {
				chosen = Some((w[0], w[1]));
				break;
			}
		}
	}
	let (a, b) = chosen?;
	let qlen = quote.len_utf8();
	let abs_a = line_range.start + a;
	let abs_b = line_range.start + b;
	if around {
		Some(abs_a..abs_b + qlen)
	} else {
		Some(abs_a + qlen..abs_b)
	}
}

fn pair_obj(
	rope: &Rope,
	at: usize,
	open: char,
	close: char,
	around: bool,
	count: usize,
) -> Option<Range<usize>> {
	let text = rope.text(0..rope.len());
	let at = rope.floor_char(at.min(text.len()));

	// Search backwards for the `count`-th unmatched `open`.
	let mut open_pos = None;
	let mut needed = count;
	// If cursor sits directly on `open`, that counts as level 1.
	let mut search_from = at;
	if text[at..].starts_with(open) {
		if needed == 1 {
			open_pos = Some(at);
		} else {
			needed -= 1;
		}
	}
	if open_pos.is_none() {
		// If cursor sits on `close`, start scanning strictly before it so we
		// match its own opener.
		if text[at..].starts_with(close) {
			search_from = at;
		}
		let mut depth = 0usize;
		for (i, ch) in text[..search_from].char_indices().rev() {
			if ch == close {
				depth += 1;
			} else if ch == open {
				if depth == 0 {
					needed -= 1;
					if needed == 0 {
						open_pos = Some(i);
						break;
					}
				} else {
					depth -= 1;
				}
			}
		}
	}
	// If not inside a pair, look forward on the current line for an opener (like
	// Vim's `di(`).
	let open_at = if let Some(p) = open_pos {
		p
	} else {
		let line_end = rope.line_range(rope.byte_to_line(at)).end;
		let rel = text[at..line_end].find(open)?;
		at + rel
	};

	// Scan forward from `open_at` for matching `close`.
	let olen = open.len_utf8();
	let clen = close.len_utf8();
	let mut depth = 1usize;
	let mut close_at = None;
	for (rel, ch) in text[open_at + olen..].char_indices() {
		if ch == open {
			depth += 1;
		} else if ch == close {
			depth -= 1;
			if depth == 0 {
				close_at = Some(open_at + olen + rel);
				break;
			}
		}
	}
	let close_at = close_at?;
	if around {
		Some(open_at..close_at + clen)
	} else {
		Some(open_at + olen..close_at)
	}
}

/// Parses XML/HTML tags in `rope` and finds the `count`-th enclosing
/// `(open_tag, close_tag)`.
fn enclosing_tag_ranges(
	rope: &Rope,
	at: usize,
	count: usize,
) -> Option<(Range<usize>, Range<usize>)> {
	let text = rope.text(0..rope.len());
	let at = at.min(text.len());

	#[derive(Clone)]
	struct OpenTag {
		name:  String,
		range: Range<usize>,
	}

	// Scan all `<...>` tags and pair them with a stack.
	let mut stack: Vec<OpenTag> = Vec::new();
	let mut pairs: Vec<(Range<usize>, Range<usize>)> = Vec::new();
	let bytes = text.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] != b'<' {
			i += 1;
			continue;
		}
		// Skip comments / doctypes / processing instructions.
		if text[i..].starts_with("<!--") {
			if let Some(end) = text[i + 4..].find("-->") {
				i = i + 4 + end + 3;
				continue;
			}
			break;
		}
		if text[i..].starts_with("<!") || text[i..].starts_with("<?") {
			if let Some(end) = text[i..].find('>') {
				i += end + 1;
				continue;
			}
			break;
		}
		let Some(rel_end) = text[i..].find('>') else {
			break;
		};
		let tag_end = i + rel_end + 1;
		let inner = text[i + 1..tag_end - 1].trim();
		if let Some(rest) = inner.strip_prefix('/') {
			let name = rest
				.split(|c: char| c.is_whitespace() || c == '>')
				.next()
				.unwrap_or("")
				.to_ascii_lowercase();
			if !name.is_empty()
				&& let Some(pos) = stack.iter().rposition(|t| t.name == name)
			{
				let open = stack.remove(pos);
				pairs.push((open.range, i..tag_end));
			}
		} else if !inner.ends_with('/') {
			let name = inner
				.split(|c: char| c.is_whitespace() || c == '/')
				.next()
				.unwrap_or("")
				.to_ascii_lowercase();
			if !name.is_empty()
				&& name
					.chars()
					.all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':'))
			{
				stack.push(OpenTag { name, range: i..tag_end });
			}
		}
		i = tag_end;
	}

	// Collect all pairs containing `at`, sorted innermost-first (smallest span
	// first).
	let mut enclosing: Vec<(Range<usize>, Range<usize>)> = pairs
		.into_iter()
		.filter(|(o, c)| at >= o.start && at < c.end)
		.collect();
	enclosing.sort_by_key(|(o, c)| c.end - o.start);
	enclosing.get(count.saturating_sub(1)).cloned()
}

fn tag_obj(rope: &Rope, at: usize, around: bool, count: usize) -> Option<Range<usize>> {
	let (open, close) = enclosing_tag_ranges(rope, at, count)?;
	if around {
		Some(open.start..close.end)
	} else {
		Some(open.end..close.start)
	}
}

fn paragraph_obj(rope: &Rope, at: usize, around: bool, count: usize) -> Range<usize> {
	let max_line = rope.len_lines().saturating_sub(1);
	let line = rope.byte_to_line(at);
	let is_blank = |l: usize| rope.line_range(l).is_empty() || rope.line(l).trim().is_empty();
	let on_blank = is_blank(line);

	let mut start = line;
	while start > 0 && is_blank(start - 1) == on_blank {
		start -= 1;
	}
	let mut end = line;
	while end < max_line && is_blank(end + 1) == on_blank {
		end += 1;
	}
	// Handle count > 1 by alternating blocks.
	for _ in 1..count {
		if end >= max_line {
			break;
		}
		end += 1;
		let cur_blank = is_blank(end);
		while end < max_line && is_blank(end + 1) == cur_blank {
			end += 1;
		}
	}
	if around {
		if !on_blank {
			// Include following blank lines; if at EOF with none, include
			// preceding blank lines.
			if end < max_line && is_blank(end + 1) {
				while end < max_line && is_blank(end + 1) {
					end += 1;
				}
			} else if start > 0 && is_blank(start - 1) {
				while start > 0 && is_blank(start - 1) {
					start -= 1;
				}
			}
		} else if end < max_line {
			// On blank lines: include following paragraph.
			end += 1;
			while end < max_line && !is_blank(end + 1) {
				end += 1;
			}
		}
	}
	line_span_with_break(rope, start, end)
}
