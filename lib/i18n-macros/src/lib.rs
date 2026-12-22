//! Compiles transposed translation catalogs for `aiden_i18n::catalog!`.
//!
//! A catalog file gives each message a table named by its dotted key, with one
//! line per language, so adding a string touches one file:
//!
//! ```toml
//! # Comments stand on their own lines or after a value.
//! [menu.edit]
//! en = "&Edit"
//! fr = "&Édition"
//! ```
//!
//! The files are TOML restricted to `[key]` headers, `tag = "text"` lines (any
//! TOML string form), comments and blank lines. [`compile!`] reads them while
//! the crate compiles and lowers them into the columns `aiden_i18n::Catalog`
//! reads without parsing: every key, sorted, and per language one value per
//! key. Every field ends in U+0000; U+0001 stands for a key the language does
//! not translate.

#![feature(proc_macro_tracked_path)]

use std::{borrow::Cow, collections::hash_map::Entry, fmt::Display, fs, path::Path};

use proc_macro::{Delimiter, Group, Literal, Punct, Spacing, TokenStream, TokenTree};
use aiden_hash::HashMap;

/// Ends every field of a lowered column.
const END: char = '\0';
/// Stands for a key a language does not translate.
const MISSING: &str = "\u{1}";

/// Expands `compile!($crate, DOMAIN, ["locales/a.toml", …])` to
/// `$crate::Catalog::new(DOMAIN, KEYS, &[(TAG, VALUES), …])`.
///
/// Paths are relative to the invoking crate's manifest directory, and edits to
/// the files rebuild it. An unreadable or malformed file, a key or translation
/// given twice, or a table that redefines a translation fails the build with
/// its `path:line:column`.
#[proc_macro]
pub fn compile(input: TokenStream) -> TokenStream {
	match expand(input) {
		Ok(tokens) => tokens,
		Err(message) => format!("::core::compile_error!({message:?})")
			.parse()
			.expect("compile_error! invocation"),
	}
}

fn expand(input: TokenStream) -> Result<TokenStream, String> {
	let (krate, domain, files) = arguments(input)?;
	let dir = std::env::var("CARGO_MANIFEST_DIR")
		.map_err(|error| format!("CARGO_MANIFEST_DIR: {error}"))?;
	let mut texts = Vec::with_capacity(files.len());
	for file in &files {
		let path = Path::new(&dir).join(file);
		proc_macro::tracked::path(&path);
		texts.push(fs::read_to_string(&path).map_err(|error| format!("{file}: {error}"))?);
	}
	let sources: Vec<_> = files
		.iter()
		.zip(&texts)
		.map(|(path, text)| Source { path, text })
		.collect();
	let (keys, languages) = Messages::parse(&sources)?.lower();
	Ok(catalog(krate, domain, &keys, &languages))
}

/// Splits the invocation into the `aiden_i18n` path, the domain and the file
/// paths.
fn arguments(input: TokenStream) -> Result<(TokenTree, TokenTree, Vec<String>), String> {
	let mut tokens = input.into_iter();
	let mut next = |what: &str| tokens.next().ok_or_else(|| format!("expected {what}"));
	let krate = next("the aiden_i18n path")?;
	comma(&next("`,`")?)?;
	let domain = next("a domain")?;
	comma(&next("`,`")?)?;
	let list = match next("a file list")? {
		TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => group,
		other => return Err(format!("expected a `[…]` file list, found `{other}`")),
	};
	let mut files = Vec::new();
	for token in transparent(list.stream()) {
		match token {
			TokenTree::Punct(punct) if punct.as_char() == ',' => {},
			TokenTree::Literal(literal) => {
				let text = literal.to_string();
				let path = text
					.strip_prefix('"')
					.and_then(|path| path.strip_suffix('"'))
					.filter(|path| !path.contains('\\'))
					.ok_or_else(|| format!("expected a plain string path, found `{text}`"))?;
				files.push(path.to_owned());
			},
			other => return Err(format!("expected a file path, found `{other}`")),
		}
	}
	Ok((krate, domain, files))
}

fn comma(token: &TokenTree) -> Result<(), String> {
	match token {
		TokenTree::Punct(punct) if punct.as_char() == ',' => Ok(()),
		other => Err(format!("expected `,`, found `{other}`")),
	}
}

/// The tokens of `stream`, with the invisible groups `macro_rules!` fragments
/// arrive in opened.
fn transparent(stream: TokenStream) -> Vec<TokenTree> {
	stream
		.into_iter()
		.flat_map(|token| match token {
			TokenTree::Group(group) if group.delimiter() == Delimiter::None => {
				transparent(group.stream())
			},
			token => vec![token],
		})
		.collect()
}

