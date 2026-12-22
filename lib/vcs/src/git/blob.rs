//! Stored file contents: [`Stored::blob`] reads a file as committed at
//! `HEAD` or as staged in the index, for gutter diffs against the working
//! copy. One [`GitRepo::stored`] reads any number of files against one load
//! of the index and one resolution of `HEAD`.
//!
//! The bytes are the stored (clean) form: worktree conversions (line-ending
//! filters, `ident`, LFS smudging) are not applied, and no filter process
//! ever runs. Only regular files (plain or executable) have contents here;
//! symlinks, submodules and directories read as absent.

use std::path::{Component, Path};

use gix::{
	ObjectId,
	bstr::{BString, ByteSlice},
};

use super::{GitRepo, open::load_index_unverified};
use crate::{
	error::{Error, Result},
	types::BlobRev,
};

/// A repository's stored file versions as of one moment.
///
/// The index is read fresh from disk and `HEAD` resolved on the first
/// [`blob`](Self::blob) of each kind, then reused for every later file, so
/// reading many files costs one index load. Take a new one to see later
/// changes.
pub struct Stored<'a> {
	git:   &'a GitRepo,
	repo:  gix::Repository,
	/// The index, once a [`BlobRev::Index`] read loaded it.
	index: Option<gix::index::File>,
	/// `HEAD`'s tree (the empty tree when unborn), once a [`BlobRev::Head`]
	/// read resolved it.
	head:  Option<ObjectId>,
}

impl GitRepo {
	/// Reads stored file versions ([`Stored::blob`]). Errors on reftable
	/// repositories, like every other in-process read.
	pub fn stored(&self) -> Result<Stored<'_>> {
		Ok(Stored { git: self, repo: self.gix()?, index: None, head: None })
	}
}

impl Stored<'_> {
	/// The contents of the file at `path` (absolute, or relative to the
	/// checkout root) at `rev`; `None` when it is untracked there, not a
	/// regular file, outside the checkout, or `HEAD` is unborn.
	///
	/// [`BlobRev::Index`] gives "ours" (stage 2) during a merge conflict. The
	/// index's trailing checksum is not verified: it only locates blobs.
	pub fn blob(&mut self, path: &Path, rev: BlobRev) -> Result<Option<Vec<u8>>> {
		let Some(relative) = self.git.repo_path(path) else {
			return Ok(None);
		};
		let repo = &self.repo;
		let id = match rev {
			BlobRev::Head => {
				let context = "git show HEAD:<path>";
				let tree_id = if let Some(id) = self.head {
					id
				} else {
					let id = repo
						.head_tree_id_or_empty()
						.map_err(|err| Error::backend(context, err))?
						.detach();
					*self.head.insert(id)
				};
				let tree = repo
					.find_tree(tree_id)
					.map_err(|err| Error::backend(context, err))?;
				let entry = tree
					.lookup_entry(relative.split(|&b| b == b'/'))
					.map_err(|err| Error::backend(context, err))?;
				match entry {
					Some(entry) if entry.mode().is_blob() => entry.object_id(),
					_ => return Ok(None),
				}
			},
			BlobRev::Index => {
				let index = match self.index.take() {
					Some(index) => index,
					None => load_index_unverified(repo, "git show :<path>")?,
				};
				match self.index.insert(index).entry_by_path(relative.as_bstr()) {
					Some(entry)
						if entry
							.mode
							.to_tree_entry_mode()
							.is_some_and(|mode| mode.is_blob()) =>
					{
						entry.id
					},
					_ => return Ok(None),
				}
			},
		};
		let blob = repo
			.find_blob(id)
			.map_err(|err| Error::backend("git cat-file blob", err))?;
		Ok(Some(blob.detach().data))
	}
}

impl GitRepo {
	/// `path` as the slash-separated, root-relative path git stores; `None`
	/// outside the checkout or through `..`.
	fn repo_path(&self, path: &Path) -> Option<BString> {
		let relative = if path.is_absolute() {
			if let Ok(relative) = path.strip_prefix(self.root()) {
				relative.to_owned()
			} else {
				// A symlinked spelling of the checkout (`/tmp` → `/private/tmp`):
				// compare canonical forms, through the parent in case the file
				// itself is gone.
				let root = self.root().canonicalize().ok()?;
				let parent = path.parent()?.canonicalize().ok()?;
				parent
					.join(path.file_name()?)
					.strip_prefix(root)
					.ok()?
					.to_owned()
			}
		} else {
			path.to_owned()
		};
		let mut out = BString::default();
		for component in relative.components() {
			match component {
				Component::Normal(name) => {
					if !out.is_empty() {
						out.push(b'/');
					}
					out.extend_from_slice(gix::path::os_str_into_bstr(name).ok()?);
				},
				Component::CurDir => {},
				_ => return None,
			}
		}
		(!out.is_empty()).then_some(out)
	}
}

#[cfg(test)]
mod tests {
	use std::{fs, path::Path, process::Command};

	use super::*;

