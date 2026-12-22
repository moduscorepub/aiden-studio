//! Test support, also used by the families' fixture tests: output lines as
//! the screen delivers them, a lens run end to end, recognition through the
//! full registry and node lookup.

use std::path::Path;

use aiden_term::{Config, Invocation, Lens, Lenses, OutputLine, Pen, Run, Screen};

use crate::{Registry, build::Node};

/// Columns of the scratch screen [`lines`] feeds.
const COLS: u16 = 200;
/// Rows of the scratch screen; the rest of the output scrolls into history.
const ROWS: u16 = 8;

/// `OutputLine`s of ANSI output as the screen would deliver them (scratch
/// `Screen`, 200 columns).
///
/// Bare `\n` reads as `\r\n`, as a pty's `onlcr` delivers it, so fixtures
/// captured to files work as they are; the empty line after a final newline
/// isn't delivered.
#[must_use]
pub fn lines(ansi: &str) -> Vec<OutputLine> {
	let mut bytes = Vec::with_capacity(ansi.len() + ansi.len() / 16);
	let mut prev = 0;
	for &b in ansi.as_bytes() {
		if b == b'\n' && prev != b'\r' {
			bytes.push(b'\r');
		}
		bytes.push(b);
		prev = b;
	}
	let config = Config { scrollback_lines: 1 << 24, ..Config::default() };
	let mut screen = Screen::with_config(COLS, ROWS, config);
	screen.feed(&bytes);
	let (cursor_row, cursor_col) = screen.cursor_cell().unwrap_or((ROWS - 1, 0));
	let history = screen.history_len();
	let total = history + usize::from(cursor_row) + 1;
	let mut out = Vec::new();
	let mut current = OutputLine::default();
	for abs in 0..total {
		let (offset, row) = match abs.checked_sub(history) {
			Some(row) => (0, row),
			None => (history - abs, 0),
		};
		let delta = offset as i64 - screen.display_offset() as i64;
		screen.scroll_display(i32::try_from(delta).unwrap_or(i32::MAX));
		let row = u16::try_from(row).unwrap_or(u16::MAX);
		let runs = screen.runs(row);
		append(&mut current, &runs, &screen);
		if screen.wrapped(row) {
			let used = runs.last().map_or_default(|r| usize::from(r.col + r.cols));
			current
				.text
				.extend(std::iter::repeat_n(' ', usize::from(COLS).saturating_sub(used)));
		} else {
			out.push(finished(std::mem::take(&mut current)));
		}
	}
	if !current.text.is_empty() {
		out.push(finished(current));
	}
	if cursor_col == 0 {
		out.pop_if(|l| l.text.is_empty());
	}
	out
}

/// Appends row `runs` to `line` with their styles and links.
fn append(line: &mut OutputLine, runs: &[Run], screen: &Screen) {
	for run in runs {
		let start = line.text.len();
		line.text.push_str(&run.text);
		let range = start..line.text.len();
		if run.pen != Pen::default() {
			line.styles.push((range.clone(), run.pen));
		}
		if run.link != 0
			&& let Some(uri) = screen.hyperlink(run.link)
		{
			match line.links.last_mut() {
				// A run continuing the previous one's link extends it.
				Some((last, href)) if (last.end, href.as_str()) == (range.start, uri) => {
					last.end = range.end;
				},
				_ => line.links.push((range, uri.to_owned())),
			}
		}
	}
}

/// `line` with trailing blanks trimmed and its ranges clamped to the text.
fn finished(mut line: OutputLine) -> OutputLine {
	let len = line.text.trim_end().len();
	line.text.truncate(len);
	let clamp = |r: &mut std::ops::Range<usize>| {
		r.end = r.end.min(len);
		r.start < r.end
	};
	line.styles.retain_mut(|(r, _)| clamp(r));
	line.links.retain_mut(|(r, _)| clamp(r));
	line
}

/// Feeds `ansi` through `lens`, finishes it with `status`, and returns its
/// final view.
#[must_use]
pub fn view(mut lens: Box<dyn Lens>, ansi: &str, status: i32) -> Option<Node> {
	for line in lines(ansi) {
		lens.line(&line);
	}
	lens.finish(status);
	lens.view()
}

/// Recognizes `line` (cwd `/tmp`) with the full registry: the lens id, or
/// `None`.
#[must_use]
pub fn recognize(line: &str) -> Option<String> {
	let run = Invocation { line, typed: line, cwd: Some(Path::new("/tmp")) };
	Registry::default()
		.open(&run)
		.map(|lens| lens.id().to_owned())
}

/// Every node of `kind` in `node`, depth-first (for assertions).
#[must_use]
pub fn find<'a>(node: &'a Node, kind: &str) -> Vec<&'a Node> {
	/// Pushes the matches in `node` onto `out`.
	fn walk<'a>(node: &'a Node, kind: &str, out: &mut Vec<&'a Node>) {
		if node.get("k").and_then(Node::as_str) == Some(kind) {
			out.push(node);
		}
		for child in node.get("c").and_then(Node::as_array).into_iter().flatten() {
			walk(child, kind, out);
		}
	}
	let mut out = Vec::new();
	walk(node, kind, &mut out);
	out
}

#[cfg(test)]
mod tests {
	use std::fmt::Write as _;

	use serde_json::json;

	use super::*;

	#[test]
	fn lines_resolve_carriage_returns_styles_links_and_wrapping() {
		let long = "x".repeat(250);
		let ansi = format!(
			"plain\n\x1b[1;31mred\x1b[0m tail   \nfirst\rFIRST\n\n\x1b]8;;https://a.b\x1b\\li\x1b[1mnk\x1b[0m\x1b]8;;\x1b\\\n{long}\n"
		);
		let got = lines(&ansi);
		let texts: Vec<&str> = got.iter().map(|l| l.text.as_str()).collect();
		assert_eq!(texts, ["plain", "red tail", "FIRST", "", "link", long.as_str()]);
		assert_eq!(got[1].styles.len(), 1);
		assert_eq!(got[1].styles[0].0, 0..3);
		assert!(got[0].styles.is_empty());
		assert_eq!(got[4].links, [(0..4, "https://a.b".to_owned())]);
	}

	#[test]
	fn lines_read_output_longer_than_the_screen_and_an_unterminated_tail() {
		let mut ansi: String = (0..30).fold(String::new(), |mut s, i| {
			let _ = writeln!(s, "line {i}");
			s
		});
		ansi.push_str("tail");
		let got = lines(&ansi);
		assert_eq!(got.len(), 31);
		assert_eq!(got[0].text, "line 0");
		assert_eq!(got[29].text, "line 29");
		assert_eq!(got[30].text, "tail");
		assert!(lines("").is_empty());
	}

	#[test]
	fn find_walks_children_depth_first() {
		let tree = json!({"k": "col", "c": [{"k": "text", "p": {"n": 1}}, {"k": "row", "c": [{"k": "text", "p": {"n": 2}}]}]});
		let found: Vec<_> = find(&tree, "text")
			.iter()
			.map(|n| n["p"]["n"].clone())
			.collect();
		assert_eq!(found, [1, 2]);
	}
}
