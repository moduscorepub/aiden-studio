//! How a file is laid out (indentation, separators, quotes, trailing commas,
//! line endings), read from its tree, and values written that way.

use std::fmt::Write as _;

use serde_json::Value as Json;

use super::read::is_ident;
use crate::{Format, Node, NodeId, Tree, Value};

/// The layout new text copies.
pub(super) struct Style {
	/// `\n` or `\r\n`.
	pub nl:       &'static str,
	/// One indentation level.
	pub unit:     String,
	/// Between a key and its value (`": "`).
	pub colon:    String,
	/// After a comma inside a one-line container (`" "`).
	pub space:    String,
	/// One-line maps pad their braces (`{ "a": 1 }`).
	pub pad_map:  bool,
	/// One-line lists pad their brackets.
	pub pad_list: bool,
	/// Multi-line containers end with a comma (JSONC and JSON5 only).
	pub trailing: bool,
	/// The quote strings are written with (JSON5 may use `'`).
	pub quote:    char,
	/// Keys are written unquoted when they can be (JSON5).
	pub bare:     bool,
}

/// How many strings and keys decide quote style.
const SAMPLES: u32 = 64;

impl Style {
	/// The layout of `text`, which `tree` was parsed from.
	pub fn detect(tree: &Tree, text: &str) -> Self {
		let json5 = tree.format == Format::Json5;
		let nl = match text.find('\n') {
			Some(i) if i > 0 && text.as_bytes()[i - 1] == b'\r' => "\r\n",
			_ => "\n",
		};
		let (mut unit, mut colon, mut space) = (None, None, None);
		let (mut pad_map, mut pad_list, mut trailing) = (None, None, None);
		let (mut single, mut double, mut bare, mut quoted) = (0u32, 0u32, 0u32, 0u32);
		let allows_trailing = matches!(tree.format, Format::Jsonc | Format::Json5);
		for id in tree.ids() {
			let n = tree.node(id);
			if json5 && single + double < SAMPLES {
				if matches!(n.value, Value::Str(_)) {
					match text.as_bytes()[n.span.start] {
						b'\'' => single += 1,
						_ => double += 1,
					}
				}
				if let Some(k) = &n.key {
					match text.as_bytes().get(k.span.start) {
						Some(b'\'') => {
							single += 1;
							quoted += 1;
						},
						Some(b'"') => {
							double += 1;
							quoted += 1;
						},
						_ => bare += 1,
					}
				}
			}
			if colon.is_none()
				&& let Some(k) = &n.key
				&& let Some(gap) = text.get(k.span.end..n.span.start)
				&& is_colon(gap)
			{
				colon = Some(gap.to_owned());
			}
			let stream_root = tree.stream && id == NodeId::ROOT;
			if n.children.is_empty() || stream_root {
				continue;
			}
			let first = tree.node(n.children[0]);
			if n.inline {
				let pad = text.as_bytes().get(n.span.start + 1) == Some(&b' ');
				let slot = if n.value == Value::Map {
					&mut pad_map
				} else {
					&mut pad_list
				};
				slot.get_or_insert(pad);
				if space.is_none()
					&& let [_, second, ..] = n.children[..]
					&& let Some(comma) = comma_after(text, first.span.end)
					&& let Some(gap) = text.get(comma + 1..block_start(tree.node(second)))
					&& gap.bytes().all(|b| b == b' ' || b == b'\t')
				{
					space = Some(gap.to_owned());
				}
			} else {
				if unit.is_none() && starts_line(text, block_start(first)) {
					let inner = indent_at(text, first.entry.start);
					let outer = indent_at(text, n.span.start);
					if inner.len() > outer.len() && inner.starts_with(outer) {
						unit = Some(inner[outer.len()..].to_owned());
					}
				}
				if trailing.is_none() {
					let last = tree.node(*n.children.last().expect("children"));
					trailing = Some(allows_trailing && comma_after(text, last.span.end).is_some());
				}
			}
			let decided = unit.is_some()
				&& colon.is_some()
				&& space.is_some()
				&& pad_map.is_some()
				&& pad_list.is_some()
				&& trailing.is_some();
			if decided && (!json5 || single + double >= SAMPLES) {
				break;
			}
		}
		let unit = unit.unwrap_or_else(|| {
			if text.contains("\n\t") {
				"\t".to_owned()
			} else {
				"  ".to_owned()
			}
		});
		Self {
			nl,
			unit,
			colon: colon.unwrap_or_else(|| ": ".to_owned()),
			space: space.unwrap_or_else(|| " ".to_owned()),
			pad_map: pad_map.unwrap_or(false),
			pad_list: pad_list.unwrap_or(false),
			trailing: trailing.unwrap_or(false),
			quote: if json5 && single > double { '\'' } else { '"' },
			bare: json5 && bare > quoted,
		}
	}

