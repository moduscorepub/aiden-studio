//! The files `@` completes: `git ls-files` in a repository, else a bounded
//! walk of the working directory, cached briefly.

use std::{
	collections::VecDeque,
	fs,
	path::{Path, PathBuf},
	process::{Command, Stdio},
	time::{Duration, Instant},
};

/// How long a listing is reused.
const FRESH: Duration = Duration::from_secs(30);
/// The deepest directory the walk enters, below the working directory.
const MAX_DEPTH: usize = 6;
/// The most entries the walk lists.
const MAX_ENTRIES: usize = 5000;
/// Directories the walk skips (besides hidden ones).
const SKIP: [&str; 3] = [".git", "node_modules", "target"];

/// The working directory's files, relative with `/` separators.
#[derive(Debug, Default)]
pub struct Files {
	cwd:   PathBuf,
	at:    Option<Instant>,
	paths: Vec<String>,
}

impl Files {
	/// The files under `cwd`: `git ls-files --cached --others
	/// --exclude-standard` when it is in a repository, else a walk (depth ≤ 6,
	/// ≤ 5000 entries, skipping `.git`, `node_modules`, `target` and hidden
	/// directories). Listed again after 30 s or for another `cwd`.
	pub fn list(&mut self, cwd: &Path) -> &[String] {
		let fresh = self.cwd == cwd && self.at.is_some_and(|at| at.elapsed() < FRESH);
		if !fresh {
			self.paths = git(cwd).unwrap_or_else(|| walk(cwd));
			cwd.clone_into(&mut self.cwd);
			self.at = Some(Instant::now());
		}
		&self.paths
	}
}

/// `git ls-files` in `cwd`; `None` outside a repository or without git.
fn git(cwd: &Path) -> Option<Vec<String>> {
	let out = Command::new("git")
		.arg("-C")
		.arg(cwd)
		.args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
		.stdin(Stdio::null())
		.stderr(Stdio::null())
		.output()
		.ok()?;
	if !out.status.success() {
		return None;
	}
	let mut files: Vec<String> = out
		.stdout
		.split(|&b| b == 0)
		.filter(|name| !name.is_empty())
		.map(|name| String::from_utf8_lossy(name).into_owned())
		.collect();
	// An unmerged path is listed once per stage.
	files.dedup();
	Some(files)
}

/// The files under `root`, breadth first, sorted within each directory.
fn walk(root: &Path) -> Vec<String> {
	let mut files = Vec::new();
	let mut queue = VecDeque::from([(root.to_path_buf(), String::new(), 0)]);
	while let Some((dir, rel, depth)) = queue.pop_front() {
		let Ok(entries) = fs::read_dir(&dir) else {
			continue;
		};
		let mut entries: Vec<_> = entries.flatten().collect();
		entries.sort_by_key(fs::DirEntry::file_name);
		for entry in entries {
			let name = entry.file_name().to_string_lossy().into_owned();
			let path = format!("{rel}{name}");
			let Ok(kind) = entry.file_type() else {
				continue;
			};
			if kind.is_dir() {
				if depth < MAX_DEPTH && !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
					queue.push_back((entry.path(), format!("{path}/"), depth + 1));
				}
			} else if kind.is_file() || entry.path().is_file() {
				files.push(path);
				if files.len() == MAX_ENTRIES {
					return files;
				}
			}
		}
	}
	files
}
