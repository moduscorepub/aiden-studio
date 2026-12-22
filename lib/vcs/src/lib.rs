//! In-process git reads on gitoxide for the git core
//! (`aiden_git`).
//!
//! - [`git::GitRepo`]: filesystem-only discovery, ref/revision resolution
//!   ([`GitRepo::resolve_ref`]), git-format patch rendering
//!   ([`GitRepo::diff_text`]), `git apply` ([`GitRepo::apply_patch`]), a file's
//!   stored contents at `HEAD` or in the index ([`GitRepo::stored`]), the
//!   working tree's state ([`GitRepo::status`]: every changed path;
//!   [`GitRepo::summary`]: branch, upstream distance, change counts) and git's
//!   ignore rules ([`GitRepo::excludes`]). Reftable repositories read refs
//!   through the git binary, since no in-process reftable implementation
//!   exists.
//! - [`jj::JjWorkspace`]: Jujutsu workspace discovery, so callers can tell a
//!   pure jj workspace from a colocated one ([`detect`],
//!   [`detect_for_display`]).
//!
//! Discovery is a pure filesystem walk, cheap enough to call from synchronous
//! render paths. On wasm32 there is no filesystem: only the plain data types
//! and [`Error`] exist there.
//!
//! [`GitRepo::resolve_ref`]: git::GitRepo::resolve_ref
//! [`GitRepo::diff_text`]: git::GitRepo::diff_text
//! [`GitRepo::apply_patch`]: git::GitRepo::apply_patch
//! [`GitRepo::stored`]: git::GitRepo::stored
//! [`GitRepo::summary`]: git::GitRepo::summary
//! [`GitRepo::status`]: git::GitRepo::status
//! [`GitRepo::excludes`]: git::GitRepo::excludes

pub mod error;
#[cfg(native)]
pub mod git;
mod i18n;
#[cfg(native)]
pub mod jj;
pub mod types;

#[cfg(native)]
use std::{path::Path, sync::Arc};

pub use error::{Error, Result};
pub use types::*;

/// The version control that owns a directory.
#[cfg(native)]
#[derive(Debug, Clone)]
pub enum Repo {
	/// Git owns the directory (including jj-git colocated workspaces).
	Git(Arc<git::GitRepo>),
	/// Jujutsu owns the directory (its root is strictly deeper than any git
	/// checkout).
	Jj(Arc<jj::JjWorkspace>),
}

/// Detect which VCS owns `dir`.
///
/// Both lookups walk upward; the deeper root wins because it is the tree the
/// user actually works in.
///
/// Colocated jj-git workspaces (same root) resolve to [`Repo::Git`] — git
/// automation is safe there. Returns `Ok(None)` for directories backed by
/// neither tool.
#[cfg(native)]
pub fn detect(dir: &Path) -> Result<Option<Repo>> {
	let jj = jj::JjWorkspace::discover(dir)?;
	let Some(jj) = jj else {
		return Ok(git::GitRepo::discover(dir)?.map(|repo| Repo::Git(Arc::new(repo))));
	};
	match git::GitRepo::discover(dir)? {
		Some(repo) if !is_strict_descendant(jj.root(), repo.root()) => {
			Ok(Some(Repo::Git(Arc::new(repo))))
		},
		_ => Ok(Some(Repo::Jj(Arc::new(jj)))),
	}
}

/// Detect which VCS should present `dir` in the UI.
///
/// Same as [`detect`], except equal-root jj+git ties prefer Jujutsu:
/// colocated workspaces resolve to [`Repo::Jj`]. A strictly deeper nested
/// git checkout still wins (it is the tree the user works in). Git-mutating
/// policy keeps using [`detect`].
#[cfg(native)]
pub fn detect_for_display(dir: &Path) -> Result<Option<Repo>> {
	let jj = jj::JjWorkspace::discover(dir)?;
	let Some(jj) = jj else {
		return Ok(git::GitRepo::discover(dir)?.map(|repo| Repo::Git(Arc::new(repo))));
	};
	match git::GitRepo::discover(dir)? {
		Some(repo) if is_strict_descendant(repo.root(), jj.root()) => {
			Ok(Some(Repo::Git(Arc::new(repo))))
		},
		_ => Ok(Some(Repo::Jj(Arc::new(jj)))),
	}
}

/// Whether `child` is a strict descendant of `ancestor` (equal paths are not).
/// Both must be absolute; the comparison is lexical.
#[cfg(native)]
fn is_strict_descendant(child: &Path, ancestor: &Path) -> bool {
	child != ancestor && child.starts_with(ancestor)
}

#[cfg(all(test, native))]
mod tests {
	use std::{fs, path::Path, process::Command};

	use super::*;

	fn init_git(root: &Path) {
		let output = Command::new("git")
			.current_dir(root)
			.args(["init", "-q"])
			.output()
			.unwrap();
		assert!(output.status.success(), "git init: {}", String::from_utf8_lossy(&output.stderr));
	}

	#[test]
	fn display_prefers_jj_on_equal_root_ties() {
		let temp = tempfile::tempdir().unwrap();
		init_git(temp.path());
		fs::create_dir_all(temp.path().join(".jj/repo")).unwrap();
		assert!(matches!(detect(temp.path()).unwrap(), Some(Repo::Git(_))));
		assert!(matches!(detect_for_display(temp.path()).unwrap(), Some(Repo::Jj(_))));
	}

	#[test]
	fn display_matches_detect_for_pure_and_nested_roots() {
		// Pure git.
		let git_dir = tempfile::tempdir().unwrap();
		init_git(git_dir.path());
		assert!(matches!(detect(git_dir.path()).unwrap(), Some(Repo::Git(_))));
		assert!(matches!(detect_for_display(git_dir.path()).unwrap(), Some(Repo::Git(_))));

		// Pure jj.
		let jj_dir = tempfile::tempdir().unwrap();
		fs::create_dir_all(jj_dir.path().join(".jj/repo")).unwrap();
		assert!(matches!(detect(jj_dir.path()).unwrap(), Some(Repo::Jj(_))));
		assert!(matches!(detect_for_display(jj_dir.path()).unwrap(), Some(Repo::Jj(_))));

		// Nested git checkout under an outer jj workspace: the strictly
		// deeper git root still wins in both detectors.
		let outer = tempfile::tempdir().unwrap();
		fs::create_dir_all(outer.path().join(".jj/repo")).unwrap();
		let inner = outer.path().join("sub");
		fs::create_dir_all(&inner).unwrap();
		init_git(&inner);
		assert!(matches!(detect(&inner).unwrap(), Some(Repo::Git(_))));
		assert!(matches!(detect_for_display(&inner).unwrap(), Some(Repo::Git(_))));

		// Jj nested inside an unrelated git checkout: the deeper root wins
		// in both detectors.
		let git_outer = tempfile::tempdir().unwrap();
		init_git(git_outer.path());
		let jj_inner = git_outer.path().join("sub");
		fs::create_dir_all(jj_inner.join(".jj/repo")).unwrap();
		assert!(matches!(detect(&jj_inner).unwrap(), Some(Repo::Jj(_))));
		assert!(matches!(detect_for_display(&jj_inner).unwrap(), Some(Repo::Jj(_))));
	}
}
