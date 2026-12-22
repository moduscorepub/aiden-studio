//! What a `package.json` dependency value asks for, in every syntax npm,
//! pnpm, Yarn and Bun read.

use crate::semver::{Flavor, Range};

/// A dependency value of `package.json`, read the way package managers
/// read it ([`Spec::parse`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spec {
	/// A semver range (`^1.2.3`, `>=1 <2`, `1.x`, `*`, empty for any).
	Range(String),
	/// A dist-tag (`latest`, `next`, `beta`).
	Tag(String),
	/// `npm:other@^1.0.0`: another registry package installed under this
	/// key; `spec` is its [`Spec::Range`] or [`Spec::Tag`].
	Alias {
		/// The package installed.
		package: String,
		/// Its range or tag.
		spec:    Box<Self>,
	},
	/// `jsr:^1.0.0` or `jsr:@std/path@^1.0.0`: a package of the JSR
	/// registry (pnpm, Yarn, Bun, Deno).
	Jsr {
		/// The JSR package when it differs from the key.
		package: Option<String>,
		/// Its range.
		range:   String,
	},
	/// `workspace:…`: a member of the workspace (pnpm, Yarn, Bun).
	Workspace {
		/// The member when it differs from the key (`workspace:other@*`).
		package: Option<String>,
		/// `*`, `^`, `~`, a range, or a member's folder (`../ui`).
		range:   String,
	},
	/// `catalog:` or `catalog:name`: the range a workspace catalog sets
	/// (pnpm, Bun, Yarn); `default` names the unnamed catalog.
	Catalog(String),
	/// A folder or tarball on disk.
	Path {
		/// How it is installed.
		local: Local,
		/// The path as written, protocol stripped.
		path:  String,
	},
	/// A git repository: a git URL, an scp-style `git@host:user/repo`,
	/// `github:`/`gitlab:`/`bitbucket:`/`gist:`, or GitHub's `user/repo`.
	Git {
		/// The repository, without its `#…`.
		repo: String,
		/// What follows `#`: a commit, branch or tag, or `semver:^1.0`.
		at:   Option<String>,
	},
	/// A tarball URL.
	Url(String),
	/// Anything else, as written: Yarn's `patch:` and `exec:`, a malformed
	/// range.
	Other(String),
}

/// How a [`Spec::Path`] dependency is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Local {
	/// `file:`, or a bare path (`../ui`, `./vendor/x.tgz`): copied in.
	File,
	/// `link:` (pnpm, Yarn, Bun): symlinked.
	Link,
	/// `portal:` (Yarn): symlinked with its own dependencies.
	Portal,
}

impl Spec {
	/// Reads a dependency value.
	///
	/// # Example
	///
	/// ```
	/// use aiden_deps::npm::Spec;
	///
	/// assert_eq!(Spec::parse("npm:react@^17").package("react17"), "react");
	/// assert_eq!(Spec::parse("catalog:"), Spec::Catalog("default".into()));
	/// ```
	pub fn parse(text: &str) -> Self {
		let text = text.trim();
		if !text.contains(':') && is_path(text) {
			return Self::Path { local: Local::File, path: text.to_owned() };
		}
		// Before protocols: `user/repo#semver:^1.0` has a colon after its `#`.
		if is_github(text) {
			return git(text);
		}
		match text.split_once(':') {
			Some((protocol, rest)) => Self::protocol(text, protocol, rest),
			None => registry(text),
		}
	}

