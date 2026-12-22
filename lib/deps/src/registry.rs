//! The npm registry's and crates.io's answers about a package, fetched
//! through [`aiden_data::net`]'s cache.

use std::time::Duration;

use serde_json::{Map, Value};
use aiden_data::net::{self, Fetch, NetError};

use crate::{Ecosystem, semver::Version};

/// How long a registry answer stays fresh in the cache.
const MAX_AGE: Duration = Duration::from_hours(1);

/// Why a registry could not answer.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
	/// No such package.
	#[error("no such package")]
	NotFound,
	/// The fetch failed.
	#[error(transparent)]
	Net(#[from] NetError),
	/// The answer did not parse.
	#[error("unexpected answer: {0}")]
	Format(String),
}

/// A published version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
	/// The version.
	pub version:      Version,
	/// When it was published.
	pub published:    Option<jiff::Timestamp>,
	/// Yanked (crates.io) or deprecated (npm).
	pub withdrawn:    bool,
	/// The Rust version it needs (crates.io `rust_version`).
	pub rust_version: Option<String>,
}

/// What a registry says about a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
	/// Its name.
	pub name:        String,
	/// Its description.
	pub description: Option<String>,
	/// Its releases, newest first.
	pub releases:    Vec<Release>,
	/// npm dist-tags (`latest`, `next`, `beta`): tag and version.
	pub tags:        Vec<(String, String)>,
	/// Its source repository (a browsable `https` URL).
	pub repository:  Option<String>,
	/// Its home page.
	pub homepage:    Option<String>,
}

impl Info {
	/// The release a fresh install takes: npm's `latest` tag, else the
	/// newest release that is not a pre-release and not withdrawn.
	pub fn latest(&self) -> Option<&Release> {
		let tagged = self
			.tags
			.iter()
			.find(|(tag, _)| tag == "latest")
			.and_then(|(_, v)| Version::parse(v))
			.and_then(|v| self.releases.iter().find(|r| r.version == v));
		tagged.or_else(|| {
			self
				.releases
				.iter()
				.find(|r| !r.version.is_pre() && !r.withdrawn)
		})
	}

	/// A page with `version`'s release notes: the repository's release for
	/// that tag on GitHub or GitLab, else the repository, else the registry
	/// page (npm's when the answer has dist-tags, as every npm answer does;
	/// else crates.io's).
	pub fn notes(&self, version: &Version) -> Option<String> {
		if let Some(repo) = &self.repository {
			if let Some(rest) = repo.strip_prefix("https://github.com/") {
				let mut parts = rest.split('/');
				if let (Some(owner), Some(name)) = (parts.next(), parts.next()) {
					return Some(format!("https://github.com/{owner}/{name}/releases?q={version}"));
				}
			}
			if repo.starts_with("https://gitlab.com/") {
				let root = repo.split("/-/").next().unwrap_or(repo);
				return Some(format!("{root}/-/releases"));
			}
			return Some(repo.clone());
		}
		Some(if self.tags.is_empty() {
			format!("https://crates.io/crates/{}/{version}", self.name)
		} else {
			format!("https://www.npmjs.com/package/{}/v/{version}", self.name)
		})
	}
}

/// A repository as a browsable `https` URL: `git+https://…/x.git`,
/// `git@host:o/r.git`, `git://…`, `ssh://git@…`, `github:o/r`, `o/r`.
pub fn browse_url(repository: &str) -> Option<String> {
	let text = repository.trim();
	let text = text.split('#').next().unwrap_or(text);
	for (prefix, host) in
		[("github:", "github.com"), ("gitlab:", "gitlab.com"), ("bitbucket:", "bitbucket.org")]
	{
		if let Some(path) = text.strip_prefix(prefix) {
			return Some(format!("https://{host}/{}", trim_repo(path)));
		}
	}
	if !text.contains(':') && text.matches('/').count() == 1 {
		return Some(format!("https://github.com/{}", trim_repo(text)));
	}
	let text = text.strip_prefix("git+").unwrap_or(text);
	let rest = if let Some((_, rest)) = text.split_once("://") {
		// Drop a `user@` from the authority.
		let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
		let host = authority.rsplit('@').next().unwrap_or(authority);
		format!("{host}/{path}")
	} else {
		// scp-like `git@host:owner/repo`.
		let (user_host, path) = text.split_once(':')?;
		let host = user_host.rsplit('@').next().unwrap_or(user_host);
		format!("{host}/{path}")
	};
	let rest = trim_repo(&rest);
	(!rest.is_empty() && rest.contains('.')).then(|| format!("https://{rest}"))
}

