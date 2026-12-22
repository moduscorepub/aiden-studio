//! Browser extensions (macOS 15.4 and later): unpacked WebExtensions the
//! user added, each a folder of its own in [`dir`]
//! (`<config>/browser-extensions/<id>`).
//!
//! `aiden browser extension add PATH` and Settings › General › Browser
//! extensions copy an unpacked extension's folder there, or unzip a `.zip`
//! of one ([`add`]); adding the same extension again replaces its copy,
//! which then loads again. Removing one deletes its folder ([`remove`]).
//! Windows watch the folder and run what it holds in their browser blocks
//! (`crate::view::webext`, `aiden_platform::webext`).

use std::{
	fs, io,
	path::{Path, PathBuf},
	process::Command,
	time::{SystemTime, UNIX_EPOCH},
};

/// The folder under the config directory holding the extensions.
const DIR: &str = "browser-extensions";

/// The file every extension's folder holds.
const MANIFEST: &str = "manifest.json";

/// An extension in [`dir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
	/// Its folder's name, which names it in `aiden browser extension remove`.
	pub id:      String,
	/// Its manifest's name (the id when that is a translated `__MSG_…__`).
	pub name:    String,
	/// Its manifest's version, empty when it has none.
	pub version: String,
	/// Its folder.
	pub dir:     PathBuf,
}

/// Where the extensions are.
///
/// # Errors
/// When there is no config directory.
pub fn dir() -> io::Result<PathBuf> {
	crate::settings::config_dir()
		.map(|config| config.join(DIR))
		.ok_or_else(|| io::Error::other(aiden_i18n::tr!("cli.webext.no_config_dir")))
}

/// The extensions in [`dir`], by name: the folders holding a manifest
/// (dot-named scratch folders left out).
pub fn installed() -> Vec<Installed> {
	let Ok(root) = dir() else {
		return Vec::new();
	};
	let Ok(entries) = fs::read_dir(&root) else {
		return Vec::new();
	};
	let mut found: Vec<Installed> = entries
		.filter_map(Result::ok)
		.filter_map(|entry| {
			let id = entry.file_name().to_str()?.to_owned();
			if id.starts_with('.') {
				return None;
			}
			read(&entry.path(), id).ok()
		})
		.collect();
	found.sort_by_cached_key(|e| e.name.to_lowercase());
	found
}

/// The extension in folder `dir` as `id`, read from its manifest.
fn read(dir: &Path, id: String) -> io::Result<Installed> {
	let text = fs::read(dir.join(MANIFEST))?;
	let manifest: serde_json::Value = serde_json::from_slice(&text).map_err(|error| {
		io::Error::new(
			io::ErrorKind::InvalidData,
			aiden_i18n::tr!("cli.webext.bad_manifest", why = error.to_string()),
		)
	})?;
	let field = |key: &str| {
		manifest
			.get(key)
			.and_then(serde_json::Value::as_str)
			.unwrap_or_default()
			.trim()
			.to_owned()
	};
	let name = Some(field("name"))
		.filter(|n| !n.is_empty() && !n.starts_with("__MSG_"))
		.unwrap_or_else(|| id.clone());
	Ok(Installed { name, version: field("version"), dir: dir.to_owned(), id })
}

/// Adds the unpacked extension at `source` (its folder, or a `.zip` of it,
/// the manifest at its root or in its one folder), replacing the one of
/// the same id: its folder in [`dir`] is named after its manifest's name.
///
/// # Errors
/// When `source` holds no `manifest.json` or one that does not parse, or
/// copying or unzipping it fails.
pub fn add(source: &Path) -> io::Result<Installed> {
	let root = dir()?;
	fs::create_dir_all(&root)?;
	let meta = fs::metadata(source)?;
	let scratch = Scratch(root.join(format!(".add-{}-{}", std::process::id(), nanos())));
	let from = if meta.is_dir() {
		source.to_owned()
	} else {
		ditto(&["-x", "-k"], source, &scratch.0)?;
		unwrapped(&scratch.0)
	};
	if !from.join(MANIFEST).is_file() {
		return Err(io::Error::new(
			io::ErrorKind::InvalidInput,
			aiden_i18n::tr!("cli.webext.no_manifest", path = source.display().to_string()),
		));
	}
	let stem = source
		.file_stem()
		.and_then(|s| s.to_str())
		.unwrap_or_default();
	let probe = read(&from, slug(stem))?;
	let id = Some(slug(&probe.name))
		.filter(|id| !id.is_empty())
		.or_else(|| Some(slug(stem)).filter(|id| !id.is_empty()))
		.unwrap_or_else(|| String::from("extension"));
	let staged = root.join(format!(".{id}.new-{}-{}", std::process::id(), nanos()));
	ditto(&[], &from, &staged)?;
	let dest = root.join(&id);
	if fs::symlink_metadata(&dest).is_ok() {
		let old = root.join(format!(".{id}.old-{}-{}", std::process::id(), nanos()));
		fs::rename(&dest, &old)?;
		if let Err(error) = fs::rename(&staged, &dest) {
			let _ = fs::rename(&old, &dest);
			let _ = fs::remove_dir_all(&staged);
			return Err(error);
		}
		let _ = fs::remove_dir_all(&old);
	} else if let Err(error) = fs::rename(&staged, &dest) {
		let _ = fs::remove_dir_all(&staged);
		return Err(error);
	}
	read(&dest, id)
}

