//! jsdiff-compatible diff primitives.
//!
//! The Myers O(ND) core and the line, word and structured-patch helpers
//! preserve jsdiff v9's default tie-breaking and change coalescing, so the
//! runs and hunks match what jsdiff produces for the same tokens. Line
//! helpers work on UTF-8 text and on raw bytes (text in a legacy encoding,
//! or not decoded yet); word diffs work on UTF-8 text, one token class per
//! code point.

/// Shared visual layouts for aligned diff rows.
pub mod layout;

/// Unified patch parsing, hunk headers and diffstat formatting.
pub mod patch;

#[cfg(test)]
mod patch_tests;

use std::{hash::Hash, ops::Range, rc::Rc};

use aiden_hash::HashMap;

/// A run of tokens sharing one edit classification, in forward order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
	/// Number of tokens in this run.
	pub count:   u32,
	/// True when this run exists only in the new input.
	pub added:   bool,
	/// True when this run exists only in the old input.
	pub removed: bool,
}

/// One link of a path's run chain, newest first.
struct Component {
	/// Tokens in the run.
	count:   usize,
	/// New input only.
	added:   bool,
	/// Old input only.
	removed: bool,
	/// The run before it.
	prev:    Option<Rc<Self>>,
}

/// Frontier state for one diagonal: furthest old-position reached plus the
/// component chain that got there.
struct PathState {
	/// Last old-token index consumed (`-1` before the first).
	old_pos: isize,
	/// The newest run on this path.
	last:    Option<Rc<Component>>,
}

/// Extends `path` along its diagonal while tokens match, recording the
/// common run. Returns the new-token position (jsdiff `extractCommon`).
fn extract_common<T: PartialEq>(
	path: &mut PathState,
	new: &[T],
	old: &[T],
	diagonal: isize,
) -> isize {
	let new_len = new.len() as isize;
	let old_len = old.len() as isize;
	let mut old_pos = path.old_pos;
	let mut new_pos = old_pos - diagonal;
	let mut common = 0usize;
	while new_pos + 1 < new_len
		&& old_pos + 1 < old_len
		&& old[(old_pos + 1) as usize] == new[(new_pos + 1) as usize]
	{
		new_pos += 1;
		old_pos += 1;
		common += 1;
	}
	if common > 0 {
		path.last = Some(Rc::new(Component {
			count:   common,
			added:   false,
			removed: false,
			prev:    path.last.take(),
		}));
	}
	path.old_pos = old_pos;
	new_pos
}

/// Branches from `path` with one added or removed token (jsdiff
/// `addToPath`, which merges into the previous component when the edit kind
/// repeats).
fn add_to_path(path: &PathState, added: bool, removed: bool, old_pos_inc: isize) -> PathState {
	let last = match &path.last {
		Some(last) if last.added == added && last.removed == removed => {
			Component { count: last.count + 1, added, removed, prev: last.prev.clone() }
		},
		_ => Component { count: 1, added, removed, prev: path.last.clone() },
	};
	PathState { old_pos: path.old_pos + old_pos_inc, last: Some(Rc::new(last)) }
}

/// The winning component chain as forward-ordered runs.
fn build_runs(last: Option<Rc<Component>>) -> Vec<Run> {
	let mut runs = Vec::new();
	let mut cursor = last.as_deref();
	while let Some(component) = cursor {
		runs.push(Run {
			count:   component.count as u32,
			added:   component.added,
			removed: component.removed,
		});
		cursor = component.prev.as_deref();
	}
	runs.reverse();
	runs
}

/// Myers O(ND) diff over tokens compared for equality (interned ids, or
/// hashes).
///
/// Replicates jsdiff's default (non-`oneChangePerToken`, no timeout or
/// `maxEditLength`) execution path so the run structure is identical.
pub fn myers_diff<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Run> {
	myers_diff_bounded(old, new, usize::MAX).unwrap_or_default()
}

