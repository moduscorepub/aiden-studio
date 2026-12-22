//! justfiles: recipes with their parameters, dependencies, attributes and
//! doc comments; variables, settings, aliases and imports.
//!
//! [`Justfile::parse`] reads the `just` language line by line and never
//! gives up: a line it cannot read goes to [`Justfile::errors`] (with its
//! indented continuation) and the next one is read as usual. Expressions
//! (variable values, parameter defaults, dependency arguments, setting
//! values) are kept as written; [`unquote`] reads a string literal's value.

use std::ops::Range;

#[cfg(test)]
mod tests;

/// A justfile's parts, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Justfile {
	/// Its recipes.
	pub recipes:   Vec<Recipe>,
	/// What it could not read: where and why.
	pub errors:    Vec<(Range<usize>, String)>,
	/// Its `set` settings.
	pub settings:  Vec<Setting>,
	/// Its `alias` lines.
	pub aliases:   Vec<Alias>,
	/// Its variables (`x := …`, `export x := …`).
	pub variables: Vec<Variable>,
	/// Its `import` and `mod` statements.
	pub imports:   Vec<Import>,
}

/// A recipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipe {
	/// Its name.
	pub name:       String,
	/// Its bytes: attributes and doc comment through the last body line.
	pub span:       Range<usize>,
	/// Its name's bytes.
	pub name_span:  Range<usize>,
	/// Its doc: `[doc('…')]`, else the comment line directly above it.
	pub doc:        Option<String>,
	/// Its attributes, in order.
	pub attributes: Vec<Attribute>,
	/// `@name`: its lines are not echoed.
	pub quiet:      bool,
	/// Its parameters.
	pub params:     Vec<Param>,
	/// What runs before it.
	pub deps:       Vec<Dep>,
	/// What runs after it (`&& dep`).
	pub after:      Vec<Dep>,
	/// Its body lines, without their indentation.
	pub body:       Vec<String>,
	/// Its body's bytes (first through last indented line).
	pub body_span:  Option<Range<usize>>,
	/// The aliases naming it.
	pub aliases:    Vec<String>,
}

/// A recipe attribute: `[name]`, `[name('arg', …)]` or `[name: 'arg']`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
	/// Its name.
	pub name: String,
	/// Its arguments (string values, unquoted; other text as written).
	pub args: Vec<String>,
}

/// A recipe parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
	/// Its name.
	pub name:     String,
	/// Its default as written (`'x'`, `VAR`, `(a + b)`).
	pub default:  Option<String>,
	/// `+name` (one or more) or `*name` (any number).
	pub variadic: Option<Variadic>,
	/// `$name`: exported to the recipe's environment.
	pub export:   bool,
}

/// How many values a variadic parameter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variadic {
	/// `+`: one or more.
	Plus,
	/// `*`: zero or more.
	Star,
}

/// A dependency: `dep` or `(dep arg …)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dep {
	/// The recipe it runs.
	pub name: String,
	/// Its arguments, as written.
	pub args: Vec<String>,
}

/// A `set` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
	/// The setting (`shell`, `dotenv-load`).
	pub name:  String,
	/// Its value as written (`None`: a bare boolean, on).
	pub value: Option<String>,
	/// Its line.
	pub span:  Range<usize>,
}

/// An `alias name := target` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
	/// The alias.
	pub name:   String,
	/// The recipe it names.
	pub target: String,
	/// Its line.
	pub span:   Range<usize>,
}

/// A variable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
	/// Its name.
	pub name:      String,
	/// Its value as written.
	pub value:     String,
	/// `export x := …`.
	pub export:    bool,
	/// Its statement's bytes.
	pub span:      Range<usize>,
	/// Its name's bytes.
	pub name_span: Range<usize>,
}

/// An `import` or `mod` statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
	/// `None` for `import`, the module's name for `mod`.
	pub module:   Option<String>,
	/// The path given (unquoted), if any.
	pub path:     Option<String>,
	/// `import?` / `mod?`: a missing file is fine.
	pub optional: bool,
	/// Its doc comment.
	pub doc:      Option<String>,
	/// Its statement's bytes.
	pub span:     Range<usize>,
}

/// The operating-system attributes.
const OS: [&str; 6] = ["linux", "macos", "windows", "unix", "openbsd", "freebsd"];

