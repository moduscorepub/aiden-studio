//! What a rules file (`.gitignore`, `.gitattributes`, `.dockerignore`, …)
//! does in its worktree: the answer to "check a path" ([`GitRepo::check_path`])
//! and a census of its rules ([`GitRepo::census`], [`census_standalone`]).

mod census;
mod check;
mod matcher;
#[cfg(test)]
mod tests;

use std::{
	path::{Path, PathBuf},
	sync::atomic::{AtomicBool, Ordering},
	time::{Duration, Instant},
};

pub use census::census_standalone;

use super::GitRepo;

/// Where a rules file sits.
struct Place {
	/// The folder its patterns apply below (absolute).
	base:     PathBuf,
	/// `base` relative to the repository root, `/`-separated: empty or
	/// ending in `/`.
	base_rel: String,
	/// Git reads it (`.gitignore`, `.gitattributes`, `info/exclude`,
	/// `info/attributes`); otherwise its patterns stand alone
	/// (`.dockerignore`, `.npmignore`, …), gitignore-style.
	git:      bool,
}

impl Place {
	/// Where `file` sits in `repo`.
	fn of(repo: &GitRepo, file: &Path) -> Self {
		let folder = file.parent().unwrap_or(file);
		let name = file
			.file_name()
			.and_then(|name| name.to_str())
			.unwrap_or_default();
		let info = repo.info();
		let in_info = folder.file_name().is_some_and(|name| name == "info")
			&& folder
				.parent()
				.is_some_and(|dir| same_path(dir, &info.common_dir) || same_path(dir, &info.git_dir));
		if in_info && matches!(name, "exclude" | "attributes") {
			return Self { base: repo.root().to_owned(), base_rel: String::new(), git: true };
		}
		match rel_to(repo.root(), folder) {
			Some(rel) => Self {
				base:     folder.to_owned(),
				base_rel: if rel.is_empty() { rel } else { rel + "/" },
				git:      matches!(name, ".gitignore" | ".gitattributes"),
			},
			None => Self::standalone(file),
		}
	}

	/// `file`'s folder, outside any repository.
	fn standalone(file: &Path) -> Self {
		Self {
			base:     file.parent().unwrap_or(file).to_owned(),
			base_rel: String::new(),
			git:      false,
		}
	}
}

/// `path` relative to `root`, `/`-separated (empty for `root` itself);
/// `None` outside it or not UTF-8. Spellings that differ only by symbolic
/// links (`/tmp` and `/private/tmp`) compare equal.
fn rel_to(root: &Path, path: &Path) -> Option<String> {
	let strip = |root: &Path, path: &Path| -> Option<String> {
		let rel = path.strip_prefix(root).ok()?;
		let mut out = String::new();
		for part in rel.components() {
			if !out.is_empty() {
				out.push('/');
			}
			out.push_str(part.as_os_str().to_str()?);
		}
		Some(out)
	};
	strip(root, path).or_else(|| {
		let root = root.canonicalize().ok()?;
		let path = canonical(path)?;
		strip(&root, &path)
	})
}

/// `path` with symbolic links resolved, as far as it exists (a missing
/// tail stays as spelled).
fn canonical(path: &Path) -> Option<PathBuf> {
	if let Ok(path) = path.canonicalize() {
		return Some(path);
	}
	let name = path.file_name()?;
	Some(canonical(path.parent()?)?.join(name))
}

/// Whether `a` and `b` name the same file.
fn same_path(a: &Path, b: &Path) -> bool {
	a == b || canonical(a).is_some_and(|a| canonical(b).is_some_and(|b| a == b))
}

/// A rules file as the view shows it: relative to the repository `root`,
/// else under `~`, else in full.
pub(super) fn label(root: &Path, path: &Path) -> String {
	if let Some(rel) = rel_to(root, path) {
		return rel;
	}
	if let Some(home) = gix::path::env::home_dir()
		&& let Ok(rel) = path.strip_prefix(&home)
	{
		return format!("~/{}", rel.to_string_lossy().replace('\\', "/"));
	}
	path.to_string_lossy().into_owned()
}

/// The global excludes file git reads for `repo`: `core.excludesFile`,
/// else `$XDG_CONFIG_HOME/git/ignore` (`~/.config/git/ignore`).
fn global_excludes(repo: &gix::Repository) -> Option<PathBuf> {
	match repo.config_snapshot().trusted_path("core.excludesFile") {
		Ok(Some(path)) => Some(path),
		_ => gix::path::env::xdg_config("ignore", &mut gix::path::env::var),
	}
}

/// Whether paths match case-insensitively in `repo` (`core.ignoreCase`).
fn case(repo: &gix::Repository) -> gix::glob::pattern::Case {
	if repo.config_snapshot().boolean("core.ignoreCase") == Some(true) {
		gix::glob::pattern::Case::Fold
	} else {
		gix::glob::pattern::Case::Sensitive
	}
}

/// When a census stops: past its time budget, or cancelled.
struct Clock<'a> {
	/// The budget's end (`None`: a budget too long to end).
	deadline: Option<Instant>,
	/// Set by the caller to stop at once.
	cancel:   &'a AtomicBool,
}

impl<'a> Clock<'a> {
	/// A clock running `budget` from now.
	fn start(budget: Duration, cancel: &'a AtomicBool) -> Self {
		Self { deadline: Instant::now().checked_add(budget), cancel }
	}

	/// Whether the walk must stop.
	fn up(&self) -> bool {
		self.cancelled()
			|| self
				.deadline
				.is_some_and(|deadline| Instant::now() >= deadline)
	}

	/// Whether the caller cancelled.
	fn cancelled(&self) -> bool {
		self.cancel.load(Ordering::Relaxed)
	}
}