/// [`myers_diff`] returning `None` past `max_edit` insertions plus
/// deletions (jsdiff `maxEditLength`).
///
/// The work is O((N + M) · D), so a bound keeps two unrelated large inputs
/// from stalling the caller; the frontier is sized by the bound, not the
/// inputs.
pub fn myers_diff_bounded<T: PartialEq>(old: &[T], new: &[T], max_edit: usize) -> Option<Vec<Run>> {
	let _diff = tracing::trace_span!("diff", old_lines = old.len(), new_lines = new.len()).entered();
	let old_len = old.len() as isize;
	let new_len = new.len() as isize;
	let max_edit_len = old_len + new_len;
	let limit = max_edit_len.min(isize::try_from(max_edit).unwrap_or(isize::MAX));
	// Diagonals stay within ±`limit`, and each step reads its neighbors.
	let offset = limit + 1;
	let mut best: Vec<Option<PathState>> = Vec::new();
	best.resize_with((2 * limit + 3) as usize, || None);

	// Seed edit length 0: the content may start with common tokens.
	let mut seed = PathState { old_pos: -1, last: None };
	let seed_new_pos = extract_common(&mut seed, new, old, 0);
	if seed.old_pos + 1 >= old_len && seed_new_pos + 1 >= new_len {
		return Some(build_runs(seed.last));
	}
	best[offset as usize] = Some(seed);

	let mut min_diagonal = isize::MIN;
	let mut max_diagonal = isize::MAX;
	let mut edit_length: isize = 1;
	while edit_length <= limit {
		let mut diagonal = min_diagonal.max(-edit_length);
		while diagonal <= max_diagonal.min(edit_length) {
			let idx = (diagonal + offset) as usize;
			let remove_path = best[idx - 1].take();
			let add_path_old_pos = best[idx + 1].as_ref().map(|path| path.old_pos);
			let can_add = add_path_old_pos.is_some_and(|old_pos| {
				let add_new_pos = old_pos - diagonal;
				add_new_pos >= 0 && add_new_pos < new_len
			});
			let can_remove = remove_path
				.as_ref()
				.is_some_and(|path| path.old_pos + 1 < old_len);
			if !can_add && !can_remove {
				best[idx] = None;
				diagonal += 2;
				continue;
			}

			// Branch from the prior path whose old-text position is furthest
			// along, preferring the insertion path on ties (jsdiff order).
			let take_add = !can_remove
				|| (can_add
					&& remove_path.as_ref().is_some_and(|path| {
						add_path_old_pos.is_some_and(|add_old| path.old_pos < add_old)
					}));
			let mut base_path = match (take_add, &best[idx + 1], &remove_path) {
				(true, Some(add), _) => add_to_path(add, true, false, 0),
				(false, _, Some(remove)) => add_to_path(remove, false, true, 1),
				// `can_add` implies a live add path, `can_remove` a live
				// remove path.
				_ => unreachable!("Myers branch without a live path"),
			};
			let new_pos = extract_common(&mut base_path, new, old, diagonal);
			if base_path.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
				return Some(build_runs(base_path.last));
			}
			if base_path.old_pos + 1 >= old_len {
				max_diagonal = max_diagonal.min(diagonal - 1);
			}
			if new_pos + 1 >= new_len {
				min_diagonal = min_diagonal.max(diagonal + 1);
			}
			best[idx] = Some(base_path);
			diagonal += 2;
		}
		edit_length += 1;
	}
	None
}

/// Interns tokens as dense ids under exact equality.
pub fn intern<T: Eq + Hash + Copy>(old: &[T], new: &[T]) -> (Vec<u32>, Vec<u32>) {
	/// The id of `token`, assigning the next one on first sight.
	fn assign<T: Eq + Hash + Copy>(ids: &mut HashMap<T, u32>, token: T) -> u32 {
		let next = ids.len() as u32;
		*ids.entry(token).or_insert(next)
	}
	let mut ids = HashMap::default();
	ids.reserve(old.len() + new.len());
	let old_ids = old.iter().map(|&token| assign(&mut ids, token)).collect();
	let new_ids = new.iter().map(|&token| assign(&mut ids, token)).collect();
	(old_ids, new_ids)
}

/// A joined change value and its edit classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change<V> {
	/// Joined token value for this run.
	pub value:   V,
	/// Number of tokens in this run.
	pub count:   u32,
	/// True when this run exists only in the new input.
	pub added:   bool,
	/// True when this run exists only in the old input.
	pub removed: bool,
}