/// A repository path without a trailing slash or `.git`.
fn trim_repo(path: &str) -> &str {
	let path = path.trim_end_matches('/');
	path.strip_suffix(".git").unwrap_or(path)
}

/// A search hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
	/// The package name.
	pub name:        String,
	/// Its description.
	pub description: Option<String>,
	/// Its newest version.
	pub version:     String,
}

/// What `ecosystem`'s registry says about package `name` (blocking).
///
/// # Errors
///
/// [`RegistryError`] when it cannot answer.
pub fn info(ecosystem: Ecosystem, name: &str, fetch: Fetch<'_>) -> Result<Info, RegistryError> {
	let answer = get(&info_url(ecosystem, name), fetch)?;
	match ecosystem {
		Ecosystem::Npm => npm_info(&answer),
		Ecosystem::Cargo => crate_info(&answer),
	}
}

/// Where `ecosystem`'s registry answers about package `name`.
pub fn info_url(ecosystem: Ecosystem, name: &str) -> String {
	match ecosystem {
		Ecosystem::Npm => format!("https://registry.npmjs.org/{}", name.replace('/', "%2f")),
		Ecosystem::Cargo => format!("https://crates.io/api/v1/crates/{}", encode(name)),
	}
}

/// Where `ecosystem`'s registry searches for `query`.
pub fn search_url(ecosystem: Ecosystem, query: &str) -> String {
	match ecosystem {
		Ecosystem::Npm => {
			format!("https://registry.npmjs.org/-/v1/search?text={}&size=20", encode(query))
		},
		Ecosystem::Cargo => {
			format!("https://crates.io/api/v1/crates?q={}&per_page=20", encode(query))
		},
	}
}

/// `text` percent-encoded for a URL component.
fn encode(text: &str) -> String {
	const HEX: &[u8; 16] = b"0123456789ABCDEF";
	let mut out = String::with_capacity(text.len());
	for b in text.bytes() {
		if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
			out.push(char::from(b));
		} else {
			out.extend([
				'%',
				char::from(HEX[usize::from(b >> 4)]),
				char::from(HEX[usize::from(b & 15)]),
			]);
		}
	}
	out
}

/// `url`'s JSON through the cache (fresh for an hour).
fn get(url: &str, fetch: Fetch<'_>) -> Result<Value, RegistryError> {
	let bytes = net::get(url, Fetch { max_age: MAX_AGE, ..fetch }).map_err(|e| match e {
		NetError::Status(404) => RegistryError::NotFound,
		e => RegistryError::Net(e),
	})?;
	serde_json::from_slice(&bytes).map_err(|e| RegistryError::Format(e.to_string()))
}

fn object(value: &Value) -> Result<&Map<String, Value>, RegistryError> {
	value
		.as_object()
		.ok_or_else(|| RegistryError::Format("not an object".into()))
}

fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
	object
		.get(key)?
		.as_str()
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
}

fn timestamp(value: Option<&Value>) -> Option<jiff::Timestamp> {
	value?.as_str()?.parse().ok()
}

/// Releases newest first.
fn newest_first(mut releases: Vec<Release>) -> Vec<Release> {
	releases.sort_by(|a, b| b.version.cmp(&a.version));
	releases
}

