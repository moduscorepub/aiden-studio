//! Lazy gitoxide handle management for [`GitRepo`](super::GitRepo).
//!
//! Owns the single place a `gix::ThreadSafeRepository` is opened: isolated
//! from ambient `GIT_DIR`/`GIT_INDEX_FILE`-style environment overrides (the
//! wrapper always operates on the discovered repository), while still honoring
//! user/system config for identity and diff settings. Reftable repositories
//! must never be opened here — callers route those through [`super::cli`].

use gix::{
	open::{Options, Permissions, permissions},
	sec::{Permission, Trust},
};

use super::GitRepo;
use crate::error::{Error, Result};

impl GitRepo {
	/// Thread-local gitoxide repository for this checkout, opening the shared
	/// thread-safe handle on first use.
	///
	/// Errors on reftable repositories: they are unreadable in-process and
	/// every operation on them must use the CLI fallback instead.
	pub(crate) fn gix(&self) -> Result<gix::Repository> {
		if self.info().is_reftable {
			return Err(Error::backend("git open", aiden_i18n::tr!("git.reftable_fallback")));
		}
		if let Some(repo) = self.gix.get() {
			return Ok(repo.to_thread_local());
		}
		let span = tracing::debug_span!("gix_open", root = %self.root().display()).entered();
		// The discovered `.git` entry (directory, or gitfile for linked
		// worktrees and separate git dirs), never the checkout root: gix treats
		// any `*.git` path as the metadata directory itself instead of probing
		// `<path>/.git`, so a checkout named `repo.git` would fail to open. The
		// entry also keeps gix deriving the work tree from it, which the
		// resolved `git_dir` alone cannot for separate git dirs.
		let opened = open_options()
			.open(&self.info().git_entry_path)
			.map_err(|err| Error::backend("git open", err))?;
		drop(span);
		// A concurrent open may have won the race; either handle is equivalent.
		let repo = self.gix.get_or_init(move || opened);
		Ok(repo.to_thread_local())
	}
}

/// Load the persisted worktree index straight from disk, reconstructing it from
/// `HEAD^{tree}` (or an empty index when `HEAD` is unborn) if no index file
/// exists.
///
/// Reads bypass gix's shared, mtime-gated index snapshot. The cached
/// [`gix`](GitRepo::gix) handle shares one
/// `SharedFileSnapshot<gix_index::File>` across every thread-local clone and
/// only reloads it when the index file's mtime is *strictly* newer than the
/// snapshot — gix's freshness check is deliberately sub-second-racy (`gix_fs`
/// `recent_snapshot` notes it "relies on sub-section precision or else is a
/// race … up to the caller"). Cached patch application here, or `git add` in a
/// caller, writes a fresh index within the same mtime tick as the read that
/// populated the snapshot, so a later read through that snapshot would return
/// the pre-write index — e.g. a staged diff right after staging comes back
/// empty. Reading the index from disk makes write→read deterministic
/// regardless of filesystem timestamp granularity.
pub fn load_index_or_head(repo: &gix::Repository, op: &'static str) -> Result<gix::index::File> {
	match repo.open_index() {
		Ok(index) => Ok(index),
		Err(err) if index_missing(&err) => Ok(repo
			.index_or_load_from_head_or_empty()
			.map_err(|err| Error::backend(op, err))?
			.into_owned()),
		Err(err) => Err(Error::backend(op, err)),
	}
}

/// Load the persisted worktree index straight from disk, falling back to an
/// empty index (never `HEAD^{tree}`) when no index file exists.
///
/// Same snapshot-bypass rationale as [`load_index_or_head`]; the empty-index
/// fallback matches gix's [`index_or_empty`](gix::Repository::index_or_empty).
pub fn load_index_or_empty(repo: &gix::Repository, op: &'static str) -> Result<gix::index::File> {
	match repo.open_index() {
		Ok(index) => Ok(index),
		Err(err) if index_missing(&err) => Ok(repo
			.index_or_empty()
			.map_err(|err| Error::backend(op, err))?
			.into_owned_or_cloned()),
		Err(err) => Err(Error::backend(op, err)),
	}
}

/// Whether [`gix::Repository::open_index`] failed only because the index file
/// does not exist (a fresh repository, or nothing ever staged).
fn index_missing(err: &gix::Error) -> bool {
	err.downcast_any_ref::<gix::index::file::init::OpenError>()
		.is_some_and(|err| err.source.kind() == std::io::ErrorKind::NotFound)
}

/// Load the persisted worktree index straight from disk without verifying its
/// trailing checksum, falling back to an empty index when no index file
/// exists: for reads of entries that tolerate an undetected corruption, never
/// for an index that is written back.
///
/// Verification hashes the whole file with collision-detecting SHA-1, the bulk
/// of loading a large index; git replaces the index atomically through a lock
/// file, so skipping it never exposes a half-written index. Same
/// snapshot-bypass rationale as [`load_index_or_head`], and the same
/// `index.threads` setting as [`gix::Repository::open_index`].
pub fn load_index_unverified(repo: &gix::Repository, op: &'static str) -> Result<gix::index::File> {
	let thread_limit = repo
		.config_snapshot()
		.string("index.threads")
		.and_then(|value| {
			gix::config::tree::Index::THREADS
				.try_into_index_threads(value)
				.ok()
		});
	let options = gix::index::decode::Options {
		thread_limit,
		min_extension_block_in_bytes_for_threading: 0,
		..Default::default()
	};
	gix::index::File::at_or_default(repo.index_path(), repo.object_hash(), true, options)
		.map_err(|err| Error::backend(op, err))
}

/// Start a status query over an explicitly supplied index.
pub fn status_with_index<'repo>(
	repo: &'repo gix::Repository,
	op: &'static str,
	index: gix::index::File,
) -> Result<gix::status::Platform<'repo, gix::progress::Discard>> {
	Ok(repo
		.status(gix::progress::Discard)
		.map_err(|err| Error::backend(op, err))?
		.index(index.into()))
}

/// Start a status query with an index loaded directly from disk.
///
/// Supplying the index is required even after other read paths bypass the
/// shared snapshot: [`gix::Repository::status`] otherwise reacquires that same
/// mtime-gated snapshot internally.
pub fn status_with_fresh_index<'repo>(
	repo: &'repo gix::Repository,
	op: &'static str,
) -> Result<gix::status::Platform<'repo, gix::progress::Discard>> {
	status_with_index(repo, op, load_index_or_empty(repo, op)?)
}

/// Open options for repositories the agent operates on.
///
/// - Environment: deny `GIT_*` location/object overrides — operations bind to
///   the discovered repository, mirroring the env-stripping the subprocess
///   wrapper performed. Home/XDG stay allowed so user config resolves, and so
///   do the variables in no other category (`TERM`, `EDITOR`).
/// - Config: user/system/git config allowed (identity, diff drivers), without
///   ever executing the git binary for its install-prefix config.
/// - Trust: full. This is a local dev tool operating on the user's own
///   checkout; ownership quarantine would only reject repos the user already
///   chose to work in.
fn open_options() -> Options {
	Options::default()
		.permissions(Permissions {
			env:        permissions::Environment {
				xdg_config_home: Permission::Allow,
				home:            Permission::Allow,
				http_transport:  Permission::Deny,
				identity:        Permission::Allow,
				objects:         Permission::Deny,
				git_prefix:      Permission::Deny,
				ssh_prefix:      Permission::Deny,
				other:           Permission::Allow,
			},
			config:     permissions::Config::all(),
			attributes: permissions::Attributes::all(),
		})
		.with(Trust::Full)
}