/// Maps runs back to values, taking common-run text from `new_tokens`.
pub fn build_changes<'a, T: ?Sized, V>(
	runs: &[Run],
	old_tokens: &[&'a T],
	new_tokens: &[&'a T],
	join: impl Fn(&[&'a T]) -> V,
) -> Vec<Change<V>> {
	let mut old_pos = 0usize;
	let mut new_pos = 0usize;
	runs
		.iter()
		.map(|run| {
			let count = run.count as usize;
			let value = if run.removed {
				let value = join(&old_tokens[old_pos..old_pos + count]);
				old_pos += count;
				value
			} else {
				let value = join(&new_tokens[new_pos..new_pos + count]);
				new_pos += count;
				if !run.added {
					old_pos += count;
				}
				value
			};
			Change { value, count: run.count, added: run.added, removed: run.removed }
		})
		.collect()
}

/// jsdiff line tokens of UTF-8 text: lines keeping their `\n`.
pub fn line_tokens(text: &str) -> Vec<&str> {
	xutf::lines_str(text, xutf::LineEnds::Lf)
		.map(|line| line.with_end())
		.collect()
}

/// jsdiff line tokens of raw bytes: lines keeping their `\n`.
pub fn line_tokens_bytes(text: &[u8]) -> Vec<&[u8]> {
	xutf::lines::<xutf::Utf8>(text, xutf::LineEnds::Lf)
		.map(|line| line.with_end())
		.collect()
}

/// Myers runs over already split line tokens.
fn diff_line_tokens<T: Eq + Hash + Copy>(old_tokens: &[T], new_tokens: &[T]) -> Vec<Run> {
	let (old_ids, new_ids) = intern(old_tokens, new_tokens);
	myers_diff(&old_ids, &new_ids)
}

/// Myers runs of jsdiff line tokens.
pub fn line_runs(old: &str, new: &str) -> Vec<Run> {
	diff_line_tokens(&line_tokens(old), &line_tokens(new))
}

/// Myers runs of jsdiff line tokens over raw bytes, or `None` past
/// `max_edit` inserted plus removed lines (see [`myers_diff_bounded`]).
pub fn line_runs_bytes(old: &[u8], new: &[u8], max_edit: usize) -> Option<Vec<Run>> {
	let (old_ids, new_ids) = intern(&line_tokens_bytes(old), &line_tokens_bytes(new));
	myers_diff_bounded(&old_ids, &new_ids, max_edit)
}

/// Concatenates string tokens.
fn concat(tokens: &[&str]) -> String {
	tokens.concat()
}

/// Line changes with jsdiff `diffLines` semantics.
pub fn line_changes(old: &str, new: &str) -> Vec<Change<String>> {
	let old_tokens = line_tokens(old);
	let new_tokens = line_tokens(new);
	let runs = diff_line_tokens(&old_tokens, &new_tokens);
	build_changes(&runs, &old_tokens, &new_tokens, concat)
}

/// One hunk of a unified diff; `L` is a body line (`String` or raw bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk<L = String> {
	/// 1-based first line of the hunk in the old text.
	pub old_start: u32,
	/// Number of old-text lines covered by the hunk.
	pub old_lines: u32,
	/// 1-based first line of the hunk in the new text.
	pub new_start: u32,
	/// Number of new-text lines covered by the hunk.
	pub new_lines: u32,
	/// `+`/`-`/` `-prefixed lines without trailing newlines, plus
	/// `\ No newline at end of file` markers where applicable.
	pub lines:     Vec<L>,
}

/// The unified-diff marker of a missing final newline.
const NO_NEWLINE: &[u8] = b"\\ No newline at end of file";

/// Context lines jsdiff uses when none is given.
const DEFAULT_CONTEXT: usize = 4;

/// jsdiff-compatible unified hunks of two texts (`context` defaults to 4).
pub fn structured_patch_hunks(old: &str, new: &str, context: Option<u32>) -> Vec<Hunk> {
	let old_tokens = line_tokens(old);
	let new_tokens = line_tokens(new);
	let runs = diff_line_tokens(&old_tokens, &new_tokens);
	structured_patch_hunks_from_runs(context, &old_tokens, &new_tokens, &runs)
		.into_iter()
		.map(|hunk| Hunk {
			old_start: hunk.old_start,
			old_lines: hunk.old_lines,
			new_start: hunk.new_start,
			new_lines: hunk.new_lines,
			// Whole UTF-8 tokens behind an ASCII prefix, minus an ASCII `\n`:
			// still UTF-8.
			lines:     hunk
				.lines
				.into_iter()
				.map(String::from_utf8_lossy_owned)
				.collect(),
		})
		.collect()
}

/// A body line: `prefix` then `line`.
fn prefixed(prefix: u8, line: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(1 + line.len());
	out.push(prefix);
	out.extend_from_slice(line);
	out
}

/// jsdiff-compatible unified hunks from precomputed line runs over line
/// tokens (`&str` or `&[u8]` lines keeping their `\n`); body lines are raw
/// bytes.
pub fn structured_patch_hunks_from_runs<T: AsRef<[u8]> + ?Sized>(
	context: Option<u32>,
	old_tokens: &[&T],
	new_tokens: &[&T],
	runs: &[Run],
) -> Vec<Hunk<Vec<u8>>> {
	/// A change run's lines; a trailing sentinel mirrors jsdiff's pushed
	/// empty change that flushes the final hunk.
	struct ChangeLines<'a, T: ?Sized> {
		/// New input only.
		added:   bool,
		/// Old input only.
		removed: bool,
		/// The run's tokens.
		lines:   &'a [&'a T],
	}
	let context = context.map_or(DEFAULT_CONTEXT, |value| value as usize);
	let mut list: Vec<ChangeLines<'_, T>> = Vec::with_capacity(runs.len() + 1);
	let mut old_pos = 0usize;
	let mut new_pos = 0usize;
	for run in runs {
		let count = run.count as usize;
		let lines: &[&T] = if run.removed {
			let slice = &old_tokens[old_pos..old_pos + count];
			old_pos += count;
			slice
		} else {
			let slice = &new_tokens[new_pos..new_pos + count];
			new_pos += count;
			if !run.added {
				old_pos += count;
			}
			slice
		};
		list.push(ChangeLines { added: run.added, removed: run.removed, lines });
	}
	list.push(ChangeLines { added: false, removed: false, lines: &[] });

	let mut hunks: Vec<Hunk<Vec<u8>>> = Vec::new();
	let mut old_range_start = 0usize;
	let mut new_range_start = 0usize;
	let mut cur_range: Vec<Vec<u8>> = Vec::new();
	let mut old_line = 1usize;
	let mut new_line = 1usize;
	for (i, current) in list.iter().enumerate() {
		if current.added || current.removed {
			// Open a hunk seeded with trailing context from the previous
			// common run.
			if old_range_start == 0 {
				old_range_start = old_line;
				new_range_start = new_line;
				if i > 0 && context > 0 {
					let prev_lines = list[i - 1].lines;
					let take = prev_lines.len().min(context);
					cur_range = prev_lines[prev_lines.len() - take..]
						.iter()
						.map(|line| prefixed(b' ', line.as_ref()))
						.collect();
					old_range_start -= cur_range.len();
					new_range_start -= cur_range.len();
				}
			}
			let marker = if current.added { b'+' } else { b'-' };
			cur_range.extend(
				current
					.lines
					.iter()
					.map(|line| prefixed(marker, line.as_ref())),
			);
			if current.added {
				new_line += current.lines.len();
			} else {
				old_line += current.lines.len();
			}
		} else {
			if old_range_start != 0 {
				if current.lines.len() <= context * 2 && i + 2 < list.len() {
					// A common run small enough to join adjacent hunks.
					cur_range.extend(
						current
							.lines
							.iter()
							.map(|line| prefixed(b' ', line.as_ref())),
					);
				} else {
					// Close the hunk with leading context.
					let context_size = current.lines.len().min(context);
					cur_range.extend(
						current.lines[..context_size]
							.iter()
							.map(|line| prefixed(b' ', line.as_ref())),
					);
					hunks.push(Hunk {
						old_start: old_range_start as u32,
						old_lines: (old_line - old_range_start + context_size) as u32,
						new_start: new_range_start as u32,
						new_lines: (new_line - new_range_start + context_size) as u32,
						lines:     std::mem::take(&mut cur_range),
					});
					old_range_start = 0;
					new_range_start = 0;
				}
			}
			old_line += current.lines.len();
			new_line += current.lines.len();
		}
	}

	// Strip trailing newlines and add "no newline at EOF" markers.
	for hunk in &mut hunks {
		let mut i = 0;
		while i < hunk.lines.len() {
			if hunk.lines[i].last() == Some(&b'\n') {
				hunk.lines[i].pop();
			} else {
				hunk.lines.insert(i + 1, NO_NEWLINE.to_vec());
				i += 1;
			}
			i += 1;
		}
	}
	hunks
}

