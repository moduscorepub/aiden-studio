//! Edits on INI, properties and dotenv text, answered with line-level
//! splices.

use std::{fmt::Write as _, ops::Range};

use serde_json::Value as Json;

use super::parse::{self, is_blank, is_marker, line_at, line_at_start};
use crate::{EditError, Format, New, Node, NodeId, Op, Splice, Tree, Value};

/// The splices that carry out `op` on `text`.
pub(super) fn edit(tree: &Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
	if !tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	let ed =
		Ed { tree, text, format: tree.format, nl: if text.contains("\r\n") { "\r\n" } else { "\n" } };
	match *op {
		Op::Set { node, value } => ed.set(node, value),
		Op::Rename { node, key } => ed.rename(node, key),
		Op::Insert { parent, index, key, value } => ed.insert(parent, index, key, value),
		Op::Remove { node } => ed.remove(node),
		Op::Move { node, index } => Ok(ed.move_to(node, index)?),
		Op::Comment { node, text } => ed.comment(node, text),
	}
}

/// Values are text in these formats.
pub(super) const TEXT_ONLY: &str = "values here are text: no maps or lists";
/// INI sections hold keys only.
pub(super) const NO_NESTING: &str = "INI sections cannot hold maps or lists";

/// A value to write: text to quote and escape, or raw syntax.
enum Text {
	Plain(String),
	Raw(String),
}

/// How a new entry is written, copied from its neighbours.
struct Style {
	indent: String,
	/// What comes before the key (`export ` in dotenv).
	prefix: String,
	sep:    String,
	quote:  Option<u8>,
	/// The column the separator character aligns at, and that character
	/// with what follows it.
	align:  Option<(usize, String)>,
}

impl Style {
	/// The line (break excluded) for `key` (escaped) and `value` (encoded).
	fn line(&self, key: &str, value: &str) -> String {
		let mut out = format!("{}{}{key}", self.indent, self.prefix);
		match &self.align {
			Some((col, rest)) => {
				let pad = col.saturating_sub(out.chars().count()).max(1);
				out.extend(std::iter::repeat_n(' ', pad));
				out.push_str(rest);
			},
			None => out.push_str(&self.sep),
		}
		out.push_str(value);
		if value.is_empty() {
			out.truncate(out.trim_end_matches([' ', '\t']).len());
		}
		out
	}
}

/// Edit context.
struct Ed<'a> {
	tree:   &'a Tree,
	text:   &'a str,
	format: Format,
	nl:     &'static str,
}