impl Justfile {
	/// Reads justfile `text`.
	pub fn parse(text: &str) -> Self {
		let mut p = Parser { text, file: Self::default(), comments: Vec::new(), attrs: Vec::new() };
		p.run();
		let mut file = p.file;
		for alias in &file.aliases {
			if let Some(r) = file.recipes.iter_mut().find(|r| r.name == alias.target) {
				r.aliases.push(alias.name.clone());
			}
		}
		file
	}

	/// The recipe named `name` (or by an alias of it).
	pub fn recipe(&self, name: &str) -> Option<&Recipe> {
		self.recipes.iter().find(|r| r.name == name).or_else(|| {
			let alias = self.aliases.iter().find(|a| a.name == name)?;
			self.recipes.iter().find(|r| r.name == alias.target)
		})
	}

	/// Setting `name`'s value as written (`Some(None)`: set bare).
	pub fn setting(&self, name: &str) -> Option<Option<&str>> {
		self
			.settings
			.iter()
			.rev()
			.find(|s| s.name == name)
			.map(|s| s.value.as_deref())
	}
}

impl Recipe {
	/// Its attribute `name`.
	pub fn attr(&self, name: &str) -> Option<&Attribute> {
		self.attributes.iter().find(|a| a.name == name)
	}

	/// Whether `just --list` hides it (`_name` or `[private]`).
	pub fn private(&self) -> bool {
		self.name.starts_with('_') || self.attr("private").is_some()
	}

	/// Its `[group]`s, in order.
	pub fn groups(&self) -> Vec<&str> {
		self
			.attributes
			.iter()
			.filter(|a| a.name == "group")
			.filter_map(|a| a.args.first().map(String::as_str))
			.collect()
	}

	/// `[confirm]`: `Some(None)` asks the default question, `Some(Some(q))`
	/// asks `q`.
	pub fn confirm(&self) -> Option<Option<&str>> {
		self
			.attr("confirm")
			.map(|a| a.args.first().map(String::as_str))
	}

	/// The systems it is limited to (`[linux]`, `[macos]`, …).
	pub fn os(&self) -> Vec<&str> {
		self
			.attributes
			.iter()
			.map(|a| a.name.as_str())
			.filter(|n| OS.contains(n))
			.collect()
	}

	/// Whether its body is a script (`#!` first line or `[script]`).
	pub fn shebang(&self) -> bool {
		self.attr("script").is_some() || self.body.first().is_some_and(|l| l.starts_with("#!"))
	}

	/// Whether it can't run without arguments.
	pub fn needs_args(&self) -> bool {
		self.params.iter().any(Param::required)
	}

	/// The body's first meaningful line, continuations joined: for a script
	/// the first line after the shebang that isn't a comment or `set -…`;
	/// for lines, without their `@`/`-` prefixes.
	pub fn preview(&self) -> Option<String> {
		let script = self.shebang();
		let mut lines = self.body.iter().map(|l| l.trim());
		if self.body.first().is_some_and(|l| l.starts_with("#!")) {
			lines.next();
		}
		let mut out = String::new();
		for line in lines {
			if out.is_empty() {
				if line.is_empty() || (script && (line.starts_with('#') || line.starts_with("set -"))) {
					continue;
				}
				let line = if script {
					line
				} else {
					line.trim_start_matches(['@', '-']).trim_start()
				};
				out.push_str(line);
			} else {
				out.push(' ');
				out.push_str(line);
			}
			if out.ends_with('\\') {
				out.pop();
				let trimmed = out.trim_end().len();
				out.truncate(trimmed);
			} else {
				break;
			}
		}
		(!out.is_empty()).then_some(out)
	}
}

impl Param {
	/// Whether a run must give it a value (no default, not `*`).
	pub fn required(&self) -> bool {
		self.default.is_none() && self.variadic != Some(Variadic::Star)
	}

	/// Its default's value when it is a string literal.
	pub fn default_value(&self) -> Option<String> {
		self.default.as_deref().and_then(unquote)
	}

	/// How the header writes it: `name`, `name='x'`, `+files`, `$v`.
	pub fn label(&self) -> String {
		let mut out = String::new();
		if self.export {
			out.push('$');
		}
		match self.variadic {
			Some(Variadic::Plus) => out.push('+'),
			Some(Variadic::Star) => out.push('*'),
			None => {},
		}
		out.push_str(&self.name);
		if let Some(d) = &self.default {
			out.push('=');
			out.push_str(d);
		}
		out
	}
}

