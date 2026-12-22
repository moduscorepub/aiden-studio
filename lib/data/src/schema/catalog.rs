//! Which schema describes a file: the one it declares, else the entry for
//! its name in `SchemaStore`'s catalog.

use std::path::{Component, Path, PathBuf};

use serde_json::Value as Json;

use crate::{Format, NodeId, Tree, Value, schema::SchemaError};

/// `SchemaStore`'s catalog of schemas by file name.
pub const CATALOG_URL: &str = "https://www.schemastore.org/api/json/catalog.json";

/// A catalog of schemas and the file names they describe.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
	entries: Vec<Entry>,
	/// Each entry's [`Entry::file_match`], braces expanded.
	globs:   Vec<Vec<Glob>>,
}

/// One schema of a [`Catalog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
	/// Its name (`tsconfig.json`).
	pub name:        String,
	/// What it describes.
	pub description: String,
	/// Where the schema is.
	pub url:         String,
	/// Glob patterns of the files it describes (`tsconfig.*.json`,
	/// `**/.github/workflows/*.yml`).
	pub file_match:  Vec<String>,
}

/// A `fileMatch` pattern ready to match.
#[derive(Clone, Debug)]
struct Glob {
	/// The pattern; one with a `/` matches the whole path (`**/` added in
	/// front unless it starts at the root), else the file name.
	pattern:  String,
	/// Whether it matches the whole path.
	path:     bool,
	/// A `!` pattern: files it matches are excluded.
	negative: bool,
	/// How many literal characters it has: more is more specific.
	literal:  usize,
}

impl Glob {
	fn new(pattern: &str) -> Self {
		let (negative, pattern) = pattern
			.strip_prefix('!')
			.map_or((false, pattern), |rest| (true, rest));
		let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
		let literal = pattern.chars().filter(|c| !matches!(c, '*' | '?')).count();
		let path = pattern.contains('/');
		let pattern = if path && !pattern.starts_with('/') && !pattern.starts_with("**/") {
			format!("**/{pattern}")
		} else {
			pattern.to_owned()
		};
		Self { pattern, path, negative, literal }
	}

	fn matches(&self, name: &str, full: &str) -> bool {
		glob(self.pattern.as_bytes(), if self.path { full } else { name }.as_bytes())
	}
}

impl Catalog {
	/// Reads a catalog in `SchemaStore`'s format.
	///
	/// # Errors
	///
	/// [`SchemaError::Invalid`] when `bytes` is not such a catalog.
	pub fn parse(bytes: &[u8]) -> Result<Self, SchemaError> {
		let json: Json = serde_json::from_slice(bytes)
			.map_err(|e| SchemaError::Invalid(format!("catalog: {e}")))?;
		let schemas = json
			.get("schemas")
			.and_then(Json::as_array)
			.ok_or_else(|| SchemaError::Invalid("catalog without a `schemas` list".to_owned()))?;
		let text = |v: &Json, key: &str| {
			v.get(key)
				.and_then(Json::as_str)
				.unwrap_or_default()
				.to_owned()
		};
		let mut catalog = Self::default();
		for schema in schemas {
			let url = text(schema, "url");
			if url.is_empty() {
				continue;
			}
			let file_match: Vec<String> = schema
				.get("fileMatch")
				.and_then(Json::as_array)
				.map_or_else(Vec::new, |list| {
					list
						.iter()
						.filter_map(Json::as_str)
						.map(str::to_owned)
						.collect()
				});
			let globs = file_match
				.iter()
				.flat_map(|p| expand_braces(p))
				.map(|p| Glob::new(&p))
				.collect();
			catalog.globs.push(globs);
			catalog.entries.push(Entry {
				name: text(schema, "name"),
				description: text(schema, "description"),
				url,
				file_match,
			});
		}
		Ok(catalog)
	}

	/// Its entries.
	pub fn entries(&self) -> &[Entry] {
		&self.entries
	}

	/// The entry describing the file at `path` (the most specific match).
	pub fn lookup(&self, path: &Path) -> Option<&Entry> {
		let name = path.file_name()?.to_str()?;
		let full = path.to_string_lossy().replace('\\', "/");
		let mut best: Option<(usize, usize)> = None;
		for (index, globs) in self.globs.iter().enumerate() {
			if globs.iter().any(|g| g.negative && g.matches(name, &full)) {
				continue;
			}
			let score = globs
				.iter()
				.filter(|g| !g.negative && g.matches(name, &full))
				.map(|g| g.literal)
				.max();
			if let Some(score) = score
				&& best.is_none_or(|(_, b)| score > b)
			{
				best = Some((index, score));
			}
		}
		best.map(|(index, _)| &self.entries[index])
	}
}

