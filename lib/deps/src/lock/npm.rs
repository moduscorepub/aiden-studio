//! `bun.lock` and `package-lock.json` / `npm-shrinkwrap.json`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{Graph, NPM_REGISTRY};
use crate::{Error, npm::split_at_name};

/// Dependency tables a package's install pulls in.
const INSTALLED: [&str; 3] = ["dependencies", "optionalDependencies", "peerDependencies"];
/// Dependency tables a workspace member's install pulls in.
const MEMBER: [&str; 4] =
	["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"];

/// The names `tables` of `object` list, in file order.
fn dep_names<'a>(object: Option<&'a Map<String, Value>>, tables: &[&str]) -> Vec<&'a str> {
	let Some(object) = object else {
		return Vec::new();
	};
	tables
		.iter()
		.filter_map(|t| object.get(*t)?.as_object())
		.flat_map(|deps| deps.keys().map(String::as_str))
		.collect()
}

fn str_of<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
	object.get(key)?.as_str()
}

/// The last component of a slash-separated path.
fn basename(path: &str) -> &str {
	path.rsplit('/').next().unwrap_or(path)
}

/// Reads `bun.lock`: `workspaces` are the members; `packages` keys are
/// install paths (`react`, `@app/ui/react` for a copy nested under
/// `@app/ui`) holding `[ident, registry, info, integrity]` arrays.
pub(super) fn bun(text: &str) -> Result<Graph, Error> {
	let json = crate::jsonc(text)?;
	let mut graph = Graph::default();
	let mut keys: BTreeMap<String, usize> = BTreeMap::new();
	let mut members: BTreeMap<&str, usize> = BTreeMap::new();
	let mut pending: Vec<(usize, String, Vec<&str>)> = Vec::new();
	for (path, ws) in json
		.get("workspaces")
		.and_then(Value::as_object)
		.into_iter()
		.flatten()
	{
		let Some(ws) = ws.as_object() else { continue };
		let name =
			str_of(ws, "name").unwrap_or_else(|| if path.is_empty() { "." } else { basename(path) });
		let id = graph.member(name, str_of(ws, "version").unwrap_or_default(), Some(path.as_str()));
		members.insert(path, id);
		let base = if path.is_empty() {
			String::new()
		} else {
			name.to_owned()
		};
		pending.push((id, base, dep_names(Some(ws), &MEMBER)));
	}
	for (key, entry) in json
		.get("packages")
		.and_then(Value::as_object)
		.into_iter()
		.flatten()
	{
		let Some(entry) = entry.as_array() else {
			continue;
		};
		let Some((name, spec)) = entry
			.first()
			.and_then(Value::as_str)
			.and_then(split_at_name)
		else {
			continue;
		};
		if let Some(path) = spec.strip_prefix("workspace:") {
			if let Some(&id) = members.get(path) {
				keys.insert(key.clone(), id);
			}
			continue;
		}
		let id = graph.package(name, spec);
		// Registry packages: `[ident, registry ("" = default), info, integrity]`.
		let registry = entry
			.get(1)
			.and_then(Value::as_str)
			.filter(|_| entry.len() >= 4);
		let source = match registry {
			Some("") => NPM_REGISTRY,
			Some(registry) => registry,
			None => spec,
		};
		let checksum = registry.and_then(|_| entry.last()?.as_str());
		graph.describe(id, Some(source.to_owned()), checksum.map(str::to_owned));
		let info = entry.iter().find_map(Value::as_object);
		keys.insert(key.clone(), id);
		pending.push((id, key.clone(), dep_names(info, &INSTALLED)));
	}
	for (id, base, names) in pending {
		for name in names {
			if let Some(to) = nested(&keys, &base, name) {
				graph.depend(id, to);
			}
		}
	}
	Ok(graph)
}

