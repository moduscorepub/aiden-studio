//! Vim motions over [`aiden_textbuf::Rope`].

use std::ops::Range;

use regex::RegexBuilder;
use aiden_textbuf::Rope;

/// How an operator interprets a motion's span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionKind {
	/// Exclusive of the destination character (`w`, `b`, `h`, `l`, `0`, `^`,
	/// `{`, `}`).
	CharwiseExclusive,
	/// Inclusive of the destination character (`e`, `E`, `ge`, `gE`, `$`, `g_`,
	/// `f`, `t`, `%`).
	CharwiseInclusive,
	/// Spans whole lines (`j`, `k`, `gg`, `G`, `H`, `M`, `L`, `'a`).
	Linewise,
}

/// Direction of `/` and `?` search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchDir {
	/// Forward (`/`).
	#[default]
	Forward,
	/// Backward (`?`).
	Backward,
}

impl SearchDir {
	/// Opposite direction.
	#[must_use]
	pub const fn flip(self) -> Self {
		match self {
			Self::Forward => Self::Backward,
			Self::Backward => Self::Forward,
		}
	}
}

/// Last `f`/`F`/`t`/`T` character find on a line (replayed by `;` and `,`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CharFind {
	/// Target character.
	pub ch:      char,
	/// Forward (`f`/`t`) vs backward (`F`/`T`).
	pub forward: bool,
	/// Stop one character before (`t`/`T`) vs on (`f`/`F`).
	pub till:    bool,
}

/// Persistent search pattern state (`/`, `?`, `*`, `#`, `n`, `N`, `:noh`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchState {
	/// Active search query (literal or regex).
	pub pattern:    String,
	/// Direction the search started in.
	pub dir:        SearchDir,
	/// Whether matches should be highlighted (cleared by `:noh`).
	pub highlight:  bool,
	/// Whole-word match (`*` / `#`).
	pub whole_word: bool,
}

/// Result of computing a motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionResult {
	/// Destination byte offset.
	pub target: usize,
	/// Span interpretation for operators.
	pub kind:   MotionKind,
	/// Whether this motion is a "jump" (`gg`, `G`, `/`, `?`, `*`, `#`, `%`, `{`,
	/// `}`, `H`, `M`, `L`, marks).
	pub jump:   bool,
}

/// Returns the byte offset of the last character on `line` (or `line_start` if
/// the line is empty).
#[must_use]
pub fn line_last_char(rope: &Rope, line: usize) -> usize {
	let range = rope.line_range(line);
	if range.is_empty() {
		return range.start;
	}
	prev_char_boundary(rope, range.end).max(range.start)
}

/// Clamps `at` to a valid Normal-mode caret position (never on a line break if
/// the line has text).
#[must_use]
pub fn clamp_normal(rope: &Rope, at: usize) -> usize {
	if rope.is_empty() {
		return 0;
	}
	let at = rope.floor_char(at.min(rope.len()));
	let line = rope.byte_to_line(at);
	let range = rope.line_range(line);
	if range.is_empty() {
		range.start
	} else if at >= range.end {
		line_last_char(rope, line)
	} else {
		at
	}
}

/// Next UTF-8 character byte boundary strictly after `at` (clamped to
/// `rope.len()`).
#[must_use]
pub fn next_char_boundary(rope: &Rope, at: usize) -> usize {
	if at >= rope.len() {
		return rope.len();
	}
	let at = rope.floor_char(at);
	match rope.chars_at(at).next() {
		Some(c) => (at + c.len_utf8()).min(rope.len()),
		None => rope.len(),
	}
}

/// Previous UTF-8 character byte boundary strictly before `at` (clamped to
/// `0`).
#[must_use]
pub fn prev_char_boundary(rope: &Rope, at: usize) -> usize {
	if at == 0 {
		return 0;
	}
	let at = rope.floor_char(at.min(rope.len()));
	match rope.chars_before(at).next() {
		Some(c) => at.saturating_sub(c.len_utf8()),
		None => 0,
	}
}