impl Setting {
	/// What a chip shows: the name for a boolean on, `name value` (the
	/// first word of a list) otherwise; `None` for a boolean off.
	pub fn label(&self) -> Option<String> {
		let Some(value) = self.value.as_deref() else {
			return Some(self.name.clone());
		};
		match value {
			"true" => Some(self.name.clone()),
			"false" => None,
			_ => {
				let shown = if let Some(inner) = value.strip_prefix('[') {
					let first = inner
						.split(',')
						.next()
						.unwrap_or("")
						.trim()
						.trim_end_matches(']')
						.trim();
					unquote(first).unwrap_or_else(|| first.to_owned())
				} else {
					unquote(value).unwrap_or_else(|| value.to_owned())
				};
				Some(format!("{} {shown}", self.name))
			},
		}
	}
}

/// The value of string literal `s` (`'raw'`, `"escaped"`, triple-quoted
/// forms); `None` when `s` is not one string literal.
pub fn unquote(s: &str) -> Option<String> {
	let s = s.trim();
	for q in ["'''", "\"\"\"", "'", "\""] {
		if s.len() >= 2 * q.len()
			&& let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q))
		{
			if inner.contains(q) && q.len() == 1 && (q == "'" || has_unescaped(inner, '"')) {
				return None;
			}
			return Some(if q.starts_with('"') {
				unescape(inner)
			} else {
				inner.to_owned()
			});
		}
	}
	None
}

/// Whether `s` holds `c` not preceded by a backslash.
fn has_unescaped(s: &str, c: char) -> bool {
	let mut escaped = false;
	for ch in s.chars() {
		if escaped {
			escaped = false;
		} else if ch == '\\' {
			escaped = true;
		} else if ch == c {
			return true;
		}
	}
	false
}

/// Reads a double-quoted string's escapes.
fn unescape(s: &str) -> String {
	let mut out = String::with_capacity(s.len());
	let mut chars = s.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			out.push(c);
			continue;
		}
		match chars.next() {
			Some('n') => out.push('\n'),
			Some('t') => out.push('\t'),
			Some('r') => out.push('\r'),
			Some('\n') => {},
			Some('u') => {
				let rest = chars.as_str();
				let parsed = rest
					.strip_prefix('{')
					.and_then(|r| r.split_once('}'))
					.and_then(|(hex, _)| {
						u32::from_str_radix(hex, 16)
							.ok()
							.and_then(char::from_u32)
							.map(|c| (c, hex.len()))
					});
				if let Some((c, n)) = parsed {
					out.push(c);
					chars = rest[n + 2..].chars();
				} else {
					out.push_str("\\u");
				}
			},
			Some(c) => out.push(c),
			None => out.push('\\'),
		}
	}
	out
}

/// The command line that runs `recipe` with `args` (`just test 'a b'`),
/// each argument shell-quoted when it needs it.
pub fn command(recipe: &str, args: &[String]) -> String {
	let mut out = String::from("just ");
	out.push_str(&quote(recipe));
	for a in args {
		out.push(' ');
		out.push_str(&quote(a));
	}
	out
}

/// [`command`] for the justfile named `file` in the folder it runs in:
/// files `just` doesn't find by itself (`tasks.just`) are named with `-f`.
pub fn command_in(file: &str, recipe: &str, args: &[String]) -> String {
	let lower = file.to_ascii_lowercase();
	if lower == "justfile" || lower == ".justfile" {
		return command(recipe, args);
	}
	let rest = command(recipe, args);
	format!("just -f {} {}", quote(file), &rest["just ".len()..])
}

/// `s` as one shell word: as is when it only holds characters no shell
/// reads specially, else single-quoted.
pub fn quote(s: &str) -> String {
	let plain = |c: char| c.is_ascii_alphanumeric() || "_-./=:,+@%^".contains(c);
	if !s.is_empty() && s.chars().all(plain) {
		return s.to_owned();
	}
	let mut out = String::with_capacity(s.len() + 2);
	out.push('\'');
	for c in s.chars() {
		if c == '\'' {
			out.push_str("'\\''");
		} else {
			out.push(c);
		}
	}
	out.push('\'');
	out
}

