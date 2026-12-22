//! Lockfiles as one package graph: `Cargo.lock`, `bun.lock`,
//! `package-lock.json` (and `npm-shrinkwrap.json`), `pnpm-lock.yaml`,
//! `yarn.lock` (classic and Berry).

mod cargo;
mod npm;
mod pnpm;
mod yarn;

use std::{cmp::Ordering, collections::BTreeMap};

use crate::{Ecosystem, Error, semver::Version, workspace::Workspace};

/// A locked package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
	/// Its name.
	pub name:     String,
	/// The version locked.
	pub version:  String,
	/// Where from (`registry+https://…`, a URL, `path:`, `git+…`; `None`:
	/// a workspace member).
	pub source:   Option<String>,
	/// Its integrity or checksum, as written.
	pub checksum: Option<String>,
	/// The packages it depends on (indices into [`Lock::packages`]).
	pub deps:     Vec<usize>,
	/// A workspace member or the root project.
	pub member:   bool,
	/// A member's folder relative to the lockfile's, `/`-separated (`""`:
	/// the root), where known: npm lockfiles record it,
	/// [`Lock::fit`] tells it for `Cargo.lock`.
	pub dir:      Option<String>,
}

/// A lockfile's packages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
	/// Whose.
	pub ecosystem: Ecosystem,
	/// Every package, members first, then by name and version.
	pub packages:  Vec<Package>,
}

impl Lock {
	/// Reads `text`, a lockfile named `name` (`Cargo.lock`, `bun.lock`, …;
	/// case-insensitive).
	///
	/// # Errors
	///
	/// [`Error::Unknown`] for a name it does not read, [`Error::Syntax`] when
	/// the text does not parse.
	pub fn parse(name: &str, text: &str) -> Result<Self, Error> {
		use aiden_filetype::FileType as F;
		let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
		let (ecosystem, graph) = match F::from_name(file.as_bytes()) {
			Some(F::CargoLock) => (Ecosystem::Cargo, cargo::parse(text)?),
			Some(F::BunLock) => (Ecosystem::Npm, npm::bun(text)?),
			Some(F::NpmLock) => (Ecosystem::Npm, npm::package_lock(text)?),
			Some(F::PnpmLock) => (Ecosystem::Npm, pnpm::parse(text)?),
			Some(F::YarnLock) => (Ecosystem::Npm, yarn::parse(text)?),
			_ => return Err(Error::Unknown(name.to_owned())),
		};
		Ok(graph.finish(ecosystem))
	}

	/// The member in folder `dir` (relative to the lockfile's, `""` for
	/// the root), else the one named `name`.
	pub fn member(&self, dir: Option<&str>, name: Option<&str>) -> Option<usize> {
		let members = || self.packages.iter().enumerate().filter(|(_, p)| p.member);
		members()
			.find(|(_, p)| dir.is_some() && p.dir.as_deref() == dir)
			.or_else(|| members().find(|(_, p)| name.is_some_and(|n| p.name == n)))
			.map(|(i, _)| i)
	}

	/// Fits the lock to `ws`, the workspace whose root holds the lockfile:
	/// members the lockfile records a folder for take that member's name
	/// (a pnpm importer nothing links to is named by its folder) and its
	/// version where the lockfile has none; members found by name learn
	/// their folder; packages without a source that no member is (Cargo's
	/// path and `[patch]` crates) stop being members.
	pub fn fit(&mut self, ws: &Workspace) {
		for p in &mut self.packages {
			if !p.member {
				continue;
			}
			let found = match &p.dir {
				Some(dir) => ws.members.iter().find(|m| m.dir == *dir),
				None => ws.member(&p.name),
			};
			let Some(m) = found else {
				// npm lockfiles know their members better than a stale tree.
				p.member = p.dir.is_some();
				continue;
			};
			if let Some(name) = &m.name {
				p.name.clone_from(name);
			}
			if p.version.is_empty()
				&& let Some(v) = &m.version
			{
				p.version.clone_from(v);
			}
			p.dir = Some(m.dir.clone());
		}
		self.packages = sorted(std::mem::take(&mut self.packages));
	}

