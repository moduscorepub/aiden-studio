//! Recursive-descent PDF object and content-stream parser (ISO 32000-1 §7.3,
//! §7.8).

use std::sync::Arc;

use crate::{
	error::{PdfError, Result},
	lexer::{Lexer, Token, is_delimiter, is_whitespace},
	object::{Dict, ObjRef, Object, Stream},
};

/// Maximum nesting depth for arrays and dictionaries to prevent stack overflow
/// on corrupt inputs.
const MAX_NESTING_DEPTH: usize = 128;

/// A token parsed from a PDF page or Form `XObject` content stream.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentToken {
	/// An operand object (number, string, name, array, dictionary, boolean, or
	/// null).
	Object(Object),
	/// A graphics operator keyword (e.g. `cm`, `Tj`, `re`, `f*`, `q`, `Q`).
	Operator(String),
	/// An inline image (`BI` ... `ID` ... `EI`).
	InlineImage {
		/// Inline image parameter dictionary.
		dict: Dict,
		/// Raw encoded image payload bytes between `ID` and `EI`.
		data: Vec<u8>,
	},
}

/// Stateful parser for PDF objects, streams, and indirect object definitions.
#[derive(Clone, Debug)]
pub struct Parser<'a> {
	data:  &'a [u8],
	lexer: Lexer<'a>,
}

impl<'a> Parser<'a> {
	/// Creates a parser over `data` starting at byte offset `pos`.
	pub const fn new(data: &'a [u8], pos: usize) -> Self {
		Self { data, lexer: Lexer::new(data, pos) }
	}

	/// Returns the current byte offset of the parser cursor.
	pub const fn pos(&self) -> usize {
		self.lexer.pos()
	}

	/// Moves the parser cursor to `pos`.
	pub const fn set_pos(&mut self, pos: usize) {
		self.lexer.set_pos(pos);
	}

	/// Parses the next PDF object (including indirect references `N G R` and
	/// `stream` objects).
	///
	/// Returns `Ok(None)` at EOF or if the next token cannot start a PDF object
	/// (such as `endobj`).
	pub fn parse_object(&mut self, backing: &Arc<[u8]>) -> Result<Option<Object>> {
		self.parse_object_depth(backing, 0, true)
	}

	/// Parses an indirect object definition `N G obj <object> endobj`.
	///
	/// Returns `Ok(None)` at EOF or if the current position does not begin with
	/// `N G obj`.
	pub fn parse_indirect_object(
		&mut self,
		backing: &Arc<[u8]>,
	) -> Result<Option<(ObjRef, Object)>> {
		self.lexer.skip_whitespace_and_comments();
		let start_pos = self.lexer.pos();

		let Some(Token::Int(num)) = self.lexer.next_token() else {
			self.lexer.set_pos(start_pos);
			return Ok(None);
		};
		let Some(Token::Int(generation)) = self.lexer.next_token() else {
			self.lexer.set_pos(start_pos);
			return Ok(None);
		};
		let Some(Token::Keyword(kw)) = self.lexer.next_token() else {
			self.lexer.set_pos(start_pos);
			return Ok(None);
		};

		if kw != "obj"
			|| num < 0
			|| generation < 0
			|| num > i64::from(u32::MAX)
			|| generation > i64::from(u16::MAX)
		{
			self.lexer.set_pos(start_pos);
			return Ok(None);
		}

		let obj_ref = ObjRef::new(num as u32, generation as u16);

		// Empty indirect object `N G obj endobj` evaluates to `null`.
		let after_obj = self.lexer.pos();
		if let Some(Token::Keyword(next_kw)) = self.lexer.next_token()
			&& next_kw == "endobj"
		{
			return Ok(Some((obj_ref, Object::Null)));
		}
		self.lexer.set_pos(after_obj);

		let obj = self
			.parse_object_depth(backing, 0, true)?
			.unwrap_or(Object::Null);

		// Consume optional trailing `endobj` without swallowing unrelated tokens
		// if omitted.
		let before_endobj = self.lexer.pos();
		if !matches!(self.lexer.next_token(), Some(Token::Keyword(ref k)) if k == "endobj") {
			self.lexer.set_pos(before_endobj);
		}

		Ok(Some((obj_ref, obj)))
	}