/// The npm registry's packument for one package, read.
///
/// # Errors
///
/// [`RegistryError::Format`] when it is not a packument.
pub fn npm_info(answer: &Value) -> Result<Info, RegistryError> {
	let doc = object(answer)?;
	let name = text(doc, "name").ok_or_else(|| RegistryError::Format("no name".into()))?;
	let time = doc.get("time").and_then(Value::as_object);
	let releases = doc
		.get("versions")
		.and_then(Value::as_object)
		.into_iter()
		.flatten()
		.filter_map(|(key, meta)| {
			let deprecated = meta
				.get("deprecated")
				.and_then(Value::as_str)
				.is_some_and(|d| !d.is_empty());
			Some(Release {
				version:      Version::parse(key)?,
				published:    timestamp(time.and_then(|t| t.get(key))),
				withdrawn:    deprecated,
				rust_version: None,
			})
		})
		.collect();
	let tags = doc
		.get("dist-tags")
		.and_then(Value::as_object)
		.into_iter()
		.flatten()
		.filter_map(|(tag, v)| Some((tag.clone(), v.as_str()?.to_owned())))
		.collect();
	let repository = match doc.get("repository") {
		Some(Value::String(url)) => browse_url(url),
		Some(Value::Object(repo)) => text(repo, "url").as_deref().and_then(browse_url),
		_ => None,
	};
	Ok(Info {
		name,
		description: text(doc, "description"),
		releases: newest_first(releases),
		tags,
		repository,
		homepage: text(doc, "homepage"),
	})
}

/// crates.io's answer about one crate, read.
///
/// # Errors
///
/// [`RegistryError::Format`] when it is not one.
pub fn crate_info(answer: &Value) -> Result<Info, RegistryError> {
	let doc = object(answer)?;
	let krate = doc
		.get("crate")
		.and_then(Value::as_object)
		.ok_or_else(|| RegistryError::Format("no crate".into()))?;
	let name = text(krate, "name").ok_or_else(|| RegistryError::Format("no name".into()))?;
	let releases = doc
		.get("versions")
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(Value::as_object)
		.filter_map(|v| {
			Some(Release {
				version:      Version::parse(v.get("num")?.as_str()?)?,
				published:    timestamp(v.get("created_at")),
				withdrawn:    v.get("yanked").and_then(Value::as_bool).unwrap_or(false),
				rust_version: text(v, "rust_version"),
			})
		})
		.collect();
	Ok(Info {
		name,
		description: text(krate, "description").map(|d| d.trim().to_owned()),
		releases: newest_first(releases),
		tags: Vec::new(),
		repository: text(krate, "repository").as_deref().and_then(browse_url),
		homepage: text(krate, "homepage"),
	})
}

/// The npm registry's search answer, read.
///
/// # Errors
///
/// [`RegistryError::Format`] when it is not one.
pub fn npm_hits(answer: &Value) -> Result<Vec<Hit>, RegistryError> {
	let objects = object(answer)?
		.get("objects")
		.and_then(Value::as_array)
		.ok_or_else(|| RegistryError::Format("no objects".into()))?;
	Ok(objects
		.iter()
		.filter_map(|o| {
			let pkg = o.get("package")?.as_object()?;
			Some(Hit {
				name:        text(pkg, "name")?,
				description: text(pkg, "description"),
				version:     text(pkg, "version")?,
			})
		})
		.collect())
}

/// crates.io's search answer, read.
///
/// # Errors
///
/// [`RegistryError::Format`] when it is not one.
pub fn crate_hits(answer: &Value) -> Result<Vec<Hit>, RegistryError> {
	let crates = object(answer)?
		.get("crates")
		.and_then(Value::as_array)
		.ok_or_else(|| RegistryError::Format("no crates".into()))?;
	Ok(crates
		.iter()
		.filter_map(Value::as_object)
		.filter_map(|c| {
			let version = text(c, "max_stable_version").or_else(|| text(c, "max_version"))?;
			Some(Hit {
				name: text(c, "name")?,
				description: text(c, "description").map(|d| d.trim().to_owned()),
				version,
			})
		})
		.collect())
}

