//! The explorer's logic apart from the DOM: which packages a scope lists,
//! what a workspace member uses, how a source reads, machine strings
//! shortened in the middle.

use aiden_deps::{
	Ecosystem,
	lock::{Change, Lock},
	semver::{Jump, Version, jump},
};

use crate::data::form::model::floor;

/// What the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
	/// Every package.
	All,
	/// What changed since `HEAD`.
	Head,
	/// Names locked at several versions.
	Dups,
	/// The workspace's members.
	Workspace,
}

/// How a listed package changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delta {
	/// Not compared.
	Same,
	/// A newer version since `HEAD`.
	Up,
	/// An older version since `HEAD`.
	Down,
	/// New since `HEAD`.
	Added,
	/// Gone since `HEAD`.
	Removed,
}

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
	/// The package in the lock (`None`: removed).
	pub new:   Option<usize>,
	/// The package in `HEAD`'s lock (updated and removed ones).
	pub old:   Option<usize>,
	/// How it changed.
	pub delta: Delta,
}

impl Entry {
	/// The package's name.
	pub fn name<'a>(&self, lock: &'a Lock, head: Option<&'a Lock>) -> &'a str {
		match (self.new, self.old, head) {
			(Some(n), ..) => &lock.packages[n].name,
			(None, Some(o), Some(h)) => &h.packages[o].name,
			_ => "",
		}
	}
}

/// Whether `name` holds `query` (any case; everything for an empty one).
fn hit(name: &str, query: &str) -> bool {
	query.is_empty() || name.to_lowercase().contains(&query.to_lowercase())
}

/// The rows `scope` lists, `query` filtering names (and members' folders).
pub fn entries(
	lock: &Lock,
	head: Option<&Lock>,
	changes: &[Change],
	dups: &[Vec<usize>],
	scope: Scope,
	query: &str,
) -> Vec<Entry> {
	let query = query.trim();
	let mut out: Vec<Entry> = match scope {
		Scope::All => (0..lock.packages.len())
			.map(|i| Entry { new: Some(i), old: None, delta: Delta::Same })
			.collect(),
		Scope::Head => changes
			.iter()
			.map(|c| match *c {
				Change::Updated(o, n) => {
					let older = head.zip(Some(lock)).is_some_and(|(h, l)| {
						Version::parse(&h.packages[o].version) > Version::parse(&l.packages[n].version)
					});
					Entry {
						new:   Some(n),
						old:   Some(o),
						delta: if older { Delta::Down } else { Delta::Up },
					}
				},
				Change::Added(n) => Entry { new: Some(n), old: None, delta: Delta::Added },
				Change::Removed(o) => Entry { new: None, old: Some(o), delta: Delta::Removed },
			})
			.collect(),
		Scope::Dups => dups
			.iter()
			.flatten()
			.map(|&i| Entry { new: Some(i), old: None, delta: Delta::Same })
			.collect(),
		Scope::Workspace => (0..lock.packages.len())
			.filter(|&i| lock.packages[i].member)
			.map(|i| Entry { new: Some(i), old: None, delta: Delta::Same })
			.collect(),
	};
	out.retain(|e| {
		hit(e.name(lock, head), query)
			|| (scope == Scope::Workspace
				&& !query.is_empty()
				&& e
					.new
					.and_then(|n| lock.packages[n].dir.as_deref())
					.is_some_and(|d| hit(d, query)))
	});
	out
}

/// Member `name`'s folder `dir` when the name doesn't tell it (`apps/web`
/// for `console`; nothing for the root, `lib/editor` for
/// `aiden-editor` or `packages/ui` for `@acme/ui`).
pub fn folder_hint<'a>(name: &str, dir: &'a str) -> Option<&'a str> {
	let leaf = dir.rsplit('/').next().unwrap_or(dir);
	let told = name
		.strip_suffix(leaf)
		.is_some_and(|head| head.is_empty() || head.ends_with(['-', '_', '/', '.']));
	(!dir.is_empty() && !told).then_some(dir)
}

/// What member `pkg` uses directly: the members, then the rest, each by
/// name.
pub fn member_deps(lock: &Lock, pkg: usize) -> (Vec<usize>, Vec<usize>) {
	let mut deps = lock.packages[pkg].deps.clone();
	deps.sort_by(|&a, &b| lock.packages[a].name.cmp(&lock.packages[b].name));
	deps.into_iter().partition(|&d| lock.packages[d].member)
}

/// How many packages outside the workspace `pkg` pulls in, through
/// members too.
pub fn pulls_in(lock: &Lock, pkg: usize) -> usize {
	lock
		.closure(&[pkg])
		.into_iter()
		.filter(|&i| !lock.packages[i].member)
		.count()
}

