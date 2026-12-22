//! VRML97 syntax: a lexer over the UTF-8 bytes and a parser into a generic
//! node tree (`Node`s with named field `Value`s), with `DEF`/`USE`
//! resolved to shared nodes.
//!
//! Every standard node type (§6) keeps its fields; other node types keep
//! just their type (their bodies are skipped, brace-balanced, and counted).
//! A `Script` also keeps its declarations. `ROUTE` statements (top level,
//! node bodies, prototype bodies) are kept per `DEF` scope with their ends
//! resolved to nodes; a `ROUTE` naming an undefined node is skipped
//! (counted). X3D ClassicVRML's `PROFILE`, `COMPONENT`, `META` and `UNIT`
//! statements are skipped without counting.
//!
//! `PROTO` declarations keep their interface (access, type, defaults) and
//! the bytes of their body. An instance is a node of the prototype's type
//! holding the field values it was given; its body is parsed again with
//! them in scope: a field written `name IS field` takes the instance's value
//! (or the default) and records an `IS` link, events included; prototypes
//! declared in the body are scoped to it. Every body node is kept (the first
//! one is what the instance draws as, §4.8.3), with the body's routes.
//! `DEF`/`USE` names are scoped (§4.8.4): each instance body and each
//! interface's default values have their own namespace, and `USE` looks only
//! there, never outside. Instancing is bounded (depth and count, checked
//! before the instance's arguments are read, and bytes re-read) against
//! recursive, nested and exponential prototypes.
//!
//! `EXTERNPROTO` declarations find their implementation in the [`Files`]
//! (urls relative to the declaring file, in preference order; `#name` picks
//! that `PROTO` of the file, else its first): the first local url not yet
//! looked for is listed in `Parsed::requires` and the rest wait for it;
//! remote urls are never fetched. Until an implementation is found its
//! instances have the declared interface and no body (they draw nothing).
//!
//! Field values are bounded in aggregate (`MAX_VALUES` numbers, strings and
//! nodes, counting values `IS` copies): past it fields are dropped (node lists
//! keep the nodes before it), each counted in `skipped`. A malformed number
//! drops its whole field (counted) rather than shifting the tuples after it.
//!
//! A partial input drops a token that touches its end (a number may still be
//! growing) and leaves the nodes and lists still open unclosed
//! (`Node::closed`, `Value::Nums` flag); a prototype instance or declaration
//! still open gives nothing. A complete input tolerates missing closers at its
//! end, counting each in `skipped`.

use std::rc::Rc;

use aiden_hash::HashMap;

use super::{
	interface::{self, Access, FieldType},
	remote,
};
use crate::{Files, Input, Lookup, resolve};

/// Nesting deeper than this is skipped (stack safety on hostile input).
pub const MAX_DEPTH: usize = 200;
/// Most prototype instances a file creates.
const MAX_INSTANCES: usize = 1 << 17;
/// Most prototype body bytes a file re-reads for its instances.
const MAX_INSTANCED_BYTES: usize = 1 << 26;
/// Most field values (numbers, strings by 8 bytes, nodes) a file holds,
/// counting those `IS` copies.
const MAX_VALUES: usize = 1 << 27;
/// Most external prototype files in one chain (a library naming a library
/// …).
const MAX_EXTERN_DEPTH: usize = 8;

/// A token; words, numbers and strings borrow the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tok<'a> {
	/// `{`
	Open,
	/// `}`
	Close,
	/// `[`
	ListOpen,
	/// `]`
	ListClose,
	/// An identifier (or `TRUE`, `FALSE`, `NULL`, a keyword).
	Word(&'a [u8]),
	/// A number as written.
	Num(&'a [u8]),
	/// A string's raw contents (escapes not yet resolved).
	Str(&'a [u8]),
}

/// Splits the input into tokens, with two tokens of lookahead.
struct Lexer<'a> {
	/// The input.
	bytes:   &'a [u8],
	/// The next unread byte.
	pos:     usize,
	/// Drop a token cut by the end of the input.
	partial: bool,
	/// Tokens read ahead.
	ahead:   [Option<Tok<'a>>; 2],
	/// Where each token read ahead starts.
	starts:  [usize; 2],
	/// How many of `ahead` are filled.
	filled:  usize,
	/// Where the token [`Lexer::lex`] returned last starts.
	start:   usize,
	/// Where the token consumed last starts.
	last:    usize,
}

impl<'a> Lexer<'a> {
	/// A lexer at the start of `bytes`.
	const fn new(bytes: &'a [u8], partial: bool) -> Self {
		Self {
			bytes,
			pos: 0,
			partial,
			ahead: [None; 2],
			starts: [0; 2],
			filled: 0,
			start: 0,
			last: 0,
		}
	}

	/// Where the next token (or the whitespace before it) starts.
	const fn mark(&self) -> usize {
		if self.filled > 0 {
			self.starts[0]
		} else {
			self.pos
		}
	}

	/// The token `k` (0 or 1) positions ahead.
	fn peek_at(&mut self, k: usize) -> Option<Tok<'a>> {
		while self.filled <= k {
			let tok = self.lex()?;
			self.ahead[self.filled] = Some(tok);
			self.starts[self.filled] = self.start;
			self.filled += 1;
		}
		self.ahead[k]
	}

	/// The next token, not consumed.
	fn peek(&mut self) -> Option<Tok<'a>> {
		self.peek_at(0)
	}

	/// Consumes the next token.
	fn next(&mut self) -> Option<Tok<'a>> {
		if self.filled == 0 {
			let tok = self.lex();
			self.last = self.start;
			return tok;
		}
		let tok = self.ahead[0];
		self.last = self.starts[0];
		self.ahead = [self.ahead[1], None];
		self.starts = [self.starts[1], 0];
		self.filled -= 1;
		tok
	}

	/// Reads one token from the bytes.
	fn lex(&mut self) -> Option<Tok<'a>> {
		let b = self.bytes;
		loop {
			while self.pos < b.len() && (b[self.pos].is_ascii_whitespace() || b[self.pos] == b',') {
				self.pos += 1;
			}
			let c = *b.get(self.pos)?;
			self.start = self.pos;
			let tok = match c {
				b'#' => {
					let rest = &b[self.pos..];
					self.pos += rest
						.iter()
						.position(|&c| c == b'\n' || c == b'\r')
						.unwrap_or(rest.len());
					continue;
				},
				b'{' => Tok::Open,
				b'}' => Tok::Close,
				b'[' => Tok::ListOpen,
				b']' => Tok::ListClose,
				b'"' => {
					let start = self.pos + 1;
					let mut i = start;
					while i < b.len() && b[i] != b'"' {
						i += if b[i] == b'\\' { 2 } else { 1 };
					}
					if i >= b.len() {
						self.pos = b.len();
						return (!self.partial).then_some(Tok::Str(&b[start.min(b.len())..]));
					}
					self.pos = i + 1;
					return Some(Tok::Str(&b[start..i]));
				},
				_ => {
					let start = self.pos;
					let len = b[start..]
						.iter()
						.position(|&c| {
							c.is_ascii_whitespace()
								|| matches!(c, b',' | b'{' | b'}' | b'[' | b']' | b'"' | b'#')
						})
						.unwrap_or(b.len() - start);
					self.pos = start + len;
					if self.pos == b.len() && self.partial {
						return None;
					}
					let word = &b[start..self.pos];
					return Some(if matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.') {
						Tok::Num(word)
					} else {
						Tok::Word(word)
					});
				},
			};
			self.pos += 1;
			return Some(tok);
		}
	}
}