	/// Parses an object with nesting depth tracking.
	fn parse_object_depth(
		&mut self,
		backing: &Arc<[u8]>,
		depth: usize,
		allow_stream: bool,
	) -> Result<Option<Object>> {
		if depth > MAX_NESTING_DEPTH {
			return Err(PdfError::InvalidPdf("maximum object nesting depth exceeded".to_string()));
		}
		let saved = self.lexer.pos();
		let Some(tok) = self.lexer.next_token() else {
			return Ok(None);
		};
		self.parse_from_token(tok, saved, backing, depth, allow_stream)
	}

	/// Finishes parsing an object given its leading token.
	fn parse_from_token(
		&mut self,
		tok: Token,
		token_start: usize,
		backing: &Arc<[u8]>,
		depth: usize,
		allow_stream: bool,
	) -> Result<Option<Object>> {
		if depth > MAX_NESTING_DEPTH {
			return Err(PdfError::InvalidPdf("maximum object nesting depth exceeded".to_string()));
		}
		match tok {
			Token::Null => Ok(Some(Object::Null)),
			Token::Bool(b) => Ok(Some(Object::Bool(b))),
			Token::Real(r) => Ok(Some(Object::Real(r))),
			Token::Name(n) => Ok(Some(Object::Name(n))),
			Token::String(s) => Ok(Some(Object::String(s))),
			Token::Int(n) => {
				if u32::try_from(n).is_ok() {
					let after_n = self.lexer.pos();
					if let Some(Token::Int(g)) = self.lexer.next_token()
						&& g >= 0
						&& g <= i64::from(u16::MAX)
						&& let Some(Token::Keyword(k)) = self.lexer.next_token()
						&& k == "R"
					{
						return Ok(Some(Object::Reference(ObjRef::new(n as u32, g as u16))));
					}
					self.lexer.set_pos(after_n);
				}
				Ok(Some(Object::Int(n)))
			},
			Token::ArrayStart => {
				let mut items = Vec::new();
				loop {
					let before = self.lexer.pos();
					match self.lexer.next_token() {
						None | Some(Token::ArrayEnd) => break,
						Some(Token::DictEnd) => {
							// Recover from unclosed array inside a dict.
							self.lexer.set_pos(before);
							break;
						},
						Some(Token::Keyword(ref k)) if k == "endobj" => {
							self.lexer.set_pos(before);
							break;
						},
						Some(inner) => {
							if let Some(val) =
								self.parse_from_token(inner, before, backing, depth + 1, false)?
							{
								items.push(val);
							}
						},
					}
				}
				Ok(Some(Object::Array(items)))
			},
			Token::DictStart => {
				let mut dict = Dict::new();
				loop {
					let before = self.lexer.pos();
					match self.lexer.next_token() {
						None | Some(Token::DictEnd) => break,
						Some(Token::Keyword(ref k)) if k == "endobj" => {
							self.lexer.set_pos(before);
							break;
						},
						Some(Token::Name(key)) => {
							let val_before = self.lexer.pos();
							match self.lexer.next_token() {
								None | Some(Token::DictEnd) => {
									self.lexer.set_pos(val_before);
									break;
								},
								Some(val_tok) => {
									if let Some(val) = self.parse_from_token(
										val_tok,
										val_before,
										backing,
										depth + 1,
										false,
									)? {
										dict.insert(key, val);
									}
								},
							}
						},
						Some(_) => {
							// Skip stray non-name tokens inside malformed
							// dictionaries.
						},
					}
				}

				if allow_stream {
					let after_dict = self.lexer.pos();
					if let Some(Token::Keyword(kw)) = self.lexer.next_token()
						&& kw == "stream"
					{
						let stream = self.parse_stream_after_keyword(dict, backing);
						return Ok(Some(Object::Stream(stream)));
					}
					self.lexer.set_pos(after_dict);
				}

				Ok(Some(Object::Dict(dict)))
			},
			Token::ArrayEnd | Token::DictEnd | Token::Keyword(_) => {
				self.lexer.set_pos(token_start);
				Ok(None)
			},
		}
	}