// ------------------------------------------------------------- word diff

/// jsdiff's word characters (`extendedWordChars`).
const fn is_word_char(ch: char) -> bool {
	matches!(ch as u32,
		0x30..=0x39 // 0-9
		| 0x41..=0x5a // A-Z
		| 0x5f // _
		| 0x61..=0x7a // a-z
		| 0xad
		| 0xc0..=0xd6
		| 0xd8..=0xf6
		| 0xf8..=0x2c6
		| 0x2c8..=0x2d7
		| 0x2de..=0x2ff
		| 0x1e00..=0x1eff)
}

/// JavaScript's `\s` / `String.prototype.trim` whitespace set (`WhiteSpace`
/// + `LineTerminator` productions).
const fn is_js_whitespace(ch: char) -> bool {
	matches!(
		ch as u32,
		0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000
			..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
	)
}

/// `s` without leading whitespace.
fn trim_leading_ws(s: &str) -> &str {
	s.trim_start_matches(is_js_whitespace)
}

/// `s` without trailing whitespace.
fn trim_trailing_ws(s: &str) -> &str {
	s.trim_end_matches(is_js_whitespace)
}

/// The leading whitespace of `s`.
fn leading_ws(s: &str) -> &str {
	&s[..s.len() - trim_leading_ws(s).len()]
}

/// The trailing whitespace of `s`.
fn trailing_ws(s: &str) -> &str {
	&s[trim_trailing_ws(s).len()..]
}

/// `s` without surrounding whitespace.
fn js_trim(s: &str) -> &str {
	s.trim_matches(is_js_whitespace)
}

/// Whether `s` starts with whitespace.
fn starts_ws(s: &str) -> bool {
	s.chars().next().is_some_and(is_js_whitespace)
}

/// Word runs, whitespace runs, or single other code points (jsdiff
/// `tokenizeIncludingWhitespace` with the `u` flag).
fn word_parts(text: &str) -> Vec<&str> {
	let mut parts = Vec::new();
	let mut iter = text.char_indices().peekable();
	while let Some((start, ch)) = iter.next() {
		let mut end = start + ch.len_utf8();
		let same: Option<fn(char) -> bool> = if is_word_char(ch) {
			Some(is_word_char)
		} else if is_js_whitespace(ch) {
			Some(is_js_whitespace)
		} else {
			None
		};
		if let Some(same) = same {
			while let Some(&(at, next)) = iter.peek() {
				if !same(next) {
					break;
				}
				end = at + next.len_utf8();
				iter.next();
			}
		}
		parts.push(&text[start..end]);
	}
	parts
}

/// jsdiff `WordDiff.tokenize`: stitches whitespace runs onto adjacent word
/// or punctuation parts, duplicating interior whitespace into both
/// neighbors.
fn word_tokens(text: &str) -> Vec<String> {
	let parts = word_parts(text);
	let mut tokens: Vec<String> = Vec::with_capacity(parts.len());
	let mut prev_part: Option<&str> = None;
	for part in parts {
		if starts_ws(part) {
			match (prev_part, tokens.last_mut()) {
				(Some(_), Some(last)) => last.push_str(part),
				_ => tokens.push(part.to_owned()),
			}
		} else if let Some(prev) = prev_part.filter(|p| starts_ws(p)) {
			match tokens.last_mut() {
				Some(last) if last == prev => last.push_str(part),
				_ => tokens.push(format!("{prev}{part}")),
			}
		} else {
			tokens.push(part.to_owned());
		}
		prev_part = Some(part);
	}
	tokens
}

/// jsdiff `WordDiff.join`: concatenates, stripping leading whitespace from
/// every token after the first.
fn word_join(tokens: &[&str]) -> String {
	let mut out = String::new();
	for (i, token) in tokens.iter().enumerate() {
		out.push_str(if i == 0 {
			token
		} else {
			trim_leading_ws(token)
		});
	}
	out
}

