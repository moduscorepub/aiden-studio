//! Versions, npm ranges and Cargo requirements.

use std::{cmp::Ordering, fmt};

/// A semantic version (`1.2.3-beta.1+build`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
	/// Major.
	pub major: u64,
	/// Minor.
	pub minor: u64,
	/// Patch.
	pub patch: u64,
	/// The pre-release after `-` (empty: a release).
	pub pre:   String,
	/// The build metadata after `+` (ignored by ordering).
	pub build: String,
}

impl Version {
	/// Reads `1.2.3`, `v1.2.3`, `1.2.3-rc.1+b5` (`None`: not a version).
	pub fn parse(text: &str) -> Option<Self> {
		let text = text.trim();
		let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
		let (rest, build) = split_build(text)?;
		let (core, pre) = split_pre(rest)?;
		let mut parts = core.split('.');
		let major = number(parts.next()?)?;
		let minor = number(parts.next()?)?;
		let patch = number(parts.next()?)?;
		if parts.next().is_some() {
			return None;
		}
		Some(Self { major, minor, patch, pre: pre.to_owned(), build: build.to_owned() })
	}

	/// Whether it is a pre-release.
	pub const fn is_pre(&self) -> bool {
		!self.pre.is_empty()
	}

	/// `major.minor.patch` and its pre-release, without build metadata.
	fn core(&self) -> String {
		if self.pre.is_empty() {
			format!("{}.{}.{}", self.major, self.minor, self.patch)
		} else {
			format!("{}.{}.{}-{}", self.major, self.minor, self.patch, self.pre)
		}
	}

	const fn from_triple(major: u64, minor: u64, patch: u64) -> Self {
		Self { major, minor, patch, pre: String::new(), build: String::new() }
	}

	const fn same_triple(&self, other: &Self) -> bool {
		self.major == other.major && self.minor == other.minor && self.patch == other.patch
	}

	/// The precedence part of the order (build metadata ignored).
	fn precedence(&self, other: &Self) -> Ordering {
		self
			.major
			.cmp(&other.major)
			.then(self.minor.cmp(&other.minor))
			.then(self.patch.cmp(&other.patch))
			.then_with(|| cmp_pre(&self.pre, &other.pre))
	}
}

/// Splits off `+build` (`None`: malformed build metadata).
fn split_build(text: &str) -> Option<(&str, &str)> {
	match text.split_once('+') {
		Some((rest, build)) => identifiers(build).then_some((rest, build)),
		None => Some((text, "")),
	}
}

/// Splits off `-pre` (`None`: a malformed pre-release).
fn split_pre(text: &str) -> Option<(&str, &str)> {
	match text.split_once('-') {
		Some((core, pre)) => identifiers(pre).then_some((core, pre)),
		None => Some((text, "")),
	}
}

/// Dot-separated non-empty `[0-9A-Za-z-]` identifiers.
fn identifiers(text: &str) -> bool {
	text
		.split('.')
		.all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn number(text: &str) -> Option<u64> {
	if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	text.parse().ok()
}

/// Pre-release precedence: a release outranks its pre-releases; identifiers
/// compare numerically when both are numbers, numbers rank below words.
fn cmp_pre(a: &str, b: &str) -> Ordering {
	match (a.is_empty(), b.is_empty()) {
		(true, true) => return Ordering::Equal,
		(true, false) => return Ordering::Greater,
		(false, true) => return Ordering::Less,
		(false, false) => {},
	}
	let (mut x, mut y) = (a.split('.'), b.split('.'));
	loop {
		match (x.next(), y.next()) {
			(None, None) => return Ordering::Equal,
			(None, Some(_)) => return Ordering::Less,
			(Some(_), None) => return Ordering::Greater,
			(Some(p), Some(q)) => {
				let order = cmp_identifier(p, q);
				if order != Ordering::Equal {
					return order;
				}
			},
		}
	}
}

fn cmp_identifier(p: &str, q: &str) -> Ordering {
	let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
	match (digits(p), digits(q)) {
		(true, true) => {
			let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
			p.len().cmp(&q.len()).then_with(|| p.cmp(q))
		},
		(true, false) => Ordering::Less,
		(false, true) => Ordering::Greater,
		(false, false) => p.cmp(q),
	}
}

impl Ord for Version {
	/// Semver precedence (build metadata ignored, ties broken by it so the
	/// order stays total).
	fn cmp(&self, other: &Self) -> Ordering {
		self
			.precedence(other)
			.then_with(|| self.build.cmp(&other.build))
	}
}

impl PartialOrd for Version {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

impl fmt::Display for Version {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
		if !self.pre.is_empty() {
			write!(f, "-{}", self.pre)?;
		}
		if !self.build.is_empty() {
			write!(f, "+{}", self.build)?;
		}
		Ok(())
	}
}

/// Whose range syntax and matching rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flavor {
	/// npm's node-semver ranges (`^1.2`, `~1.2.3`, `1.x`, `>=1 <2 || 3`,
	/// `1.2 - 1.4`).
	Npm,
	/// Cargo requirements (bare = caret, `^ ~ = > >= < <= *`, comma-joined).
	Cargo,
}

