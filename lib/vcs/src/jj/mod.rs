//! Jujutsu workspace discovery: a pure filesystem walk (`.jj/repo` presence,
//! including the file indirection non-default workspaces use), cheap enough
//! for synchronous render paths.

use std::path::{Path, PathBuf};

use crate::error::Result;

/// A discovered Jujutsu workspace.
#[derive(Debug)]
pub struct JjWorkspace {
	root: PathBuf,
}

impl JjWorkspace {
	/// Discover the workspace containing `dir` by walking toward the root.
	/// Returns `Ok(None)` when `dir` is not inside a Jujutsu workspace.
	pub fn discover(dir: &Path) -> Result<Option<Self>> {
		let _span = tracing::trace_span!("discover_jj", dir = %dir.display()).entered();
		let start = std::path::absolute(dir)?;
		let mut current = start.as_path();
		loop {
			if is_workspace_root(current) {
				return Ok(Some(Self { root: current.to_owned() }));
			}
			match current.parent() {
				Some(parent) => current = parent,
				None => return Ok(None),
			}
		}
	}

	/// Workspace root: the directory containing `.jj`.
	pub fn root(&self) -> &Path {
		&self.root
	}
}

/// Whether `root` holds a workspace. jj marks one via `.jj/repo`: a directory
/// in the default workspace, or a FILE (created by `jj workspace add`) whose
/// non-empty contents are a path — relative to `.jj` — to the default
/// workspace's repo dir.
fn is_workspace_root(root: &Path) -> bool {
	let repo_path = root.join(".jj").join("repo");
	let Ok(meta) = std::fs::metadata(&repo_path) else {
		return false;
	};
	if meta.is_dir() {
		return true;
	}
	meta.is_file()
		&& std::fs::read_to_string(&repo_path).is_ok_and(|target| !target.trim().is_empty())
}
