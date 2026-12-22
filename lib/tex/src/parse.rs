//! The TeX math parser: a hand-written scanner and recursive list parser.
//!
//! It resolves everything lexical (symbols to their final codepoints and
//! atom classes, math alphabets, primes, colors, environments) into the
//! [`crate::ast`] math list.
//!
//! Every list is a TeX group: it ends at the token that closed it (`}`,
//! `&`, `\\`, `\end`, `\right`, the end of input, …) and its caller checks
//! that the closing token is the one it opened for, which is where
//! structural errors come from. Unknown control sequences are not errors:
//! they become [`Node::Error`].
//!
//! `\tag{…}` is typeset in place as `(…)` after a `\qquad` gap (`\tag*`
//! without the parentheses); `\label`, `\notag` and `\nonumber` vanish.

mod commands;
mod env;
mod text;

#[cfg(test)]
mod tests;

use aiden_i18n::tr;

use crate::{
	Error,
	ast::{Class, List, Node},
	symbols::{self, Alphabet},
};

/// Deepest group nesting accepted; deeper input is rejected instead of
/// exhausting the stack.
const MAX_DEPTH: usize = 96;

/// Parses TeX math (without the surrounding `$` / `\[` delimiters) into a
/// math list. A top-level `\\` or `&` makes the whole formula a
/// [`crate::ast::ArrayKind::Gather`] or [`crate::ast::ArrayKind::Align`]
/// array.
///
/// # Errors
/// Structural errors: unbalanced braces, `\left` without `\right` (and vice
/// versa), unknown, unterminated or mismatched environments, a command
/// missing a required argument, a double superscript or subscript, an
/// invalid color, dimension, delimiter or array column specification.
pub fn parse(tex: &str) -> Result<List<'_>, Error> {
	Parser::new(tex).document()
}

/// Whether `tex` reads as TeX math: it parses ([`parse`]) and names no
/// unknown control sequence (no [`Node::Error`]), as math does and LaTeX
/// document source (`\documentclass`, `\section`, prose) does not.
pub fn is_math(tex: &str) -> bool {
	let mut parser = Parser::new(tex);
	parser.document().is_ok() && !parser.unknown
}

/// Builds an [`Error`].
fn error(message: impl Into<String>, offset: usize) -> Error {
	Error { message: message.into(), offset }
}

/// Parser state: the source, the scan position and the group-scoped math
/// alphabet.
struct Parser<'a> {
	src:        &'a str,
	pos:        usize,
	/// Alphabet applied to letters, digits and Greek.
	alphabet:   Alphabet,
	/// Current list nesting.
	depth:      usize,
	/// Open `\left`s.
	left_depth: usize,
	/// An unknown control sequence was read ([`Node::Error`]).
	unknown:    bool,
}

impl<'a> Parser<'a> {
	/// A parser at the start of `src`.
	const fn new(src: &'a str) -> Self {
		Self { src, pos: 0, alphabet: Alphabet::Math, depth: 0, left_depth: 0, unknown: false }
	}

	/// An unknown control sequence `raw`, noted.
	const fn unknown(&mut self, raw: &'a str) -> Node<'a> {
		self.unknown = true;
		Node::Error(raw)
	}
}

/// A control sequence as scanned.
#[derive(Clone, Copy, Debug)]
struct Cs<'a> {
	/// Its name without the backslash (`frac`, `,`, empty at the end of
	/// input).
	name: &'a str,
	/// Its source text with the backslash.
	raw:  &'a str,
	/// Offset of the backslash.
	at:   usize,
}

/// Which tokens, besides the common ones, end a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
	/// A brace group, cell or `\left` body.
	Group,
	/// An optional argument: `]` ends it.
	Optional,
	/// Math inside text started by `$`: `$` ends it.
	Dollar,
	/// Math inside text started by `\(`: `\)` ends it.
	Paren,
}

/// The token that ended a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop<'a> {
	/// End of input.
	Eof,
	/// `}`.
	Brace,
	/// `]` in [`Scope::Optional`].
	Bracket,
	/// `$` in [`Scope::Dollar`] or `\)` in [`Scope::Paren`].
	MathEnd,
	/// `&`.
	Cell,
	/// `\\`, `\cr` or `\newline`.
	Row,
	/// `\end{name}`.
	End(&'a str),
	/// `\right` with its delimiter.
	Right(Option<char>),
}

