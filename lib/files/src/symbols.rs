//! Document and workspace symbol extraction and fuzzy workspace indexing.
//!
//! [`extract_document_symbols`] parses declarations, methods, headings and
//! structural keys across Rust, TypeScript/JavaScript, Python, Go, C/C++, Java,
//! Markdown, TOML, JSON and YAML in a single fast pass, capturing nested
//! container context and exact 0-based line/column positions.
//!
//! The [`DocumentSymbolProvider`] trait and [`SymbolSource`] enum allow
//! Tree-sitter or LSP backends to plug in seamlessly alongside the built-in
//! [`HeuristicSymbolProvider`].
//!
//! On native targets, [`index_workspace`] walks a project root in parallel
//! (respecting `.gitignore`), extracts symbols across source files, and ranks
//! them against a fuzzy query.

/// Where a set of symbols originated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SymbolSource {
	/// Fast single-pass heuristic parser ([`HeuristicSymbolProvider`]).
	#[default]
	Heuristic,
	/// Tree-sitter AST query backend.
	TreeSitter,
	/// Language Server Protocol (`textDocument/documentSymbol` /
	/// `workspace/symbol`).
	Lsp,
}

/// The kind of a document or workspace symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolKind {
	/// A free function.
	Function,
	/// A method on a type, trait, impl or class.
	Method,
	/// A struct definition.
	Struct,
	/// An enum definition.
	Enum,
	/// A trait definition.
	Trait,
	/// An `impl` block.
	Impl,
	/// A module declaration.
	Module,
	/// A type alias.
	Type,
	/// A union definition.
	Union,
	/// A constant item.
	Const,
	/// A static item.
	Static,
	/// A macro definition.
	Macro,
	/// A class definition.
	Class,
	/// An interface definition.
	Interface,
	/// A namespace declaration.
	Namespace,
	/// A Markdown heading.
	Heading,
	/// A TOML table/section header.
	Section,
	/// A configuration key (TOML, JSON, YAML).
	Key,
}

impl SymbolKind {
	/// Short display label used in outlines and the command palette.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Function => "fn",
			Self::Method => "method",
			Self::Struct => "struct",
			Self::Enum => "enum",
			Self::Trait => "trait",
			Self::Impl => "impl",
			Self::Module => "mod",
			Self::Type => "type",
			Self::Union => "union",
			Self::Const => "const",
			Self::Static => "static",
			Self::Macro => "macro",
			Self::Class => "class",
			Self::Interface => "interface",
			Self::Namespace => "namespace",
			Self::Heading => "#",
			Self::Section => "section",
			Self::Key => "key",
		}
	}

	/// Stable numeric code for protobuf serialization.
	pub const fn code(self) -> u32 {
		match self {
			Self::Function => 1,
			Self::Method => 2,
			Self::Struct => 3,
			Self::Enum => 4,
			Self::Trait => 5,
			Self::Impl => 6,
			Self::Module => 7,
			Self::Type => 8,
			Self::Union => 9,
			Self::Const => 10,
			Self::Static => 11,
			Self::Macro => 12,
			Self::Class => 13,
			Self::Interface => 14,
			Self::Namespace => 15,
			Self::Heading => 16,
			Self::Section => 17,
			Self::Key => 18,
		}
	}

	/// Restores a kind from its protobuf code.
	pub const fn from_code(code: u32) -> Self {
		match code {
			2 => Self::Method,
			3 => Self::Struct,
			4 => Self::Enum,
			5 => Self::Trait,
			6 => Self::Impl,
			7 => Self::Module,
			8 => Self::Type,
			9 => Self::Union,
			10 => Self::Const,
			11 => Self::Static,
			12 => Self::Macro,
			13 => Self::Class,
			14 => Self::Interface,
			15 => Self::Namespace,
			16 => Self::Heading,
			17 => Self::Section,
			18 => Self::Key,
			_ => Self::Function,
		}
	}
}

/// A symbol extracted from one document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSymbol {
	/// What kind of declaration or heading this is.
	pub kind:      SymbolKind,
	/// The symbol's identifier or heading title.
	pub name:      String,
	/// Enclosing scope name (e.g. `impl Foo`, `class Bar`, parent heading).
	pub container: Option<String>,
	/// 0-based line number.
	pub line:      u32,
	/// 0-based character column of the symbol's name.
	pub column:    u32,
}

/// A symbol indexed across a workspace, paired with its file path and rank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSymbol {
	/// Path relative to the project root, `/`-separated.
	pub path:   String,
	/// The symbol inside `path`.
	pub symbol: DocumentSymbol,
	/// Fuzzy match score against the query (higher is better).
	pub score:  i32,
}

/// Pluggable provider for document symbols so heuristic, Tree-sitter and LSP
/// implementations share one interface.
pub trait DocumentSymbolProvider: Send + Sync {
	/// Which backend produced these symbols.
	fn source(&self) -> SymbolSource;

	/// Extracts symbols from `text` at `path`.
	fn extract(&self, path: &str, text: &str) -> Vec<DocumentSymbol>;
}

/// Built-in zero-dependency heuristic symbol provider.
#[derive(Clone, Copy, Debug, Default)]
pub struct HeuristicSymbolProvider;

impl DocumentSymbolProvider for HeuristicSymbolProvider {
	fn source(&self) -> SymbolSource {
		SymbolSource::Heuristic
	}

	fn extract(&self, path: &str, text: &str) -> Vec<DocumentSymbol> {
		extract_document_symbols(path, text)
	}
}

/// Most lines scanned per file for document symbols.
const MAX_LINES: usize = 50_000;
/// Most symbols returned per file.
const MAX_SYMBOLS_PER_FILE: usize = 600;

/// Detected language family for symbol extraction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
	/// Rust source files.
	Rust,
	/// TypeScript and JavaScript source files.
	TypeScript,
	/// Python source files.
	Python,
	/// Go source files.
	Go,
	/// C, C++ and Objective-C++ source files.
	Cpp,
	/// Java, Kotlin and C# source files.
	Java,
	/// Markdown documents.
	Markdown,
	/// TOML configuration files.
	Toml,
	/// JSON documents.
	Json,
	/// YAML documents.
	Yaml,
	/// Generic fallback declaration scanner.
	Generic,
}