	/// A value written `protocol:rest`.
	fn protocol(text: &str, protocol: &str, rest: &str) -> Self {
		match protocol {
			"npm" => {
				let (package, spec) = match crate::npm::split_at_name(rest) {
					Some((package, spec)) => (package, registry(spec)),
					None => (rest, Self::Range(String::new())),
				};
				Self::Alias { package: package.to_owned(), spec: Box::new(spec) }
			},
			"jsr" => match rest
				.starts_with('@')
				.then(|| crate::npm::split_at_name(rest))
			{
				Some(Some((package, range))) => {
					Self::Jsr { package: Some(package.to_owned()), range: range.to_owned() }
				},
				Some(None) => Self::Jsr { package: Some(rest.to_owned()), range: String::new() },
				None => Self::Jsr { package: None, range: rest.to_owned() },
			},
			"workspace" => match crate::npm::split_at_name(rest) {
				Some((package, range)) if is_name(package) => {
					Self::Workspace { package: Some(package.to_owned()), range: range.to_owned() }
				},
				_ => Self::Workspace { package: None, range: rest.to_owned() },
			},
			"catalog" => {
				let name = rest.trim();
				Self::Catalog(if name.is_empty() { "default" } else { name }.to_owned())
			},
			"file" => Self::Path { local: Local::File, path: rest.to_owned() },
			"link" => Self::Path { local: Local::Link, path: rest.to_owned() },
			"portal" => Self::Path { local: Local::Portal, path: rest.to_owned() },
			"git" | "git+ssh" | "git+https" | "git+http" | "git+file" | "github" | "gitlab"
			| "bitbucket" | "gist" => git(text),
			"http" | "https" if is_git_url(rest) => git(text),
			"http" | "https" => Self::Url(text.to_owned()),
			// `git@github.com:user/repo.git`.
			user_host if user_host.contains('@') && !user_host.starts_with('@') => git(text),
			// `C:\vendor\x.tgz`.
			drive if drive.len() == 1 && drive.bytes().all(|b| b.is_ascii_alphabetic()) => {
				Self::Path { local: Local::File, path: text.to_owned() }
			},
			_ => Self::Other(text.to_owned()),
		}
	}

	/// The registry package installed for key `name`: an alias's or a
	/// renamed member's package, else `name`.
	pub fn package<'a>(&'a self, name: &'a str) -> &'a str {
		match self {
			Self::Alias { package, .. } => package,
			Self::Jsr { package: Some(package), .. }
			| Self::Workspace { package: Some(package), .. } => package,
			_ => name,
		}
	}

	/// The semver range it asks of the registry, as written: a range's, an
	/// alias's or a JSR package's.
	pub fn range(&self) -> Option<&str> {
		match self {
			Self::Range(range) | Self::Jsr { range, .. } => Some(range),
			Self::Alias { spec, .. } => spec.range(),
			_ => None,
		}
	}

	/// The value with its range or tag replaced by `range`, the package an
	/// alias or JSR value names kept (`npm:react@^18` for an alias of
	/// `react`).
	pub fn with_range(&self, range: &str) -> String {
		match self {
			Self::Alias { package, .. } => format!("npm:{package}@{range}"),
			Self::Jsr { package: Some(package), .. } => format!("jsr:{package}@{range}"),
			Self::Jsr { package: None, .. } => format!("jsr:{range}"),
			_ => range.to_owned(),
		}
	}
}

/// A registry value: a range, else a dist-tag, else malformed.
fn registry(text: &str) -> Spec {
	if Range::parse(text, Flavor::Npm).is_some() {
		Spec::Range(text.to_owned())
	} else if is_tag(text) {
		Spec::Tag(text.to_owned())
	} else {
		Spec::Other(text.to_owned())
	}
}

/// A git value split at its `#`.
fn git(text: &str) -> Spec {
	let (repo, at) = match text.split_once('#') {
		Some((repo, at)) => (repo, Some(at.to_owned())),
		None => (text, None),
	};
	Spec::Git { repo: repo.to_owned(), at }
}

/// Whether npm reads `text` as a path: it starts with `.`, `/`, `\` or
/// `~/`, or names a tarball (`x.tgz`, `x.tar.gz`, `x.tar`).
fn is_path(text: &str) -> bool {
	let lower = text.to_ascii_lowercase();
	text.starts_with(['.', '/', '\\'])
		|| text.starts_with("~/")
		|| [".tgz", ".tar.gz", ".tar"]
			.iter()
			.any(|ext| lower.ends_with(ext))
}

