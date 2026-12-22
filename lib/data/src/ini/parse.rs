//! Line-oriented reading of INI, properties and dotenv text.

use std::mem;

use crate::{Comment, Comments, Format, Key, Node, NodeId, SyntaxError, Tree, Value};

/// A physical line: its content (line break excluded) and where the next
/// one starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
	/// Its first byte.
	pub start: usize,
	/// The end of its content, before `\r\n` or `\n`.
	pub end:   usize,
	/// The first byte of the next line (the text's length at the last).
	pub next:  usize,
}

/// The line starting at `start`.
pub(super) fn line_at(text: &str, start: usize) -> Line {
	let bytes = text.as_bytes();
	match bytes[start..].iter().position(|&b| b == b'\n') {
		Some(i) => {
			let nl = start + i;
			let end = if nl > start && bytes[nl - 1] == b'\r' {
				nl - 1
			} else {
				nl
			};
			Line { start, end, next: nl + 1 }
		},
		None => Line { start, end: text.len(), next: text.len() },
	}
}

/// Spaces and tabs (and form feeds, which properties count as blanks).
pub(super) const fn is_blank(b: u8) -> bool {
	matches!(b, b' ' | b'\t' | b'\x0c')
}

/// Whether `b` starts a whole-line comment in `format`.
pub(super) const fn is_marker(format: Format, b: u8) -> bool {
	match format {
		Format::Ini => matches!(b, b';' | b'#'),
		Format::Properties => matches!(b, b'#' | b'!'),
		_ => b == b'#',
	}
}

/// Whether the backslashes ending `bytes` escape the line break (an odd
/// count of them).
pub(super) fn continues(bytes: &[u8]) -> bool {
	bytes.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1
}

/// Parses `text` as `format`.
pub(super) fn parse(text: &str, format: Format) -> Tree {
	let mut p = Parser {
		text,
		bytes: text.as_bytes(),
		format,
		tree: Tree::new(format, Node::new(Value::Map, 0..text.len())),
		pending: Vec::new(),
		section: None,
		last_end: 0,
		pre_pending: 0,
	};
	let mut pos = 0;
	while pos < text.len() {
		pos = p.line(pos);
	}
	p.close_section(false);
	p.tree
}

/// Parsing state.
struct Parser<'a> {
	text:        &'a str,
	bytes:       &'a [u8],
	format:      Format,
	tree:        Tree,
	/// Whole-line comments since the last blank line or entry.
	pending:     Vec<Comment>,
	/// The INI section keys go into (`None`: the root).
	section:     Option<NodeId>,
	/// The end of the last non-blank line.
	last_end:    usize,
	/// `last_end` before the first pending comment.
	pre_pending: usize,
}

