//! The hub's git side (on its disk workers): files' stored versions for
//! the inline diff ([`read`], one load of each repository's index and
//! `HEAD` however many of its files are read) and staging one hunk into the
//! index ([`stage`]), both through `aiden_vcs` in process (no `git`
//! spawned).
//!
//! The stored versions are decoded like the buffer (its encoding; a UTF-8
//! BOM dropped as the buffer drops it; LF blobs of a CRLF buffer given CRLF
//! as git's `autocrlf` checks them out), so the editor diffs text against
//! text. Staging applies the editor's hunk under the file's `diff --git`
//! header with the applier the git block's line staging uses
//! (`GitRepo::apply_patch`, cached), which refuses a hunk whose context
//! the index no longer holds. It is offered only where the index holds the
//! buffer's bytes as they are.

use std::{
	collections::HashMap,
	path::{Path, PathBuf},
};

use aiden_textbuf::encoding::{Eol, Meta as TextMeta, UTF_8, decode_as};
use aiden_vcs::{
	ApplyOptions, BlobRev,
	git::{GitRepo, Stored},
};

use super::wire::GitBases;

/// The largest stored version read (the editor's fully featured tier:
/// larger files show no git changes).
const MAX_BLOB: usize = aiden_code::limits::FULL as usize;

/// What [`read`] found.
#[derive(Debug, Default)]
pub struct Read {
	/// The repository files whose change means the stored versions may
	/// have changed: the index (first, so it names the repository),
	/// `HEAD`, the checked-out branch's ref and the packed refs. Empty
	/// outside a repository.
	pub files: Vec<PathBuf>,
	/// The stored versions; `None` when the file is in no repository, is
	/// untracked, or is too large.
	pub bases: Option<GitBases>,
}