/// Character at byte offset `at`.
#[must_use]
pub fn char_at(rope: &Rope, at: usize) -> Option<char> {
	if at >= rope.len() {
		return None;
	}
	rope.chars_at(rope.floor_char(at)).next()
}

/// Zero-based character column of `at` within its line.
#[must_use]
pub fn char_col(rope: &Rope, at: usize) -> u32 {
	let at = rope.floor_char(at.min(rope.len()));
	let line = rope.byte_to_line(at);
	let start = rope.line_to_byte(line);
	(rope.byte_to_char(at) - rope.byte_to_char(start)) as u32
}

/// Byte offset on `line` at zero-based character column `col`, clamped to line
/// end (or last char when `normal_clamp` is true).
#[must_use]
pub fn byte_at_char_col(rope: &Rope, line: usize, col: u32, normal_clamp: bool) -> usize {
	let line = line.min(rope.len_lines().saturating_sub(1));
	let range = rope.line_range(line);
	if range.is_empty() {
		return range.start;
	}
	let mut byte = range.start;
	for (seen, ch) in rope.chars_at(range.start).enumerate() {
		if byte >= range.end {
			break;
		}
		if seen as u32 == col {
			return byte;
		}
		byte += ch.len_utf8();
	}
	if normal_clamp {
		line_last_char(rope, line)
	} else {
		range.end
	}
}

/// Character class for Vim `w`/`b`/`e` motions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
	Whitespace,
	Word,
	Punct,
}

fn classify(c: char, big_word: bool) -> CharClass {
	if c.is_whitespace() {
		CharClass::Whitespace
	} else if big_word || c.is_alphanumeric() || c == '_' {
		CharClass::Word
	} else {
		CharClass::Punct
	}
}

/// `h`: move left `count` characters within the current line.
#[must_use]
pub fn move_left(rope: &Rope, at: usize, count: usize) -> MotionResult {
	let line = rope.byte_to_line(at.min(rope.len()));
	let start = rope.line_to_byte(line);
	let mut cur = rope.floor_char(at.min(rope.len()));
	for _ in 0..count {
		if cur <= start {
			break;
		}
		cur = prev_char_boundary(rope, cur).max(start);
	}
	MotionResult { target: cur, kind: MotionKind::CharwiseExclusive, jump: false }
}

/// `l`: move right `count` characters within the current line.
#[must_use]
pub fn move_right(rope: &Rope, at: usize, count: usize, allow_eol: bool) -> MotionResult {
	let line = rope.byte_to_line(at.min(rope.len()));
	let range = rope.line_range(line);
	let limit = if allow_eol {
		range.end
	} else {
		line_last_char(rope, line)
	};
	let mut cur = rope.floor_char(at.min(rope.len()));
	for _ in 0..count {
		if cur >= limit {
			break;
		}
		cur = next_char_boundary(rope, cur).min(limit);
	}
	MotionResult { target: cur, kind: MotionKind::CharwiseExclusive, jump: false }
}

/// `j` / `k`: move down (`down = true`) or up `count` lines preserving
/// `goal_col`.
#[must_use]
pub fn move_vertical(
	rope: &Rope,
	at: usize,
	count: usize,
	down: bool,
	goal_col: Option<u32>,
	normal_clamp: bool,
) -> (MotionResult, u32) {
	let line = rope.byte_to_line(at.min(rope.len()));
	let col = goal_col.unwrap_or_else(|| char_col(rope, at));
	let max_line = rope.len_lines().saturating_sub(1);
	let target_line = if down {
		line.saturating_add(count).min(max_line)
	} else {
		line.saturating_sub(count)
	};
	let target = byte_at_char_col(rope, target_line, col, normal_clamp);
	(MotionResult { target, kind: MotionKind::Linewise, jump: false }, col)
}

/// `0`: start of current line.
#[must_use]
pub fn line_start_zero(rope: &Rope, at: usize) -> MotionResult {
	let line = rope.byte_to_line(at.min(rope.len()));
	MotionResult {
		target: rope.line_to_byte(line),
		kind:   MotionKind::CharwiseExclusive,
		jump:   false,
	}
}

