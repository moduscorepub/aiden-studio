//! `.usda` text layers: the Sdf text grammar (layer, prim, variant and
//! property metadata, typed values, list ops, connections, relationships,
//! time samples) into a [`Layer`].
//!
//! Parsing is recursive descent straight over the bytes; numeric arrays
//! (points, indices) read without building a syntax tree. A streamed layer
//! keeps what it read: prims still open stay incomplete (their geometry
//! waits), properties appear only once their whole value has arrived.

use std::borrow::Cow;

use super::layer::{Fields, Layer, ListOp, Names, Property, Reference, Value, field, set_field};
use crate::Error;

/// A parsed layer and whether a syntax error cut it short.
pub struct Parsed {
	/// What was read.
	pub layer:   Layer,
	/// A complete input stopped at a syntax error (the rest is lost).
	pub damaged: bool,
}

/// Parses a `.usda` layer; `partial` input stops quietly where it ends.
pub fn parse(src: &[u8], partial: bool, names: &mut Names) -> Result<Parsed, Error> {
	let src = src.strip_prefix(b"\xef\xbb\xbf").unwrap_or(src);
	let mut parser = Parser { src, pos: 0, depth: 0, names, layer: Layer::default() };
	match parser.layer_body() {
		Ok(()) => Ok(Parsed { layer: parser.layer, damaged: false }),
		Err(_) if partial => Ok(Parsed { layer: parser.layer, damaged: false }),
		Err(fail) => {
			let line = src[..fail.at.min(src.len())].split(|&b| b == b'\n').count();
			if parser.layer.specs.len() > 1 {
				tracing::debug!(line, what = fail.what, "usda syntax error; keeping what was read");
				Ok(Parsed { layer: parser.layer, damaged: true })
			} else {
				Err(Error::Malformed(aiden_i18n::tr!(
					"error.usda_on_line",
					detail = expectation(fail.what),
					line = line
				)))
			}
		},
	}
}

fn expectation(what: &str) -> std::borrow::Cow<'_, str> {
	match what {
		"a closing bracket" => aiden_i18n::tr!("error.usda_expected_a_closing_bracket"),
		"a name" => aiden_i18n::tr!("error.usda_expected_a_name"),
		"a number" => aiden_i18n::tr!("error.usda_expected_a_number"),
		"a path" => aiden_i18n::tr!("error.usda_expected_a_path"),
		"a reference" => aiden_i18n::tr!("error.usda_expected_a_reference"),
		"a string" => aiden_i18n::tr!("error.usda_expected_a_string"),
		"a value" => aiden_i18n::tr!("error.usda_expected_a_value"),
		"a variant name" => aiden_i18n::tr!("error.usda_expected_a_variant_name"),
		"an integer" => aiden_i18n::tr!("error.usda_expected_an_integer"),
		"less nesting" => aiden_i18n::tr!("error.usda_expected_less_nesting"),
		"more input" => aiden_i18n::tr!("error.usda_expected_more_input"),
		"the asset path's end" => aiden_i18n::tr!("error.usda_expected_the_asset_path_s_end"),
		"the path's end" => aiden_i18n::tr!("error.usda_expected_the_path_s_end"),
		"the string's end" => aiden_i18n::tr!("error.usda_expected_the_string_s_end"),
		_ => std::borrow::Cow::Borrowed(what),
	}
}

/// Where and why parsing stopped.
#[derive(Debug)]
struct Fail {
	/// Byte offset.
	at:   usize,
	/// What was expected.
	what: &'static str,
}

/// Parse result.
type R<T> = Result<T, Fail>;

/// Deepest nesting of prims, tuples, lists and dictionaries read (hostile
/// input must not exhaust the stack).
const MAX_NESTING: usize = 256;

/// The declared type of an attribute or dictionary entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
	/// `bool`.
	Bool,
	/// `uchar`, `int`, `uint` and their tuples.
	Int,
	/// `int64`, `uint64`.
	Int64,
	/// `half`, `float` and float-based roles.
	Float,
	/// `double`, `timecode`, double-based roles and matrices.
	Double,
	/// `quath`, `quatf`.
	QuatF,
	/// `quatd`.
	QuatD,
	/// `token`, `string`.
	Token,
	/// `asset`.
	Asset,
	/// `dictionary`.
	Dict,
	/// Anything else (`opaque`, `pathExpression`, unknown): parsed loosely.
	Other,
}

/// A declared type: element kind, tuple width, array or scalar.
#[derive(Clone, Copy, Debug)]
struct Ty {
	/// Element kind.
	kind:  Kind,
	/// Numbers per element.
	width: usize,
	/// `[]`.
	array: bool,
}