	/// Parses stream bytes immediately after the `stream` keyword has been
	/// consumed.
	fn parse_stream_after_keyword(&mut self, dict: Dict, backing: &Arc<[u8]>) -> Stream {
		let len = self.data.len();
		let mut pos = self.lexer.pos();

		// Some generators emit horizontal spaces between `stream` and the EOL.
		let mut probe = pos;
		while probe < len && (self.data[probe] == b' ' || self.data[probe] == b'\t') {
			probe += 1;
		}
		if probe < len && (self.data[probe] == b'\r' || self.data[probe] == b'\n') {
			pos = probe;
		}

		// Consume a single EOL (`\r\n`, `\n`, or `\r`) after `stream`.
		if pos < len {
			if self.data[pos] == b'\r' {
				pos += 1;
				if pos < len && self.data[pos] == b'\n' {
					pos += 1;
				}
			} else if self.data[pos] == b'\n' {
				pos += 1;
			}
		}

		let stream_start = pos;

		// Prefer direct `/Length` when `endstream` can be validated right after
		// it.
		if let Some(declared) = dict.get_i64("Length")
			&& declared >= 0
		{
			let declared_len = declared as usize;
			if let Some(candidate_end) = stream_start.checked_add(declared_len)
				&& candidate_end <= len
				&& let Some(after_endstream) = self.match_endstream_near(candidate_end)
			{
				self.lexer.set_pos(after_endstream);
				return Stream::slice(dict, Arc::clone(backing), stream_start, declared_len);
			}
		}

		// Fallback (indirect `/Length` or inaccurate direct `/Length`): scan for
		// `endstream`.
		let (stream_len, after_endstream) = self.scan_to_endstream(stream_start);
		self.lexer.set_pos(after_endstream);
		Stream::slice(dict, Arc::clone(backing), stream_start, stream_len)
	}

	/// Checks whether `endstream` appears at `pos` (after optional
	/// whitespace/comments).
	///
	/// Returns the byte position immediately after `endstream` on match.
	fn match_endstream_near(&self, pos: usize) -> Option<usize> {
		let mut probe = Lexer::new(self.data, pos);
		probe.skip_whitespace_and_comments();
		let rem = probe.remaining();
		if rem.starts_with(b"endstream") {
			let after = probe.pos() + b"endstream".len();
			if after == self.data.len()
				|| is_whitespace(self.data[after])
				|| is_delimiter(self.data[after])
			{
				return Some(after);
			}
		}
		None
	}

	/// Scans forward from `stream_start` for `endstream`, stripping a single
	/// preceding EOL.
	fn scan_to_endstream(&self, stream_start: usize) -> (usize, usize) {
		let needle = b"endstream";
		let haystack = &self.data[stream_start..];
		let mut first_match: Option<usize> = None;

		let mut i = 0;
		while i + needle.len() <= haystack.len() {
			if &haystack[i..i + needle.len()] == needle {
				let after_rel = i + needle.len();
				let clean_after = after_rel == haystack.len()
					|| is_whitespace(haystack[after_rel])
					|| is_delimiter(haystack[after_rel]);
				if clean_after {
					first_match = Some(i);
					break;
				}
				if first_match.is_none() {
					first_match = Some(i);
				}
			}
			i += 1;
		}

		let Some(rel_pos) = first_match else {
			return (haystack.len(), self.data.len());
		};

		let mut raw_len = rel_pos;
		if raw_len >= 2 && haystack[raw_len - 2] == b'\r' && haystack[raw_len - 1] == b'\n' {
			raw_len -= 2;
		} else if raw_len >= 1 && (haystack[raw_len - 1] == b'\n' || haystack[raw_len - 1] == b'\r') {
			raw_len -= 1;
		}

		(raw_len, stream_start + rel_pos + needle.len())
	}
}

/// Parses a PDF content stream into operand objects, operator keywords, and
/// inline images.
pub fn parse_content_tokens(data: &[u8]) -> Vec<ContentToken> {
	let mut lexer = Lexer::new(data, 0);
	let mut out = Vec::new();

	while let Some(tok) = lexer.next_token() {
		match tok {
			Token::Keyword(kw) => {
				if kw == "BI" {
					out.push(parse_inline_image(data, &mut lexer));
				} else {
					out.push(ContentToken::Operator(kw));
				}
			},
			other => {
				if let Some(obj) = parse_content_object(other, &mut lexer, 0) {
					out.push(ContentToken::Object(obj));
				}
			},
		}
	}

	out
}