/// `^`: first non-blank character on current line.
#[must_use]
pub fn first_non_blank(rope: &Rope, line: usize) -> usize {
	let line = line.min(rope.len_lines().saturating_sub(1));
	let range = rope.line_range(line);
	let mut byte = range.start;
	for ch in rope.chars_at(range.start) {
		if byte >= range.end {
			break;
		}
		if ch != ' ' && ch != '\t' {
			return byte;
		}
		byte += ch.len_utf8();
	}
	if range.is_empty() {
		range.start
	} else {
		line_last_char(rope, line)
	}
}

/// `$`: end of line (with `count > 1`, end of `count - 1` lines down).
#[must_use]
pub fn line_end(rope: &Rope, at: usize, count: usize, allow_eol: bool) -> MotionResult {
	let line = rope.byte_to_line(at.min(rope.len()));
	let target_line = line
		.saturating_add(count.saturating_sub(1))
		.min(rope.len_lines().saturating_sub(1));
	let target = if allow_eol {
		rope.line_range(target_line).end
	} else {
		line_last_char(rope, target_line)
	};
	MotionResult { target, kind: MotionKind::CharwiseInclusive, jump: false }
}

/// `g_`: last non-blank character on line (with `count > 1`, `count - 1` lines
/// down).
#[must_use]
pub fn last_non_blank(rope: &Rope, at: usize, count: usize) -> MotionResult {
	let line = rope.byte_to_line(at.min(rope.len()));
	let target_line = line
		.saturating_add(count.saturating_sub(1))
		.min(rope.len_lines().saturating_sub(1));
	let range = rope.line_range(target_line);
	let mut last = range.start;
	let mut byte = range.start;
	for ch in rope.chars_at(range.start) {
		if byte >= range.end {
			break;
		}
		if ch != ' ' && ch != '\t' {
			last = byte;
		}
		byte += ch.len_utf8();
	}
	MotionResult { target: last, kind: MotionKind::CharwiseInclusive, jump: false }
}

/// `w` / `W`: forward to start of next word / WORD.
///
/// When `for_change` is true (`cw` / `cW`), Vim stops at the end of the current
/// word instead of consuming trailing whitespace (matching standard Vim `cw`
/// ergonomics).
#[must_use]
pub fn word_forward(
	rope: &Rope,
	at: usize,
	count: usize,
	big_word: bool,
	for_change: bool,
) -> MotionResult {
	if rope.is_empty() {
		return MotionResult { target: 0, kind: MotionKind::CharwiseExclusive, jump: false };
	}
	let mut pos = rope.floor_char(at.min(rope.len()));
	let len = rope.len();
	for step in 0..count {
		if pos >= len {
			break;
		}
		let last_step = step + 1 == count;
		let Some(first) = char_at(rope, pos) else {
			break;
		};
		if first == '\n' || first == '\r' {
			pos = skip_newline(rope, pos);
			if !(for_change && last_step) {
				pos = skip_inline_ws(rope, pos);
			}
			continue;
		}
		let start_cls = classify(first, big_word);
		if start_cls != CharClass::Whitespace {
			// Advance past current word/punct run.
			while pos < len {
				let Some(c) = char_at(rope, pos) else {
					break;
				};
				if c == '\n' || c == '\r' || classify(c, big_word) != start_cls {
					break;
				}
				pos += c.len_utf8();
			}
			if for_change && last_step {
				return MotionResult {
					target: pos,
					kind:   MotionKind::CharwiseExclusive,
					jump:   false,
				};
			}
		}
		// Skip whitespace (crossing at most empty lines only by landing on an
		// empty line).
		let mut saw_nl = false;
		while pos < len {
			let Some(c) = char_at(rope, pos) else {
				break;
			};
			if c == '\n' || c == '\r' {
				if saw_nl {
					// Empty line counts as a word stop.
					break;
				}
				saw_nl = true;
				pos = skip_newline(rope, pos);
			} else if c.is_whitespace() {
				pos += c.len_utf8();
			} else {
				break;
			}
		}
	}
	MotionResult { target: pos, kind: MotionKind::CharwiseExclusive, jump: false }
}