/// How a package's source reads in a chip: `crates.io`, `npm`, `git`,
/// `path`, `workspace`, else the registry's host.
pub fn source_label(source: Option<&str>, member: bool, ecosystem: Ecosystem) -> String {
	if member {
		return String::from("workspace");
	}
	let Some(s) = source else {
		return String::from(match ecosystem {
			Ecosystem::Cargo => "path",
			Ecosystem::Npm => "npm",
		});
	};
	if s.contains("crates.io-index") || s.contains("index.crates.io") {
		String::from("crates.io")
	} else if s.contains("registry.npmjs.org") || s.contains("registry.yarnpkg.com") {
		String::from("npm")
	} else if s.starts_with("git") || s.contains(".git#") {
		String::from("git")
	} else if s.starts_with("path")
		|| s.starts_with("file:")
		|| s.starts_with("link:")
		|| s.starts_with("workspace:")
	{
		String::from("path")
	} else {
		let rest = s.split_once("://").map_or(s, |(_, r)| r);
		rest.split(['/', ':']).next().unwrap_or(rest).to_owned()
	}
}

/// `text` cut to `max` characters by an ellipsis in the middle (hashes
/// and URLs keep both ends).
pub fn middle(text: &str, max: usize) -> String {
	let n = text.chars().count();
	if n <= max || max < 5 {
		return text.to_owned();
	}
	let tail = (max - 1) / 2;
	let head = max - 1 - tail;
	let start: String = text.chars().take(head).collect();
	let end: String = text.chars().skip(n - tail).collect();
	format!("{start}…{end}")
}

/// The step from `old` to `new`, if both read as versions.
pub fn step(old: &str, new: &str) -> Option<Jump> {
	Some(jump(&Version::parse(old)?, &Version::parse(new)?))
}

/// Whether a Rust version `need` fits the workspace's `have` (`None`:
/// either doesn't read).
pub fn fits(need: &str, have: &str) -> Option<bool> {
	Some(floor(need)? <= floor(have)?)
}

#[cfg(test)]
mod tests {
	use aiden_deps::lock::Package;

	use super::*;

	fn lock(names: &[(&str, &str)]) -> Lock {
		Lock {
			ecosystem: Ecosystem::Cargo,
			packages:  names
				.iter()
				.map(|&(name, version)| Package {
					name:     name.into(),
					version:  version.into(),
					source:   None,
					checksum: None,
					deps:     Vec::new(),
					member:   false,
					dir:      None,
				})
				.collect(),
		}
	}

	#[test]
	fn scopes_list_their_rows_and_the_filter_narrows_them() {
		let new = lock(&[
			("bitflags", "1.3.2"),
			("bitflags", "2.6.0"),
			("jiff", "0.1.15"),
			("tokio", "1.42.0"),
		]);
		let old = lock(&[("chrono", "0.4.38"), ("tokio", "1.41.1"), ("zeta", "2.0.0")]);
		let changes = [Change::Updated(1, 3), Change::Added(2), Change::Removed(0)];
		let dups = [vec![0, 1]];
		let head = entries(&new, Some(&old), &changes, &dups, Scope::Head, "");
		assert_eq!(head[0], Entry { new: Some(3), old: Some(1), delta: Delta::Up });
		assert_eq!(head[1].delta, Delta::Added);
		assert_eq!(head[2], Entry { new: None, old: Some(0), delta: Delta::Removed });
		assert_eq!(head[2].name(&new, Some(&old)), "chrono");
		assert_eq!(entries(&new, Some(&old), &changes, &dups, Scope::All, "").len(), 4);
		assert_eq!(entries(&new, Some(&old), &changes, &dups, Scope::Dups, "").len(), 2);
		let found = entries(&new, Some(&old), &changes, &dups, Scope::All, "TOK");
		assert_eq!(found, [Entry { new: Some(3), old: None, delta: Delta::Same }]);
		let down = entries(&new, Some(&old), &[Change::Updated(2, 0)], &dups, Scope::Head, "");
		assert_eq!(down[0].delta, Delta::Down);
	}