/// A token of a statement or header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tok {
	/// A name: `[A-Za-z_][A-Za-z0-9_-]*`.
	Ident,
	/// A string literal.
	Str,
	/// A backtick command.
	Tick,
	/// `( … )` or `[ … ]`, nested.
	Group,
	/// Punctuation (`:=`, `&&`, `:`, `=`, `@`, `$`, `+`, `*`, `,`, `?`, `/`…).
	Sym,
}

/// A token and its bytes.
#[derive(Clone, Debug)]
struct Token {
	tok:   Tok,
	range: Range<usize>,
}

/// Where a logical line ends.
struct Logical {
	/// The end of its content (before a comment and trailing blanks).
	end:   usize,
	/// Where the next line starts.
	next:  usize,
	/// Why it could not be read to its end (an unclosed string).
	error: Option<String>,
}

/// The parse in progress.
struct Parser<'a> {
	text:     &'a str,
	file:     Justfile,
	/// Comment lines directly above the next item: (line start, text).
	comments: Vec<(usize, String)>,
	/// Attributes waiting for their item: (line start, attribute).
	attrs:    Vec<(usize, Attribute)>,
}

/// Whether `c` starts a name.
const fn ident_start(c: u8) -> bool {
	c.is_ascii_alphabetic() || c == b'_'
}

