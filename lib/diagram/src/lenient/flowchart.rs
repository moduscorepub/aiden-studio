//! Repairs for flowchart labels and subgraph ids mermaid rejects.
//!
//! Mermaid's flowchart lexer reserves `"`, `(`, `)`, `[`, `]`, `{`, `}`, `|`
//! and an `@` right after a word (`name@rev`) in unquoted node, subgraph and
//! edge labels, and the edge's own stroke character (`.` in `-. … .->`) in an
//! inline edge label. [`repair`] quotes labels holding them (their `"` as
//! `#quot;`) and moves such inline labels into pipe labels:
//!
//! ```text
//! A[locals() builtin]                   A["locals() builtin"]
//! A -->|_client()| B              →     A -->|"_client()"| B
//! subgraph S [Node (Linux)]             subgraph S ["Node (Linux)"]
//! E -. via agent.py .-> A               E -.->|"via agent.py"| A
//! ```
//!
//! A node label ends at the first closing bracket of its shape that the
//! statement can go on after (a link, `&`, `:::`, `;` or the line's end), so
//! `J[run (MAX=5)]` and `X[list[] of]` keep their brackets as text.
//!
//! A subgraph id with spaces can be declared but not linked to; it gets
//! underscores for spaces wherever a node stands:
//!
//! ```text
//! subgraph Remote Host [Sandbox]        subgraph Remote_Host [Sandbox]
//! Remote Host --> Harness         →     Remote_Host --> Harness
//! ```

use std::ops::Range;

use super::{header, keyword, starts_with_word};
use crate::{Edit, apply_edits};

/// Node shapes as their opening bracket and the brackets that close it,
/// longest opening first, as mermaid's lexer tries them.
const SHAPES: &[(&str, &[&str])] = &[
	("(((", &[")))"]),
	("((", &["))"]),
	("([", &["])"]),
	("[[", &["]]"]),
	("[(", &[")]"]),
	("[/", &["/]", "\\]"]),
	("[\\", &["\\]", "/]"]),
	("{{", &["}}"]),
	("[", &["]"]),
	("(", &[")"]),
	("{", &["}"]),
	(">", &["]"]),
];

/// Statements without node or edge labels.
const UNLABELED: &[&str] = &[
	"end",
	"classDef",
	"class",
	"style",
	"linkStyle",
	"click",
	"direction",
	"accTitle",
	"accDescr",
];

/// Link strokes an id ends before and a node label's end may be followed by.
const STROKES: [&str; 4] = ["--", "==", "-.", "~~"];

/// Stroke of a link with an inline label: `--`, `==` or `-.`.
#[derive(Clone, Copy)]
enum Stroke {
	Normal,
	Thick,
	Dotted,
}

/// `source` with every flowchart label mermaid rejects unquoted quoted and
/// every subgraph id with spaces joined; `None` when `source` is no flowchart
/// or needs neither.
pub fn repair(source: &str) -> Option<String> {
	let header = header(source)?;
	let kind = &source[header.clone()];
	if !starts_with_word(kind, "flowchart") && !starts_with_word(kind, "graph") {
		return None;
	}
	let lines = || {
		let mut line_start = header.end;
		xutf::lines_str(&source[header.end..], xutf::LineEnds::Lf).map(move |line| {
			let line = line.with_end();
			let start = line_start;
			line_start += line.len();
			start..start + line.trim_end().len()
		})
	};
	let spaced = lines()
		.filter_map(|line| {
			let text = source[line].trim_start();
			let rest = &text[keyword(text, "subgraph")?..];
			let id = rest.find('[').map_or(rest, |open| &rest[..open]).trim_end();
			(id.contains(char::is_whitespace) && !id.contains('"'))
				.then(|| (id, id.split_whitespace().collect::<Vec<_>>().join("_")))
		})
		.collect();
	let mut repair = Repair { source, spaced, edits: Vec::new() };
	for line in lines() {
		repair.statements(line);
	}
	if repair.edits.is_empty() {
		return None;
	}
	let mut repaired = source.to_owned();
	apply_edits(&mut repaired, repair.edits);
	Some(repaired)
}

/// One pass over a flowchart's statements, collecting [`Edit`]s.
struct Repair<'a> {
	source: &'a str,
	/// Subgraph ids with spaces and the ids they become.
	spaced: Vec<(&'a str, String)>,
	edits:  Vec<Edit>,
}

