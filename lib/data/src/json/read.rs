//! The JSON family's lossless parser: a byte lexer feeding an explicit stack
//! of open containers, so nesting depth costs heap, not stack.

use std::ops::Range;

use crate::{Comment, Comments, Format, Key, Node, NodeId, SyntaxError, Tree, Value};

/// What the lexer read.
#[derive(Debug)]
enum Tok {
	/// `{` (`true`) or `[`.
	Open(bool),
	/// `}` (`true`) or `]`.
	Close(bool),
	/// `:`.
	Colon,
	/// `,`.
	Comma,
	/// A quoted string, unescaped.
	Str(String),
	/// A number, `true`, `false`, `null`, `Infinity` or `NaN`.
	Scalar(Value),
	/// Any other identifier: a JSON5 key, or a stray word.
	Word(String),
	/// A character no token starts with (skipped).
	Bad,
	/// The end of the input (or of the JSON Lines record's line).
	End,
}

/// A map member whose key was read, waiting for its value.
struct Pend {
	key:    Key,
	before: Vec<Comment>,
}

/// Where the next value goes.
#[derive(Default)]
struct Slot {
	parent: Option<NodeId>,
	key:    Option<Key>,
	before: Option<Vec<Comment>>,
}

impl From<(NodeId, Pend)> for Slot {
	fn from((parent, p): (NodeId, Pend)) -> Self {
		Self { parent: Some(parent), key: Some(p.key), before: Some(p.before) }
	}
}

/// What an open container expects next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
	/// Just opened: a member, an item or the close.
	First,
	/// After a comma: a member or item (or the close: a trailing comma).
	Item,
	/// After a key: the colon.
	Colon,
	/// After a member or item: a comma or the close.
	Comma,
}

/// An open container.
struct Frame {
	id:     NodeId,
	map:    bool,
	open:   usize,
	line:   u32,
	expect: Expect,
	pend:   Option<Pend>,
}

/// The parser's state over one text.
pub(super) struct Parser<'a> {
	text:      &'a str,
	b:         &'a [u8],
	pos:       usize,
	/// Where lexing stops: the text's end, or a JSON Lines record's line end.
	end:       usize,
	json5:     bool,
	name:      &'static str,
	tree:      Tree,
	/// A token put back.
	peeked:    Option<(Tok, Range<usize>)>,
	/// End of the token before the last one.
	prev_end:  usize,
	/// End of the last token.
	tok_end:   usize,
	/// Newlines passed.
	line:      u32,
	/// Whether the current line has had a token or comment.
	dirty:     bool,
	/// The value that just ended on this line, and how many commas followed
	/// it: a comment now is its trailing comment.
	trail:     Option<(NodeId, u8)>,
	/// Whole-line comments, each directly above the next, waiting for an
	/// entry to start.
	pending:   Vec<Comment>,
	/// Whether any comment was read.
	commented: bool,
}

impl<'a> Parser<'a> {
	/// A parser over `text` in `format`.
	pub(super) fn new(text: &'a str, format: Format) -> Self {
		let root = Node::new(Value::Null, 0..0);
		Self {
			text,
			b: text.as_bytes(),
			pos: 0,
			end: text.len(),
			json5: format == Format::Json5,
			name: format.name(),
			tree: Tree::new(format, root),
			peeked: None,
			prev_end: 0,
			tok_end: 0,
			line: 0,
			dirty: false,
			trail: None,
			pending: Vec::new(),
			commented: false,
		}
	}

	/// Parses the whole text and returns the tree.
	pub(super) fn run(self) -> Tree {
		self.run_noting_comments().0
	}

	/// Parses the whole text; returns the tree and whether it had comments.
	pub(super) fn run_noting_comments(mut self) -> (Tree, bool) {
		if self.tree.format == Format::Jsonl {
			self.lines();
		} else {
			self.value(Slot::default());
			let (tok, span) = self.lex();
			if !matches!(tok, Tok::End) {
				self.error(span.start..self.end, "unexpected text after the document".into());
			}
		}
		(self.tree, self.commented)
	}