impl<'a> Ed<'a> {
	fn node(&self, id: NodeId) -> Result<&'a Node, EditError> {
		self.tree.get(id).ok_or(EditError::Missing)
	}

	/// A map member (anything but the root).
	fn member(&self, id: NodeId) -> Result<&'a Node, EditError> {
		self.node(id).and_then(|n| {
			if n.key.is_some() {
				Ok(n)
			} else {
				Err(EditError::Missing)
			}
		})
	}

	const fn is_section(node: &Node) -> bool {
		matches!(node.value, Value::Map) && node.parent.is_some()
	}

	/// After the line holding `pos` (its line break included).
	fn line_next(&self, pos: usize) -> usize {
		line_at(self.text, line_at_start(self.text, pos)).next
	}

	const fn ends_nl(&self, pos: usize) -> bool {
		pos > 0 && self.text.as_bytes()[pos - 1] == b'\n'
	}

	/// The length of the line break ending just before `pos`.
	fn nl_before(&self, pos: usize) -> usize {
		let head = &self.text[..pos];
		if head.ends_with("\r\n") {
			2
		} else {
			usize::from(head.ends_with('\n'))
		}
	}

	fn is_blank_line(&self, start: usize) -> bool {
		let line = line_at(self.text, start);
		self.text.as_bytes()[line.start..line.end]
			.iter()
			.all(|&b| is_blank(b))
	}

	/// A node's whole lines: its comments above through its entry's (a
	/// section: its body's) last line break.
	fn block(&self, node: &Node) -> Range<usize> {
		let first = node
			.comments
			.before
			.first()
			.map_or(node.entry.start, |c| c.span.start);
		line_at_start(self.text, first)..self.line_next(node.entry.end)
	}

	/// The quote a value is written in.
	fn quote_of(&self, node: &Node) -> Option<u8> {
		if self.format == Format::Properties {
			return None;
		}
		let raw = self.text[node.span.clone()].as_bytes();
		match raw.first() {
			Some(&q @ (b'"' | b'\'')) if raw.len() >= 2 && raw[raw.len() - 1] == q => Some(q),
			_ => None,
		}
	}

	/// Whether a member's value has no separator before it (a bare key).
	fn is_bare(node: &Node) -> bool {
		node
			.key
			.as_ref()
			.is_some_and(|k| node.span.start == k.span.end)
	}

	/// The key-value members of `parent`.
	fn entries(&self, parent: &Node) -> Vec<&'a Node> {
		parent
			.children
			.iter()
			.map(|&c| self.tree.node(c))
			.filter(|n| matches!(n.value, Value::Str(_)))
			.collect()
	}

	/// The root's sections.
	fn sections(&self) -> Vec<&'a Node> {
		self
			.tree
			.root()
			.children
			.iter()
			.map(|&c| self.tree.node(c))
			.filter(|n| Self::is_section(n))
			.collect()
	}

	fn text_of(&self, value: New<'_>) -> Result<Text, EditError> {
		Ok(match value {
			New::Null => Text::Plain(String::new()),
			New::Bool(b) => Text::Plain(b.to_string()),
			New::Int(i) => Text::Plain(i.to_string()),
			New::Float(f) => Text::Plain(f.to_string()),
			New::Str(s) => Text::Plain(s.to_owned()),
			New::Literal(raw) => Text::Raw(self.literal(raw)?),
			New::Map | New::List => return Err(EditError::Unsupported(TEXT_ONLY)),
			New::Json(json) => Text::Plain(json_text(json).ok_or(EditError::Unsupported(TEXT_ONLY))?),
		})
	}

	/// `raw` if it parses as exactly one value.
	fn literal(&self, raw: &str) -> Result<String, EditError> {
		let probe = if self.format == Format::Ini {
			format!("k = {raw}")
		} else {
			format!("k={raw}")
		};
		let tree = parse::parse(&probe, self.format);
		let ok = tree.errors.is_empty()
			&& tree.root().children.len() == 1
			&& tree.root().children.iter().all(|&c| {
				let n = tree.node(c);
				n.comments.after.is_none() && probe[n.span.clone()] == *raw
			});
		if ok {
			Ok(raw.to_owned())
		} else {
			Err(EditError::Invalid(format!("`{raw}` is not a valid {} value", self.format.name())))
		}
	}

	fn encode(&self, s: &str, quote: Option<u8>) -> String {
		match self.format {
			Format::Ini => encode_ini(s, quote),
			Format::Properties => encode_props(s, false, self.text.contains("\\u")),
			_ => encode_env(s, quote),
		}
	}

	/// `key` as written in an entry.
	fn encode_key(&self, key: &str) -> Result<String, EditError> {
		let ok = match self.format {
			Format::Ini => {
				!key.is_empty()
					&& !key.contains(['\n', '\r', '='])
					&& !key.starts_with(['[', ';', '#', ' ', '\t'])
					&& !key.ends_with([' ', '\t', ':'])
					&& !key.contains(": ")
					&& !key.contains(":\t")
					&& !has_inline_comment(key)
			},
			Format::Properties => return Ok(encode_props(key, true, self.text.contains("\\u"))),
			_ => {
				!key.is_empty()
					&& key
						.bytes()
						.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
			},
		};
		if ok {
			Ok(key.to_owned())
		} else {
			Err(EditError::Invalid(format!("`{key}` cannot be a key here")))
		}
	}

	/// The marker comments are written with: the one the file uses, else
	/// the format's.
	fn marker(&self) -> &'a str {
		let mut pos = 0;
		while pos < self.text.len() {
			let line = line_at(self.text, pos);
			let rest = self.text[line.start..line.end].trim_start_matches([' ', '\t']);
			if let Some(&b) = rest.as_bytes().first()
				&& is_marker(self.format, b)
			{
				return &rest[..1];
			}
			pos = line.next;
		}
		self.format.comment().unwrap_or("#")
	}

	/// The separator between `node`'s key and value.
	fn sep_of(&self, node: &Node) -> Option<&'a str> {
		let key = node.key.as_ref()?;
		(!Self::is_bare(node)).then(|| &self.text[key.span.end..node.span.start])
	}

	/// How an entry inserted at `index` among `parent`'s members is written.
	fn style(&self, parent: NodeId, index: usize) -> Style {
		let siblings = self.entries(self.tree.node(parent));
		let index = index.min(siblings.len());
		let tmpl = index
			.checked_sub(1)
			.and_then(|i| siblings.get(i))
			.or_else(|| siblings.get(index))
			.or_else(|| siblings.first())
			.copied();
		let indent_from = tmpl.or_else(|| {
			(parent != NodeId::ROOT)
				.then(|| {
					self
						.sections()
						.into_iter()
						.flat_map(|s| self.entries(s))
						.next()
				})
				.flatten()
		});
		let indent = indent_from.map_or_else(String::new, |n| {
			self.text[line_at_start(self.text, n.entry.start)..n.entry.start].to_owned()
		});
		let prefix = tmpl
			.and_then(|n| Some(self.text[n.entry.start..n.key.as_ref()?.span.start].to_owned()))
			.unwrap_or_default();
		let any = self.tree.ids().map(|id| self.tree.node(id));
		let sep = tmpl
			.into_iter()
			.chain(siblings.iter().copied())
			.chain(any.filter(|n| matches!(n.value, Value::Str(_))))
			.find_map(|n| self.sep_of(n))
			.unwrap_or(match self.format {
				Format::Ini => " = ",
				_ => "=",
			})
			.to_owned();
		let quote = tmpl.and_then(|n| self.quote_of(n));
		Style { indent, prefix, align: self.align(&siblings), sep, quote }
	}

	/// The separator column when `siblings` align theirs (two or more keys
	/// of different widths, separators in one column), with the separator
	/// character and what follows it.
	fn align(&self, siblings: &[&Node]) -> Option<(usize, String)> {
		let mut col = None;
		let mut widths = Vec::new();
		let mut rest = None;
		for n in siblings {
			let Some(sep) = self.sep_of(n) else { continue };
			let Some(at) = sep.find(['=', ':']) else {
				continue;
			};
			let key = n.key.as_ref()?;
			let start = line_at_start(self.text, n.entry.start);
			let width = self.text[start..key.span.end].chars().count();
			let c = width + sep[..at].chars().count();
			if col.is_some_and(|col| col != c) {
				return None;
			}
			col = Some(c);
			widths.push(width);
			rest.get_or_insert_with(|| sep[at..].to_owned());
		}
		let distinct = widths.iter().any(|&w| w != widths[0]);
		(widths.len() >= 2 && distinct).then_some((col?, rest?))
	}

	fn set(&self, id: NodeId, value: New<'_>) -> Result<Vec<Splice>, EditError> {
		let node = self.member(id)?;
		let Value::Str(cur) = &node.value else {
			let same = match value {
				New::Json(json) => *json == self.tree.to_json(id),
				New::Map => node.children.is_empty(),
				_ => false,
			};
			return if same {
				Ok(Vec::new())
			} else {
				Err(EditError::Unsupported(NO_NESTING))
			};
		};
		let raw = match self.text_of(value)? {
			Text::Plain(s) if s == *cur => return Ok(Vec::new()),
			Text::Plain(s) => self.encode(&s, self.quote_of(node)),
			Text::Raw(r) if r == self.text[node.span.clone()] => return Ok(Vec::new()),
			Text::Raw(r) => r,
		};
		let bytes = self.text.as_bytes();
		let mut range = node.span.clone();
		let mut text = String::new();
		if range.is_empty() {
			let parent = node.parent.unwrap_or(NodeId::ROOT);
			let sep = self.style(parent, 0).sep;
			if Self::is_bare(node) {
				text.push_str(if raw.is_empty() { sep.trim_end() } else { &sep });
			} else if range.start > 0
				&& matches!(bytes[range.start - 1], b'=' | b':')
				&& sep.ends_with([' ', '\t'])
				&& !raw.is_empty()
			{
				text.push(' ');
			}
			text.push_str(&raw);
			if range.start < bytes.len()
				&& !raw.is_empty()
				&& !matches!(bytes[range.start], b'\r' | b'\n')
				&& !is_blank(bytes[range.start])
			{
				text.push(' ');
			}
		} else {
			if raw.is_empty()
				&& line_at(self.text, line_at_start(self.text, range.end)).end == range.end
			{
				let floor = node.key.as_ref().map_or(0, |k| k.span.end);
				while range.start > floor && is_blank(bytes[range.start - 1]) {
					range.start -= 1;
				}
			}
			text = raw;
		}
		Ok(vec![Splice { range, text }])
	}

	fn rename(&self, id: NodeId, key: &str) -> Result<Vec<Splice>, EditError> {
		let node = self.member(id)?;
		let old = node.key.as_ref().ok_or(EditError::Missing)?;
		if old.name == key {
			return Ok(Vec::new());
		}
		let parent = node.parent.unwrap_or(NodeId::ROOT);
		if self.tree.child(parent, key).is_some() {
			return Err(EditError::Invalid(format!("`{key}` is already there")));
		}
		let raw = if Self::is_section(node) {
			section_name(key)?
		} else {
			self.encode_key(key)?
		};
		Ok(vec![Splice { range: old.span.clone(), text: raw }])
	}

	fn insert(
		&self,
		parent_id: NodeId,
		index: usize,
		key: Option<&str>,
		value: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let parent = self.node(parent_id)?;
		if !matches!(parent.value, Value::Map) {
			return Err(EditError::Missing);
		}
		let Some(key) = key else {
			return Err(EditError::Invalid("a new member needs a key".to_owned()));
		};
		if self.tree.child(parent_id, key).is_some() {
			return Err(EditError::Invalid(format!("`{key}` is already there")));
		}
		match value {
			New::List | New::Json(Json::Array(_)) => return Err(EditError::Unsupported(TEXT_ONLY)),
			New::Map | New::Json(Json::Object(_)) => {
				if self.format != Format::Ini {
					return Err(EditError::Unsupported(TEXT_ONLY));
				}
				if parent_id != NodeId::ROOT {
					return Err(EditError::Unsupported(NO_NESTING));
				}
				return self.insert_section(index, key, value);
			},
			_ => {},
		}
		let key_raw = self.encode_key(key)?;
		let style = self.style(parent_id, index);
		let value = match self.text_of(value)? {
			Text::Plain(s) => self.encode(&s, style.quote),
			Text::Raw(r) => r,
		};
		let line = style.line(&key_raw, &value);
		let siblings = self.entries(parent);
		let (at, text) = if let Some(next) = siblings.get(index) {
			(self.block(next).start, line + self.nl)
		} else if let Some(last) = siblings.last() {
			self.append(self.line_next(last.entry.end), line)
		} else if parent_id != NodeId::ROOT {
			self.append(self.line_next(parent.span.start), line)
		} else if let Some(first) = self.sections().first() {
			(self.block(first).start, line + self.nl + self.nl)
		} else {
			self.append(self.text.len(), line)
		};
		Ok(vec![Splice { range: at..at, text }])
	}

	/// `line` written at line start `at`; at the end of a last line without
	/// a line break, it starts with one instead.
	fn append(&self, at: usize, line: String) -> (usize, String) {
		let text = if at > 0 && !self.ends_nl(at) {
			format!("{}{line}", self.nl)
		} else {
			line + self.nl
		};
		(at, self.guard(at, text))
	}

	/// Whether the file's last line is a value whose final backslash
	/// continues it onto a line that does not exist: anything written after
	/// that line would join the value.
	fn dangling(&self) -> bool {
		if !matches!(self.format, Format::Ini | Format::Properties) {
			return false;
		}
		let text = self.text;
		let body = text
			.strip_suffix('\n')
			.map_or(text, |t| t.strip_suffix('\r').unwrap_or(t));
		let last = line_at(text, line_at_start(text, body.len()));
		last.end == body.len()
			&& parse::continues(&text.as_bytes()[last.start..last.end])
			&& self.tree.ids().any(|id| {
				let n = self.tree.node(id);
				matches!(n.value, Value::Str(_))
					&& n.span.end == last.end
					&& (self.format == Format::Properties || !Self::is_bare(n))
			})
	}

	/// `text` inserted at `at`, led by a blank line when `at` ends the file
	/// after a dangling continuation: the continuation then takes the blank
	/// line (reading as the same value) instead of the new text.
	fn guard(&self, at: usize, mut text: String) -> String {
		if at != self.text.len() || !self.dangling() {
			return text;
		}
		let lead = if self.ends_nl(at) { 0 } else { self.nl.len() };
		let rest = &text[lead..];
		if !(rest.starts_with('\n') || rest.starts_with("\r\n")) {
			text.insert_str(lead, self.nl);
		}
		text
	}

	/// Whether the file puts blank lines between sections.
	fn blank_separated(&self) -> bool {
		let starts: Vec<usize> = self
			.sections()
			.into_iter()
			.map(|s| self.block(s).start)
			.filter(|&s| s > 0)
			.collect();
		starts.is_empty()
			|| starts
				.iter()
				.any(|&s| self.is_blank_line(line_at_start(self.text, s - 1)))
	}

	/// A new `[name]` section (with `value`'s members) before the section at
	/// root child `index`, or at the end.
	fn insert_section(
		&self,
		index: usize,
		name: &str,
		value: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let nl = self.nl;
		let mut body = format!("[{}]{nl}", section_name(name)?);
		if let New::Json(Json::Object(members)) = value {
			let style = self.any_style();
			for (key, value) in members {
				let text = json_text(value).ok_or(EditError::Unsupported(NO_NESTING))?;
				let line = style.line(&self.encode_key(key)?, &self.encode(&text, style.quote));
				body.push_str(&line);
				body.push_str(nl);
			}
		}
		let roots = self.entries(self.tree.root()).len();
		let gap = self.blank_separated();
		if let Some(next) = index
			.checked_sub(roots)
			.and_then(|i| self.sections().get(i).copied())
		{
			let at = self.block(next).start;
			if gap {
				body.push_str(nl);
			}
			return Ok(vec![Splice { range: at..at, text: body }]);
		}
		let len = self.text.len();
		let mut text = String::new();
		if len > 0 && !self.ends_nl(len) {
			text.push_str(nl);
		}
		let blank_end = self.text.ends_with("\n\n") || self.text.ends_with("\n\r\n");
		if len > 0 && gap && !blank_end {
			text.push_str(nl);
		}
		text.push_str(&body);
		Ok(vec![Splice { range: len..len, text: self.guard(len, text) }])
	}

	/// The style of a section's keys (from any section in the file).
	fn any_style(&self) -> Style {
		let first = self.sections().into_iter().find(|s| !s.children.is_empty());
		first.map_or_else(
			|| self.style(NodeId::ROOT, 0),
			|s| {
				let id = s.children[0];
				self.style(self.tree.node(id).parent.unwrap_or(NodeId::ROOT), 1)
			},
		)
	}

	fn remove(&self, id: NodeId) -> Result<Vec<Splice>, EditError> {
		let node = self.member(id)?;
		let len = self.text.len();
		let mut range = self.block(node);
		if Self::is_section(node) {
			let sections = self.sections();
			let at = sections
				.iter()
				.position(|s| std::ptr::eq(*s, node))
				.unwrap_or_default();
			range.end = sections
				.get(at + 1)
				.map_or(len, |next| self.block(next).start);
			if range.end == len {
				while range.start > 0 {
					let prev = line_at_start(self.text, range.start - 1);
					if !self.is_blank_line(prev) {
						break;
					}
					range.start = prev;
				}
			}
		}
		if range.end == len && !self.ends_nl(len) && range.start > 0 {
			range.start -= self.nl_before(range.start);
		}
		Ok(vec![Splice { range, text: String::new() }])
	}

	fn move_to(&self, id: NodeId, index: usize) -> Result<Vec<Splice>, EditError> {
		let node = self.member(id)?;
		let section = Self::is_section(node);
		let kids = &self.tree.node(node.parent.unwrap_or(NodeId::ROOT)).children;
		let same = |c: &&NodeId| Self::is_section(self.tree.node(**c)) == section;
		let units: Vec<Range<usize>> = kids
			.iter()
			.filter(same)
			.map(|&c| self.block(self.tree.node(c)))
			.collect();
		let from = kids
			.iter()
			.filter(same)
			.position(|&c| c == id)
			.ok_or(EditError::Missing)?;
		let to = kids[..index.min(kids.len())].iter().filter(same).count();
		Ok(self.move_units(&units, from, to, section))
	}

	/// Moves unit `from` (whole lines) before unit `to` (`units.len()`: after
	/// the last). `carry` moves the blank lines after it along (sections), so
	/// the separators between units stay as they were.
	fn move_units(
		&self,
		units: &[Range<usize>],
		from: usize,
		to: usize,
		carry: bool,
	) -> Vec<Splice> {
		let n = units.len();
		if n < 2 || to == from || to == from + 1 {
			return Vec::new();
		}
		let text = self.text;
		let len = text.len();
		let core = units[from].clone();
		let mut body = text[core.clone()].to_owned();
		if !body.ends_with('\n') {
			body.push_str(self.nl);
		}
		let (mut cut, sep) = if !carry {
			(core.clone(), "")
		} else if from + 1 < n {
			(core.start..units[from + 1].start, &text[core.end..units[from + 1].start])
		} else {
			(units[from - 1].end..core.end, &text[units[from - 1].end..core.start])
		};
		// The dangling last line takes a blank line along so it does not
		// continue onto what follows it at its new place.
		if core.end == len && sep.is_empty() && self.dangling() {
			body.push_str(self.nl);
		}
		if cut.end == len && !self.ends_nl(len) && cut.start > 0 {
			cut.start -= self.nl_before(cut.start);
		}
		let (at, ins) = if to < n {
			(units[to].start, body + sep)
		} else {
			let end = units[n - 1].end;
			let ins = if self.ends_nl(end) {
				format!("{sep}{body}")
			} else {
				let line = body.strip_suffix('\n').unwrap_or(&body);
				format!("{}{sep}{}", self.nl, line.strip_suffix('\r').unwrap_or(line))
			};
			(end, self.guard(end, ins))
		};
		let mut out =
			vec![Splice { range: cut, text: String::new() }, Splice { range: at..at, text: ins }];
		out.sort_by_key(|s| s.range.start);
		out
	}

	fn comment(&self, id: NodeId, text: Option<&str>) -> Result<Vec<Splice>, EditError> {
		let node = self.member(id)?;
		let start = line_at_start(self.text, node.entry.start);
		let indent = &self.text[start..node.entry.start];
		let new = text.map(|text| {
			let marker = self.marker();
			let mut out = String::new();
			for line in text.split('\n') {
				let line = line.trim_end_matches('\r');
				out.push_str(indent);
				out.push_str(marker);
				if !line.is_empty() {
					out.push(' ');
					out.push_str(line);
				}
				out.push_str(self.nl);
			}
			out
		});
		let range = node
			.comments
			.before
			.first()
			.map(|c| line_at_start(self.text, c.span.start)..start);
		Ok(match (range, new) {
			(Some(range), new) => vec![Splice { range, text: new.unwrap_or_default() }],
			(None, Some(new)) => vec![Splice { range: start..start, text: new }],
			(None, None) => Vec::new(),
		})
	}
}