impl Repair<'_> {
	/// Repairs the `;`-separated statements of the line `range`.
	fn statements(&mut self, range: Range<usize>) {
		let end = range.end;
		let mut pos = range.start;
		loop {
			pos = self.skip_space(pos, end);
			let rest = &self.source[pos..end];
			if rest.is_empty() || rest.starts_with("%%") {
				return;
			}
			if let Some(n) = keyword(rest, "subgraph") {
				return self.subgraph(pos + n..end);
			}
			if UNLABELED.iter().any(|word| starts_with_word(rest, word)) {
				return;
			}
			pos = self.chain(pos, end);
			match self.source[pos..end].find(';') {
				Some(at) => pos += at + 1,
				None => return,
			}
		}
	}

	/// Repairs the subgraph whose id starts `range`: joins a spaced id and
	/// quotes its bracketed title (`subgraph id [title]`). A spaced id without
	/// a title (`subgraph Remote Host`) keeps its words as the title.
	fn subgraph(&mut self, range: Range<usize>) {
		let text = &self.source[range.clone()];
		let open = text.find('[').filter(|_| text.ends_with(']'));
		let id = open.map_or(text, |open| &text[..open]).trim_end();
		if let Some((_, joined)) = self.spaced.iter().find(|(spaced, _)| *spaced == id) {
			let title = match open {
				Some(_) => String::new(),
				None if needs_quotes(id) => format!(" [{}]", quoted(id)),
				None => format!(" [{id}]"),
			};
			let at = range.start..range.start + id.len();
			self
				.edits
				.push(Edit { at, text: format!("{joined}{title}") });
		}
		if let Some(open) = open {
			self.quote(range.start + open + 1..range.end - 1);
		}
	}

	/// Repairs the nodes and links of the statement at `pos` (`A[x] --> B & C`)
	/// and returns where they end.
	fn chain(&mut self, mut pos: usize, end: usize) -> usize {
		loop {
			pos = self.node(pos, end);
			pos = self.skip_space(pos, end);
			if self.source[pos..end].starts_with('&') {
				pos += 1;
				continue;
			}
			match self.link(pos, end) {
				Some(next) => pos = next,
				None => return pos,
			}
		}
	}

	/// Repairs the node at `pos` (`id`, `id[label]`, `id:::class`) and returns
	/// where it ends.
	fn node(&mut self, pos: usize, end: usize) -> usize {
		let pos = self.skip_space(pos, end);
		let rest = &self.source[pos..end];
		if let Some((id, joined)) = self
			.spaced
			.iter()
			.find(|(id, _)| rest.starts_with(id) && continues(&rest[id.len()..]))
		{
			let at = pos..pos + id.len();
			self
				.edits
				.push(Edit { at: at.clone(), text: joined.clone() });
			return self.skip_class(at.end, end);
		}
		let id_end = pos + id_len(rest);
		if id_end == pos {
			return pos;
		}
		let rest = &self.source[id_end..end];
		let Some(&(open, closers)) = SHAPES.iter().find(|(open, _)| rest.starts_with(open)) else {
			return self.skip_class(id_end, end);
		};
		let label = id_end + open.len();
		let mut at = label;
		while let Some(c) = self.source[at..end].chars().next() {
			let rest = &self.source[at..end];
			if let Some(close) = closers.iter().find(|close| rest.starts_with(*close))
				&& continues(&rest[close.len()..])
			{
				self.quote(label..at);
				return self.skip_class(at + close.len(), end);
			}
			at += c.len_utf8();
		}
		id_end
	}

	/// Repairs the link at `pos` (`-->`, `-->|label|`, `-- label -->`) and
	/// returns where it ends; `None` when no link starts there.
	fn link(&mut self, pos: usize, end: usize) -> Option<usize> {
		let rest = &self.source[pos..end];
		let head = usize::from(
			rest.starts_with(['<', 'o', 'x']) && rest[1..].starts_with(['-', '=', '.', '~']),
		);
		let body = &rest[head..];
		let run = |c: char| body.len() - body.trim_start_matches(c).len();
		let stroke = match body.as_bytes() {
			[b'~', ..] if run('~') >= 3 => return Some(self.pipe_label(pos + head + run('~'), end)),
			[b'-', b'.', ..] => {
				let dots = run_of(&body[1..], '.');
				let after = &body[1 + dots..];
				if let Some(tail) = after.strip_prefix('-') {
					let tip = usize::from(tail.starts_with(['>', 'x', 'o']));
					return Some(self.pipe_label(pos + head + 2 + dots + tip, end));
				}
				Stroke::Dotted
			},
			[b'-', b'-', ..] | [b'=', b'=', ..] => {
				let (stroke, c) = if body.starts_with('-') {
					(Stroke::Normal, '-')
				} else {
					(Stroke::Thick, '=')
				};
				let n = run(c);
				let tip = usize::from(body[n..].starts_with(['>', 'x', 'o']));
				if n > 2 || tip > 0 {
					return Some(self.pipe_label(pos + head + n + tip, end));
				}
				stroke
			},
			_ => return None,
		};
		self.inline_label(pos, head, stroke, end)
	}

	/// Repairs the link at `pos` whose inline label (`-- label -->`) follows
	/// its `head` tip (`<`, `o`, `x`, if any) and two-character opening: one
	/// holding reserved characters or the link's stroke becomes a quoted pipe
	/// label (`-->|"label"|`). Returns where the link ends; `None` when it
	/// never closes.
	fn inline_label(
		&mut self,
		pos: usize,
		head: usize,
		stroke: Stroke,
		end: usize,
	) -> Option<usize> {
		let text = pos + head + 2;
		let (close_at, close) = (text..end).find_map(|at| {
			let rest = self.source.get(at..end)?;
			let len = match stroke {
				Stroke::Normal => closing(rest, '-'),
				Stroke::Thick => closing(rest, '='),
				Stroke::Dotted => {
					let dots = run_of(rest, '.');
					(dots > 0 && rest[dots..].starts_with('-'))
						.then(|| dots + 1 + usize::from(rest[dots + 1..].starts_with(['>', 'x', 'o'])))
				},
			}?;
			Some((at, len))
		})?;
		let label = self.source[text..close_at].trim();
		let stray = match stroke {
			Stroke::Normal => label.contains("--"),
			Stroke::Thick => label.contains('='),
			Stroke::Dotted => label.contains('.'),
		};
		if needs_quotes(label) || stray {
			let tip = &self.source[pos..pos + head];
			let dash = if matches!(stroke, Stroke::Dotted) {
				"-"
			} else {
				""
			};
			let tail = &self.source[close_at..close_at + close];
			self.edits.push(Edit {
				at:   pos..close_at + close,
				text: format!("{tip}{dash}{tail}|{}|", quoted(label)),
			});
		}
		Some(close_at + close)
	}

	/// Quotes the pipe label (`|label|`) at `pos`, if any, and returns where
	/// the link it belongs to ends.
	fn pipe_label(&mut self, pos: usize, end: usize) -> usize {
		let start = self.skip_space(pos, end);
		let Some(close) = self.source[start..end]
			.strip_prefix('|')
			.and_then(|rest| rest.find('|'))
		else {
			return pos;
		};
		self.quote(start + 1..start + 1 + close);
		start + 2 + close
	}

	/// Quotes the label `range` when mermaid rejects it unquoted.
	fn quote(&mut self, range: Range<usize>) {
		let label = &self.source[range.clone()];
		if needs_quotes(label) {
			self.edits.push(Edit { at: range, text: quoted(label) });
		}
	}

	/// Past the `:::class` at `pos`, if any.
	fn skip_class(&self, pos: usize, end: usize) -> usize {
		match self.source[pos..end].strip_prefix(":::") {
			Some(class) => {
				end - class
					.trim_start_matches(|c: char| !c.is_whitespace() && c != '&' && c != ';')
					.len()
			},
			None => pos,
		}
	}

	/// Past the whitespace at `pos`.
	fn skip_space(&self, pos: usize, end: usize) -> usize {
		end - self.source[pos..end].trim_start().len()
	}
}