/// Packages of `ecosystem` matching `query`, best first (blocking).
///
/// # Errors
///
/// [`RegistryError`] when the registry cannot answer.
pub fn search(
	ecosystem: Ecosystem,
	query: &str,
	fetch: Fetch<'_>,
) -> Result<Vec<Hit>, RegistryError> {
	let answer = get(&search_url(ecosystem, query), fetch)?;
	match ecosystem {
		Ecosystem::Npm => npm_hits(&answer),
		Ecosystem::Cargo => crate_hits(&answer),
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn v(text: &str) -> Version {
		Version::parse(text).expect("version")
	}

	fn packument() -> Value {
		json!({
			"_id": "@acme/ui",
			"name": "@acme/ui",
			"description": "Acme's components.",
			"dist-tags": { "latest": "2.1.0", "next": "3.0.0-beta.2" },
			"versions": {
				"1.0.0": { "version": "1.0.0", "deprecated": "Use 2.x" },
				"2.0.0": { "version": "2.0.0" },
				"2.1.0": { "version": "2.1.0" },
				"2.2.0": { "version": "2.2.0", "deprecated": "" },
				"3.0.0-beta.2": { "version": "3.0.0-beta.2" }
			},
			"time": {
				"created": "2023-01-02T03:04:05.000Z",
				"modified": "2024-06-01T00:00:00.000Z",
				"1.0.0": "2023-01-02T03:04:05.000Z",
				"2.1.0": "2024-05-01T10:00:00.123Z"
			},
			"repository": { "type": "git", "url": "git+https://github.com/acme/ui.git", "directory": "packages/ui" },
			"homepage": "https://acme.dev/ui"
		})
	}

	#[test]
	fn reads_npm_packuments() {
		let info = npm_info(&packument()).expect("reads");
		assert_eq!(info.name, "@acme/ui");
		assert_eq!(info.description.as_deref(), Some("Acme's components."));
		let versions: Vec<String> = info
			.releases
			.iter()
			.map(|r| r.version.to_string())
			.collect();
		assert_eq!(versions, ["3.0.0-beta.2", "2.2.0", "2.1.0", "2.0.0", "1.0.0"]);
		assert!(info.releases[4].withdrawn && !info.releases[1].withdrawn);
		assert_eq!(info.releases[2].published, Some("2024-05-01T10:00:00.123Z".parse().expect("ts")));
		assert_eq!(info.releases[3].published, None);
		assert_eq!(info.tags, [
			("latest".into(), "2.1.0".into()),
			("next".into(), "3.0.0-beta.2".into())
		]);
		assert_eq!(info.repository.as_deref(), Some("https://github.com/acme/ui"));
		assert_eq!(info.homepage.as_deref(), Some("https://acme.dev/ui"));
		assert_eq!(info.latest().map(|r| &r.version), Some(&v("2.1.0")));
		assert_eq!(
			info.notes(&v("2.1.0")).as_deref(),
			Some("https://github.com/acme/ui/releases?q=2.1.0")
		);
		let bare = Info { repository: None, ..info };
		assert_eq!(
			bare.notes(&v("2.1.0")).as_deref(),
			Some("https://www.npmjs.com/package/@acme/ui/v/2.1.0")
		);
		assert!(matches!(npm_info(&json!([])), Err(RegistryError::Format(_))));
	}

	#[test]
	fn reads_crates_io_answers() {
		let answer = json!({
			"crate": {
				"id": "serde",
				"name": "serde",
				"description": "A generic serialization/deserialization framework\n",
				"homepage": "https://serde.rs",
				"repository": "https://github.com/serde-rs/serde",
				"max_version": "1.0.215",
				"max_stable_version": "1.0.215"
			},
			"versions": [
				{ "num": "1.0.215", "yanked": false, "created_at": "2024-11-11T21:24:56.157392+00:00", "rust_version": "1.31" },
				{ "num": "1.0.214", "yanked": true, "created_at": "2024-10-28T22:14:24.000000+00:00", "rust_version": null },
				{ "num": "1.0.216-rc.1", "yanked": false, "created_at": "2024-12-01T00:00:00+00:00" },
				{ "num": "0.9.15", "yanked": false, "created_at": "2017-04-20T00:00:00+00:00", "rust_version": "" }
			]
		});
		let info = crate_info(&answer).expect("reads");
		assert_eq!(
			info.description.as_deref(),
			Some("A generic serialization/deserialization framework")
		);
		let versions: Vec<String> = info
			.releases
			.iter()
			.map(|r| r.version.to_string())
			.collect();
		assert_eq!(versions, ["1.0.216-rc.1", "1.0.215", "1.0.214", "0.9.15"]);
		assert_eq!(info.releases[1].rust_version.as_deref(), Some("1.31"));
		assert_eq!(info.releases[3].rust_version, None);
		assert!(info.releases[2].withdrawn);
		assert_eq!(
			info.releases[1].published,
			Some("2024-11-11T21:24:56.157392Z".parse().expect("ts"))
		);
		assert_eq!(info.latest().map(|r| &r.version), Some(&v("1.0.215")));
		assert_eq!(
			info.notes(&v("1.0.215")).as_deref(),
			Some("https://github.com/serde-rs/serde/releases?q=1.0.215")
		);
		let plain = Info { repository: None, ..info };
		assert_eq!(
			plain.notes(&v("1.0.215")).as_deref(),
			Some("https://crates.io/crates/serde/1.0.215")
		);
		assert!(matches!(crate_info(&json!({"errors": []})), Err(RegistryError::Format(_))));
	}

	#[test]
	fn reads_search_answers() {
		let npm = json!({
			"objects": [
				{ "package": { "name": "react", "version": "18.3.1", "description": "React is a JavaScript library." }, "score": {} },
				{ "package": { "name": "react-dom", "version": "18.3.1" } }
			],
			"total": 2
		});
		assert_eq!(npm_hits(&npm).expect("reads"), [
			Hit {
				name:        "react".into(),
				description: Some("React is a JavaScript library.".into()),
				version:     "18.3.1".into(),
			},
			Hit { name: "react-dom".into(), description: None, version: "18.3.1".into() },
		]);
		let crates = json!({
			"crates": [
				{ "name": "tokio", "description": "An event-driven runtime.", "max_version": "1.42.0-rc.1", "max_stable_version": "1.41.1" },
				{ "name": "tokio-util", "description": null, "max_version": "0.7.12", "max_stable_version": null }
			],
			"meta": { "total": 2 }
		});
		assert_eq!(crate_hits(&crates).expect("reads"), [
			Hit {
				name:        "tokio".into(),
				description: Some("An event-driven runtime.".into()),
				version:     "1.41.1".into(),
			},
			Hit { name: "tokio-util".into(), description: None, version: "0.7.12".into() },
		]);
	}

	#[test]
	fn urls() {
		assert_eq!(info_url(Ecosystem::Npm, "@acme/ui"), "https://registry.npmjs.org/@acme%2fui");
		assert_eq!(
			info_url(Ecosystem::Cargo, "serde_json"),
			"https://crates.io/api/v1/crates/serde_json"
		);
		assert_eq!(
			search_url(Ecosystem::Npm, "date fns"),
			"https://registry.npmjs.org/-/v1/search?text=date%20fns&size=20"
		);
		assert_eq!(
			search_url(Ecosystem::Cargo, "a&b"),
			"https://crates.io/api/v1/crates?q=a%26b&per_page=20"
		);
		let cases = [
			("git+https://github.com/facebook/react.git", "https://github.com/facebook/react"),
			("git://github.com/a/b.git", "https://github.com/a/b"),
			("git+ssh://git@github.com/a/b.git", "https://github.com/a/b"),
			("git@gitlab.com:group/sub/proj.git", "https://gitlab.com/group/sub/proj"),
			("github:a/b", "https://github.com/a/b"),
			("a/b", "https://github.com/a/b"),
			("https://github.com/a/b/", "https://github.com/a/b"),
			("https://git.sr.ht/~a/b", "https://git.sr.ht/~a/b"),
		];
		for (raw, expected) in cases {
			assert_eq!(browse_url(raw).as_deref(), Some(expected), "{raw}");
		}
		assert_eq!(browse_url("nonsense"), None);
		let gitlab = Info {
			name:        "x".into(),
			description: None,
			releases:    Vec::new(),
			tags:        Vec::new(),
			repository:  Some("https://gitlab.com/group/proj/-/tree/main".into()),
			homepage:    None,
		};
		assert_eq!(
			gitlab.notes(&v("1.0.0")).as_deref(),
			Some("https://gitlab.com/group/proj/-/releases")
		);
	}
}