/// A scalar JSON value as entry text (`None`: a map or list).
fn json_text(json: &Json) -> Option<String> {
	match json {
		Json::String(s) => Some(s.clone()),
		Json::Number(n) => Some(n.to_string()),
		Json::Bool(b) => Some(b.to_string()),
		Json::Null => Some(String::new()),
		Json::Array(_) | Json::Object(_) => None,
	}
}

/// A section name, if it can be written between brackets.
fn section_name(name: &str) -> Result<String, EditError> {
	let ok = !name.is_empty()
		&& !name.contains([']', '\n', '\r'])
		&& !name.starts_with([' ', '\t'])
		&& !name.ends_with([' ', '\t']);
	if ok {
		Ok(name.to_owned())
	} else {
		Err(EditError::Invalid(format!("`{name}` cannot name a section")))
	}
}

/// Whether `s` holds `;` or `#` after a blank (an INI inline comment).
fn has_inline_comment(s: &str) -> bool {
	s.as_bytes()
		.windows(2)
		.any(|w| is_blank(w[0]) && matches!(w[1], b';' | b'#'))
}

/// An INI value: in `quote` when given (single quotes only when they can
/// hold it), double-quoted when plain text would read back differently.
fn encode_ini(s: &str, quote: Option<u8>) -> String {
	let plain = !s.starts_with([' ', '\t', '\'', ';', '#'])
		&& !s.contains('"')
		&& !s.ends_with([' ', '\t', '\\'])
		&& !s.contains(['\n', '\r'])
		&& !has_inline_comment(s);
	match quote {
		Some(b'\'') if !s.contains(['\'', '\n', '\r']) => format!("'{s}'"),
		None if plain => s.to_owned(),
		_ => {
			let mut out = String::with_capacity(s.len() + 2);
			out.push('"');
			for c in s.chars() {
				match c {
					'\\' => out.push_str("\\\\"),
					'"' => out.push_str("\\\""),
					'\n' => out.push_str("\\n"),
					'\t' => out.push_str("\\t"),
					'\r' => out.push_str("\\r"),
					c => out.push(c),
				}
			}
			out.push('"');
			out
		},
	}
}