/// The stored versions of each file (canonical path, and how its buffer
/// decodes), in order. The files of one repository share one discovery
/// per directory and one load of its index and `HEAD`.
pub fn read(files: &[(PathBuf, TextMeta)]) -> Vec<Read> {
	let _span = tracing::debug_span!("file_git_bases", count = files.len()).entered();
	// Each file's repository, found once per directory; a repository found
	// again through another directory (same git dir) is the same one.
	let mut repos: Vec<GitRepo> = Vec::new();
	let mut dirs: HashMap<&Path, Option<usize>> = HashMap::new();
	let owners: Vec<Option<usize>> = files
		.iter()
		.map(|(path, _)| {
			let dir = path.parent()?;
			*dirs.entry(dir).or_insert_with(|| {
				let repo = GitRepo::discover(dir)
					.inspect_err(|error| {
						tracing::warn!(path = %dir.display(), error = %error, "cannot discover file repository");
					})
					.ok()
					.flatten()?;
				let known = repos
					.iter()
					.position(|r| r.info().git_dir == repo.info().git_dir);
				Some(known.unwrap_or_else(|| {
					repos.push(repo);
					repos.len() - 1
				}))
			})
		})
		.collect();
	let mut stored: Vec<(Vec<PathBuf>, Option<Stored<'_>>)> = repos
		.iter()
		.map(|repo| {
			let stored = repo
				.stored()
				.inspect_err(|error| {
					tracing::warn!(path = %repo.info().git_dir.display(), error = %error,
					"cannot read file repository bases");
				})
				.ok();
			(watched(repo), stored)
		})
		.collect();
	files
		.iter()
		.zip(owners)
		.map(|((path, text), owner)| match owner {
			Some(i) => {
				let (files, stored) = &mut stored[i];
				Read {
					files: files.clone(),
					bases: stored.as_mut().and_then(|s| bases(s, path, *text)),
				}
			},
			None => Read::default(),
		})
		.collect()
}

/// The stored versions of the file at `path` in `stored`'s repository,
/// decoded as its buffer (`text`); `None` when untracked or too large.
fn bases(stored: &mut Stored<'_>, path: &Path, text: TextMeta) -> Option<GitBases> {
	let mut blob = |rev| {
		stored
			.blob(path, rev)
			.inspect_err(|error| {
				tracing::warn!(path = %path.display(), error = %error, "cannot read file git version");
			})
			.ok()
			.flatten()
			.filter(|b: &Vec<u8>| b.len() <= MAX_BLOB)
	};
	// Untracked (or too large): nothing to compare with, but `git add`
	// changes that.
	let index = blob(BlobRev::Index)?;
	let head = blob(BlobRev::Head);
	let (index, converted) = decode(index, text);
	let head = head.map(|h| decode(h, text).0);
	let stage = std::ptr::eq(text.encoding, UTF_8) && !text.bom && !converted && text.eol != Eol::Cr;
	Some(GitBases { index: Some(index), head, stage })
}

/// The files of `repo` whose change may change a file's stored versions.
fn watched(repo: &GitRepo) -> Vec<PathBuf> {
	let info = repo.info();
	let mut files =
		vec![info.git_dir.join("index"), info.head_path.clone(), info.common_dir.join("packed-refs")];
	if let Ok(head) = std::fs::read_to_string(&info.head_path).inspect_err(|error| {
		if error.kind() != std::io::ErrorKind::NotFound {
			tracing::warn!(path = %info.head_path.display(), error = %error,
				"cannot read repository head");
		}
	}) && let Some(name) = head.trim().strip_prefix("ref: ")
		&& !name.split('/').any(|part| part == ".." || part.is_empty())
	{
		files.push(info.common_dir.join(name));
	}
	files
}

/// `bytes` decoded as a buffer decoding as `text` does, and whether line
/// endings were converted (LF stored, CRLF checked out).
fn decode(bytes: Vec<u8>, text: TextMeta) -> (String, bool) {
	let mut s = if std::ptr::eq(text.encoding, UTF_8) {
		let s = String::from_utf8_lossy_owned(bytes);
		match s.strip_prefix('\u{feff}') {
			Some(rest) => rest.to_owned(),
			None => s,
		}
	} else {
		let rope = decode_as(&bytes, text.encoding).rope;
		rope.text(0..rope.len()).into_owned()
	};
	let converted = text.eol == Eol::CrLf && s.contains('\n') && !s.contains('\r');
	if converted {
		s = s.replace('\n', "\r\n");
	}
	(s, converted)
}

/// Stages `hunk` (a unified-diff hunk of the file at canonical `path`
/// against the index) into its repository's index.
pub fn stage(path: &Path, hunk: &str) -> Result<(), String> {
	let _span =
		tracing::debug_span!("file_git_stage", path = %path.display(), bytes = hunk.len()).entered();
	let repo = path
		.parent()
		.and_then(|dir| GitRepo::discover(dir).ok().flatten())
		.ok_or_else(|| aiden_i18n::tr!("cli.files_git.not_in_a_git_repository").into_owned())?;
	let relative = path.strip_prefix(repo.root()).map_err(|_| {
		aiden_i18n::tr!("cli.files_git.outside_the_repository_s_checkout").into_owned()
	})?;
	let name = relative
		.components()
		.map(|c| c.as_os_str().to_string_lossy())
		.collect::<Vec<_>>()
		.join("/");
	let patch = format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n{hunk}");
	let options =
		ApplyOptions { cached: true, index_path: None, reverse: false, three_way: false };
	repo
		.apply_patch(&patch, &options)
		.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
	use std::process::Command;

	use super::*;

	/// Runs `git args` in `dir`.
	fn git(dir: &Path, args: &[&str]) {
		let out = Command::new("git")
			.args(args)
			.current_dir(dir)
			.output()
			.expect("git runs");
		assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
	}

	/// A fresh repository at `root` holding `files` committed.
	fn repo(root: &Path, files: &[(&str, &str)]) {
		git(root, &["init", "-q"]);
		git(root, &["config", "user.email", "t@example.com"]);
		git(root, &["config", "user.name", "T"]);
		git(root, &["config", "core.autocrlf", "false"]);
		for (name, text) in files {
			let path = root.join(name);
			std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
			std::fs::write(path, text).expect("write");
			git(root, &["add", name]);
		}
		git(root, &["commit", "-qm", "first"]);
	}

	/// The stored versions of the one file at `path`.
	fn read_one(path: &Path, text: TextMeta) -> Read {
		read(&[(path.to_owned(), text)]).pop().expect("one read")
	}

	#[test]
	fn one_batch_reads_each_file_against_its_own_repository() {
		let dir = tempfile::tempdir().expect("temp dir");
		let root = dir.path().canonicalize().expect("canonical");
		repo(&root, &[("a.txt", "a\n"), ("src/b.txt", "b\n")]);
		// A repository nested in the checkout owns its own files.
		let inner = root.join("inner");
		std::fs::create_dir(&inner).expect("dir");
		repo(&inner, &[("c.txt", "c\n")]);
		// The index changes after the commit: a staged edit.
		std::fs::write(root.join("src/b.txt"), "B\n").expect("write");
		git(&root, &["add", "src/b.txt"]);
		std::fs::write(root.join("new.txt"), "new\n").expect("write");
		let elsewhere = tempfile::tempdir().expect("temp dir");
		let outside = elsewhere
			.path()
			.canonicalize()
			.expect("canonical")
			.join("x.txt");
		let text = TextMeta::default();
		let names = [
			root.join("a.txt"),
			root.join("src/b.txt"),
			root.join("new.txt"),
			inner.join("c.txt"),
			outside,
		];
		let files: Vec<_> = names.iter().map(|p| (p.clone(), text)).collect();
		let reads = read(&files);
		let bases: Vec<_> = reads
			.iter()
			.map(|r| {
				r.bases
					.as_ref()
					.map(|b| (b.index.as_deref(), b.head.as_deref()))
			})
			.collect();
		assert_eq!(bases, [
			Some((Some("a\n"), Some("a\n"))),
			Some((Some("B\n"), Some("b\n"))),
			None,
			Some((Some("c\n"), Some("c\n"))),
			None,
		]);
		// Each watches its own repository's index; the untracked file too.
		let outer_index = root.join(".git/index");
		assert_eq!(reads.iter().map(|r| r.files.first()).collect::<Vec<_>>(), [
			Some(&outer_index),
			Some(&outer_index),
			Some(&outer_index),
			Some(&inner.join(".git/index")),
			None,
		]);
	}

	#[test]
	fn a_staged_hunk_lands_in_the_index_and_the_bases_follow() {
		let dir = tempfile::tempdir().expect("temp dir");
		let root = dir.path().canonicalize().expect("canonical");
		repo(&root, &[("a.txt", "one\ntwo\nthree\n")]);
		let file = root.join("a.txt");
		let text = TextMeta::default();
		let read = read_one(&file, text);
		let bases = read.bases.expect("tracked");
		assert_eq!(bases.index.as_deref(), Some("one\ntwo\nthree\n"));
		assert_eq!(bases.head.as_deref(), Some("one\ntwo\nthree\n"));
		assert!(bases.stage);
		assert!(read.files.iter().any(|f| f.ends_with("index")));
		// The worktree's text differs in two places; one hunk is staged.
		stage(&file, "@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n").expect("stages");
		let bases = read_one(&file, text).bases.expect("tracked");
		assert_eq!(bases.index.as_deref(), Some("one\nTWO\nthree\n"));
		assert_eq!(bases.head.as_deref(), Some("one\ntwo\nthree\n"));
		// A hunk whose context the index no longer holds is refused.
		assert!(stage(&file, "@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n").is_err());
	}
}