	/// The package `name` at `version`.
	pub fn find(&self, name: &str, version: &str) -> Option<usize> {
		self
			.packages
			.iter()
			.position(|p| p.name == name && p.version == version)
	}

	/// The packages that depend on `pkg` directly.
	pub fn dependents(&self, pkg: usize) -> Vec<usize> {
		(0..self.packages.len())
			.filter(|&i| self.packages[i].deps.contains(&pkg))
			.collect()
	}

	/// Why `pkg` is locked: up to `max` shortest paths from a member to it,
	/// each member first and `pkg` last, shortest first.
	///
	/// Each path is a shortest one from its member; paths of equal length
	/// come in index order. A lockfile without members (classic
	/// `yarn.lock`) starts from the packages nothing depends on.
	pub fn why(&self, pkg: usize, max: usize) -> Vec<Vec<usize>> {
		let n = self.packages.len();
		if pkg >= n || max == 0 {
			return Vec::new();
		}
		let mut dependents = vec![Vec::new(); n];
		for (i, p) in self.packages.iter().enumerate() {
			for &d in &p.deps {
				dependents[d].push(i);
			}
		}
		// Distance of every package to `pkg`, over reversed edges.
		let mut dist = vec![usize::MAX; n];
		dist[pkg] = 0;
		let mut queue = std::collections::VecDeque::from([pkg]);
		while let Some(at) = queue.pop_front() {
			for &up in &dependents[at] {
				if dist[up] == usize::MAX {
					dist[up] = dist[at] + 1;
					queue.push_back(up);
				}
			}
		}
		let has_members = self.packages.iter().any(|p| p.member);
		let sources = (0..n).filter(|&i| {
			dist[i] != usize::MAX
				&& if has_members {
					self.packages[i].member
				} else {
					dependents[i].is_empty()
				}
		});
		let mut paths = Vec::new();
		for source in sources {
			let mut path = vec![source];
			self.walk(&dist, &mut path, max, &mut paths);
		}
		paths.sort_by(|a: &Vec<usize>, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
		paths.truncate(max);
		paths
	}

	/// Extends `path` along edges that bring it one step closer to the
	/// target, collecting up to `max` complete paths from its first package.
	fn walk(
		&self,
		dist: &[usize],
		path: &mut Vec<usize>,
		max: usize,
		out: &mut Vec<Vec<usize>>,
	) -> usize {
		let at = *path.last().unwrap_or(&0);
		if dist[at] == 0 {
			out.push(path.clone());
			return 1;
		}
		let mut found = 0;
		for &next in &self.packages[at].deps {
			if found == max {
				break;
			}
			if dist[next] == dist[at] - 1 {
				path.push(next);
				found += self.walk(dist, path, max - found, out);
				path.pop();
			}
		}
		found
	}

	/// Every package `from` reaches, `from` excluded, each once.
	pub fn closure(&self, from: &[usize]) -> Vec<usize> {
		let mut seen = vec![false; self.packages.len()];
		let mut stack: Vec<usize> = from.iter().copied().filter(|&i| i < seen.len()).collect();
		for &i in &stack {
			seen[i] = true;
		}
		while let Some(at) = stack.pop() {
			for &next in &self.packages[at].deps {
				if !seen[next] {
					seen[next] = true;
					stack.push(next);
				}
			}
		}
		(0..seen.len())
			.filter(|i| seen[*i] && !from.contains(i))
			.collect()
	}

	/// Names locked at several versions: each group's packages, oldest
	/// version first; groups by name.
	pub fn duplicates(&self) -> Vec<Vec<usize>> {
		let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
		for (i, p) in self.packages.iter().enumerate() {
			groups.entry(&p.name).or_default().push(i);
		}
		groups
			.into_values()
			.filter(|g| g.len() > 1)
			.map(|mut g| {
				g.sort_by(|&a, &b| self.order(a, b));
				g
			})
			.collect()
	}

	/// Packages `a` and `b` by version.
	fn order(&self, a: usize, b: usize) -> Ordering {
		cmp_versions(&self.packages[a].version, &self.packages[b].version)
	}
}

/// Versions by semver precedence where both parse, else as text (parsed
/// ones first).
fn cmp_versions(a: &str, b: &str) -> Ordering {
	match (Version::parse(a), Version::parse(b)) {
		(Some(x), Some(y)) => x.cmp(&y),
		(Some(_), None) => Ordering::Less,
		(None, Some(_)) => Ordering::Greater,
		(None, None) => a.cmp(b),
	}
}

/// A difference between two versions of a lockfile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
	/// A package only the new one has (index into the new lock).
	Added(usize),
	/// A package only the old one has (index into the old lock).
	Removed(usize),
	/// A name whose version changed (old index, new index).
	Updated(usize, usize),
}