impl Language {
	/// Infers the language family from a file path's extension.
	pub fn from_path(path: &str) -> Self {
		use aiden_filetype::FileType as F;
		match F::from_path(path.as_ref()).map(F::syntax) {
			Some(F::Rust) => Self::Rust,
			Some(F::TypeScript | F::Tsx | F::JavaScript | F::Jsx) => Self::TypeScript,
			Some(F::Python) => Self::Python,
			Some(F::Go) => Self::Go,
			Some(F::C | F::Cpp | F::ObjectiveC | F::ObjectiveCpp) => Self::Cpp,
			Some(F::Java | F::Kotlin | F::CSharp) => Self::Java,
			Some(F::Markdown | F::Mdx) => Self::Markdown,
			Some(F::Toml) => Self::Toml,
			Some(F::Json | F::Jsonc) => Self::Json,
			Some(F::Yaml) => Self::Yaml,
			_ => Self::Generic,
		}
	}

	/// Whether workspace indexing should parse files of this language.
	pub const fn is_workspace_indexable(self) -> bool {
		!matches!(self, Self::Generic | Self::Json)
	}
}

/// Extracts symbols from `text` using the language inferred from `path`.
pub fn extract_document_symbols(path: &str, text: &str) -> Vec<DocumentSymbol> {
	extract_for_language(Language::from_path(path), text)
}

/// Extracts symbols from `text` for an explicit [`Language`].
pub fn extract_for_language(lang: Language, text: &str) -> Vec<DocumentSymbol> {
	match lang {
		Language::Markdown => extract_markdown(text),
		Language::Toml => extract_toml(text),
		Language::Json => extract_json(text),
		Language::Yaml => extract_yaml(text),
		Language::Python => extract_python(text),
		Language::Go => extract_go(text),
		Language::Rust => extract_rust(text),
		Language::TypeScript => extract_ts_js(text),
		Language::Cpp => extract_cpp(text),
		Language::Java => extract_java(text),
		Language::Generic => extract_generic(text),
	}
}

/// Computes the 0-based character column of byte offset `byte_at` within
/// `line`.
fn char_col(line: &str, byte_at: usize) -> u32 {
	line[..byte_at.min(line.len())].chars().count() as u32
}

/// Counts leading indentation columns (tabs count as 4).
fn indent_cols(s: &str) -> usize {
	let mut cols = 0;
	for b in s.bytes() {
		match b {
			b' ' => cols += 1,
			b'\t' => cols += 4,
			_ => break,
		}
	}
	cols
}

/// Extracts an identifier starting at `s` (returns the identifier slice).
fn ident_prefix(s: &str) -> &str {
	let end = s
		.char_indices()
		.find(|&(i, c)| {
			if i == 0 {
				!(c.is_alphabetic() || c == '_' || c == '$')
			} else {
				!(c.is_alphanumeric() || c == '_' || c == '$')
			}
		})
		.map_or(s.len(), |(i, _)| i);
	&s[..end]
}

/// Finds the byte offset of `sub` inside `line` starting from `from`.
fn find_col(line: &str, from: usize, sub: &str) -> u32 {
	line[from..]
		.find(sub)
		.map_or_else(|| char_col(line, from), |off| char_col(line, from + off))
}

/// Updates a brace-depth container stack for `{` and `}` on a line (ignoring
/// comments and simple string literals).
const fn brace_delta(line: &str) -> i32 {
	let mut delta = 0i32;
	let bytes = line.as_bytes();
	let mut i = 0;
	let mut quote: Option<u8> = None;
	while i < bytes.len() {
		let b = bytes[i];
		if let Some(q) = quote {
			if b == b'\\' {
				i += 2;
				continue;
			}
			if b == q {
				quote = None;
			}
			i += 1;
			continue;
		}
		if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
			break;
		}
		if b == b'"' || b == b'\'' || b == b'`' {
			quote = Some(b);
		} else if b == b'{' {
			delta += 1;
		} else if b == b'}' {
			delta -= 1;
		}
		i += 1;
	}
	delta
}

/// Strips leading modifiers from a declaration line and returns `(keyword,
/// rest, rest_byte_offset)`.
fn strip_leads<'a>(line: &'a str, leads: &[&str]) -> Option<(&'a str, &'a str, usize)> {
	let trimmed = line.trim_start();
	let base = line.len() - trimmed.len();
	let mut pos = base;
	loop {
		let rem = &line[pos..];
		let rem_trimmed = rem.trim_start();
		pos += rem.len() - rem_trimmed.len();
		if pos >= line.len() {
			return None;
		}
		// Match `pub(...)` visibility specifiers as a single lead token.
		if let Some(after_pub) = line[pos..].strip_prefix("pub(")
			&& let Some(close) = after_pub.find(')')
		{
			pos += 4 + close + 1;
			continue;
		}
		// Match `extern "C"` as two lead tokens.
		if let Some(after_ext) = line[pos..].strip_prefix("extern")
			&& after_ext.starts_with(char::is_whitespace)
		{
			pos += 6;
			let after = line[pos..].trim_start();
			let ws = line[pos..].len() - after.len();
			if let Some(quoted) = after.strip_prefix('"')
				&& let Some(endq) = quoted.find('"')
			{
				pos += ws + 1 + endq + 1;
			}
			continue;
		}
		let tok_end = line[pos..]
			.find(char::is_whitespace)
			.unwrap_or(line.len() - pos);
		let tok = &line[pos..pos + tok_end];
		if leads.contains(&tok) {
			pos += tok_end;
			continue;
		}
		let after_tok = pos + tok_end;
		let rest = line[after_tok..].trim_start();
		let rest_offset = line.len() - rest.len();
		return Some((tok, rest, rest_offset));
	}
}