/// A number token's value: decimal, float or `0x` hex; None when malformed
/// or not finite.
fn number(token: &[u8]) -> Option<f64> {
	let (negative, digits) = match token.split_first() {
		Some((b'-', rest)) => (true, rest),
		Some((b'+', rest)) => (false, rest),
		_ => (false, token),
	};
	let value = if let Some(hex) = digits
		.strip_prefix(b"0x")
		.or_else(|| digits.strip_prefix(b"0X"))
	{
		let hex = std::str::from_utf8(hex).ok()?;
		let v = u64::from_str_radix(hex, 16).ok()? as f64;
		if negative { -v } else { v }
	} else {
		std::str::from_utf8(token).ok()?.parse::<f64>().ok()?
	};
	value.is_finite().then_some(value)
}

/// A string token's text, `\x` escapes resolved to `x`.
fn string(raw: &[u8]) -> String {
	let mut out = Vec::with_capacity(raw.len());
	let mut i = 0;
	while i < raw.len() {
		if raw[i] == b'\\' && i + 1 < raw.len() {
			i += 1;
		}
		out.push(raw[i]);
		i += 1;
	}
	String::from_utf8_lossy_owned(out)
}

/// A parsed node: its type and the fields read.
#[derive(Debug)]
pub struct Node<'a> {
	/// The node type (`Transform`, `Shape` …, or a prototype's name).
	pub kind:     &'a [u8],
	/// The `DEF` name, if any.
	pub def:      Option<&'a [u8]>,
	/// Fields in order (a repeated field: the last wins); an instance's are
	/// the values it was given.
	pub fields:   Vec<(&'a [u8], Value<'a>)>,
	/// Whether its `}` arrived (a complete input counts as arrived).
	pub closed:   bool,
	/// Where it was read: nodes are numbered in the order their type names
	/// are read (prototype bodies when instanced).
	pub order:    u32,
	/// Its `IS` statements.
	pub links:    Vec<Link<'a>>,
	/// A `Script`'s declared fields and events.
	pub decls:    Vec<Decl<'a>>,
	/// A prototype instance's prototype and body.
	pub instance: Option<Box<Instance<'a>>>,
}

/// A field or event of a node linked by `IS` to its prototype instance's
/// interface (§4.8.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link<'a> {
	/// The node's field or event, as written (`set_translation`).
	pub field:     &'a [u8],
	/// The interface declaration it is linked to.
	pub interface: &'a [u8],
	/// The instance ([`Instance::serial`]).
	pub instance:  u32,
}

/// A declaration of a prototype interface or a `Script`.
#[derive(Clone, Debug)]
pub struct Decl<'a> {
	/// How it takes part in events.
	pub access: Access,
	/// Its type.
	pub ty:     FieldType,
	/// Its name.
	pub name:   &'a [u8],
	/// Its default (a `PROTO` field or exposedField, a `Script` field); None
	/// for events and `EXTERNPROTO` declarations.
	pub value:  Option<Value<'a>>,
}

/// A prototype instance's body.
#[derive(Debug)]
pub struct Instance<'a> {
	/// The instance's number, which [`Link::instance`] names.
	pub serial: u32,
	/// Its prototype (shared by its instances).
	pub proto:  Rc<Proto<'a>>,
	/// The body's nodes in order: the first is what the instance draws as;
	/// empty for an external prototype not loaded.
	pub body:   Vec<Rc<Node<'a>>>,
	/// The body's routes.
	pub routes: Vec<Route<'a>>,
}

/// A `ROUTE` from an eventOut to an eventIn, names as written.
#[derive(Clone, Debug)]
pub struct Route<'a> {
	/// The node sending.
	pub from: Rc<Node<'a>>,
	/// Its eventOut (or exposedField, `_changed` optional).
	pub out:  &'a [u8],
	/// The node receiving.
	pub to:   Rc<Node<'a>>,
	/// Its eventIn (or exposedField, `set_` optional).
	pub into: &'a [u8],
}

/// A field value.
#[derive(Clone, Debug)]
pub enum Value<'a> {
	/// Numbers, and whether the list (or run) was complete.
	Nums(Vec<f64>, bool),
	/// Strings.
	Strs(Vec<String>),
	/// `TRUE`/`FALSE`.
	Bool(bool),
	/// One node, or `NULL`.
	Node(Option<Rc<Node<'a>>>),
	/// A node list.
	Nodes(Vec<Rc<Node<'a>>>),
}

impl Value<'_> {
	/// What it costs against `MAX_VALUES`.
	fn size(&self) -> usize {
		match self {
			Self::Nums(v, _) => v.len(),
			Self::Strs(v) => v.iter().map(|s| string_cost(s.len())).sum(),
			Self::Bool(_) | Self::Node(_) => 1,
			Self::Nodes(v) => v.len(),
		}
	}
}

/// What a string of `len` bytes costs against `MAX_VALUES`.
const fn string_cost(len: usize) -> usize {
	1 + len / 8
}

/// Read access to a node's type and fields, whoever holds the node (the
/// parse tree's [`Node`], a live scene's) for `'a`: what building geometry
/// reads.
pub trait Fields<'a>: Copy + 'a {
	/// The node type (`Transform`, `Shape` …).
	fn kind(self) -> &'a [u8];

	/// Whether its `}` arrived (a complete input counts as arrived).
	fn closed(self) -> bool;

	/// Whether field `name` was given.
	fn has(self, name: &[u8]) -> bool;

	/// The numbers of field `name` and whether they were complete (an absent
	/// field is an empty complete list).
	fn nums(self, name: &[u8]) -> (&'a [f64], bool);

	/// The boolean of field `name`, or `default`.
	fn flag(self, name: &[u8], default: bool) -> bool;

	/// The strings of field `name`.
	fn strs(self, name: &[u8]) -> &'a [String];

	/// The (first) node of field `name`.
	fn child(self, name: &[u8]) -> Option<Self>;

	/// Whether it is of type `kind`.
	fn is(self, kind: &[u8]) -> bool {
		self.kind() == kind
	}

	/// The first `N` numbers of field `name` as `f32`, or `default` when it
	/// has fewer.
	fn floats<const N: usize>(self, name: &[u8], default: [f32; N]) -> [f32; N] {
		match self.nums(name).0 {
			v if v.len() >= N => std::array::from_fn(|i| v[i] as f32),
			_ => default,
		}
	}

	/// The number of field `name`, or `default`.
	fn float(self, name: &[u8], default: f32) -> f32 {
		self.floats(name, [default])[0]
	}

	/// The integer of field `name`, or `default`.
	fn int(self, name: &[u8], default: i64) -> i64 {
		match self.nums(name).0.first() {
			Some(&v) if v.fract() == 0.0 && v.abs() < 1e15 => v as i64,
			_ => default,
		}
	}
}

impl<'a> Fields<'a> for &'a Node<'_> {
	fn kind(self) -> &'a [u8] {
		self.kind
	}

	fn closed(self) -> bool {
		self.closed
	}

	fn has(self, name: &[u8]) -> bool {
		self.get(name).is_some()
	}

	fn nums(self, name: &[u8]) -> (&'a [f64], bool) {
		match self.get(name) {
			Some(Value::Nums(v, closed)) => (v, *closed),
			_ => (&[], true),
		}
	}

	fn flag(self, name: &[u8], default: bool) -> bool {
		match self.get(name) {
			Some(Value::Bool(b)) => *b,
			_ => default,
		}
	}

	fn strs(self, name: &[u8]) -> &'a [String] {
		match self.get(name) {
			Some(Value::Strs(v)) => v,
			_ => &[],
		}
	}

	fn child(self, name: &[u8]) -> Option<Self> {
		Node::child(self, name)
	}
}

impl<'a> Node<'a> {
	/// A node of type `kind` read `order`th, without fields yet.
	const fn new(kind: &'a [u8], order: u32) -> Self {
		Self {
			kind,
			def: None,
			fields: Vec::new(),
			closed: false,
			order,
			links: Vec::new(),
			decls: Vec::new(),
			instance: None,
		}
	}