	/// JSON Lines: every line holding a token is a record of the root list.
	fn lines(&mut self) {
		self.tree.stream = true;
		*self.tree.node_mut(NodeId::ROOT) = Node::new(Value::List, 0..self.text.len());
		let mut start = 0;
		while start < self.text.len() {
			let end = self.text[start..]
				.find('\n')
				.map_or(self.text.len(), |i| start + i);
			self.pos = start;
			self.end = if end > start && self.b[end - 1] == b'\r' {
				end - 1
			} else {
				end
			};
			let (tok, span) = self.lex();
			if !matches!(tok, Tok::End) {
				self.peeked = Some((tok, span));
				self.value(Slot { parent: Some(NodeId::ROOT), ..Slot::default() });
				let (tok, span) = self.lex();
				if !matches!(tok, Tok::End) {
					self.error(span.start..self.end, "expected one value per line".into());
				}
			}
			self.peeked = None;
			self.newline();
			start = end + 1;
		}
	}

	fn error(&mut self, span: Range<usize>, message: String) {
		self.tree.errors.push(SyntaxError { span, message });
	}

	/// Notes JSON5 syntax outside JSON5.
	fn ext(&mut self, span: Range<usize>, what: &str) {
		if !self.json5 {
			let message = format!("{what} is JSON5 syntax, not {}", self.name);
			self.error(span, message);
		}
	}

	const fn newline(&mut self) {
		self.line += 1;
		self.dirty = false;
		self.trail = None;
	}

	/// The byte at `p`, 0 past the end.
	const fn at(&self, p: usize) -> u8 {
		if p < self.end { self.b[p] } else { 0 }
	}

	/// Reads one value (with everything nested in it) into `slot`.
	fn value(&mut self, slot: Slot) {
		let mut stack: Vec<Frame> = Vec::new();
		let mut slot = Some(slot);
		loop {
			let (tok, span) = self.lex();
			if let Some(s) = slot.take() {
				match tok {
					Tok::Open(map) => {
						let value = if map { Value::Map } else { Value::List };
						let id = self.make(s, value, span.clone());
						stack.push(Frame {
							id,
							map,
							open: span.start,
							line: self.line,
							expect: Expect::First,
							pend: None,
						});
						continue;
					},
					Tok::Str(v) => self.scalar(s, Value::Str(v), span),
					Tok::Scalar(v) => self.scalar(s, v, span),
					Tok::Word(w) => {
						self.error(span.clone(), format!("unexpected `{w}`"));
						self.scalar(s, Value::Other { tag: "invalid".into(), text: w }, span);
					},
					tok => {
						self.error(span.start..span.start, "expected a value".into());
						let at = self.prev_end.max(s.key.as_ref().map_or(0, |k| k.span.end));
						self.make(s, Value::Null, at..at);
						if !matches!(tok, Tok::Bad) {
							self.peeked = Some((tok, span));
						}
					},
				}
				if stack.is_empty() {
					return;
				}
				continue;
			}
			let Some(f) = stack.last_mut() else { return };
			if f.expect == Expect::Colon && !matches!(tok, Tok::Colon) {
				let key_end = f.pend.as_ref().map_or(0, |p| p.key.span.end);
				self.tree.errors.push(SyntaxError {
					span:    key_end..key_end,
					message: "expected : after the key".into(),
				});
				let pend = f.pend.take().expect("a key before its colon");
				let parent = f.id;
				f.expect = Expect::Comma;
				if matches!(tok, Tok::Open(_) | Tok::Str(_) | Tok::Scalar(_) | Tok::Word(_)) {
					slot = Some(Slot::from((parent, pend)));
				} else {
					self.make(Slot::from((parent, pend)), Value::Null, key_end..key_end);
				}
				self.peeked = Some((tok, span));
				continue;
			}
			match tok {
				Tok::End => {
					while let Some(mut f) = stack.pop() {
						let what = if f.map { "{" } else { "[" };
						self.error(f.open..f.open + 1, format!("this {what} is never closed"));
						if let Some(pend) = f.pend.take() {
							let at = pend.key.span.end;
							self.make(Slot::from((f.id, pend)), Value::Null, at..at);
						}
						self.close(&f, self.prev_end.max(f.open + 1), false);
					}
					self.peeked = Some((Tok::End, span));
					return;
				},
				Tok::Close(map) => {
					if map == f.map {
						let f = stack.pop().expect("an open container");
						self.close(&f, span.end, true);
						if stack.is_empty() {
							return;
						}
					} else if let Some(i) = stack.iter().rposition(|f| f.map == map) {
						while stack.len() > i + 1 {
							let f = stack.pop().expect("an open container");
							let what = if f.map { "{" } else { "[" };
							self.error(f.open..f.open + 1, format!("this {what} is never closed"));
							self.close(&f, self.prev_end, false);
						}
						let f = stack.pop().expect("an open container");
						self.close(&f, span.end, true);
						if stack.is_empty() {
							return;
						}
					} else {
						let what = if map { "}" } else { "]" };
						self.error(span, format!("unexpected {what}"));
					}
				},
				Tok::Comma => {
					if f.expect == Expect::Comma {
						f.expect = Expect::Item;
					} else {
						self.error(span, "unexpected ,".into());
					}
				},
				Tok::Colon => {
					if f.expect == Expect::Colon {
						let pend = f.pend.take().expect("a key before its colon");
						f.expect = Expect::Comma;
						slot = Some(Slot::from((f.id, pend)));
					} else {
						self.error(span, "unexpected :".into());
					}
				},
				Tok::Bad => {
					let ch = self.text[span.clone()].to_owned();
					self.error(span, format!("unexpected `{ch}`"));
				},
				tok if f.expect == Expect::Comma => {
					let at = self.prev_end;
					let what = if f.map { "}" } else { "]" };
					self
						.tree
						.errors
						.push(SyntaxError { span: at..at, message: format!("expected , or {what}") });
					f.expect = Expect::Item;
					self.peeked = Some((tok, span));
				},
				tok if f.map => {
					let name = match tok {
						Tok::Str(s) => Some(s),
						Tok::Word(w) => {
							self.ext(span.clone(), "an unquoted key");
							Some(w)
						},
						Tok::Scalar(_) if is_ident(&self.text[span.clone()]) => {
							self.ext(span.clone(), "an unquoted key");
							Some(self.text[span.clone()].to_owned())
						},
						tok => {
							self.error(span.start..span.start, "expected a key".into());
							self.peeked = Some((tok, span.clone()));
							None
						},
					};
					let before = self.take_before(span.start);
					let key = match name {
						Some(name) => Key { name, span },
						None => Key { name: String::new(), span: span.start..span.start },
					};
					let f = stack.last_mut().expect("an open map");
					if key.span.is_empty() {
						f.expect = Expect::Comma;
						slot = Some(Slot::from((f.id, Pend { key, before })));
					} else {
						f.expect = Expect::Colon;
						f.pend = Some(Pend { key, before });
					}
				},
				tok => {
					f.expect = Expect::Comma;
					slot = Some(Slot { parent: Some(f.id), ..Slot::default() });
					self.peeked = Some((tok, span));
				},
			}
		}
	}

