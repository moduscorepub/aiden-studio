//! The form's logic apart from the DOM: which manifest a path is, its
//! dependency groups and rows, what the lockfile says about them, the text
//! the version popover writes, and edits that take several steps (moving a
//! dependency between tables, inserting into a table that may not exist).

use std::path::{Path, PathBuf};

use aiden_data::{EditError, Format, New, NodeId, Op, Seg, Splice, Tree, Value};
use aiden_deps::{
	Ecosystem, cargo,
	lock::{Lock, Package},
	npm::{self, Spec},
	semver::{Flavor, Range as Req, Style, Version},
	workspace::Workspace,
};

/// Which manifest a form shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recipe {
	/// `package.json`.
	Npm,
	/// `Cargo.toml`.
	Cargo,
}

impl Recipe {
	/// The recipe of the file at `path`, by its name.
	pub fn of(path: &str) -> Option<Self> {
		let name = Path::new(path).file_name()?.to_str()?;
		if name.eq_ignore_ascii_case("package.json") {
			Some(Self::Npm)
		} else if name.eq_ignore_ascii_case("Cargo.toml") {
			Some(Self::Cargo)
		} else {
			None
		}
	}

	/// Its range syntax.
	pub const fn flavor(self) -> Flavor {
		match self {
			Self::Npm => Flavor::Npm,
			Self::Cargo => Flavor::Cargo,
		}
	}

	/// Its registry.
	pub const fn ecosystem(self) -> Ecosystem {
		match self {
			Self::Npm => Ecosystem::Npm,
			Self::Cargo => Ecosystem::Cargo,
		}
	}
}

/// A manifest as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Manifest {
	/// `package.json`.
	Npm(npm::Manifest),
	/// `Cargo.toml`.
	Cargo(cargo::Manifest),
}

impl Manifest {
	/// Reads `text` as `recipe`'s manifest.
	pub fn parse(recipe: Recipe, text: &str) -> Option<Self> {
		match recipe {
			Recipe::Npm => npm::Manifest::parse(text).ok().map(Self::Npm),
			Recipe::Cargo => cargo::Manifest::parse(text).ok().map(Self::Cargo),
		}
	}

	/// The package's own name.
	pub fn name(&self) -> Option<&str> {
		match self {
			Self::Npm(m) => m.name.as_deref(),
			Self::Cargo(m) => m.package.as_ref()?.name.as_deref(),
		}
	}
}

/// A dependency table: a tab of the form.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Group {
	/// A `package.json` table.
	Npm(npm::Group),
	/// A `Cargo.toml` table, under `[target.'…']` when it names a target.
	Cargo(cargo::DepKind, Option<String>),
}

impl Group {
	/// The table's key in `Cargo.toml`.
	pub const fn cargo_table(kind: cargo::DepKind) -> &'static str {
		match kind {
			cargo::DepKind::Normal => "dependencies",
			cargo::DepKind::Dev => "dev-dependencies",
			cargo::DepKind::Build => "build-dependencies",
		}
	}

	/// The table's path from the root.
	pub fn path(&self) -> Vec<Seg> {
		match self {
			Self::Npm(g) => vec![Seg::key(g.key())],
			Self::Cargo(kind, None) => vec![Seg::key(Self::cargo_table(*kind))],
			Self::Cargo(kind, Some(t)) => {
				vec![Seg::key("target"), Seg::key(t.as_str()), Seg::key(Self::cargo_table(*kind))]
			},
		}
	}

	/// Every key a dependency table has at the root (new tables go after
	/// the last of them).
	pub const fn roots(recipe: Recipe) -> &'static [&'static str] {
		match recipe {
			Recipe::Npm => {
				&["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"]
			},
			Recipe::Cargo => &["dependencies", "dev-dependencies", "build-dependencies", "target"],
		}
	}
}

/// Where a dependency comes from, as the form shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
	/// A registry: a range, a dist-tag or an `npm:` alias.
	Registry,
	/// The workspace's: Cargo's `x.workspace = true`, npm's `workspace:`
	/// or a range a sibling member's version satisfies (npm, Yarn and Bun
	/// link those).
	Workspace,
	/// `catalog:` or `catalog:name`: the range a workspace catalog sets.
	Catalog(String),
	/// A path (`path = "…"`, npm `file:`/`link:`/`portal:`, a bare path).
	Path(String),
	/// A git repository and the commit, branch or tag named after `#`.
	Git {
		/// The repository.
		repo: String,
		/// The ref named.
		at:   Option<String>,
	},
	/// A tarball URL.
	Url(String),
	/// A JSR package.
	Jsr,
	/// Anything else (Yarn's `patch:`, a malformed range).
	Other,
}

impl Origin {
	/// Whether the registry knows the row's package: its releases may be
	/// asked and offered.
	pub const fn registry(&self) -> bool {
		matches!(self, Self::Registry)
	}
}

/// A dependency row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
	/// Its key.
	pub name:     String,
	/// The package it names (Cargo's `package = "…"`, an `npm:` alias's or
	/// `jsr:` package, else `name`).
	pub package:  String,
	/// The value as written (Cargo: the requirement).
	pub req:      Option<String>,
	/// The semver range versions are matched against: Cargo's requirement,
	/// npm's range (an alias's or JSR package's, a catalog's for
	/// `catalog:`); `None` for a dist-tag and the values no range governs.
	pub range:    Option<String>,
	/// Its table.
	pub group:    Group,
	/// Where from.
	pub origin:   Origin,
	/// Cargo `features`.
	pub features: Vec<String>,
	/// Cargo `optional = true`.
	pub optional: bool,
	/// Cargo `default-features` (false: `default-features = false`).
	pub defaults: bool,
}