/// Whether `text` is GitHub's `user/repo` shorthand, with an optional
/// `#ref`.
fn is_github(text: &str) -> bool {
	let main = text.split_once('#').map_or(text, |(main, _)| main);
	let Some((user, repo)) = main.split_once('/') else {
		return false;
	};
	let plain = |s: &str| {
		!s.is_empty() && !s.contains([':', '@', '%', '/']) && !s.contains(char::is_whitespace)
	};
	!user.starts_with(['.', '-']) && plain(user) && plain(repo)
}

/// Whether an `http(s)` URL (`rest` follows the colon) is a repository
/// rather than a tarball: it ends in `.git`, or names `user/repo` on
/// GitHub, GitLab or Bitbucket.
fn is_git_url(rest: &str) -> bool {
	let url = rest.split_once('#').map_or(rest, |(url, _)| url);
	if url
		.rsplit_once('.')
		.is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("git"))
	{
		return true;
	}
	let Some(path) = url.strip_prefix("//") else {
		return false;
	};
	let mut parts = path.trim_end_matches('/').split('/');
	let host = parts.next().unwrap_or_default();
	let host = host.rsplit('@').next().unwrap_or(host);
	matches!(host, "github.com" | "gitlab.com" | "bitbucket.org") && parts.count() == 2
}

/// Whether `text` can be a dist-tag: what `encodeURIComponent` leaves as
/// is, not a version.
fn is_tag(text: &str) -> bool {
	!text.is_empty()
		&& !text.starts_with(|c: char| c.is_ascii_digit())
		&& text
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c))
}