fn extract_rust(text: &str) -> Vec<DocumentSymbol> {
	const LEADS: &[&str] = &["pub", "async", "unsafe", "const", "default"];
	let mut out = Vec::new();
	let mut depth = 0i32;
	let mut containers: Vec<(i32, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		let line_delta = brace_delta(line);

		if !trimmed.is_empty()
			&& !trimmed.starts_with("//")
			&& !trimmed.starts_with("/*")
			&& !trimmed.starts_with('*')
			&& !trimmed.starts_with('#')
		{
			let container = containers.last().map(|(_, n)| n.clone());
			let in_container = !containers.is_empty();
			// Only index top-level items (depth == 0) and direct container members
			// (depth == container_depth).
			let allowed_depth = containers.last().map_or(0, |(d, _)| *d);
			if depth <= allowed_depth
				&& let Some((tok, rest, rest_off)) = strip_leads(line, LEADS)
			{
				let word = tok.split_once('<').map_or(tok, |(w, _)| w);
				let mut pushed_container: Option<String> = None;
				let sym = match word {
					"fn" => {
						let name = ident_prefix(rest);
						(!name.is_empty()).then(|| DocumentSymbol {
							kind: if in_container {
								SymbolKind::Method
							} else {
								SymbolKind::Function
							},
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					"struct" | "enum" | "trait" | "mod" | "type" | "union" => {
						let name = ident_prefix(rest);
						let kind = match word {
							"struct" => SymbolKind::Struct,
							"enum" => SymbolKind::Enum,
							"trait" => SymbolKind::Trait,
							"mod" => SymbolKind::Module,
							"type" => SymbolKind::Type,
							_ => SymbolKind::Union,
						};
						if !name.is_empty() && matches!(word, "trait" | "mod") && line.contains('{') {
							pushed_container = Some(name.to_owned());
						}
						(!name.is_empty()).then(|| DocumentSymbol {
							kind,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					"impl" => {
						// Strip leading generic parameters like `<T: Clone> ` on
						// `impl<T> Foo`.
						let target = strip_leading_generics(rest);
						let name = target
							.split(['{', ';'])
							.next()
							.unwrap_or_default()
							.split(" where ")
							.next()
							.unwrap_or_default()
							.trim();
						if name.is_empty() {
							None
						} else {
							if line.contains('{') || line_delta > 0 {
								pushed_container = Some(format!("impl {name}"));
							}
							Some(DocumentSymbol {
								kind: SymbolKind::Impl,
								name: name.to_owned(),
								container,
								line: idx as u32,
								column: find_col(line, rest_off, name),
							})
						}
					},
					"macro_rules!" => {
						let name = ident_prefix(rest);
						(!name.is_empty()).then(|| DocumentSymbol {
							kind: SymbolKind::Macro,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					"static" => {
						let rest2 = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
						let name = ident_prefix(rest2);
						(!name.is_empty()).then(|| DocumentSymbol {
							kind: SymbolKind::Static,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: find_col(line, rest_off, name),
						})
					},
					_ => {
						// `const FOO: ...` (where `const` was stripped as a lead
						// token, wait: handle `pub const FOO: Type = ...` when
						// `const` is followed by `NAME:`).
						if trimmed.starts_with("const ") || trimmed.contains(" const ") {
							let name = ident_prefix(tok);
							if !name.is_empty() && rest.starts_with(':') || tok.ends_with(':') {
								let clean = tok.trim_end_matches(':');
								(!clean.is_empty()
									&& clean.chars().all(|c| c.is_alphanumeric() || c == '_'))
								.then(|| DocumentSymbol {
									kind: SymbolKind::Const,
									name: clean.to_owned(),
									container,
									line: idx as u32,
									column: find_col(line, 0, clean),
								})
							} else {
								None
							}
						} else {
							None
						}
					},
				};
				if let Some(s) = sym {
					out.push(s);
				}
				if let Some(cname) = pushed_container
					&& depth + line_delta > depth
				{
					containers.push((depth + line_delta, cname));
				}
			}
		}

		depth = (depth + line_delta).max(0);
		while containers.last().is_some_and(|(d, _)| depth < *d) {
			containers.pop();
		}
	}
	out
}

fn strip_leading_generics(s: &str) -> &str {
	let s = s.trim_start();
	if !s.starts_with('<') {
		return s;
	}
	let mut depth = 0usize;
	for (i, ch) in s.char_indices() {
		match ch {
			'<' => depth += 1,
			'>' => {
				depth = depth.saturating_sub(1);
				if depth == 0 {
					return s[i + 1..].trim_start();
				}
			},
			_ => {},
		}
	}
	s
}

fn extract_ts_js(text: &str) -> Vec<DocumentSymbol> {
	const LEADS: &[&str] = &[
		"export",
		"default",
		"declare",
		"abstract",
		"async",
		"public",
		"private",
		"protected",
		"readonly",
		"static",
		"override",
	];
	let mut out = Vec::new();
	let mut depth = 0i32;
	let mut containers: Vec<(i32, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		let line_delta = brace_delta(line);

		if !trimmed.is_empty()
			&& !trimmed.starts_with("//")
			&& !trimmed.starts_with("/*")
			&& !trimmed.starts_with('*')
		{
			let container = containers.last().map(|(_, n)| n.clone());
			let allowed_depth = containers.last().map_or(0, |(d, _)| *d);
			if depth <= allowed_depth
				&& let Some((tok, rest, rest_off)) = strip_leads(line, LEADS)
			{
				let mut pushed_container: Option<String> = None;
				let sym = match tok {
					"function" => {
						let rest = rest.trim_start_matches('*').trim_start();
						let name = ident_prefix(rest);
						(!name.is_empty()).then(|| DocumentSymbol {
							kind: SymbolKind::Function,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: find_col(line, rest_off, name),
						})
					},
					"class" | "interface" | "type" | "enum" | "namespace" => {
						let name = ident_prefix(rest);
						let kind = match tok {
							"class" => SymbolKind::Class,
							"interface" => SymbolKind::Interface,
							"type" => SymbolKind::Type,
							"enum" => SymbolKind::Enum,
							_ => SymbolKind::Namespace,
						};
						if !name.is_empty() && matches!(tok, "class" | "interface" | "namespace") {
							pushed_container = Some(name.to_owned());
						}
						(!name.is_empty()).then(|| DocumentSymbol {
							kind,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					"const" | "let" | "var" if depth == 0 => {
						let name = ident_prefix(rest);
						if !name.is_empty()
							&& (rest.contains("=>")
								|| rest.contains("function")
								|| trimmed.starts_with("export "))
						{
							let kind = if rest.contains("=>") || rest.contains("function") {
								SymbolKind::Function
							} else {
								SymbolKind::Const
							};
							Some(DocumentSymbol {
								kind,
								name: name.to_owned(),
								container,
								line: idx as u32,
								column: char_col(line, rest_off),
							})
						} else {
							None
						}
					},
					_ if !containers.is_empty() => {
						// Class/interface method: `methodName(args)` or `get prop()`.
						let candidate = if matches!(tok, "get" | "set") {
							ident_prefix(rest)
						} else {
							ident_prefix(tok)
						};
						let is_control = matches!(
							candidate,
							"if" | "for" | "while" | "switch" | "catch" | "return" | "new" | "super"
						);
						let looks_like_method = !candidate.is_empty()
							&& !is_control
							&& (tok.contains('(') || rest.starts_with('(') || rest.starts_with('<'));
						looks_like_method.then(|| DocumentSymbol {
							kind: SymbolKind::Method,
							name: candidate.to_owned(),
							container,
							line: idx as u32,
							column: find_col(line, 0, candidate),
						})
					},
					_ => None,
				};
				if let Some(s) = sym {
					out.push(s);
				}
				if let Some(cname) = pushed_container
					&& depth + line_delta > depth
				{
					containers.push((depth + line_delta, cname));
				}
			}
		}

		depth = (depth + line_delta).max(0);
		while containers.last().is_some_and(|(d, _)| depth < *d) {
			containers.pop();
		}
	}
	out
}

fn extract_python(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	let mut containers: Vec<(usize, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		if trimmed.is_empty() || trimmed.starts_with('#') {
			continue;
		}
		let ind = indent_cols(line);
		while containers.last().is_some_and(|(c_ind, _)| ind <= *c_ind) {
			containers.pop();
		}
		if let Some((tok, rest, rest_off)) = strip_leads(line, &["async"]) {
			match tok {
				"class" => {
					let name = ident_prefix(rest);
					if !name.is_empty() {
						let container = containers.last().map(|(_, n)| n.clone());
						out.push(DocumentSymbol {
							kind: SymbolKind::Class,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						});
						containers.push((ind, name.to_owned()));
					}
				},
				"def" => {
					let name = ident_prefix(rest);
					if !name.is_empty() && ind <= 8 {
						let container = containers.last().map(|(_, n)| n.clone());
						let kind = if container.is_some() {
							SymbolKind::Method
						} else {
							SymbolKind::Function
						};
						out.push(DocumentSymbol {
							kind,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						});
					}
				},
				_ => {},
			}
		}
	}
	out
}

fn extract_go(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		if line.starts_with([' ', '\t']) || line.is_empty() || line.starts_with("//") {
			continue;
		}
		if let Some(rest) = line.strip_prefix("func ") {
			let rest = rest.trim_start();
			if let Some(after_paren) = rest.strip_prefix('(') {
				// Method with receiver: `func (r *Server) Serve(ctx
				// context.Context)`
				if let Some(close) = after_paren.find(')') {
					let recv = after_paren[..close].trim();
					let recv_type = recv
						.split_whitespace()
						.last()
						.unwrap_or(recv)
						.trim_start_matches('*');
					let after = after_paren[close + 1..].trim_start();
					let name = ident_prefix(after);
					if !name.is_empty() {
						out.push(DocumentSymbol {
							kind:      SymbolKind::Method,
							name:      name.to_owned(),
							container: (!recv_type.is_empty()).then(|| recv_type.to_owned()),
							line:      idx as u32,
							column:    find_col(line, line.len() - after.len(), name),
						});
					}
				}
			} else {
				let name = ident_prefix(rest);
				if !name.is_empty() {
					out.push(DocumentSymbol {
						kind:      SymbolKind::Function,
						name:      name.to_owned(),
						container: None,
						line:      idx as u32,
						column:    find_col(line, 5, name),
					});
				}
			}
		} else if let Some(rest) = line.strip_prefix("type ") {
			let rest = rest.trim_start();
			let name = ident_prefix(rest);
			if !name.is_empty() {
				let after = rest[name.len()..].trim_start();
				let kind = if after.starts_with("struct") {
					SymbolKind::Struct
				} else if after.starts_with("interface") {
					SymbolKind::Interface
				} else {
					SymbolKind::Type
				};
				out.push(DocumentSymbol {
					kind,
					name: name.to_owned(),
					container: None,
					line: idx as u32,
					column: find_col(line, 5, name),
				});
			}
		}
	}
	out
}

fn extract_cpp(text: &str) -> Vec<DocumentSymbol> {
	const LEADS: &[&str] = &["static", "inline", "constexpr", "extern", "virtual", "explicit"];
	let mut out = Vec::new();
	let mut depth = 0i32;
	let mut containers: Vec<(i32, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		let line_delta = brace_delta(line);

		if !trimmed.is_empty()
			&& !trimmed.starts_with("//")
			&& !trimmed.starts_with("/*")
			&& !trimmed.starts_with('*')
			&& !trimmed.starts_with('#')
		{
			let container = containers.last().map(|(_, n)| n.clone());
			let allowed_depth = containers.last().map_or(0, |(d, _)| *d);
			if depth <= allowed_depth
				&& let Some((tok, rest, rest_off)) = strip_leads(line, LEADS)
			{
				let mut pushed_container: Option<String> = None;
				let sym = match tok {
					"struct" | "class" | "enum" | "union" | "namespace" => {
						let rest = rest.strip_prefix("class ").map_or(rest, str::trim_start);
						let name = ident_prefix(rest);
						let kind = match tok {
							"struct" => SymbolKind::Struct,
							"class" => SymbolKind::Class,
							"enum" => SymbolKind::Enum,
							"union" => SymbolKind::Union,
							_ => SymbolKind::Namespace,
						};
						if !name.is_empty() && matches!(tok, "struct" | "class" | "namespace") {
							pushed_container = Some(name.to_owned());
						}
						(!name.is_empty()).then(|| DocumentSymbol {
							kind,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: find_col(line, rest_off, name),
						})
					},
					"using" if rest.contains('=') => {
						let name = ident_prefix(rest);
						(!name.is_empty()).then(|| DocumentSymbol {
							kind: SymbolKind::Type,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					_ if depth == 0 && !trimmed.ends_with(';') => {
						// Top-level C/C++ function definition: `ret_type name(args)
						// {`
						extract_c_fn(line, idx as u32, container)
					},
					_ => None,
				};
				if let Some(s) = sym {
					out.push(s);
				}
				if let Some(cname) = pushed_container
					&& depth + line_delta > depth
				{
					containers.push((depth + line_delta, cname));
				}
			}
		}

		depth = (depth + line_delta).max(0);
		while containers.last().is_some_and(|(d, _)| depth < *d) {
			containers.pop();
		}
	}
	out
}

fn extract_c_fn(line: &str, line_num: u32, container: Option<String>) -> Option<DocumentSymbol> {
	let paren = line.find('(')?;
	let before = line[..paren].trim_end();
	if before.is_empty() || before.contains('=') {
		return None;
	}
	let name_start = before
		.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':')
		.len();
	let raw_name = &before[name_start..];
	// Must have a return type (or class qualifier) before the name.
	if name_start == 0 && !raw_name.contains("::") {
		return None;
	}
	let name = raw_name.rsplit("::").next().unwrap_or(raw_name);
	if name.is_empty()
		|| matches!(name, "if" | "for" | "while" | "switch" | "return" | "sizeof" | "catch")
	{
		return None;
	}
	Some(DocumentSymbol {
		kind: SymbolKind::Function,
		name: name.to_owned(),
		container,
		line: line_num,
		column: find_col(line, name_start, name),
	})
}

fn extract_java(text: &str) -> Vec<DocumentSymbol> {
	const LEADS: &[&str] = &[
		"public",
		"private",
		"protected",
		"static",
		"final",
		"abstract",
		"sealed",
		"non-sealed",
		"synchronized",
		"default",
		"native",
		"strictfp",
	];
	let mut out = Vec::new();
	let mut depth = 0i32;
	let mut containers: Vec<(i32, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		let line_delta = brace_delta(line);

		if !trimmed.is_empty()
			&& !trimmed.starts_with("//")
			&& !trimmed.starts_with("/*")
			&& !trimmed.starts_with('*')
			&& !trimmed.starts_with('@')
		{
			let container = containers.last().map(|(_, n)| n.clone());
			let allowed_depth = containers.last().map_or(0, |(d, _)| *d);
			if depth <= allowed_depth
				&& let Some((tok, rest, rest_off)) = strip_leads(line, LEADS)
			{
				let mut pushed_container: Option<String> = None;
				let sym = match tok {
					"class" | "interface" | "enum" | "record" => {
						let name = ident_prefix(rest);
						let kind = match tok {
							"interface" => SymbolKind::Interface,
							"enum" => SymbolKind::Enum,
							_ => SymbolKind::Class,
						};
						if !name.is_empty() {
							pushed_container = Some(name.to_owned());
						}
						(!name.is_empty()).then(|| DocumentSymbol {
							kind,
							name: name.to_owned(),
							container,
							line: idx as u32,
							column: char_col(line, rest_off),
						})
					},
					_ if !containers.is_empty()
						&& line.contains('(')
						&& !trimmed.starts_with("return ") =>
					{
						extract_c_fn(line, idx as u32, container).map(|mut s| {
							s.kind = SymbolKind::Method;
							s
						})
					},
					_ => None,
				};
				if let Some(s) = sym {
					out.push(s);
				}
				if let Some(cname) = pushed_container
					&& depth + line_delta > depth
				{
					containers.push((depth + line_delta, cname));
				}
			}
		}

		depth = (depth + line_delta).max(0);
		while containers.last().is_some_and(|(d, _)| depth < *d) {
			containers.pop();
		}
	}
	out
}

fn extract_markdown(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	let mut fenced = false;
	let mut stack: Vec<(usize, String)> = Vec::new();

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
			fenced = !fenced;
			continue;
		}
		if fenced {
			continue;
		}
		let hashes = line.bytes().take_while(|&b| b == b'#').count();
		if hashes == 0 || hashes > 6 || !line[hashes..].starts_with(' ') {
			continue;
		}
		let after = &line[hashes..];
		let name = after.trim().trim_end_matches('#').trim();
		if name.is_empty() {
			continue;
		}
		while stack.last().is_some_and(|(lvl, _)| *lvl >= hashes) {
			stack.pop();
		}
		let container = stack.last().map(|(_, n)| n.clone());
		out.push(DocumentSymbol {
			kind: SymbolKind::Heading,
			name: name.to_owned(),
			container,
			line: idx as u32,
			column: find_col(line, hashes, name),
		});
		stack.push((hashes, name.to_owned()));
	}
	out
}

fn extract_toml(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	let mut section: Option<String> = None;

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim();
		if trimmed.is_empty() || trimmed.starts_with('#') {
			continue;
		}
		if trimmed.starts_with('[') {
			let is_array = trimmed.starts_with("[[");
			let inner = trimmed
				.trim_start_matches('[')
				.split(']')
				.next()
				.unwrap_or_default()
				.trim();
			if !inner.is_empty() {
				let _ = is_array;
				section = Some(inner.to_owned());
				out.push(DocumentSymbol {
					kind:      SymbolKind::Section,
					name:      inner.to_owned(),
					container: None,
					line:      idx as u32,
					column:    find_col(line, 0, inner),
				});
			}
		} else if !line.starts_with([' ', '\t'])
			&& let Some((key, _)) = trimmed.split_once('=')
		{
			let key = key.trim().trim_matches('"');
			if !key.is_empty() {
				out.push(DocumentSymbol {
					kind:      SymbolKind::Key,
					name:      key.to_owned(),
					container: section.clone(),
					line:      idx as u32,
					column:    find_col(line, 0, key),
				});
			}
		}
	}
	out
}

fn extract_json(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	let mut depth = 0i32;
	let mut parent_key: Option<String> = None;

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		if (depth == 1 || depth == 2)
			&& trimmed.starts_with('"')
			&& let Some(end_q) = trimmed[1..].find('"')
		{
			let key = &trimmed[1..=end_q];
			let rest = trimmed[2 + end_q..].trim_start();
			if rest.starts_with(':') && !key.is_empty() {
				let container = if depth == 2 { parent_key.clone() } else { None };
				if depth == 1 {
					parent_key = Some(key.to_owned());
				}
				out.push(DocumentSymbol {
					kind: SymbolKind::Key,
					name: key.to_owned(),
					container,
					line: idx as u32,
					column: find_col(line, 0, key),
				});
			}
		}
		depth = (depth + brace_delta(line)).max(0);
		if depth <= 1 && trimmed.starts_with('}') {
			parent_key = None;
		}
	}
	out
}

fn extract_yaml(text: &str) -> Vec<DocumentSymbol> {
	let mut out = Vec::new();
	let mut top_key: Option<String> = None;

	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let trimmed = line.trim_start();
		if trimmed.is_empty()
			|| trimmed.starts_with('#')
			|| trimmed.starts_with("---")
			|| trimmed.starts_with("...")
			|| trimmed.starts_with('-')
		{
			continue;
		}
		let ind = indent_cols(line);
		if ind > 2 {
			continue;
		}
		if let Some((key, rest)) = trimmed.split_once(':')
			&& (rest.is_empty() || rest.starts_with(' '))
		{
			let key = key.trim().trim_matches(['"', '\'']);
			if !key.is_empty() {
				let container = if ind == 0 {
					top_key = Some(key.to_owned());
					None
				} else {
					top_key.clone()
				};
				out.push(DocumentSymbol {
					kind: SymbolKind::Key,
					name: key.to_owned(),
					container,
					line: idx as u32,
					column: find_col(line, 0, key),
				});
			}
		}
	}
	out
}

fn extract_generic(text: &str) -> Vec<DocumentSymbol> {
	const WORDS: &[(&str, SymbolKind)] = &[
		("fn", SymbolKind::Function),
		("struct", SymbolKind::Struct),
		("enum", SymbolKind::Enum),
		("trait", SymbolKind::Trait),
		("impl", SymbolKind::Impl),
		("mod", SymbolKind::Module),
		("type", SymbolKind::Type),
		("union", SymbolKind::Union),
		("macro_rules!", SymbolKind::Macro),
		("function", SymbolKind::Function),
		("class", SymbolKind::Class),
		("interface", SymbolKind::Interface),
		("def", SymbolKind::Function),
		("func", SymbolKind::Function),
	];
	const LEADS: &[&str] = &[
		"pub",
		"export",
		"default",
		"async",
		"unsafe",
		"const",
		"static",
		"abstract",
		"public",
		"private",
		"protected",
		"final",
		"declare",
	];
	let mut out = Vec::new();
	for (idx, raw) in text.lines().take(MAX_LINES).enumerate() {
		if out.len() >= MAX_SYMBOLS_PER_FILE {
			break;
		}
		let line = raw.trim_end_matches('\r');
		let indent = indent_cols(line);
		let trimmed = line.trim_start();
		if indent > 4 || trimmed.starts_with(['/', '#', '*', '-']) {
			continue;
		}
		let Some((tok, rest, rest_off)) = strip_leads(line, LEADS) else {
			continue;
		};
		let word = tok.split_once('<').map_or(tok, |(w, _)| w);
		let Some(&(_, kind)) = WORDS.iter().find(|(w, _)| *w == word) else {
			continue;
		};
		let name = if kind == SymbolKind::Impl {
			rest
				.split(['{', ';'])
				.next()
				.unwrap_or_default()
				.trim()
				.to_owned()
		} else {
			ident_prefix(rest).to_owned()
		};
		if !name.is_empty() {
			out.push(DocumentSymbol {
				kind,
				name,
				container: None,
				line: idx as u32,
				column: char_col(line, rest_off),
			});
		}
	}
	out
}

/// Fuzzy-scores `symbol` against `query`, returning `None` when it does not
/// match.
pub fn score_symbol(query: &str, symbol: &DocumentSymbol) -> Option<i32> {
	let q = query.trim();
	if q.is_empty() {
		return Some(0);
	}
	// Try matching the symbol's name first (highest weight).
	if let Some(score) = fuzzy_score(q, &symbol.name) {
		return Some(score + 100);
	}
	// Otherwise try `container::name` so queries like `Foo::bar` work.
	if let Some(container) = &symbol.container {
		let qualified = format!("{container}::{}", symbol.name);
		if let Some(score) = fuzzy_score(q, &qualified) {
			return Some(score);
		}
	}
	None
}

/// Fuzzy subsequence score for `query` against `candidate` (case-insensitive,
/// favoring exact matches, prefixes, word/camelCase boundaries and consecutive
/// runs).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
	if query.is_empty() {
		return Some(0);
	}
	let q_chars: Vec<char> = query.chars().collect();
	let c_chars: Vec<char> = candidate.chars().collect();
	if q_chars.len() > c_chars.len() {
		return None;
	}
	let mut qi = 0usize;
	let mut score = 0i32;
	let mut consecutive = 0i32;
	let mut prev_match: Option<usize> = None;

	for (ci, &ch) in c_chars.iter().enumerate() {
		let qch = q_chars[qi];
		let exact = ch == qch;
		let folded = ch.eq_ignore_ascii_case(&qch);
		if exact || folded {
			score += 10;
			if exact {
				score += 2;
			}
			if ci == 0 {
				score += 25;
			} else {
				let prev = c_chars[ci - 1];
				let boundary = prev == '_'
					|| prev == '-'
					|| prev == ':'
					|| prev == '.'
					|| prev == ' '
					|| prev == '/'
					|| (prev.is_lowercase() && ch.is_uppercase());
				if boundary {
					score += 18;
				}
			}
			if prev_match.is_some_and(|p| p + 1 == ci) {
				consecutive += 1;
				score += 8 * consecutive.min(6);
			} else {
				consecutive = 0;
			}
			prev_match = Some(ci);
			qi += 1;
			if qi == q_chars.len() {
				break;
			}
		}
	}

	if qi < q_chars.len() {
		return None;
	}
	if candidate.eq_ignore_ascii_case(query) {
		score += 60;
	}
	// Prefer shorter names on ties.
	score -= (c_chars.len() as i32 - q_chars.len() as i32).min(40);
	Some(score)
}

#[cfg(native)]
pub use native::index_workspace;

#[cfg(native)]
mod native {
	use std::{
		io::{self, Read},
		path::Path,
		sync::atomic::{AtomicBool, Ordering::Relaxed},
	};

	use parking_lot::Mutex;
	use aiden_thread::Qos;
	use aiden_vcs::Repo;

	use super::{
		DocumentSymbolProvider, HeuristicSymbolProvider, Language, WorkspaceSymbol, score_symbol,
	};
	use crate::{
		index::{self, Ignore, IgnoreFactory, PathIndex, WalkOpts},
		proto::{join, rel_of},
		search::{MAX_FILE, MAX_PATHS},
	};

	const SNIFF: usize = 8192;
	const JOB_FILES: usize = 32;
	/// Default maximum number of ranked workspace symbols returned.
	pub const DEFAULT_LIMIT: usize = 200;

	/// Walks `root` in parallel, extracts document symbols across source files,
	/// filters and ranks them against `query`, returning at most `limit`
	/// results (highest score first).
	pub fn index_workspace(
		root: &Path,
		query: &str,
		limit: usize,
		cancel: &AtomicBool,
	) -> io::Result<Vec<WorkspaceSymbol>> {
		index_workspace_with(root, query, limit, cancel, &HeuristicSymbolProvider)
	}

	/// Same as [`index_workspace`] with an explicit [`DocumentSymbolProvider`].
	pub fn index_workspace_with(
		root: &Path,
		query: &str,
		limit: usize,
		cancel: &AtomicBool,
		provider: &dyn DocumentSymbolProvider,
	) -> io::Result<Vec<WorkspaceSymbol>> {
		let _span = tracing::debug_span!("workspace_symbols", root = %root.display()).entered();
		let limit = if limit == 0 { DEFAULT_LIMIT } else { limit };
		let repo = repo_of(root);
		let excluding = move || -> Ignore {
			let Some((mut excludes, prefix)) = repo
				.as_ref()
				.and_then(|(git, prefix)| Some((git.excludes().ok()?, prefix.clone())))
			else {
				return Box::new(|_: &[u8], _: bool| false);
			};
			let mut path = Vec::new();
			Box::new(move |rel: &[u8], is_dir: bool| {
				path.clear();
				path.extend_from_slice(&prefix);
				path.extend_from_slice(rel);
				excludes.is_ignored(&path, is_dir)
			})
		};
		let ignore: &IgnoreFactory = &excluding;
		let opts =
			WalkOpts { hidden: false, search_ignored: false, cap: MAX_PATHS };
		let mut files: Vec<Vec<u8>> = Vec::new();
		let mut seen = 0usize;
		index::build(root, opts, Some(ignore), cancel, &mut |idx: &PathIndex| {
			for i in seen..idx.len() {
				if !idx.is_dir(i) {
					let rel = idx.path(i);
					let rel_str = String::from_utf8_lossy(rel);
					if Language::from_path(&rel_str).is_workspace_indexable() {
						files.push(rel.to_vec());
					}
				}
			}
			seen = idx.len();
		})?;
		if cancel.load(Relaxed) {
			return Ok(Vec::new());
		}

		let hits: Mutex<Vec<WorkspaceSymbol>> = Mutex::new(Vec::new());
		aiden_thread::pool(Qos::User).scope(|s| {
			for chunk in files.chunks(JOB_FILES) {
				let hits = &hits;
				s.spawn(move |_| {
					let mut bytes = Vec::new();
					let mut local = Vec::new();
					for rel in chunk {
						if cancel.load(Relaxed) {
							return;
						}
						let full = join(root, rel);
						let Ok(file) = std::fs::File::open(&full) else {
							continue;
						};
						let Ok(meta) = file.metadata() else {
							continue;
						};
						if !meta.is_file() || meta.len() > MAX_FILE {
							continue;
						}
						bytes.clear();
						if file.take(MAX_FILE + 1).read_to_end(&mut bytes).is_err() {
							continue;
						}
						let head = &bytes[..bytes.len().min(SNIFF)];
						if bytes.len() as u64 > MAX_FILE || memchr::memchr(0, head).is_some() {
							continue;
						}
						let Ok(text) = std::str::from_utf8(&bytes) else {
							continue;
						};
						let rel_str = String::from_utf8_lossy(rel);
						for symbol in provider.extract(&rel_str, text) {
							if let Some(score) = score_symbol(query, &symbol) {
								local.push(WorkspaceSymbol {
									path: rel_str.as_ref().to_owned(),
									symbol,
									score,
								});
							}
						}
					}
					if !local.is_empty() {
						hits.lock().extend(local);
					}
				});
			}
		});

		let mut results = hits.into_inner();
		results.sort_by(|a, b| {
			b.score
				.cmp(&a.score)
				.then_with(|| a.symbol.name.len().cmp(&b.symbol.name.len()))
				.then_with(|| a.path.cmp(&b.path))
				.then_with(|| a.symbol.line.cmp(&b.symbol.line))
		});
		results.truncate(limit);
		Ok(results)
	}

	fn repo_of(root: &Path) -> Option<(std::sync::Arc<aiden_vcs::git::GitRepo>, Vec<u8>)> {
		let Ok(Some(Repo::Git(git))) = aiden_vcs::detect(root) else {
			return None;
		};
		let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
		let mut prefix =
			rel_of(git.root(), root).or_else(|| rel_of(&canonical(git.root()), &canonical(root)))?;
		if !prefix.is_empty() {
			prefix.push(b'/');
		}
		Some((git, prefix))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extracts_rust_nested_methods_with_containers_and_columns() {
		let src = "\
pub struct Engine {
	count: usize,
}

impl Engine {
	pub fn run_query(&self) {
		fn inner_local() {}
	}
}

pub(crate) async fn start_server() {}
";
		let syms = extract_document_symbols("src/engine.rs", src);
		assert_eq!(syms, vec![
			DocumentSymbol {
				kind:      SymbolKind::Struct,
				name:      String::from("Engine"),
				container: None,
				line:      0,
				column:    11,
			},
			DocumentSymbol {
				kind:      SymbolKind::Impl,
				name:      String::from("Engine"),
				container: None,
				line:      4,
				column:    5,
			},
			DocumentSymbol {
				kind:      SymbolKind::Method,
				name:      String::from("run_query"),
				container: Some(String::from("impl Engine")),
				line:      5,
				column:    8,
			},
			DocumentSymbol {
				kind:      SymbolKind::Function,
				name:      String::from("start_server"),
				container: None,
				line:      10,
				column:    20,
			},
		]);
	}

	#[test]
	fn extracts_ts_python_go_markdown_and_toml_symbols() {
		let ts = "export interface User { id: string }\nexport class Store {\n  fetchUser(id: \
		          string) {}\n}\nexport const buildApp = () => {};\n";
		let ts_syms = extract_document_symbols("app.ts", ts);
		assert!(
			ts_syms
				.iter()
				.any(|s| s.kind == SymbolKind::Interface && s.name == "User")
		);
		assert!(ts_syms.iter().any(|s| {
			s.kind == SymbolKind::Method
				&& s.name == "fetchUser"
				&& s.container.as_deref() == Some("Store")
		}));
		assert!(
			ts_syms
				.iter()
				.any(|s| s.kind == SymbolKind::Function && s.name == "buildApp")
		);

		let py =
			"class Worker:\n    async def process(self):\n        pass\n\ndef top_level():\n    \
			 pass\n";
		let py_syms = extract_document_symbols("worker.py", py);
		assert!(py_syms.iter().any(|s| {
			s.kind == SymbolKind::Method
				&& s.name == "process"
				&& s.container.as_deref() == Some("Worker")
		}));
		assert!(
			py_syms
				.iter()
				.any(|s| s.kind == SymbolKind::Function && s.name == "top_level")
		);

		let go = "type Server struct{}\nfunc (s *Server) Listen() {}\nfunc main() {}\n";
		let go_syms = extract_document_symbols("main.go", go);
		assert!(
			go_syms
				.iter()
				.any(|s| s.kind == SymbolKind::Struct && s.name == "Server")
		);
		assert!(go_syms.iter().any(|s| {
			s.kind == SymbolKind::Method
				&& s.name == "Listen"
				&& s.container.as_deref() == Some("Server")
		}));

		let toml = "[package]\nname = \"aiden\"\n\n[dependencies]\nregex = \"1\"\n";
		let toml_syms = extract_document_symbols("Cargo.toml", toml);
		assert!(
			toml_syms
				.iter()
				.any(|s| s.kind == SymbolKind::Section && s.name == "package")
		);
		assert!(toml_syms.iter().any(|s| {
			s.kind == SymbolKind::Key
				&& s.name == "regex"
				&& s.container.as_deref() == Some("dependencies")
		}));
	}

	#[test]
	fn names_after_multibyte_characters_keep_their_char_columns() {
		// A byte order mark (common in files saved on Windows) or `·` right
		// before a name used to split the character in two and panic.
		let cpp = "\u{feff}TEST(Parser, Empty) {\n}\nint·main() {\n}\n";
		let got: Vec<_> = extract_document_symbols("parser_test.cpp", cpp)
			.into_iter()
			.map(|s| (s.name, s.line, s.column))
			.collect();
		assert_eq!(got, [("TEST".to_owned(), 0, 1), ("main".to_owned(), 2, 4)]);

		let go = "func  (c *Café) Listen() {}\n";
		let go_syms = extract_document_symbols("main.go", go);
		assert!(go_syms.iter().any(|s| s.name == "Listen" && s.column == 16));
	}

	#[cfg(native)]
	#[test]
	fn workspace_symbol_indexing_and_fuzzy_ranking() {
		let dir = tempfile::tempdir().expect("tempdir");
		std::fs::create_dir_all(dir.path().join("src")).expect("mkdir");
		std::fs::write(
			dir.path().join("src/search.rs"),
			"pub struct SearchEngine {}\nimpl SearchEngine {\n\tpub fn run_search(&self) {}\n}\n",
		)
		.expect("write");
		std::fs::write(dir.path().join("src/util.py"), "def serialize_echo():\n    pass\n")
			.expect("write");
		let hits =
			index_workspace(dir.path(), "SeEn", 50, &std::sync::atomic::AtomicBool::new(false))
				.expect("index");
		assert!(!hits.is_empty());
		assert_eq!(hits[0].symbol.name, "SearchEngine");
		assert_eq!(hits[0].path, "src/search.rs");
	}
}