	/// A scalar value in `slot`.
	fn scalar(&mut self, slot: Slot, value: Value, span: Range<usize>) {
		let id = self.make(slot, value, span);
		self.trail = Some((id, 0));
	}

	/// Adds the node for `slot` (the root fills [`NodeId::ROOT`]).
	fn make(&mut self, slot: Slot, value: Value, span: Range<usize>) -> NodeId {
		let start = slot.key.as_ref().map_or(span.start, |k| k.span.start);
		let before = slot.before.unwrap_or_else(|| self.take_before(start));
		let node = Node {
			key: slot.key,
			entry: start..span.end,
			comments: Comments { before, after: None },
			..Node::new(value, span)
		};
		match slot.parent {
			None => {
				*self.tree.node_mut(NodeId::ROOT) = node;
				NodeId::ROOT
			},
			Some(p) => self.tree.add(p, node),
		}
	}

	/// Ends container `f` at `end`.
	fn close(&mut self, f: &Frame, end: usize, closed: bool) {
		let line = self.line;
		let n = self.tree.node_mut(f.id);
		n.span.end = end;
		n.entry.end = end;
		n.inline = line == f.line;
		if closed {
			self.trail = Some((f.id, 0));
		}
	}

	/// The pending comments, when the last one sits directly above `start`.
	fn take_before(&mut self, start: usize) -> Vec<Comment> {
		match self.pending.last() {
			Some(c) if directly_above(self.text, c.span.end, start) => {
				std::mem::take(&mut self.pending)
			},
			Some(_) => {
				self.pending.clear();
				Vec::new()
			},
			None => Vec::new(),
		}
	}

	/// Files a comment: a trailing comment of the value before it on its
	/// line, or a whole-line comment waiting for the next entry.
	fn comment(&mut self, trail: Option<(NodeId, u8)>, whole: bool, c: Comment) {
		self.commented = true;
		if let Some((id, _)) = trail {
			let n = self.tree.node_mut(id);
			if n.comments.after.is_none() {
				n.entry.end = c.span.end;
				n.comments.after = Some(c);
			}
		} else if whole {
			if let Some(last) = self.pending.last()
				&& !directly_above(self.text, last.span.end, c.span.start)
			{
				self.pending.clear();
			}
			self.pending.push(c);
		}
	}