/// How a range is written, for a version picker that keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
	/// `^1.2.3` (Cargo: also bare `1.2.3`).
	Caret,
	/// `~1.2.3`.
	Tilde,
	/// `1.2.3` (npm) or `=1.2.3` (Cargo): this version only.
	Exact,
	/// Anything else (`>=1 <2`, `1.x`, `*`, a tag, a URL).
	Other,
}

/// A primitive comparison operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
	Eq,
	Gt,
	Ge,
	Lt,
	Le,
}

/// `op version`: what every written comparator desugars into.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cmp {
	op:      Op,
	version: Version,
}

impl Cmp {
	fn matches(&self, version: &Version) -> bool {
		let order = version.precedence(&self.version);
		match self.op {
			Op::Eq => order == Ordering::Equal,
			Op::Gt => order == Ordering::Greater,
			Op::Ge => order != Ordering::Less,
			Op::Lt => order == Ordering::Less,
			Op::Le => order != Ordering::Greater,
		}
	}
}

/// A range written as one comparator: how, for [`Range::with`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct Single {
	/// The operator as written (`^`, `~`, `~>`, `=`, empty for bare).
	op:       String,
	/// How many version components were written (1–3).
	parts:    usize,
	/// A component was `x`, `X` or `*`.
	wildcard: bool,
}

/// A parsed range or requirement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
	flavor: Flavor,
	/// The text as written, trimmed.
	text:   String,
	/// Alternatives (`||`), each a conjunction of comparators (none: any).
	sets:   Vec<Vec<Cmp>>,
	/// Set when the range is one comparator.
	single: Option<Single>,
}

/// A version with components possibly left out or wildcarded.
#[derive(Clone, Debug, Default)]
struct Partial {
	major:    Option<u64>,
	minor:    Option<u64>,
	patch:    Option<u64>,
	pre:      String,
	/// Components written, wildcards included.
	parts:    usize,
	wildcard: bool,
}

impl Partial {
	fn parse(text: &str) -> Option<Self> {
		let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
		if text.is_empty() {
			return Some(Self::default());
		}
		let (rest, _build) = split_build(text)?;
		let (core, pre) = split_pre(rest)?;
		let mut out = Self { pre: pre.to_owned(), ..Self::default() };
		let mut open = true;
		for (i, part) in core.split('.').enumerate() {
			let value = if matches!(part, "x" | "X" | "*") {
				out.wildcard = true;
				open = false;
				None
			} else if open {
				Some(number(part)?)
			} else {
				return None;
			};
			match i {
				0 => out.major = value,
				1 => out.minor = value,
				2 => out.patch = value,
				_ => return None,
			}
			out.parts = i + 1;
		}
		// A pre-release needs the whole triple.
		if !out.pre.is_empty() && out.patch.is_none() {
			return None;
		}
		Some(out)
	}

	/// The lowest version it names, missing components 0.
	fn floor(&self) -> Version {
		Version {
			major: self.major.unwrap_or(0),
			minor: self.minor.unwrap_or(0),
			patch: self.patch.unwrap_or(0),
			pre:   self.pre.clone(),
			build: String::new(),
		}
	}
}