impl Parser<'_> {
	/// Reads the logical line at `pos`; returns where the next starts.
	fn line(&mut self, pos: usize) -> usize {
		let line = line_at(self.text, pos);
		let at = self.skip_blanks(line.start, line.end);
		if at == line.end {
			self.pending.clear();
			return line.next;
		}
		let first = self.bytes[at];
		if is_marker(self.format, first) {
			let comment = self.comment(at, line.end);
			if self.pending.is_empty() {
				self.pre_pending = self.last_end;
			}
			self.last_end = comment.span.end;
			self.pending.push(comment);
			return line.next;
		}
		match self.format {
			Format::Ini if first == b'[' => {
				self.header(at, line);
				line.next
			},
			Format::Ini => self.ini_entry(at, line),
			Format::Properties => self.props_entry(at, line),
			_ => self.env_entry(at, line),
		}
	}

	const fn skip_blanks(&self, mut at: usize, end: usize) -> usize {
		while at < end && is_blank(self.bytes[at]) {
			at += 1;
		}
		at
	}

	const fn trim_end(&self, start: usize, mut end: usize) -> usize {
		while end > start && is_blank(self.bytes[end - 1]) {
			end -= 1;
		}
		end
	}

	/// The comment whose marker is at `at`, to `end` (trailing blanks
	/// dropped).
	fn comment(&self, at: usize, end: usize) -> Comment {
		let end = self.trim_end(at, end);
		let body = &self.text[at + 1..end];
		Comment { text: body.strip_prefix(' ').unwrap_or(body).to_owned(), span: at..end }
	}

	fn error(&mut self, span: std::ops::Range<usize>, message: &str) {
		self
			.tree
			.errors
			.push(SyntaxError { span, message: message.to_owned() });
	}

	/// Ends the open section: its body runs to the last line before the
	/// comments above the next header (`at_header`), or to the last
	/// non-blank line.
	fn close_section(&mut self, at_header: bool) {
		if let Some(id) = self.section.take() {
			let end = if at_header && !self.pending.is_empty() {
				self.pre_pending
			} else {
				self.last_end
			};
			let node = self.tree.node_mut(id);
			let end = end.max(node.span.start);
			node.span.end = end;
			node.entry.end = end;
		}
	}

	/// An INI `[section]` header at `at`.
	fn header(&mut self, at: usize, line: Line) {
		self.close_section(true);
		let close = self.bytes[at + 1..line.end]
			.iter()
			.position(|&b| b == b']')
			.map(|i| at + 1 + i);
		let inner_end = close.unwrap_or(line.end);
		let name_start = self.skip_blanks(at + 1, inner_end);
		let name_end = self.trim_end(name_start, inner_end);
		let mut end = close.map_or(line.end, |c| c + 1);
		let mut after = None;
		match close {
			None => self.error(at..line.end, "expected ] to close the section header"),
			Some(c) => {
				let rest = self.skip_blanks(c + 1, line.end);
				if rest < line.end {
					if matches!(self.bytes[rest], b';' | b'#') {
						let comment = self.comment(rest, line.end);
						end = comment.span.end;
						after = Some(comment);
					} else {
						let stop = self.trim_end(rest, line.end);
						self.error(rest..stop, "unexpected text after the section header");
					}
				}
			},
		}
		let node = Node {
			key: Some(Key {
				name: self.text[name_start..name_end].to_owned(),
				span: name_start..name_end,
			}),
			comments: Comments { before: mem::take(&mut self.pending), after },
			..Node::new(Value::Map, at..end)
		};
		self.section = Some(self.tree.add(NodeId::ROOT, node));
		self.last_end = end;
	}

	/// Adds a key-value entry to the open section (or the root).
	fn add(
		&mut self,
		key: Key,
		value: String,
		span: std::ops::Range<usize>,
		entry_start: usize,
		entry_end: usize,
		after: Option<Comment>,
	) {
		let parent = self.section.unwrap_or(NodeId::ROOT);
		let node = Node {
			key: Some(key),
			entry: entry_start..entry_end,
			comments: Comments { before: mem::take(&mut self.pending), after },
			..Node::new(Value::Str(value), span)
		};
		self.tree.add(parent, node);
		self.last_end = entry_end;
	}

	/// An INI `key = value` (or `key: value`, or a bare `key`) at `at`.
	fn ini_entry(&mut self, at: usize, line: Line) -> usize {
		let b = self.bytes;
		// The separator: the first `=`, or a `:` followed by a blank (so
		// `//host/:_authToken=x` keeps its colon); a comment marker after a
		// blank ends a bare key.
		let mut sep = None;
		let mut stop = line.end;
		let mut i = at;
		while i < line.end {
			match b[i] {
				b'=' => {
					sep = Some(i);
					break;
				},
				b':' if i + 1 == line.end || is_blank(b[i + 1]) => {
					sep = Some(i);
					break;
				},
				b';' | b'#' if i > at && is_blank(b[i - 1]) => {
					stop = i;
					break;
				},
				_ => i += 1,
			}
		}
		let key_end = self.trim_end(at, sep.unwrap_or(stop));
		let key = Key { name: self.text[at..key_end].to_owned(), span: at..key_end };
		let Some(sep) = sep else {
			let after = (stop < line.end).then(|| self.comment(stop, line.end));
			let end = after.as_ref().map_or(key_end, |c| c.span.end);
			self.add(key, String::new(), key_end..key_end, at, end, after);
			return line.next;
		};
		if key_end == at {
			self.error(at..sep + 1, "expected a key before the separator");
		}
		let vs = self.skip_blanks(sep + 1, line.end);
		let quoted = vs < line.end && matches!(b[vs], b'"' | b'\'');
		let mut quote = quoted.then(|| b[vs]);
		let mut cur = line;
		let mut i = if quoted { vs + 1 } else { vs };
		let mut comment = None;
		loop {
			if i >= cur.end {
				if continues(&b[cur.start..cur.end]) && cur.next < b.len() {
					cur = line_at(self.text, cur.next);
					i = cur.start;
					continue;
				}
				break;
			}
			let c = b[i];
			match quote {
				Some(q) if c == b'\\' && q == b'"' && i + 1 < cur.end => i += 1,
				Some(q) if c == q => quote = None,
				Some(_) => {},
				None if c == b'"' => quote = Some(c),
				None if matches!(c, b';' | b'#') && is_blank(b[i - 1]) => {
					comment = Some(i);
					break;
				},
				None => {},
			}
			i += 1;
		}
		let ve = self.trim_end(vs, comment.unwrap_or(cur.end));
		let vs = vs.min(ve);
		let after = comment.map(|c| self.comment(c, cur.end));
		let mut value = ini_value(&self.text[vs..ve]);
		if comment.is_none() && continues(&b[cur.start..cur.end]) {
			// A continuation at the end of the file continues onto nothing.
			value.pop();
		}
		let end = after.as_ref().map_or(ve, |c| c.span.end).max(sep + 1);
		self.add(key, value, vs..ve, at, end, after);
		cur.next
	}

	/// A properties entry at `at`.
	fn props_entry(&mut self, at: usize, line: Line) -> usize {
		let b = self.bytes;
		let mut last = line;
		while continues(&b[last.start..last.end]) && last.next < b.len() {
			last = line_at(self.text, last.next);
		}
		let end = last.end;
		let mut i = at;
		while i < end {
			match b[i] {
				b'\\' if i + 1 < end && matches!(b[i + 1], b'\r' | b'\n') => {
					i += 1;
					while i < end && matches!(b[i], b'\r' | b'\n') {
						i += 1;
					}
					i = self.skip_blanks(i, end);
				},
				b'\\' => i += 2,
				b'=' | b':' => break,
				c if is_blank(c) => break,
				_ => i += 1,
			}
		}
		let key_end = i.min(end);
		let mut vs = self.skip_blanks(key_end, end);
		if vs < end && matches!(b[vs], b'=' | b':') {
			vs = self.skip_blanks(vs + 1, end);
		}
		let name = match unescape_props(&self.text[at..key_end]) {
			Ok(name) => name,
			Err(msg) => {
				self.error(at..key_end, msg);
				self.text[at..key_end].to_owned()
			},
		};
		let value = match unescape_props(&self.text[vs..end]) {
			Ok(value) => value,
			Err(msg) => {
				self.error(vs..end, msg);
				self.text[vs..end].to_owned()
			},
		};
		let key = Key { name, span: at..key_end };
		self.add(key, value, vs..end, at, end.max(key_end), None);
		last.next
	}

	/// A dotenv `KEY=value` (or `export KEY=value`) at `at`.
	fn env_entry(&mut self, at: usize, line: Line) -> usize {
		let b = self.bytes;
		let ks = if self.text[at..line.end].starts_with("export")
			&& at + 6 < line.end
			&& is_blank(b[at + 6])
		{
			self.skip_blanks(at + 6, line.end)
		} else {
			at
		};
		let mut i = ks;
		while i < line.end && b[i] != b'=' && !is_blank(b[i]) {
			i += 1;
		}
		let key_end = i;
		let key = Key { name: self.text[ks..key_end].to_owned(), span: ks..key_end };
		if key_end == ks {
			self.error(ks..ks + 1, "expected a variable name");
		}
		let q = self.skip_blanks(key_end, line.end);
		if q == line.end || (b[q] == b'#' && q > key_end) {
			let after = (q < line.end).then(|| self.comment(q, line.end));
			let end = after.as_ref().map_or(key_end, |c| c.span.end);
			self.add(key, String::new(), key_end..key_end, at, end, after);
			return line.next;
		}
		if b[q] != b'=' {
			let stop = self.trim_end(q, line.end);
			self.error(q..stop, "expected = after the variable name");
			return line.next;
		}
		let vs = self.skip_blanks(q + 1, line.end);
		if vs < line.end && matches!(b[vs], b'"' | b'\'') {
			let quote = b[vs];
			let mut i = vs + 1;
			let close = loop {
				if i >= b.len() {
					break None;
				}
				match b[i] {
					b'\\' if quote == b'"' => i += 2,
					c if c == quote => break Some(i),
					_ => i += 1,
				}
			};
			let Some(close) = close else {
				self.error(vs..line.end, "this quote is never closed");
				let value = self.text[vs + 1..line.end].to_owned();
				self.add(key, value, vs..line.end, at, line.end, None);
				return line.next;
			};
			let ve = close + 1;
			let tail = line_at(self.text, line_at_start(self.text, close));
			let rest = self.skip_blanks(ve, tail.end);
			let mut after = None;
			if rest < tail.end {
				if b[rest] == b'#' {
					after = Some(self.comment(rest, tail.end));
				} else {
					let stop = self.trim_end(rest, tail.end);
					self.error(rest..stop, "unexpected text after the closing quote");
				}
			}
			let inner = &self.text[vs + 1..close];
			let value = if quote == b'"' {
				env_unescape(inner)
			} else {
				inner.to_owned()
			};
			let end = after.as_ref().map_or(ve, |c| c.span.end);
			self.add(key, value, vs..ve, at, end, after);
			return tail.next;
		}
		let mut i = vs;
		let mut comment = None;
		while i < line.end {
			if b[i] == b'#' && is_blank(b[i - 1]) {
				comment = Some(i);
				break;
			}
			i += 1;
		}
		let ve = self.trim_end(vs, comment.unwrap_or(line.end));
		let vs = vs.min(ve);
		let after = comment.map(|c| self.comment(c, line.end));
		let end = after.as_ref().map_or(ve, |c| c.span.end).max(q + 1);
		self.add(key, self.text[vs..ve].to_owned(), vs..ve, at, end, after);
		line.next
	}
}

