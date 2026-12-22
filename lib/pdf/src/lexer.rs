//! Low-level PDF tokenizer (ISO 32000-1 §7.2–7.3).

use std::sync::Arc;

/// A lexical token in a PDF file or content stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
	/// Boolean literal (`true` or `false`).
	Bool(bool),
	/// Signed integer number.
	Int(i64),
	/// Real (floating-point) number.
	Real(f64),
	/// Name object (without leading `/`, with `#XX` escapes decoded).
	Name(Arc<str>),
	/// Literal `(...)` or hexadecimal `<...>` byte string.
	String(Vec<u8>),
	/// Opening array delimiter `[`.
	ArrayStart,
	/// Closing array delimiter `]`.
	ArrayEnd,
	/// Opening dictionary delimiter `<<`.
	DictStart,
	/// Closing dictionary delimiter `>>`.
	DictEnd,
	/// The `null` object literal.
	Null,
	/// Keyword or content-stream operator (e.g. `obj`, `endobj`, `R`, `stream`,
	/// `Tj`).
	Keyword(String),
}

/// Returns `true` if `b` is a PDF whitespace byte (ISO 32000-1 Table 1).
#[inline]
pub(crate) const fn is_whitespace(b: u8) -> bool {
	matches!(b, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

/// Returns `true` if `b` is a PDF delimiter byte (ISO 32000-1 Table 2).
#[inline]
pub(crate) const fn is_delimiter(b: u8) -> bool {
	matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Decodes a single ASCII hexadecimal digit into `0..=15`.
#[inline]
pub(crate) const fn hex_nibble(b: u8) -> Option<u8> {
	match b {
		b'0'..=b'9' => Some(b - b'0'),
		b'a'..=b'f' => Some(b - b'a' + 10),
		b'A'..=b'F' => Some(b - b'A' + 10),
		_ => None,
	}
}

/// Stateful byte-level PDF lexer.
#[derive(Clone, Debug)]
pub struct Lexer<'a> {
	data: &'a [u8],
	pos:  usize,
}

impl<'a> Lexer<'a> {
	/// Creates a lexer over `data` starting at byte offset `pos`.
	pub const fn new(data: &'a [u8], pos: usize) -> Self {
		let clamped = if pos > data.len() { data.len() } else { pos };
		Self { data, pos: clamped }
	}

	/// Returns the current byte offset within the underlying slice.
	pub const fn pos(&self) -> usize {
		self.pos
	}

	/// Moves the read cursor to `pos` (clamped to the input length).
	pub const fn set_pos(&mut self, pos: usize) {
		self.pos = if pos > self.data.len() {
			self.data.len()
		} else {
			pos
		};
	}

	/// Peeks at the next byte without advancing the cursor.
	pub fn peek_byte(&self) -> Option<u8> {
		self.data.get(self.pos).copied()
	}

	/// Returns the remaining unread slice of input bytes.
	pub fn remaining(&self) -> &'a [u8] {
		&self.data[self.pos..]
	}

	/// Advances past any PDF whitespace and `% ...` comments.
	pub const fn skip_whitespace_and_comments(&mut self) {
		let len = self.data.len();
		while self.pos < len {
			let b = self.data[self.pos];
			if is_whitespace(b) {
				self.pos += 1;
			} else if b == b'%' {
				self.pos += 1;
				while self.pos < len {
					let c = self.data[self.pos];
					if c == b'\r' || c == b'\n' {
						break;
					}
					self.pos += 1;
				}
			} else {
				break;
			}
		}
	}

	/// Reads and returns the next PDF [`Token`], or `None` at end of input.
	pub fn next_token(&mut self) -> Option<Token> {
		self.skip_whitespace_and_comments();
		let b = self.peek_byte()?;
		match b {
			b'[' => {
				self.pos += 1;
				Some(Token::ArrayStart)
			},
			b']' => {
				self.pos += 1;
				Some(Token::ArrayEnd)
			},
			b'<' => {
				if self.data.get(self.pos + 1) == Some(&b'<') {
					self.pos += 2;
					Some(Token::DictStart)
				} else {
					Some(Token::String(self.read_hex_string()))
				}
			},
			b'>' => {
				if self.data.get(self.pos + 1) == Some(&b'>') {
					self.pos += 2;
					Some(Token::DictEnd)
				} else {
					self.pos += 1;
					Some(Token::Keyword(">".to_string()))
				}
			},
			b'(' => Some(Token::String(self.read_literal_string())),
			b'/' => Some(Token::Name(self.read_name())),
			b'{' | b'}' | b')' => {
				self.pos += 1;
				Some(Token::Keyword((b as char).to_string()))
			},
			_ => Some(self.read_number_or_keyword()),
		}
	}

	/// Reads a literal string `(...)` with nested parentheses and escape
	/// sequences.
	fn read_literal_string(&mut self) -> Vec<u8> {
		// Consume opening `(`.
		self.pos += 1;
		let mut out = Vec::new();
		let mut depth = 1usize;
		let len = self.data.len();

		while self.pos < len && depth > 0 {
			let b = self.data[self.pos];
			self.pos += 1;
			match b {
				b'(' => {
					depth += 1;
					out.push(b'(');
				},
				b')' => {
					depth -= 1;
					if depth > 0 {
						out.push(b')');
					}
				},
				b'\r' => {
					// Normalize CR and CRLF to LF inside literal strings (ISO
					// 32000-1 §7.3.4.2).
					if self.pos < len && self.data[self.pos] == b'\n' {
						self.pos += 1;
					}
					out.push(b'\n');
				},
				b'\\' => {
					if self.pos >= len {
						break;
					}
					let esc = self.data[self.pos];
					self.pos += 1;
					match esc {
						b'n' => out.push(b'\n'),
						b'r' => out.push(b'\r'),
						b't' => out.push(b'\t'),
						b'b' => out.push(0x08),
						b'f' => out.push(0x0c),
						b'(' => out.push(b'('),
						b')' => out.push(b')'),
						b'\\' => out.push(b'\\'),
						b'\r' => {
							// Line continuation `\<CR>` or `\<CR><LF>`.
							if self.pos < len && self.data[self.pos] == b'\n' {
								self.pos += 1;
							}
						},
						b'\n' => {
							// Line continuation `\<LF>`.
						},
						b'0'..=b'7' => {
							let mut val = u32::from(esc - b'0');
							for _ in 0..2 {
								if let Some(&next) = self.data.get(self.pos)
									&& (b'0'..=b'7').contains(&next)
								{
									val = (val << 3) | u32::from(next - b'0');
									self.pos += 1;
								} else {
									break;
								}
							}
							out.push((val & 0xff) as u8);
						},
						other => {
							// ISO 32000-1 §7.3.4.2: reverse solidus before other chars
							// is ignored.
							out.push(other);
						},
					}
				},
				_ => out.push(b),
			}
		}

		out
	}

	/// Reads a hexadecimal string `<...>`, ignoring whitespace and padding an
	/// odd nibble with `0`.
	fn read_hex_string(&mut self) -> Vec<u8> {
		// Consume opening `<`.
		self.pos += 1;
		let mut out = Vec::new();
		let mut high: Option<u8> = None;
		let len = self.data.len();

		while self.pos < len {
			let b = self.data[self.pos];
			self.pos += 1;
			if b == b'>' {
				break;
			}
			if is_whitespace(b) {
				continue;
			}
			if let Some(nibble) = hex_nibble(b) {
				if let Some(hi) = high.take() {
					out.push((hi << 4) | nibble);
				} else {
					high = Some(nibble);
				}
			}
		}

		if let Some(hi) = high {
			out.push(hi << 4);
		}
		out
	}

	/// Reads a PDF Name `/Foo#20Bar` with `#XX` hex escape decoding.
	fn read_name(&mut self) -> Arc<str> {
		// Consume leading `/`.
		self.pos += 1;
		let mut bytes = Vec::new();
		let len = self.data.len();

		while self.pos < len {
			let b = self.data[self.pos];
			if is_whitespace(b) || is_delimiter(b) {
				break;
			}
			if b == b'#'
				&& self.pos + 2 < len
				&& let (Some(hi), Some(lo)) =
					(hex_nibble(self.data[self.pos + 1]), hex_nibble(self.data[self.pos + 2]))
			{
				bytes.push((hi << 4) | lo);
				self.pos += 3;
			} else {
				bytes.push(b);
				self.pos += 1;
			}
		}

		match String::from_utf8(bytes) {
			Ok(s) => Arc::from(s),
			Err(err) => Arc::from(String::from_utf8_lossy(err.as_bytes())),
		}
	}

	/// Reads a regular token and classifies it as `Bool`, `Null`, `Int`, `Real`,
	/// or `Keyword`.
	fn read_number_or_keyword(&mut self) -> Token {
		let start = self.pos;
		let len = self.data.len();
		while self.pos < len {
			let b = self.data[self.pos];
			if is_whitespace(b) || is_delimiter(b) {
				break;
			}
			self.pos += 1;
		}
		let slice = &self.data[start..self.pos];

		match slice {
			b"true" => return Token::Bool(true),
			b"false" => return Token::Bool(false),
			b"null" => return Token::Null,
			_ => {},
		}

		if let Some(num) = try_parse_number(slice) {
			return num;
		}

		let kw = match std::str::from_utf8(slice) {
			Ok(s) => s.to_string(),
			Err(_) => String::from_utf8_lossy(slice).into_owned(),
		};
		Token::Keyword(kw)
	}
}

/// Attempts to parse `slice` as a PDF integer or real number (ISO 32000-1
/// §7.3.3).
fn try_parse_number(slice: &[u8]) -> Option<Token> {
	if slice.is_empty() {
		return None;
	}
	let mut idx = 0;
	if slice[idx] == b'+' || slice[idx] == b'-' {
		idx += 1;
	}
	let mut saw_digit = false;
	let mut saw_dot = false;
	while idx < slice.len() {
		let b = slice[idx];
		if b.is_ascii_digit() {
			saw_digit = true;
		} else if b == b'.' && !saw_dot {
			saw_dot = true;
		} else {
			return None;
		}
		idx += 1;
	}
	if !saw_digit {
		return None;
	}

	let s = std::str::from_utf8(slice).ok()?;
	if saw_dot {
		let val = s.parse::<f64>().ok()?;
		if val.is_finite() {
			Some(Token::Real(val))
		} else {
			None
		}
	} else if let Ok(val) = s.parse::<i64>() {
		Some(Token::Int(val))
	} else {
		let val = s.parse::<f64>().ok()?;
		if val.is_finite() {
			Some(Token::Real(val))
		} else {
			None
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn collect_tokens(input: &[u8]) -> Vec<Token> {
		let mut lexer = Lexer::new(input, 0);
		let mut out = Vec::new();
		while let Some(tok) = lexer.next_token() {
			out.push(tok);
		}
		out
	}

	#[test]
	fn whitespace_and_comments() {
		let input = b"\x00\t\x0C\r\n % comment here\r\ntrue % trailing\nfalse null";
		assert_eq!(collect_tokens(input), vec![Token::Bool(true), Token::Bool(false), Token::Null]);
	}

	#[test]
	fn numbers_and_delimiters() {
		let input = b"[0 -42 +17 3.25 -.5 +.25 12.] << /Key 1 0 R >>";
		assert_eq!(collect_tokens(input), vec![
			Token::ArrayStart,
			Token::Int(0),
			Token::Int(-42),
			Token::Int(17),
			Token::Real(3.25),
			Token::Real(-0.5),
			Token::Real(0.25),
			Token::Real(12.0),
			Token::ArrayEnd,
			Token::DictStart,
			Token::Name(Arc::from("Key")),
			Token::Int(1),
			Token::Int(0),
			Token::Keyword("R".to_string()),
			Token::DictEnd,
		]);
	}

	#[test]
	fn literal_strings_and_escapes() {
		let input = b"(Hello (nested) \\n\\r\\t\\b\\f\\(\\)\\\\\\101\\53\\\r\nworld\r\nend)";
		assert_eq!(collect_tokens(input), vec![Token::String(
			b"Hello (nested) \n\r\t\x08\x0C()\\A+world\nend".to_vec()
		)]);
	}

	#[test]
	fn hex_strings_and_names() {
		let input = b"<48 65 6c\n6C 6f> <ABC> /Foo#20Bar#2F1 /Empty";
		assert_eq!(collect_tokens(input), vec![
			Token::String(b"Hello".to_vec()),
			Token::String(vec![0xab, 0xc0]),
			Token::Name(Arc::from("Foo Bar/1")),
			Token::Name(Arc::from("Empty")),
		]);
	}
}
