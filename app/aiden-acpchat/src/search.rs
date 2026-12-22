//! The key handling pickers and completions share (Hermes
//! `overlays/search.ts`): Aiden draws a picker's search line from `query` but
//! never edits it, so typing, ↑/↓, the filtering and the match marks are
//! computed here. Highlight positions are converted to UTF-16 at the wire edge.

use aiden_sdk::Key;

/// The rows PgUp/PgDn move.
const PAGE: isize = 10;

/// The search `query` after a typing key, or `None` when `key` doesn't
/// edit it.
pub fn edit_query(key: &Key, query: &str) -> Option<String> {
	if key.name == "backspace" {
		if key.alt || key.ctrl {
			let kept = query.trim_end();
			return Some(
				kept
					.trim_end_matches(|c: char| !c.is_whitespace())
					.to_owned(),
			);
		}
		let mut query = query.to_owned();
		query.pop();
		return Some(query);
	}
	if key.ctrl && key.name == "u" {
		return Some(String::new());
	}
	let text = match key.text.as_deref() {
		Some(text) if key.name == "paste" || (!key.ctrl && !key.meta) => text,
		_ if key.name == "paste" => "",
		_ => return None,
	};
	let mut out = query.to_owned();
	let mut space = false;
	for c in text.chars() {
		if c.is_whitespace() {
			space = true;
			continue;
		}
		if space {
			out.push(' ');
			space = false;
		}
		out.push(c);
	}
	if space {
		out.push(' ');
	}
	Some(out)
}

/// The selection after ↑/↓ (⌃P/⌃N), PgUp/PgDn or Home/End among `ids`, or
/// `None` when `key` doesn't move it.
pub fn move_selection<S: AsRef<str>>(
	key: &Key,
	ids: &[S],
	selected: Option<&str>,
) -> Option<String> {
	let last = ids.len().checked_sub(1)?;
	let name = key.name.as_str();
	let step = match name {
		"up" => -1,
		"down" => 1,
		"p" if key.ctrl => -1,
		"n" if key.ctrl => 1,
		"page_up" => -PAGE,
		"page_down" => PAGE,
		"home" => return Some(ids[0].as_ref().to_owned()),
		"end" => return Some(ids[last].as_ref().to_owned()),
		_ => return None,
	};
	let at = selected
		.and_then(|s| ids.iter().position(|id| id.as_ref() == s))
		.map_or(-1, |at| isize::try_from(at).unwrap_or(isize::MAX));
	let to = usize::try_from(at.saturating_add(step))
		.unwrap_or(0)
		.min(last);
	Some(ids[to].as_ref().to_owned())
}

/// Convert matched character indices to UTF-16 runs within the displayed label.
pub fn hit_runs(text: &str, hits: &[usize]) -> Vec<[usize; 2]> {
	let mut positions = Vec::new();
	let mut offset = 0;
	for (index, c) in text.chars().enumerate() {
		let end = offset + c.len_utf16();
		if hits.binary_search(&index).is_ok() {
			positions.extend(offset..end);
		}
		offset = end;
	}
	aiden_textbuf::fuzzy::runs(&positions)
		.into_iter()
		.map(|r| [r.start, r.end])
		.collect()
}