/// `name` as the package at bun key `base` finds it: under itself, under
/// each of its parents, then hoisted.
fn nested(keys: &BTreeMap<String, usize>, base: &str, name: &str) -> Option<usize> {
	let mut segments = segments(base);
	loop {
		let mut key = segments.join("/");
		if !key.is_empty() {
			key.push('/');
		}
		key.push_str(name);
		if let Some(&id) = keys.get(&key) {
			return Some(id);
		}
		segments.pop()?;
	}
}

/// A bun key's package names (`@scope/name` is one).
fn segments(key: &str) -> Vec<&str> {
	let mut out = Vec::new();
	let mut rest = key;
	while !rest.is_empty() {
		let end = if rest.starts_with('@') {
			rest
				.match_indices('/')
				.nth(1)
				.map_or(rest.len(), |(i, _)| i)
		} else {
			rest.find('/').unwrap_or(rest.len())
		};
		out.push(&rest[..end]);
		rest = rest.get(end + 1..).unwrap_or_default();
	}
	out
}

/// Reads `package-lock.json`: the `packages` map of versions 2 and 3, or
/// version 1's nested `dependencies` tree.
pub(super) fn package_lock(text: &str) -> Result<Graph, Error> {
	let json: Value = serde_json::from_str(text).map_err(|e| Error::Syntax(e.to_string()))?;
	let Some(root) = json.as_object() else {
		return Err(Error::Syntax("package-lock.json is not an object".into()));
	};
	let mut graph = Graph::default();
	let mut tree = Tree::default();
	if let Some(packages) = root.get("packages").and_then(Value::as_object) {
		for (path, entry) in packages {
			let Some(entry) = entry.as_object() else {
				continue;
			};
			if entry.get("link").and_then(Value::as_bool) == Some(true) {
				if let Some(target) = str_of(entry, "resolved") {
					tree.links.insert(path.clone(), target.to_owned());
				}
				continue;
			}
			let member = !path.starts_with("node_modules/") && !path.contains("/node_modules/");
			let name = str_of(entry, "name").unwrap_or_else(|| match path.rfind("node_modules/") {
				Some(i) => &path[i + "node_modules/".len()..],
				None if path.is_empty() => str_of(root, "name").unwrap_or("."),
				None => basename(path),
			});
			let version = str_of(entry, "version").unwrap_or_default();
			let id = if member {
				graph.member(name, version, Some(path.as_str()))
			} else {
				let id = graph.package(name, version);
				let source = str_of(entry, "resolved").unwrap_or(NPM_REGISTRY);
				graph.describe(
					id,
					Some(source.to_owned()),
					str_of(entry, "integrity").map(str::to_owned),
				);
				id
			};
			tree.paths.insert(path.clone(), id);
			let tables: &[&str] = if member { &MEMBER } else { &INSTALLED };
			let names = dep_names(Some(entry), tables)
				.into_iter()
				.map(str::to_owned)
				.collect();
			tree.pending.push((id, path.clone(), names));
		}
		tree.resolve(&mut graph);
	} else {
		let name = str_of(root, "name").unwrap_or(".");
		let top = graph.member(name, str_of(root, "version").unwrap_or_default(), Some(""));
		let deps = root.get("dependencies").and_then(Value::as_object);
		let direct = v1_tree(&mut graph, &mut tree, deps, "");
		let required = tree.resolve(&mut graph);
		for id in direct {
			if !required.contains(&id) {
				graph.depend(top, id);
			}
		}
	}
	Ok(graph)
}

/// Version 1's `dependencies` under install path `parent`, read into
/// `tree`; returns the packages at this level.
fn v1_tree(
	graph: &mut Graph,
	tree: &mut Tree,
	deps: Option<&Map<String, Value>>,
	parent: &str,
) -> Vec<usize> {
	let mut level = Vec::new();
	for (name, entry) in deps.into_iter().flatten() {
		let Some(entry) = entry.as_object() else {
			continue;
		};
		let path = if parent.is_empty() {
			format!("node_modules/{name}")
		} else {
			format!("{parent}/node_modules/{name}")
		};
		let id = graph.package(name, str_of(entry, "version").unwrap_or_default());
		let source = str_of(entry, "resolved").unwrap_or(NPM_REGISTRY);
		graph.describe(id, Some(source.to_owned()), str_of(entry, "integrity").map(str::to_owned));
		let requires = entry
			.get("requires")
			.and_then(Value::as_object)
			.into_iter()
			.flat_map(|r| r.keys().cloned());
		tree.pending.push((id, path.clone(), requires.collect()));
		tree.paths.insert(path.clone(), id);
		v1_tree(graph, tree, entry.get("dependencies").and_then(Value::as_object), &path);
		level.push(id);
	}
	level
}