/// The type a type name declares.
fn ty(name: &str, array: bool) -> Ty {
	let simple = |kind| Ty { kind, width: 1, array };
	match name {
		"bool" => return simple(Kind::Bool),
		"uchar" | "int" | "uint" => return simple(Kind::Int),
		"int64" | "uint64" => return simple(Kind::Int64),
		"half" | "float" => return simple(Kind::Float),
		"double" | "timecode" => return simple(Kind::Double),
		"string" | "token" => return simple(Kind::Token),
		"asset" => return simple(Kind::Asset),
		"dictionary" => return simple(Kind::Dict),
		"quath" | "quatf" => return Ty { kind: Kind::QuatF, width: 4, array },
		"quatd" => return Ty { kind: Kind::QuatD, width: 4, array },
		"frame4d" => return Ty { kind: Kind::Double, width: 16, array },
		_ => {},
	}
	let bytes = name.as_bytes();
	if let Some(n) = name.strip_circumfix("matrix", 'd')
		&& let Ok(n) = n.parse::<usize>()
		&& (2..=4).contains(&n)
	{
		return Ty { kind: Kind::Double, width: n * n, array };
	}
	match bytes {
		// float3, int2, double4, half3.
		[.., d @ b'2'..=b'4'] => {
			let width = usize::from(d - b'0');
			let kind = match &name[..name.len() - 1] {
				"int" => Kind::Int,
				"half" | "float" => Kind::Float,
				"double" => Kind::Double,
				_ => Kind::Other,
			};
			Ty { kind, width, array }
		},
		// point3f, normal3d, color4h, texCoord2f, vector3f.
		[.., d @ b'2'..=b'4', p @ (b'h' | b'f' | b'd')] => {
			let role = &name[..name.len() - 2];
			let known = ["point", "normal", "vector", "color", "texCoord"].contains(&role);
			let kind = match (known, p) {
				(false, _) => Kind::Other,
				(true, b'd') => Kind::Double,
				_ => Kind::Float,
			};
			Ty { kind, width: usize::from(d - b'0'), array }
		},
		_ => simple(Kind::Other),
	}
}

/// Which list-op slot a statement edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
	/// No keyword: the explicit list.
	Explicit,
	/// `add`.
	Add,
	/// `prepend`.
	Prepend,
	/// `append`.
	Append,
	/// `delete`.
	Delete,
	/// `reorder`.
	Reorder,
}

impl Edit {
	/// The keyword's edit.
	fn from_word(word: &str) -> Option<Self> {
		Some(match word {
			"add" => Self::Add,
			"prepend" => Self::Prepend,
			"append" => Self::Append,
			"delete" => Self::Delete,
			"reorder" => Self::Reorder,
			_ => return None,
		})
	}

	/// Puts `items` in this slot of `op`.
	fn store<T>(self, op: &mut ListOp<T>, items: Vec<T>) {
		match self {
			Self::Explicit => op.explicit = Some(items),
			Self::Add => op.added = items,
			Self::Prepend => op.prepended = items,
			Self::Append => op.appended = items,
			Self::Delete => op.deleted = items,
			Self::Reorder => op.ordered = items,
		}
	}
}

/// The recursive-descent parser.
struct Parser<'s, 'n> {
	/// The layer text.
	src:   &'s [u8],
	/// Read position.
	pos:   usize,
	/// Open prims, tuples, lists and dictionaries.
	depth: usize,
	/// The stage's names.
	names: &'n mut Names,
	/// What was read.
	layer: Layer,
}

/// Bytes an identifier may hold (namespaced names, UTF-8 names).
const fn ident_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric() || b == b'_' || b == b':' || b >= 0x80
}