/// `major.minor.patch-0`: the lowest version of that triple, as an exclusive
/// upper bound.
fn below(major: u64, minor: u64, patch: u64) -> Cmp {
	Cmp {
		op:      Op::Lt,
		version: Version { major, minor, patch, pre: "0".into(), build: String::new() },
	}
}

const fn at_least(version: Version) -> Cmp {
	Cmp { op: Op::Ge, version }
}

/// Nothing satisfies it.
fn never() -> Vec<Cmp> {
	vec![below(0, 0, 0)]
}

/// The comparators an x-range (`1`, `1.2`, `1.x`, `*`, or a whole version)
/// stands for.
fn x_range(p: &Partial) -> Vec<Cmp> {
	match (p.major, p.minor, p.patch) {
		(None, ..) => Vec::new(),
		(Some(major), None, _) => vec![at_least(p.floor()), below(major + 1, 0, 0)],
		(Some(major), Some(minor), None) => vec![at_least(p.floor()), below(major, minor + 1, 0)],
		(Some(_), Some(_), Some(_)) => vec![Cmp { op: Op::Eq, version: p.floor() }],
	}
}

fn caret(p: &Partial) -> Vec<Cmp> {
	let upper = match (p.major, p.minor, p.patch) {
		(None, ..) => return Vec::new(),
		(Some(major @ 1..), ..) | (Some(major), None, _) => below(major + 1, 0, 0),
		(Some(0), Some(minor @ 1..), _) | (Some(0), Some(minor), None) => below(0, minor + 1, 0),
		(Some(0), Some(0), Some(patch)) => below(0, 0, patch + 1),
	};
	vec![at_least(p.floor()), upper]
}

fn tilde(p: &Partial) -> Vec<Cmp> {
	match (p.major, p.minor) {
		(None, _) => Vec::new(),
		(Some(major), None) => vec![at_least(p.floor()), below(major + 1, 0, 0)],
		(Some(major), Some(minor)) => vec![at_least(p.floor()), below(major, minor + 1, 0)],
	}
}

/// `op partial`, desugared.
fn desugar(op: &str, p: &Partial, bare_caret: bool) -> Option<Vec<Cmp>> {
	Some(match op {
		"" if bare_caret && !p.wildcard => caret(p),
		"" | "=" => x_range(p),
		"^" => caret(p),
		"~" | "~>" => tilde(p),
		">" => match (p.major, p.minor, p.patch) {
			(None, ..) => never(),
			(Some(major), None, _) => vec![at_least(Version::from_triple(major + 1, 0, 0))],
			(Some(major), Some(minor), None) => {
				vec![at_least(Version::from_triple(major, minor + 1, 0))]
			},
			_ => vec![Cmp { op: Op::Gt, version: p.floor() }],
		},
		">=" => match p.major {
			None => Vec::new(),
			Some(_) => vec![at_least(p.floor())],
		},
		"<" => match (p.major, p.patch) {
			(None, _) => never(),
			(Some(_), None) => vec![below(p.floor().major, p.floor().minor, 0)],
			(Some(_), Some(_)) => vec![Cmp { op: Op::Lt, version: p.floor() }],
		},
		"<=" => match (p.major, p.minor, p.patch) {
			(None, ..) => Vec::new(),
			(Some(major), None, _) => vec![below(major + 1, 0, 0)],
			(Some(major), Some(minor), None) => vec![below(major, minor + 1, 0)],
			_ => vec![Cmp { op: Op::Le, version: p.floor() }],
		},
		_ => return None,
	})
}

/// Splits a leading operator off `text`.
fn split_op(text: &str) -> (&str, &str) {
	for op in [">=", "<=", "~>", ">", "<", "=", "^", "~"] {
		if let Some(rest) = text.strip_prefix(op) {
			return (op, rest.trim_start());
		}
	}
	("", text)
}

/// One written comparator: its desugaring and how it was written.
fn comparator(text: &str, bare_caret: bool) -> Option<(Vec<Cmp>, Single)> {
	let (op, rest) = split_op(text);
	let partial = Partial::parse(rest)?;
	let cmps = desugar(op, &partial, bare_caret)?;
	let single =
		Single { op: op.to_owned(), parts: partial.parts, wildcard: partial.wildcard };
	Some((cmps, single))
}