/// npm's install tree: packages by `node_modules` path, links to members,
/// and the dependency names still to find.
#[derive(Default)]
struct Tree {
	paths:   BTreeMap<String, usize>,
	links:   BTreeMap<String, String>,
	pending: Vec<(usize, String, Vec<String>)>,
}

impl Tree {
	/// Adds every pending dependency to `graph` as Node's resolution finds
	/// it; returns the packages something depends on.
	fn resolve(&mut self, graph: &mut Graph) -> Vec<usize> {
		let mut required = Vec::new();
		for (id, path, names) in std::mem::take(&mut self.pending) {
			for name in names {
				if let Some(to) = self.find(&path, &name) {
					graph.depend(id, to);
					required.push(to);
				}
			}
		}
		required
	}

	/// `name` as required from install path `from`: in its own
	/// `node_modules`, then each enclosing one, then the top.
	fn find(&self, from: &str, name: &str) -> Option<usize> {
		let mut base = from;
		loop {
			let path = if base.is_empty() {
				format!("node_modules/{name}")
			} else {
				format!("{base}/node_modules/{name}")
			};
			let found = self
				.paths
				.get(&path)
				.or_else(|| self.paths.get(self.links.get(&path)?));
			if found.is_some() || base.is_empty() {
				return found.copied();
			}
			base = base.rfind("/node_modules/").map_or("", |i| &base[..i]);
		}
	}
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