/// The start of the line holding byte `pos`.
pub(super) fn line_at_start(text: &str, pos: usize) -> usize {
	text.as_bytes()[..pos]
		.iter()
		.rposition(|&b| b == b'\n')
		.map_or(0, |i| i + 1)
}

/// An INI value as written (`raw`, quotes included) to its text: a wholly
/// quoted value unquoted (`"` with `\\ \" \n \t \r` escapes), line
/// continuations joined.
pub(super) fn ini_value(raw: &str) -> String {
	let bytes = raw.as_bytes();
	if let Some(&q) = bytes.first()
		&& matches!(q, b'"' | b'\'')
		&& raw.len() >= 2
		&& closing_quote(raw) == Some(raw.len() - 1)
	{
		let inner = &raw[1..raw.len() - 1];
		if q == b'\'' {
			return join_continuations(inner);
		}
		let mut out = String::with_capacity(inner.len());
		let mut chars = inner.chars();
		while let Some(c) = chars.next() {
			if c != '\\' {
				out.push(c);
				continue;
			}
			match chars.next() {
				Some('\\') => out.push('\\'),
				Some('"') => out.push('"'),
				Some('n') => out.push('\n'),
				Some('t') => out.push('\t'),
				Some('r') => out.push('\r'),
				Some('\r') => {
					chars.next();
				},
				Some('\n') => {},
				Some(other) => {
					out.push('\\');
					out.push(other);
				},
				None => out.push('\\'),
			}
		}
		return out;
	}
	join_continuations(raw)
}