/// The rows of `manifest`, in its order; `ws` (the workspace the package
/// belongs to) resolves `catalog:` values and tells sibling members.
pub fn rows(manifest: &Manifest, ws: Option<&Workspace>) -> Vec<Row> {
	match manifest {
		Manifest::Npm(m) => m
			.deps
			.iter()
			.map(|d| {
				let spec = Spec::parse(&d.range);
				let package = spec.package(&d.name).to_owned();
				let (origin, range) = npm_origin(&spec, &package, ws);
				Row {
					name: d.name.clone(),
					package,
					req: Some(d.range.clone()),
					range,
					group: Group::Npm(d.group),
					origin,
					features: Vec::new(),
					optional: d.group == npm::Group::Optional,
					defaults: true,
				}
			})
			.collect(),
		Manifest::Cargo(m) => m
			.deps
			.iter()
			.map(|d| Row {
				name:     d.name.clone(),
				package:  d.package.clone().unwrap_or_else(|| d.name.clone()),
				req:      d.req.clone(),
				range:    d.req.clone(),
				group:    Group::Cargo(d.kind, d.target.clone()),
				origin:   match &d.source {
					cargo::Source::Registry(_) => Origin::Registry,
					cargo::Source::Workspace => Origin::Workspace,
					cargo::Source::Path(p) => Origin::Path(p.clone()),
					cargo::Source::Git { url, at } => {
						Origin::Git { repo: url.clone(), at: at.clone() }
					},
				},
				features: d.features.clone(),
				optional: d.optional,
				defaults: d.default_features,
			})
			.collect(),
	}
}

/// Where an npm value points and the range it is matched against.
fn npm_origin(spec: &Spec, package: &str, ws: Option<&Workspace>) -> (Origin, Option<String>) {
	let range = spec.range().map(str::to_owned);
	let origin = match spec {
		Spec::Range(r) if sibling(ws, package, r) => Origin::Workspace,
		Spec::Range(_) | Spec::Tag(_) | Spec::Alias { .. } => Origin::Registry,
		Spec::Jsr { .. } => Origin::Jsr,
		Spec::Workspace { .. } => Origin::Workspace,
		Spec::Catalog(name) => {
			let range = ws
				.and_then(|ws| ws.catalog(name, package))
				.map(|(_, r)| r.to_owned());
			return (Origin::Catalog(name.clone()), range);
		},
		Spec::Path { path, .. } => Origin::Path(path.clone()),
		Spec::Git { repo, at } => Origin::Git { repo: repo.clone(), at: at.clone() },
		Spec::Url(url) => Origin::Url(url.clone()),
		Spec::Other(_) => Origin::Other,
	};
	(origin, range)
}

/// Whether range `range` of `package` links a sibling member of `ws`: one
/// of that name whose version it allows. npm, Yarn and Bun link those;
/// pnpm links `workspace:` values only.
fn sibling(ws: Option<&Workspace>, package: &str, range: &str) -> bool {
	let Some(ws) = ws.filter(|ws| ws.ecosystem == Ecosystem::Npm) else {
		return false;
	};
	if ws
		.manifest
		.file_name()
		.is_some_and(|n| n == "pnpm-workspace.yaml")
	{
		return false;
	}
	let Some(version) = ws.member(package).and_then(|m| m.version.as_deref()) else {
		return false;
	};
	match (Req::parse(range, Flavor::Npm), Version::parse(version)) {
		(Some(r), Some(v)) => r.matches(&v),
		_ => false,
	}
}

/// The dist-tag an npm value asks for (`latest`, `npm:react@next`).
pub fn tag(value: &str) -> Option<String> {
	match Spec::parse(value) {
		Spec::Tag(t) => Some(t),
		Spec::Alias { spec, .. } => match *spec {
			Spec::Tag(t) => Some(t),
			_ => None,
		},
		_ => None,
	}
}

/// `written` (a value of `recipe`'s manifest) with its range replaced by
/// `range`, keeping an alias's `npm:pkg@` or a `jsr:` prefix.
pub fn with_range(recipe: Recipe, written: &str, range: &str) -> String {
	match recipe {
		Recipe::Npm => Spec::parse(written).with_range(range),
		Recipe::Cargo => range.to_owned(),
	}
}

/// A git origin as a cell shows it: the repository without its scheme
/// and `.git`, then `#ref`.
pub fn git_label(repo: &str, at: Option<&str>) -> String {
	let mut r = repo;
	for prefix in ["git+", "https://", "http://", "ssh://", "git://", "file://", "git@"] {
		r = r.strip_prefix(prefix).unwrap_or(r);
	}
	for host in ["github:", "github.com/", "github.com:"] {
		r = r.strip_prefix(host).unwrap_or(r);
	}
	let r = r.strip_suffix(".git").unwrap_or(r);
	match at {
		Some(at) => format!("{r}#{at}"),
		None => r.to_owned(),
	}
}

/// The tabs: each group with its count, in the form's order. The main
/// table always shows; the others only when they have rows.
pub fn groups(recipe: Recipe, rows: &[Row]) -> Vec<(Group, usize)> {
	let count = |g: &Group| rows.iter().filter(|r| &r.group == g).count();
	let mut out: Vec<(Group, usize)> = Vec::new();
	match recipe {
		Recipe::Npm => {
			for g in npm::Group::ALL {
				let g = Group::Npm(g);
				let n = count(&g);
				if n > 0 || g == Group::Npm(npm::Group::Prod) {
					out.push((g, n));
				}
			}
		},
		Recipe::Cargo => {
			for kind in [cargo::DepKind::Normal, cargo::DepKind::Dev, cargo::DepKind::Build] {
				let g = Group::Cargo(kind, None);
				let n = count(&g);
				if n > 0 || kind == cargo::DepKind::Normal {
					out.push((g, n));
				}
			}
			for r in rows {
				if matches!(r.group, Group::Cargo(_, Some(_)))
					&& !out.iter().any(|(g, _)| *g == r.group)
				{
					out.push((r.group.clone(), count(&r.group)));
				}
			}
		},
	}
	out
}