/// Whether `c` continues a name.
const fn ident_char(c: u8) -> bool {
	c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

impl Parser<'_> {
	/// The line at `pos`: its end (before `\r\n`) and the next line's start.
	fn line(&self, pos: usize) -> (usize, usize) {
		let bytes = self.text.as_bytes();
		let nl = self.text[pos..].find('\n').map_or(bytes.len(), |i| pos + i);
		let end = if nl > pos && bytes[nl - 1] == b'\r' {
			nl - 1
		} else {
			nl
		};
		(end, (nl + 1).min(bytes.len()).max(nl))
	}

	/// Reads the logical line at `pos`: through strings and brackets that
	/// run on over line breaks, up to a comment or the line's end.
	fn logical(&self, pos: usize) -> Logical {
		let b = self.text.as_bytes();
		let mut i = pos;
		let mut depth = 0usize;
		let mut end = pos;
		let mut error = None;
		while i < b.len() {
			match b[i] {
				b'\n' if depth == 0 => break,
				b'\n' => {
					// Brackets run on over indented lines and lines that
					// close them; anything else is the next item.
					let rest = &b[i + 1..];
					if !matches!(
						rest.first(),
						Some(b' ' | b'\t' | b')' | b']' | b'}' | b'\n' | b'\r') | None
					) {
						error = Some(String::from("unclosed bracket"));
						break;
					}
				},
				b'#' => {
					// A comment through the line's end.
					while i < b.len() && b[i] != b'\n' {
						i += 1;
					}
					continue;
				},
				q @ (b'\'' | b'"' | b'`') => {
					let triple = b.len() >= i + 3 && b[i + 1] == q && b[i + 2] == q;
					let open = if triple { 3 } else { 1 };
					let Some(after) = close_quote(b, i + open, q, triple) else {
						error = Some(String::from("unclosed string"));
						let (line_end, _) = self.line(i);
						end = line_end;
						i = line_end;
						break;
					};
					i = after;
					end = i;
					continue;
				},
				b'(' | b'[' | b'{' => depth += 1,
				b')' | b']' | b'}' => depth = depth.saturating_sub(1),
				_ => {},
			}
			if !b[i].is_ascii_whitespace() {
				end = i + 1;
			}
			i += 1;
		}
		let (_, next) = self.line(i.min(b.len()));
		let next = if i >= b.len() { b.len() } else { next };
		Logical { end, next, error }
	}

	/// Splits `range` into tokens; `Err` at bytes it can't read.
	fn tokens(&self, range: Range<usize>) -> Result<Vec<Token>, Range<usize>> {
		let b = self.text.as_bytes();
		let mut out = Vec::new();
		let mut i = range.start;
		while i < range.end {
			let c = b[i];
			let start = i;
			let tok = match c {
				c if c.is_ascii_whitespace() => {
					i += 1;
					continue;
				},
				b'#' => {
					while i < range.end && b[i] != b'\n' {
						i += 1;
					}
					continue;
				},
				c if ident_start(c) => {
					while i < range.end && ident_char(b[i]) {
						i += 1;
					}
					Tok::Ident
				},
				q @ (b'\'' | b'"' | b'`') => {
					let triple = range.end >= i + 3 && b[i + 1] == q && b[i + 2] == q;
					let open = if triple { 3 } else { 1 };
					i = close_quote(b, i + open, q, triple)
						.filter(|&e| e <= range.end)
						.ok_or(start..range.end)?;
					if q == b'`' { Tok::Tick } else { Tok::Str }
				},
				b'(' | b'[' => {
					i = close_group(b, i, range.end).ok_or(start..range.end)?;
					Tok::Group
				},
				_ => {
					let two = &b[i..range.end.min(i + 2)];
					i += if matches!(two, b":=" | b"&&" | b"==" | b"!=" | b"=~" | b"||") {
						2
					} else {
						1
					};
					if !self.text.is_char_boundary(i) {
						return Err(start..range.end);
					}
					Tok::Sym
				},
			};
			out.push(Token { tok, range: start..i });
		}
		Ok(out)
	}

	/// A token's text.
	fn s(&self, t: &Token) -> &str {
		&self.text[t.range.clone()]
	}

	/// Whether token `t` is symbol `sym`.
	fn is(&self, t: Option<&Token>, sym: &str) -> bool {
		t.is_some_and(|t| t.tok == Tok::Sym && self.s(t) == sym)
	}

	/// Reads the whole text.
	fn run(&mut self) {
		let b = self.text.as_bytes();
		let mut pos = 0;
		while pos < b.len() {
			let (end, next) = self.line(pos);
			let line = &self.text[pos..end];
			let trimmed = line.trim();
			if trimmed.is_empty() {
				self.comments.clear();
				pos = next;
				continue;
			}
			if line.starts_with([' ', '\t']) {
				// Indented text with no recipe above it.
				let block = self.indented(pos);
				self.error(pos..block.0, "indented text outside a recipe");
				self.comments.clear();
				pos = block.1;
				continue;
			}
			if let Some(comment) = trimmed.strip_prefix('#') {
				let comment = comment.strip_prefix(' ').unwrap_or(comment);
				self.comments.push((pos, comment.trim_end().to_owned()));
				pos = next;
				continue;
			}
			if trimmed.starts_with('[') {
				pos = self.attributes(pos);
				continue;
			}
			pos = self.statement(pos);
		}
		if let Some((at, _)) = self.attrs.first() {
			let (end, _) = self.line(*at);
			self.error(*at..end, "attribute with nothing under it");
		}
	}

	/// Records an error.
	fn error(&mut self, range: Range<usize>, why: &str) {
		self.file.errors.push((range, why.to_owned()));
	}

	/// The indented block at `pos`: the end of its last indented line and
	/// where the next unindented line starts. Blank lines inside belong to
	/// it; blank lines at its end don't.
	fn indented(&self, mut pos: usize) -> (usize, usize) {
		let b = self.text.as_bytes();
		let mut last = (pos, pos);
		while pos < b.len() {
			let (end, next) = self.line(pos);
			let line = &self.text[pos..end];
			if line.trim().is_empty() {
				pos = next;
				continue;
			}
			if !line.starts_with([' ', '\t']) {
				break;
			}
			last = (end, next);
			pos = next;
		}
		last
	}

	/// Reads attribute lines at `pos` (`[a, b('x')] [c]`); a header after
	/// them on the same line is read as usual. Returns where to go on.
	fn attributes(&mut self, pos: usize) -> usize {
		let logical = self.logical(pos);
		let toks = match self.tokens(pos..logical.end) {
			Ok(t) => t,
			Err(bad) => {
				self.error(bad, "unreadable attribute");
				return logical.next;
			},
		};
		let mut i = 0;
		while i < toks.len() && toks[i].tok == Tok::Group && self.s(&toks[i]).starts_with('[') {
			let g = toks[i].range.clone();
			let inner = g.start + 1..g.end - 1;
			match self.attribute_list(inner) {
				Some(list) => self.attrs.extend(list.into_iter().map(|a| (pos, a))),
				None => self.error(g, "unreadable attribute"),
			}
			i += 1;
		}
		if i < toks.len() {
			// A recipe on the attributes' line.
			let start = toks[i].range.start;
			return self.statement(start);
		}
		logical.next
	}

	/// Reads `a, b('x', 'y'), c: 'z'`.
	fn attribute_list(&self, range: Range<usize>) -> Option<Vec<Attribute>> {
		let toks = self.tokens(range).ok()?;
		let mut out = Vec::new();
		let mut i = 0;
		while i < toks.len() {
			if toks[i].tok != Tok::Ident {
				return None;
			}
			let name = self.s(&toks[i]).to_owned();
			i += 1;
			let mut args = Vec::new();
			if toks
				.get(i)
				.is_some_and(|t| t.tok == Tok::Group && self.s(t).starts_with('('))
			{
				let g = toks[i].range.clone();
				let inner = self.tokens(g.start + 1..g.end - 1).ok()?;
				for t in inner
					.iter()
					.filter(|t| !(t.tok == Tok::Sym && self.s(t) == ","))
				{
					let raw = self.s(t);
					args.push(unquote(raw).unwrap_or_else(|| raw.to_owned()));
				}
				i += 1;
			} else if self.is(toks.get(i), ":") {
				let t = toks.get(i + 1)?;
				let raw = self.s(t);
				args.push(unquote(raw).unwrap_or_else(|| raw.to_owned()));
				i += 2;
			}
			out.push(Attribute { name, args });
			if i < toks.len() {
				if !self.is(toks.get(i), ",") {
					return None;
				}
				i += 1;
			}
		}
		Some(out)
	}

	/// Where the item at `pos` starts with its comments and attributes, its
	/// doc comment, and its attributes; clears them.
	fn take_lead(&mut self, pos: usize) -> (usize, Option<String>, Vec<Attribute>) {
		let start = [self.comments.first().map(|c| c.0), self.attrs.first().map(|a| a.0)]
			.into_iter()
			.flatten()
			.min()
			.unwrap_or(pos);
		let doc = self
			.comments
			.last()
			.map(|c| c.1.clone())
			.filter(|d| !d.is_empty());
		self.comments.clear();
		let attrs = self.attrs.drain(..).map(|a| a.1).collect();
		(start, doc, attrs)
	}

	/// Reads the statement or recipe at `pos`; returns where to go on.
	fn statement(&mut self, pos: usize) -> usize {
		let logical = self.logical(pos);
		let toks = match (&logical.error, self.tokens(pos..logical.end)) {
			(None, Ok(t)) => t,
			(why, _) => {
				let why = why.as_deref().unwrap_or("unreadable line").to_owned();
				self.error(pos..logical.end, &why);
				self.comments.clear();
				self.attrs.clear();
				return self.skip_body(logical.next);
			},
		};
		let span = pos..logical.end;
		if self.keyword(&toks, span.clone()) {
			self.comments.clear();
			self.attrs.clear();
			return logical.next;
		}
		if let Some(h) = self.header(&toks) {
			return self.recipe(pos, h, logical.next);
		}
		self.error(span, "unreadable line");
		self.comments.clear();
		self.attrs.clear();
		self.skip_body(logical.next)
	}

	/// Skips the indented lines at `pos` (a broken recipe's body).
	fn skip_body(&self, pos: usize) -> usize {
		let (last, resume) = self.indented(pos);
		if last > pos { resume } else { pos }
	}

	/// Reads a keyword statement or variable from `toks`; false when they
	/// aren't one.
	fn keyword(&mut self, toks: &[Token], span: Range<usize>) -> bool {
		let Some(first) = toks.first().filter(|t| t.tok == Tok::Ident) else {
			return false;
		};
		let word = self.s(first);
		let rest_from = |i: usize| toks.get(i).map(|t| t.range.start);
		let value_of =
			|p: &Self, i: usize| rest_from(i).map(|s| p.text[s..span.end].trim().to_owned());
		// `name := value`
		if self.is(toks.get(1), ":=") {
			let Some(value) = value_of(self, 2) else {
				return false;
			};
			self.variable(first.range.clone(), value, false, span);
			return true;
		}
		let ident = |i: usize| toks.get(i).filter(|t| t.tok == Tok::Ident);
		match word {
			"export" if ident(1).is_some() && self.is(toks.get(2), ":=") => {
				let Some(value) = value_of(self, 3) else {
					return false;
				};
				self.variable(toks[1].range.clone(), value, true, span);
				true
			},
			"unexport" if ident(1).is_some() && toks.len() == 2 => true,
			"set" if ident(1).is_some() => {
				let value = match toks.len() {
					2 => None,
					_ if self.is(toks.get(2), ":=") => value_of(self, 3),
					_ => return false,
				};
				let name = self.s(&toks[1]).to_owned();
				self.file.settings.push(Setting { name, value, span });
				true
			},
			"alias"
				if ident(1).is_some()
					&& self.is(toks.get(2), ":=")
					&& ident(3).is_some()
					&& toks.len() == 4 =>
			{
				let name = self.s(&toks[1]).to_owned();
				let target = self.s(&toks[3]).to_owned();
				self.file.aliases.push(Alias { name, target, span });
				true
			},
			"import" | "mod" => {
				let mut i = 1;
				let optional = self.is(toks.get(1), "?") && toks[1].range.start == first.range.end;
				if optional {
					i += 1;
				}
				let module = if word == "mod" {
					let Some(t) = ident(i) else { return false };
					i += 1;
					Some(self.s(t).to_owned())
				} else {
					None
				};
				let path = match toks.get(i) {
					Some(t) if t.tok == Tok::Str => {
						i += 1;
						unquote(self.s(t))
					},
					_ => None,
				};
				if i != toks.len() || (word == "import" && path.is_none()) {
					return false;
				}
				let (start, doc, attrs) = self.take_lead(span.start);
				let doc = attrs
					.iter()
					.find(|a| a.name == "doc")
					.map_or(doc, |a| a.args.first().cloned());
				self
					.file
					.imports
					.push(Import { module, path, optional, doc, span: start..span.end });
				true
			},
			_ => false,
		}
	}

	/// Records a variable.
	fn variable(
		&mut self,
		name_span: Range<usize>,
		value: String,
		export: bool,
		span: Range<usize>,
	) {
		let name = self.text[name_span.clone()].to_owned();
		self
			.file
			.variables
			.push(Variable { name, value, export, span, name_span });
	}

	/// Reads a recipe header from `toks`.
	fn header(&self, toks: &[Token]) -> Option<Header> {
		let mut i = 0;
		let quiet = self.is(toks.first(), "@");
		if quiet {
			i += 1;
		}
		let name = toks.get(i).filter(|t| t.tok == Tok::Ident)?.range.clone();
		i += 1;
		let mut params = Vec::new();
		while !self.is(toks.get(i), ":") {
			let mut export = false;
			let mut variadic = None;
			loop {
				match toks.get(i) {
					t if self.is(t, "$") => export = true,
					t if self.is(t, "+") => variadic = Some(Variadic::Plus),
					t if self.is(t, "*") => variadic = Some(Variadic::Star),
					_ => break,
				}
				i += 1;
			}
			let t = toks.get(i).filter(|t| t.tok == Tok::Ident)?;
			let pname = self.s(t).to_owned();
			i += 1;
			let mut default = None;
			if self.is(toks.get(i), "=") {
				let (end, after) = self.value(toks, i + 1, false)?;
				default = Some(self.text[toks[i + 1].range.start..end].to_owned());
				i = after;
			}
			params.push(Param { name: pname, default, variadic, export });
		}
		i += 1;
		let mut deps = Vec::new();
		let mut after = Vec::new();
		let mut subsequent = false;
		while let Some(t) = toks.get(i) {
			if self.is(Some(t), "&&") && !subsequent {
				subsequent = true;
				i += 1;
				continue;
			}
			let dep = match t.tok {
				Tok::Ident => Dep { name: self.s(t).to_owned(), args: Vec::new() },
				Tok::Group if self.s(t).starts_with('(') => {
					self.dep_call(t.range.start + 1..t.range.end - 1)?
				},
				_ => return None,
			};
			if subsequent {
				after.push(dep);
			} else {
				deps.push(dep);
			}
			i += 1;
		}
		Some(Header { quiet, name, params, deps, after })
	}

	/// The value at token `i` (a string, backtick, name, call or group,
	/// joined by `+` or `/`): where it ends and the next token.
	fn value(&self, toks: &[Token], mut i: usize, join: bool) -> Option<(usize, usize)> {
		loop {
			let t = toks.get(i)?;
			match t.tok {
				Tok::Str | Tok::Tick | Tok::Group => i += 1,
				Tok::Ident => {
					i += 1;
					if toks
						.get(i)
						.is_some_and(|g| g.tok == Tok::Group && g.range.start == t.range.end)
					{
						i += 1;
					}
				},
				Tok::Sym => return None,
			}
			if join && (self.is(toks.get(i), "+") || self.is(toks.get(i), "/")) {
				i += 1;
				continue;
			}
			return Some((toks[i - 1].range.end, i));
		}
	}

	/// Reads `name arg …` inside a dependency's parentheses.
	fn dep_call(&self, range: Range<usize>) -> Option<Dep> {
		let toks = self.tokens(range).ok()?;
		let name = toks.first().filter(|t| t.tok == Tok::Ident)?;
		let mut args = Vec::new();
		let mut i = 1;
		while i < toks.len() {
			let (end, next) = self.value(&toks, i, true)?;
			args.push(self.text[toks[i].range.start..end].to_owned());
			i = next;
		}
		Some(Dep { name: self.s(name).to_owned(), args })
	}

	/// Records the recipe with header `h` at `pos`, its body from `next`;
	/// returns where to go on.
	fn recipe(&mut self, pos: usize, h: Header, next: usize) -> usize {
		let (start, doc, attributes) = self.take_lead(pos);
		let (mut end, mut after) = (self.logical(pos).end, next);
		let mut body = Vec::new();
		let mut body_span = None;
		let (last, resume) = self.indented(next);
		if last > next {
			let block = &self.text[next..last];
			let first = block
				.split('\n')
				.find(|l| !l.trim().is_empty())
				.unwrap_or("");
			let indent = first.len() - first.trim_start_matches([' ', '\t']).len();
			body = block
				.split('\n')
				.map(|l| {
					let l = l.strip_suffix('\r').unwrap_or(l);
					let lead = l.len() - l.trim_start_matches([' ', '\t']).len();
					l[lead.min(indent)..].to_owned()
				})
				.collect();
			body_span = Some(next..last);
			end = last;
			after = resume;
		}
		let doc = attributes
			.iter()
			.find(|a| a.name == "doc")
			.map_or(doc, |a| a.args.first().cloned());
		self.file.recipes.push(Recipe {
			name: self.text[h.name.clone()].to_owned(),
			span: start..end,
			name_span: h.name,
			doc,
			attributes,
			quiet: h.quiet,
			params: h.params,
			deps: h.deps,
			after: h.after,
			body,
			body_span,
			aliases: Vec::new(),
		});
		after
	}
}

