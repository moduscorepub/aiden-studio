//! A source-preserving subset of jq: stages can only filter or descend.

use std::borrow::Cow;

mod eval;

pub(super) struct Query<'a>(Vec<Stage<'a>>);

enum Stage<'a> {
	Select(Expr<'a>),
	Path(Vec<Part<'a>>),
}

enum Part<'a> {
	Key(Cow<'a, str>),
	Index(i64),
	Each,
}

enum Expr<'a> {
	Truth(Vec<Part<'a>>),
	Compare(Vec<Part<'a>>, Op, Literal<'a>),
	And(Box<Self>, Box<Self>),
	Or(Box<Self>, Box<Self>),
	Not(Box<Self>),
}

#[derive(Clone, Copy)]
enum Op {
	Eq,
	Ne,
	Lt,
	Le,
	Gt,
	Ge,
}

enum Literal<'a> {
	Null,
	Bool(bool),
	Number(&'a str),
	String(Cow<'a, str>),
}

// A shared budget bounds both left-deep boolean trees and the total
// traversal depth of pipelined projections (not just depth per stage).
const MAX_STEPS: usize = 128;
const MAX_GROUPS: usize = 24;

struct Parser<'a> {
	s:     &'a str,
	pos:   usize,
	steps: usize,
}

impl<'a> Query<'a> {
	pub(super) fn parse(s: &'a str) -> Result<Self, String> {
		let mut p = Parser { s, pos: 0, steps: 0 };
		let mut stages = Vec::new();
		loop {
			p.step()?;
			let stage = if p.word("select") {
				p.expect("(")?;
				let predicate = p.expr(0)?;
				p.expect(")")?;
				Stage::Select(predicate)
			} else {
				Stage::Path(p.path(true)?)
			};
			stages.push(stage);
			if !p.take("|") {
				return if p.pos == s.len() {
					Ok(Self(stages))
				} else {
					Err(p.error("expected '|' or end of query"))
				};
			}
		}
	}
}

impl<'a> Parser<'a> {
	fn byte(&self) -> Option<u8> {
		self.s.as_bytes().get(self.pos).copied()
	}

	fn space(&mut self) {
		while self.byte().is_some_and(|b| b.is_ascii_whitespace()) {
			self.pos += 1;
		}
	}

	fn error(&self, message: &str) -> String {
		format!("{message} at byte {}", self.pos)
	}

	fn step(&mut self) -> Result<(), String> {
		self.space();
		self.steps += 1;
		if self.steps > MAX_STEPS {
			Err(self.error("query is too complex"))
		} else {
			Ok(())
		}
	}

	fn take(&mut self, token: &str) -> bool {
		self.space();
		if self.s[self.pos..].starts_with(token) {
			self.pos += token.len();
			true
		} else {
			false
		}
	}

	fn expect(&mut self, token: &str) -> Result<(), String> {
		if self.take(token) {
			Ok(())
		} else {
			Err(self.error(&format!("expected '{token}'")))
		}
	}

	fn word(&mut self, word: &str) -> bool {
		self.space();
		if let Some(rest) = self.s[self.pos..].strip_prefix(word)
			&& !rest.as_bytes().first().is_some_and(|&b| ident_byte(b))
		{
			self.pos += word.len();
			true
		} else {
			false
		}
	}

	fn key(&mut self) -> Option<Part<'a>> {
		let start = self.pos;
		if !self
			.byte()
			.is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
		{
			return None;
		}
		while self.byte().is_some_and(ident_byte) {
			self.pos += 1;
		}
		Some(Part::Key(Cow::Borrowed(&self.s[start..self.pos])))
	}

	fn path(&mut self, projection: bool) -> Result<Vec<Part<'a>>, String> {
		self.expect(".")?;
		let mut parts = Vec::new();
		// An identifier directly following '.' is a key; '. and .'
		// must instead leave the operator for the predicate parser.
		if let Some(key) = self.key() {
			self.step()?;
			parts.push(key);
		}
		if projection {
			self.take("?");
		}
		loop {
			let part = if self.take("[") {
				if self.take("]") {
					if !projection {
						return Err(self.error("iteration is not supported in select"));
					}
					Part::Each
				} else {
					let part = if self.byte() == Some(b'"') {
						Part::Key(self.string()?)
					} else {
						let index = self.integer()?;
						Part::Index(
							index
								.parse()
								.map_err(|_| self.error("array index out of range"))?,
						)
					};
					self.expect("]")?;
					part
				}
			} else if !parts.is_empty() && self.take(".") {
				self
					.key()
					.ok_or_else(|| self.error("expected a field name after '.'"))?
			} else {
				break;
			};
			self.step()?;
			parts.push(part);
			if projection {
				self.take("?");
			}
		}
		Ok(parts)
	}

	// A pipe applies to the whole left predicate, below 'or' and 'and'.
	fn expr(&mut self, depth: usize) -> Result<Expr<'a>, String> {
		if depth > MAX_GROUPS {
			return Err(self.error("predicate nesting limit exceeded"));
		}
		let mut expr = self.conjunction(depth)?;
		while self.word("or") {
			self.step()?;
			expr = Expr::Or(Box::new(expr), Box::new(self.conjunction(depth)?));
		}
		while self.take("|") {
			if !self.word("not") {
				return Err(self.error("only '| not' is supported in select"));
			}
			self.step()?;
			expr = Expr::Not(Box::new(expr));
		}
		Ok(expr)
	}

	fn conjunction(&mut self, depth: usize) -> Result<Expr<'a>, String> {
		let mut expr = self.atom(depth)?;
		while self.word("and") {
			self.step()?;
			expr = Expr::And(Box::new(expr), Box::new(self.atom(depth)?));
		}
		Ok(expr)
	}

	fn atom(&mut self, depth: usize) -> Result<Expr<'a>, String> {
		if self.take("(") {
			let expr = self.expr(depth + 1)?;
			self.expect(")")?;
			return Ok(expr);
		}
		let path = self.path(false)?;
		let op = [
			("==", Op::Eq),
			("!=", Op::Ne),
			("<=", Op::Le),
			(">=", Op::Ge),
			("<", Op::Lt),
			(">", Op::Gt),
		]
		.into_iter()
		.find(|(token, _)| self.take(token));
		let Some((_, op)) = op else {
			return Ok(Expr::Truth(path));
		};
		let literal = if self.word("null") {
			Literal::Null
		} else if self.word("true") {
			Literal::Bool(true)
		} else if self.word("false") {
			Literal::Bool(false)
		} else if self.byte() == Some(b'"') {
			Literal::String(self.string()?)
		} else if matches!(self.byte(), Some(b'-' | b'0'..=b'9')) {
			Literal::Number(self.number()?)
		} else {
			return Err(self.error("expected a scalar JSON literal"));
		};
		Ok(Expr::Compare(path, op, literal))
	}

	fn digits(&mut self) -> Result<(), String> {
		let start = self.pos;
		while self.byte().is_some_and(|b| b.is_ascii_digit()) {
			self.pos += 1;
		}
		if start == self.pos {
			Err(self.error("expected a digit"))
		} else {
			Ok(())
		}
	}

	fn integer(&mut self) -> Result<&'a str, String> {
		let start = self.pos;
		if self.byte() == Some(b'-') {
			self.pos += 1;
		}
		if self.byte() == Some(b'0') {
			self.pos += 1;
			if self.byte().is_some_and(|b| b.is_ascii_digit()) {
				return Err(self.error("unexpected leading zero"));
			}
		} else {
			self.digits()?;
		}
		Ok(&self.s[start..self.pos])
	}

	fn number(&mut self) -> Result<&'a str, String> {
		let start = self.pos;
		self.integer()?;
		if self.byte() == Some(b'.') {
			self.pos += 1;
			self.digits()?;
		}
		if matches!(self.byte(), Some(b'e' | b'E')) {
			self.pos += 1;
			if matches!(self.byte(), Some(b'+' | b'-')) {
				self.pos += 1;
			}
			self.digits()?;
		}
		Ok(&self.s[start..self.pos])
	}

	fn string(&mut self) -> Result<Cow<'a, str>, String> {
		let start = self.pos;
		self.pos += 1;
		let mut escaped = false;
		while let Some(b) = self.byte() {
			match b {
				b'"' => {
					self.pos += 1;
					return if escaped {
						serde_json::from_str::<String>(&self.s[start..self.pos])
							.map(Cow::Owned)
							.map_err(|e| {
								format!(
									"invalid JSON string at byte {}: {e}",
									start + e.column().saturating_sub(1)
								)
							})
					} else {
						Ok(Cow::Borrowed(&self.s[start + 1..self.pos - 1]))
					};
				},
				0..=0x1f => return Err(self.error("unescaped control character in string")),
				b'\\' => {
					escaped = true;
					self.pos += 1;
					if self.byte().is_some_and(|b| b < 0x20) {
						return Err(self.error("invalid string escape"));
					}
					if self.byte().is_none() {
						break;
					}
				},
				_ => {},
			}
			self.pos += 1;
		}
		Err(self.error("unterminated string"))
	}
}

fn ident_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rejects_malformed_and_unsupported_queries_at_byte_offsets() {
		for (query, offset) in [
			(".[\"é\"] | map(.)", 10),
			(".foo |", 6),
			("select(. == 01)", 13),
			("select(. == -2e+)", 16),
			("select(.arr[])", 13),
			("select(.a | length)", 12),
			(".[0:2]", 3),
			(".foo..bar", 5),
		] {
			let error = Query::parse(query).err().unwrap();
			assert!(error.ends_with(&format!("byte {offset}")), "{query}: {error}");
		}
	}

	#[test]
	fn limits_grouping_and_total_pipelined_depth() {
		let nested = format!("select({}.{})", "(".repeat(MAX_GROUPS + 1), ")".repeat(MAX_GROUPS + 1));
		assert!(Query::parse(&nested).is_err());
		assert!(Query::parse(&[".a.b.c"; MAX_STEPS / 2].join(" | ")).is_err());
	}
}