/// The lockfile beside a manifest in `dir`: npm's detected manager's
/// lockfile in `dir` or a parent, Cargo's `Cargo.lock` at the workspace
/// root.
pub fn find_lock(manifest: &Manifest, dir: &Path) -> Option<PathBuf> {
	match manifest {
		Manifest::Npm(m) => npm::Manager::detect(m, dir).find_lock(dir),
		Manifest::Cargo(_) => {
			let root = cargo::workspace_root(dir).unwrap_or_else(|| dir.to_path_buf());
			Some(root.join("Cargo.lock")).filter(|p| p.is_file())
		},
	}
}

/// The name `row`'s package is locked under: a JSR package's npm
/// compatibility name (`@std/path` → `@jsr/std__path`), else its own.
pub fn lock_name(row: &Row) -> std::borrow::Cow<'_, str> {
	if row.origin == Origin::Jsr
		&& let Some((scope, name)) = row
			.package
			.strip_prefix('@')
			.and_then(|p| p.split_once('/'))
	{
		return format!("@jsr/{scope}__{name}").into();
	}
	row.package.as_str().into()
}

/// The lock's entry for the package in `dir` named `name`, the lockfile
/// in `lock_dir`: the member recorded for that folder, else the one of
/// that name.
pub fn owner(lock: &Lock, lock_dir: &Path, dir: &Path, name: Option<&str>) -> Option<usize> {
	let rel = dir.strip_prefix(lock_dir).ok().map(|rel| {
		rel.components()
			.map(|c| c.as_os_str().to_string_lossy())
			.collect::<Vec<_>>()
			.join("/")
	});
	lock.member(rel.as_deref(), name)
}

/// The package `package` locked for the lock's member `owner`: among the
/// owner's dependencies of that name the one `range` allows, else the
/// first; without one, the locked package `range` allows, else the first
/// locked.
pub fn locked<'a>(
	lock: &'a Lock,
	owner: Option<usize>,
	package: &str,
	range: Option<&Req>,
) -> Option<&'a Package> {
	let allows = |p: &Package| {
		range.is_some_and(|r| Version::parse(&p.version).is_some_and(|v| r.matches(&v)))
	};
	if let Some(owner) = owner.and_then(|o| lock.packages.get(o)) {
		let mut named = owner
			.deps
			.iter()
			.filter_map(|&d| lock.packages.get(d))
			.filter(|p| p.name == package);
		let first = named.clone().next();
		if let Some(p) = named.find(|p| allows(p)).or(first) {
			return Some(p);
		}
	}
	let mut named = lock.packages.iter().filter(|p| p.name == package);
	named
		.clone()
		.find(|p| !p.member && allows(p))
		.or_else(|| named.clone().find(|p| !p.member))
		.or_else(|| named.next())
}

/// Whether `row`'s locked `version` falls outside its range.
pub fn outside(row: &Row, flavor: Flavor, version: &str) -> bool {
	let (Some(req), Some(v)) =
		(row.range.as_deref().and_then(|r| Req::parse(r, flavor)), Version::parse(version))
	else {
		return false;
	};
	!req.matches(&v)
}

/// The rows the lock is behind on: a registry dependency it lacks, or
/// locks at a version outside its range (npm peers aside: managers may
/// leave them out).
pub fn stale<'a>(
	recipe: Recipe,
	rows: &'a [Row],
	lock: &Lock,
	owner: Option<usize>,
) -> Vec<&'a Row> {
	let flavor = recipe.flavor();
	rows
		.iter()
		.filter(|r| {
			matches!(r.origin, Origin::Registry | Origin::Catalog(_))
				&& r.group != Group::Npm(npm::Group::Peer)
		})
		.filter(|r| {
			let Some(req) = r.range.as_deref().and_then(|t| Req::parse(t, flavor)) else {
				return false;
			};
			match locked(lock, owner, &r.package, Some(&req)) {
				None => true,
				Some(p) => Version::parse(&p.version).is_some_and(|v| !req.matches(&v)),
			}
		})
		.collect()
}

/// The other versions of `name` in the lock than `version`, newest first.
pub fn also<'a>(lock: &'a Lock, name: &str, version: &str) -> Vec<&'a str> {
	let mut out: Vec<&str> = lock
		.packages
		.iter()
		.filter(|p| p.name == name && p.version != version)
		.map(|p| p.version.as_str())
		.collect();
	out.sort_by(|a, b| Version::parse(b).cmp(&Version::parse(a)));
	out.dedup();
	out
}

/// The requirement that would let `req` take `other` (a duplicate's
/// version), written as `req` is.
pub fn unify(req: &str, flavor: Flavor, other: &str) -> Option<String> {
	let r = Req::parse(req, flavor)?;
	let v = Version::parse(other)?;
	if r.matches(&v) || r.style() == Style::Other {
		return None;
	}
	Some(r.with(&v, r.style()))
}

/// The version a range starts at: `^1.2` → `1.2.0`, `~0.13` → `0.13.0`,
/// `=1.0.1` → `1.0.1` (`None`: no version to read).
pub fn floor(text: &str) -> Option<Version> {
	let t = text.trim().trim_start_matches(['^', '~', '=', 'v', ' ']);
	let t = t.split([' ', ',', '|']).next()?;
	let (core, rest) = match t.find(['-', '+']) {
		Some(i) => (&t[..i], &t[i..]),
		None => (t, ""),
	};
	let parts: Vec<&str> = core.split('.').collect();
	if parts.is_empty()
		|| parts.len() > 3
		|| parts
			.iter()
			.any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
	{
		return None;
	}
	let mut full = parts.join(".");
	for _ in parts.len()..3 {
		full.push_str(".0");
	}
	full.push_str(rest);
	Version::parse(&full)
}