	/// `v` written at a line indented by `indent`: on one line when
	/// `inline`, else one member or item per line.
	pub fn json(&self, v: &Json, indent: &str, inline: bool) -> String {
		let mut out = String::new();
		self.write(&mut out, v, indent, inline);
		out
	}

	fn write(&self, out: &mut String, v: &Json, indent: &str, inline: bool) {
		match v {
			Json::Null => out.push_str("null"),
			Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
			Json::Number(n) => out.push_str(&n.to_string()),
			Json::String(s) => quote(out, s, self.quote),
			Json::Array(items) => {
				self.container(
					out,
					('[', ']'),
					self.pad_list,
					items.len(),
					indent,
					inline,
					|out, i, ind| {
						self.write(out, &items[i], ind, inline);
					},
				);
			},
			Json::Object(map) => {
				let members: Vec<_> = map.iter().collect();
				self.container(
					out,
					('{', '}'),
					self.pad_map,
					members.len(),
					indent,
					inline,
					|out, i, ind| {
						let (k, v) = members[i];
						out.push_str(&Self::key(k, self.bare, self.quote));
						out.push_str(&self.colon);
						self.write(out, v, ind, inline);
					},
				);
			},
		}
	}

	#[expect(clippy::too_many_arguments, reason = "one writer for maps and lists")]
	fn container(
		&self,
		out: &mut String,
		(open, close): (char, char),
		pad: bool,
		len: usize,
		indent: &str,
		inline: bool,
		mut item: impl FnMut(&mut String, usize, &str),
	) {
		out.push(open);
		if len == 0 {
			out.push(close);
			return;
		}
		if inline {
			if pad {
				out.push(' ');
			}
			for i in 0..len {
				if i > 0 {
					out.push(',');
					out.push_str(&self.space);
				}
				item(out, i, indent);
			}
			if pad {
				out.push(' ');
			}
		} else {
			let inner = format!("{indent}{}", self.unit);
			for i in 0..len {
				if i > 0 {
					out.push(',');
				}
				out.push_str(self.nl);
				out.push_str(&inner);
				item(out, i, &inner);
			}
			if self.trailing {
				out.push(',');
			}
			out.push_str(self.nl);
			out.push_str(indent);
		}
		out.push(close);
	}

	/// A key: bare when `bare` allows and it is an identifier, else quoted
	/// with `q`.
	pub fn key(name: &str, bare: bool, q: char) -> String {
		if bare && is_ident(name) {
			name.to_owned()
		} else {
			let mut out = String::with_capacity(name.len() + 2);
			quote(&mut out, name, q);
			out
		}
	}
}

/// `s` quoted with `q`, escaped as JSON (and JSON5 for `'`).
pub(super) fn quote(out: &mut String, s: &str, q: char) {
	out.push(q);
	for c in s.chars() {
		match c {
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			'\u{8}' => out.push_str("\\b"),
			'\u{c}' => out.push_str("\\f"),
			c if c == q => {
				out.push('\\');
				out.push(c);
			},
			c if c < ' ' || c == '\u{7f}' => {
				let _ = write!(out, "\\u{:04x}", c as u32);
			},
			c => out.push(c),
		}
	}
	out.push(q);
}

/// Whether `gap` is a key–value separator on one line (` : `).
fn is_colon(gap: &str) -> bool {
	let t = gap.trim_matches([' ', '\t']);
	t == ":"
}

/// Where a node's block starts: its first comment above, else its entry.
pub(super) fn block_start(n: &Node) -> usize {
	n.comments
		.before
		.first()
		.map_or(n.entry.start, |c| c.span.start)
}

/// The start of the line holding `pos`.
pub(super) fn line_start(text: &str, pos: usize) -> usize {
	text[..pos].rfind('\n').map_or(0, |i| i + 1)
}

/// The whitespace that starts the line holding `pos`.
pub(super) fn indent_at(text: &str, pos: usize) -> &str {
	let ls = line_start(text, pos);
	let rest = &text[ls..];
	&rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// Whether only whitespace precedes `pos` on its line.
pub(super) fn starts_line(text: &str, pos: usize) -> bool {
	text[line_start(text, pos)..pos]
		.bytes()
		.all(|b| b == b' ' || b == b'\t')
}

/// The comma after a value ending at `from`, past whitespace and comments.
pub(super) fn comma_after(text: &str, from: usize) -> Option<usize> {
	let b = text.as_bytes();
	let mut p = from;
	loop {
		match b.get(p)? {
			b' ' | b'\t' | b'\r' | b'\n' => p += 1,
			b',' => return Some(p),
			b'/' if b.get(p + 1) == Some(&b'/') => {
				p = text[p..].find('\n').map_or(text.len(), |i| p + i);
			},
			b'/' if b.get(p + 1) == Some(&b'*') => {
				p = text[p + 2..].find("*/").map(|i| p + 4 + i)?;
			},
			_ => return None,
		}
	}
}