impl<'s> Parser<'s, '_> {
	/// A failure at the current position.
	const fn fail<T>(&self, what: &'static str) -> R<T> {
		Err(Fail { at: self.pos, what })
	}

	/// Enters one more level of nesting.
	const fn enter(&mut self) -> R<()> {
		self.depth += 1;
		if self.depth > MAX_NESTING {
			self.fail("less nesting")
		} else {
			Ok(())
		}
	}

	/// Leaves a level entered with [`Parser::enter`].
	const fn leave(&mut self) {
		self.depth = self.depth.saturating_sub(1);
	}

	/// Skips whitespace and comments (`#`, `//`, `/* */`).
	fn skip(&mut self) {
		let src = self.src;
		while let Some(&b) = src.get(self.pos) {
			match b {
				b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
				b'#' => self.skip_line(),
				b'/' if src.get(self.pos + 1) == Some(&b'/') => self.skip_line(),
				b'/' if src.get(self.pos + 1) == Some(&b'*') => {
					self.pos = src[self.pos + 2..]
						.array_windows()
						.position(|w| w == b"*/")
						.map_or(src.len(), |at| self.pos + 2 + at + 2);
				},
				_ => break,
			}
		}
	}

	/// Skips to the end of the line.
	fn skip_line(&mut self) {
		self.pos = self.src[self.pos..]
			.iter()
			.position(|&b| b == b'\n')
			.map_or(self.src.len(), |at| self.pos + at);
	}

	/// The next byte after whitespace.
	fn peek(&mut self) -> Option<u8> {
		self.skip();
		self.src.get(self.pos).copied()
	}

	/// Consumes `b` when it comes next.
	fn eat(&mut self, b: u8) -> bool {
		if self.peek() == Some(b) {
			self.pos += 1;
			true
		} else {
			false
		}
	}

	/// Consumes `b` or fails.
	fn expect(&mut self, b: u8, what: &'static str) -> R<()> {
		if self.eat(b) { Ok(()) } else { self.fail(what) }
	}

	/// The identifier next, without consuming it.
	fn peek_ident(&mut self) -> Option<&'s str> {
		self.skip();
		let src = self.src;
		let len = src[self.pos..]
			.iter()
			.take_while(|&&b| ident_byte(b))
			.count();
		if len == 0 {
			return None;
		}
		std::str::from_utf8(&src[self.pos..self.pos + len]).ok()
	}

	/// An identifier.
	fn ident(&mut self) -> R<&'s str> {
		match self.peek_ident() {
			Some(word) => {
				self.pos += word.len();
				Ok(word)
			},
			None => self.fail("a name"),
		}
	}

	/// Consumes the keyword `word` when it comes next.
	fn eat_word(&mut self, word: &str) -> bool {
		if self.peek_ident() == Some(word) {
			self.pos += word.len();
			true
		} else {
			false
		}
	}

	/// A quoted string (single, double or triple quotes) with escapes.
	fn string(&mut self) -> R<Cow<'s, str>> {
		self.skip();
		let src = self.src;
		let Some(&quote) = src.get(self.pos).filter(|&&b| b == b'"' || b == b'\'') else {
			return self.fail("a string");
		};
		let triple = src.get(self.pos..self.pos + 3) == Some(&[quote; 3][..]);
		let open = if triple { 3 } else { 1 };
		let start = self.pos + open;
		let mut at = start;
		let mut escaped = false;
		loop {
			let Some(&b) = src.get(at) else {
				return Err(Fail { at, what: "the string's end" });
			};
			if b == b'\\' {
				escaped = true;
				at += 2;
				continue;
			}
			if b == quote && (!triple || src.get(at..at + 3) == Some(&[quote; 3][..])) {
				break;
			}
			if !triple && b == b'\n' {
				return Err(Fail { at, what: "the string's end" });
			}
			at += 1;
		}
		let raw = src.get(start..at).unwrap_or_default();
		self.pos = at + open;
		let text = String::from_utf8_lossy(raw);
		if !escaped {
			return Ok(text);
		}
		Ok(Cow::Owned(unescape(&text)))
	}

	/// An asset path `@...@` or `@@@...@@@`.
	fn asset(&mut self) -> R<&'s str> {
		self.skip();
		let src = self.src;
		let triple = src.get(self.pos..self.pos + 3) == Some(b"@@@");
		let close: &[u8] = if triple { &b"@@@"[..] } else { &b"@"[..] };
		let open = close.len();
		let start = self.pos + open;
		let Some(len) = src
			.get(start..)
			.and_then(|rest| rest.windows(close.len()).position(|w| w == close))
		else {
			return self.fail("the asset path's end");
		};
		self.pos = start + len + open;
		std::str::from_utf8(&src[start..start + len]).map_err(|_| Fail { at: start, what: "UTF-8" })
	}

	/// A path `<...>`.
	fn path(&mut self) -> R<&'s str> {
		self.expect(b'<', "a path")?;
		let src = self.src;
		let Some(len) = src[self.pos..].iter().position(|&b| b == b'>') else {
			return self.fail("the path's end");
		};
		let start = self.pos;
		self.pos += len + 1;
		std::str::from_utf8(&src[start..start + len]).map_err(|_| Fail { at: start, what: "UTF-8" })
	}

	/// A number's text (`-1.5e3`, `inf`, `-inf`, `nan`).
	fn number_text(&mut self) -> R<&'s str> {
		self.skip();
		let src = self.src;
		let start = self.pos;
		let mut at = start;
		if matches!(src.get(at), Some(b'-' | b'+')) {
			at += 1;
		}
		let word = src[at..]
			.iter()
			.take_while(|b| b.is_ascii_alphabetic())
			.count();
		if word > 0 {
			let w = &src[at..at + word];
			if !(w.eq_ignore_ascii_case(b"inf") || w.eq_ignore_ascii_case(b"nan")) {
				return self.fail("a number");
			}
			at += word;
		} else {
			let digits = src[at..]
				.iter()
				.enumerate()
				.take_while(|&(i, &b)| {
					b.is_ascii_digit()
						|| b == b'.'
						|| b == b'e'
						|| b == b'E'
						|| ((b == b'-' || b == b'+') && i > 0 && matches!(src[at + i - 1], b'e' | b'E'))
				})
				.count();
			if digits == 0 {
				return self.fail("a number");
			}
			at += digits;
		}
		if at >= src.len() {
			// A number at the very end may still be growing.
			return Err(Fail { at, what: "more input" });
		}
		self.pos = at;
		std::str::from_utf8(&src[start..at]).map_err(|_| Fail { at: start, what: "a number" })
	}

	/// A real number.
	fn real(&mut self) -> R<f64> {
		let at = self.pos;
		let text = self.number_text()?;
		parse_real(text).ok_or(Fail { at, what: "a number" })
	}

	/// An integer (reals truncate; booleans count).
	fn int(&mut self) -> R<i64> {
		if self.eat_word("true") {
			return Ok(1);
		}
		if self.eat_word("false") {
			return Ok(0);
		}
		let at = self.pos;
		let text = self.number_text()?;
		text
			.parse::<i64>()
			.ok()
			.or_else(|| parse_real(text).map(|r| r as i64))
			.ok_or(Fail { at, what: "an integer" })
	}

	/// Reads a number or parenthesized (nested) numbers, passing each
	/// number's text on.
	fn numbers(&mut self, push: &mut impl FnMut(&'s str)) -> R<()> {
		if self.eat(b'(') {
			self.enter()?;
			if !self.eat(b')') {
				loop {
					self.numbers(push)?;
					if self.eat(b',') {
						if self.eat(b')') {
							break;
						}
						continue;
					}
					self.expect(b')', "`)`")?;
					break;
				}
			}
			self.leave();
			return Ok(());
		}
		if self.eat_word("true") {
			push("1");
		} else if self.eat_word("false") {
			push("0");
		} else {
			push(self.number_text()?);
		}
		Ok(())
	}

	/// One element of `width` numbers appended to `out` (padded or cut to
	/// the width).
	fn element<T: Copy + Default>(
		&mut self,
		width: usize,
		out: &mut Vec<T>,
		convert: impl Fn(&str) -> T,
	) -> R<()> {
		let start = out.len();
		let mut count = 0;
		self.numbers(&mut |text| {
			if count < width {
				out.push(convert(text));
			}
			count += 1;
		})?;
		out.resize(start + width, T::default());
		Ok(())
	}

	/// Items of a bracketed list (or a single item without brackets), each
	/// read by `item`.
	fn list(&mut self, mut item: impl FnMut(&mut Self) -> R<()>) -> R<()> {
		if !self.eat(b'[') {
			return item(self);
		}
		loop {
			if self.eat(b']') {
				return Ok(());
			}
			item(self)?;
			if !self.eat(b',') {
				return self.expect(b']', "`]`");
			}
		}
	}

	/// A value of type `ty`.
	fn typed(&mut self, ty: Ty) -> R<Value> {
		if self.eat_word("None") || self.eat_word("AnimationBlock") {
			return Ok(Value::Blocked);
		}
		if ty.kind == Kind::Dict {
			return self.dict();
		}
		if ty.kind == Kind::Other {
			return self.any();
		}
		if ty.array {
			if self.peek() != Some(b'[') {
				return self.fail("`[`");
			}
			return self.array(ty);
		}
		Ok(match ty.kind {
			Kind::Token => Value::Token(self.string()?.into()),
			Kind::Asset => {
				self.skip();
				Value::Asset(self.asset()?.into())
			},
			Kind::Bool => Value::Bool(self.int()? != 0),
			Kind::Int | Kind::Int64 if ty.width == 1 => Value::Int(self.int()?),
			_ if ty.width == 1 => Value::Real(self.real()?),
			_ => {
				let mut out = Vec::with_capacity(ty.width);
				self.element(ty.width, &mut out, |t| parse_real(t).unwrap_or(0.0))?;
				if matches!(ty.kind, Kind::QuatF | Kind::QuatD) {
					out.rotate_left(1);
				}
				Value::Tuple(out)
			},
		})
	}

	/// An array of type `ty` (after checking `[` comes next).
	fn array(&mut self, ty: Ty) -> R<Value> {
		let w = ty.width;
		Ok(match ty.kind {
			Kind::Token => {
				let mut out = Vec::new();
				self.list(|p| {
					out.push(p.string()?.into());
					Ok(())
				})?;
				Value::Tokens(out)
			},
			Kind::Asset => {
				let mut out = Vec::new();
				self.list(|p| {
					p.skip();
					out.push(p.asset()?.into());
					Ok(())
				})?;
				Value::Assets(out)
			},
			Kind::Bool | Kind::Int => {
				let mut out: Vec<i32> = Vec::new();
				self.list(|p| p.element(w, &mut out, |t| parse_int(t) as i32))?;
				Value::Ints(out)
			},
			Kind::Int64 => {
				let mut out: Vec<i64> = Vec::new();
				self.list(|p| p.element(w, &mut out, parse_int))?;
				Value::Int64s(out)
			},
			Kind::Float | Kind::QuatF => {
				let mut out: Vec<f32> = Vec::new();
				let quat = ty.kind == Kind::QuatF;
				self.list(|p| {
					let at = out.len();
					p.element(w, &mut out, |t| parse_real(t).unwrap_or(0.0) as f32)?;
					if quat {
						out[at..].rotate_left(1);
					}
					Ok(())
				})?;
				Value::Floats(out)
			},
			Kind::Double | Kind::QuatD => {
				let mut out: Vec<f64> = Vec::new();
				let quat = ty.kind == Kind::QuatD;
				self.list(|p| {
					let at = out.len();
					p.element(w, &mut out, |t| parse_real(t).unwrap_or(0.0))?;
					if quat {
						out[at..].rotate_left(1);
					}
					Ok(())
				})?;
				Value::Doubles(out)
			},
			Kind::Dict | Kind::Other => self.any()?,
		})
	}

	/// A value without a declared type (metadata): numbers, strings, assets,
	/// paths, words, tuples, lists, dictionaries.
	fn any(&mut self) -> R<Value> {
		match self.peek() {
			Some(b'{') => self.dict(),
			Some(b'"' | b'\'') => Ok(Value::Token(self.string()?.into())),
			Some(b'@') => Ok(Value::Asset(self.asset()?.into())),
			Some(b'<') => Ok(Value::Path(self.path()?.into())),
			Some(b'(') => {
				let (start, depth) = (self.pos, self.depth);
				let mut out = Vec::new();
				let mut other = false;
				let read = self.numbers(&mut |t| match parse_real(t) {
					Some(v) => out.push(v),
					None => other = true,
				});
				if read.is_err() {
					// Not numbers (strings, nested values): skip it whole.
					self.pos = start;
					self.depth = depth;
					self.skip_group()?;
					return Ok(Value::Blocked);
				}
				Ok(if other {
					Value::Blocked
				} else {
					Value::Tuple(out)
				})
			},
			Some(b'[') => self.any_list(),
			Some(b) if b.is_ascii_digit() || b == b'-' || b == b'+' || b == b'.' => {
				let at = self.pos;
				let text = self.number_text()?;
				match text.parse::<i64>() {
					Ok(i) => Ok(Value::Int(i)),
					Err(_) => parse_real(text)
						.map(Value::Real)
						.ok_or(Fail { at, what: "a number" }),
				}
			},
			Some(_) => {
				let word = self.ident()?;
				Ok(match word {
					"true" => Value::Bool(true),
					"false" => Value::Bool(false),
					"None" | "AnimationBlock" => Value::Blocked,
					"inf" => Value::Real(f64::INFINITY),
					"nan" => Value::Real(f64::NAN),
					_ => Value::Token(word.into()),
				})
			},
			None => self.fail("a value"),
		}
	}

	/// A list without a declared type, typed by its first item.
	fn any_list(&mut self) -> R<Value> {
		self.expect(b'[', "`[`")?;
		self.enter()?;
		let mut items = Vec::new();
		loop {
			if self.eat(b']') {
				break;
			}
			items.push(self.any()?);
			if !self.eat(b',') {
				self.expect(b']', "`]`")?;
				break;
			}
		}
		self.leave();
		let all = |f: fn(&Value) -> bool| items.iter().all(f);
		Ok(if items.is_empty() {
			Value::Tokens(Vec::new())
		} else if all(|v| matches!(v, Value::Token(_))) {
			Value::Tokens(items.into_iter().filter_map(text_of).collect())
		} else if all(|v| matches!(v, Value::Asset(_))) {
			Value::Assets(items.into_iter().filter_map(text_of).collect())
		} else if all(|v| matches!(v, Value::Path(_))) {
			Value::Paths(items.into_iter().filter_map(text_of).collect())
		} else if all(|v| v.doubles().is_some()) {
			Value::Doubles(
				items
					.iter()
					.filter_map(Value::doubles)
					.flat_map(|d| d.into_owned())
					.collect(),
			)
		} else {
			Value::Blocked
		})
	}

	/// A dictionary `{ type key = value ... }`.
	fn dict(&mut self) -> R<Value> {
		self.expect(b'{', "`{`")?;
		self.enter()?;
		let mut entries = Vec::new();
		loop {
			if self.eat(b'}') {
				self.leave();
				return Ok(Value::Dict(entries));
			}
			if self.eat(b';') || self.eat(b',') {
				continue;
			}
			if matches!(self.peek(), Some(b'"' | b'\'' | b'<')) {
				// `"key": value` and `</path>: </path>` maps
				// (prefixSubstitutions, relocates).
				let key: Box<str> = if self.peek() == Some(b'<') {
					self.path()?.into()
				} else {
					self.string()?.into()
				};
				self.expect(b':', "`:`")?;
				let value = self.any()?;
				entries.push((key, value));
				continue;
			}
			let type_name = self.ident()?;
			let array = self.eat(b'[');
			if array {
				self.expect(b']', "`]`")?;
			}
			let key: Box<str> = match self.peek() {
				Some(b'"' | b'\'') => self.string()?.into(),
				_ => self.ident()?.into(),
			};
			self.expect(b'=', "`=`")?;
			let value = self.typed(ty(type_name, array))?;
			entries.push((key, value));
		}
	}

	/// Skips a balanced `(...)`, `[...]` or `{...}` group (strings and
	/// assets respected).
	fn skip_group(&mut self) -> R<()> {
		let mut depth = 0usize;
		loop {
			match self.peek() {
				None => return self.fail("a closing bracket"),
				Some(b'(' | b'[' | b'{') => {
					depth += 1;
					self.pos += 1;
				},
				Some(b')' | b']' | b'}') => {
					self.pos += 1;
					depth = depth.saturating_sub(1);
					if depth == 0 {
						return Ok(());
					}
				},
				Some(b'"' | b'\'') => {
					self.string()?;
				},
				Some(b'@') => {
					self.asset()?;
				},
				Some(b'<') => {
					self.path()?;
				},
				Some(_) => self.pos += 1,
			}
		}
	}

	/// The whole layer: header, metadata, root prims.
	fn layer_body(&mut self) -> R<()> {
		if self.peek() == Some(b'(') {
			self.metadata(0, Target::Layer)?;
		}
		loop {
			match self.peek() {
				None => return Ok(()),
				Some(b';') => self.pos += 1,
				_ => self.statement(0)?,
			}
		}
	}

	/// A prim, variant set, reorder statement or property inside spec
	/// `spec`.
	fn statement(&mut self, spec: u32) -> R<()> {
		let at = self.pos;
		let word = self.ident()?;
		match word {
			"def" | "over" | "class" => self.prim(spec, word),
			"variantSet" => self.variant_set(spec),
			"reorder" if matches!(self.peek_ident(), Some("nameChildren" | "properties")) => {
				let what = self.ident()?;
				self.expect(b'=', "`=`")?;
				let order = self.any()?;
				if what == "nameChildren" {
					set_field(&mut self.layer.specs[spec as usize].fields, "primOrder", order);
				}
				Ok(())
			},
			_ => {
				self.pos = at;
				self.property(spec)
			},
		}
	}

	/// A prim statement after its specifier word.
	fn prim(&mut self, parent: u32, specifier: &str) -> R<()> {
		let type_name = match self.peek() {
			Some(b'"' | b'\'') => None,
			_ => Some(self.ident()?),
		};
		self.skip();
		let name = self.string()?;
		let name = self.names.intern(&name);
		let id = self.layer.child(parent, name);
		{
			let fields = &mut self.layer.specs[id as usize].fields;
			set_field(fields, "specifier", Value::Token(specifier.into()));
			if let Some(t) = type_name {
				set_field(fields, "typeName", Value::Token(t.into()));
			}
		}
		if self.peek() == Some(b'(') {
			self.metadata(id, Target::Prim)?;
		}
		self.body(id)
	}

	/// `{ statements }` of spec `id`; marks it complete.
	fn body(&mut self, id: u32) -> R<()> {
		self.expect(b'{', "`{`")?;
		self.enter()?;
		loop {
			match self.peek() {
				Some(b'}') => {
					self.pos += 1;
					self.layer.specs[id as usize].complete = true;
					self.leave();
					return Ok(());
				},
				Some(b';') => self.pos += 1,
				None => return self.fail("`}`"),
				_ => self.statement(id)?,
			}
		}
	}

	/// `variantSet "name" = { "variant" (meta) { ... } ... }`.
	fn variant_set(&mut self, spec: u32) -> R<()> {
		self.skip();
		let set = self.string()?;
		let set = self.names.intern(&set);
		self.expect(b'=', "`=`")?;
		self.expect(b'{', "`{`")?;
		loop {
			match self.peek() {
				Some(b'}') => {
					self.pos += 1;
					return Ok(());
				},
				Some(b'"' | b'\'') => {
					let variant = self.string()?;
					let variant = self.names.intern(&variant);
					let id = self.layer.variant(spec, set, variant);
					if self.peek() == Some(b'(') {
						self.metadata(id, Target::Prim)?;
					}
					self.body(id)?;
				},
				_ => return self.fail("a variant name"),
			}
		}
	}

	/// `( entries )` of the layer, a prim or variant spec `id`.
	fn metadata(&mut self, id: u32, target: Target) -> R<()> {
		self.expect(b'(', "`(`")?;
		let mut fields = std::mem::take(&mut self.layer.specs[id as usize].fields);
		let result = self.entries(&mut fields, target);
		let spec = &mut self.layer.specs[id as usize];
		// Fields set meanwhile (none: nested specs are not inside metadata).
		fields.append(&mut spec.fields);
		spec.fields = fields;
		result
	}

	/// Metadata entries up to `)`.
	fn entries(&mut self, fields: &mut Fields, target: Target) -> R<()> {
		loop {
			match self.peek() {
				Some(b')') => {
					self.pos += 1;
					return Ok(());
				},
				Some(b';' | b',') => self.pos += 1,
				Some(b'"' | b'\'') => {
					let doc = self.string()?;
					set_field(fields, "documentation", Value::Token(doc.into()));
				},
				None => return self.fail("`)`"),
				_ => self.entry(fields, target)?,
			}
		}
	}

	/// One `[edit] key = value` metadata entry.
	fn entry(&mut self, fields: &mut Fields, target: Target) -> R<()> {
		let mut key = self.ident()?;
		let edit = match Edit::from_word(key) {
			Some(edit) if self.peek_ident().is_some() => {
				key = self.ident()?;
				edit
			},
			_ => Edit::Explicit,
		};
		self.expect(b'=', "`=`")?;
		match (target, key) {
			(Target::Prim, "references" | "payload") => {
				let mut items = Vec::new();
				if !self.eat_word("None") {
					self.list(|p| {
						items.push(p.reference()?);
						Ok(())
					})?;
				}
				update_op(
					fields,
					key,
					edit,
					items,
					|v| match v {
						Value::RefOp(op) => Some(op),
						_ => None,
					},
					Value::RefOp,
				);
			},
			(Target::Prim, "inherits" | "specializes") => {
				let mut items: Vec<Box<str>> = Vec::new();
				if !self.eat_word("None") {
					self.list(|p| {
						items.push(p.path()?.into());
						Ok(())
					})?;
				}
				let name = if key == "inherits" {
					"inheritPaths"
				} else {
					"specializes"
				};
				update_op(fields, name, edit, items, path_op, Value::PathOp);
			},
			(Target::Prim, "variantSets" | "apiSchemas") => {
				let mut items: Vec<Box<str>> = Vec::new();
				if !self.eat_word("None") {
					self.list(|p| {
						p.skip();
						items.push(p.string()?.into());
						Ok(())
					})?;
				}
				let name = if key == "variantSets" {
					"variantSetNames"
				} else {
					key
				};
				update_op(fields, name, edit, items, token_op, Value::TokenOp);
			},
			(Target::Prim, "variants") => {
				let value = self.dict()?;
				set_field(fields, "variantSelection", value);
			},
			(Target::Layer, "subLayers") => {
				let mut layers: Vec<Box<str>> = Vec::new();
				let mut offsets = Vec::new();
				self.list(|p| {
					p.skip();
					layers.push(p.asset()?.into());
					offsets.push(p.layer_offset()?);
					Ok(())
				})?;
				set_field(fields, "subLayers", Value::Tokens(layers));
				set_field(fields, "subLayerOffsets", Value::Offsets(offsets));
			},
			_ => {
				let value = self.any()?;
				if edit == Edit::Explicit {
					set_field(fields, key, value);
				} else if let Some(items) = value.tokens().map(Cow::into_owned) {
					update_op(fields, key, edit, items, token_op, Value::TokenOp);
				}
			},
		}
		Ok(())
	}

	/// An optional `(offset = o; scale = s)` after an asset: (offset,
	/// scale).
	fn layer_offset(&mut self) -> R<(f64, f64)> {
		let (mut offset, mut scale) = (0.0, 1.0);
		if !self.eat(b'(') {
			return Ok((offset, scale));
		}
		loop {
			match self.peek() {
				Some(b')') => {
					self.pos += 1;
					return Ok((offset, scale));
				},
				Some(b';' | b',') => self.pos += 1,
				None => return self.fail("`)`"),
				_ => {
					let key = self.ident()?;
					self.expect(b'=', "`=`")?;
					match key {
						"offset" => offset = self.real()?,
						"scale" => scale = self.real()?,
						_ => {
							self.any()?;
						},
					}
				},
			}
		}
	}

	/// A reference or payload: `@asset@</Path> (offset = ...)`, `@asset@`
	/// or `</Path>`.
	fn reference(&mut self) -> R<Reference> {
		let asset: Box<str> = if self.peek() == Some(b'@') {
			self.asset()?.into()
		} else {
			"".into()
		};
		let path: Box<str> = if self.peek() == Some(b'<') {
			self.path()?.into()
		} else {
			"".into()
		};
		if asset.is_empty() && path.is_empty() {
			return self.fail("a reference");
		}
		let (offset, scale) = self.layer_offset()?;
		Ok(Reference { asset, path, offset, scale })
	}

	/// An attribute or relationship statement.
	fn property(&mut self, spec: u32) -> R<()> {
		let mut edit = Edit::Explicit;
		let mut relation = false;
		let mut type_name = None;
		let mut array = false;
		let mut variability = None;
		let mut custom = false;
		loop {
			let word = self.ident()?;
			match word {
				"custom" => custom = true,
				"uniform" | "varying" | "config" => variability = Some(word),
				"rel" => {
					relation = true;
					break;
				},
				_ => match Edit::from_word(word) {
					Some(e) if self.peek_ident().is_some() => edit = e,
					_ => {
						type_name = Some(word);
						array = self.eat(b'[');
						if array {
							self.expect(b']', "`]`")?;
						}
						break;
					},
				},
			}
		}
		let name = self.ident()?;
		// `.connect`, `.timeSamples`, `.spline`, `.default` after the name.
		let suffix = if self.src.get(self.pos) == Some(&b'.') {
			self.pos += 1;
			Some(self.ident()?)
		} else {
			None
		};
		let mut fields = Fields::new();
		if let Some(t) = type_name {
			let t: Box<str> = if array {
				format!("{t}[]").into()
			} else {
				t.into()
			};
			fields.push(("typeName".into(), Value::Token(t)));
		}
		if let Some(v) = variability {
			fields.push(("variability".into(), Value::Token(v.into())));
		}
		if custom {
			fields.push(("custom".into(), Value::Bool(true)));
		}
		if self.eat(b'=') {
			if relation || suffix == Some("connect") {
				let mut items: Vec<Box<str>> = Vec::new();
				if !self.eat_word("None") {
					self.list(|p| {
						items.push(p.path()?.into());
						Ok(())
					})?;
				}
				let key = if relation {
					"targetPaths"
				} else {
					"connectionPaths"
				};
				let mut op = ListOp::default();
				edit.store(&mut op, items);
				fields.push((key.into(), Value::PathOp(op)));
			} else {
				let ty = ty(type_name.unwrap_or("opaque"), array);
				match suffix {
					Some("timeSamples") => {
						let samples = self.samples(ty)?;
						fields.push(("timeSamples".into(), samples));
					},
					Some("spline") => self.skip_group()?,
					_ => {
						let value = self.typed(ty)?;
						fields.push(("default".into(), value));
					},
				}
			}
		}
		if self.peek() == Some(b'(') {
			self.pos += 1;
			self.entries(&mut fields, Target::Property)?;
		}
		let prop = self.layer.specs[spec as usize].property_mut(name);
		merge_property(prop, fields);
		Ok(())
	}

	/// `{ time: value, ... }`.
	fn samples(&mut self, ty: Ty) -> R<Value> {
		self.expect(b'{', "`{`")?;
		let mut samples = Vec::new();
		loop {
			match self.peek() {
				Some(b'}') => {
					self.pos += 1;
					samples.sort_by(|a: &(f64, Value), b| a.0.total_cmp(&b.0));
					return Ok(Value::Samples(samples));
				},
				Some(b',') => self.pos += 1,
				None => return self.fail("`}`"),
				_ => {
					let time = self.real()?;
					self.expect(b':', "`:`")?;
					let value = self.typed(ty)?;
					samples.push((time, value));
				},
			}
		}
	}
}