/// `version` written fresh in `style`.
pub fn fresh(version: &Version, style: Style, flavor: Flavor) -> String {
	match (style, flavor) {
		(Style::Tilde, _) => format!("~{version}"),
		(Style::Exact, Flavor::Npm) => version.to_string(),
		(Style::Exact, Flavor::Cargo) => format!("={version}"),
		(Style::Caret | Style::Other, Flavor::Npm) => format!("^{version}"),
		(Style::Caret | Style::Other, Flavor::Cargo) => version.to_string(),
	}
}

/// What the version popover writes for range `current`: `pick` (or the
/// version `current` starts at) in `style`, keeping how `current` is
/// written where it can (`None`: nothing to write).
pub fn rewrite(
	current: &str,
	flavor: Flavor,
	pick: Option<&Version>,
	style: Style,
) -> Option<String> {
	let base = pick.cloned().or_else(|| floor(current))?;
	Some(match Req::parse(current, flavor) {
		Some(r) if r.style() != Style::Other && style != Style::Other => r.with(&base, style),
		_ => fresh(&base, style, flavor),
	})
}

/// The style after `style` when ⇥ cycles the popover's segments.
pub const fn cycle(style: Style) -> Style {
	match style {
		Style::Caret => Style::Tilde,
		Style::Tilde => Style::Exact,
		Style::Exact | Style::Other => Style::Caret,
	}
}

/// The line the popover's footer shows: the entry ⏎ writes.
pub fn writes(recipe: Recipe, name: &str, text: &str) -> String {
	match recipe {
		Recipe::Npm => format!("\"{name}\": \"{text}\""),
		Recipe::Cargo => format!("{name} = \"{text}\""),
	}
}

/// The order key of a name (case aside).
fn order(name: &str) -> String {
	name.to_lowercase()
}

/// Whether `names` are in alphabetical order.
pub fn is_sorted(names: &[&str]) -> bool {
	names.windows(2).all(|w| order(w[0]) <= order(w[1]))
}

/// Where `new` goes among `names`: its alphabetical place when they are
/// sorted, else the end.
pub fn insert_index(names: &[&str], new: &str) -> usize {
	if is_sorted(names) {
		let key = order(new);
		names.partition_point(|n| order(n) <= key)
	} else {
		names.len()
	}
}

/// `text` with `key` = `value` inserted into the table at `table`: at its
/// alphabetical place when the table is sorted, else last. A missing table
/// (and any missing one above it) is created first, after the last of the
/// root's `roots` keys.
///
/// # Errors
///
/// What [`aiden_data::edit`] refuses.
pub fn insert(
	tree: &Tree,
	text: &str,
	table: &[Seg],
	roots: &[&str],
	key: &str,
	value: New<'_>,
) -> Result<String, EditError> {
	let mut at = NodeId::ROOT;
	let mut depth = 0;
	while depth < table.len() {
		match tree.find(&table[..=depth]) {
			Some(id) if tree.node(id).value == Value::Map => {
				at = id;
				depth += 1;
			},
			Some(_) => return Err(EditError::Missing),
			None => break,
		}
	}
	let names: Vec<&str> = tree
		.node(at)
		.children
		.iter()
		.filter_map(|&c| tree.node(c).name())
		.collect();
	if depth == table.len() {
		let index = insert_index(&names, key);
		let splices =
			aiden_data::edit(tree, text, &Op::Insert { parent: at, index, key: Some(key), value })?;
		return Ok(aiden_data::apply(text, &splices));
	}
	let name = table[depth].to_string();
	let index = if depth == 0 {
		tree
			.node(at)
			.children
			.iter()
			.rposition(|&c| tree.node(c).name().is_some_and(|n| roots.contains(&n)))
			.map_or(names.len(), |i| i + 1)
	} else {
		insert_index(&names, &name)
	};
	let splices = aiden_data::edit(tree, text, &Op::Insert {
		parent: at,
		index,
		key: Some(&name),
		value: New::Map,
	})?;
	let grown = aiden_data::apply(text, &splices);
	let tree = aiden_data::parse(tree.format, &grown);
	if !tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	insert(&tree, &grown, table, roots, key, value)
}

/// `text` with map member `node` moved into the table at `to` (see
/// [`insert`]): removed, then inserted with its value.
///
/// # Errors
///
/// What [`aiden_data::edit`] refuses.
pub fn move_entry(
	tree: &Tree,
	text: &str,
	node: NodeId,
	to: &[Seg],
	roots: &[&str],
) -> Result<String, EditError> {
	let n = tree.get(node).ok_or(EditError::Missing)?;
	let key = n.name().ok_or(EditError::Missing)?.to_owned();
	let json = tree.to_json(node);
	let removed = aiden_data::apply(text, &aiden_data::edit(tree, text, &Op::Remove { node })?);
	let after = aiden_data::parse(tree.format, &removed);
	let literal = &text[n.span.clone()];
	let json_family = matches!(tree.format, Format::Json | Format::Jsonc | Format::Json5);
	let value = match &n.value {
		Value::Str(s) => New::Str(s),
		_ if n.inline || json_family => New::Literal(literal),
		_ => New::Json(&json),
	};
	insert(&after, &removed, to, roots, &key, value)
}

/// The one splice that turns `old` into `new` (their common start and end
/// kept).
pub fn splice(old: &str, new: &str) -> Splice {
	let mut start = old
		.bytes()
		.zip(new.bytes())
		.take_while(|(a, b)| a == b)
		.count();
	while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
		start -= 1;
	}
	let max = old.len().min(new.len()) - start;
	let mut end = old
		.bytes()
		.rev()
		.zip(new.bytes().rev())
		.take(max)
		.take_while(|(a, b)| a == b)
		.count();
	while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
		end -= 1;
	}
	Splice { range: start..old.len() - end, text: new[start..new.len() - end].to_owned() }
}

/// How a "More fields" row previews its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
	/// As text (`{ node }`, `[3]`, `"MIT"`).
	Text(String),
	/// `workspace = true` alone: inherited from the workspace.
	Workspace,
}