/// `b` / `B`: backward to start of previous word / WORD.
#[must_use]
pub fn word_backward(rope: &Rope, at: usize, count: usize, big_word: bool) -> MotionResult {
	let mut pos = rope.floor_char(at.min(rope.len()));
	for _ in 0..count {
		if pos == 0 {
			break;
		}
		// Step back one char.
		pos = prev_char_boundary(rope, pos);
		// Skip whitespace backwards (stopping on an empty line).
		let mut nl_count = 0usize;
		while let Some(c) = char_at(rope, pos) {
			if c == '\n' || c == '\r' {
				nl_count += 1;
				if nl_count >= 2 {
					// Land on the empty line.
					pos = next_char_boundary(rope, pos);
					break;
				}
				if pos == 0 {
					break;
				}
				// Handle CRLF as one newline.
				if c == '\n' && pos > 0 && rope.byte(pos - 1) == b'\r' {
					pos -= 1;
				}
				if pos == 0 {
					break;
				}
				pos = prev_char_boundary(rope, pos);
			} else if c.is_whitespace() {
				if pos == 0 {
					break;
				}
				pos = prev_char_boundary(rope, pos);
			} else {
				let cls = classify(c, big_word);
				while pos > 0 {
					let prev = prev_char_boundary(rope, pos);
					let Some(pc) = char_at(rope, prev) else {
						break;
					};
					if pc == '\n' || pc == '\r' || classify(pc, big_word) != cls {
						break;
					}
					pos = prev;
				}
				break;
			}
		}
	}
	MotionResult { target: pos, kind: MotionKind::CharwiseExclusive, jump: false }
}

/// `e` / `E`: forward to end of word / WORD (inclusive).
#[must_use]
pub fn word_end_forward(rope: &Rope, at: usize, count: usize, big_word: bool) -> MotionResult {
	if rope.is_empty() {
		return MotionResult { target: 0, kind: MotionKind::CharwiseInclusive, jump: false };
	}
	let len = rope.len();
	let mut pos = rope.floor_char(at.min(len));
	for _ in 0..count {
		let next = next_char_boundary(rope, pos);
		if next >= len {
			pos = prev_char_boundary(rope, len);
			break;
		}
		pos = next;
		// Skip whitespace.
		while pos < len {
			let Some(c) = char_at(rope, pos) else {
				break;
			};
			if !c.is_whitespace() {
				break;
			}
			pos += c.len_utf8();
		}
		if pos >= len {
			pos = prev_char_boundary(rope, len);
			break;
		}
		let Some(c) = char_at(rope, pos) else {
			break;
		};
		let cls = classify(c, big_word);
		loop {
			let after = pos + char_at(rope, pos).map_or(0, char::len_utf8);
			if after >= len {
				break;
			}
			let Some(nc) = char_at(rope, after) else {
				break;
			};
			if nc == '\n' || nc == '\r' || classify(nc, big_word) != cls {
				break;
			}
			pos = after;
		}
	}
	MotionResult { target: pos, kind: MotionKind::CharwiseInclusive, jump: false }
}

/// `ge` / `gE`: backward to end of previous word / WORD (inclusive).
#[must_use]
pub fn word_end_backward(rope: &Rope, at: usize, count: usize, big_word: bool) -> MotionResult {
	let mut pos = rope.floor_char(at.min(rope.len()));
	for _ in 0..count {
		if pos == 0 {
			break;
		}
		if let Some(c) = char_at(rope, pos) {
			let cls = classify(c, big_word);
			if cls != CharClass::Whitespace {
				// Step back out of current word if not already at its first char.
				let prev = prev_char_boundary(rope, pos);
				if char_at(rope, prev).is_some_and(|pc| classify(pc, big_word) == cls) {
					while pos > 0 {
						let p = prev_char_boundary(rope, pos);
						if char_at(rope, p).is_some_and(|pc| classify(pc, big_word) == cls) {
							pos = p;
						} else {
							break;
						}
					}
				}
			}
		}
		if pos == 0 {
			break;
		}
		pos = prev_char_boundary(rope, pos);
		while pos > 0 {
			if char_at(rope, pos).is_some_and(|c| !c.is_whitespace()) {
				break;
			}
			pos = prev_char_boundary(rope, pos);
		}
	}
	MotionResult { target: pos, kind: MotionKind::CharwiseInclusive, jump: false }
}