/// The longest common prefix of `a` and `b`, whole chars, as a slice of `a`.
fn longest_common_prefix<'a>(a: &'a str, b: &str) -> &'a str {
	let len: usize = a
		.chars()
		.zip(b.chars())
		.take_while(|(x, y)| x == y)
		.map(|(ch, _)| ch.len_utf8())
		.sum();
	&a[..len]
}

/// The longest common suffix of `a` and `b`, whole chars, as a slice of `a`.
fn longest_common_suffix<'a>(a: &'a str, b: &str) -> &'a str {
	let len: usize = a
		.chars()
		.rev()
		.zip(b.chars().rev())
		.take_while(|(x, y)| x == y)
		.map(|(ch, _)| ch.len_utf8())
		.sum();
	&a[a.len() - len..]
}

/// `s` without `prefix` (which it starts with).
fn remove_prefix(s: &str, prefix: &str) -> String {
	s.strip_prefix(prefix).unwrap_or(s).to_owned()
}

/// `s` without `suffix` (which it ends with).
fn remove_suffix(s: &str, suffix: &str) -> String {
	s.strip_suffix(suffix).unwrap_or(s).to_owned()
}

/// `s` with its `old_prefix` replaced by `new_prefix`.
fn replace_prefix(s: &str, old_prefix: &str, new_prefix: &str) -> String {
	format!("{new_prefix}{}", s.strip_prefix(old_prefix).unwrap_or(s))
}

/// `s` with its `old_suffix` replaced by `new_suffix`.
fn replace_suffix(s: &str, old_suffix: &str, new_suffix: &str) -> String {
	format!("{}{new_suffix}", s.strip_suffix(old_suffix).unwrap_or(s))
}

/// jsdiff `maximumOverlap`: the longest prefix of `b` that is also a suffix
/// of `a`, through the KMP failure function over code points.
fn maximum_overlap<'a>(a: &str, b: &'a str) -> &'a str {
	let a: Vec<char> = a.chars().collect();
	let b_chars: Vec<char> = b.chars().collect();
	let start_a = a.len().saturating_sub(b_chars.len());
	let end_b = b_chars.len().min(a.len());
	if end_b == 0 {
		return "";
	}
	let mut map = vec![0usize; end_b];
	let mut k = 0usize;
	for j in 1..end_b {
		map[j] = if b_chars[j] == b_chars[k] { map[k] } else { k };
		while k > 0 && b_chars[j] != b_chars[k] {
			k = map[k];
		}
		if b_chars[j] == b_chars[k] {
			k += 1;
		}
	}
	k = 0;
	for &ch in &a[start_a..] {
		while k > 0 && ch != b_chars[k] {
			k = map[k];
		}
		if ch == b_chars[k] {
			k += 1;
		}
	}
	let len: usize = b_chars[..k].iter().map(|ch| ch.len_utf8()).sum();
	&b[..len]
}

/// jsdiff `dedupeWhitespaceInChangeObjects` (no segmenter): trims
/// whitespace the tokenizer duplicated across a keep/delete/insert
/// boundary.
fn dedupe_whitespace(
	changes: &mut [Change<String>],
	start_keep: Option<usize>,
	deletion: Option<usize>,
	insertion: Option<usize>,
	end_keep: Option<usize>,
) {
	match (deletion, insertion) {
		(Some(del), Some(ins)) => {
			let old_ws_prefix = leading_ws(&changes[del].value).to_owned();
			let old_ws_suffix = trailing_ws(&changes[del].value).to_owned();
			let new_ws_prefix = leading_ws(&changes[ins].value).to_owned();
			let new_ws_suffix = trailing_ws(&changes[ins].value).to_owned();
			if let Some(start) = start_keep {
				let common = longest_common_prefix(&old_ws_prefix, &new_ws_prefix).to_owned();
				changes[start].value = replace_suffix(&changes[start].value, &new_ws_prefix, &common);
				changes[del].value = remove_prefix(&changes[del].value, &common);
				changes[ins].value = remove_prefix(&changes[ins].value, &common);
			}
			if let Some(end) = end_keep {
				let common = longest_common_suffix(&old_ws_suffix, &new_ws_suffix).to_owned();
				changes[end].value = replace_prefix(&changes[end].value, &new_ws_suffix, &common);
				changes[del].value = remove_suffix(&changes[del].value, &common);
				changes[ins].value = remove_suffix(&changes[ins].value, &common);
			}
		},
		(None, Some(ins)) => {
			if start_keep.is_some() {
				let ws = leading_ws(&changes[ins].value).len();
				changes[ins].value.drain(..ws);
			}
			if let Some(end) = end_keep {
				let ws = leading_ws(&changes[end].value).len();
				changes[end].value.drain(..ws);
			}
		},
		(Some(del), None) => match (start_keep, end_keep) {
			(Some(start), Some(end)) => {
				let new_ws_full = leading_ws(&changes[end].value).to_owned();
				let del_ws_start = leading_ws(&changes[del].value).to_owned();
				let del_ws_end = trailing_ws(&changes[del].value).to_owned();
				let new_ws_start = longest_common_prefix(&new_ws_full, &del_ws_start).to_owned();
				changes[del].value = remove_prefix(&changes[del].value, &new_ws_start);
				let new_ws_end =
					longest_common_suffix(&new_ws_full[new_ws_start.len()..], &del_ws_end).to_owned();
				changes[del].value = remove_suffix(&changes[del].value, &new_ws_end);
				changes[end].value = replace_prefix(&changes[end].value, &new_ws_full, &new_ws_end);
				let start_ws = &new_ws_full[..new_ws_full.len() - new_ws_end.len()];
				changes[start].value = replace_suffix(&changes[start].value, &new_ws_full, start_ws);
			},
			(None, Some(end)) => {
				let end_keep_ws_prefix = leading_ws(&changes[end].value).to_owned();
				let deletion_ws_suffix = trailing_ws(&changes[del].value).to_owned();
				let overlap = maximum_overlap(&deletion_ws_suffix, &end_keep_ws_prefix).to_owned();
				changes[del].value = remove_suffix(&changes[del].value, &overlap);
			},
			(Some(start), None) => {
				let start_keep_ws_suffix = trailing_ws(&changes[start].value).to_owned();
				let deletion_ws_prefix = leading_ws(&changes[del].value).to_owned();
				let overlap = maximum_overlap(&start_keep_ws_suffix, &deletion_ws_prefix).to_owned();
				changes[del].value = remove_prefix(&changes[del].value, &overlap);
			},
			(None, None) => {},
		},
		(None, None) => {},
	}
}