/// A [`Stop`] and where it was.
#[derive(Clone, Copy, Debug)]
struct Stopped<'a> {
	stop: Stop<'a>,
	at:   usize,
}

/// What a list was opened by, for reporting a wrong [`Stop`].
#[derive(Clone, Copy, Debug)]
enum Open<'a> {
	/// The whole formula.
	Document,
	/// `{` at an offset.
	Brace(usize),
	/// `[` at an offset.
	Bracket(usize),
	/// Inline math in text at an offset.
	Math(usize),
	/// `\left` at an offset.
	Left(usize),
	/// `\begin{name}` at an offset.
	Env(&'a str, usize),
}

/// Whether a declaration (`\color`, `\displaystyle`) wraps the rest of the
/// enclosing list.
#[derive(Clone, Copy, Debug)]
enum Rest {
	/// It does: the list continues in this scope.
	Scope(Scope),
	/// It stands alone as a one-token argument and wraps nothing.
	Nothing,
}

/// Infix fraction commands (`a \over b`) that split their group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Infix {
	Over,
	Atop,
	Choose,
	Brack,
	Brace,
}

impl Infix {
	fn of(name: &str) -> Option<Self> {
		Some(match name {
			"over" => Self::Over,
			"atop" => Self::Atop,
			"choose" => Self::Choose,
			"brack" => Self::Brack,
			"brace" => Self::Brace,
			_ => return None,
		})
	}

	const fn frac<'a>(self, num: List<'a>, den: List<'a>) -> Node<'a> {
		let (bar, open, close) = match self {
			Self::Over => (true, None, None),
			Self::Atop => (false, None, None),
			Self::Choose => (false, Some('('), Some(')')),
			Self::Brack => (false, Some('['), Some(']')),
			Self::Brace => (false, Some('{'), Some('}')),
		};
		Node::Frac(crate::ast::Frac { num, den, bar, open, close, style: None, continued: false })
	}
}

impl<'a> Parser<'a> {
	/// The next character.
	fn peek(&self) -> Option<char> {
		self.src[self.pos..].chars().next()
	}

	/// Consumes `ch` when it is next.
	fn eat(&mut self, ch: char) -> bool {
		let found = self.peek() == Some(ch);
		if found {
			self.pos += ch.len_utf8();
		}
		found
	}

	/// Skips whitespace and `%` comments (math mode ignores both).
	fn skip_space(&mut self) {
		let bytes = self.src.as_bytes();
		while let Some(&b) = bytes.get(self.pos) {
			match b {
				b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
				b'%' => {
					self.pos = bytes[self.pos..]
						.iter()
						.position(|&b| b == b'\n')
						.map_or(bytes.len(), |nl| self.pos + nl + 1);
				},
				_ => break,
			}
		}
	}