/// `gg` (with optional 1-based line `count`, default line 1).
#[must_use]
pub fn goto_first_line(rope: &Rope, count: Option<usize>) -> MotionResult {
	let line = count
		.unwrap_or(1)
		.saturating_sub(1)
		.min(rope.len_lines().saturating_sub(1));
	MotionResult { target: first_non_blank(rope, line), kind: MotionKind::Linewise, jump: true }
}

/// `G` (with optional 1-based line `count`, default last line).
#[must_use]
pub fn goto_last_line(rope: &Rope, count: Option<usize>) -> MotionResult {
	let line = match count {
		Some(n) => n.saturating_sub(1).min(rope.len_lines().saturating_sub(1)),
		None => rope.len_lines().saturating_sub(1),
	};
	MotionResult { target: first_non_blank(rope, line), kind: MotionKind::Linewise, jump: true }
}

/// `{` / `}`: previous / next blank line (paragraph motion).
#[must_use]
pub fn paragraph(rope: &Rope, at: usize, count: usize, forward: bool) -> MotionResult {
	let max_line = rope.len_lines().saturating_sub(1);
	let mut line = rope.byte_to_line(at.min(rope.len()));
	let is_blank = |l: usize| rope.line_range(l).is_empty() || rope.line(l).trim().is_empty();
	for _ in 0..count {
		if forward {
			if line >= max_line {
				break;
			}
			// Skip current blank lines.
			while line < max_line && is_blank(line) {
				line += 1;
			}
			// Skip non-blank lines until next blank line or EOF.
			while line < max_line && !is_blank(line) {
				line += 1;
			}
		} else {
			if line == 0 {
				break;
			}
			line = line.saturating_sub(1);
			while line > 0 && is_blank(line) {
				line -= 1;
			}
			while line > 0 && !is_blank(line) {
				line -= 1;
			}
		}
	}
	let target = if forward && line == max_line && !is_blank(line) {
		line_last_char(rope, line)
	} else {
		rope.line_to_byte(line)
	};
	MotionResult { target, kind: MotionKind::CharwiseExclusive, jump: true }
}

/// `%`: jump to matching bracket `()`, `[]`, `{}` (or scan forward on current
/// line for one).
#[must_use]
pub fn matching_bracket(rope: &Rope, at: usize) -> Option<MotionResult> {
	if rope.is_empty() {
		return None;
	}
	let at = rope.floor_char(at.min(rope.len()));
	let line = rope.byte_to_line(at);
	let line_end = rope.line_range(line).end;

	// Locate bracket at cursor or first bracket to the right on the same line.
	let mut start = at;
	let bracket = loop {
		if start >= line_end {
			return None;
		}
		let c = char_at(rope, start)?;
		if matches!(c, '(' | ')' | '[' | ']' | '{' | '}') {
			break c;
		}
		start += c.len_utf8();
	};

	let (open, close, forward) = match bracket {
		'(' => ('(', ')', true),
		')' => ('(', ')', false),
		'[' => ('[', ']', true),
		']' => ('[', ']', false),
		'{' => ('{', '}', true),
		'}' => ('{', '}', false),
		_ => return None,
	};

	let mut depth = 1usize;
	if forward {
		let mut pos = start + 1;
		for c in rope.chars_at(pos) {
			if c == open {
				depth += 1;
			} else if c == close {
				depth -= 1;
				if depth == 0 {
					return Some(MotionResult {
						target: pos,
						kind:   MotionKind::CharwiseInclusive,
						jump:   true,
					});
				}
			}
			pos += c.len_utf8();
		}
	} else {
		let mut pos = start;
		for c in rope.chars_before(start) {
			pos -= c.len_utf8();
			if c == close {
				depth += 1;
			} else if c == open {
				depth -= 1;
				if depth == 0 {
					return Some(MotionResult {
						target: pos,
						kind:   MotionKind::CharwiseInclusive,
						jump:   true,
					});
				}
			}
		}
	}
	None
}

