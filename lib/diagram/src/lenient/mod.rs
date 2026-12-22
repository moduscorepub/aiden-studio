//! Repairs for diagrams mermaid rejects although their intent is plain.
//!
//! [`render`](crate::render) tries [`repair`] only after mermaid fails to
//! parse a source, and keeps the original error when the repaired source fails
//! too. Each repair rewrites the source, in mermaid's own syntax, into what its
//! author evidently meant:
//!
//! - sequence diagrams ([`sequence`]): participant ids mermaid reads as
//!   keywords, and `;` or line breaks inside message and note text;
//! - flowcharts ([`flowchart`]): node, subgraph and edge labels that hold
//!   characters mermaid reserves, unquoted.

mod flowchart;
mod sequence;

use std::ops::Range;

/// `source` repaired for its diagram type; `None` when no repair applies.
pub fn repair(source: &str) -> Option<String> {
	sequence::repair(source).or_else(|| flowchart::repair(source))
}

/// The trimmed line naming `source`'s diagram type: the first one past front
/// matter and `%%` comments.
fn header(source: &str) -> Option<Range<usize>> {
	let mut offset = 0;
	let mut front_matter = false;
	for (index, line) in xutf::lines_str(source, xutf::LineEnds::Lf).enumerate() {
		let line = line.with_end();
		let start = offset;
		offset += line.len();
		let text = line.trim();
		if front_matter {
			front_matter = text != "---";
		} else if index == 0 && text == "---" {
			front_matter = true;
		} else if !text.is_empty() && !text.starts_with("%%") {
			let lead = start + line.len() - line.trim_start().len();
			return Some(lead..lead + text.len());
		}
	}
	None
}

/// Length of `word` (ignoring ASCII case) and the whitespace after it when
/// `text` starts with both.
fn keyword(text: &str, word: &str) -> Option<usize> {
	let head = text.get(..word.len())?;
	let rest = &text[word.len()..];
	let gap = rest.len() - rest.trim_start().len();
	(head.eq_ignore_ascii_case(word) && gap > 0).then_some(word.len() + gap)
}

/// Whether `text` starts with `word`, ignoring ASCII case, and no letter,
/// digit or `_` follows: how mermaid's lexers match keywords.
fn starts_with_word(text: &str, word: &str) -> bool {
	text
		.get(..word.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(word))
		&& !text[word.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}