/// An npm comparator set (`>=1.2 <2`, `1.2 - 1.4`, empty).
fn npm_set(text: &str) -> Option<(Vec<Cmp>, Option<Single>)> {
	let tokens: Vec<&str> = text.split_whitespace().collect();
	if let [from, "-", to] = tokens[..] {
		let from = Partial::parse(from)?;
		let to = Partial::parse(to)?;
		let mut cmps = Vec::new();
		if from.major.is_some() {
			cmps.push(at_least(from.floor()));
		}
		cmps.extend(desugar("<=", &to, false)?);
		return Some((cmps, None));
	}
	// Join operators written apart from their version (`>= 1.2.3`).
	let mut parts: Vec<String> = Vec::new();
	let mut pending = String::new();
	for token in tokens {
		if matches!(token, ">=" | "<=" | ">" | "<" | "=" | "^" | "~" | "~>") {
			pending.push_str(token);
		} else {
			parts.push(std::mem::take(&mut pending) + token);
		}
	}
	if !pending.is_empty() {
		return None;
	}
	let mut cmps = Vec::new();
	let mut single = None;
	for part in &parts {
		let (more, how) = comparator(part, false)?;
		cmps.extend(more);
		single = Some(how);
	}
	Some((cmps, if parts.len() == 1 { single } else { None }))
}

impl Range {
	/// Reads `text` as a `flavor` range (`None`: not a version range: a dist
	/// tag, URL, path, `workspace:*`).
	pub fn parse(text: &str, flavor: Flavor) -> Option<Self> {
		let text = text.trim();
		let mut sets = Vec::new();
		let mut single = None;
		match flavor {
			Flavor::Npm => {
				let alternatives: Vec<&str> = text.split("||").collect();
				for alternative in &alternatives {
					let (cmps, how) = npm_set(alternative)?;
					sets.push(cmps);
					single = how;
				}
				if alternatives.len() > 1 {
					single = None;
				}
			},
			Flavor::Cargo => {
				if text.is_empty() {
					return None;
				}
				let parts: Vec<&str> = text.split(',').map(str::trim).collect();
				let mut cmps = Vec::new();
				for part in &parts {
					if part.is_empty() || (part.contains(char::is_whitespace) && !op_spaced(part)) {
						return None;
					}
					let (more, how) = comparator(part, true)?;
					cmps.extend(more);
					single = Some(how);
				}
				if parts.len() > 1 {
					single = None;
				}
				sets.push(cmps);
			},
		}
		Some(Self { flavor, text: text.to_owned(), sets, single })
	}

	/// Whether `version` satisfies it (pre-releases only where the range
	/// names a pre-release of the same major.minor.patch, as both tools do).
	pub fn matches(&self, version: &Version) -> bool {
		self.sets.iter().any(|set| {
			set.iter().all(|c| c.matches(version))
				&& (!version.is_pre()
					|| set
						.iter()
						.any(|c| c.version.is_pre() && c.version.same_triple(version)))
		})
	}

	/// How it is written.
	pub fn style(&self) -> Style {
		let Some(single) = &self.single else {
			return Style::Other;
		};
		if single.wildcard || single.parts == 0 {
			return Style::Other;
		}
		match (self.flavor, single.op.as_str()) {
			(_, "^") | (Flavor::Cargo, "") => Style::Caret,
			(_, "~" | "~>") => Style::Tilde,
			(Flavor::Npm, "" | "=") | (Flavor::Cargo, "=") if single.parts == 3 => Style::Exact,
			_ => Style::Other,
		}
	}

	/// The range rewritten to allow `version` in `style`, keeping how it was
	/// written where `style` is its own (Cargo's bare caret stays bare, its
	/// precision kept: `"1"` → `"2"`, `"0.13"` → `"0.14"`).
	pub fn with(&self, version: &Version, style: Style) -> String {
		let full = version.core();
		let own = (self.style() == style)
			.then_some(self.single.as_ref())
			.flatten();
		let written = |default_op: &str| match own {
			Some(single) => format!("{}{}", single.op, precise(version, single.parts)),
			None => format!("{default_op}{full}"),
		};
		match (style, self.flavor) {
			(Style::Caret, Flavor::Npm) => written("^"),
			(Style::Caret, Flavor::Cargo) => written(""),
			(Style::Tilde, _) => written("~"),
			(Style::Exact, Flavor::Npm) => match own {
				Some(single) => format!("{}{full}", single.op),
				None => full,
			},
			(Style::Exact, Flavor::Cargo) => format!("={full}"),
			(Style::Other, _) if self.matches(version) => self.text.clone(),
			(Style::Other, _) => format!(">={full}"),
		}
	}

