//! Git's ignore rules for one checkout ([`GitRepo::excludes`]): gitoxide's
//! exclude stack, owned so it can move to the thread that walks the tree.

use std::path::Path;

use gix::{
	bstr::BStr,
	index::entry::Mode,
	worktree::{Stack, stack::state::ignore::Source},
};
use aiden_data::rules::Decider;

use super::{GitRepo, open::load_index_unverified};
use crate::error::{Error, Result};

impl GitRepo {
	/// A matcher with git's own exclude semantics: nested `.gitignore` files,
	/// `$GIT_COMMON_DIR/info/exclude` and `core.excludesFile` (or the XDG
	/// `git/ignore` default), negations, directory-only patterns, and
	/// everything below an ignored directory ignored.
	///
	/// `.gitignore` files are read from the working tree as directories are
	/// entered, falling back to the index's copy of one missing from disk
	/// (unless marked skip-worktree), as git does.
	///
	/// # Errors
	/// The repository could not be opened in-process (reftable refs), or its
	/// index or exclude configuration could not be read.
	pub fn excludes(&self) -> Result<Excludes> {
		const OP: &str = "git excludes";
		let _span = tracing::debug_span!("excludes").entered();
		let repo = self.gix()?;
		// Read-only: the checksum pass is most of loading a large index.
		let index = load_index_unverified(&repo, OP)?;
		let stack = repo
			.excludes(&index, None, Source::WorktreeThenIdMappingIfNotSkipped)
			.map_err(|err| Error::backend(OP, err))?
			.detach();
		Ok(Excludes { stack, objects: repo.objects, parent: Vec::new(), dirs: Vec::new() })
	}
}

/// A reusable, `Send` gitignore matcher for one repository (one per thread).
///
/// It remembers the directory of the previous query and whether each of its
/// ancestors is ignored, so a run of siblings costs one pattern match each;
/// entering a directory reads its `.gitignore` once.
pub struct Excludes {
	/// Gitoxide's directory stack with the pattern lists of every level.
	stack:   Stack,
	/// Object access for `.gitignore` files known only to the index.
	objects: gix::OdbHandle,
	/// The directory of the previous query (repository-relative).
	parent:  Vec<u8>,
	/// For each component of `parent`: where its prefix ends in `parent` and
	/// whether that directory (or one above it) is ignored.
	dirs:    Vec<(usize, bool)>,
}

impl std::fmt::Debug for Excludes {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Excludes")
			.field("root", &self.stack.base())
			.finish_non_exhaustive()
	}
}

/// The matcher moves to the tree walker's thread.
const _: () = {
	const fn send<T: Send>() {}
	send::<Excludes>();
};

impl Excludes {
	/// Whether repo-relative `rel` (`/`-separated bytes) is ignored; `is_dir`
	/// selects directory-only patterns. A path gitoxide refuses to walk (a
	/// `..` component) or whose `.gitignore` cannot be read is reported not
	/// ignored.
	pub fn is_ignored(&mut self, rel: &[u8], is_dir: bool) -> bool {
		let rel = rel.strip_suffix(b"/").unwrap_or(rel);
		if rel.is_empty() {
			return false;
		}
		let parent = rel
			.iter()
			.rposition(|&b| b == b'/')
			.map_or_default(|slash| &rel[..slash]);
		if self.enter(parent) {
			return true;
		}
		self.matches(rel, is_dir)
	}

	/// The rule that decides whether repo-relative `rel` is ignored, as
	/// `git check-ignore -v` reports it: the pattern that ignores an ancestor
	/// directory, else the last pattern matching `rel` itself (a `!` one
	/// re-includes it); `None` when no pattern matches.
	pub fn explain(&mut self, rel: &[u8], is_dir: bool) -> Option<Decider> {
		let rel = rel.strip_suffix(b"/").unwrap_or(rel);
		if rel.is_empty() {
			return None;
		}
		let root = self.stack.base().to_owned();
		for (slash, _) in rel.iter().enumerate().filter(|&(_, &b)| b == b'/') {
			if let Some(decider) = self.decider(&root, &rel[..slash], true)
				&& !decider.negated
			{
				return Some(decider);
			}
		}
		self.decider(&root, rel, is_dir)
	}

	/// The last pattern in effect at `path` matching it, its ancestors aside.
	fn decider(&mut self, root: &Path, path: &[u8], is_dir: bool) -> Option<Decider> {
		let mode = if is_dir { Mode::DIR } else { Mode::FILE };
		let platform = self
			.stack
			.at_entry(BStr::new(path), Some(mode), &self.objects)
			.ok()?;
		let found = platform.matching_exclude_pattern()?;
		Some(Decider {
			source:  found.source.map(|source| super::rules::label(root, source)),
			path:    found
				.source
				.map(|source| source.to_string_lossy().into_owned()),
			line:    found.sequence_number,
			pattern: found.pattern.to_string(),
			negated: found.pattern.is_negative(),
		})
	}