/// A recipe header as read.
struct Header {
	quiet:  bool,
	name:   Range<usize>,
	params: Vec<Param>,
	deps:   Vec<Dep>,
	after:  Vec<Dep>,
}

/// Where the string opened before `from` closes (after its closing
/// quote); backslashes escape in `"` strings only.
const fn close_quote(b: &[u8], mut from: usize, q: u8, triple: bool) -> Option<usize> {
	while from < b.len() {
		let c = b[from];
		if c == b'\\' && q == b'"' {
			from += 2;
			continue;
		}
		if c == q && (!triple || (b.len() >= from + 3 && b[from + 1] == q && b[from + 2] == q)) {
			return Some(from + if triple { 3 } else { 1 });
		}
		if c == b'\n' && !triple {
			// Only triple-quoted strings run over line breaks.
			return None;
		}
		from += 1;
	}
	None
}

/// Where the group opened at `at` closes (after its bracket), not past
/// `end`.
fn close_group(b: &[u8], at: usize, end: usize) -> Option<usize> {
	let mut depth = 0usize;
	let mut i = at;
	while i < end {
		match b[i] {
			b'(' | b'[' => depth += 1,
			b')' | b']' => {
				depth -= 1;
				if depth == 0 {
					return Some(i + 1);
				}
			},
			q @ (b'\'' | b'"' | b'`') => {
				let triple = end >= i + 3 && b[i + 1] == q && b[i + 2] == q;
				i = close_quote(b, i + if triple { 3 } else { 1 }, q, triple)?;
				continue;
			},
			_ => {},
		}
		i += 1;
	}
	None
}