/// jsdiff `WordDiff.postProcess` under default options.
fn word_post_process(changes: &mut [Change<String>]) {
	let mut last_keep: Option<usize> = None;
	let mut insertion: Option<usize> = None;
	let mut deletion: Option<usize> = None;
	for i in 0..changes.len() {
		if changes[i].added {
			insertion = Some(i);
		} else if changes[i].removed {
			deletion = Some(i);
		} else {
			if insertion.is_some() || deletion.is_some() {
				dedupe_whitespace(changes, last_keep, deletion, insertion, Some(i));
			}
			last_keep = Some(i);
			insertion = None;
			deletion = None;
		}
	}
	if insertion.is_some() || deletion.is_some() {
		dedupe_whitespace(changes, last_keep, deletion, insertion, None);
	}
}

/// Word changes with jsdiff `diffWords` semantics: tokens carry surrounding
/// whitespace, equality ignores it, and whitespace duplicated across change
/// boundaries is deduplicated.
pub fn word_changes(old: &str, new: &str) -> Vec<Change<String>> {
	let old_tokens = word_tokens(old);
	let new_tokens = word_tokens(new);
	let old_refs: Vec<&str> = old_tokens.iter().map(String::as_str).collect();
	let new_refs: Vec<&str> = new_tokens.iter().map(String::as_str).collect();
	// Equality is whitespace-insensitive: intern by trimmed text.
	let old_keys: Vec<&str> = old_refs.iter().map(|token| js_trim(token)).collect();
	let new_keys: Vec<&str> = new_refs.iter().map(|token| js_trim(token)).collect();
	let (old_ids, new_ids) = intern(&old_keys, &new_keys);
	let runs = myers_diff(&old_ids, &new_ids);
	let mut changes = build_changes(&runs, &old_refs, &new_refs, word_join);
	word_post_process(&mut changes);
	changes
}

/// Lines longer than this (bytes) get no [`emphasis`].
const EMPHASIS_MAX_BYTES: usize = 1000;

/// Word-level emphasis of removed line `old` paired with added line `new`,
/// for diff views marking changed words ([`word_changes`] underneath).
///
/// The changed byte ranges of each side, words trimmed (indentation never
/// marked) and adjacent ranges joined over whitespace; `None` when there is
/// nothing to show: identical words, a blank or too long line, or a rewrite
/// keeping under a third of the pair's word bytes (shared punctuation alone
/// pairs nothing; whole-line color says it better than marks everywhere).
pub fn emphasis(old: &str, new: &str) -> Option<[Vec<Range<usize>>; 2]> {
	if old.len() > EMPHASIS_MAX_BYTES
		|| new.len() > EMPHASIS_MAX_BYTES
		|| old.trim().is_empty()
		|| new.trim().is_empty()
	{
		return None;
	}
	let texts = [old, new];
	let mut ranges: [Vec<Range<usize>>; 2] = [Vec::new(), Vec::new()];
	let mut at = [0_usize; 2];
	for change in word_changes(old, new) {
		let word = change.value.trim();
		if word.is_empty() {
			continue;
		}
		let sides: &[usize] = if change.added {
			&[1]
		} else if change.removed {
			&[0]
		} else {
			&[0, 1]
		};
		for &side in sides {
			let text = texts[side];
			let found = text.get(at[side]..)?.find(word)? + at[side];
			let r = found..found + word.len();
			at[side] = r.end;
			if change.added || change.removed {
				let list = &mut ranges[side];
				match list.last_mut() {
					Some(last) if text[last.end..r.start].trim().is_empty() => last.end = r.end,
					_ => list.push(r),
				}
			}
		}
	}
	if ranges.iter().all(Vec::is_empty) {
		return None;
	}
	let [(old_words, old_kept), (new_words, new_kept)] =
		[0, 1].map(|side| word_bytes(texts[side], &ranges[side]));
	(3 * (old_kept + new_kept) >= old_words + new_words).then_some(ranges)
}