/// `f`/`F`/`t`/`T`: find character `find.ch` on the current line `count` times.
#[must_use]
pub fn find_char(rope: &Rope, at: usize, find: CharFind, count: usize) -> Option<MotionResult> {
	let at = rope.floor_char(at.min(rope.len()));
	let line = rope.byte_to_line(at);
	let range = rope.line_range(line);
	if range.is_empty() {
		return None;
	}
	let mut remaining = count.max(1);
	if find.forward {
		let mut pos = next_char_boundary(rope, at);
		let mut last_hit = None;
		while pos < range.end {
			let c = char_at(rope, pos)?;
			if c == find.ch {
				remaining -= 1;
				if remaining == 0 {
					last_hit = Some(pos);
					break;
				}
			}
			pos += c.len_utf8();
		}
		let hit = last_hit?;
		let target = if find.till {
			prev_char_boundary(rope, hit)
		} else {
			hit
		};
		Some(MotionResult { target, kind: MotionKind::CharwiseInclusive, jump: false })
	} else {
		let mut pos = at;
		let mut last_hit = None;
		while pos > range.start {
			pos = prev_char_boundary(rope, pos);
			let c = char_at(rope, pos)?;
			if c == find.ch {
				remaining -= 1;
				if remaining == 0 {
					last_hit = Some(pos);
					break;
				}
			}
		}
		let hit = last_hit?;
		let target = if find.till {
			next_char_boundary(rope, hit)
		} else {
			hit
		};
		Some(MotionResult { target, kind: MotionKind::CharwiseExclusive, jump: false })
	}
}

/// `H` / `M` / `L`: top, middle, or bottom line of viewport.
#[must_use]
pub fn viewport_line(
	rope: &Rope,
	first_line: usize,
	visible_lines: usize,
	which: char,
	count: usize,
) -> MotionResult {
	let max_line = rope.len_lines().saturating_sub(1);
	let vis = visible_lines.max(1);
	let top = first_line.min(max_line);
	let bottom = top.saturating_add(vis.saturating_sub(1)).min(max_line);
	let line = match which {
		'H' => top.saturating_add(count.saturating_sub(1)).min(bottom),
		'M' => top + (bottom - top) / 2,
		'L' => bottom.saturating_sub(count.saturating_sub(1)).max(top),
		_ => top,
	};
	MotionResult { target: first_non_blank(rope, line), kind: MotionKind::Linewise, jump: true }
}

/// Extracts the identifier/word under byte `at` for `*` and `#`.
#[must_use]
pub fn word_under_cursor(rope: &Rope, at: usize) -> Option<String> {
	if rope.is_empty() {
		return None;
	}
	let at = rope.floor_char(at.min(rope.len()));
	let line = rope.byte_to_line(at);
	let range = rope.line_range(line);
	let is_word = |c: char| c.is_alphanumeric() || c == '_';
	// If cursor is not on a word char, scan forward on the line.
	let mut pos = at;
	while pos < range.end {
		let c = char_at(rope, pos)?;
		if is_word(c) {
			break;
		}
		pos += c.len_utf8();
	}
	if pos >= range.end {
		return None;
	}
	let mut start = pos;
	while start > range.start {
		let prev = prev_char_boundary(rope, start);
		if char_at(rope, prev).is_some_and(is_word) {
			start = prev;
		} else {
			break;
		}
	}
	let mut end = pos;
	while end < range.end {
		let Some(c) = char_at(rope, end) else {
			break;
		};
		if is_word(c) {
			end += c.len_utf8();
		} else {
			break;
		}
	}
	(start < end).then(|| rope.text(start..end).into_owned())
}

