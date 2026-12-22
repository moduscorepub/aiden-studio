//! `yarn.lock`: Yarn 1's own syntax and Yarn 2+'s (Berry) YAML.

use std::collections::BTreeMap;

use yaml_rust::YamlLoader;

use super::{Graph, NPM_REGISTRY};
use crate::{
	Error,
	npm::split_at_name,
	yaml::{entries, scalar},
};

/// Reads either flavor: Berry's starts with a `__metadata` entry.
pub(super) fn parse(text: &str) -> Result<Graph, Error> {
	let berry = text.lines().any(|line| line.starts_with("__metadata:"));
	if berry {
		berry_lock(text)
	} else {
		classic(text)
	}
}

/// An entry while it is read.
#[derive(Default)]
struct Entry {
	/// `name@range` descriptors it resolves.
	descriptors: Vec<String>,
	version:     Option<String>,
	resolved:    Option<String>,
	integrity:   Option<String>,
	deps:        Vec<(String, String)>,
}

/// Packages and the descriptors resolving to them, then dependencies.
#[derive(Default)]
struct Builder {
	graph:       Graph,
	descriptors: BTreeMap<String, usize>,
	pending:     Vec<(usize, Vec<(String, String)>)>,
}

impl Builder {
	fn add(&mut self, id: usize, descriptors: Vec<String>, deps: Vec<(String, String)>) {
		for descriptor in descriptors {
			self.descriptors.insert(descriptor, id);
		}
		self.pending.push((id, deps));
	}

	/// The graph, each dependency found by `name@range` (or, as Berry
	/// writes ranges without their default protocol, `name@npm:range`; a
	/// `workspace:` range is the member of that name).
	fn finish(mut self) -> Graph {
		for (id, deps) in std::mem::take(&mut self.pending) {
			for (name, range) in deps {
				let found = self
					.descriptors
					.get(&format!("{name}@{range}"))
					.or_else(|| self.descriptors.get(&format!("{name}@npm:{range}")))
					.copied()
					.or_else(|| {
						range.starts_with("workspace:").then_some(())?;
						self
							.graph
							.packages
							.iter()
							.position(|p| p.member && p.name == name)
					});
				if let Some(to) = found {
					self.graph.depend(id, to);
				}
			}
		}
		self.graph
	}
}

/// The name a descriptor or resolution (`@babel/core@^7.0.0`) is for.
fn name_of(descriptor: &str) -> &str {
	split_at_name(descriptor).map_or(descriptor, |(name, _)| name)
}

/// Yarn 1: entries of `descriptors:` headers over two-space-indented
/// fields, dependencies four spaces in.
fn classic(text: &str) -> Result<Graph, Error> {
	let mut builder = Builder::default();
	let mut entry: Option<Entry> = None;
	let mut in_deps = false;
	let flush = |builder: &mut Builder, entry: Entry| {
		let Some(first) = entry.descriptors.first() else {
			return;
		};
		let id = builder
			.graph
			.package(name_of(first), entry.version.as_deref().unwrap_or_default());
		let source = entry.resolved.unwrap_or_else(|| NPM_REGISTRY.to_owned());
		builder.graph.describe(id, Some(source), entry.integrity);
		builder.add(id, entry.descriptors, entry.deps);
	};
	for (n, line) in text.lines().enumerate() {
		let content = line.trim();
		if content.is_empty() || content.starts_with('#') {
			continue;
		}
		let indent = line.len() - line.trim_start().len();
		let syntax = || Error::Syntax(format!("line {}: unexpected {content:?}", n + 1));
		if indent == 0 {
			if let Some(done) = entry.take() {
				flush(&mut builder, done);
			}
			let header = content.strip_suffix(':').ok_or_else(syntax)?;
			let descriptors = header
				.split(',')
				.map(|d| unquote(d.trim()).to_owned())
				.collect();
			entry = Some(Entry { descriptors, ..Entry::default() });
			continue;
		}
		let current = entry.as_mut().ok_or_else(syntax)?;
		let words = words(content);
		if indent < 4 {
			in_deps = false;
			match words.as_slice() {
				[table] if table.ends_with(':') => {
					in_deps = matches!(table.as_str(), "dependencies:" | "optionalDependencies:");
				},
				[key, value] => match key.as_str() {
					"version" => current.version = Some(value.clone()),
					"resolved" => current.resolved = Some(value.clone()),
					"integrity" => current.integrity = Some(value.clone()),
					_ => {},
				},
				_ => {},
			}
		} else if in_deps && let [name, range] = words.as_slice() {
			current.deps.push((name.clone(), range.clone()));
		}
	}
	if let Some(done) = entry.take() {
		flush(&mut builder, done);
	}
	Ok(builder.finish())
}