	/// A workspace of `app` (in `crates/app`, using `core` and a
	/// `[patch]`ed `mio`) and `core` (in `crates/core`, using `libc`).
	fn workspace_lock() -> Lock {
		let text = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = ["core", "mio", "serde"]

[[package]]
name = "core"
version = "0.2.0"
dependencies = ["libc"]

[[package]]
name = "libc"
version = "0.2.169"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "mio"
version = "1.0.3"
dependencies = ["libc"]

[[package]]
name = "serde"
version = "1.0.217"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
		let mut lock = Lock::parse("Cargo.lock", text).unwrap();
		let member = |name: &str, dir: &str| aiden_deps::workspace::Member {
			name:    Some(name.into()),
			version: None,
			dir:     dir.into(),
		};
		lock.fit(&aiden_deps::workspace::Workspace {
			ecosystem: Ecosystem::Cargo,
			root:      "/ws".into(),
			manifest:  "/ws/Cargo.toml".into(),
			globs:     vec!["crates/*".into()],
			members:   vec![member("app", "crates/app"), member("core", "crates/core")],
			catalogs:  Vec::new(),
		});
		lock
	}

	#[test]
	fn the_workspace_scope_lists_only_members_by_name_or_folder() {
		let lock = workspace_lock();
		let names = |scope, query| -> Vec<&str> {
			entries(&lock, None, &[], &[], scope, query)
				.iter()
				.map(|e| e.name(&lock, None))
				.collect()
		};
		// The patched `mio` has no source but is no member.
		assert_eq!(names(Scope::Workspace, ""), ["app", "core"]);
		assert_eq!(names(Scope::Workspace, "crates/co"), ["core"]);
		assert_eq!(names(Scope::Workspace, "mio"), Vec::<&str>::new());
		// Folders only filter members.
		assert_eq!(names(Scope::All, "crates"), Vec::<&str>::new());
		let mio = lock.find("mio", "1.0.3").unwrap();
		assert_eq!(source_label(None, lock.packages[mio].member, lock.ecosystem), "path");
	}

	#[test]
	fn a_member_splits_its_deps_and_counts_what_it_pulls_in() {
		let lock = workspace_lock();
		let app = lock.member(Some("crates/app"), None).unwrap();
		let core = lock.member(None, Some("core")).unwrap();
		let names = |ids: Vec<usize>| -> Vec<String> {
			ids.into_iter()
				.map(|i| lock.packages[i].name.clone())
				.collect()
		};
		let (members, others) = member_deps(&lock, app);
		assert_eq!(names(members), ["core"]);
		assert_eq!(names(others), ["mio", "serde"]);
		// libc comes through core and mio; core itself is no outside package.
		assert_eq!(pulls_in(&lock, app), 3);
		assert_eq!(pulls_in(&lock, core), 1);
		assert_eq!(folder_hint("console", "apps/web"), Some("apps/web"));
		assert_eq!(folder_hint("aiden-editor", "crates/editor"), None);
		assert_eq!(folder_hint("@acme/ui", "packages/ui"), None);
		assert_eq!(folder_hint("build", "crates/rebuild"), Some("crates/rebuild"));
		assert_eq!(folder_hint("root", ""), None);
	}

	#[test]
	fn sources_read_as_their_registry() {
		let crates = "registry+https://github.com/rust-lang/crates.io-index";
		assert_eq!(source_label(Some(crates), false, Ecosystem::Cargo), "crates.io");
		assert_eq!(
			source_label(Some("sparse+https://index.crates.io/"), false, Ecosystem::Cargo),
			"crates.io"
		);
		assert_eq!(
			source_label(Some("git+https://github.com/a/b?rev=1#abc"), false, Ecosystem::Cargo),
			"git"
		);
		assert_eq!(
			source_label(
				Some("https://registry.npmjs.org/zod/-/zod-3.23.8.tgz"),
				false,
				Ecosystem::Npm
			),
			"npm"
		);
		assert_eq!(
			source_label(Some("registry+https://my.corp/index"), false, Ecosystem::Cargo),
			"my.corp"
		);
		assert_eq!(source_label(None, true, Ecosystem::Cargo), "workspace");
		assert_eq!(source_label(None, false, Ecosystem::Cargo), "path");
	}

	#[test]
	fn long_strings_keep_both_ends() {
		let sum = "5cec9b21b0450273a1d2c3e4f5a6b7c8d9e0f1a2b3c4d5e6d6f84fbe25";
		let short = middle(sum, 27);
		assert_eq!(short.chars().count(), 27);
		assert!(short.starts_with("5cec9b21b0450"));
		assert!(short.ends_with("d6f84fbe25"));
		assert_eq!(middle("short", 27), "short");
	}

	#[test]
	fn rust_versions_fit_or_not() {
		assert_eq!(fits("1.70", "1.85"), Some(true));
		assert_eq!(fits("1.86.0", "1.85"), Some(false));
		assert_eq!(fits("nightly", "1.85"), None);
		assert_eq!(step("1.41.1", "1.42.0"), Some(Jump::Minor));
	}
}