/// A key as a preview shows it: bare when it reads as a name, else quoted.
fn shown_key(key: &str) -> String {
	if !key.is_empty()
		&& key
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
	{
		key.to_owned()
	} else {
		format!("\"{key}\"")
	}
}

/// Node `id`'s value in a line: a map's first keys, a list's length, a
/// scalar as written.
pub fn preview(tree: &Tree, text: &str, id: NodeId) -> Preview {
	const MAX: usize = 36;
	let node = tree.node(id);
	match &node.value {
		Value::Map => {
			if node.children.len() == 1
				&& tree.node(node.children[0]).name() == Some("workspace")
				&& tree.node(node.children[0]).value == Value::Bool(true)
			{
				return Preview::Workspace;
			}
			let mut s = String::from("{ ");
			for (i, &c) in node.children.iter().enumerate() {
				// A dotted table (`[a.docs.rs]`) reads as its dotted key.
				let mut key = shown_key(tree.node(c).name().unwrap_or_default());
				let mut at = tree.node(c);
				while at.value == Value::Map && at.span.is_empty() && at.children.len() == 1 {
					at = tree.node(at.children[0]);
					key.push('.');
					key.push_str(&shown_key(at.name().unwrap_or_default()));
				}
				if i > 0 && s.len() + key.len() > MAX {
					s.push_str(", …");
					break;
				}
				if i > 0 {
					s.push_str(", ");
				}
				s.push_str(&key);
			}
			s.push_str(" }");
			Preview::Text(if node.children.is_empty() {
				String::from("{ }")
			} else {
				s
			})
		},
		Value::List => Preview::Text(format!("[{}]", node.children.len())),
		_ => {
			let raw = text.get(node.span.clone()).unwrap_or_default();
			let line = raw.lines().next().unwrap_or_default();
			let mut out: String = line.chars().take(MAX).collect();
			if out.len() < raw.len() {
				out.push('…');
			}
			Preview::Text(out)
		},
	}
}

/// The `[package]` fields Cargo's form shows itself.
pub const CARGO_PACKAGE: &[&str] =
	&["name", "version", "edition", "rust-version", "license", "description"];

/// The "More fields" rows: top-level keys the form doesn't show (and
/// Cargo's other `[package]` fields), with their paths and labels.
pub fn more(tree: &Tree, recipe: Recipe) -> Vec<(Vec<Seg>, String)> {
	let fields = match recipe {
		Recipe::Npm => npm::Manifest::FIELDS,
		Recipe::Cargo => cargo::Manifest::FIELDS,
	};
	let mut out = Vec::new();
	if !tree.errors.is_empty() || tree.root().value != Value::Map {
		return out;
	}
	for &c in &tree.root().children {
		let Some(name) = tree.node(c).name() else {
			continue;
		};
		if !fields.contains(&name) {
			out.push((vec![Seg::key(name)], name.to_owned()));
		}
	}
	if recipe == Recipe::Cargo
		&& let Some(pkg) = tree.child(NodeId::ROOT, "package")
	{
		for &c in &tree.node(pkg).children {
			let Some(name) = tree.node(c).name() else {
				continue;
			};
			if !CARGO_PACKAGE.contains(&name) {
				out.push((vec![Seg::key("package"), Seg::key(name)], format!("package.{name}")));
			}
		}
	}
	out
}

/// The Cargo dependencies a feature turns on, through the features it
/// enables (each once, in order).
pub fn enabled_deps(features: &[cargo::Feature], name: &str) -> Vec<String> {
	let mut deps = Vec::new();
	let mut seen = vec![name.to_owned()];
	let mut stack = vec![name.to_owned()];
	while let Some(f) = stack.pop() {
		let Some(feature) = features.iter().find(|x| x.name == f) else {
			continue;
		};
		for e in &feature.enables {
			match e {
				cargo::Enable::Feature(g) => {
					if !seen.contains(g) {
						seen.push(g.clone());
						stack.push(g.clone());
					}
				},
				cargo::Enable::Dep(d) | cargo::Enable::DepFeature { dep: d, weak: false, .. } => {
					if !deps.contains(d) {
						deps.push(d.clone());
					}
				},
				cargo::Enable::DepFeature { weak: true, .. } => {},
			}
		}
	}
	deps
}

/// How an enable is written in `[features]`.
pub fn enable_text(e: &cargo::Enable) -> String {
	match e {
		cargo::Enable::Feature(f) => f.clone(),
		cargo::Enable::Dep(d) => format!("dep:{d}"),
		cargo::Enable::DepFeature { dep, feature, weak } => {
			format!("{dep}{}/{feature}", if *weak { "?" } else { "" })
		},
	}
}