	/// The highest release in `versions` it allows (pre-releases only when
	/// it names one).
	pub fn best<'a>(&self, versions: impl IntoIterator<Item = &'a Version>) -> Option<&'a Version> {
		versions.into_iter().filter(|v| self.matches(v)).max()
	}
}

/// Whether a Cargo comparator's only whitespace sits after its operator.
fn op_spaced(part: &str) -> bool {
	let (op, rest) = split_op(part);
	!op.is_empty() && !rest.contains(char::is_whitespace)
}

/// `version` written with `parts` components (all of them for a
/// pre-release, whose meaning needs the whole triple).
fn precise(version: &Version, parts: usize) -> String {
	match parts {
		1 if !version.is_pre() => version.major.to_string(),
		2 if !version.is_pre() => format!("{}.{}", version.major, version.minor),
		_ => version.core(),
	}
}

/// How far apart two versions are, as a breaking change counts in semver
/// (in `0.x`, a minor step is breaking: [`Jump::Major`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Jump {
	/// The same version.
	None,
	/// A patch step (or a pre-release step).
	Patch,
	/// A compatible minor step.
	Minor,
	/// A breaking step.
	Major,
}

/// How far `from` is from `to`.
///
/// Breaking follows the caret: the first non-zero component (`0.0.x`'s
/// patch included) is the major one.
pub fn jump(from: &Version, to: &Version) -> Jump {
	if from.precedence(to) == Ordering::Equal {
		Jump::None
	} else if from.major != to.major {
		Jump::Major
	} else if from.minor != to.minor {
		if from.major == 0 {
			Jump::Major
		} else {
			Jump::Minor
		}
	} else if from.patch != to.patch && from.major == 0 && from.minor == 0 {
		Jump::Major
	} else {
		Jump::Patch
	}
}

/// A version step a manifest's own version can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bump {
	/// `1.2.3` → `1.2.4`.
	Patch,
	/// `1.2.3` → `1.3.0`.
	Minor,
	/// `1.2.3` → `2.0.0`.
	Major,
	/// `1.2.3` → `1.2.4-0`; `1.2.4-0` → `1.2.4-1`.
	Pre,
}