/// Finds the `count`-th search match from `at` in `dir`, wrapping around the
/// document.
#[must_use]
pub fn search_next(
	rope: &Rope,
	at: usize,
	pattern: &str,
	dir: SearchDir,
	whole_word: bool,
	count: usize,
) -> Option<Range<usize>> {
	if pattern.is_empty() || rope.is_empty() {
		return None;
	}
	let hay = rope.text(0..rope.len());
	let compiled = if whole_word {
		let pat = format!(r"\b{}\b", regex::escape(pattern));
		RegexBuilder::new(&pat).build().ok()
	} else {
		RegexBuilder::new(pattern)
			.build()
			.ok()
			.or_else(|| RegexBuilder::new(&regex::escape(pattern)).build().ok())
	}?;

	let matches: Vec<Range<usize>> = compiled.find_iter(&hay).map(|m| m.range()).collect();
	if matches.is_empty() {
		return None;
	}
	let at = rope.floor_char(at.min(rope.len()));
	let step = count.max(1);
	let idx = match dir {
		SearchDir::Forward => {
			let first = matches.partition_point(|r| r.start <= at);
			(first + step - 1) % matches.len()
		},
		SearchDir::Backward => {
			let before = matches.partition_point(|r| r.start < at);
			let n = matches.len();
			let back = step % n;
			(before + n - back) % n
		},
	};
	Some(matches[idx].clone())
}

/// Converts a motion from `start` to `res` into a canonical byte range for
/// operators.
#[must_use]
pub fn motion_range(rope: &Rope, start: usize, res: MotionResult) -> (Range<usize>, MotionKind) {
	let start = rope.floor_char(start.min(rope.len()));
	let target = rope.floor_char(res.target.min(rope.len()));
	match res.kind {
		MotionKind::Linewise => {
			let l1 = rope.byte_to_line(start);
			let l2 = rope.byte_to_line(target);
			let (first, last) = if l1 <= l2 { (l1, l2) } else { (l2, l1) };
			(line_span_with_break(rope, first, last), MotionKind::Linewise)
		},
		MotionKind::CharwiseInclusive => {
			let (a, b) = if start <= target {
				(start, target)
			} else {
				(target, start)
			};
			let end = next_char_boundary(rope, b);
			(a..end, MotionKind::CharwiseInclusive)
		},
		MotionKind::CharwiseExclusive => {
			let (a, b) = if start <= target {
				(start, target)
			} else {
				(target, start)
			};
			(a..b, MotionKind::CharwiseExclusive)
		},
	}
}

/// Byte range spanning lines `first..=last` including the trailing line
/// terminator of `last` (or preceding terminator if `last` is the final line
/// and `first > 0` is handled by operators as needed).
#[must_use]
pub fn line_span_with_break(rope: &Rope, first: usize, last: usize) -> Range<usize> {
	let max_line = rope.len_lines().saturating_sub(1);
	let first = first.min(max_line);
	let last = last.min(max_line);
	let start = rope.line_to_byte(first);
	let end = rope.line_range(last).end + rope.line_end_len(last);
	start..end.min(rope.len())
}

fn skip_newline(rope: &Rope, pos: usize) -> usize {
	if pos >= rope.len() {
		return rope.len();
	}
	match rope.byte(pos) {
		b'\r' if pos + 1 < rope.len() && rope.byte(pos + 1) == b'\n' => pos + 2,
		b'\r' | b'\n' => pos + 1,
		_ => pos,
	}
}

fn skip_inline_ws(rope: &Rope, mut pos: usize) -> usize {
	while pos < rope.len() {
		let Some(c) = char_at(rope, pos) else {
			break;
		};
		if c == ' ' || c == '\t' {
			pos += c.len_utf8();
		} else {
			break;
		}
	}
	pos
}
