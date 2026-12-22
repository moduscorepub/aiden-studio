//! Parsers for string-only TOML and JSON translation catalogs.

use aiden_hash::HashMap;

use crate::plural::PluralCategory;

/// A catalog contains malformed syntax or a value other than a string or table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{reason} at byte {offset}")]
pub struct ParseCatalogError {
	/// The byte offset at which the error was found.
	pub offset: usize,
	/// The description of the parse failure.
	pub reason: &'static str,
}

/// A flattened plugin catalog, including optional plural tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogEntries {
	/// Ordinary string messages, indexed by dotted path.
	pub messages: HashMap<String, String>,
	/// Plural forms, indexed first by dotted path and then by plural selector.
	pub plurals:  HashMap<String, HashMap<String, String>>,
}

/// Parses and flattens a TOML string table without interpreting plural keys.
pub fn parse_toml_catalog(text: &str) -> Result<HashMap<String, String>, ParseCatalogError> {
	Ok(Cursor::new(text)
		.toml()?
		.flatten(false, text.len())?
		.messages)
}

/// Parses and flattens a JSON string object without interpreting plural keys.
pub fn parse_json_catalog(text: &str) -> Result<HashMap<String, String>, ParseCatalogError> {
	Ok(Cursor::new(text)
		.json()?
		.flatten(false, text.len())?
		.messages)
}

/// Parses TOML strings and recognizes leaf plural tables in plugin catalogs.
pub fn parse_toml_entries(text: &str) -> Result<CatalogEntries, ParseCatalogError> {
	Cursor::new(text).toml()?.flatten(true, text.len())
}

/// Parses JSON strings and recognizes leaf plural objects in plugin catalogs.
pub fn parse_json_entries(text: &str) -> Result<CatalogEntries, ParseCatalogError> {
	Cursor::new(text).json()?.flatten(true, text.len())
}

const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableKind {
	Implicit,
	Explicit,
	Dotted,
	Inline,
}

struct Table {
	kind:     TableKind,
	children: HashMap<String, Node>,
}

enum Node {
	String(String),
	Table(Table),
}

impl Table {
	fn new(kind: TableKind) -> Self {
		Self { kind, children: HashMap::default() }
	}

	fn table(
		&mut self,
		path: &[String],
		kind: TableKind,
		offset: usize,
	) -> Result<&mut Self, ParseCatalogError> {
		let mut parent = self;
		for name in path {
			let child = if parent.children.contains_key(name.as_str()) {
				parent.children.get_mut(name.as_str()).unwrap()
			} else {
				parent
					.children
					.entry(name.clone())
					.or_insert_with(|| Node::Table(Self::new(kind)))
			};
			match child {
				Node::Table(table)
					if table.kind != TableKind::Inline
						&& !(kind == TableKind::Dotted && table.kind == TableKind::Explicit) =>
				{
					if kind == TableKind::Dotted {
						table.kind = kind;
					}
					parent = table;
				},
				_ => {
					return Err(ParseCatalogError {
						offset,
						reason: "cannot extend existing value or table",
					});
				},
			}
		}
		Ok(parent)
	}

	fn insert(
		&mut self,
		mut path: Vec<String>,
		node: Node,
		offset: usize,
	) -> Result<(), ParseCatalogError> {
		let name = path
			.pop()
			.ok_or(ParseCatalogError { offset, reason: "missing key" })?;
		let parent = self.table(&path, TableKind::Dotted, offset)?;
		match parent.children.entry(name) {
			std::collections::hash_map::Entry::Vacant(entry) => {
				entry.insert(node);
			},
			std::collections::hash_map::Entry::Occupied(_) => {
				return Err(ParseCatalogError { offset, reason: "duplicate key" });
			},
		}
		Ok(())
	}

	fn flatten(self, plurals: bool, offset: usize) -> Result<CatalogEntries, ParseCatalogError> {
		let mut result = CatalogEntries::default();
		self.collect(&mut String::new(), plurals, false, &mut result, offset)?;
		Ok(result)
	}

	fn collect(
		self,
		path: &mut String,
		plurals: bool,
		nested: bool,
		output: &mut CatalogEntries,
		offset: usize,
	) -> Result<(), ParseCatalogError> {
		let start = path.len();
		for (key, value) in self.children {
			if nested {
				path.push('.');
			}
			path.push_str(&key);
			let duplicate = match value {
				Node::String(value) => {
					output.plurals.contains_key(path.as_str())
						|| output.messages.insert(path.clone(), value).is_some()
				},
				Node::Table(table) if plurals && table.is_plural() => {
					let forms = table
						.children
						.into_iter()
						.filter_map(|(key, node)| match node {
							Node::String(value) => Some((key, value)),
							Node::Table(_) => None,
						})
						.collect();
					output.messages.contains_key(path.as_str())
						|| output.plurals.insert(path.clone(), forms).is_some()
				},
				Node::Table(table) => {
					table.collect(path, plurals, true, output, offset)?;
					false
				},
			};
			if duplicate {
				return Err(ParseCatalogError { offset, reason: "duplicate flattened key" });
			}
			path.truncate(start);
		}
		Ok(())
	}