	const BUN: &str = r#"{
  "lockfileVersion": 1,
  "workspaces": {
    "": {
      "name": "app",
      "dependencies": {
        "@app/ui": "workspace:*",
        "react": "^18.3.1",
      },
      "devDependencies": {
        "typescript": "^5.6.2",
      },
    },
    "packages/ui": {
      "name": "@app/ui",
      "version": "0.1.0",
      "dependencies": {
        "react": "^17.0.2",
      },
    },
  },
  "packages": {
    "@app/ui": ["@app/ui@workspace:packages/ui"],

    "js-tokens": ["js-tokens@4.0.0", "", {}, "sha512-js"],

    "loose-envify": ["loose-envify@1.4.0", "", { "dependencies": { "js-tokens": "^3.0.0 || ^4.0.0" }, "bin": { "loose-envify": "cli.js" } }, "sha512-le"],

    "object-assign": ["object-assign@4.1.1", "", {}, "sha512-oa"],

    "react": ["react@18.3.1", "", { "dependencies": { "loose-envify": "^1.1.0" } }, "sha512-r18"],

    "typescript": ["typescript@5.6.2", "", { "bin": { "tsc": "bin/tsc" } }, "sha512-ts"],

    "@app/ui/react": ["react@17.0.2", "", { "dependencies": { "loose-envify": "^1.1.0", "object-assign": "^4.1.1" } }, "sha512-r17"],
  }
}
"#;

	#[test]
	fn reads_bun_lock() {
		let lock = Lock::parse("bun.lock", BUN).expect("parses");
		assert_eq!(rows(&lock), [
			"*@app/ui@0.1.0 -> [react@17.0.2]",
			"*app@ -> [@app/ui@0.1.0, react@18.3.1, typescript@5.6.2]",
			"js-tokens@4.0.0 -> []",
			"loose-envify@1.4.0 -> [js-tokens@4.0.0]",
			"object-assign@4.1.1 -> []",
			"react@17.0.2 -> [loose-envify@1.4.0, object-assign@4.1.1]",
			"react@18.3.1 -> [loose-envify@1.4.0]",
			"typescript@5.6.2 -> []",
		]);
		let react17 = lock.find("react", "17.0.2").expect("react 17");
		assert_eq!(lock.packages[react17].checksum.as_deref(), Some("sha512-r17"));
		assert_eq!(lock.packages[react17].source.as_deref(), Some("https://registry.npmjs.org/"));
		assert_eq!(lock.duplicates(), [vec![react17, react17 + 1]]);
		let envify = lock.find("loose-envify", "1.4.0").expect("loose-envify");
		assert_eq!(lock.why(envify, 5), [vec![0, react17, envify], vec![1, react17 + 1, envify]]);
	}

	const V3: &str = r#"{
  "name": "app",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "name": "app",
      "version": "1.0.0",
      "workspaces": ["packages/*"],
      "dependencies": { "debug": "^4.3.0" },
      "devDependencies": { "ms": "^2.0.0" }
    },
    "node_modules/@app/ui": { "resolved": "packages/ui", "link": true },
    "node_modules/debug": {
      "version": "4.3.7",
      "resolved": "https://registry.npmjs.org/debug/-/debug-4.3.7.tgz",
      "integrity": "sha512-debug",
      "dependencies": { "ms": "^2.1.3" },
      "peerDependenciesMeta": { "supports-color": { "optional": true } }
    },
    "node_modules/debug/node_modules/ms": {
      "version": "2.1.3",
      "resolved": "https://registry.npmjs.org/ms/-/ms-2.1.3.tgz",
      "integrity": "sha512-ms3"
    },
    "node_modules/ms": {
      "version": "2.0.0",
      "dev": true,
      "resolved": "https://registry.npmjs.org/ms/-/ms-2.0.0.tgz",
      "integrity": "sha512-ms0"
    },
    "packages/ui": {
      "name": "@app/ui",
      "version": "0.2.0",
      "dependencies": { "@app/core": "*", "debug": "^4.0.0" }
    }
  }
}"#;

	#[test]
	fn reads_package_lock_v3() {
		let lock = Lock::parse("package-lock.json", V3).expect("parses");
		assert_eq!(rows(&lock), [
			"*@app/ui@0.2.0 -> [debug@4.3.7]",
			"*app@1.0.0 -> [debug@4.3.7, ms@2.0.0]",
			"debug@4.3.7 -> [ms@2.1.3]",
			"ms@2.0.0 -> []",
			"ms@2.1.3 -> []",
		]);
		assert_eq!(lock.packages[2].checksum.as_deref(), Some("sha512-debug"));
	}

	const V1: &str = r#"{
  "name": "legacy",
  "version": "0.1.0",
  "lockfileVersion": 1,
  "requires": true,
  "dependencies": {
    "debug": {
      "version": "4.3.7",
      "resolved": "https://registry.npmjs.org/debug/-/debug-4.3.7.tgz",
      "integrity": "sha512-debug",
      "requires": { "ms": "2.1.3" },
      "dependencies": {
        "ms": { "version": "2.1.3", "integrity": "sha512-ms3" }
      }
    },
    "ms": { "version": "2.0.0", "dev": true, "integrity": "sha512-ms0" },
    "send": {
      "version": "0.18.0",
      "requires": { "debug": "4.3.7", "ms": "2.0.0" }
    }
  }
}"#;

	#[test]
	fn reads_package_lock_v1() {
		let lock = Lock::parse("npm-shrinkwrap.json", V1).expect("parses");
		assert_eq!(rows(&lock), [
			"*legacy@0.1.0 -> [send@0.18.0]",
			"debug@4.3.7 -> [ms@2.1.3]",
			"ms@2.0.0 -> []",
			"ms@2.1.3 -> []",
			"send@0.18.0 -> [debug@4.3.7, ms@2.0.0]",
		]);
	}

	#[test]
	fn bun_key_segments() {
		assert_eq!(super::segments("@app/ui/react/@types/node"), ["@app/ui", "react", "@types/node"]);
		assert!(super::segments("").is_empty());
	}
}
