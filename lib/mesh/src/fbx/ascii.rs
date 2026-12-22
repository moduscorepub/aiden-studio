//! ASCII FBX (6.x and 7.x): `Name: value, value {` nodes nesting in braces,
//! `;` comments, quoted strings, bare words (`Y`, `T`), number lists that
//! continue on lines starting with a comma (FBX 6), and `*N { a: … }`
//! arrays (FBX 7).

use super::tree::{Array, Tree, Value};

/// Reads the nodes of an ASCII FBX file. Lenient: a line without a
/// `Name:` is skipped (counted), unclosed nodes close at the end.
pub fn read(text: &[u8]) -> (Tree<'_>, usize) {
	let mut lexer = Lexer { s: text, pos: 0, tree: Tree::default(), skipped: 0 };
	lexer.run();
	(lexer.tree, lexer.skipped)
}

/// Reading state.
struct Lexer<'a> {
	/// The text.
	s:       &'a [u8],
	/// Read position.
	pos:     usize,
	/// The nodes read so far.
	tree:    Tree<'a>,
	/// Lines skipped.
	skipped: usize,
}

/// Bytes that end a bare token.
const fn delimiter(b: u8) -> bool {
	matches!(b, b',' | b'{' | b'}' | b';' | b'"' | b':') || b.is_ascii_whitespace()
}

impl<'a> Lexer<'a> {
	/// The byte at the read position.
	fn peek(&self) -> Option<u8> {
		self.s.get(self.pos).copied()
	}

	/// Skips whitespace (newlines too) and comments.
	fn skip_space(&mut self) {
		while let Some(b) = self.peek() {
			if b.is_ascii_whitespace() {
				self.pos += 1;
			} else if b == b';' {
				self.skip_line();
			} else {
				break;
			}
		}
	}

	/// Skips spaces and tabs (not newlines).
	fn skip_blank(&mut self) {
		while matches!(self.peek(), Some(b' ' | b'\t' | b'\r')) {
			self.pos += 1;
		}
	}

	/// Skips to the end of the line (before the newline).
	fn skip_line(&mut self) {
		while self.peek().is_some_and(|b| b != b'\n') {
			self.pos += 1;
		}
	}

	/// Reads every node.
	fn run(&mut self) {
		let mut stack: Vec<u32> = Vec::new();
		loop {
			self.skip_space();
			let Some(b) = self.peek() else {
				return;
			};
			if b == b'}' {
				self.pos += 1;
				stack.pop();
				continue;
			}
			let start = self.pos;
			while self.peek().is_some_and(|b| !delimiter(b)) {
				self.pos += 1;
			}
			if self.peek() != Some(b':') || self.pos == start {
				self.skipped += 1;
				self.pos = self.pos.max(start + 1);
				self.skip_line();
				continue;
			}
			let name = &self.s[start..self.pos];
			self.pos += 1;
			let id = self.tree.open(stack.last().copied().unwrap_or(0), name);
			if self.values() {
				stack.push(id);
			}
		}
	}

	/// Reads the values of the node opened last; true when a `{` opens its
	/// children.
	fn values(&mut self) -> bool {
		// A line ending in a comma continues on the next.
		let mut open = false;
		loop {
			self.skip_blank();
			let Some(b) = self.peek() else {
				return false;
			};
			match b {
				b';' => {
					self.skip_line();
					continue;
				},
				b'\n' => {
					let line_end = self.pos;
					self.skip_space();
					match self.peek() {
						Some(b',') => {
							self.pos += 1;
							open = true;
						},
						Some(b'{') => {
							self.pos += 1;
							return true;
						},
						// `Key:` with its values on the lines below (FBX 6).
						Some(b) if open || (b != b'}' && b != b'"' && !self.node_ahead()) => {},
						_ => {
							self.pos = line_end;
							return false;
						},
					}
					continue;
				},
				b',' => {
					self.pos += 1;
					open = true;
					continue;
				},
				b'{' => {
					self.pos += 1;
					return true;
				},
				b'}' => return false,
				b'"' => {
					let start = self.pos + 1;
					let len = self.s[start..].iter().position(|&c| c == b'"');
					let end = len.map_or(self.s.len(), |n| start + n);
					self.tree.push(Value::Str(&self.s[start..end]));
					self.pos = (end + 1).min(self.s.len());
				},
				b'*' => {
					self.pos += 1;
					let count = self.token();
					self.skip_blank();
					if self.peek() == Some(b'{') {
						self.pos += 1;
						let numbers = self.array(count);
						self.tree.push(Value::Array(Array::Numbers(numbers)));
					} else if let Some(n) = number(count) {
						self.tree.push(n);
					}
				},
				_ => {
					let token = self.token();
					if token.is_empty() {
						// A stray ':' among the values.
						self.pos += 1;
					} else {
						self.tree.push(number(token).unwrap_or(Value::Str(token)));
					}
				},
			}
			open = false;
		}
	}

	/// Whether a `Name:` (a node) starts at the read position.
	fn node_ahead(&self) -> bool {
		let rest = &self.s[self.pos..];
		let len = rest
			.iter()
			.position(|&b| delimiter(b))
			.unwrap_or(rest.len());
		len > 0 && rest.get(len) == Some(&b':')
	}

	/// The bare token at the read position.
	fn token(&mut self) -> &'a [u8] {
		let s: &'a [u8] = self.s;
		let start = self.pos;
		while self.peek().is_some_and(|b| !delimiter(b)) {
			self.pos += 1;
		}
		&s[start..self.pos]
	}

	/// The numbers of an `*N { a: … }` array body, up to its `}`; `count`
	/// (the `N`) reserves room, capped by what the text could hold.
	fn array(&mut self, count: &[u8]) -> Vec<f64> {
		let room = self.s.len().saturating_sub(self.pos) / 2;
		let declared = std::str::from_utf8(count)
			.ok()
			.and_then(|c| c.parse::<usize>().ok());
		let mut numbers = Vec::with_capacity(declared.unwrap_or(0).min(room));
		loop {
			self.skip_space();
			let Some(b) = self.peek() else {
				return numbers;
			};
			match b {
				b'}' => {
					self.pos += 1;
					return numbers;
				},
				b',' => self.pos += 1,
				_ => {
					let token = self.token();
					if self.peek() == Some(b':') {
						// The `a:` key.
						self.pos += 1;
					} else if token.is_empty() {
						self.pos += 1;
					} else if let Some(f) = real(token) {
						numbers.push(f);
					}
				},
			}
		}
	}
}

/// A numeric token as an integer or real value.
fn number(token: &[u8]) -> Option<Value<'_>> {
	let first = *token.first()?;
	if !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.')) {
		return None;
	}
	let text = std::str::from_utf8(token).ok()?;
	if let Ok(i) = text.parse::<i64>() {
		return Some(Value::Int(i));
	}
	real(token).map(Value::Float)
}

/// A real token; `1.#INF`/`-1.#IND` spellings (MSVC printf) read as
/// infinite and NaN.
fn real(token: &[u8]) -> Option<f64> {
	let text = std::str::from_utf8(token).ok()?;
	if let Ok(f) = text.parse::<f64>() {
		return Some(f);
	}
	let negative = text.starts_with('-');
	if text.contains("#INF") {
		Some(if negative {
			f64::NEG_INFINITY
		} else {
			f64::INFINITY
		})
	} else if text.contains("#IND") || text.contains("#QNAN") || text.contains("#SNAN") {
		Some(f64::NAN)
	} else {
		None
	}
}