/// `text` without the double quotes around it.
fn unquote(text: &str) -> &str {
	text
		.strip_prefix('"')
		.and_then(|t| t.strip_suffix('"'))
		.unwrap_or(text)
}

/// A line's whitespace-separated words, double-quoted ones unquoted.
fn words(line: &str) -> Vec<String> {
	let mut out = Vec::new();
	let mut chars = line.chars().peekable();
	while let Some(&c) = chars.peek() {
		if c.is_whitespace() {
			chars.next();
		} else if c == '"' {
			chars.next();
			let mut word = String::new();
			while let Some(c) = chars.next() {
				match c {
					'"' => break,
					'\\' => word.extend(chars.next()),
					c => word.push(c),
				}
			}
			out.push(word);
		} else {
			let mut word = String::new();
			while let Some(&c) = chars.peek() {
				if c.is_whitespace() {
					break;
				}
				word.push(c);
				chars.next();
			}
			out.push(word);
		}
	}
	out
}

/// Yarn 2+: YAML entries keyed by their descriptors, `resolution`s naming
/// the protocol (`npm:`, `workspace:`, `patch:`, …).
fn berry_lock(text: &str) -> Result<Graph, Error> {
	let docs = YamlLoader::load_from_str(text).map_err(|e| Error::Syntax(e.to_string()))?;
	let doc = docs
		.first()
		.ok_or_else(|| Error::Syntax("empty yarn.lock".into()))?;
	let mut builder = Builder::default();
	for (key, entry) in entries(doc) {
		if key == "__metadata" {
			continue;
		}
		let descriptors: Vec<String> = key.split(',').map(|d| d.trim().to_owned()).collect();
		let resolution = entry["resolution"].as_str().unwrap_or(&key);
		let name = name_of(resolution);
		let protocol = split_at_name(resolution).map_or("", |(_, rest)| rest);
		let id = if let Some(dir) = protocol.strip_prefix("workspace:") {
			let dir = if dir == "." { "" } else { dir };
			builder.graph.member(name, "", Some(dir))
		} else {
			let id = builder
				.graph
				.package(name, &scalar(&entry["version"]).unwrap_or_default());
			let source = if protocol.starts_with("npm:") {
				NPM_REGISTRY
			} else {
				protocol
			};
			builder
				.graph
				.describe(id, Some(source.to_owned()), scalar(&entry["checksum"]));
			id
		};
		let deps = ["dependencies", "optionalDependencies"]
			.iter()
			.flat_map(|t| entries(&entry[*t]))
			.filter_map(|(name, range)| Some((name, scalar(range)?)))
			.collect();
		builder.add(id, descriptors, deps);
	}
	Ok(builder.finish())
}

#[cfg(test)]
mod tests {
	use crate::lock::Lock;

	fn rows(lock: &Lock) -> Vec<String> {
		lock
			.packages
			.iter()
			.map(|p| {
				let deps: Vec<String> = p
					.deps
					.iter()
					.map(|&d| format!("{}@{}", lock.packages[d].name, lock.packages[d].version))
					.collect();
				format!(
					"{}{}@{} -> [{}]",
					if p.member { "*" } else { "" },
					p.name,
					p.version,
					deps.join(", ")
				)
			})
			.collect()
	}