/// Parses a direct operand object inside a content stream (no indirect
/// references or streams).
fn parse_content_object(tok: Token, lexer: &mut Lexer<'_>, depth: usize) -> Option<Object> {
	if depth > MAX_NESTING_DEPTH {
		return None;
	}
	match tok {
		Token::Null => Some(Object::Null),
		Token::Bool(b) => Some(Object::Bool(b)),
		Token::Int(i) => Some(Object::Int(i)),
		Token::Real(r) => Some(Object::Real(r)),
		Token::Name(n) => Some(Object::Name(n)),
		Token::String(s) => Some(Object::String(s)),
		Token::ArrayStart => {
			let mut items = Vec::new();
			while let Some(inner) = lexer.next_token() {
				match inner {
					Token::ArrayEnd => break,
					_ => {
						if let Some(obj) = parse_content_object(inner, lexer, depth + 1) {
							items.push(obj);
						}
					},
				}
			}
			Some(Object::Array(items))
		},
		Token::DictStart => {
			let mut dict = Dict::new();
			while let Some(inner) = lexer.next_token() {
				match inner {
					Token::DictEnd => break,
					Token::Name(key) => {
						let before = lexer.pos();
						if let Some(val_tok) = lexer.next_token() {
							if matches!(val_tok, Token::DictEnd) {
								lexer.set_pos(before);
								break;
							}
							if let Some(val) = parse_content_object(val_tok, lexer, depth + 1) {
								dict.insert(key, val);
							}
						}
					},
					_ => {},
				}
			}
			Some(Object::Dict(dict))
		},
		Token::ArrayEnd | Token::DictEnd | Token::Keyword(_) => None,
	}
}

/// Parses an inline image starting immediately after the `BI` operator.
fn parse_inline_image(data: &[u8], lexer: &mut Lexer<'_>) -> ContentToken {
	let mut dict = Dict::new();
	while let Some(tok) = lexer.next_token() {
		match tok {
			Token::Keyword(kw) if kw == "ID" => break,
			Token::Name(key) => {
				let before = lexer.pos();
				match lexer.next_token() {
					Some(Token::Keyword(kw)) if kw == "ID" => break,
					Some(val_tok) => {
						if let Some(val) = parse_content_object(val_tok, lexer, 0) {
							dict.insert(key, val);
						}
					},
					None => {
						lexer.set_pos(before);
						break;
					},
				}
			},
			_ => {},
		}
	}

	// ISO 32000-1 §8.9.7: `ID` is followed by a single whitespace byte (or
	// CRLF).
	let mut img_start = lexer.pos();
	if img_start < data.len() {
		if data[img_start] == b'\r' {
			img_start += 1;
			if img_start < data.len() && data[img_start] == b'\n' {
				img_start += 1;
			}
		} else if is_whitespace(data[img_start]) {
			img_start += 1;
		}
	}

	let (img_end, after_ei) = find_inline_image_end(data, img_start);
	lexer.set_pos(after_ei);

	ContentToken::InlineImage { dict, data: data[img_start..img_end].to_vec() }
}

/// Finds the `EI` terminator of an inline image, skipping false-positive `EI`
/// byte pairs inside binary image payloads by validating that the bytes
/// following `EI` resemble PDF content syntax.
fn find_inline_image_end(data: &[u8], img_start: usize) -> (usize, usize) {
	let len = data.len();
	let mut fallback: Option<(usize, usize)> = None;

	// Pass 1: prefer `EI` preceded by whitespace (or ASCII filter EOD `>`) and
	// followed by plausible PDF content tokens.
	for i in img_start..len.saturating_sub(1) {
		if data[i] == b'E' && data[i + 1] == b'I' {
			let after = i + 2;
			let after_ok = after == len || is_whitespace(data[after]) || is_delimiter(data[after]);
			if !after_ok {
				continue;
			}
			let before_ws = i == img_start || is_whitespace(data[i - 1]);
			let before_ascii_eod = i > img_start && data[i - 1] == b'>';
			if is_plausible_post_ei(&data[after..]) {
				if before_ws || before_ascii_eod {
					let trimmed_end = if before_ws {
						trim_single_ws(data, img_start, i)
					} else {
						i
					};
					return (trimmed_end, after);
				}
				if fallback.is_none() {
					fallback = Some((i, after));
				}
			}
		}
	}

	if let Some(found) = fallback {
		return found;
	}

	// Pass 2: fallback to the last `EI` followed by whitespace/EOF if lookahead
	// rejected all.
	for i in (img_start..len.saturating_sub(1)).rev() {
		if data[i] == b'E' && data[i + 1] == b'I' {
			let after = i + 2;
			if after == len || is_whitespace(data[after]) || is_delimiter(data[after]) {
				let trimmed_end = trim_single_ws(data, img_start, i);
				return (trimmed_end, after);
			}
		}
	}

	(len, len)
}