	/// The value of field `name`.
	fn get(&self, name: &[u8]) -> Option<&Value<'a>> {
		self
			.fields
			.iter()
			.rev()
			.find(|(n, _)| *n == name)
			.map(|(_, v)| v)
	}

	/// The nodes of field `name` (one for an `SFNode`, none for `NULL`).
	pub fn children(&self, name: &[u8]) -> &[Rc<Self>] {
		match self.get(name) {
			Some(Value::Node(Some(node))) => std::slice::from_ref(node),
			Some(Value::Nodes(nodes)) => nodes,
			_ => &[],
		}
	}

	/// The (first) node of field `name`.
	pub fn child(&self, name: &[u8]) -> Option<&Self> {
		self.children(name).first().map(|n| &**n)
	}
}

/// The parsed file.
pub struct Parsed<'a> {
	/// Top-level nodes in order.
	pub roots:    Vec<Rc<Node<'a>>>,
	/// The file's routes (top level and node bodies outside prototypes).
	pub routes:   Vec<Route<'a>>,
	/// Constructs skipped: unknown node types and fields, stray tokens, `USE`
	/// of an unknown name, routes between unknown nodes, malformed or
	/// over-budget fields, closers missing at the end of a complete input.
	pub skipped:  usize,
	/// External prototype files the [`Files`] did not answer for, resolved
	/// relative to the file's folder.
	pub requires: Vec<String>,
	/// The first url of each `EXTERNPROTO` url list with no local url (never
	/// fetched), deduplicated.
	pub remote:   Vec<String>,
}

/// Parses VRML97 `bytes`, finding `EXTERNPROTO` implementations in `files`.
pub fn parse<'a>(bytes: &'a [u8], input: Input, files: &'a Files) -> Parsed<'a> {
	parse_limited(bytes, input, files, MAX_VALUES)
}

/// [`parse`] holding at most `max_values` field values.
fn parse_limited<'a>(
	bytes: &'a [u8],
	input: Input,
	files: &'a Files,
	max_values: usize,
) -> Parsed<'a> {
	let mut parser = Parser {
		lex: Lexer::new(bytes, input == Input::Partial),
		defs: vec![HashMap::default()],
		protos: Vec::new(),
		env: Env::default(),
		routes: Vec::new(),
		skipped: 0,
		complete: input == Input::Complete,
		depth: 0,
		instances: 0,
		reread: 0,
		values: 0,
		max_values,
		order: 0,
		files,
		base: String::new(),
		chain: Vec::new(),
		requires: Vec::new(),
		remote: Vec::new(),
		externs: HashMap::default(),
		homes: Vec::new(),
		home: None,
	};
	let mut roots = Vec::new();
	while let Some(tok) = parser.lex.peek() {
		match tok {
			Tok::Word(_) => roots.extend(parser.statement()),
			Tok::Open | Tok::ListOpen => {
				parser.lex.next();
				parser.skip_balanced();
				parser.skipped += 1;
			},
			_ => {
				parser.lex.next();
				parser.skipped += 1;
			},
		}
	}
	Parsed {
		roots,
		routes: parser.routes,
		skipped: parser.skipped,
		requires: parser.requires,
		remote: parser.remote,
	}
}

/// A `PROTO` declaration, or the implementation an `EXTERNPROTO` found.
#[derive(Debug)]
pub struct Proto<'a> {
	/// The interface, with the defaults of fields and exposedFields.
	pub decls: Vec<Decl<'a>>,
	/// The body between its braces, parsed again per instance; None: an
	/// external prototype whose implementation is not loaded.
	body:      Option<&'a [u8]>,
	/// The prototypes its body sees when it was declared at the top level
	/// of an external file (index into `Parser::homes`); None: those in
	/// scope where it is instanced.
	home:      Option<usize>,
	/// Declared by `EXTERNPROTO` (not a candidate for a library's first
	/// `PROTO`).
	external:  bool,
}

/// Prototypes in scope by name, later declarations last.
type Protos<'a> = Vec<(&'a [u8], Rc<Proto<'a>>)>;

/// The field values of the prototype instance whose body is being parsed.
#[derive(Default)]
struct Env<'a> {
	/// The prototype (None outside any body).
	proto:  Option<Rc<Proto<'a>>>,
	/// Values the instance gave (the last of a repeated field wins).
	args:   Vec<(&'a [u8], Value<'a>)>,
	/// The instance's number.
	serial: u32,
}

impl<'a> Env<'a> {
	/// The value interface declaration `name` gives (None inside: an event,
	/// or no value); None when the prototype has no such declaration.
	#[expect(
		clippy::option_option,
		reason = "absent declaration and valueless declaration (an event) are distinct outcomes"
	)]
	fn lookup(&self, name: &[u8]) -> Option<Option<&Value<'a>>> {
		let proto = self.proto.as_ref()?;
		let decl = proto.decls.iter().find(|d| d.name == name)?;
		if let Some((_, value)) = self.args.iter().rev().find(|(field, _)| *field == name) {
			return Some(Some(value));
		}
		Some(decl.value.as_ref())
	}
}

/// Parse state.
struct Parser<'a> {
	/// The tokens (of the file, or of the body being instanced).
	lex:        Lexer<'a>,
	/// `DEF` names: the file's, then one scope per prototype body or
	/// interface being parsed; `USE` looks only in the last.
	defs:       Vec<HashMap<&'a [u8], Rc<Node<'a>>>>,
	/// Prototypes in scope, later declarations last.
	protos:     Protos<'a>,
	/// The field values of the instance whose body is being parsed.
	env:        Env<'a>,
	/// The routes of the `DEF` scope being parsed.
	routes:     Vec<Route<'a>>,
	/// Constructs skipped.
	skipped:    usize,
	/// The input is complete.
	complete:   bool,
	/// Current nesting.
	depth:      usize,
	/// Prototype instances created.
	instances:  usize,
	/// Prototype body bytes re-read.
	reread:     usize,
	/// Field values held (`MAX_VALUES`).
	values:     usize,
	/// The most field values it may hold.
	max_values: usize,
	/// Nodes created so far (read order).
	order:      u32,
	/// External prototype files.
	files:      &'a Files,
	/// The folder of the file being read, relative to the parsed file's.
	base:       String,
	/// External files being read, outermost first (cycles stop there).
	chain:      Vec<String>,
	/// External files looked for and not known yet.
	requires:   Vec<String>,
	/// The first url of each `EXTERNPROTO` url list with no local url.
	remote:     Vec<String>,
	/// The top-level prototypes of each external file read, by path.
	externs:    HashMap<String, Option<usize>>,
	/// The top-level prototypes of external files (`Proto::home`).
	homes:      Vec<Rc<Protos<'a>>>,
	/// The external file whose top level is being read (`Proto::home`).
	home:       Option<usize>,
}

impl<'a> Parser<'a> {
	/// The input ended inside an open construct: whether to treat it as
	/// closed (complete input, counted) or not (partial).
	const fn ended(&mut self) -> bool {
		if self.complete {
			self.skipped += 1;
		}
		self.complete
	}

	/// Charges `cost` field values against the budget; false (nothing
	/// charged) when they do not fit.
	const fn charge(&mut self, cost: usize) -> bool {
		let fits = self.values + cost <= self.max_values;
		if fits {
			self.values += cost;
		}
		fits
	}

	/// The read-order number of the next node.
	const fn next_order(&mut self) -> u32 {
		self.order += 1;
		self.order
	}

	/// Skips to the closer matching an opener just consumed; false when the
	/// input ended first.
	fn skip_balanced(&mut self) -> bool {
		let mut depth = 1usize;
		while let Some(tok) = self.lex.next() {
			match tok {
				Tok::Open | Tok::ListOpen => depth += 1,
				Tok::Close | Tok::ListClose => {
					depth -= 1;
					if depth == 0 {
						return true;
					}
				},
				_ => {},
			}
		}
		false
	}