/// `pattern` with each `{a,b}` group expanded into one pattern per choice.
fn expand_braces(pattern: &str) -> Vec<String> {
	let Some(open) = pattern.find('{') else {
		return vec![pattern.to_owned()];
	};
	let Some(close) = pattern[open..].find('}').map(|c| c + open) else {
		return vec![pattern.to_owned()];
	};
	let (head, tail) = (&pattern[..open], &pattern[close + 1..]);
	pattern[open + 1..close]
		.split(',')
		.flat_map(|choice| expand_braces(&format!("{head}{choice}{tail}")))
		.collect()
}

/// Whether `text` matches glob `pattern`: `*` within a path segment, `**`
/// across them (`**/` also none), `?` one character but `/`.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
	match pattern {
		[] => text.is_empty(),
		[b'*', b'*', b'/', rest @ ..] => {
			glob(rest, text)
				|| text
					.iter()
					.enumerate()
					.any(|(i, &c)| c == b'/' && glob(rest, &text[i + 1..]))
		},
		[b'*', b'*', rest @ ..] => (0..=text.len()).any(|i| glob(rest, &text[i..])),
		[b'*', rest @ ..] => {
			for i in 0..=text.len() {
				if glob(rest, &text[i..]) {
					return true;
				}
				if text.get(i) == Some(&b'/') {
					break;
				}
			}
			false
		},
		[b'?', rest @ ..] => {
			let Some(&first) = text.first() else {
				return false;
			};
			// One whole UTF-8 character.
			let width = match first {
				0..0x80 => 1,
				0xf0.. => 4,
				0xe0.. => 3,
				_ => 2,
			};
			first != b'/' && text.len() >= width && glob(rest, &text[width..])
		},
		[c, rest @ ..] => text.first() == Some(c) && glob(rest, &text[1..]),
	}
}

/// The schema a document names for itself.
///
/// That is a `$schema` member of its root (JSON family, YAML), a
/// `# yaml-language-server: $schema=URL` comment (YAML), a `#:schema URL`
/// comment (TOML, as Taplo reads). A relative path resolves against `dir`,
/// the document's folder.
pub fn declared(tree: &Tree, text: &str, dir: Option<&Path>) -> Option<String> {
	let comment = match tree.format {
		Format::Yaml => text.lines().find_map(|line| {
			let rest = line.trim_start().strip_prefix('#')?.trim_start();
			let rest = rest.strip_prefix("yaml-language-server:")?.trim_start();
			Some(
				rest
					.strip_prefix("$schema=")?
					.split_whitespace()
					.next()
					.unwrap_or_default(),
			)
		}),
		Format::Toml => text.lines().find_map(|line| {
			let rest = line.trim_start().strip_prefix("#:schema")?;
			rest
				.starts_with(char::is_whitespace)
				.then(|| rest.trim())
				.filter(|s| !s.is_empty())
		}),
		_ => None,
	};
	let member = || {
		let root = tree.root();
		let doc = if tree.stream {
			*root.children.first()?
		} else {
			NodeId::ROOT
		};
		match &tree.node(tree.child(doc, "$schema")?).value {
			Value::Str(s) => Some(s.as_str()),
			_ => None,
		}
	};
	let named = match tree.format {
		Format::Json
		| Format::Jsonc
		| Format::Json5
		| Format::Jsonl
		| Format::Yaml
		| Format::Toml => comment.filter(|s| !s.is_empty()).or_else(member)?,
		_ => return None,
	};
	Some(absolute(named.trim(), dir))
}

