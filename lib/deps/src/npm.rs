//! `package.json`: the manifest ([`Manifest`]), its dependency values
//! ([`Spec`]) and the package manager it uses ([`Manager`]).

mod spec;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub use self::spec::{Local, Spec};
use crate::Error;

/// A dependency table of `package.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
	/// `dependencies`.
	Prod,
	/// `devDependencies`.
	Dev,
	/// `peerDependencies`.
	Peer,
	/// `optionalDependencies`.
	Optional,
}

impl Group {
	/// Every group, in the form's order.
	pub const ALL: [Self; 4] = [Self::Prod, Self::Dev, Self::Peer, Self::Optional];

	/// Its key in `package.json`.
	pub const fn key(self) -> &'static str {
		match self {
			Self::Prod => "dependencies",
			Self::Dev => "devDependencies",
			Self::Peer => "peerDependencies",
			Self::Optional => "optionalDependencies",
		}
	}
}

/// A dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dep {
	/// The package name (`@scope/name`).
	pub name:  String,
	/// The range as written (`^1.2.3`, `workspace:*`, a URL).
	pub range: String,
	/// Its table.
	pub group: Group,
}

/// What a form shows of `package.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
	/// `name`.
	pub name:            Option<String>,
	/// `version`.
	pub version:         Option<String>,
	/// `description`.
	pub description:     Option<String>,
	/// `license`.
	pub license:         Option<String>,
	/// `private`.
	pub private:         bool,
	/// `type` (`module` or `commonjs`).
	pub module:          Option<String>,
	/// `packageManager` (`bun@1.2.4`).
	pub package_manager: Option<String>,
	/// `devEngines.packageManager`'s name (npm 10.9+; a list's first).
	pub dev_manager:     Option<String>,
	/// `engines`, in file order.
	pub engines:         Vec<(String, String)>,
	/// `scripts`, in file order.
	pub scripts:         Vec<(String, String)>,
	/// Every dependency, by group then file order.
	pub deps:            Vec<Dep>,
	/// `workspaces` (array form, or `workspaces.packages`).
	pub workspaces:      Vec<String>,
}

impl Manifest {
	/// The top-level keys the form shows itself; the rest are its "More
	/// fields".
	pub const FIELDS: &[&str] = &[
		"name",
		"version",
		"description",
		"license",
		"private",
		"type",
		"packageManager",
		"engines",
		"scripts",
		"dependencies",
		"devDependencies",
		"peerDependencies",
		"optionalDependencies",
	];

	/// Reads `package.json` text (comments tolerated).
	///
	/// # Errors
	///
	/// [`Error::Syntax`] when it is not JSON or its root is not an object.
	pub fn parse(text: &str) -> Result<Self, Error> {
		let Value::Object(root) = crate::jsonc(text)? else {
			return Err(Error::Syntax("package.json is not an object".into()));
		};
		let text = |key: &str| root.get(key).and_then(Value::as_str).map(str::to_owned);
		let deps = Group::ALL
			.into_iter()
			.flat_map(|group| {
				pairs(root.get(group.key())).map(move |(name, range)| Dep { name, range, group })
			})
			.collect();
		let workspaces = match root.get("workspaces") {
			Some(Value::Object(map)) => strings(map.get("packages")),
			list => strings(list),
		};
		Ok(Self {
			name: text("name"),
			version: text("version"),
			description: text("description"),
			license: text("license"),
			private: root
				.get("private")
				.and_then(Value::as_bool)
				.unwrap_or(false),
			module: text("type"),
			package_manager: text("packageManager"),
			dev_manager: root
				.get("devEngines")
				.and_then(|e| e.get("packageManager"))
				.and_then(|m| match m {
					Value::Array(list) => list.first(),
					one => Some(one),
				})
				.and_then(|m| m.get("name")?.as_str())
				.map(str::to_owned),
			engines: pairs(root.get("engines")).collect(),
			scripts: pairs(root.get("scripts")).collect(),
			deps,
			workspaces,
		})
	}
}

/// An object's string members, in file order.
fn pairs(value: Option<&Value>) -> impl Iterator<Item = (String, String)> + '_ {
	value
		.and_then(Value::as_object)
		.into_iter()
		.flat_map(Map::iter)
		.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
}

/// An array's strings.
fn strings(value: Option<&Value>) -> Vec<String> {
	value
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|v| Some(v.as_str()?.to_owned()))
		.collect()
}

/// `name@spec` split at the `@` after the name (a scope's `@` is part of
/// the name).
pub(crate) fn split_at_name(text: &str) -> Option<(&str, &str)> {
	let at = text.get(1..)?.find('@')? + 1;
	Some((&text[..at], &text[at + 1..]))
}

