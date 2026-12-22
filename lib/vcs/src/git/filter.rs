//! Conversion between worktree bytes and their stored blob form.
//!
//! Git never compares or patches raw worktree bytes against objects: content
//! passes through the clean/smudge pipeline (`core.autocrlf`, `eol`/`text`
//! attributes, `ident`, filter drivers) first. Skipping it makes every CRLF
//! checkout under `core.autocrlf=true` — the Git for Windows default — fail to
//! take an LF patch.

use std::{collections::BTreeSet, io::Read, path::Path};

use gix::{
	bstr::ByteSlice,
	filter::plumbing::{
		driver::apply::Delay,
		pipeline::convert::{ToGitOutcome, ToWorktreeOutcome, to_worktree},
	},
};

use crate::error::{Error, Result};

/// The clean/smudge pipeline of one repository with `git apply` semantics,
/// for patch application to the worktree ([`super::GitRepo::apply_patch`]).
pub struct WorktreeFilter<'repo> {
	pipeline: gix::filter::Pipeline<'repo>,
	/// Index consulted by the safer-autocrlf rule (a path whose index blob
	/// already contains CR keeps its CRLFs); empty, so line endings are
	/// renormalized unconditionally, as `git apply` does.
	index:    gix::index::State,
	/// Paths read verbatim, as `git apply` does (`CONV_EOL_KEEP_CRLF`) when a
	/// patch's preimage itself carries CRLF line endings.
	verbatim: BTreeSet<String>,
	/// Operation named in errors.
	op:       &'static str,
}

impl<'repo> WorktreeFilter<'repo> {
	/// Filter with `git apply` semantics: line endings are renormalized
	/// regardless of what the index holds.
	///
	/// # Errors
	/// The repository's attributes or filter configuration cannot be read.
	pub fn renormalizing(repo: &'repo gix::Repository, op: &'static str) -> Result<Self> {
		let (pipeline, _) = repo
			.filter_pipeline(None)
			.map_err(|err| Error::backend(op, err))?;
		let index = gix::index::State::new(repo.object_hash());
		Ok(Self { pipeline, index, verbatim: BTreeSet::new(), op })
	}

	/// Read `paths` without clean conversion.
	pub fn keep_verbatim(&mut self, paths: BTreeSet<String>) {
		self.verbatim = paths;
	}

	/// Convert worktree `bytes` found at repo-relative `path` to blob content.
	///
	/// # Errors
	/// A filter driver failed, or its output could not be read.
	pub fn worktree_to_git(&mut self, path: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
		if self.verbatim.contains(path) {
			return Ok(bytes);
		}
		let converted = match self
			.pipeline
			.convert_to_git(bytes.as_slice(), Path::new(path), &self.index)
			.map_err(|err| Error::backend(self.op, err))?
		{
			ToGitOutcome::Unchanged(_) => None,
			ToGitOutcome::Buffer(buf) => Some(buf.to_vec()),
			ToGitOutcome::Process(mut read) => {
				let mut out = Vec::new();
				read.read_to_end(&mut out)?;
				Some(out)
			},
		};
		Ok(converted.unwrap_or(bytes))
	}

	/// Convert blob `bytes` destined for repo-relative `path` to worktree
	/// content.
	///
	/// # Errors
	/// A filter driver failed, or its output could not be read.
	pub fn git_to_worktree(&mut self, path: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
		let converted = match self
			.pipeline
			.convert_to_worktree(&bytes, path.as_bytes().as_bstr(), to_worktree::Options {
				can_delay: Delay::Forbid,
				..Default::default()
			})
			.map_err(|err| Error::backend(self.op, err))?
		{
			ToWorktreeOutcome::Unchanged(_) => None,
			ToWorktreeOutcome::Buffer(buf) => Some(buf.to_vec()),
			mut outcome @ ToWorktreeOutcome::Process(_) => {
				let mut out = Vec::new();
				outcome.read_to_end(&mut out)?;
				Some(out)
			},
		};
		Ok(converted.unwrap_or(bytes))
	}
}