	/// Makes `parent` the remembered directory, checking only the components
	/// it does not share with the previous one; whether it is ignored.
	fn enter(&mut self, parent: &[u8]) -> bool {
		if parent != self.parent.as_slice() {
			let common = parent
				.iter()
				.zip(&self.parent)
				.take_while(|(a, b)| a == b)
				.count();
			let kept = self
				.dirs
				.iter()
				.take_while(|&&(end, _)| end <= common && (end == parent.len() || parent[end] == b'/'))
				.count();
			self.dirs.truncate(kept);
			let mut start = self.dirs.last().map_or_default(|&(end, _)| end + 1);
			let mut ignored = self.dirs.last().is_some_and(|&(_, ignored)| ignored);
			while start < parent.len() {
				let end = parent[start..]
					.iter()
					.position(|&b| b == b'/')
					.map_or(parent.len(), |i| start + i);
				// Below an ignored directory nothing can be re-included, so
				// its .gitignore files are never read.
				ignored = ignored || self.matches(&parent[..end], true);
				self.dirs.push((end, ignored));
				start = end + 1;
			}
			self.parent.clear();
			self.parent.extend_from_slice(parent);
		}
		self.dirs.last().is_some_and(|&(_, ignored)| ignored)
	}

	/// Whether the patterns in effect at `path` exclude it, ignoring its
	/// ancestors.
	fn matches(&mut self, path: &[u8], is_dir: bool) -> bool {
		let mode = if is_dir { Mode::DIR } else { Mode::FILE };
		self
			.stack
			.at_entry(BStr::new(path), Some(mode), &self.objects)
			.is_ok_and(|platform| platform.is_excluded())
	}
}

#[cfg(test)]
mod tests {
	use std::{fs, path::Path, process::Command};

	use super::*;

	type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

	fn git(cwd: &Path, args: &[&str]) -> TestResult {
		let output = Command::new("git").current_dir(cwd).args(args).output()?;
		if !output.status.success() {
			return Err(
				format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr)).into(),
			);
		}
		Ok(())
	}

	/// What `git check-ignore` says about `path`, the oracle.
	fn git_ignores(root: &Path, path: &str) -> bool {
		Command::new("git")
			.current_dir(root)
			.args(["check-ignore", "-q", "--no-index", path])
			.status()
			.is_ok_and(|s| s.success())
	}

	#[test]
	fn follows_gits_exclude_semantics() -> TestResult {
		let dir = tempfile::tempdir()?;
		let root = dir.path();
		git(root, &["init", "-q", "-b", "main"])?;
		// No global excludes file leaks in from the machine running the test.
		git(root, &["config", "core.excludesFile", root.join("global-ignore").to_str().unwrap()])?;
		fs::write(root.join("global-ignore"), "*.swp\n")?;
		fs::write(root.join(".gitignore"), "*.log\n!keep.log\nbuild/\n/rooted.txt\nvendor\n")?;
		fs::write(root.join(".git/info/exclude"), "secret.env\n")?;
		fs::create_dir_all(root.join("src/gen"))?;
		fs::write(root.join("src/.gitignore"), "*.tmp\n!important.tmp\ngen/\n")?;

		let cases: [(&str, bool, bool); 22] = [
			("app.log", false, true),
			("keep.log", false, false),
			("src/deep/trace.log", false, true),
			("src/deep/keep.log", false, false),
			// Directory-only: a directory named build, not a file.
			("build", true, true),
			("build", false, false),
			("src/build", true, true),
			// Everything below an ignored directory, even a negated name.
			("build/out.bin", false, true),
			("build/keep.log", false, true),
			("vendor/lib/x.rs", false, true),
			// Anchored to the .gitignore's own directory.
			("rooted.txt", false, true),
			("src/rooted.txt", false, false),
			// Nested .gitignore applies below its directory only.
			("src/a.tmp", false, true),
			("src/important.tmp", false, false),
			("a.tmp", false, false),
			("src/gen", true, true),
			("src/gen/code.rs", false, true),
			// info/exclude and core.excludesFile.
			("secret.env", false, true),
			("src/secret.env", false, true),
			("notes.swp", false, true),
			// Outside every rule.
			("src/main.rs", false, false),
			("README.md", false, false),
		];
		let mut excludes = GitRepo::require(root)?.excludes()?;
		for (path, is_dir, ignored) in cases {
			let query = if is_dir {
				format!("{path}/")
			} else {
				path.to_owned()
			};
			let oracle = git_ignores(root, &query);
			assert_eq!(oracle, ignored, "the fixture disagrees with git for {path}");
			assert_eq!(
				excludes.is_ignored(path.as_bytes(), is_dir),
				ignored,
				"{path} (dir: {is_dir})"
			);
		}
		// Same answers in the reverse order: the directory cache must not
		// carry a previous path's ancestry into the next.
		for (path, is_dir, ignored) in cases.into_iter().rev() {
			assert_eq!(excludes.is_ignored(path.as_bytes(), is_dir), ignored, "{path} (reversed)");
		}
		Ok(())
	}
}