/// The files that tell a folder's manager and whose each is, in the order
/// [`Manager::detect`] prefers them when a folder has several: lockfiles,
/// then the managers' own configuration.
const MARKERS: &[(&str, Manager)] = &[
	("bun.lock", Manager::Bun),
	("bun.lockb", Manager::Bun),
	("pnpm-lock.yaml", Manager::Pnpm),
	("yarn.lock", Manager::Yarn),
	("package-lock.json", Manager::Npm),
	("npm-shrinkwrap.json", Manager::Npm),
	("pnpm-workspace.yaml", Manager::Pnpm),
	(".yarnrc.yml", Manager::Yarn),
	("bunfig.toml", Manager::Bun),
];

/// A package manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Manager {
	/// Bun.
	Bun,
	/// npm.
	Npm,
	/// pnpm.
	Pnpm,
	/// Yarn.
	Yarn,
}

impl Manager {
	/// The manager of the package in `dir`: its `packageManager` or
	/// `devEngines.packageManager`, else the nearest folder up from `dir`
	/// with a lockfile or a manager's configuration (`pnpm-workspace.yaml`,
	/// `.yarnrc.yml`, `bunfig.toml`), else npm.
	pub fn detect(manifest: &Manifest, dir: &Path) -> Self {
		let named = [&manifest.package_manager, &manifest.dev_manager]
			.into_iter()
			.find_map(|m| m.as_deref().and_then(Self::named));
		if let Some(manager) = named {
			return manager;
		}
		dir.ancestors()
			.find_map(|dir| {
				MARKERS
					.iter()
					.find(|(name, _)| dir.join(name).is_file())
					.map(|&(_, m)| m)
			})
			.unwrap_or(Self::Npm)
	}

	/// Its lockfile for the package in `dir`: the nearest up from `dir`
	/// (a workspace keeps one at its root). Bun's binary `bun.lockb` is not
	/// read; npm's `npm-shrinkwrap.json` wins over `package-lock.json`.
	pub fn find_lock(self, dir: &Path) -> Option<PathBuf> {
		let names: &[&str] = match self {
			Self::Npm => &["npm-shrinkwrap.json", "package-lock.json"],
			other => &[other.lockfile()],
		};
		dir.ancestors()
			.flat_map(|dir| names.iter().map(move |name| dir.join(name)))
			.find(|path| path.is_file())
	}

	/// The manager a `packageManager` value names (`yarn@4.1.0+sha224.…`).
	fn named(spec: &str) -> Option<Self> {
		match spec.split('@').next()?.trim() {
			"bun" => Some(Self::Bun),
			"npm" => Some(Self::Npm),
			"pnpm" => Some(Self::Pnpm),
			"yarn" => Some(Self::Yarn),
			_ => None,
		}
	}

	/// Its command (`bun`).
	pub const fn command(self) -> &'static str {
		match self {
			Self::Bun => "bun",
			Self::Npm => "npm",
			Self::Pnpm => "pnpm",
			Self::Yarn => "yarn",
		}
	}

	/// The name of the lockfile its install writes.
	pub const fn lockfile(self) -> &'static str {
		match self {
			Self::Bun => "bun.lock",
			Self::Npm => "package-lock.json",
			Self::Pnpm => "pnpm-lock.yaml",
			Self::Yarn => "yarn.lock",
		}
	}

	/// The command line that runs script `name` (`bun run dev`).
	pub fn run(self, name: &str) -> String {
		format!("{} run {}", self.command(), quote(name))
	}

	/// The command line that installs the dependencies (`bun install`).
	pub fn install(self) -> String {
		format!("{} install", self.command())
	}
}