/// Where the quote opening `raw` closes.
const fn closing_quote(raw: &str) -> Option<usize> {
	let bytes = raw.as_bytes();
	let q = bytes[0];
	let mut i = 1;
	while i < bytes.len() {
		match bytes[i] {
			b'\\' if q == b'"' => i += 2,
			c if c == q => return Some(i),
			_ => i += 1,
		}
	}
	None
}

/// `raw` without its backslash-newline continuations.
fn join_continuations(raw: &str) -> String {
	if !raw.contains('\n') {
		return raw.to_owned();
	}
	raw.replace("\\\r\n", "").replace("\\\n", "")
}

/// A dotenv double-quoted value's text: `\n \r \t \" \\` unescaped, other
/// backslashes kept.
pub(super) fn env_unescape(inner: &str) -> String {
	let mut out = String::with_capacity(inner.len());
	let mut chars = inner.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('n') => out.push('\n'),
			Some('r') => out.push('\r'),
			Some('t') => out.push('\t'),
			Some('"') => out.push('"'),
			Some('\\') => out.push('\\'),
			Some(other) => {
				out.push('\\');
				out.push(other);
			},
			None => out.push('\\'),
		}
	}
	out
}

/// A properties key or value as written to its text: `\uXXXX`, `\t \n \r
/// \f`, escaped characters and line continuations (with the next line's
/// leading blanks) decoded.
pub(super) fn unescape_props(raw: &str) -> Result<String, &'static str> {
	if !raw.contains('\\') {
		return Ok(raw.to_owned());
	}
	let mut out = String::with_capacity(raw.len());
	let mut chars = raw.chars().peekable();
	let mut high: Option<u16> = None;
	while let Some(c) = chars.next() {
		if c != '\\' {
			flush_surrogate(&mut out, &mut high);
			out.push(c);
			continue;
		}
		let Some(e) = chars.next() else { break };
		if e == 'u' {
			let mut unit = 0u16;
			for _ in 0..4 {
				let d = chars
					.next()
					.and_then(|d| d.to_digit(16))
					.ok_or("malformed \\uXXXX escape")?;
				unit = unit << 4 | d as u16;
			}
			match (high.take(), unit) {
				(Some(h), 0xdc00..=0xdfff) => {
					let code = 0x10000 + ((u32::from(h) - 0xd800) << 10) + (u32::from(unit) - 0xdc00);
					out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
				},
				(h, 0xd800..=0xdbff) => {
					if h.is_some() {
						out.push('\u{fffd}');
					}
					high = Some(unit);
				},
				(h, _) => {
					if h.is_some() {
						out.push('\u{fffd}');
					}
					out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'));
				},
			}
			continue;
		}
		flush_surrogate(&mut out, &mut high);
		match e {
			't' => out.push('\t'),
			'n' => out.push('\n'),
			'r' => out.push('\r'),
			'f' => out.push('\x0c'),
			'\r' | '\n' => {
				if e == '\r' && chars.peek() == Some(&'\n') {
					chars.next();
				}
				while chars
					.peek()
					.is_some_and(|&c| matches!(c, ' ' | '\t' | '\x0c'))
				{
					chars.next();
				}
			},
			other => out.push(other),
		}
	}
	flush_surrogate(&mut out, &mut high);
	Ok(out)
}

/// A lone high surrogate written out as U+FFFD.
fn flush_surrogate(out: &mut String, high: &mut Option<u16>) {
	if high.take().is_some() {
		out.push('\u{fffd}');
	}
}