/// A civil date `(year, month 1–12)` of Unix second `secs`.
pub fn year_month(secs: i64) -> (i64, u32) {
	// Howard Hinnant's days-to-civil.
	let z = secs.div_euclid(86_400) + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z - era * 146_097;
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let y = yoe + era * 400 + i64::from(m <= 2);
	(y, u32::try_from(m).unwrap_or(1))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_popover_rewrites_in_the_chosen_style() {
		let v = Version::parse("3.24.1").unwrap();
		assert_eq!(
			rewrite("^3.23.8", Flavor::Npm, Some(&v), Style::Caret).as_deref(),
			Some("^3.24.1")
		);
		assert_eq!(
			rewrite("^3.23.8", Flavor::Npm, Some(&v), Style::Tilde).as_deref(),
			Some("~3.24.1")
		);
		assert_eq!(
			rewrite("^3.23.8", Flavor::Npm, Some(&v), Style::Exact).as_deref(),
			Some("3.24.1")
		);
		// No version picked: the range's own, restyled.
		assert_eq!(rewrite("^3.23.8", Flavor::Npm, None, Style::Tilde).as_deref(), Some("~3.23.8"));
		// A tag is no range: written fresh.
		assert_eq!(
			rewrite("latest", Flavor::Npm, Some(&v), Style::Caret).as_deref(),
			Some("^3.24.1")
		);
		let two = Version::parse("2.0.0").unwrap();
		assert_eq!(rewrite("1", Flavor::Cargo, Some(&two), Style::Caret).as_deref(), Some("2"));
		assert_eq!(rewrite("1", Flavor::Cargo, Some(&two), Style::Exact).as_deref(), Some("=2.0.0"));
		assert_eq!(writes(Recipe::Npm, "zod", "^3.24.1"), "\"zod\": \"^3.24.1\"");
		assert_eq!(writes(Recipe::Cargo, "serde", "1"), "serde = \"1\"");
		assert_eq!(cycle(Style::Caret), Style::Tilde);
		assert_eq!(cycle(Style::Exact), Style::Caret);
	}

	#[test]
	fn floors_read_partial_versions() {
		assert_eq!(floor("^1.2").map(|v| v.to_string()).as_deref(), Some("1.2.0"));
		assert_eq!(floor("~0.13").map(|v| v.to_string()).as_deref(), Some("0.13.0"));
		assert_eq!(floor("=1.0.1-rc.1").map(|v| v.to_string()).as_deref(), Some("1.0.1-rc.1"));
		assert_eq!(floor(">=1 <2"), None);
		assert_eq!(floor("latest"), None);
		assert_eq!(floor("1.x"), None);
	}

	#[test]
	fn alphabetical_inserts_only_into_sorted_tables() {
		assert_eq!(insert_index(&["clsx", "react", "zod"], "lodash"), 1);
		assert_eq!(insert_index(&["clsx", "react", "zod"], "zzz"), 3);
		assert_eq!(insert_index(&["@a/b", "Clsx", "react"], "clsy"), 2);
		assert_eq!(insert_index(&["react", "clsx"], "lodash"), 2);
		assert_eq!(insert_index(&[], "a"), 0);
	}

	fn lock(packages: &[(&str, &str, bool, &[usize])]) -> Lock {
		Lock {
			ecosystem: Ecosystem::Npm,
			packages:  packages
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

	fn row(name: &str, range: &str, group: npm::Group) -> Row {
		let npm = format!("{{\"{}\": {{\"{name}\": \"{range}\"}}}}", group.key());
		let manifest = Manifest::parse(Recipe::Npm, &npm).unwrap();
		rows(&manifest, None).remove(0)
	}

	fn npm_ws(manifest: &str, members: &[(&str, &str, &str)]) -> Workspace {
		Workspace {
			ecosystem: Ecosystem::Npm,
			root:      PathBuf::from("/r"),
			manifest:  PathBuf::from("/r").join(manifest),
			globs:     vec!["packages/*".into()],
			members:   members
				.iter()
				.map(|&(name, version, dir)| aiden_deps::workspace::Member {
					name:    Some(name.into()),
					version: Some(version.into()),
					dir:     dir.into(),
				})
				.collect(),
			catalogs:  vec![
				aiden_deps::workspace::Catalog {
					name: "default".into(),
					file: PathBuf::from("/r/pnpm-workspace.yaml"),
					key:  vec!["catalog".into()],
					deps: vec![("react".into(), "^18.3.1".into())],
				},
				aiden_deps::workspace::Catalog {
					name: "react17".into(),
					file: PathBuf::from("/r/pnpm-workspace.yaml"),
					key:  vec!["catalogs".into(), "react17".into()],
					deps: vec![("react-dom".into(), "^17.0.2".into())],
				},
			],
		}
	}

	#[test]
	fn npm_rows_read_every_syntax() {
		let text = r#"{"dependencies": {
			"ui": "workspace:*",
			"react": "catalog:",
			"react-dom": "catalog:react17",
			"left": "catalog:missing",
			"react17": "npm:react@^17.0.2",
			"next": "canary",
			"tiny": "github:acme/tiny#v1.2.0",
			"pad": "acme/left-pad#main",
			"local": "file:../vendor/local",
			"linked": "link:../linked",
			"tarball": "https://example.com/t/-/t-1.0.0.tgz",
			"@std/path": "jsr:^1.0.8"
		}}"#;
		let manifest = Manifest::parse(Recipe::Npm, text).unwrap();
		let ws = npm_ws("pnpm-workspace.yaml", &[("ui", "0.3.0", "packages/ui")]);
		let rows = rows(&manifest, Some(&ws));
		let got: Vec<(&str, &Origin, &str, Option<&str>)> = rows
			.iter()
			.map(|r| (r.name.as_str(), &r.origin, r.package.as_str(), r.range.as_deref()))
			.collect();
		let git = |repo: &str, at: &str| Origin::Git { repo: repo.into(), at: Some(at.into()) };
		assert_eq!(got, [
			("ui", &Origin::Workspace, "ui", None),
			("react", &Origin::Catalog("default".into()), "react", Some("^18.3.1")),
			("react-dom", &Origin::Catalog("react17".into()), "react-dom", Some("^17.0.2")),
			("left", &Origin::Catalog("missing".into()), "left", None),
			("react17", &Origin::Registry, "react", Some("^17.0.2")),
			("next", &Origin::Registry, "next", None),
			("tiny", &git("github:acme/tiny", "v1.2.0"), "tiny", None),
			("pad", &git("acme/left-pad", "main"), "pad", None),
			("local", &Origin::Path("../vendor/local".into()), "local", None),
			("linked", &Origin::Path("../linked".into()), "linked", None),
			("tarball", &Origin::Url("https://example.com/t/-/t-1.0.0.tgz".into()), "tarball", None),
			("@std/path", &Origin::Jsr, "@std/path", Some("^1.0.8")),
		]);
		// Only registry rows are asked of the registry.
		let registry: Vec<&str> = rows
			.iter()
			.filter(|r| r.origin.registry())
			.map(|r| r.name.as_str())
			.collect();
		assert_eq!(registry, ["react17", "next"]);
		assert_eq!(tag("canary").as_deref(), Some("canary"));
		assert_eq!(tag("npm:react@next").as_deref(), Some("next"));
		assert_eq!(tag("^1.0.0"), None);
		// A version written into an alias keeps the package it names.
		assert_eq!(with_range(Recipe::Npm, "npm:react@^17.0.2", "^17.0.3"), "npm:react@^17.0.3");
		assert_eq!(with_range(Recipe::Npm, "jsr:^1.0.8", "~1.1.0"), "jsr:~1.1.0");
		assert_eq!(with_range(Recipe::Npm, "latest", "^2.0.0"), "^2.0.0");
		assert_eq!(git_label("git+https://github.com/acme/tiny.git", Some("v1")), "acme/tiny#v1");
		assert_eq!(lock_name(&rows[11]), "@jsr/std__path");
	}

	#[test]
	fn a_range_a_sibling_satisfies_links_it_except_under_pnpm() {
		let text = r#"{"dependencies": {"ui": "^0.3.0", "core": "^2.0.0"}}"#;
		let manifest = Manifest::parse(Recipe::Npm, text).unwrap();
		let members = [("ui", "0.3.1", "packages/ui"), ("core", "1.4.0", "packages/core")];
		let npm = npm_ws("package.json", &members);
		let origins: Vec<Origin> = rows(&manifest, Some(&npm))
			.into_iter()
			.map(|r| r.origin)
			.collect();
		// `core` asks for a version the sibling isn't: the registry's.
		assert_eq!(origins, [Origin::Workspace, Origin::Registry]);
		let pnpm = npm_ws("pnpm-workspace.yaml", &members);
		assert!(
			rows(&manifest, Some(&pnpm))
				.iter()
				.all(|r| r.origin == Origin::Registry)
		);
	}

	#[test]
	fn the_owner_is_found_by_folder_and_aliases_lock_their_package() {
		let pkg = |name: &str, version: &str, deps: &[usize], dir: Option<&str>| Package {
			name:     name.into(),
			version:  version.into(),
			source:   None,
			checksum: None,
			deps:     deps.to_vec(),
			member:   dir.is_some(),
			dir:      dir.map(str::to_owned),
		};
		let lock = Lock {
			ecosystem: Ecosystem::Npm,
			packages:  vec![
				pkg("root", "1.0.0", &[3], Some("")),
				// pnpm names an importer nothing links to by its folder.
				pkg("packages/app", "", &[2, 3], Some("packages/app")),
				pkg("react", "17.0.2", &[], None),
				pkg("react", "18.3.1", &[], None),
			],
		};
		let owner = owner(&lock, Path::new("/r"), Path::new("/r/packages/app"), Some("@acme/app"));
		assert_eq!(owner, Some(1));
		let text = r#"{"dependencies": {"react17": "npm:react@^17.0.1", "react": "^18.2.0"}}"#;
		let manifest = Manifest::parse(Recipe::Npm, text).unwrap();
		let rows = rows(&manifest, None);
		let version = |row: &Row| {
			let range = row
				.range
				.as_deref()
				.and_then(|r| Req::parse(r, Flavor::Npm));
			locked(&lock, owner, &row.package, range.as_ref()).map(|p| p.version.as_str())
		};
		assert_eq!(version(&rows[0]), Some("17.0.2"));
		assert_eq!(version(&rows[1]), Some("18.3.1"));
		assert!(stale(Recipe::Npm, &rows, &lock, owner).is_empty());
		// The root's entry knows react 18 only: the alias is behind there.
		let behind: Vec<&str> = stale(Recipe::Npm, &rows, &lock, Some(0))
			.iter()
			.map(|r| r.name.as_str())
			.collect();
		assert_eq!(behind, ["react17"]);
	}

	#[test]
	fn the_lock_is_stale_when_a_range_moved_past_it_or_a_dep_is_missing() {
		let lock = lock(&[
			("web", "1.0.0", true, &[1, 2]),
			("react", "18.3.1", false, &[]),
			("react-router", "7.0.2", false, &[]),
		]);
		let rows = [
			row("react", "^18.3.1", npm::Group::Prod),
			row("react-router", "^7.1.0", npm::Group::Prod),
			row("zod", "^3.23.8", npm::Group::Dev),
			row("react-dom", "^18", npm::Group::Peer),
			row("ui", "workspace:*", npm::Group::Prod),
		];
		let stale: Vec<&str> = stale(Recipe::Npm, &rows, &lock, Some(0))
			.iter()
			.map(|r| r.name.as_str())
			.collect();
		assert_eq!(stale, ["react-router", "zod"]);
		assert!(outside(&rows[1], Flavor::Npm, "7.0.2"));
		assert!(!outside(&rows[0], Flavor::Npm, "18.3.1"));
	}

	#[test]
	fn the_member_entry_decides_which_version_is_locked() {
		let lock = lock(&[
			("app", "0.1.0", true, &[2]),
			("bitflags", "1.3.2", false, &[]),
			("bitflags", "2.6.0", false, &[]),
		]);
		assert_eq!(
			locked(&lock, Some(0), "bitflags", None).map(|p| p.version.as_str()),
			Some("2.6.0")
		);
		assert_eq!(also(&lock, "bitflags", "1.3.2"), ["2.6.0"]);
		assert!(unify("1.3", Flavor::Cargo, "2.6.0").is_some());
		assert_eq!(unify("2", Flavor::Cargo, "2.6.0"), None);
	}

	#[test]
	fn moving_between_groups_removes_and_inserts_in_order() {
		let text = "{\n  \"dependencies\": {\n    \"react\": \"^18.3.1\",\n    \"zod\": \
		            \"^3.23.8\"\n  },\n  \"devDependencies\": {\n    \"vite\": \"^6.0.0\",\n    \
		            \"vitest\": \"^2.1.0\"\n  }\n}\n";
		let tree = aiden_data::parse(Format::Json, text);
		let zod = tree
			.find(&[Seg::key("dependencies"), Seg::key("zod")])
			.unwrap();
		let roots = Group::roots(Recipe::Npm);
		let moved = move_entry(&tree, text, zod, &[Seg::key("devDependencies")], roots).unwrap();
		assert_eq!(
			moved,
			"{\n  \"dependencies\": {\n    \"react\": \"^18.3.1\"\n  },\n  \"devDependencies\": {\n    \"vite\": \"^6.0.0\",\n    \"vitest\": \"^2.1.0\",\n    \"zod\": \"^3.23.8\"\n  }\n}\n"
		);
		// A missing table is created after the last dependency table.
		let react = tree
			.find(&[Seg::key("dependencies"), Seg::key("react")])
			.unwrap();
		let moved = move_entry(&tree, text, react, &[Seg::key("peerDependencies")], roots).unwrap();
		let after = aiden_data::parse(Format::Json, &moved);
		assert!(after.errors.is_empty());
		let keys: Vec<&str> = after
			.root()
			.children
			.iter()
			.filter_map(|&c| after.node(c).name())
			.collect();
		assert_eq!(keys, ["dependencies", "devDependencies", "peerDependencies"]);
		assert_eq!(
			after.to_json(after.find(&[Seg::key("peerDependencies")]).unwrap()),
			serde_json::json!({"react": "^18.3.1"})
		);
		// One splice turns the old text into the new.
		let s = splice(text, &moved);
		assert_eq!(aiden_data::apply(text, &[s]), moved);
	}

	#[test]
	fn moving_a_crate_keeps_its_inline_table() {
		let text = "[dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\ntokio = \
		            \"1\"\n\n[dev-dependencies]\ninsta = \"1\"\n";
		let tree = aiden_data::parse(Format::Toml, text);
		let serde = tree
			.find(&[Seg::key("dependencies"), Seg::key("serde")])
			.unwrap();
		let moved = move_entry(
			&tree,
			text,
			serde,
			&[Seg::key("dev-dependencies")],
			Group::roots(Recipe::Cargo),
		)
		.unwrap();
		assert_eq!(
			moved,
			"[dependencies]\ntokio = \"1\"\n\n[dev-dependencies]\ninsta = \"1\"\nserde = { version = \
			 \"1\", features = [\"derive\"] }\n"
		);
	}

	#[test]
	fn splices_are_minimal() {
		let s = splice("abcXYZdef", "abcQdef");
		assert_eq!((s.range, s.text.as_str()), (3..6, "Q"));
		let s = splice("aa", "aaa");
		assert_eq!(aiden_data::apply("aa", &[s]), "aaa");
		let s = splice("é1", "é2");
		assert_eq!((s.range, s.text.as_str()), (2..3, "2"));
	}

	#[test]
	fn previews_summarize_values() {
		let text = "{\"exports\": {\".\": 1, \"./styles.css\": 2}, \"list\": [1, 2, 3], \"lints\": \
		            {\"workspace\": true}, \"s\": \"MIT\"}";
		let tree = aiden_data::parse(Format::Json, text);
		let at = |k: &str| tree.find(&[Seg::key(k)]).unwrap();
		assert_eq!(
			preview(&tree, text, at("exports")),
			Preview::Text("{ \".\", \"./styles.css\" }".into())
		);
		assert_eq!(preview(&tree, text, at("list")), Preview::Text("[3]".into()));
		assert_eq!(preview(&tree, text, at("lints")), Preview::Workspace);
		assert_eq!(preview(&tree, text, at("s")), Preview::Text("\"MIT\"".into()));
		let text = "[package]\nname = \"x\"\n\n[package.metadata.docs.rs]\nall-features = true\n";
		let tree = aiden_data::parse(Format::Toml, text);
		let meta = tree
			.find(&[Seg::key("package"), Seg::key("metadata")])
			.unwrap();
		assert_eq!(preview(&tree, text, meta), Preview::Text("{ docs.rs }".into()));
	}

	#[test]
	fn scripts_run_with_the_detected_manager() {
		let dir = std::env::temp_dir().join(format!("aiden-form-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		std::fs::write(dir.join("bun.lock"), "{}").unwrap();
		let manifest = npm::Manifest::default();
		let manager = npm::Manager::detect(&manifest, &dir);
		assert_eq!(manager.run("dev"), "bun run dev");
		assert_eq!(manager.install(), "bun install");
		let with_pm =
			npm::Manifest { package_manager: Some("pnpm@9.0.0".into()), ..npm::Manifest::default() };
		assert_eq!(npm::Manager::detect(&with_pm, &dir).run("build"), "pnpm run build");
		std::fs::remove_dir_all(&dir).unwrap();
	}

	#[test]
	fn features_reach_deps_through_other_features() {
		let f =
			|name: &str, enables: Vec<cargo::Enable>| cargo::Feature { name: name.into(), enables };
		let features = [
			f("default", vec![
				cargo::Enable::Feature("std".into()),
				cargo::Enable::Feature("kitty".into()),
			]),
			f("std", vec![]),
			f("kitty", vec![
				cargo::Enable::Dep("image".into()),
				cargo::Enable::DepFeature {
					dep:     "flate2".into(),
					feature: "zlib".into(),
					weak:    false,
				},
				cargo::Enable::DepFeature {
					dep:     "serde".into(),
					feature: "std".into(),
					weak:    true,
				},
			]),
		];
		assert_eq!(enabled_deps(&features, "default"), ["image", "flate2"]);
		assert_eq!(enable_text(&features[2].enables[2]), "serde?/std");
	}

	#[test]
	fn civil_dates() {
		assert_eq!(year_month(0), (1970, 1));
		assert_eq!(year_month(1_712_000_000), (2024, 4));
	}
}