/// Strips at most a single separator whitespace (`\r\n`, `\n`, `\r`, or ` `)
/// before `EI`.
const fn trim_single_ws(data: &[u8], start: usize, end: usize) -> usize {
	if end >= start + 2 && data[end - 2] == b'\r' && data[end - 1] == b'\n' {
		end - 2
	} else if end > start && matches!(data[end - 1], b'\n' | b'\r' | b' ' | b'\t') {
		end - 1
	} else {
		end
	}
}

/// Heuristic verifying that bytes following a candidate `EI` look like PDF
/// content-stream syntax.
fn is_plausible_post_ei(after: &[u8]) -> bool {
	let mut i = 0;
	while i < after.len() && is_whitespace(after[i]) {
		i += 1;
	}
	if i >= after.len() {
		return true;
	}

	// Inspect up to 16 non-leading bytes (stopping early at string/comment
	// starts).
	let window_end = (i + 16).min(after.len());
	let mut saw_valid_char = false;
	for &b in &after[i..window_end] {
		if b == b'(' || b == b'%' {
			return true;
		}
		if is_whitespace(b) || (0x21..=0x7e).contains(&b) {
			saw_valid_char = true;
		} else {
			// Binary control byte or non-ASCII byte right after candidate `EI`.
			return false;
		}
	}
	saw_valid_char
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parse_indirect_reference_and_array() {
		let src: Arc<[u8]> = Arc::from(b"[1 0 R 2 3 4 5 R /Name (abc)]".as_slice());
		let mut p = Parser::new(&src, 0);
		let obj = p.parse_object(&src).unwrap().unwrap();
		assert_eq!(
			obj,
			Object::Array(vec![
				Object::Reference(ObjRef::new(1, 0)),
				Object::Int(2),
				Object::Int(3),
				Object::Reference(ObjRef::new(4, 5)),
				Object::Name(Arc::from("Name")),
				Object::String(b"abc".to_vec()),
			])
		);
	}

	#[test]
	fn parse_indirect_stream_with_and_without_direct_length() {
		let raw = b"7 0 obj\n<< /Length 11 >>\nstream\nhello world\nendstream\nendobj\n\
		            8 0 obj\n<< /Length 99 0 R >>\nstream\r\nabc\r\nendstream\nendobj";
		let src: Arc<[u8]> = Arc::from(raw.as_slice());
		let mut p = Parser::new(&src, 0);

		let (r1, o1) = p.parse_indirect_object(&src).unwrap().unwrap();
		assert_eq!(r1, ObjRef::new(7, 0));
		assert_eq!(o1.as_stream().unwrap().raw_bytes(), b"hello world");

		let (r2, o2) = p.parse_indirect_object(&src).unwrap().unwrap();
		assert_eq!(r2, ObjRef::new(8, 0));
		assert_eq!(o2.as_stream().unwrap().raw_bytes(), b"abc");
	}

	#[test]
	fn parse_content_stream_with_inline_image_containing_false_ei() {
		// Embed a false-positive `EI` followed by binary bytes inside the image
		// payload.
		let mut content = Vec::new();
		content.extend_from_slice(b"q 10 0 0 10 0 0 cm BI /W 2 /H 2 /BPC 8 /CS /G ID ");
		let payload = vec![0x01, b'E', b'I', 0x20, 0xff, 0x00, 0xfe, 0x02];
		content.extend_from_slice(&payload);
		content.extend_from_slice(b"\nEI Q");

		let tokens = parse_content_tokens(&content);
		assert!(matches!(tokens.first(), Some(ContentToken::Operator(op)) if op == "q"));
		let img = tokens
			.iter()
			.find_map(|t| match t {
				ContentToken::InlineImage { dict, data } => Some((dict, data)),
				_ => None,
			})
			.expect("inline image token");
		assert_eq!(img.0.get_i64("W"), Some(2));
		assert_eq!(img.0.get_name("CS"), Some("G"));
		assert_eq!(img.1.as_slice(), payload.as_slice());
		assert!(matches!(tokens.last(), Some(ContentToken::Operator(op)) if op == "Q"));
	}
}