/// What changed from `old` to `new`, by name: updated first, then added,
/// then removed, each by name.
///
/// A name locked at several versions keeps the versions both have; the
/// rest pair up oldest with oldest as updates, the surplus added or
/// removed.
pub fn diff(old: &Lock, new: &Lock) -> Vec<Change> {
	fn by_name(lock: &Lock) -> BTreeMap<&str, Vec<usize>> {
		let mut map: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
		for (i, p) in lock.packages.iter().enumerate() {
			map.entry(p.name.as_str()).or_default().push(i);
		}
		map
	}
	let (before, after) = (by_name(old), by_name(new));
	let mut names: Vec<&str> = before.keys().chain(after.keys()).copied().collect();
	names.sort_unstable();
	names.dedup();
	let (mut updated, mut added, mut removed) = (Vec::new(), Vec::new(), Vec::new());
	let empty = Vec::new();
	for name in names {
		let was = before.get(name).unwrap_or(&empty);
		let now = after.get(name).unwrap_or(&empty);
		let version = |lock: &Lock, i: usize| lock.packages[i].version.clone();
		let mut gone: Vec<usize> = was
			.iter()
			.copied()
			.filter(|&i| !now.iter().any(|&j| version(new, j) == version(old, i)))
			.collect();
		let mut came: Vec<usize> = now
			.iter()
			.copied()
			.filter(|&j| !was.iter().any(|&i| version(old, i) == version(new, j)))
			.collect();
		gone.sort_by(|&a, &b| old.order(a, b));
		came.sort_by(|&a, &b| new.order(a, b));
		let pairs = gone.len().min(came.len());
		updated.extend((0..pairs).map(|k| Change::Updated(gone[k], came[k])));
		added.extend(came[pairs..].iter().map(|&j| Change::Added(j)));
		removed.extend(gone[pairs..].iter().map(|&i| Change::Removed(i)));
	}
	updated.extend(added);
	updated.extend(removed);
	updated
}

/// The npm registry, the source of packages a lockfile leaves at the
/// default.
const NPM_REGISTRY: &str = "https://registry.npmjs.org/";

/// A lockfile's packages while it is read: dependencies are indices into
/// this unsorted list.
#[derive(Default)]
struct Graph {
	packages: Vec<Package>,
	/// Non-member packages by name and version, for merging repeats.
	by_key:   BTreeMap<(String, String), usize>,
}

impl Graph {
	/// Member package `name` in folder `dir`, when the lockfile records it
	/// (never merged).
	fn member(&mut self, name: &str, version: &str, dir: Option<&str>) -> usize {
		self.packages.push(Package {
			name:     name.to_owned(),
			version:  version.to_owned(),
			source:   None,
			checksum: None,
			deps:     Vec::new(),
			member:   true,
			dir:      dir.map(str::to_owned),
		});
		self.packages.len() - 1
	}

	/// Package `name@version`, the one already read when it repeats.
	fn package(&mut self, name: &str, version: &str) -> usize {
		let key = (name.to_owned(), version.to_owned());
		if let Some(&i) = self.by_key.get(&key) {
			return i;
		}
		let i = self.member(name, version, None);
		self.packages[i].member = false;
		self.by_key.insert(key, i);
		i
	}

	/// Fills in where `i` comes from and its checksum where still unknown.
	fn describe(&mut self, i: usize, source: Option<String>, checksum: Option<String>) {
		let p = &mut self.packages[i];
		if p.source.is_none() {
			p.source = source;
		}
		if p.checksum.is_none() {
			p.checksum = checksum;
		}
	}

	fn depend(&mut self, from: usize, to: usize) {
		self.packages[from].deps.push(to);
	}