/// `reference` as an absolute URL or path: URLs (`https:`, `file:`) and
/// absolute paths as written, relative paths against `dir`.
fn absolute(reference: &str, dir: Option<&Path>) -> String {
	if super::uri::has_scheme(reference) {
		return reference.to_owned();
	}
	let path = Path::new(reference);
	let Some(dir) = dir.filter(|_| path.is_relative()) else {
		return reference.to_owned();
	};
	let mut out = PathBuf::new();
	for component in dir.join(path).components() {
		match component {
			Component::CurDir => {},
			Component::ParentDir => {
				if !out.pop() {
					out.push("..");
				}
			},
			c => out.push(c),
		}
	}
	out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Key, Node};

	const CATALOG: &str = r#"{"schemas": [
		{"name": "JSON", "description": "any", "url": "https://x/json.json", "fileMatch": ["*.schema.json"]},
		{"name": "tsconfig", "description": "TypeScript", "url": "https://x/tsconfig.json",
		 "fileMatch": ["tsconfig.json", "tsconfig.*.json", "tsconfig-*.json", "jsconfig.json"]},
		{"name": "workflow", "description": "GitHub", "url": "https://x/workflow.json",
		 "fileMatch": ["**/.github/workflows/*.{yml,yaml}"]},
		{"name": "compose", "description": "Compose", "url": "https://x/compose.json",
		 "fileMatch": ["compose.y?ml", "docker-compose.*.yml"]},
		{"name": "cargo", "description": "Cargo", "url": "https://x/cargo.json", "fileMatch": ["Cargo.toml"]},
		{"name": "eslint", "description": "ESLint", "url": "https://x/eslint.json",
		 "fileMatch": [".eslintrc", "!**/node_modules/**/.eslintrc"]},
		{"name": "vscode", "description": "VS Code", "url": "https://x/vscode.json",
		 "fileMatch": [".vscode/settings.json"]},
		{"name": "any json", "description": "fallback", "url": "https://x/any.json", "fileMatch": ["*.json"]},
		{"name": "no files", "description": "", "url": "https://x/none.json"}
	]}"#;

	fn lookup(catalog: &Catalog, path: &str) -> Option<String> {
		catalog.lookup(Path::new(path)).map(|e| e.name.clone())
	}

	#[test]
	fn schema_catalog_lookup_prefers_the_most_specific_match() {
		let catalog = Catalog::parse(CATALOG.as_bytes()).unwrap();
		assert_eq!(catalog.entries().len(), 9);
		assert_eq!(catalog.entries()[1].file_match.len(), 4);
		for (path, name) in [
			("/w/web/tsconfig.json", Some("tsconfig")),
			("/w/web/tsconfig.build.json", Some("tsconfig")),
			("tsconfig-base.json", Some("tsconfig")),
			("/w/web/other.json", Some("any json")),
			("/w/a.schema.json", Some("JSON")),
			("/w/.github/workflows/ci.yml", Some("workflow")),
			("/w/.github/workflows/ci.yaml", Some("workflow")),
			("/w/.github/workflows/nested/ci.yml", None),
			("/w/workflows/ci.yml", None),
			("/w/compose.yaml", Some("compose")),
			("/w/compose.yml", None),
			("/w/docker-compose.dev.yml", Some("compose")),
			("/w/crates/data/Cargo.toml", Some("cargo")),
			("/w/.eslintrc", Some("eslint")),
			("/w/node_modules/pkg/.eslintrc", None),
			("/w/.vscode/settings.json", Some("vscode")),
			("/w/settings.json", Some("any json")),
			("/w/Cargo.lock", None),
		] {
			assert_eq!(lookup(&catalog, path).as_deref(), name, "{path}");
		}
		assert!(Catalog::parse(b"{\"nope\": 1}").is_err());
		assert!(Catalog::parse(b"not json").is_err());
	}

	/// A tree whose root map has `$schema: url`.
	fn with_member(format: Format, url: &str) -> Tree {
		let mut tree = Tree::new(format, Node::new(Value::Map, 0..0));
		let mut member = Node::new(Value::Str(url.to_owned()), 0..0);
		member.key = Some(Key { name: "$schema".to_owned(), span: 0..0 });
		tree.add(NodeId::ROOT, member);
		tree
	}

	#[test]
	fn schema_declared_by_documents() {
		let dir = Path::new("/w/proj/conf");
		let json = with_member(Format::Jsonc, "../schemas/app.json");
		assert_eq!(declared(&json, "", Some(dir)).as_deref(), Some("/w/proj/schemas/app.json"));
		assert_eq!(declared(&json, "", None).as_deref(), Some("../schemas/app.json"));
		let url = with_member(Format::Json, "https://json.schemastore.org/tsconfig.json");
		assert_eq!(
			declared(&url, "", Some(dir)).as_deref(),
			Some("https://json.schemastore.org/tsconfig.json")
		);
		let file = with_member(Format::Json, "file:///etc/s.json");
		assert_eq!(declared(&file, "", Some(dir)).as_deref(), Some("file:///etc/s.json"));

		let empty = |format| Tree::new(format, Node::new(Value::Map, 0..0));
		let yaml = "# yaml-language-server: $schema=./workflow.json  \nname: ci\n";
		assert_eq!(
			declared(&empty(Format::Yaml), yaml, Some(dir)).as_deref(),
			Some("/w/proj/conf/workflow.json")
		);
		let yaml_member = with_member(Format::Yaml, "https://x/s.json");
		assert_eq!(declared(&yaml_member, "a: 1\n", Some(dir)).as_deref(), Some("https://x/s.json"));
		let toml = "#:schema https://x/cargo.json\n[package]\n";
		assert_eq!(
			declared(&empty(Format::Toml), toml, Some(dir)).as_deref(),
			Some("https://x/cargo.json")
		);
		assert_eq!(declared(&empty(Format::Toml), "#:schemas x\n", Some(dir)), None);
		assert_eq!(declared(&empty(Format::Json), "", Some(dir)), None);
		assert_eq!(declared(&with_member(Format::Ini, "x.json"), "", Some(dir)), None);
	}
}