	/// Scans the control sequence at the backslash under the cursor: a
	/// control word (letters) or a control symbol (one character).
	fn control_sequence(&mut self) -> Cs<'a> {
		let at = self.pos;
		let rest = &self.src[at + 1..];
		const LETTERS: xutf::UnitSet = xutf::UnitSet::from_ranges(&[b'A'..=b'Z', b'a'..=b'z']);
		let len = match LETTERS.find_not::<xutf::Utf8>(rest.as_bytes()) {
			Some(0) => rest.chars().next().map_or_default(char::len_utf8),
			Some(letters) => letters,
			None => rest.len(),
		};
		self.pos = at + 1 + len;
		Cs { name: &rest[..len], raw: &self.src[at..self.pos], at }
	}

	/// Consumes a `*` after a command name (`\operatorname*`).
	fn star(&mut self) -> bool {
		self.skip_space();
		self.eat('*')
	}

	/// Enters a nested list.
	fn enter(&mut self) -> Result<(), Error> {
		self.depth += 1;
		if self.depth > MAX_DEPTH {
			return Err(error(tr!("error.nesting"), self.pos));
		}
		Ok(())
	}

	/// The whole formula.
	fn document(&mut self) -> Result<List<'a>, Error> {
		let grid = self.grid(Scope::Group)?;
		if grid.stopped.stop != Stop::Eof {
			return Err(unexpected(grid.stopped, Open::Document));
		}
		Ok(env::document(grid))
	}

	/// Parses a list up to the token that ends it. The math alphabet set
	/// inside (`\bf`, …) ends with the list.
	fn list(&mut self, scope: Scope) -> Result<(List<'a>, Stopped<'a>), Error> {
		self.enter()?;
		let alphabet = self.alphabet;
		let mut out = List::new();
		let mut infix: Option<(Infix, List<'a>)> = None;
		let stopped = loop {
			self.skip_space();
			let at = self.pos;
			let Some(ch) = self.peek() else {
				break Stopped { stop: Stop::Eof, at };
			};
			let stop = match ch {
				'}' => Some(Stop::Brace),
				']' if scope == Scope::Optional => Some(Stop::Bracket),
				'$' if scope == Scope::Dollar => Some(Stop::MathEnd),
				'&' => Some(Stop::Cell),
				_ => None,
			};
			if let Some(stop) = stop {
				self.pos += 1;
				break Stopped { stop, at };
			}
			match ch {
				'{' => {
					let group = self.group()?;
					out.push(Node::Group(group));
				},
				'^' | '_' | '\'' => self.scripts(&mut out)?,
				'~' => {
					self.pos += 1;
					out.push(Node::Space(commands::INTERWORD));
				},
				'$' => self.pos += 1,
				'\\' => {
					let cs = self.control_sequence();
					if let Some(kind) = Infix::of(cs.name) {
						if infix.is_some() {
							return Err(error(tr!("error.ambiguous_fraction", command = r"\frac"), cs.at));
						}
						infix = Some((kind, std::mem::take(&mut out)));
						continue;
					}
					if let Some(stopped) = self.command(cs, &mut out, Rest::Scope(scope))? {
						break stopped;
					}
				},
				_ => {
					self.pos += ch.len_utf8();
					out.push(self.char_node(ch));
				},
			}
		};
		if let Some((kind, num)) = infix {
			out = vec![kind.frac(num, out)];
		}
		self.alphabet = alphabet;
		self.depth -= 1;
		Ok((out, stopped))
	}

	/// A `{…}` group at the cursor.
	fn group(&mut self) -> Result<List<'a>, Error> {
		let open = self.pos;
		self.pos += 1;
		let (list, stopped) = self.list(Scope::Group)?;
		if stopped.stop != Stop::Brace {
			return Err(unexpected(stopped, Open::Brace(open)));
		}
		Ok(list)
	}

	/// A required argument of `of` (the command as written): a `{…}` group
	/// or a single token (with the arguments of a command token).
	fn argument(&mut self, of: &str) -> Result<List<'a>, Error> {
		self.skip_space();
		let at = self.pos;
		let missing = || error(tr!("error.missing_argument", command = of), at);
		match self.peek() {
			None | Some('}' | '&' | '^' | '_') => Err(missing()),
			Some('{') => self.group(),
			Some('\\') => {
				let cs = self.control_sequence();
				let mut out = List::new();
				if self.command(cs, &mut out, Rest::Nothing)?.is_some() {
					return Err(missing());
				}
				Ok(out)
			},
			Some('~') => {
				self.pos += 1;
				Ok(vec![Node::Space(commands::INTERWORD)])
			},
			Some('\'') => {
				self.pos += 1;
				Ok(vec![Node::Symbol { ch: '′', class: Class::Ord }])
			},
			Some(ch) => {
				self.pos += ch.len_utf8();
				Ok(vec![self.char_node(ch)])
			},
		}
	}

	/// A math character typed directly: ASCII with TeX's math codes,
	/// Unicode symbols with the class of their command, large operators as
	/// operators.
	fn char_node(&self, ch: char) -> Node<'a> {
		if ch.is_ascii() {
			let (drawn, class) = symbols::ascii(ch);
			return Node::Symbol { ch: self.alphabet.apply(drawn), class };
		}
		if let Some(limits) = symbols::big_operator_limits(ch) {
			return Node::Op { nucleus: crate::ast::OpNucleus::Symbol(ch), limits };
		}
		let class = symbols::symbol_class(ch).unwrap_or(Class::Ord);
		Node::Symbol { ch: self.alphabet.apply(ch), class }
	}

	/// Attaches `^`, `_` or primes at the cursor to the last node of `out`
	/// (an empty group when there is none).
	fn scripts(&mut self, out: &mut List<'a>) -> Result<(), Error> {
		let base = match out.pop() {
			Some(space @ Node::Space(_)) => {
				out.push(space);
				Node::Group(List::new())
			},
			Some(node) => node,
			None => Node::Group(List::new()),
		};
		let (mut base, mut sup, mut sub) = match base {
			Node::Scripts { base, sup, sub } => (*base, sup, sub),
			base => (base, None, None),
		};
		let at = self.pos;
		let double_sup = || error(tr!("error.double_superscript"), at);
		match self.peek() {
			Some('\'') => {
				if sup.is_some() {
					return Err(double_sup());
				}
				let mut primes = 0;
				while self.eat('\'') {
					primes += 1;
				}
				let mut list = primes_list(primes);
				self.skip_space();
				if self.eat('^') {
					list.extend(self.argument("^")?);
				}
				sup = Some(list);
			},
			Some('^') => {
				self.pos += 1;
				if sup.is_some() {
					return Err(double_sup());
				}
				let script = self.argument("^")?;
				if let Node::Brace { over: true, label: label @ None, .. } = &mut base
					&& sub.is_none()
				{
					*label = Some(script);
				} else {
					sup = Some(script);
				}
			},
			_ => {
				self.pos += 1;
				if sub.is_some() {
					return Err(error(tr!("error.double_subscript"), at));
				}
				let script = self.argument("_")?;
				if let Node::Brace { over: false, label: label @ None, .. } = &mut base
					&& sup.is_none()
				{
					*label = Some(script);
				} else {
					sub = Some(script);
				}
			},
		}
		out.push(if sup.is_none() && sub.is_none() {
			base
		} else {
			Node::Scripts { base: Box::new(base), sup, sub }
		});
		Ok(())
	}
}