	/// Skips an opener-delimited block if one is next.
	fn skip_block(&mut self) {
		if matches!(self.lex.peek(), Some(Tok::Open | Tok::ListOpen)) {
			self.lex.next();
			self.skip_balanced();
		}
	}

	/// `ROUTE a.b TO c.d` (kept), `PROTO name [ … ] { … }` and `EXTERNPROTO
	/// name [ … ] urls` (declared), X3D's `PROFILE name`, `COMPONENT
	/// name:level`, `META "key" "value"` and `UNIT category name factor`
	/// (skipped). False when `word` is not one of them.
	fn directive(&mut self, word: &[u8]) -> bool {
		match word {
			b"PROFILE" => {
				if matches!(self.lex.peek(), Some(Tok::Word(_))) {
					self.lex.next();
				}
			},
			b"COMPONENT" => {
				let Some(Tok::Word(name)) = self.lex.peek() else {
					return true;
				};
				self.lex.next();
				// `name:1`, `name: 1` or `name : 1`.
				let level = if self.lex.peek() == Some(Tok::Word(b":")) {
					self.lex.next();
					true
				} else {
					name.ends_with(b":")
				};
				if level && matches!(self.lex.peek(), Some(Tok::Num(_))) {
					self.lex.next();
				}
			},
			b"META" => {
				for _ in 0..2 {
					if matches!(self.lex.peek(), Some(Tok::Str(_))) {
						self.lex.next();
					}
				}
			},
			b"UNIT" => {
				for _ in 0..2 {
					if matches!(self.lex.peek(), Some(Tok::Word(_))) {
						self.lex.next();
					}
				}
				if matches!(self.lex.peek(), Some(Tok::Num(_))) {
					self.lex.next();
				}
			},
			b"ROUTE" => self.route(),
			b"EXTERNPROTO" => self.extern_proto(),
			b"PROTO" => self.proto(),
			_ => return false,
		}
		true
	}