/// `version` stepped by `bump`.
///
/// As npm does, a pre-release steps to its release where that is the step
/// (`1.3.0-rc.1` minor → `1.3.0`).
pub fn bump(version: &Version, bump: Bump) -> Version {
	let Version { major, minor, patch, .. } = *version;
	let pre = version.is_pre();
	match bump {
		Bump::Patch if pre => Version::from_triple(major, minor, patch),
		Bump::Patch => Version::from_triple(major, minor, patch + 1),
		Bump::Minor if pre && patch == 0 => Version::from_triple(major, minor, 0),
		Bump::Minor => Version::from_triple(major, minor + 1, 0),
		Bump::Major if pre && minor == 0 && patch == 0 => Version::from_triple(major, 0, 0),
		Bump::Major => Version::from_triple(major + 1, 0, 0),
		Bump::Pre if !pre => {
			Version { pre: "0".into(), ..Version::from_triple(major, minor, patch + 1) }
		},
		Bump::Pre => {
			let mut ids: Vec<String> = version.pre.split('.').map(str::to_owned).collect();
			if let Some(n) = ids.last().and_then(|last| number(last)) {
				ids.pop();
				ids.push((n + 1).to_string());
			} else {
				ids.push("0".into());
			}
			Version { pre: ids.join("."), ..Version::from_triple(major, minor, patch) }
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn v(text: &str) -> Version {
		Version::parse(text).unwrap_or_else(|| panic!("version {text}"))
	}

	fn check(flavor: Flavor, table: &[(&str, &[&str], &[&str])]) {
		for (range, yes, no) in table {
			let parsed = Range::parse(range, flavor).unwrap_or_else(|| panic!("range {range}"));
			for version in *yes {
				assert!(parsed.matches(&v(version)), "{range} should match {version}");
			}
			for version in *no {
				assert!(!parsed.matches(&v(version)), "{range} should not match {version}");
			}
		}
	}

	#[test]
	fn versions_parse_and_order() {
		assert_eq!(v("v1.2.3-rc.1+b5"), Version {
			major: 1,
			minor: 2,
			patch: 3,
			pre:   "rc.1".into(),
			build: "b5".into(),
		});
		for bad in ["1.2", "1.2.3.4", "1.2.x", "1.2.3-", "1.2.3-a..b", "latest", ""] {
			assert_eq!(Version::parse(bad), None, "{bad}");
		}
		let ordered = [
			"1.0.0-alpha",
			"1.0.0-alpha.1",
			"1.0.0-alpha.beta",
			"1.0.0-beta",
			"1.0.0-beta.2",
			"1.0.0-beta.11",
			"1.0.0-rc.1",
			"1.0.0",
			"1.0.1",
			"1.10.0",
			"2.0.0",
		];
		for pair in ordered.windows(2) {
			assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
		}
		assert_eq!(v("1.0.0+a").precedence(&v("1.0.0+b")), Ordering::Equal);
		assert!(v("1.0.0+a") < v("1.0.0+b"));
		assert_eq!(v("1.2.3-rc.1+b5").to_string(), "1.2.3-rc.1+b5");
	}

	#[test]
	fn npm_ranges() {
		check(Flavor::Npm, &[
			("^1.2.3", &["1.2.3", "1.9.0"], &["1.2.2", "2.0.0", "2.0.0-0", "1.3.0-beta"]),
			("^0.2.3", &["0.2.3", "0.2.9"], &["0.3.0", "0.2.2"]),
			("^0.0.3", &["0.0.3"], &["0.0.4", "0.0.2"]),
			("^0.0", &["0.0.0", "0.0.9"], &["0.1.0"]),
			("^0.x", &["0.0.1", "0.9.9"], &["1.0.0"]),
			("^1.2", &["1.2.0", "1.99.0"], &["1.1.9", "2.0.0"]),
			("^1.2.3-beta.2", &["1.2.3-beta.2", "1.2.3-beta.4", "1.2.3", "1.3.0"], &[
				"1.2.3-beta.1",
				"1.2.4-beta.2",
			]),
			("~1.2.3", &["1.2.3", "1.2.9"], &["1.3.0", "1.2.2"]),
			("~1.2", &["1.2.0", "1.2.9"], &["1.3.0"]),
			("~1", &["1.0.0", "1.9.9"], &["2.0.0"]),
			("~0.2.3-rc.1", &["0.2.3-rc.2", "0.2.4"], &["0.3.0", "0.2.4-rc.1"]),
			("1.x", &["1.0.0", "1.9.9"], &["2.0.0", "0.9.0"]),
			("1.2.X", &["1.2.0", "1.2.7"], &["1.3.0"]),
			("1.2", &["1.2.5"], &["1.3.0"]),
			("*", &["0.0.0", "99.0.0"], &["1.0.0-beta"]),
			("", &["1.0.0"], &["1.0.0-beta"]),
			("1.2.3", &["1.2.3", "v1.2.3"], &["1.2.4"]),
			("=1.2.3", &["1.2.3"], &["1.2.4"]),
			("1.2.3 - 2.3.4", &["1.2.3", "2.3.4"], &["1.2.2", "2.3.5"]),
			("1.2 - 2.3", &["1.2.0", "2.3.9"], &["2.4.0", "1.1.9"]),
			("1.2.3 - 2", &["2.9.9"], &["3.0.0"]),
			(">=1.2.7 <1.3.0", &["1.2.7", "1.2.99"], &["1.2.6", "1.3.0", "1.3.0-beta"]),
			(">= 1.2.7 < 1.3.0", &["1.2.8"], &["1.3.0"]),
			("1.2.7 || >=1.2.9 <2.0.0", &["1.2.7", "1.2.9", "1.4.6"], &["1.2.8", "2.0.0"]),
			(">1", &["2.0.0"], &["1.9.9"]),
			(">1.2", &["1.3.0"], &["1.2.9"]),
			("<1.2", &["1.1.9"], &["1.2.0", "1.2.0-beta"]),
			("<=1.2", &["1.2.9"], &["1.3.0"]),
			(">1.2.3-alpha.3", &["1.2.3-alpha.7", "3.4.5"], &["3.4.5-alpha.9", "1.2.3-alpha.3"]),
			("^1 || ^3", &["1.5.0", "3.0.0"], &["2.0.0"]),
			("~>1.2", &["1.2.3"], &["1.3.0"]),
		]);
		for not_range in
			["latest", "workspace:*", "npm:foo@1", "file:../x", "github:a/b", "1.2.3.4", ">="]
		{
			assert_eq!(Range::parse(not_range, Flavor::Npm), None, "{not_range}");
		}
	}

	#[test]
	fn cargo_requirements() {
		check(Flavor::Cargo, &[
			("1.2.3", &["1.2.3", "1.9.0"], &["2.0.0", "1.2.2", "1.3.0-alpha"]),
			("1", &["1.0.0", "1.9.0"], &["2.0.0"]),
			("0.13", &["0.13.0", "0.13.9"], &["0.14.0", "0.12.0"]),
			("0.0.3", &["0.0.3"], &["0.0.4"]),
			("0", &["0.9.9"], &["1.0.0"]),
			("^1.2", &["1.4.0"], &["2.0.0"]),
			("~1.2.3", &["1.2.9"], &["1.3.0"]),
			("~1", &["1.9.0"], &["2.0.0"]),
			("=1.2.3", &["1.2.3"], &["1.2.4"]),
			("=1.2", &["1.2.9"], &["1.3.0"]),
			(">=1.2, <1.5", &["1.2.0", "1.4.9"], &["1.5.0", "1.1.0"]),
			(">= 1.2.0, < 2", &["1.9.0"], &["2.0.0"]),
			("1.*", &["1.0.0", "1.9.0"], &["2.0.0"]),
			("1.2.*", &["1.2.9"], &["1.3.0"]),
			("*", &["0.1.0", "3.0.0"], &["1.0.0-rc.1"]),
			("1.0.0-rc.1", &["1.0.0-rc.1", "1.0.0-rc.2", "1.0.0", "1.4.0"], &[
				"1.0.0-beta",
				"1.1.0-rc.1",
			]),
			(">=1.0.0-alpha, <2", &["1.0.0-beta"], &["1.5.0-beta"]),
		]);
		for not_req in ["1.2.3 || 2", "", "1.2.3 4", "latest", "1.2,"] {
			assert_eq!(Range::parse(not_req, Flavor::Cargo), None, "{not_req}");
		}
	}

	#[test]
	fn styles_and_rewrites() {
		let cases = [
			(Flavor::Npm, "^1.2.3", Style::Caret, "2.0.1", Style::Caret, "^2.0.1"),
			(Flavor::Npm, "~1.2.3", Style::Tilde, "1.4.0", Style::Tilde, "~1.4.0"),
			(Flavor::Npm, "1.2.3", Style::Exact, "1.2.4", Style::Exact, "1.2.4"),
			(Flavor::Npm, "=1.2.3", Style::Exact, "1.2.4", Style::Exact, "=1.2.4"),
			(Flavor::Npm, "1.2.3", Style::Exact, "1.2.4", Style::Caret, "^1.2.4"),
			(Flavor::Npm, "1.x", Style::Other, "1.4.0", Style::Other, "1.x"),
			(Flavor::Npm, ">=1 <2", Style::Other, "2.1.0", Style::Other, ">=2.1.0"),
			(Flavor::Npm, "^1.2", Style::Caret, "1.4.0", Style::Caret, "^1.4"),
			(Flavor::Cargo, "1", Style::Caret, "2.0.3", Style::Caret, "2"),
			(Flavor::Cargo, "0.13", Style::Caret, "0.14.2", Style::Caret, "0.14"),
			(Flavor::Cargo, "1.0.100", Style::Caret, "1.0.200", Style::Caret, "1.0.200"),
			(Flavor::Cargo, "0.13", Style::Caret, "0.14.0-rc.1", Style::Caret, "0.14.0-rc.1"),
			(Flavor::Cargo, "^1.2", Style::Caret, "1.5.0", Style::Caret, "^1.5"),
			(Flavor::Cargo, "~1.2.3", Style::Tilde, "1.3.0", Style::Tilde, "~1.3.0"),
			(Flavor::Cargo, "=1.2.3", Style::Exact, "1.2.4", Style::Exact, "=1.2.4"),
			(Flavor::Cargo, "=1.2.3", Style::Exact, "1.2.4", Style::Caret, "1.2.4"),
			(Flavor::Cargo, "1.2", Style::Caret, "1.4.1", Style::Exact, "=1.4.1"),
			(Flavor::Cargo, "*", Style::Other, "1.0.0", Style::Other, "*"),
			(Flavor::Cargo, ">=1, <2", Style::Other, "1.4.0", Style::Other, ">=1, <2"),
		];
		for (flavor, text, style, version, to, expected) in cases {
			let range = Range::parse(text, flavor).unwrap_or_else(|| panic!("{text}"));
			assert_eq!(range.style(), style, "{text}");
			assert_eq!(range.with(&v(version), to), expected, "{text} with {version}");
			let rewritten = Range::parse(&range.with(&v(version), to), flavor).expect("reparses");
			assert!(rewritten.matches(&v(version)), "{expected} allows {version}");
		}
	}

	#[test]
	fn best_skips_prereleases_unless_named() {
		let versions: Vec<Version> = ["1.0.0", "1.4.0", "1.5.0-beta.1", "2.0.0", "1.5.0"]
			.into_iter()
			.map(v)
			.collect();
		let best = |text: &str, flavor| Range::parse(text, flavor).and_then(|r| r.best(&versions));
		assert_eq!(best("^1.0.0", Flavor::Npm), Some(&v("1.5.0")));
		assert_eq!(best("~1.4", Flavor::Npm), Some(&v("1.4.0")));
		assert_eq!(best("1.5.0-beta.0", Flavor::Cargo), Some(&v("1.5.0")));
		assert_eq!(best(">=1.5.0-beta.0 <1.5.0", Flavor::Npm), Some(&v("1.5.0-beta.1")));
		assert_eq!(best("^3", Flavor::Npm), None);
	}

	#[test]
	fn jumps_follow_the_caret() {
		let cases = [
			("1.2.3", "1.2.3", Jump::None),
			("1.2.3", "1.2.3+build", Jump::None),
			("1.2.3", "1.2.4", Jump::Patch),
			("1.2.3-rc.1", "1.2.3", Jump::Patch),
			("1.2.3", "1.3.0", Jump::Minor),
			("1.2.3", "2.0.0", Jump::Major),
			("0.13.1", "0.14.0", Jump::Major),
			("0.13.1", "0.13.2", Jump::Patch),
			("0.0.3", "0.0.4", Jump::Major),
			("2.0.0", "1.9.0", Jump::Major),
		];
		for (from, to, expected) in cases {
			assert_eq!(jump(&v(from), &v(to)), expected, "{from} → {to}");
		}
	}

	#[test]
	fn bumps() {
		let cases = [
			("1.2.3", Bump::Patch, "1.2.4"),
			("1.2.3", Bump::Minor, "1.3.0"),
			("1.2.3", Bump::Major, "2.0.0"),
			("1.2.3", Bump::Pre, "1.2.4-0"),
			("1.2.4-0", Bump::Pre, "1.2.4-1"),
			("1.2.4-rc", Bump::Pre, "1.2.4-rc.0"),
			("1.2.4-rc.9", Bump::Pre, "1.2.4-rc.10"),
			("1.2.4-rc.1", Bump::Patch, "1.2.4"),
			("1.3.0-rc.1", Bump::Minor, "1.3.0"),
			("1.3.1-rc.1", Bump::Minor, "1.4.0"),
			("2.0.0-rc.1", Bump::Major, "2.0.0"),
			("1.2.3+meta", Bump::Patch, "1.2.4"),
		];
		for (from, step, expected) in cases {
			assert_eq!(bump(&v(from), step).to_string(), expected, "{from} {step:?}");
		}
	}
}