/// `word` as one POSIX shell word: as is when nothing in it is special,
/// else single-quoted.
fn quote(word: &str) -> String {
	let plain = |c: char| c.is_ascii_alphanumeric() || "-_.:/@+=,%".contains(c);
	if !word.is_empty() && word.chars().all(plain) {
		word.to_owned()
	} else {
		format!("'{}'", word.replace('\'', r"'\''"))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const PACKAGE: &str = r#"{
	// Editors allow comments here.
	"name": "@acme/web",
	"version": "2.4.0",
	"private": true,
	"type": "module",
	"license": "MIT",
	"packageManager": "pnpm@9.1.0+sha512.abc",
	"engines": { "node": ">=20", "pnpm": ">=9" },
	"scripts": {
		"dev": "vite",
		"build": "tsc && vite build",
		"test:unit": "vitest",
		"lint": "eslint ."
	},
	"dependencies": { "react": "^18.3.1", "zod": "~3.23.8", "@acme/ui": "workspace:*" },
	"devDependencies": { "vite": "^5.4.0", "typescript": "5.6.2" },
	"peerDependencies": { "react-dom": ">=18" },
	"workspaces": { "packages": ["packages/*", "apps/*"] },
	"browserslist": ["defaults"],
}"#;

	#[test]
	fn reads_package_json_in_file_order() {
		let m = Manifest::parse(PACKAGE).expect("parses");
		assert_eq!(m.name.as_deref(), Some("@acme/web"));
		assert_eq!(m.version.as_deref(), Some("2.4.0"));
		assert!(m.private);
		assert_eq!(m.module.as_deref(), Some("module"));
		assert_eq!(m.license.as_deref(), Some("MIT"));
		assert_eq!(m.description, None);
		let keys: Vec<&str> = m.scripts.iter().map(|(k, _)| k.as_str()).collect();
		assert_eq!(keys, ["dev", "build", "test:unit", "lint"]);
		assert_eq!(m.engines, [("node".into(), ">=20".into()), ("pnpm".into(), ">=9".into())]);
		let deps: Vec<(&str, &str, Group)> = m
			.deps
			.iter()
			.map(|d| (d.name.as_str(), d.range.as_str(), d.group))
			.collect();
		assert_eq!(deps, [
			("react", "^18.3.1", Group::Prod),
			("zod", "~3.23.8", Group::Prod),
			("@acme/ui", "workspace:*", Group::Prod),
			("vite", "^5.4.0", Group::Dev),
			("typescript", "5.6.2", Group::Dev),
			("react-dom", ">=18", Group::Peer),
		]);
		assert_eq!(m.workspaces, ["packages/*", "apps/*"]);
		assert_eq!(Manager::detect(&m, Path::new("/nonexistent")), Manager::Pnpm);
	}

	#[test]
	fn names_the_manager_in_dev_engines() {
		let m =
			Manifest::parse(r#"{"devEngines": {"packageManager": {"name": "bun"}}}"#).expect("parses");
		assert_eq!(Manager::detect(&m, Path::new("/nonexistent")), Manager::Bun);
		let list = r#"{"devEngines": {"packageManager": [{"name": "yarn"}, {"name": "npm"}]}}"#;
		let m = Manifest::parse(list).expect("parses");
		assert_eq!(Manager::detect(&m, Path::new("/nonexistent")), Manager::Yarn);
		// `packageManager` wins.
		let both =
			r#"{"packageManager": "pnpm@9.0.0", "devEngines": {"packageManager": {"name": "npm"}}}"#;
		let m = Manifest::parse(both).expect("parses");
		assert_eq!(Manager::detect(&m, Path::new("/nonexistent")), Manager::Pnpm);
	}

	#[test]
	fn rejects_what_is_not_a_package() {
		assert!(matches!(Manifest::parse("[1, 2]"), Err(Error::Syntax(_))));
		assert!(matches!(Manifest::parse("{\"name\": "), Err(Error::Syntax(_))));
		let m = Manifest::parse(r#"{"workspaces": ["a", 3, "b"]}"#).expect("parses");
		assert_eq!(m.workspaces, ["a", "b"]);
	}

	#[test]
	fn detects_by_lockfile_up_the_tree() {
		let root = std::env::temp_dir().join(format!("aiden-deps-detect-{}", std::process::id()));
		let pkg = root.join("packages/ui");
		std::fs::create_dir_all(&pkg).expect("mkdir");
		let plain = Manifest::default();
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Npm);
		std::fs::write(root.join("bun.lockb"), b"").expect("write");
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Bun);
		std::fs::write(pkg.join("yarn.lock"), b"").expect("write");
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Yarn);
		std::fs::remove_dir_all(&root).expect("cleanup");
	}

	#[test]
	fn detects_by_configuration_and_finds_lockfiles() {
		let root = std::env::temp_dir().join(format!("aiden-deps-config-{}", std::process::id()));
		let pkg = root.join("apps/web");
		std::fs::create_dir_all(&pkg).expect("mkdir");
		let plain = Manifest::default();
		std::fs::write(root.join("pnpm-workspace.yaml"), "packages: [apps/*]\n").expect("write");
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Pnpm);
		assert_eq!(Manager::Pnpm.find_lock(&pkg), None);
		std::fs::write(root.join("pnpm-lock.yaml"), b"").expect("write");
		assert_eq!(Manager::Pnpm.find_lock(&pkg), Some(root.join("pnpm-lock.yaml")));
		// A lockfile beats configuration in the same folder.
		std::fs::write(root.join("package-lock.json"), b"{}").expect("write");
		std::fs::remove_file(root.join("pnpm-lock.yaml")).expect("rm");
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Npm);
		std::fs::write(root.join("npm-shrinkwrap.json"), b"{}").expect("write");
		assert_eq!(Manager::Npm.find_lock(&pkg), Some(root.join("npm-shrinkwrap.json")));
		// Only the binary lockfile: Bun, but nothing it reads.
		std::fs::write(pkg.join("bun.lockb"), b"").expect("write");
		assert_eq!(Manager::detect(&plain, &pkg), Manager::Bun);
		assert_eq!(Manager::Bun.find_lock(&pkg), None);
		std::fs::remove_dir_all(&root).expect("cleanup");
	}

	#[test]
	fn command_lines_quote_script_names() {
		assert_eq!(Manager::Bun.run("dev"), "bun run dev");
		assert_eq!(Manager::Npm.run("test:unit"), "npm run test:unit");
		assert_eq!(Manager::Pnpm.run("build all"), "pnpm run 'build all'");
		assert_eq!(Manager::Yarn.run("it's"), r"yarn run 'it'\''s'");
		assert_eq!(Manager::Yarn.install(), "yarn install");
	}
}