	/// A `ROUTE` statement (its keyword consumed), its nodes looked up in the
	/// current `DEF` scope. Cut by the end of a partial input: nothing.
	fn route(&mut self) {
		let mut words = [&b""[..]; 3];
		for word in &mut words {
			match self.lex.peek() {
				Some(Tok::Word(w)) => {
					self.lex.next();
					*word = w;
				},
				None if !self.complete => return,
				_ => {
					self.skipped += 1;
					return;
				},
			}
		}
		let [from, to_word, to] = words;
		let split = |end: &'a [u8]| {
			let dot = end.iter().position(|&b| b == b'.')?;
			Some((&end[..dot], &end[dot + 1..]))
		};
		let scope = self.defs.last();
		let found = |name: &[u8]| scope.and_then(|s| s.get(name)).cloned();
		let route = match (split(from), split(to)) {
			(Some((a, out)), Some((b, into))) if to_word == b"TO" => found(a)
				.zip(found(b))
				.map(|(from, to)| Route { from, out, to, into }),
			_ => None,
		};
		match route {
			Some(route) => self.routes.push(route),
			None => self.skipped += 1,
		}
	}

	/// A `PROTO` declaration (its keyword consumed): declared once its
	/// interface and body are both closed. Too deep: skipped.
	fn proto(&mut self) {
		let Some(Tok::Word(name)) = self.lex.peek() else {
			self.skipped += 1;
			return;
		};
		self.lex.next();
		if self.depth >= MAX_DEPTH {
			self.skipped += 1;
			self.skip_block();
			self.skip_block();
			return;
		}
		let decls = self.interface_block();
		let body = if self.lex.peek() == Some(Tok::Open) {
			self.lex.next();
			let start = self.lex.mark();
			let bytes = self.lex.bytes;
			self
				.skip_balanced()
				.then(|| &bytes[start..self.lex.last.max(start)])
		} else {
			None
		};
		match (decls, body) {
			(Some(decls), Some(body)) => {
				let proto = Proto { decls, body: Some(body), home: self.home, external: false };
				self.protos.push((name, Rc::new(proto)));
			},
			_ if self.complete => self.skipped += 1,
			_ => {},
		}
	}

	/// An `EXTERNPROTO` declaration (its keyword consumed): declared with the
	/// implementation its urls find, else with its interface alone.
	fn extern_proto(&mut self) {
		let Some(Tok::Word(name)) = self.lex.peek() else {
			self.skipped += 1;
			return;
		};
		self.lex.next();
		let decls = self.interface_block();
		let urls = self.urls();
		let (Some(decls), Some(urls)) = (decls, urls) else {
			if self.complete {
				self.skipped += 1;
			}
			return;
		};
		if let Some(first) = urls.first()
			&& urls.iter().all(|url| remote(url))
			&& !self.remote.contains(first)
		{
			self.remote.push(first.clone());
		}
		let proto = self
			.implementation(&urls)
			.unwrap_or_else(|| Rc::new(Proto { decls, body: None, home: None, external: true }));
		self.protos.push((name, proto));
	}

	/// A `[ … ]` interface (in its own `DEF` scope) if one is next; None
	/// when absent or still open.
	fn interface_block(&mut self) -> Option<Vec<Decl<'a>>> {
		if self.lex.peek() != Some(Tok::ListOpen) {
			return None;
		}
		self.lex.next();
		self.depth += 1;
		self.defs.push(HashMap::default());
		let decls = self.interface();
		self.defs.pop();
		self.depth -= 1;
		decls
	}

	/// An `EXTERNPROTO`'s url or `[ urls ]`; None when absent or still open.
	fn urls(&mut self) -> Option<Vec<String>> {
		match self.lex.peek()? {
			Tok::Str(s) => {
				self.lex.next();
				Some(vec![string(s)])
			},
			Tok::ListOpen => {
				self.lex.next();
				let mut urls = Vec::new();
				loop {
					match self.lex.next() {
						None => return self.ended().then_some(urls),
						Some(Tok::ListClose) => return Some(urls),
						Some(Tok::Str(s)) => urls.push(string(s)),
						Some(_) => self.skipped += 1,
					}
				}
			},
			_ => None,
		}
	}

	/// The prototype `urls` name (§4.9.3): the first local url whose file
	/// is found and holds it. A url not looked for yet is listed in
	/// `requires` and the later ones wait for it.
	fn implementation(&mut self, urls: &[String]) -> Option<Rc<Proto<'a>>> {
		for url in urls {
			if remote(url) {
				continue;
			}
			let (path, fragment) = match url.split_once('#') {
				Some((path, name)) => (path, Some(name.as_bytes())),
				None => (url.as_str(), None),
			};
			if path.trim().is_empty() {
				if let Some(proto) = fragment.and_then(|name| self.find_proto(name)) {
					return Some(proto);
				}
				continue;
			}
			let path = resolve(&self.base, path);
			let home = match self.externs.get(&path) {
				Some(&home) => home,
				None => match self.files.get(&path) {
					Lookup::Found(bytes) => {
						let home = self.declarations(bytes, &path);
						self.externs.insert(path, home);
						home
					},
					Lookup::Absent => None,
					Lookup::Unknown => {
						if !self.requires.contains(&path) {
							self.requires.push(path);
						}
						return None;
					},
				},
			};
			let Some(home) = home else { continue };
			let protos = &self.homes[home];
			let found = match fragment {
				Some(name) => protos.iter().rev().find(|(n, _)| *n == name),
				None => protos.iter().find(|(_, p)| !p.external),
			};
			if let Some((_, proto)) = found {
				return Some(Rc::clone(proto));
			}
		}
		None
	}

	/// The top-level prototypes of the external file at `path` (`bytes`):
	/// its index in `homes`; None when it is already being read (a cycle)
	/// or the chain is too long.
	fn declarations(&mut self, bytes: &'a [u8], path: &str) -> Option<usize> {
		if self.chain.len() >= MAX_EXTERN_DEPTH || self.chain.iter().any(|p| p == path) {
			self.skipped += 1;
			return None;
		}
		let index = self.homes.len();
		self.homes.push(Rc::new(Vec::new()));
		let folder = path.rfind('/').map_or_default(|at| &path[..at]).to_owned();
		self.chain.push(path.to_owned());
		let lex = std::mem::replace(&mut self.lex, Lexer::new(bytes, false));
		let protos = std::mem::take(&mut self.protos);
		let base = std::mem::replace(&mut self.base, folder);
		let complete = std::mem::replace(&mut self.complete, true);
		let env = std::mem::take(&mut self.env);
		let routes = std::mem::take(&mut self.routes);
		let home = self.home.replace(index);
		self.defs.push(HashMap::default());
		while let Some(tok) = self.lex.next() {
			match tok {
				Tok::Word(b"PROTO") => self.proto(),
				Tok::Word(b"EXTERNPROTO") => self.extern_proto(),
				Tok::Open | Tok::ListOpen => {
					self.skip_balanced();
				},
				_ => {},
			}
		}
		self.defs.pop();
		self.home = home;
		self.routes = routes;
		self.env = env;
		self.complete = complete;
		self.base = base;
		let declared = std::mem::replace(&mut self.protos, protos);
		self.lex = lex;
		self.chain.pop();
		self.homes[index] = Rc::new(declared);
		Some(index)
	}

	/// A prototype interface (its `[` consumed; its default values in their
	/// own `DEF` scope); None while still open. Declarations of an unknown
	/// type are skipped (counted).
	fn interface(&mut self) -> Option<Vec<Decl<'a>>> {
		let mut decls = Vec::new();
		loop {
			match self.lex.next() {
				None => return self.ended().then_some(decls),
				Some(Tok::ListClose) => return Some(decls),
				Some(Tok::Word(keyword)) => {
					let Some(access) = Access::parse(keyword) else {
						self.skipped += 1;
						continue;
					};
					let (Some(Tok::Word(ty)), Some(Tok::Word(name))) =
						(self.lex.next(), self.lex.next())
					else {
						self.skipped += 1;
						continue;
					};
					let value = if access.valued() {
						self.declared_value()
					} else {
						None
					};
					match FieldType::parse(ty) {
						Some(ty) => decls.push(Decl { access, ty, name, value }),
						None => self.skipped += 1,
					}
				},
				Some(Tok::Open | Tok::ListOpen) => {
					self.skip_balanced();
					self.skipped += 1;
				},
				Some(_) => self.skipped += 1,
			}
		}
	}

	/// The value after a field or exposedField declaration, unless the next
	/// declaration (or the end of the list) follows at once.
	fn declared_value(&mut self) -> Option<Value<'a>> {
		match self.lex.peek() {
			None | Some(Tok::ListClose | Tok::Close) => None,
			Some(Tok::Word(next)) if Access::parse(next).is_some() => None,
			Some(_) => self.value(),
		}
	}

	/// The prototype named `kind` in scope (the latest declaration).
	fn find_proto(&self, kind: &[u8]) -> Option<Rc<Proto<'a>>> {
		self
			.protos
			.iter()
			.rev()
			.find(|(name, _)| *name == kind)
			.map(|(_, proto)| Rc::clone(proto))
	}

	/// A node or prototype instance of type `kind` (just consumed).
	fn construct(&mut self, kind: &'a [u8]) -> Option<Rc<Node<'a>>> {
		match self.find_proto(kind) {
			Some(proto) => self.instance(kind, proto),
			None => self.node(kind).map(Rc::new),
		}
	}

	/// An instance of `proto` named `kind` (its name consumed): its field
	/// values, then its body parsed with them. Nothing until its `}`
	/// arrived. Depth and instance budgets are charged before the field
	/// values are read (they may nest instances themselves).
	fn instance(&mut self, kind: &'a [u8], proto: Rc<Proto<'a>>) -> Option<Rc<Node<'a>>> {
		match self.lex.peek() {
			Some(Tok::Open) => {
				self.lex.next();
			},
			None => return None,
			_ => {
				self.skipped += 1;
				return None;
			},
		}
		let body = proto.body.map_or_default(<[u8]>::len);
		if self.depth >= MAX_DEPTH
			|| self.instances >= MAX_INSTANCES
			|| self.reread + body > MAX_INSTANCED_BYTES
		{
			self.skipped += 1;
			self.skip_balanced();
			return None;
		}
		self.instances += 1;
		let serial = self.instances as u32;
		self.depth += 1;
		let node = self.instantiate(kind, proto, serial);
		self.depth -= 1;
		node.map(Rc::new)
	}

	/// [`Parser::instance`] past its `{` and budget checks, numbered
	/// `serial`.
	fn instantiate(
		&mut self,
		kind: &'a [u8],
		proto: Rc<Proto<'a>>,
		serial: u32,
	) -> Option<Node<'a>> {
		let mut node = Node::new(kind, self.next_order());
		let closed = loop {
			match self.lex.next() {
				None => break self.ended(),
				Some(Tok::Close) => break true,
				Some(Tok::Word(word)) => {
					let known = proto.decls.iter().any(|d| d.name == word);
					let links = node.links.len();
					let value = self.field_value(word, &mut node.links);
					if !known {
						self.skipped += 1;
						node.links.truncate(links);
					} else if let Some(value) = value {
						node.fields.push((word, value));
					}
				},
				Some(Tok::Open | Tok::ListOpen) => {
					self.skip_balanced();
					self.skipped += 1;
				},
				Some(_) => self.skipped += 1,
			}
		};
		if !closed {
			return None;
		}
		node.closed = true;
		let Some(body) = proto.body else {
			let instance = Instance { serial, proto, body: Vec::new(), routes: Vec::new() };
			node.instance = Some(Box::new(instance));
			return Some(node);
		};
		self.reread += body.len();
		let args = std::mem::take(&mut node.fields);
		let lex = std::mem::replace(&mut self.lex, Lexer::new(body, false));
		let env =
			std::mem::replace(&mut self.env, Env { proto: Some(Rc::clone(&proto)), args, serial });
		let complete = std::mem::replace(&mut self.complete, true);
		let routes = std::mem::take(&mut self.routes);
		let home = self.home.take();
		let outer = match proto.home {
			Some(h) => Some(std::mem::replace(&mut self.protos, self.homes[h].to_vec())),
			None => None,
		};
		let protos = self.protos.len();
		self.defs.push(HashMap::default());
		let mut nodes = Vec::new();
		while let Some(tok) = self.lex.peek() {
			match tok {
				Tok::Word(_) => nodes.extend(self.statement()),
				Tok::Open | Tok::ListOpen => {
					self.lex.next();
					self.skip_balanced();
					self.skipped += 1;
				},
				_ => {
					self.lex.next();
					self.skipped += 1;
				},
			}
		}
		self.defs.pop();
		match outer {
			Some(outer) => self.protos = outer,
			None => self.protos.truncate(protos),
		}
		self.home = home;
		let body_routes = std::mem::replace(&mut self.routes, routes);
		self.complete = complete;
		let env = std::mem::replace(&mut self.env, env);
		node.fields = env.args;
		self.lex = lex;
		let instance = Instance { serial, proto, body: nodes, routes: body_routes };
		node.instance = Some(Box::new(instance));
		Some(node)
	}

	/// A statement at a node position (the next token is a word): a node,
	/// `DEF`, `USE`, or a directive.
	fn statement(&mut self) -> Option<Rc<Node<'a>>> {
		let Some(Tok::Word(word)) = self.lex.next() else {
			return None;
		};
		match word {
			b"DEF" => {
				let Some(Tok::Word(name)) = self.lex.peek() else {
					self.skipped += 1;
					return None;
				};
				self.lex.next();
				let Some(Tok::Word(kind)) = self.lex.next() else {
					self.skipped += 1;
					return None;
				};
				let mut node = self.construct(kind)?;
				if let Some(unique) = Rc::get_mut(&mut node) {
					unique.def = Some(name);
				}
				if let Some(scope) = self.defs.last_mut() {
					scope.insert(name, Rc::clone(&node));
				}
				Some(node)
			},
			b"USE" => {
				let Some(Tok::Word(name)) = self.lex.next() else {
					return None;
				};
				let node = self.defs.last().and_then(|scope| scope.get(name)).cloned();
				if node.is_none() {
					self.skipped += 1;
				}
				node
			},
			_ if self.directive(word) => None,
			kind => self.construct(kind),
		}
	}

	/// A node of type `kind` (just consumed): `{` and its body. A type that
	/// is not standard keeps no fields (counted).
	fn node(&mut self, kind: &'a [u8]) -> Option<Node<'a>> {
		match self.lex.peek() {
			Some(Tok::Open) => {
				self.lex.next();
			},
			None => return None,
			_ => {
				self.skipped += 1;
				return None;
			},
		}
		let mut node = Node::new(kind, self.next_order());
		if interface::standard(kind).is_none() || self.depth >= MAX_DEPTH {
			self.skipped += 1;
			node.closed = self.skip_balanced() || self.complete;
			return Some(node);
		}
		let script = kind == b"Script";
		self.depth += 1;
		loop {
			match self.lex.next() {
				None => {
					node.closed = self.ended();
					break;
				},
				Some(Tok::Close) => {
					node.closed = true;
					break;
				},
				Some(Tok::Word(word)) => {
					if self.directive(word) {
						continue;
					}
					if script && let Some(access) = Access::parse(word) {
						self.declaration(access, &mut node);
					} else if let Some(value) = self.field_value(word, &mut node.links) {
						node.fields.push((word, value));
					}
				},
				Some(Tok::Open | Tok::ListOpen) => {
					self.skip_balanced();
					self.skipped += 1;
				},
				Some(_) => self.skipped += 1,
			}
		}
		self.depth -= 1;
		Some(node)
	}

	/// A `Script` declaration (its access keyword consumed): type, name, and
	/// the value of a field (or its `IS`). An unknown type is skipped
	/// (counted).
	fn declaration(&mut self, access: Access, node: &mut Node<'a>) {
		let (Some(Tok::Word(ty)), Some(Tok::Word(name))) = (self.lex.next(), self.lex.next()) else {
			self.skipped += 1;
			return;
		};
		let value = if self.lex.peek() == Some(Tok::Word(b"IS")) {
			self.field_value(name, &mut node.links)
		} else if access.valued() {
			self.declared_value()
		} else {
			None
		};
		match FieldType::parse(ty) {
			Some(ty) => {
				if let Some(value) = &value {
					node.fields.push((name, value.clone()));
				}
				node.decls.push(Decl { access, ty, name, value });
			},
			None => self.skipped += 1,
		}
	}

	/// The value of field `field`: `IS name` (linked in `links`, the
	/// instance's value or the default copied; an event gives none) or a
	/// value; None when none follows or it was dropped (counted).
	fn field_value(&mut self, field: &'a [u8], links: &mut Vec<Link<'a>>) -> Option<Value<'a>> {
		if self.lex.peek() != Some(Tok::Word(b"IS")) {
			return self.value();
		}
		self.lex.next();
		let Some(Tok::Word(name)) = self.lex.next() else {
			self.skipped += 1;
			return None;
		};
		// An unknown name is skipped, and so is a copy over budget.
		let Some(size) = self.env.lookup(name).map(|value| value.map(Value::size)) else {
			self.skipped += 1;
			return None;
		};
		links.push(Link { field, interface: name, instance: self.env.serial });
		match size {
			None => None,
			Some(size) if !self.charge(size) => {
				self.skipped += 1;
				None
			},
			Some(_) => self.env.lookup(name).flatten().cloned(),
		}
	}

	/// A field value; None when none follows (nothing consumed) or it was
	/// dropped (malformed or over budget; counted).
	fn value(&mut self) -> Option<Value<'a>> {
		let value = match self.lex.peek()? {
			Tok::ListOpen => {
				self.lex.next();
				return self.list();
			},
			Tok::Num(_) => {
				let mut nums = Vec::new();
				let mut bad = false;
				while let Some(Tok::Num(t)) = self.lex.peek() {
					self.lex.next();
					match number(t) {
						Some(v) if !bad && self.charge(1) => nums.push(v),
						_ => bad = true,
					}
				}
				if bad {
					self.skipped += 1;
					return None;
				}
				let closed = self.complete || self.lex.peek().is_some();
				Value::Nums(nums, closed)
			},
			Tok::Str(_) => {
				let mut strs = Vec::new();
				let mut bad = false;
				while let Some(Tok::Str(s)) = self.lex.peek() {
					self.lex.next();
					if !bad && self.charge(string_cost(s.len())) {
						strs.push(string(s));
					} else {
						bad = true;
					}
				}
				if bad {
					self.skipped += 1;
					return None;
				}
				Value::Strs(strs)
			},
			Tok::Word(b"TRUE") => {
				self.lex.next();
				Value::Bool(true)
			},
			Tok::Word(b"FALSE") => {
				self.lex.next();
				Value::Bool(false)
			},
			Tok::Word(b"NULL") => {
				self.lex.next();
				Value::Node(None)
			},
			Tok::Word(b"DEF" | b"USE") => Value::Node(self.statement()),
			Tok::Word(_) if self.lex.peek_at(1) == Some(Tok::Open) => Value::Node(self.statement()),
			_ => {
				self.skipped += 1;
				return None;
			},
		};
		Some(value)
	}

	/// A `[ … ]` list (its `[` consumed): numbers, strings or nodes. A
	/// malformed number or string list over budget drops the whole list
	/// (counted); a node list over budget keeps the nodes before it.
	fn list(&mut self) -> Option<Value<'a>> {
		let mut nums = Vec::new();
		let mut strs = Vec::new();
		let mut nodes = Vec::new();
		// A number or string was malformed or over budget.
		let mut bad = false;
		// A node was over budget.
		let mut cut = false;
		let closed = loop {
			match self.lex.peek() {
				None => break self.ended(),
				Some(Tok::ListClose) => {
					self.lex.next();
					break true;
				},
				Some(Tok::Close) => {
					// The enclosing node ends: this list was never closed.
					self.skipped += 1;
					break true;
				},
				Some(Tok::Num(t)) => {
					self.lex.next();
					match number(t) {
						Some(v) if !bad && self.charge(1) => nums.push(v),
						_ => bad = true,
					}
				},
				Some(Tok::Str(s)) => {
					self.lex.next();
					if !bad && self.charge(string_cost(s.len())) {
						strs.push(string(s));
					} else {
						bad = true;
					}
				},
				Some(Tok::Word(b"TRUE" | b"FALSE" | b"NULL")) => {
					self.lex.next();
				},
				Some(Tok::Word(_)) => {
					if let Some(node) = self.statement() {
						if !cut && self.charge(1) {
							nodes.push(node);
						} else {
							cut = true;
						}
					}
				},
				Some(Tok::Open | Tok::ListOpen) => {
					self.lex.next();
					self.skip_balanced();
					self.skipped += 1;
				},
			}
		};
		if cut {
			self.skipped += 1;
		}
		if !nodes.is_empty() {
			Some(Value::Nodes(nodes))
		} else if bad {
			self.skipped += 1;
			None
		} else if !strs.is_empty() {
			Some(Value::Strs(strs))
		} else {
			Some(Value::Nums(nums, closed))
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::{Arc, LazyLock};

	use super::*;

	/// No external files.
	static NONE: LazyLock<Files> = LazyLock::new(Files::default);

	fn tokens(text: &str, input: Input) -> Vec<Tok<'_>> {
		let mut lex = Lexer::new(text.as_bytes(), input == Input::Partial);
		std::iter::from_fn(|| lex.next()).collect()
	}

	fn parse(text: &[u8], input: Input) -> Parsed<'_> {
		super::parse(text, input, &NONE)
	}

	/// The node an instance draws as.
	fn first<'n>(node: &'n Node<'n>) -> &'n Node<'n> {
		node.instance.as_ref().map_or(node, |i| &i.body[0])
	}

	#[test]
	fn lexes_comments_commas_strings() {
		let toks = tokens("#VRML V2.0 utf8\nA{x 1,2 # c\n\"a\\\"}\" [-0x1F]}", Input::Complete);
		assert_eq!(toks, [
			Tok::Word(b"A"),
			Tok::Open,
			Tok::Word(b"x"),
			Tok::Num(b"1"),
			Tok::Num(b"2"),
			Tok::Str(b"a\\\"}"),
			Tok::ListOpen,
			Tok::Num(b"-0x1F"),
			Tok::ListClose,
			Tok::Close,
		]);
		assert_eq!(string(b"a\\\"}\\\\"), "a\"}\\");
		assert_eq!(number(b"-0x1F"), Some(-31.0));
		assert_eq!(number(b"1.5e2"), Some(150.0));
		assert_eq!(number(b".5"), Some(0.5));
		assert_eq!(number(b"1e999"), None);
		assert_eq!(number(b"-"), None);
	}

	#[test]
	fn partial_drops_a_cut_token() {
		assert_eq!(tokens("x 12", Input::Partial), [Tok::Word(b"x")]);
		assert_eq!(tokens("x 12 ", Input::Partial), [Tok::Word(b"x"), Tok::Num(b"12")]);
		assert_eq!(tokens("x 12]", Input::Partial), [
			Tok::Word(b"x"),
			Tok::Num(b"12"),
			Tok::ListClose
		]);
		assert_eq!(tokens("x \"ab", Input::Partial), [Tok::Word(b"x")]);
		assert_eq!(tokens("x 12", Input::Complete), [Tok::Word(b"x"), Tok::Num(b"12")]);

		let parsed = parse(b"Coordinate { point [ 1 2 3 4 5 6 7", Input::Partial);
		let (nums, closed) = parsed.roots[0].nums(b"point");
		assert_eq!(nums, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
		assert!(!closed);
		assert!(!parsed.roots[0].closed);
		assert_eq!(parsed.skipped, 0);
	}

	#[test]
	fn def_use_proto_and_unknown_nodes() {
		let text = br#"
			PROTO Thing [ field SFNode n Group { children [] } ] { Group { } }
			EXTERNPROTO Far [ field SFVec3f v ] [ "a.wrl#Far" "b.wrl" ]
			DEF M Material { diffuseColor 1 0 0 }
			Thing { n NULL }
			Viewpoint { description "a } brace" }
			Inline { url "x.wrl" }
			Shape { appearance Appearance { material USE M } geometry USE Missing }
			Frob { a 1 }
		"#;
		let parsed = parse(text, Input::Complete);
		let kinds: Vec<&[u8]> = parsed.roots.iter().map(|n| n.kind).collect();
		assert_eq!(kinds, [&b"Material"[..], b"Thing", b"Viewpoint", b"Inline", b"Shape", b"Frob"]);
		assert_eq!(first(&parsed.roots[1]).kind, b"Group", "the instance draws as its body");
		// USE Missing, the unknown Frob.
		assert_eq!(parsed.skipped, 2);
		assert_eq!(parsed.requires, ["a.wrl"], "the first url waits; b.wrl is not asked");
		let shape = &parsed.roots[4];
		let material = shape
			.child(b"appearance")
			.unwrap()
			.child(b"material")
			.unwrap();
		assert!(std::ptr::eq(material, &*parsed.roots[0]));
		assert_eq!(material.def, Some(&b"M"[..]));
		assert_eq!(material.floats(b"diffuseColor", [0.0; 3]), [1.0, 0.0, 0.0]);
		let order: Vec<u32> = parsed.roots.iter().map(|n| n.order).collect();
		assert!(order.is_sorted(), "{order:?}");
	}

	#[test]
	fn routes_resolve_in_their_scope() {
		let parsed = parse(
			b"DEF T TimeSensor { }
			DEF X Transform { }
			Group { children [ ROUTE T.fraction_changed TO X.set_scale ] }
			PROTO P [ eventIn SFFloat go ] {
				DEF S ScalarInterpolator { set_fraction IS go }
				DEF X Transform { }
				ROUTE S.value_changed TO X.set_rotation
				ROUTE T.isActive TO X.set_scale
			}
			DEF I P { }
			ROUTE T.fraction_changed TO I.go
			ROUTE T.fraction_changed TO Nowhere.go
			ROUTE T.fraction_changed X.go",
			Input::Complete,
		);
		let names: Vec<[&[u8]; 4]> = parsed
			.routes
			.iter()
			.map(|r| [r.from.def.unwrap(), r.out, r.to.def.unwrap(), r.into])
			.collect();
		assert_eq!(names, [[&b"T"[..], b"fraction_changed", b"X", b"set_scale"], [
			b"T",
			b"fraction_changed",
			b"I",
			b"go"
		],]);
		let instance = parsed.roots[3].instance.as_ref().unwrap();
		let [route] = &instance.routes[..] else {
			panic!("{:?}", instance.routes)
		};
		assert!(std::ptr::eq(&*route.from, &*instance.body[0]));
		assert!(std::ptr::eq(&*route.to, &*instance.body[1]), "the body's own X");
		assert_eq!(instance.body[0].links, [Link {
			field:     b"set_fraction",
			interface: b"go",
			instance:  instance.serial,
		}]);
		// T inside the body, Nowhere, and the route without TO.
		assert_eq!(parsed.skipped, 3);
	}

	#[test]
	fn complete_tolerates_missing_closers() {
		let parsed = parse(b"Group { children [ Shape { geometry Box { size 1 2 3", Input::Complete);
		let group = &parsed.roots[0];
		assert!(group.closed);
		let shape = group.child(b"children").unwrap();
		assert!(shape.child(b"geometry").unwrap().closed);
		// Box, Shape, children list, Group.
		assert_eq!(parsed.skipped, 4);
	}

	#[test]
	fn deep_nesting_is_cut_off() {
		let text = "Group { children ".repeat(1000);
		let parsed = parse(text.as_bytes(), Input::Partial);
		assert_eq!(parsed.roots.len(), 1);
	}

	#[test]
	fn comments_end_at_carriage_returns() {
		let toks = tokens("#VRML V2.0 utf8\rA { # c\rx 1 # d\r\n}", Input::Complete);
		assert_eq!(toks, [Tok::Word(b"A"), Tok::Open, Tok::Word(b"x"), Tok::Num(b"1"), Tok::Close]);
	}

	#[test]
	fn x3d_statements_are_skipped_silently() {
		let parsed = parse(
			b"#X3D V3.3 utf8\nPROFILE Immersive\nCOMPONENT Geometry2D:1\nCOMPONENT NURBS : 2\n\
			  COMPONENT H: 1\nMETA \"generator\" \"x\"\nUNIT length metre 1\n\
			  PROTO P [ initializeOnly SFFloat r 2 inputOnly SFFloat set_r ] { Sphere { radius IS r } }\n\
			  Group { } P { }",
			Input::Complete,
		);
		let kinds: Vec<&[u8]> = parsed.roots.iter().map(|n| n.kind).collect();
		assert_eq!(kinds, [&b"Group"[..], b"P"]);
		assert_eq!(first(&parsed.roots[1]).float(b"radius", 0.0), 2.0);
		let decls = &parsed.roots[1].instance.as_ref().unwrap().proto.decls;
		let access: Vec<Access> = decls.iter().map(|d| d.access).collect();
		assert_eq!(access, [Access::Field, Access::EventIn]);
		assert_eq!(parsed.skipped, 0);
	}

	#[test]
	fn nested_instance_arguments_hit_the_depth_limit() {
		let n = 50_000;
		for (proto, open, close) in [
			(
				"PROTO P [ field SFNode child NULL ] { Group { children IS child } }",
				"P { child ",
				" }",
			),
			("PROTO P [ field MFNode kids [] ] { Group { children IS kids } }", "P { kids [ ", " ] }"),
		] {
			let text = format!("{proto}\n{}NULL{}", open.repeat(n), close.repeat(n));
			for input in [Input::Complete, Input::Partial] {
				let parsed = parse(text.as_bytes(), input);
				assert!(parsed.skipped > 0, "{open}");
				assert!(parsed.roots.len() <= 1);
			}
			let cut = &text[..text.len() / 2];
			assert!(parse(cut.as_bytes(), Input::Partial).roots.is_empty());
		}
	}

	#[test]
	fn values_past_the_budget_are_dropped() {
		let parsed = parse_limited(
			b"Coordinate { point [1 2 3 4 5 6 7 8 9] } Coordinate { point [1 2 3] }",
			Input::Complete,
			&NONE,
			10,
		);
		assert_eq!(parsed.roots[0].nums(b"point").0.len(), 9);
		assert!(!parsed.roots[1].has(b"point"));
		assert_eq!(parsed.skipped, 1);

		// Node lists keep the nodes before the limit.
		let parsed = parse_limited(
			b"Group { children [ Group {} Group {} Group {} ] }",
			Input::Complete,
			&NONE,
			2,
		);
		assert_eq!(parsed.roots[0].children(b"children").len(), 2);
		assert_eq!(parsed.skipped, 1);

		// Values `IS` copies count.
		let parsed = parse_limited(
			b"PROTO P [ field MFFloat v [1 2 3 4] ] { Coordinate { point IS v } } P { } P { } P { }",
			Input::Complete,
			&NONE,
			10,
		);
		let points: Vec<usize> = parsed
			.roots
			.iter()
			.map(|n| first(n).nums(b"point").0.len())
			.collect();
		assert_eq!(points, [4, 0, 0]);
		assert_eq!(parsed.skipped, 2);
	}

	#[test]
	fn a_malformed_number_drops_its_field() {
		let parsed = parse(
			b"Coordinate { point [0 0 0, 1.2.3 1 1, 2 2 2] }\nTransform { translation 1 1e999 2 \
			  scale 2 2 2 }",
			Input::Complete,
		);
		assert!(!parsed.roots[0].has(b"point"), "no tuple shifts");
		assert!(!parsed.roots[1].has(b"translation"));
		assert_eq!(parsed.roots[1].floats(b"scale", [0.0; 3]), [2.0; 3]);
		assert_eq!(parsed.skipped, 2);
	}

	#[test]
	fn def_use_scopes_stop_at_prototypes() {
		let parsed = parse(
			b"DEF N Box { size 1 1 1 }
			PROTO P [ field SFNode n DEF N Sphere { } ] { Group { children IS n } }
			PROTO Q [ ] { Group { children USE N } }
			Shape { geometry USE N }
			P { } Q { }",
			Input::Complete,
		);
		let shape = &parsed.roots[1];
		let geometry = shape.child(b"geometry").map(|g| g.kind);
		assert_eq!(geometry, Some(&b"Box"[..]), "the interface's N does not replace the outer");
		let p: Vec<&[u8]> = first(&parsed.roots[2])
			.children(b"children")
			.iter()
			.map(|n| n.kind)
			.collect();
		assert_eq!(p, [&b"Sphere"[..]]);
		assert!(
			first(&parsed.roots[3]).children(b"children").is_empty(),
			"a body cannot USE outer N"
		);
		// USE N in Q's body.
		assert_eq!(parsed.skipped, 1);
	}

	#[test]
	fn proto_bodies_keep_every_node_and_link_events() {
		let parsed = parse(
			b"PROTO Lamp [ exposedField SFColor tint 1 1 0 eventIn SFBool set_on
				eventOut SFTime touched ] {
				Group { children [
					DEF L PointLight { color IS tint on IS set_on }
					DEF S TouchSensor { touchTime IS touched }
				] }
				Script { eventIn SFBool flip IS set_on field SFFloat k 2 eventOut SFInt32 n }
			}
			Lamp { tint 0 0 1 }",
			Input::Complete,
		);
		assert_eq!(parsed.skipped, 0);
		let lamp = &parsed.roots[0];
		let instance = lamp.instance.as_ref().unwrap();
		let kinds: Vec<&[u8]> = instance.body.iter().map(|n| n.kind).collect();
		assert_eq!(kinds, [&b"Group"[..], b"Script"]);
		let children = instance.body[0].children(b"children");
		let light = &children[0];
		assert_eq!(light.floats(b"color", [0.0; 3]), [0.0, 0.0, 1.0], "the given value");
		let links: Vec<(&[u8], &[u8])> = light.links.iter().map(|l| (l.field, l.interface)).collect();
		assert_eq!(links, [(&b"color"[..], &b"tint"[..]), (b"on", b"set_on")]);
		assert!(!light.has(b"on"), "an event gives no value");
		assert_eq!(children[1].links[0].interface, b"touched");
		let script = &instance.body[1];
		let decls: Vec<(Access, FieldType, &[u8])> = script
			.decls
			.iter()
			.map(|d| (d.access, d.ty, d.name))
			.collect();
		assert_eq!(decls, [
			(Access::EventIn, FieldType::SfBool, &b"flip"[..]),
			(Access::Field, FieldType::SfFloat, b"k"),
			(Access::EventOut, FieldType::SfInt32, b"n"),
		]);
		assert_eq!(script.float(b"k", 0.0), 2.0);
		assert_eq!(script.links[0].field, b"flip");
	}

	#[test]
	fn externprotos_load_from_files() {
		let mut files = Files::default();
		files.insert(
			"lib/shapes.wrl",
			Arc::from(
				&b"#VRML V2.0 utf8
				EXTERNPROTO Deep [ ] \"deeper.wrl\"
				Shape { geometry Box { } }
				PROTO Ball [ field SFFloat r 1 ] { Sphere { radius IS r } }
				PROTO Cube [ field SFVec3f s 2 2 2 ] { Box { size IS s } }"[..],
			),
		);
		files.mark_absent("gone.wrl");
		let parsed = super::parse(
			b"EXTERNPROTO A [ field SFFloat r ] [ \"http://x.org/a.wrl\" \"lib/shapes.wrl\" ]
			EXTERNPROTO B [ field SFVec3f s ] [ \"gone.wrl\" \"lib/shapes.wrl#Cube\" ]
			EXTERNPROTO C [ field SFVec3f s ] [ \"later.wrl#C\" \"lib/shapes.wrl#Cube\" ]
			A { r 3 } B { } C { s 1 2 3 }",
			Input::Complete,
			&files,
		);
		let drawn: Vec<Option<&[u8]>> = parsed
			.roots
			.iter()
			.map(|n| n.instance.as_ref().unwrap().body.first().map(|b| b.kind))
			.collect();
		assert_eq!(drawn, [Some(&b"Sphere"[..]), Some(b"Box"), None]);
		assert_eq!(first(&parsed.roots[0]).float(b"radius", 0.0), 3.0);
		assert_eq!(first(&parsed.roots[1]).floats(b"size", [0.0; 3]), [2.0; 3], "its default");
		assert_eq!(parsed.roots[2].floats(b"s", [0.0; 3]), [1.0, 2.0, 3.0], "given, not drawn");
		assert_eq!(parsed.requires, ["lib/deeper.wrl", "later.wrl"]);
		assert_eq!(parsed.skipped, 0);
	}
}