	fn is_plural(&self) -> bool {
		!self.children.is_empty()
			&& self.children.iter().all(|(key, node)| {
				matches!(node, Node::String(_))
					&& (PluralCategory::parse(key).is_some()
						|| key
							.strip_prefix('=')
							.is_some_and(|number| number.parse::<i128>().is_ok()))
			})
	}
}

struct Cursor<'a> {
	text: &'a str,
	pos:  usize,
}

impl<'a> Cursor<'a> {
	const fn new(text: &'a str) -> Self {
		Self { text, pos: 0 }
	}

	const fn error(&self, reason: &'static str) -> ParseCatalogError {
		ParseCatalogError { offset: self.pos, reason }
	}

	fn rest(&self) -> &'a str {
		&self.text[self.pos..]
	}

	fn eat(&mut self, token: &str) -> bool {
		if !self.rest().starts_with(token) {
			return false;
		}
		self.pos += token.len();
		true
	}

	fn need(&mut self, token: &str, reason: &'static str) -> Result<(), ParseCatalogError> {
		if self.eat(token) {
			Ok(())
		} else {
			Err(self.error(reason))
		}
	}

	fn skip(&mut self, chars: impl Fn(char) -> bool) {
		self.pos = self.text.len() - self.rest().trim_start_matches(chars).len();
	}

	fn hspace(&mut self) {
		self.skip(|c| matches!(c, ' ' | '\t'));
	}

	fn json_space(&mut self) {
		self.skip(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
	}

	fn newline(&mut self) -> bool {
		self.eat("\r\n") || self.eat("\n")
	}

	fn comment(&mut self) {
		if self.eat("#") {
			self.skip(|c| !matches!(c, '\r' | '\n'));
		}
	}

	fn toml_space(&mut self) {
		loop {
			self.hspace();
			self.comment();
			if !self.newline() {
				break;
			}
		}
	}

	fn toml(mut self) -> Result<Table, ParseCatalogError> {
		let mut root = Table::new(TableKind::Explicit);
		let mut section = Vec::new();
		self.eat("\u{feff}");
		loop {
			self.toml_space();
			if self.rest().is_empty() {
				return Ok(root);
			}
			let start = self.pos;
			if self.eat("[") {
				section = self.key()?;
				self.need("]", "expected a closing table bracket")?;
				let (name, parent) = section
					.split_last()
					.ok_or_else(|| self.error("missing table name"))?;
				let parent = root.table(parent, TableKind::Implicit, start)?;
				let child = parent
					.children
					.entry(name.clone())
					.or_insert_with(|| Node::Table(Table::new(TableKind::Implicit)));
				match child {
					Node::Table(table) if table.kind == TableKind::Implicit => {
						table.kind = TableKind::Explicit;
					},
					_ => return Err(self.error("duplicate table definition")),
				}
			} else {
				let path = self.key()?;
				self.need("=", "expected equals after key")?;
				let value = self.toml_value(section.len() + path.len())?;
				root
					.table(&section, TableKind::Implicit, start)?
					.insert(path, value, start)?;
			}
			self.hspace();
			self.comment();
			if !self.rest().is_empty() && !self.newline() {
				return Err(self.error("expected a line ending"));
			}
		}
	}

	fn key(&mut self) -> Result<Vec<String>, ParseCatalogError> {
		let mut path = Vec::new();
		loop {
			if path.len() >= MAX_DEPTH {
				return Err(self.error("catalog nesting exceeds 64 levels"));
			}
			self.hspace();
			let key = if self.eat("\"") {
				self.string('"', false, false)?
			} else if self.eat("'") {
				self.string('\'', false, false)?
			} else {
				let start = self.pos;
				self.skip(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
				if start == self.pos {
					return Err(self.error("expected a TOML key"));
				}
				self.text[start..self.pos].to_owned()
			};
			path.push(key);
			self.hspace();
			if !self.eat(".") {
				return Ok(path);
			}
		}
	}

	fn toml_value(&mut self, depth: usize) -> Result<Node, ParseCatalogError> {
		if depth > MAX_DEPTH {
			return Err(self.error("catalog nesting exceeds 64 levels"));
		}
		self.hspace();
		let value = if self.eat("\"\"\"") {
			self.string('"', true, false)?
		} else if self.eat("'''") {
			self.string('\'', true, false)?
		} else if self.eat("\"") {
			self.string('"', false, false)?
		} else if self.eat("'") {
			self.string('\'', false, false)?
		} else if self.eat("{") {
			return self.inline_table(depth).map(Node::Table);
		} else {
			return Err(self.error("expected a TOML string or inline table"));
		};
		Ok(Node::String(value))
	}

	fn inline_table(&mut self, depth: usize) -> Result<Table, ParseCatalogError> {
		let mut table = Table::new(TableKind::Inline);
		loop {
			self.toml_space();
			if self.eat("}") {
				return Ok(table);
			}
			let start = self.pos;
			let path = self.key()?;
			self.need("=", "expected equals after key")?;
			self.toml_space();
			let value = self.toml_value(depth + path.len())?;
			table.insert(path, value, start)?;
			self.toml_space();
			if self.eat("}") {
				return Ok(table);
			}
			self.need(",", "expected a comma or closing brace")?;
		}
	}

	fn json(mut self) -> Result<Table, ParseCatalogError> {
		self.json_space();
		let table = self.json_object(0)?;
		self.json_space();
		if !self.rest().is_empty() {
			return Err(self.error("unexpected data after JSON object"));
		}
		Ok(table)
	}

	fn json_object(&mut self, depth: usize) -> Result<Table, ParseCatalogError> {
		if depth >= MAX_DEPTH {
			return Err(self.error("catalog nesting exceeds 64 levels"));
		}
		self.need("{", "expected a JSON object")?;
		let mut table = Table::new(TableKind::Explicit);
		self.json_space();
		if self.eat("}") {
			return Ok(table);
		}
		loop {
			self.json_space();
			self.need("\"", "expected a quoted JSON key")?;
			let key = self.string('"', false, true)?;
			self.json_space();
			self.need(":", "expected a colon after JSON key")?;
			self.json_space();
			let value = if self.eat("\"") {
				Node::String(self.string('"', false, true)?)
			} else if self.rest().starts_with('{') {
				Node::Table(self.json_object(depth + 1)?)
			} else {
				return Err(self.error("expected a JSON string or object"));
			};
			if table.children.insert(key, value).is_some() {
				return Err(self.error("duplicate JSON key"));
			}
			self.json_space();
			if self.eat("}") {
				return Ok(table);
			}
			self.need(",", "expected a comma or closing brace")?;
		}
	}

	fn string(
		&mut self,
		delimiter: char,
		multiline: bool,
		json: bool,
	) -> Result<String, ParseCatalogError> {
		if multiline {
			self.newline();
		}
		let mut output = String::new();
		let escape = delimiter == '"';
		loop {
			let start = self.pos;
			self.skip(|c| {
				c != delimiter
					&& !(escape && c == '\\')
					&& !(c < '\u{20}' && (json || c != '\t'))
					&& (json || c != '\u{7f}')
			});
			output.push_str(&self.text[start..self.pos]);
			if self.rest().starts_with(delimiter) {
				if !multiline {
					self.pos += 1;
					return Ok(output);
				}
				let quotes = self
					.rest()
					.bytes()
					.take_while(|&byte| byte == delimiter as u8)
					.count();
				self.pos += quotes;
				if quotes > 5 {
					return Err(self.error("too many quotes at end of multiline string"));
				}
				output.extend(std::iter::repeat_n(
					delimiter,
					if quotes < 3 { quotes } else { quotes - 3 },
				));
				if quotes >= 3 {
					return Ok(output);
				}
			} else if escape && self.eat("\\") {
				if multiline && self.rest().starts_with([' ', '\t', '\n', '\r']) {
					self.hspace();
					if !self.newline() {
						return Err(self.error("multiline escape must end the line"));
					}
					loop {
						self.hspace();
						if !self.newline() {
							break;
						}
					}
				} else {
					output.push(self.escape(json)?);
				}
			} else if multiline && self.newline() {
				output.push('\n');
			} else {
				return Err(self.error("unterminated string or unescaped control character"));
			}
		}
	}

	fn escape(&mut self, json: bool) -> Result<char, ParseCatalogError> {
		let c = self
			.rest()
			.chars()
			.next()
			.ok_or_else(|| self.error("unfinished escape sequence"))?;
		self.pos += c.len_utf8();
		Ok(match c {
			'b' => '\u{8}',
			't' => '\t',
			'n' => '\n',
			'f' => '\u{c}',
			'r' => '\r',
			'"' => '"',
			'\\' => '\\',
			'/' if json => '/',
			'e' if !json => '\u{1b}',
			'u' | 'U' | 'x' if !json || c == 'u' => {
				let len = match c {
					'u' => 4,
					'U' => 8,
					_ => 2,
				};
				let mut value = self.hex(len)?;
				if json && (0xd800..=0xdbff).contains(&value) {
					self.need("\\u", "missing low UTF-16 surrogate")?;
					let low = self.hex(4)?;
					if !(0xdc00..=0xdfff).contains(&low) {
						return Err(self.error("invalid low UTF-16 surrogate"));
					}
					value = 0x10000 + ((value - 0xd800) << 10) + low - 0xdc00;
				}
				char::from_u32(value).ok_or_else(|| self.error("invalid Unicode scalar"))?
			},
			_ => return Err(self.error("unknown string escape")),
		})
	}

	fn hex(&mut self, len: usize) -> Result<u32, ParseCatalogError> {
		let error = || self.error("invalid hexadecimal escape");
		let raw = self
			.rest()
			.get(..len)
			.filter(|raw| raw.bytes().all(|byte| byte.is_ascii_hexdigit()))
			.ok_or_else(error)?;
		let value = u32::from_str_radix(raw, 16).map_err(|_| error())?;
		self.pos += len;
		Ok(value)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn toml_matches_reference_parser_for_complex_string_tables() {
		fn flatten(prefix: &str, reference: &toml::Table, output: &mut HashMap<String, String>) {
			for (key, value) in reference {
				let path = if prefix.is_empty() {
					key.clone()
				} else {
					format!("{prefix}.{key}")
				};
				match value {
					toml::Value::String(value) => {
						output.insert(path, value.clone());
					},
					toml::Value::Table(table) => flatten(&path, table, output),
					_ => panic!("expected a string or table"),
				}
			}
		}
		let input = r#"
# Root comment
bare = "ordinary # value" # end comment
quoted."hello world" = 'literal\value'
escapes = "\b\t\n\f\r\"\\\u00E9\U0001F600"
[editor . 'menus']
labels = { "left-pane" = "Left", actions.open = "Open", nested = { key = 'value' } }
multiline = """
Line one \
  
    joins line two.
Will keep this newline"""
literal = '''
No backslash escape \n and 'quotes'.'''
quotes = """quoted""""
["plugin.Name".path]
name = "Name"
"#;
		let mut expected = HashMap::default();
		flatten("", &input.parse::<toml::Table>().unwrap(), &mut expected);
		assert_eq!(parse_toml_catalog(input).unwrap(), expected);
	}

	#[test]
	fn json_matches_reference_parser_including_surrogate_pairs() {
		fn flatten(prefix: &str, value: &serde_json::Value, output: &mut HashMap<String, String>) {
			let serde_json::Value::Object(children) = value else {
				panic!("expected object")
			};
			for (key, value) in children {
				let path = if prefix.is_empty() {
					key.clone()
				} else {
					format!("{prefix}.{key}")
				};
				if let Some(string) = value.as_str() {
					output.insert(path, string.to_owned());
				} else {
					flatten(&path, value, output);
				}
			}
		}
		let input = r#"{"editor":{"menus":{"first":"\uD83D\uDE00 & \u00E9","escaped":"\n\r\t\b\f\"\/\\"}},"empty":"","💡":"literal"}"#;
		let mut expected = HashMap::default();
		flatten("", &serde_json::from_str(input).unwrap(), &mut expected);
		assert_eq!(parse_json_catalog(input).unwrap(), expected);
	}

	#[test]
	fn only_plugin_entries_interpret_leaf_plural_tables() {
		let json = r#"{"nested":{"count":{"=0":"none","one":"one","other":"lots"},"mixed":{"one":"one","label":"label"}}}"#;
		let toml = "[nested.count]\n'=0' = 'none'\none = 'one'\nother = 'lots'\n[nested.mixed]\none \
		            = 'one'\nlabel = 'label'";
		let entries = parse_json_entries(json).unwrap();
		assert_eq!(parse_toml_entries(toml).unwrap(), entries);
		assert_eq!(entries.plurals["nested.count"]["other"], "lots");
		assert_eq!(entries.messages["nested.mixed.one"], "one");
		assert_eq!(parse_toml_catalog(toml).unwrap()["nested.count.one"], "one");
	}

	#[test]
	fn rejects_invalid_escapes_types_and_key_conflicts() {
		for text in [
			r#"{"x":"\uDC00"}"#,
			r#"{"x":"\uD800\u0100"}"#,
			r#"{"x":"\uD800"}"#,
			r#"{"x":4}"#,
			r#"{"x":"y",}"#,
			r#"{"a.b":"1","a":{"b":"2"}}"#,
		] {
			assert!(parse_json_catalog(text).is_err(), "{text}");
		}
		for text in [
			"x = true",
			"x = 'a'\nx.b = 'b'",
			"[x]\n[x]",
			"x = { y = 'a' }\nx.z = 'b'",
			"x = \"\\uD800\"",
			"x = 'bad\nvalue'",
			"x = 'one' y = 'two'",
		] {
			assert!(parse_toml_catalog(text).is_err(), "{text}");
		}
	}
}