/// `$crate::Catalog::new(DOMAIN, KEYS, &[(TAG, VALUES), …])`.
fn catalog(
	krate: TokenTree,
	domain: TokenTree,
	keys: &str,
	languages: &[(&str, String)],
) -> TokenStream {
	let separator = || TokenTree::Punct(Punct::new(',', Spacing::Alone));
	let mut list = TokenStream::new();
	for (tag, values) in languages {
		let pair = [Literal::string(tag).into(), separator(), Literal::string(values).into()];
		list.extend([
			TokenTree::Group(Group::new(Delimiter::Parenthesis, pair.into_iter().collect())),
			separator(),
		]);
	}
	let args = [
		domain,
		separator(),
		Literal::string(keys).into(),
		separator(),
		Punct::new('&', Spacing::Alone).into(),
		Group::new(Delimiter::Bracket, list).into(),
	];
	let mut out = TokenStream::from(krate);
	out.extend(
		"::Catalog::new"
			.parse::<TokenStream>()
			.expect("path tokens"),
	);
	out.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, args.into_iter().collect()))]);
	out
}

/// One catalog file: its path as the invocation names it, and its text.
struct Source<'a> {
	path: &'a str,
	text: &'a str,
}

impl Source<'_> {
	/// `path:line:column` of byte `offset`.
	fn location(&self, offset: usize) -> String {
		let before = &self.text[..offset];
		let start = before.rfind('\n').map_or(0, |newline| newline + 1);
		let line = before.matches('\n').count() + 1;
		let column = before[start..].chars().count() + 1;
		format!("{}:{line}:{column}", self.path)
	}

	fn error(&self, offset: usize, message: impl Display) -> String {
		format!("{}: {message}", self.location(offset))
	}
}

/// Every message of a catalog's files.
#[derive(Default)]
struct Messages<'a> {
	rows:    Vec<Row<'a>>,
	ids:     HashMap<String, usize>,
	tags:    Vec<&'a str>,
	tag_ids: HashMap<&'a str, usize>,
}

/// One `[key]` table: where its header stands and its translations by tag id.
struct Row<'a> {
	key:    String,
	source: usize,
	offset: usize,
	values: Vec<(usize, Cow<'a, str>)>,
}

impl<'a> Messages<'a> {
	fn parse(sources: &'a [Source<'a>]) -> Result<Self, String> {
		let mut messages = Self::default();
		for (index, source) in sources.iter().enumerate() {
			Parser { source, index, pos: 0 }.run(&mut messages, sources)?;
		}
		for row in &messages.rows {
			let source = &sources[row.source];
			if row.values.is_empty() {
				return Err(source.error(row.offset, format!("`[{}]` has no translations", row.key)));
			}
			// TOML reads `[a.b]` as a table inside `[a]`: it can't also be `[a]`'s
			// `b` line.
			if let Some((parent, last)) = row.key.rsplit_once('.')
				&& let (Some(&parent_id), Some(&tag)) =
					(messages.ids.get(parent), messages.tag_ids.get(last))
				&& messages.rows[parent_id]
					.values
					.iter()
					.any(|&(id, _)| id == tag)
			{
				return Err(source.error(
					row.offset,
					format!("`[{}]` redefines the `{last}` line of `[{parent}]`", row.key),
				));
			}
		}
		Ok(messages)
	}

	/// Opens the table of `key`, which no file may define twice.
	fn table(
		&mut self,
		key: String,
		source: usize,
		offset: usize,
		sources: &[Source<'_>],
	) -> Result<usize, String> {
		match self.ids.entry(key) {
			Entry::Occupied(entry) => {
				let first = &self.rows[*entry.get()];
				let at = sources[first.source].location(first.offset);
				Err(
					sources[source]
						.error(offset, format!("`[{}]` is already defined at {at}", entry.key())),
				)
			},
			Entry::Vacant(entry) => {
				let id = self.rows.len();
				self
					.rows
					.push(Row { key: entry.key().clone(), source, offset, values: Vec::new() });
				entry.insert(id);
				Ok(id)
			},
		}
	}

	fn translate(&mut self, row: usize, tag: &'a str, value: Cow<'a, str>) -> Result<(), String> {
		if value.contains([END, '\u{1}']) {
			return Err("translations cannot contain U+0000 or U+0001".to_owned());
		}
		let next = self.tags.len();
		let tag_id = *self.tag_ids.entry(tag).or_insert_with(|| {
			self.tags.push(tag);
			next
		});
		let values = &mut self.rows[row].values;
		if values.iter().any(|&(id, _)| id == tag_id) {
			return Err(format!("`{tag}` is translated twice in `[{}]`", self.rows[row].key));
		}
		values.push((tag_id, value));
		Ok(())
	}

	/// Every key, sorted, and per language (sorted by tag) one value per key.
	fn lower(mut self) -> (String, Vec<(&'a str, String)>) {
		self.rows.sort_unstable_by(|a, b| a.key.cmp(&b.key));
		let mut keys = String::new();
		let mut columns = vec![String::new(); self.tags.len()];
		let mut row_values = vec![None; self.tags.len()];
		for row in &self.rows {
			keys.push_str(&row.key);
			keys.push(END);
			row_values.fill(None);
			for (id, value) in &row.values {
				row_values[*id] = Some(value.as_ref());
			}
			for (column, value) in columns.iter_mut().zip(&row_values) {
				column.push_str(value.unwrap_or(MISSING));
				column.push(END);
			}
		}
		let mut languages: Vec<_> = self.tags.into_iter().zip(columns).collect();
		languages.sort_unstable_by(|a, b| a.0.cmp(b.0));
		(keys, languages)
	}
}

/// Reads one file into [`Messages`].
struct Parser<'a> {
	source: &'a Source<'a>,
	index:  usize,
	pos:    usize,
}