/// Removes extension `id` (its folder in [`dir`]).
///
/// # Errors
/// When there is no such extension or its folder cannot be removed.
pub fn remove(id: &str) -> io::Result<()> {
	let root = dir()?;
	let named = !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\']);
	let path = root.join(id);
	if !named || !path.join(MANIFEST).is_file() {
		return Err(io::Error::new(
			io::ErrorKind::NotFound,
			aiden_i18n::tr!("cli.webext.no_such_extension", id = id),
		));
	}
	fs::remove_dir_all(path)
}

/// The one folder a zip's contents sit in, when they hold no manifest at
/// their root; else `root`.
fn unwrapped(root: &Path) -> PathBuf {
	if root.join(MANIFEST).is_file() {
		return root.to_owned();
	}
	let folders: Vec<PathBuf> = fs::read_dir(root)
		.into_iter()
		.flatten()
		.filter_map(Result::ok)
		.filter(|e| e.file_name() != "__MACOSX" && e.path().is_dir())
		.map(|e| e.path())
		.collect();
	match folders.as_slice() {
		[only] => only.clone(),
		_ => root.to_owned(),
	}
}

/// `name` as a folder name: lowercase ASCII letters and digits, other runs
/// a single `-`.
fn slug(name: &str) -> String {
	let mut out = String::new();
	for c in name.chars() {
		if c.is_ascii_alphanumeric() {
			out.push(c.to_ascii_lowercase());
		} else if !out.is_empty() && !out.ends_with('-') {
			out.push('-');
		}
	}
	out.trim_end_matches('-').to_owned()
}

/// Runs `ditto` with `flags` from `from` to `to` (a folder copied with
/// what it holds, or with `-x -k` a zip unpacked).
fn ditto(flags: &[&str], from: &Path, to: &Path) -> io::Result<()> {
	let output = Command::new("/usr/bin/ditto")
		.args(flags)
		.arg(from)
		.arg(to)
		.output()?;
	if output.status.success() {
		return Ok(());
	}
	let why = String::from_utf8_lossy(&output.stderr).trim().to_owned();
	Err(io::Error::other(aiden_i18n::tr!(
		"cli.webext.copy_failed",
		path = from.display().to_string(),
		why = why,
	)))
}

/// The clock's nanoseconds, to tell this process's scratch paths apart.
fn nanos() -> u128 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or_default(|d| d.as_nanos())
}

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn slugs_keep_letters_and_digits_and_fold_the_rest_into_dashes() {
		assert_eq!(slug("Bitwarden Password Manager"), "bitwarden-password-manager");
		assert_eq!(slug("  uBlock Origin Lite! "), "ublock-origin-lite");
		assert_eq!(slug("__MSG_appName__"), "msg-appname");
		assert_eq!(slug("日本"), "");
	}

	#[test]
	fn a_zip_with_one_folder_unwraps_to_it() {
		let tmp = tempfile::tempdir().expect("a temp dir");
		let inner = tmp.path().join("ext");
		fs::create_dir_all(&inner).expect("folder");
		fs::create_dir_all(tmp.path().join("__MACOSX")).expect("resource forks");
		fs::write(inner.join(MANIFEST), "{}").expect("manifest");
		assert_eq!(unwrapped(tmp.path()), inner);
		fs::write(tmp.path().join(MANIFEST), "{}").expect("root manifest");
		assert_eq!(unwrapped(tmp.path()), tmp.path());
	}

	#[test]
	fn translated_names_fall_back_to_the_id() {
		let tmp = tempfile::tempdir().expect("a temp dir");
		fs::write(tmp.path().join(MANIFEST), r#"{"name":"__MSG_name__","version":" 1.2 "}"#)
			.expect("manifest");
		let read = read(tmp.path(), String::from("ext")).expect("reads");
		assert_eq!((read.name.as_str(), read.version.as_str()), ("ext", "1.2"));
	}
}