/// A dotenv value: in `quote` when given (single quotes only when they can
/// hold it), double-quoted when it has blanks, `#` or quotes.
fn encode_env(s: &str, quote: Option<u8>) -> String {
	let plain = !s
		.chars()
		.any(|c| c.is_whitespace() || matches!(c, '#' | '"' | '\''));
	match quote {
		Some(b'\'') if !s.contains('\'') => format!("'{s}'"),
		None if plain => s.to_owned(),
		_ => {
			let mut out = String::with_capacity(s.len() + 2);
			out.push('"');
			for c in s.chars() {
				match c {
					'\\' => out.push_str("\\\\"),
					'"' => out.push_str("\\\""),
					'\n' => out.push_str("\\n"),
					'\r' => out.push_str("\\r"),
					c => out.push(c),
				}
			}
			out.push('"');
			out
		},
	}
}

/// A properties key (`key`: separators and blanks escaped too) or value,
/// escaped; non-ASCII characters as `\uXXXX` when `unicode`.
fn encode_props(s: &str, key: bool, unicode: bool) -> String {
	let mut out = String::with_capacity(s.len());
	for (i, c) in s.chars().enumerate() {
		match c {
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			'\x0c' => out.push_str("\\f"),
			' ' if key || i == 0 => out.push_str("\\ "),
			'=' | ':' if key => {
				out.push('\\');
				out.push(c);
			},
			'#' | '!' if key && i == 0 => {
				out.push('\\');
				out.push(c);
			},
			c if c.is_control() || (unicode && !c.is_ascii()) => {
				let mut units = [0u16; 2];
				for unit in c.encode_utf16(&mut units) {
					let _ = write!(out, "\\u{unit:04X}");
				}
			},
			c => out.push(c),
		}
	}
	out
}