	const CLASSIC: &str = r#"# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.
# yarn lockfile v1


"@babel/code-frame@^7.0.0", "@babel/code-frame@^7.24.7":
  version "7.24.7"
  resolved "https://registry.yarnpkg.com/@babel/code-frame/-/code-frame-7.24.7.tgz#882fd9e09e8ee324e496bd040401c6f046ef4465"
  integrity sha512-cf
  dependencies:
    "@babel/highlight" "^7.24.7"
    picocolors "^1.0.0"

"@babel/highlight@^7.24.7":
  version "7.24.7"
  integrity sha512-hl
  dependencies:
    picocolors "^1.0.0"

picocolors@^1.0.0:
  version "1.1.0"

picocolors@^0.2.1:
  version "0.2.1"

postcss@^7.0.0:
  version "7.0.39"
  dependencies:
    picocolors "^0.2.1"
"#;

	#[test]
	fn reads_classic() {
		let lock = Lock::parse("yarn.lock", CLASSIC).expect("parses");
		assert_eq!(rows(&lock), [
			"@babel/code-frame@7.24.7 -> [@babel/highlight@7.24.7, picocolors@1.1.0]",
			"@babel/highlight@7.24.7 -> [picocolors@1.1.0]",
			"picocolors@0.2.1 -> []",
			"picocolors@1.1.0 -> []",
			"postcss@7.0.39 -> [picocolors@0.2.1]",
		]);
		assert!(
			lock.packages[0]
				.source
				.as_deref()
				.is_some_and(|s| s.ends_with("4465"))
		);
		assert_eq!(lock.packages[1].source.as_deref(), Some("https://registry.npmjs.org/"));
		assert_eq!(lock.duplicates(), [vec![2, 3]]);
		assert_eq!(lock.why(3, 5), [vec![0, 3]]);
		assert!(Lock::parse("yarn.lock", "  version \"1\"\n").is_err());
	}

	const BERRY: &str = r#"# This file is generated by running "yarn install" inside your project.
# Manual changes might be lost - proceed with caution!

__metadata:
  version: 8
  cacheKey: 10c0

"@app/ui@workspace:packages/ui":
  version: 0.0.0-use.local
  resolution: "@app/ui@workspace:packages/ui"
  dependencies:
    lodash: "npm:^4.17.21"
  languageName: unknown
  linkType: soft

"app@workspace:.":
  version: 0.0.0-use.local
  resolution: "app@workspace:."
  dependencies:
    "@app/ui": "workspace:^"
    string-width-cjs: "npm:string-width@^4.2.0"
  languageName: unknown
  linkType: soft

"lodash@npm:^4.17.21":
  version: 4.17.21
  resolution: "lodash@npm:4.17.21"
  checksum: 10c0/d8cbea
  languageName: node
  linkType: hard

"string-width-cjs@npm:string-width@^4.2.0, string-width@npm:^4.2.0":
  version: 4.2.3
  resolution: "string-width@npm:4.2.3"
  checksum: 10c0/1e5257
  languageName: node
  linkType: hard
"#;

	#[test]
	fn reads_berry() {
		let lock = Lock::parse("yarn.lock", BERRY).expect("parses");
		assert_eq!(rows(&lock), [
			"*@app/ui@ -> [lodash@4.17.21]",
			"*app@ -> [@app/ui@, string-width@4.2.3]",
			"lodash@4.17.21 -> []",
			"string-width@4.2.3 -> []",
		]);
		assert_eq!(lock.packages[2].checksum.as_deref(), Some("10c0/d8cbea"));
		assert_eq!(lock.packages[2].source.as_deref(), Some("https://registry.npmjs.org/"));
	}
}