	/// The next token, skipping whitespace and filing comments.
	fn lex(&mut self) -> (Tok, Range<usize>) {
		if let Some(t) = self.peeked.take() {
			return t;
		}
		loop {
			let c = self.at(self.pos);
			match c {
				0 if self.pos >= self.end => {
					self.prev_end = self.tok_end;
					return (Tok::End, self.end..self.end);
				},
				b' ' | b'\t' | b'\r' => self.pos += 1,
				b'\n' => {
					self.pos += 1;
					self.newline();
				},
				0x0b | 0x0c if self.json5 => self.pos += 1,
				b'/' if self.at(self.pos + 1) == b'/' => self.line_comment(),
				b'/' if self.at(self.pos + 1) == b'*' => self.block_comment(),
				0x80.. => {
					let ch = self.text[self.pos..].chars().next().unwrap_or_default();
					if ch == '\u{feff}' || (self.json5 && ch.is_whitespace()) {
						self.pos += ch.len_utf8();
					} else {
						break;
					}
				},
				_ => break,
			}
		}
		let start = self.pos;
		let c = self.b[start];
		self.pos += 1;
		let tok = match c {
			b'{' => Tok::Open(true),
			b'[' => Tok::Open(false),
			b'}' => Tok::Close(true),
			b']' => Tok::Close(false),
			b':' => Tok::Colon,
			b',' => Tok::Comma,
			b'"' | b'\'' => self.string(c, start),
			b'-' | b'+' | b'.' | b'0'..=b'9' => self.number(start),
			_ => {
				self.pos = start;
				let word = self.ident();
				if word.is_empty() {
					let ch = self.text[start..].chars().next().unwrap_or_default();
					self.pos = start + ch.len_utf8().max(1);
					Tok::Bad
				} else {
					match word {
						"true" => Tok::Scalar(Value::Bool(true)),
						"false" => Tok::Scalar(Value::Bool(false)),
						"null" => Tok::Scalar(Value::Null),
						"Infinity" | "NaN" => {
							self.ext(start..self.pos, word);
							let f = if word == "NaN" {
								f64::NAN
							} else {
								f64::INFINITY
							};
							Tok::Scalar(Value::Float(f))
						},
						w => Tok::Word(w.to_owned()),
					}
				}
			},
		};
		self.dirty = true;
		self.trail = match (&tok, self.trail) {
			(Tok::Comma, Some((id, 0))) => Some((id, 1)),
			_ => None,
		};
		self.prev_end = self.tok_end;
		self.tok_end = self.pos;
		(tok, start..self.pos)
	}