/// Whether `text` can be an npm package name: one scope at most, nothing
/// a range starts with.
fn is_name(text: &str) -> bool {
	let first = text.chars().next();
	first.is_some_and(|c| c == '@' || c.is_ascii_alphanumeric())
		&& !text.contains(char::is_whitespace)
		&& text.matches('/').count() == usize::from(text.starts_with('@'))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn path(local: Local, path: &str) -> Spec {
		Spec::Path { local, path: path.into() }
	}

	fn git(repo: &str, at: Option<&str>) -> Spec {
		Spec::Git { repo: repo.into(), at: at.map(Into::into) }
	}

	#[test]
	fn reads_every_syntax() {
		let range = |r: &str| Spec::Range(r.into());
		let cases: &[(&str, Spec)] = &[
			("^1.2.3", range("^1.2.3")),
			(">=1.2.7 <1.3.0 || 2.x", range(">=1.2.7 <1.3.0 || 2.x")),
			("1.2.3 - 2.3.4", range("1.2.3 - 2.3.4")),
			("", range("")),
			("*", range("*")),
			("v1.2.3", range("v1.2.3")),
			("latest", Spec::Tag("latest".into())),
			("next", Spec::Tag("next".into())),
			("npm:react@^17.0.2", Spec::Alias {
				package: "react".into(),
				spec:    Box::new(range("^17.0.2")),
			}),
			("npm:@types/node@latest", Spec::Alias {
				package: "@types/node".into(),
				spec:    Box::new(Spec::Tag("latest".into())),
			}),
			("npm:lodash", Spec::Alias { package: "lodash".into(), spec: Box::new(range("")) }),
			("jsr:^1.0.0", Spec::Jsr { package: None, range: "^1.0.0".into() }),
			("jsr:@std/path@^1.0.8", Spec::Jsr {
				package: Some("@std/path".into()),
				range:   "^1.0.8".into(),
			}),
			("workspace:*", Spec::Workspace { package: None, range: "*".into() }),
			("workspace:^", Spec::Workspace { package: None, range: "^".into() }),
			("workspace:~1.2.0", Spec::Workspace { package: None, range: "~1.2.0".into() }),
			("workspace:../ui", Spec::Workspace { package: None, range: "../ui".into() }),
			("workspace:@acme/ui@*", Spec::Workspace {
				package: Some("@acme/ui".into()),
				range:   "*".into(),
			}),
			("catalog:", Spec::Catalog("default".into())),
			("catalog:react17", Spec::Catalog("react17".into())),
			("file:../shared", path(Local::File, "../shared")),
			("link:./packages/x", path(Local::Link, "./packages/x")),
			("portal:../lib", path(Local::Portal, "../lib")),
			("../shared", path(Local::File, "../shared")),
			("./vendor/x-1.0.0.tgz", path(Local::File, "./vendor/x-1.0.0.tgz")),
			("~/src/lib", path(Local::File, "~/src/lib")),
			("/opt/lib", path(Local::File, "/opt/lib")),
			("x-1.0.0.tar.gz", path(Local::File, "x-1.0.0.tar.gz")),
			(r"C:\vendor\x.tgz", path(Local::File, r"C:\vendor\x.tgz")),
			("expressjs/express", git("expressjs/express", None)),
			("mochajs/mocha#4727d357ea", git("mochajs/mocha", Some("4727d357ea"))),
			("user/repo#semver:^5.0", git("user/repo", Some("semver:^5.0"))),
			("github:user/repo#main", git("github:user/repo", Some("main"))),
			("gitlab:group/project", git("gitlab:group/project", None)),
			("bitbucket:team/repo", git("bitbucket:team/repo", None)),
			("gist:11081aaa281", git("gist:11081aaa281", None)),
			(
				"git+ssh://git@github.com:npm/cli.git#v1.0.27",
				git("git+ssh://git@github.com:npm/cli.git", Some("v1.0.27")),
			),
			("git+https://github.com/npm/cli.git", git("git+https://github.com/npm/cli.git", None)),
			("git://github.com/npm/cli.git#main", git("git://github.com/npm/cli.git", Some("main"))),
			("git@github.com:npm/cli.git", git("git@github.com:npm/cli.git", None)),
			("https://github.com/npm/cli", git("https://github.com/npm/cli", None)),
			("https://gitlab.com/a/b.git#dev", git("https://gitlab.com/a/b.git", Some("dev"))),
			(
				"https://registry.example.com/x/-/x-1.0.0.tgz",
				Spec::Url("https://registry.example.com/x/-/x-1.0.0.tgz".into()),
			),
			(
				"patch:lodash@npm%3A4.17.21#./patches/lodash.patch",
				Spec::Other("patch:lodash@npm%3A4.17.21#./patches/lodash.patch".into()),
			),
			("exec:./gen.js", Spec::Other("exec:./gen.js".into())),
			(">= x y", Spec::Other(">= x y".into())),
		];
		for (text, spec) in cases {
			assert_eq!(&Spec::parse(text), spec, "{text}");
		}
		assert_eq!(Spec::parse("  ^1.0.0 "), range("^1.0.0"));
	}

	#[test]
	fn packages_ranges_and_rewrites() {
		let alias = Spec::parse("npm:@scope/real@~2.1.0");
		assert_eq!(alias.package("short"), "@scope/real");
		assert_eq!(alias.range(), Some("~2.1.0"));
		assert_eq!(alias.with_range("^3.0.0"), "npm:@scope/real@^3.0.0");

		let jsr = Spec::parse("jsr:^1.0.0");
		assert_eq!(jsr.package("@std/path"), "@std/path");
		assert_eq!(jsr.with_range("^2.0.0"), "jsr:^2.0.0");
		assert_eq!(Spec::parse("jsr:@std/fs@1").with_range("^2"), "jsr:@std/fs@^2");

		assert_eq!(Spec::parse("workspace:@acme/ui@^").package("ui"), "@acme/ui");
		assert_eq!(Spec::parse("^1.0.0").with_range("^2.0.0"), "^2.0.0");
		assert_eq!(Spec::parse("npm:lodash@latest").range(), None);
		for no_range in ["latest", "workspace:^", "catalog:", "file:../x", "user/repo"] {
			assert_eq!(Spec::parse(no_range).range(), None, "{no_range}");
		}
	}
}