/// The bytes of `text` in words (alphanumerics and `_`), and how many of
/// them lie outside `marked` (sorted, disjoint byte ranges).
fn word_bytes(text: &str, marked: &[Range<usize>]) -> (usize, usize) {
	let mut marks = marked.iter().peekable();
	let (mut all, mut kept) = (0, 0);
	for (i, c) in text.char_indices() {
		if !(c.is_alphanumeric() || c == '_') {
			continue;
		}
		while marks.next_if(|m| m.end <= i).is_some() {}
		all += c.len_utf8();
		if marks.peek().is_none_or(|m| m.start > i) {
			kept += c.len_utf8();
		}
	}
	(all, kept)
}

/// The changed byte ranges of two versions of one line, word by word.
///
/// For intra-line highlights: both sides split into word runs, whitespace runs
/// and single other characters (jsdiff's `tokenizeIncludingWhitespace`),
/// diffed exactly, and each side's removed (old) or added (new) tokens
/// merged into ranges; changed tokens separated only by whitespace join
/// into one range. Ranges are on char boundaries, in order.
pub fn word_ranges(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
	/// Appends `range` to `out`, joining the previous range across a gap of
	/// whitespace in `text`.
	fn push(out: &mut Vec<Range<usize>>, text: &str, range: Range<usize>) {
		if let Some(last) = out.last_mut()
			&& text[last.end..range.start].chars().all(is_js_whitespace)
		{
			last.end = range.end;
			return;
		}
		out.push(range);
	}
	let old_parts = word_parts(old);
	let new_parts = word_parts(new);
	let (old_ids, new_ids) = intern(&old_parts, &new_parts);
	let runs = myers_diff(&old_ids, &new_ids);
	let (mut old_out, mut new_out) = (Vec::new(), Vec::new());
	let (mut o, mut n) = (0usize, 0usize);
	let (mut oi, mut ni) = (0usize, 0usize);
	let bytes = |parts: &[&str]| parts.iter().map(|p| p.len()).sum::<usize>();
	for run in runs {
		let count = run.count as usize;
		if run.removed {
			let len = bytes(&old_parts[oi..oi + count]);
			push(&mut old_out, old, o..o + len);
			o += len;
			oi += count;
		} else if run.added {
			let len = bytes(&new_parts[ni..ni + count]);
			push(&mut new_out, new, n..n + len);
			n += len;
			ni += count;
		} else {
			o += bytes(&old_parts[oi..oi + count]);
			n += bytes(&new_parts[ni..ni + count]);
			oi += count;
			ni += count;
		}
	}
	(old_out, new_out)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// `(value, added, removed)` of each line change.
	fn lines(old: &str, new: &str) -> Vec<(String, bool, bool)> {
		line_changes(old, new)
			.into_iter()
			.map(|change| (change.value, change.added, change.removed))
			.collect()
	}

	/// `(value, added, removed)` of each word change.
	fn words(old: &str, new: &str) -> Vec<(String, bool, bool)> {
		word_changes(old, new)
			.into_iter()
			.map(|change| (change.value, change.added, change.removed))
			.collect()
	}

	#[test]
	fn line_tokens_keep_lf_terminators_and_raw_bytes() {
		assert!(line_tokens("").is_empty());
		assert_eq!(line_tokens("a\r\n\nb\r"), ["a\r\n", "\n", "b\r"]);
		assert_eq!(line_tokens_bytes(b"\xff\r\n\nb\r"), [&b"\xff\r\n"[..], &b"\n"[..], &b"b\r"[..]]);
	}

	#[test]
	fn line_diff_replaces_middle_line() {
		assert_eq!(lines("a\nb\nc\n", "a\nx\nc\n"), vec![
			("a\n".into(), false, false),
			("b\n".into(), false, true),
			("x\n".into(), true, false),
			("c\n".into(), false, false),
		]);
	}

	#[test]
	fn line_diff_treats_missing_trailing_newline_as_distinct() {
		assert_eq!(lines("a\nb", "a\nb\n"), vec![
			("a\n".into(), false, false),
			("b".into(), false, true),
			("b\n".into(), true, false),
		]);
	}

	#[test]
	fn text_and_byte_line_runs_agree() {
		let (old, new) = ("a\nb\nc\nd\n", "a\nx\nc\ny\nd\n");
		assert_eq!(
			line_runs_bytes(old.as_bytes(), new.as_bytes(), usize::MAX),
			Some(line_runs(old, new))
		);
	}

	#[test]
	fn common_runs_take_values_from_new_tokens() {
		let old = String::from("same");
		let new = String::from("same");
		let old_tokens = [old.as_str()];
		let new_tokens = [new.as_str()];
		let changes = build_changes(
			&[Run { count: 1, added: false, removed: false }],
			&old_tokens,
			&new_tokens,
			|tokens| tokens[0].as_ptr(),
		);
		assert_eq!(changes[0].value, new.as_ptr());
		assert_ne!(changes[0].value, old.as_ptr());
		assert_eq!(line_changes(&old, &new)[0].value, new);
	}

	#[test]
	fn structured_patch_marks_missing_eof_newline() {
		let hunks = structured_patch_hunks("a\nb", "a\nc", Some(3));
		assert_eq!(hunks.len(), 1);
		assert_eq!(hunks[0].lines, vec![
			" a",
			"-b",
			"\\ No newline at end of file",
			"+c",
			"\\ No newline at end of file"
		]);
	}

	#[test]
	fn structured_patch_splits_distant_changes_and_joins_near_ones() {
		let text = |edit: &dyn Fn(u32) -> Option<&'static str>| -> String {
			(1..=30)
				.map(|i| edit(i).map_or_else(|| format!("{i}\n"), |s| format!("{s}\n")))
				.collect()
		};
		let old = text(&|_| None);
		let new = text(&|i| match i {
			3 => Some("three"),
			25 => Some("twenty-five"),
			_ => None,
		});
		let hunks = structured_patch_hunks(&old, &new, Some(3));
		assert_eq!(hunks.len(), 2);
		assert_eq!(
			(hunks[0].old_start, hunks[0].old_lines, hunks[0].new_start, hunks[0].new_lines),
			(1, 6, 1, 6)
		);
		assert_eq!(
			(hunks[1].old_start, hunks[1].old_lines, hunks[1].new_start, hunks[1].new_lines),
			(22, 7, 22, 7)
		);
		// Two changes six lines apart share one hunk with context 3.
		let near = text(&|i| match i {
			10 => Some("ten"),
			16 => Some("sixteen"),
			_ => None,
		});
		assert_eq!(structured_patch_hunks(&old, &near, Some(3)).len(), 1);
	}

	#[test]
	fn word_ranges_mark_changed_words_on_each_side() {
		let (old, new) = word_ranges("let total = price * 2;", "let total = cost * 3;");
		assert_eq!(old, [12..17, 20..21]);
		assert_eq!(new, [12..16, 19..20]);
		// Changed words separated by whitespace only form one range.
		let (old, new) = word_ranges("a b c", "a x y");
		assert_eq!((old.len(), new.len()), (1, 1));
		assert_eq!((old[0].clone(), new[0].clone()), (2..5, 2..5));
		assert_eq!(word_ranges("same", "same"), (vec![], vec![]));
	}

	#[test]
	fn emphasis_marks_changed_words_and_skips_rewrites() {
		let [old, new] = emphasis("return foo(a, b);", "return bar(a, b);").expect("a word changed");
		assert_eq!(&"return foo(a, b);"[old[0].clone()], "foo");
		assert_eq!(&"return bar(a, b);"[new[0].clone()], "bar");
		// A reindented line marks its changed word, never the indentation.
		let (o, n) = ("\tcall(a, b);", "\t\tcall(a, c);");
		let [old, new] = emphasis(o, n).expect("a word changed");
		assert_eq!((old.len(), &o[old[0].clone()]), (1, "b"));
		assert_eq!((new.len(), &n[new[0].clone()]), (1, "c"));
		assert_eq!(emphasis("alpha beta", "gamma delta"), None);
		assert_eq!(emphasis("\tui.reconcile(", "\t\tlet reload = Button::new();"), None);
		// Shared punctuation and one shared word do not make a pair.
		assert_eq!(
			emphasis(
				"std::iter::once((self.reload, loading, ())),",
				"IconButton::default().icon(Icon::Refresh).label(tr!(\"browser.reload\"))"
			),
			None
		);
		assert_eq!(emphasis("same", "same"), None);
	}

	#[test]
	fn word_diff_dedupes_boundary_whitespace() {
		assert_eq!(words("foo bar baz", "foo qux baz"), vec![
			("foo ".into(), false, false),
			("bar".into(), false, true),
			("qux".into(), true, false),
			(" baz".into(), false, false),
		]);
	}

	#[test]
	fn word_diff_ignores_whitespace_amounts_in_equality() {
		let changes = word_changes("a  b", "a b");
		assert!(
			changes
				.iter()
				.all(|change| !change.added && !change.removed)
		);
	}

	#[test]
	fn line_runs_preserve_empty_lines() {
		let runs = line_runs("a\n\nb", "a\n\nc");
		let shaped: Vec<(u32, bool, bool)> = runs
			.into_iter()
			.map(|run| (run.count, run.added, run.removed))
			.collect();
		assert_eq!(shaped, vec![(2, false, false), (1, false, true), (1, true, false)]);
	}

	#[test]
	fn multibyte_lines_diff_as_distinct_content() {
		assert_eq!(lines("a\u{e9}\n", "a\u{e8}\n"), vec![
			("a\u{e9}\n".into(), false, true),
			("a\u{e8}\n".into(), true, false),
		]);
	}

	#[test]
	fn word_scan_keeps_astral_symbol_as_one_token() {
		assert_eq!(words("a \u{1f680} b", "a \u{1f681} b"), vec![
			("a ".into(), false, false),
			("\u{1f680}".into(), false, true),
			("\u{1f681}".into(), true, false),
			(" b".into(), false, false),
		]);
	}

	#[test]
	fn bounded_myers_gives_up_past_the_edit_limit() {
		let side = |name: &str| -> String {
			(0..50).fold(String::new(), |mut out, i| {
				use std::fmt::Write as _;
				let _ = writeln!(out, "{name} {i}");
				out
			})
		};
		let (old, new) = (side("old"), side("new"));
		assert_eq!(line_runs_bytes(old.as_bytes(), new.as_bytes(), 99), None);
		let runs = line_runs_bytes(old.as_bytes(), new.as_bytes(), 100).unwrap();
		assert_eq!(runs.len(), 2);
		assert_eq!(runs.iter().map(|r| r.count).sum::<u32>(), 100);
	}
}