	/// An identifier at the position (empty: none), advancing past it.
	fn ident(&mut self) -> &'a str {
		let start = self.pos;
		let text = self.text;
		for (i, ch) in text[start..self.end].char_indices() {
			let ok = if i == 0 {
				ident_start(ch)
			} else {
				ident_continue(ch)
			};
			if !ok {
				self.pos = start + i;
				return &text[start..self.pos];
			}
		}
		self.pos = self.end;
		&text[start..self.end]
	}

	fn line_comment(&mut self) {
		let (trail, whole) = (self.trail.take(), !self.dirty);
		let start = self.pos;
		let end = self.text[start..self.end]
			.find('\n')
			.map_or(self.end, |i| start + i);
		let end = if end > start + 2 && self.b[end - 1] == b'\r' {
			end - 1
		} else {
			end
		};
		self.pos = end;
		let body = &self.text[start + 2..end];
		let text = body.strip_prefix(' ').unwrap_or(body).to_owned();
		self.comment(trail, whole, Comment { text, span: start..end });
		self.dirty = true;
	}

	fn block_comment(&mut self) {
		let (trail, whole) = (self.trail.take(), !self.dirty);
		let start = self.pos;
		let (body_end, end) = if let Some(i) = self.text[start + 2..self.end].find("*/") {
			(start + 2 + i, start + 4 + i)
		} else {
			self.error(start..self.end, "this comment is never closed".into());
			(self.end, self.end)
		};
		let body = &self.text[start + 2..body_end];
		self.line += body.bytes().filter(|&b| b == b'\n').count() as u32;
		self.pos = end;
		let body = body.strip_prefix(' ').unwrap_or(body);
		let text = body.strip_suffix(' ').unwrap_or(body).to_owned();
		self.comment(trail, whole, Comment { text, span: start..end });
		self.dirty = true;
	}

	/// A string opened by `q` at `start`.
	fn string(&mut self, q: u8, start: usize) -> Tok {
		let mut out = String::new();
		let mut seg = self.pos;
		loop {
			let c = self.at(self.pos);
			if self.pos >= self.end || c == b'\n' || c == b'\r' {
				out.push_str(&self.text[seg..self.pos]);
				self.error(start..self.pos, "this string is never closed".into());
				break;
			}
			if c == q {
				out.push_str(&self.text[seg..self.pos]);
				self.pos += 1;
				break;
			}
			if c == b'\\' {
				out.push_str(&self.text[seg..self.pos]);
				self.escape(&mut out);
				seg = self.pos;
			} else {
				self.pos += 1;
			}
		}
		if q == b'\'' {
			self.ext(start..self.pos, "a single-quoted string");
		}
		Tok::Str(out)
	}

	/// An escape at the position (a backslash), appended to `out`.
	fn escape(&mut self, out: &mut String) {
		let at = self.pos;
		let Some(ch) = self
			.text
			.get(at + 1..self.end)
			.and_then(|s| s.chars().next())
		else {
			self.pos += 1;
			return;
		};
		self.pos = at + 1 + ch.len_utf8();
		let simple = match ch {
			'"' => Some('"'),
			'\\' => Some('\\'),
			'/' => Some('/'),
			'b' => Some('\u{8}'),
			'f' => Some('\u{c}'),
			'n' => Some('\n'),
			'r' => Some('\r'),
			't' => Some('\t'),
			_ => None,
		};
		if let Some(c) = simple {
			out.push(c);
			return;
		}
		match ch {
			'u' => {
				let Some(hi) = self.hex4(self.pos) else {
					self.error(at..self.pos, "invalid \\u escape".into());
					return;
				};
				self.pos += 4;
				let code = if (0xd800..0xdc00).contains(&hi)
					&& self.at(self.pos) == b'\\'
					&& self.at(self.pos + 1) == b'u'
					&& let Some(lo) = self.hex4(self.pos + 2)
					&& (0xdc00..0xe000).contains(&lo)
				{
					self.pos += 6;
					0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
				} else {
					hi
				};
				out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
			},
			'\n' | '\r' | '\u{2028}' | '\u{2029}' => {
				if ch == '\r' && self.at(self.pos) == b'\n' {
					self.pos += 1;
				}
				if ch != '\u{2028}' && ch != '\u{2029}' {
					self.line += 1;
				}
				self.ext(at..self.pos, "an escaped line break");
			},
			'\'' => {
				out.push('\'');
				self.ext(at..self.pos, "the escape \\'");
			},
			'v' => {
				out.push('\u{b}');
				self.ext(at..self.pos, "the escape \\v");
			},
			'0' if !self.at(self.pos).is_ascii_digit() => {
				out.push('\0');
				self.ext(at..self.pos, "the escape \\0");
			},
			'x' => {
				let code = self.text.get(self.pos..self.pos + 2).and_then(|h| {
					u8::from_str_radix(h, 16)
						.ok()
						.filter(|_| h.bytes().all(|b| b.is_ascii_hexdigit()))
				});
				if let Some(code) = code {
					self.pos += 2;
					out.push(char::from(code));
					self.ext(at..self.pos, "the escape \\x");
				} else {
					self.error(at..self.pos, "invalid \\x escape".into());
				}
			},
			c => {
				out.push(c);
				if self.json5 && !c.is_ascii_digit() {
					return;
				}
				let message = format!("invalid escape \\{c}");
				self.error(at..self.pos, message);
			},
		}
	}

	/// Four hex digits at `p`.
	fn hex4(&self, p: usize) -> Option<u32> {
		let h = self.text.get(p..p + 4).filter(|_| p + 4 <= self.end)?;
		if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
			return None;
		}
		u32::from_str_radix(h, 16).ok()
	}

	/// A number starting at `start` (its first byte already consumed).
	fn number(&mut self, start: usize) -> Tok {
		let mut p = start;
		let sign = self.at(p);
		if matches!(sign, b'+' | b'-') {
			p += 1;
		}
		let digits = |s: &Self, mut p: usize, hex: bool| {
			while if hex {
				s.at(p).is_ascii_hexdigit()
			} else {
				s.at(p).is_ascii_digit()
			} {
				p += 1;
			}
			p
		};
		let text = self.text;
		let mut float = false;
		let mut bad = false;
		let mut hex = false;
		let word = |w: &str| text.get(p..p + w.len()) == Some(w) && p + w.len() <= self.end;
		let special = if word("Infinity") {
			Some(("Infinity", f64::INFINITY))
		} else if word("NaN") {
			Some(("NaN", f64::NAN))
		} else {
			None
		};
		if let Some((w, _)) = special {
			p += w.len();
		} else if self.at(p) == b'0' && matches!(self.at(p + 1), b'x' | b'X') {
			let q = digits(self, p + 2, true);
			bad = q == p + 2;
			hex = true;
			p = q;
		} else {
			let int = digits(self, p, false);
			let int_len = int - p;
			if int_len > 1 && self.at(p) == b'0' {
				self.error(start..int, "a number cannot start with 0".into());
			}
			p = int;
			if self.at(p) == b'.' {
				float = true;
				let frac = digits(self, p + 1, false);
				let frac_len = frac - p - 1;
				p = frac;
				if int_len == 0 && frac_len == 0 {
					bad = true;
				} else if int_len == 0 {
					self.ext(start..p, "a leading decimal point");
				} else if frac_len == 0 {
					self.ext(start..p, "a trailing decimal point");
				}
			} else if int_len == 0 {
				bad = true;
			}
			if !bad && matches!(self.at(p), b'e' | b'E') {
				float = true;
				let mut q = p + 1;
				if matches!(self.at(q), b'+' | b'-') {
					q += 1;
				}
				let e = digits(self, q, false);
				bad = e == q;
				p = e;
			}
		}
		// Junk glued to the number makes it one bad token.
		while p < self.end && {
			let b = self.b[p];
			b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b >= 0x80
		} {
			bad = true;
			p += 1;
		}
		while !self.text.is_char_boundary(p) {
			p += 1;
		}
		self.pos = p;
		let lit = &text[start..p];
		if bad {
			self.error(start..p, format!("invalid number `{lit}`"));
			return Tok::Scalar(Value::Number(lit.to_owned()));
		}
		if sign == b'+' {
			self.ext(start..start + 1, "an explicit +");
		}
		let unsigned = lit.trim_start_matches(['+', '-']);
		let neg = sign == b'-';
		if let Some((w, f)) = special {
			let _ = w;
			return Tok::Scalar(Value::Float(if neg { -f } else { f }));
		}
		if hex {
			self.ext(start..p, "a hexadecimal number");
			return Tok::Scalar(match u128::from_str_radix(&unsigned[2..], 16) {
				Ok(v) if neg && v <= 1 << 63 => Value::Int((v as i128).wrapping_neg() as i64),
				Ok(v) if !neg && v <= i64::MAX as u128 => Value::Int(v as i64),
				_ => Value::Number(lit.trim_start_matches('+').to_owned()),
			});
		}
		let lit = lit.trim_start_matches('+');
		Tok::Scalar(if float {
			Value::Float(lit.parse().unwrap_or(f64::NAN))
		} else {
			lit.parse()
				.map_or_else(|_| Value::Number(lit.to_owned()), Value::Int)
		})
	}
}

/// Whether `text[a..b]` is whitespace holding exactly one line break: the
/// comment ending at `a` sits on the line directly above `b`.
pub(super) fn directly_above(text: &str, a: usize, b: usize) -> bool {
	if a > b {
		return false;
	}
	let mut breaks = 0;
	for &c in &text.as_bytes()[a..b] {
		match c {
			b'\n' => {
				breaks += 1;
				if breaks > 1 {
					return false;
				}
			},
			b' ' | b'\t' | b'\r' => {},
			_ => return false,
		}
	}
	breaks == 1
}

fn ident_start(c: char) -> bool {
	c.is_alphabetic() || c == '_' || c == '$'
}

fn ident_continue(c: char) -> bool {
	c.is_alphanumeric() || c == '_' || c == '$'
}

/// Whether `s` is an ECMAScript identifier name (a JSON5 unquoted key).
pub(super) fn is_ident(s: &str) -> bool {
	let mut chars = s.chars();
	chars.next().is_some_and(ident_start) && chars.all(ident_continue)
}
