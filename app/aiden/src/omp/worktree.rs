//! omp's session worktrees: checkouts omp creates under its worktrees
//! directory (`~/.omp/wt/<branch>-<hash>`, "Worktree on Start = Create") and
//! removes when the session ends. A new tab opened from one starts at the
//! main checkout instead, where the next omp makes a fresh worktree.

use std::{
	env,
	ffi::OsString,
	path::{Path, PathBuf},
};

/// Where a new tab opened from `cwd` starts: the main worktree's root when
/// `cwd` is inside a linked worktree omp made, else `cwd` unchanged.
pub fn new_tab_dir(cwd: PathBuf, git: &crate::gitinfo::GitInfo) -> PathBuf {
	// Visible panes already have their checkout read on the git worker.
	// Resolve directly only when opening before its first observation.
	if git.has_read(&cwd) {
		return match git.get(&cwd).and_then(|c| c.worktree.as_ref()) {
			Some(tree) if tree.omp => tree.primary.clone(),
			_ => cwd,
		};
	}
	match worktrees_dir(|name| env::var_os(name)) {
		Some(dir) => main_root_of(&cwd, &dir).unwrap_or(cwd),
		None => cwd,
	}
}

/// omp's worktrees directory, as its `getWorktreesDir` resolves it without
/// the `worktree.base` setting: `$OMP_WORKTREE_DIR`, else (Linux)
/// `$XDG_DATA_HOME/omp/wt`, else `~/.omp/wt` (`$PI_CONFIG_DIR` replaces
/// `.omp`).
fn worktrees_dir(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
	let set = |name: &str| var(name).filter(|v| !v.is_empty());
	if let Some(dir) = set("OMP_WORKTREE_DIR")
		.map(PathBuf::from)
		.filter(|d| d.is_absolute())
	{
		return Some(dir);
	}
	if cfg!(target_os = "linux")
		&& let Some(data) = set("XDG_DATA_HOME")
			.map(PathBuf::from)
			.filter(|d| d.is_absolute())
	{
		return Some(data.join("omp").join("wt"));
	}
	let home = PathBuf::from(set("HOME").or_else(|| set("USERPROFILE"))?);
	let name = set("PI_CONFIG_DIR").unwrap_or_else(|| OsString::from(".omp"));
	Some(home.join(name).join("wt"))
}

/// Classifies a linked checkout on the git reader, including an omp
/// directory reached through a symlink.
pub fn managed(root: &Path, primary: &Path) -> bool {
	worktrees_dir(|name| env::var_os(name)).is_some_and(|dir| managed_by(root, primary, &dir))
}

fn managed_by(root: &Path, primary: &Path, worktrees: &Path) -> bool {
	let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
	real(root).starts_with(real(worktrees)) && primary.is_dir()
}

/// The main worktree root of the linked worktree holding `cwd`, when that
/// worktree lives under `worktrees` (omp's); `None` for anything else.
fn main_root_of(cwd: &Path, worktrees: &Path) -> Option<PathBuf> {
	let info = aiden_vcs::git::discover_info(cwd).ok()??;
	let primary = info.primary_root()?;
	managed_by(&info.repo_root, primary, worktrees).then(|| primary.to_owned())
}

#[cfg(test)]
mod tests {
	use std::process::Command;

	use super::*;

	fn git(dir: &Path, args: &[&str]) {
		let ok = Command::new("git")
			.args(args)
			.current_dir(dir)
			.env("GIT_CONFIG_NOSYSTEM", "1")
			.env("GIT_AUTHOR_NAME", "t")
			.env("GIT_AUTHOR_EMAIL", "t@t")
			.env("GIT_COMMITTER_NAME", "t")
			.env("GIT_COMMITTER_EMAIL", "t@t")
			.status()
			.expect("git runs")
			.success();
		assert!(ok, "git {args:?}");
	}

	#[test]
	fn omp_worktrees_resolve_to_the_main_root_and_others_stay() {
		let tmp = tempfile::tempdir().expect("temp dir");
		let root = tmp.path().canonicalize().expect("canonical");
		let repo = root.join("repo");
		let omp_wt = root.join("omp").join("wt");
		std::fs::create_dir_all(&repo).expect("repo dir");
		std::fs::create_dir_all(&omp_wt).expect("wt dir");
		git(&repo, &["init", "-q", "-b", "main"]);
		git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
		let omp = omp_wt.join("wt-20261014-122058-20a3709");
		let mine = root.join("mine");
		git(&repo, &["worktree", "add", "-q", "-b", "wt/20261014-122058", omp.to_str().unwrap()]);
		git(&repo, &["worktree", "add", "-q", "-b", "feature", mine.to_str().unwrap()]);
		std::fs::create_dir_all(omp.join("src")).expect("subdir");

		assert_eq!(main_root_of(&omp, &omp_wt), Some(repo.clone()));
		assert_eq!(main_root_of(&omp.join("src"), &omp_wt), Some(repo.clone()));
		// The user's own worktree, the main checkout and plain folders keep
		// theirs.
		assert_eq!(main_root_of(&mine, &omp_wt), None);
		assert_eq!(main_root_of(&repo, &omp_wt), None);
		assert_eq!(main_root_of(&omp_wt, &omp_wt), None);
	}

	#[test]
	fn worktrees_dir_follows_omp() {
		let resolve = |vars: &[(&str, &str)]| {
			let vars: Vec<(String, OsString)> = vars
				.iter()
				.map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
				.collect();
			worktrees_dir(|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
		};
		let home = ("HOME", "/h");
		assert_eq!(resolve(&[home]), Some(PathBuf::from("/h/.omp/wt")));
		assert_eq!(resolve(&[home, ("PI_CONFIG_DIR", ".pi")]), Some(PathBuf::from("/h/.pi/wt")));
		assert_eq!(resolve(&[home, ("OMP_WORKTREE_DIR", "/w")]), Some(PathBuf::from("/w")));
		assert_eq!(resolve(&[home, ("OMP_WORKTREE_DIR", "rel")]), Some(PathBuf::from("/h/.omp/wt")));
		assert_eq!(resolve(&[]), None);
	}
}