/// The error for a list of `open` ended by the wrong token.
fn unexpected(stopped: Stopped<'_>, open: Open<'_>) -> Error {
	let at = stopped.at;
	if let Open::Left(left) = open {
		return error(tr!("error.unclosed_left", left = r"\left", right = r"\right"), left);
	}
	match (stopped.stop, open) {
		(Stop::Eof | Stop::End(_), Open::Brace(brace)) => {
			error(tr!("error.missing_token", token = "}"), brace)
		},
		(Stop::Eof, Open::Bracket(bracket)) => {
			error(tr!("error.missing_token", token = "]"), bracket)
		},
		(Stop::Eof | Stop::Brace, Open::Math(math)) => error(tr!("error.unterminated_math"), math),
		(Stop::Eof, Open::Env(name, begin)) => {
			error(tr!("error.missing_end", end = r"\end", name = name), begin)
		},
		(Stop::End(end), Open::Env(name, _)) => {
			let message = tr!(
				"error.mismatched_environment",
				end = r"\end",
				end_name = end,
				begin = r"\begin",
				begin_name = name
			);
			error(message, at)
		},
		(Stop::End(end), _) => {
			error(tr!("error.unmatched_end", end = r"\end", name = end, begin = r"\begin"), at)
		},
		(Stop::Brace, _) => error(tr!("error.unmatched_token", token = "}"), at),
		(Stop::Right(_), _) => {
			error(tr!("error.unmatched_right", right = r"\right", left = r"\left"), at)
		},
		(Stop::Cell, _) => error(tr!("error.misplaced_token", token = "&"), at),
		(Stop::Row, _) => error(tr!("error.misplaced_token", token = r"\\"), at),
		(Stop::Eof | Stop::Bracket | Stop::MathEnd, _) => error(tr!("error.group_end"), at),
	}
}

/// `′`, `″`, `‴`, `⁗` for one to four primes, then repeated `′`.
fn primes_list<'a>(count: usize) -> List<'a> {
	let prime = |ch| Node::Symbol { ch, class: Class::Ord };
	match count {
		1 => vec![prime('′')],
		2 => vec![prime('″')],
		3 => vec![prime('‴')],
		4 => vec![prime('⁗')],
		_ => (0..count).map(|_| prime('′')).collect(),
	}
}