/// What metadata belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
	/// The layer.
	Layer,
	/// A prim or variant.
	Prim,
	/// An attribute or relationship.
	Property,
}

/// The token list op inside a value.
const fn token_op(value: &mut Value) -> Option<&mut ListOp<Box<str>>> {
	match value {
		Value::TokenOp(op) => Some(op),
		_ => None,
	}
}

/// The path list op inside a value.
const fn path_op(value: &mut Value) -> Option<&mut ListOp<Box<str>>> {
	match value {
		Value::PathOp(op) => Some(op),
		_ => None,
	}
}

/// Stores `items` in slot `edit` of the list op in field `name`, creating
/// it (with `wrap`) when absent or of another kind.
fn update_op<T>(
	fields: &mut Fields,
	name: &str,
	edit: Edit,
	items: Vec<T>,
	get: impl Fn(&mut Value) -> Option<&mut ListOp<T>>,
	wrap: impl Fn(ListOp<T>) -> Value,
) {
	if let Some((_, value)) = fields.iter_mut().find(|(k, _)| &**k == name)
		&& let Some(op) = get(value)
	{
		edit.store(op, items);
		return;
	}
	let mut op = ListOp::default();
	edit.store(&mut op, items);
	set_field(fields, name, wrap(op));
}

/// Merges the fields of a repeated declaration (`points` then
/// `points.timeSamples`, list-op edits of the same connection) into `prop`.
fn merge_property(prop: &mut Property, fields: Fields) {
	for (key, value) in fields {
		let has_op = matches!(field(&prop.fields, &key), Some(Value::PathOp(_)));
		match value {
			Value::PathOp(new) if has_op => {
				if let Some((_, Value::PathOp(op))) = prop.fields.iter_mut().find(|(k, _)| *k == key) {
					let ListOp { explicit, added, prepended, appended, deleted, ordered } = new;
					if explicit.is_some() {
						op.explicit = explicit;
					}
					for (slot, items) in [
						(&mut op.added, added),
						(&mut op.prepended, prepended),
						(&mut op.appended, appended),
						(&mut op.deleted, deleted),
						(&mut op.ordered, ordered),
					] {
						if !items.is_empty() {
							*slot = items;
						}
					}
				}
			},
			value => set_field(&mut prop.fields, &key, value),
		}
	}
}

/// The text of a token, asset or path value.
fn text_of(value: Value) -> Option<Box<str>> {
	match value {
		Value::Token(s) | Value::Asset(s) | Value::Path(s) => Some(s),
		_ => None,
	}
}

/// A real number's text (`inf`, `-inf`, `nan` included).
fn parse_real(text: &str) -> Option<f64> {
	text.parse::<f64>().ok()
}

/// An integer's text; reals truncate, garbage is 0.
fn parse_int(text: &str) -> i64 {
	text
		.parse::<i64>()
		.ok()
		.or_else(|| parse_real(text).map(|r| r as i64))
		.unwrap_or(0)
}

/// Resolves the escapes of a quoted string.
fn unescape(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut chars = text.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('n') => out.push('\n'),
			Some('t') => out.push('\t'),
			Some('r') => out.push('\r'),
			Some('0') => out.push('\0'),
			Some(other) => out.push(other),
			None => {},
		}
	}
	out
}