	fn git(dir: &Path, args: &[&str]) {
		let output = Command::new("git")
			.args(args)
			.current_dir(dir)
			.output()
			.expect("run git");
		assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
	}

	fn fixture() -> tempfile::TempDir {
		let dir = tempfile::tempdir().expect("tempdir");
		git(dir.path(), &["init", "-q", "-b", "main"]);
		git(dir.path(), &["config", "user.name", "Blob Test"]);
		git(dir.path(), &["config", "user.email", "blob@example.com"]);
		// Store exactly what is written, whatever the user's global config.
		git(dir.path(), &["config", "core.autocrlf", "false"]);
		dir
	}

	#[test]
	fn head_index_and_worktree_versions_are_told_apart() {
		let dir = fixture();
		let root = dir.path();
		fs::create_dir(root.join("src")).unwrap();
		fs::write(root.join("src/a.txt"), "committed\n").unwrap();
		git(root, &["add", "."]);
		git(root, &["commit", "-qm", "one"]);
		fs::write(root.join("src/a.txt"), "staged\n").unwrap();
		git(root, &["add", "src/a.txt"]);
		fs::write(root.join("src/a.txt"), "working\n").unwrap();
		fs::write(root.join("new.txt"), "untracked\n").unwrap();
		let repo = GitRepo::require(root).unwrap();
		let mut stored = repo.stored().unwrap();

		let a = root.join("src/a.txt");
		assert_eq!(stored.blob(&a, BlobRev::Head).unwrap().as_deref(), Some(&b"committed\n"[..]));
		assert_eq!(stored.blob(&a, BlobRev::Index).unwrap().as_deref(), Some(&b"staged\n"[..]));
		// Relative paths name the same file.
		assert_eq!(
			stored
				.blob(Path::new("src/a.txt"), BlobRev::Head)
				.unwrap()
				.as_deref(),
			Some(&b"committed\n"[..])
		);
		// Untracked, missing, a directory, outside the checkout: absent.
		for path in [
			root.join("new.txt"),
			root.join("nope.txt"),
			root.join("src"),
			root.join("../elsewhere.txt"),
		] {
			assert_eq!(stored.blob(&path, BlobRev::Head).unwrap(), None, "{path:?}");
			assert_eq!(stored.blob(&path, BlobRev::Index).unwrap(), None, "{path:?}");
		}
		// Staging the new file makes it exist in the index only.
		git(root, &["add", "new.txt"]);
		let mut stored = repo.stored().unwrap();
		assert_eq!(
			stored
				.blob(&root.join("new.txt"), BlobRev::Index)
				.unwrap()
				.as_deref(),
			Some(&b"untracked\n"[..])
		);
		assert_eq!(stored.blob(&root.join("new.txt"), BlobRev::Head).unwrap(), None);
	}

	#[test]
	fn an_unborn_head_has_no_blobs_but_the_index_does() {
		let dir = fixture();
		fs::write(dir.path().join("a.txt"), "first\n").unwrap();
		git(dir.path(), &["add", "a.txt"]);
		let repo = GitRepo::require(dir.path()).unwrap();
		let mut stored = repo.stored().unwrap();
		let a = dir.path().join("a.txt");
		assert_eq!(stored.blob(&a, BlobRev::Head).unwrap(), None);
		assert_eq!(stored.blob(&a, BlobRev::Index).unwrap().as_deref(), Some(&b"first\n"[..]));
	}

	#[test]
	fn deleted_files_keep_their_stored_versions_and_bytes_are_raw() {
		let dir = fixture();
		let root = dir.path();
		// CRLF and invalid UTF-8 come back byte for byte.
		let bytes = b"one\r\ntwo\xff\n";
		fs::write(root.join("raw.bin"), bytes).unwrap();
		git(root, &["add", "."]);
		git(root, &["commit", "-qm", "raw"]);
		fs::remove_file(root.join("raw.bin")).unwrap();
		let repo = GitRepo::require(root).unwrap();
		let mut stored = repo.stored().unwrap();
		assert_eq!(
			stored
				.blob(&root.join("raw.bin"), BlobRev::Head)
				.unwrap()
				.as_deref(),
			Some(&bytes[..])
		);
		assert_eq!(
			stored
				.blob(&root.join("raw.bin"), BlobRev::Index)
				.unwrap()
				.as_deref(),
			Some(&bytes[..])
		);
	}

	#[cfg(unix)]
	#[test]
	fn symlinks_are_not_file_contents() {
		let dir = fixture();
		let root = dir.path();
		fs::write(root.join("target.txt"), "t\n").unwrap();
		std::os::unix::fs::symlink("target.txt", root.join("link")).unwrap();
		git(root, &["add", "."]);
		git(root, &["commit", "-qm", "link"]);
		let repo = GitRepo::require(root).unwrap();
		let mut stored = repo.stored().unwrap();
		assert_eq!(stored.blob(&root.join("link"), BlobRev::Head).unwrap(), None);
		assert_eq!(stored.blob(&root.join("link"), BlobRev::Index).unwrap(), None);
	}
}