	/// The lock (see [`sorted`]).
	fn finish(self, ecosystem: Ecosystem) -> Lock {
		Lock { ecosystem, packages: sorted(self.packages) }
	}
}

/// `packages` members first, then by name and version, dependencies
/// renumbered, sorted and each once.
fn sorted(packages: Vec<Package>) -> Vec<Package> {
	let mut order: Vec<usize> = (0..packages.len()).collect();
	order.sort_by(|&a, &b| {
		let (p, q) = (&packages[a], &packages[b]);
		q.member
			.cmp(&p.member)
			.then_with(|| p.name.cmp(&q.name))
			.then_with(|| cmp_versions(&p.version, &q.version))
			.then_with(|| p.source.cmp(&q.source))
	});
	let mut new_index = vec![0; order.len()];
	for (new, &old) in order.iter().enumerate() {
		new_index[old] = new;
	}
	let mut slots: Vec<Option<Package>> = packages.into_iter().map(Some).collect();
	order
		.iter()
		.filter_map(|&old| slots[old].take())
		.map(|mut p| {
			for d in &mut p.deps {
				*d = new_index[*d];
			}
			p.deps.sort_unstable();
			p.deps.dedup();
			p
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A lock built by hand: `(name, version, member, deps)`.
	fn lock(rows: &[(&str, &str, bool, &[usize])]) -> Lock {
		Lock {
			ecosystem: Ecosystem::Npm,
			packages:  rows
				.iter()
				.map(|&(name, version, member, deps)| Package {
					name: name.into(),
					version: version.into(),
					source: None,
					checksum: None,
					deps: deps.to_vec(),
					member,
					dir: None,
				})
				.collect(),
		}
	}

	/// app → ui → react; app → react-dom → react, scheduler; app → lodash;
	/// ui → lodash@3 (a duplicate).
	fn sample() -> Lock {
		lock(&[
			("app", "1.0.0", true, &[1, 3, 4, 5]),
			("ui", "0.1.0", true, &[2, 4]),
			("lodash", "3.10.1", false, &[]),
			("lodash", "4.17.21", false, &[]),
			("react", "18.3.1", false, &[7]),
			("react-dom", "18.3.1", false, &[4, 6]),
			("scheduler", "0.23.2", false, &[7]),
			("loose-envify", "1.4.0", false, &[]),
		])
	}

	#[test]
	fn why_gives_shortest_paths_from_members() {
		let l = sample();
		assert_eq!(l.why(4, 10), [vec![0, 4], vec![1, 4]]);
		// Through react-dom is longer, so not a shortest path from app.
		assert_eq!(l.why(7, 10), [vec![0, 4, 7], vec![1, 4, 7]]);
		assert_eq!(l.why(7, 1), [vec![0, 4, 7]]);
		assert_eq!(l.why(1, 5), [vec![1], vec![0, 1]]);
		assert_eq!(l.why(2, 5), [vec![1, 2], vec![0, 1, 2]]);
		assert!(l.why(99, 5).is_empty());
	}

	#[test]
	fn why_without_members_starts_at_roots() {
		let l = lock(&[
			("a", "1.0.0", false, &[2]),
			("b", "1.0.0", false, &[2]),
			("c", "1.0.0", false, &[]),
		]);
		assert_eq!(l.why(2, 5), [vec![0, 2], vec![1, 2]]);
	}

	#[test]
	fn dependents_closure_and_duplicates() {
		let l = sample();
		assert_eq!(l.dependents(4), [0, 1, 5]);
		assert_eq!(l.closure(&[5]), [4, 6, 7]);
		assert_eq!(l.closure(&[0]), [1, 2, 3, 4, 5, 6, 7]);
		assert_eq!(l.duplicates(), [vec![2, 3]]);
	}

	#[test]
	fn diff_orders_updated_added_removed() {
		let old = lock(&[
			("app", "1.0.0", true, &[]),
			("a", "1.0.0", false, &[]),
			("b", "1.0.0", false, &[]),
			("c", "1.0.0", false, &[]),
			("d", "1.0.0", false, &[]),
			("d", "2.0.0", false, &[]),
		]);
		let new = lock(&[
			("app", "1.0.0", true, &[]),
			("a", "1.1.0", false, &[]),
			("c", "1.0.0", false, &[]),
			("d", "2.0.0", false, &[]),
			("d", "3.0.0", false, &[]),
			("e", "0.1.0", false, &[]),
			("aa", "1.0.0", false, &[]),
		]);
		assert_eq!(diff(&old, &new), [
			Change::Updated(1, 1),
			Change::Updated(4, 4),
			Change::Added(6),
			Change::Added(5),
			Change::Removed(2),
		]);
		assert!(diff(&new, &new).is_empty());
	}

	fn ws(ecosystem: Ecosystem, members: &[(&str, &str, &str)]) -> Workspace {
		Workspace {
			ecosystem,
			root: std::path::PathBuf::new(),
			manifest: std::path::PathBuf::new(),
			globs: Vec::new(),
			members: members
				.iter()
				.map(|&(dir, name, version)| crate::workspace::Member {
					name:    Some(name.into()),
					version: (!version.is_empty()).then(|| version.into()),
					dir:     dir.into(),
				})
				.collect(),
			catalogs: Vec::new(),
		}
	}

	fn rows(l: &Lock) -> Vec<(String, bool, Option<String>, Vec<String>)> {
		l.packages
			.iter()
			.map(|p| {
				let deps = p.deps.iter().map(|&d| l.packages[d].name.clone()).collect();
				(format!("{}@{}", p.name, p.version), p.member, p.dir.clone(), deps)
			})
			.collect()
	}

	#[test]
	fn fit_tells_cargo_members_from_path_crates() {
		let text = "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = \
		            [\"mio\", \"util\"]\n\n[[package]]\nname = \"mio\"\nversion = \
		            \"1.0.0\"\n\n[[package]]\nname = \"util\"\nversion = \"0.1.0\"\n";
		let mut l = Lock::parse("Cargo.lock", text).expect("parses");
		assert!(l.packages.iter().all(|p| p.member));
		l.fit(&ws(Ecosystem::Cargo, &[("", "app", "0.1.0"), ("crates/util", "util", "0.1.0")]));
		let some = |s: &str| Some(s.to_owned());
		assert_eq!(rows(&l), [
			("app@0.1.0".into(), true, some(""), vec!["util".into(), "mio".into()]),
			("util@0.1.0".into(), true, some("crates/util"), vec![]),
			("mio@1.0.0".into(), false, None, vec![]),
		]);
		assert_eq!(l.member(Some("crates/util"), None), Some(1));
		assert_eq!(l.member(Some("nowhere"), Some("app")), Some(0));
		assert_eq!(l.member(None, Some("mio")), None);
	}

	#[test]
	fn fit_names_pnpm_importers_by_folder() {
		let text = "lockfileVersion: '9.0'\nimporters:\n  .:\n    devDependencies:\n      \
		            typescript:\n        specifier: ^5.6.0\n        version: 5.6.2\n  \
		            packages/ui:\n    dependencies: {}\npackages:\n  typescript@5.6.2:\n    \
		            resolution: {integrity: sha512-x}\nsnapshots:\n  typescript@5.6.2: {}\n";
		let mut l = Lock::parse("pnpm-lock.yaml", text).expect("parses");
		let names: Vec<&str> = l.packages.iter().map(|p| p.name.as_str()).collect();
		assert_eq!(names, [".", "packages/ui", "typescript"]);
		l.fit(&ws(Ecosystem::Npm, &[("", "mono", ""), ("packages/ui", "@acme/ui", "1.0.0")]));
		let some = |s: &str| Some(s.to_owned());
		assert_eq!(rows(&l), [
			("@acme/ui@1.0.0".into(), true, some("packages/ui"), vec![]),
			("mono@".into(), true, some(""), vec!["typescript".into()]),
			("typescript@5.6.2".into(), false, None, vec![]),
		]);
	}

	#[test]
	fn unknown_names() {
		assert_eq!(Lock::parse("bun.lockb", ""), Err(Error::Unknown("bun.lockb".into())));
		assert!(matches!(Lock::parse("dir/CARGO.LOCK", "[[package]\n"), Err(Error::Syntax(_))));
	}
}