impl<'a> Parser<'a> {
	fn run(mut self, messages: &mut Messages<'a>, sources: &[Source<'_>]) -> Result<(), String> {
		self.eat("\u{feff}");
		let mut row = None;
		loop {
			self.blank();
			if self.rest().is_empty() {
				return Ok(());
			}
			let start = self.pos;
			if self.rest().starts_with("[[") {
				return Err(self.error(start, "expected a `[key]` table, not an array of tables"));
			}
			if self.eat("[") {
				self.hspace();
				let key = self.key()?;
				self.hspace();
				if !self.eat("]") {
					return Err(self.error(self.pos, "expected `]`"));
				}
				row = Some(messages.table(key, self.index, start, sources)?);
			} else {
				let tag = self.bare("expected a `[key]` table or a `tag = \"text\"` line")?;
				self.hspace();
				if self.rest().starts_with('.') {
					return Err(self.error(
						self.pos,
						"lines name only a language; the message key goes in the `[key]` header",
					));
				}
				if !self.eat("=") {
					return Err(self.error(self.pos, "expected `=` after the language tag"));
				}
				self.hspace();
				let value = self.string()?;
				let row =
					row.ok_or_else(|| self.error(start, "translation before the first `[key]` table"))?;
				messages
					.translate(row, tag, value)
					.map_err(|message| self.error(start, message))?;
			}
			self.hspace();
			self.comment();
			if !(self.rest().is_empty() || self.eat("\n") || self.eat("\r\n")) {
				return Err(self.error(self.pos, "expected the end of the line"));
			}
		}
	}

	fn rest(&self) -> &'a str {
		&self.source.text[self.pos..]
	}

	fn eat(&mut self, token: &str) -> bool {
		let found = self.rest().starts_with(token);
		if found {
			self.pos += token.len();
		}
		found
	}

	fn error(&self, offset: usize, message: impl Display) -> String {
		self.source.error(offset, message)
	}

	fn hspace(&mut self) {
		let rest = self.rest();
		self.pos += rest.len() - rest.trim_start_matches([' ', '\t']).len();
	}

	fn comment(&mut self) {
		let rest = self.rest();
		if rest.starts_with('#') {
			self.pos += rest.find('\n').unwrap_or(rest.len());
		}
	}

	/// Skips blank and comment lines.
	fn blank(&mut self) {
		loop {
			self.hspace();
			self.comment();
			if !(self.eat("\n") || self.eat("\r\n")) {
				return;
			}
		}
	}

	fn bare(&mut self, expected: &str) -> Result<&'a str, String> {
		let rest = self.rest();
		let len = rest
			.bytes()
			.take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
			.count();
		if len == 0 {
			return Err(self.error(self.pos, expected));
		}
		self.pos += len;
		Ok(&rest[..len])
	}

	/// A dotted key, flattened as lookups name it: `a."b c".d` → `a.b c.d`.
	fn key(&mut self) -> Result<String, String> {
		let mut key = String::new();
		loop {
			let segment = match self.rest().as_bytes().first() {
				Some(&quote @ (b'"' | b'\'')) => {
					let open = self.pos;
					self.pos += 1;
					self.quoted(quote, open)?
				},
				_ => Cow::Borrowed(self.bare("expected a key")?),
			};
			key.push_str(&segment);
			self.hspace();
			if !self.eat(".") {
				return Ok(key);
			}
			key.push('.');
			self.hspace();
		}
	}

	fn string(&mut self) -> Result<Cow<'a, str>, String> {
		let open = self.pos;
		for (quote, triple) in [('"', "\"\"\""), ('\'', "'''")] {
			if self.eat(triple) {
				if !self.eat("\n") {
					self.eat("\r\n");
				}
				let mut text = String::new();
				self.body(&mut text, quote, true, open)?;
				return Ok(Cow::Owned(text));
			}
		}
		match self.rest().as_bytes().first() {
			Some(&quote @ (b'"' | b'\'')) => {
				self.pos += 1;
				self.quoted(quote, open)
			},
			_ => Err(self.error(open, "expected a string: translations are text")),
		}
	}

	/// A one-line string after its opening quote; borrowed unless it has
	/// escapes.
	fn quoted(&mut self, quote: u8, open: usize) -> Result<Cow<'a, str>, String> {
		let rest = self.rest();
		for (i, b) in rest.bytes().enumerate() {
			if b == quote {
				self.pos += i + 1;
				return Ok(Cow::Borrowed(&rest[..i]));
			}
			if (b == b'\\' && quote == b'"') || (b < 0x20 && b != b'\t') || b == 0x7f {
				let mut text = rest[..i].to_owned();
				self.pos += i;
				self.body(&mut text, char::from(quote), false, open)?;
				return Ok(Cow::Owned(text));
			}
		}
		Err(self.error(open, "unterminated string"))
	}

	/// Decodes a string into `text` through its closing quote(s): escapes in
	/// basic (`"`) strings, newlines in multi-line ones.
	fn body(
		&mut self,
		text: &mut String,
		quote: char,
		multiline: bool,
		open: usize,
	) -> Result<(), String> {
		let close = if quote == '"' { "\"\"\"" } else { "'''" };
		loop {
			let rest = self.rest();
			if multiline && rest.starts_with(close) {
				// Up to two quotes before the closing three belong to the text.
				let run = rest
					.bytes()
					.take_while(|&b| char::from(b) == quote)
					.count()
					.min(5);
				text.extend(std::iter::repeat_n(quote, run - 3));
				self.pos += run;
				return Ok(());
			}
			let Some(c) = rest.chars().next() else {
				return Err(self.error(open, "unterminated string"));
			};
			self.pos += c.len_utf8();
			match c {
				_ if c == quote && !multiline => return Ok(()),
				'\\' if quote == '"' => self.escape(text, multiline)?,
				'\n' if multiline => text.push('\n'),
				'\r' if multiline && self.eat("\n") => text.push('\n'),
				'\n' => return Err(self.error(open, "unterminated string")),
				'\t' => text.push('\t'),
				c if c < ' ' || c == '\u{7f}' => {
					return Err(self.error(self.pos - 1, "control characters must be escaped"));
				},
				c => text.push(c),
			}
		}
	}

	fn escape(&mut self, text: &mut String, multiline: bool) -> Result<(), String> {
		let at = self.pos - 1;
		let rest = self.rest();
		let after_space = rest.trim_start_matches([' ', '\t']);
		if multiline && (after_space.starts_with('\n') || after_space.starts_with("\r\n")) {
			// A line-ending backslash trims the line break and the whitespace
			// after it.
			self.pos += rest.len()
				- after_space
					.trim_start_matches([' ', '\t', '\n', '\r'])
					.len();
			return Ok(());
		}
		let (c, digits) = match rest.as_bytes().first() {
			Some(b'b') => ('\u{8}', 0),
			Some(b't') => ('\t', 0),
			Some(b'n') => ('\n', 0),
			Some(b'f') => ('\u{c}', 0),
			Some(b'r') => ('\r', 0),
			Some(b'e') => ('\u{1b}', 0),
			Some(b'"') => ('"', 0),
			Some(b'\\') => ('\\', 0),
			Some(b'x') => ('\0', 2),
			Some(b'u') => ('\0', 4),
			Some(b'U') => ('\0', 8),
			_ => return Err(self.error(at, "invalid escape")),
		};
		self.pos += 1;
		if digits == 0 {
			text.push(c);
			return Ok(());
		}
		let code = self
			.rest()
			.get(..digits)
			.filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
			.and_then(|hex| u32::from_str_radix(hex, 16).ok())
			.and_then(char::from_u32)
			.ok_or_else(|| self.error(at, "invalid escape"))?;
		self.pos += digits;
		text.push(code);
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn lower(files: &[(&str, &str)]) -> Result<(String, Vec<(String, String)>), String> {
		let sources: Vec<_> = files
			.iter()
			.map(|&(path, text)| Source { path, text })
			.collect();
		let (keys, languages) = Messages::parse(&sources)?.lower();
		Ok((
			keys,
			languages
				.into_iter()
				.map(|(tag, values)| (tag.to_owned(), values))
				.collect(),
		))
	}

	#[test]
	fn lowers_sorted_keys_and_marks_missing_translations() {
		let (keys, languages) = lower(&[
			(
				"a.toml",
				"# note\n[menu.edit] # trailing\nen = \"&Edit\"\nfr = '&Édition'\n\n[about]\nen = \
				 \"About\"\n",
			),
			("b.toml", "[\"quoted.key\" . bare]\r\nde = \"x\"\r\n"),
		])
		.unwrap();
		assert_eq!(keys, "about\0menu.edit\0quoted.key.bare\0");
		assert_eq!(languages, [
			("de".to_owned(), "\u{1}\0\u{1}\0x\0".to_owned()),
			("en".to_owned(), "About\0&Edit\0\u{1}\0".to_owned()),
			("fr".to_owned(), "\u{1}\0&Édition\0\u{1}\0".to_owned()),
		]);
	}

	#[test]
	fn decodes_every_string_form() {
		let text = concat!(
			"[k]\n",
			"en = \"tab\\tquote\\\" \\u00e9\\U0001F600 \\x41\\e\"\n",
			"fr = \"\"\"\nline one\n  line \\\n    two\"\"\"\"\"\n",
			"de = '''\r\nraw \\n\r\nnext'''\n",
			"es = 'C:\\path'\n",
		);
		let (_, languages) = lower(&[("a.toml", text)]).unwrap();
		let value = |tag: &str| {
			let column = &languages.iter().find(|(t, _)| t == tag).unwrap().1;
			column.strip_suffix('\0').unwrap().to_owned()
		};
		assert_eq!(value("en"), "tab\tquote\" é😀 A\u{1b}");
		assert_eq!(value("fr"), "line one\n  line two\"\"");
		assert_eq!(value("de"), "raw \\n\nnext");
		assert_eq!(value("es"), "C:\\path");
	}

	#[test]
	fn rejects_what_toml_or_lookups_could_not_read_with_its_location() {
		let error = |text: &str| lower(&[("a.toml", text)]).unwrap_err();
		assert_eq!(
			error("[a]\nen = 'x'\nen = 'y'\n"),
			"a.toml:3:1: `en` is translated twice in `[a]`"
		);
		assert_eq!(
			error("[a]\nen = 'x'\n\n[a]\nfr = 'y'\n"),
			"a.toml:4:1: `[a]` is already defined at a.toml:1:1"
		);
		assert_eq!(
			error("[a]\nen = 'x'\n[a.en]\nfr = 'y'\n"),
			"a.toml:3:1: `[a.en]` redefines the `en` line of `[a]`"
		);
		assert_eq!(error("[a]\n[b]\nen = 'x'\n"), "a.toml:1:1: `[a]` has no translations");
		assert_eq!(error("en = 'x'\n"), "a.toml:1:1: translation before the first `[key]` table");
		assert!(error("[a]\nb.en = 'x'\n").starts_with("a.toml:2:2: lines name only a language"));
		assert_eq!(error("[a]\nen = 3\n"), "a.toml:2:6: expected a string: translations are text");
		assert_eq!(error("[a]\nen = 'x' y\n"), "a.toml:2:10: expected the end of the line");
		assert_eq!(error("[a]\nen = \"x\n"), "a.toml:2:6: unterminated string");
		assert_eq!(error("[a]\nen = \"\\q\"\n"), "a.toml:2:7: invalid escape");
		assert_eq!(
			error("[a]\nen = \"\\u0000\"\n"),
			"a.toml:2:1: translations cannot contain U+0000 or U+0001"
		);
		let across = lower(&[("a.toml", "[k]\nen = 'x'\n"), ("b.toml", "\n[k]\nfr = 'y'\n")]);
		assert_eq!(across.unwrap_err(), "b.toml:2:1: `[k]` is already defined at a.toml:1:1");
	}
}