/// Length of the link end `rest` starts with: two or more `stroke`s and a
/// tip or third stroke (`-->`, `---`, `==>`).
fn closing(rest: &str, stroke: char) -> Option<usize> {
	let n = run_of(rest, stroke);
	if n < 2 {
		return None;
	}
	if rest[n..].starts_with(['>', 'x', 'o']) {
		Some(n + 1)
	} else {
		(n >= 3).then_some(n)
	}
}

/// Number of `c`s `text` starts with.
fn run_of(text: &str, c: char) -> usize {
	text.len() - text.trim_start_matches(c).len()
}

/// Whether a node can end right before `rest`: at the end of the statement, or
/// before `&`, `:::` or a link.
fn continues(rest: &str) -> bool {
	let rest = rest.trim_start();
	let tip = usize::from(rest.starts_with(['<', 'o', 'x']));
	rest.is_empty()
		|| rest.starts_with([';', '&'])
		|| rest.starts_with(":::")
		|| STROKES.iter().any(|stroke| rest[tip..].starts_with(stroke))
}

/// Length of the node id `text` starts with: up to whitespace, a bracket,
/// `&`, `;`, `:`, `|`, `@`, `"` or a link.
fn id_len(text: &str) -> usize {
	text
		.char_indices()
		.find(|&(at, c)| {
			c.is_whitespace()
				|| "[](){}<>&;:|@\"".contains(c)
				|| STROKES.iter().any(|stroke| text[at..].starts_with(stroke))
		})
		.map_or(text.len(), |(at, _)| at)
}

/// Whether mermaid rejects `label` unquoted: it is no quoted string and holds
/// a reserved character.
fn needs_quotes(label: &str) -> bool {
	let label = label.trim();
	let quoted = label.len() >= 2 && label.starts_with('"') && label.ends_with('"');
	!quoted && label.contains(['"', '(', ')', '[', ']', '{', '}', '|', '@'])
}

/// `label` trimmed as a quoted string, its `"`s as `#quot;`.
fn quoted(label: &str) -> String {
	format!("\"{}\"", label.trim().replace('"', "#quot;"))
}
