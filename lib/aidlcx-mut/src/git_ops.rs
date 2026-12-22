//! Real Git CLI bare-repository operations and zero-checkout intent syncing.
//!
//! Uses isolated `GIT_INDEX_FILE` plumbing, `git merge-tree --write-tree`,
//! non-destructive conflict side-branching, and linked Construction worktrees.
//! Zero mocks: every operation executes the real `git` CLI against local
//! repositories without ever modifying global `~/.gitconfig`.

use std::{
	collections::BTreeMap,
	fs,
	io::Write as _,
	path::{Path, PathBuf},
	process::{Command, Stdio},
};

use aiden_aidlcx_view::{WriteMode, discover_workspace};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tempfile::tempdir;

use crate::events::{
	Actor, MutError, is_forbidden_secret_filename, record_conflict, resolve_existing_intent_dir,
	validate_identifier,
};

/// Outcome of syncing `aidlcx/active/<intent_id>` onto
/// `refs/heads/intent/<intent_id>` without moving the repository's checked-out
/// `HEAD` branch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConflictSyncResult {
	/// Local active intent matches the last synced tree; no empty commit minted.
	NoOp {
		/// Target intent branch (`intent/<intent_id>`).
		branch:     String,
		/// Unchanged commit SHA.
		commit_sha: String,
	},
	/// Clean fast-forward push to `origin/intent/<intent_id>`.
	Synced {
		/// Target intent branch (`intent/<intent_id>`).
		branch:     String,
		/// Newly pushed commit SHA.
		commit_sha: String,
	},
	/// Concurrent disjoint edits auto-merged in memory via `git merge-tree`.
	MergedAndSynced {
		/// Target intent branch (`intent/<intent_id>`).
		branch:     String,
		/// Two-parent merge commit SHA pushed to `origin`.
		commit_sha: String,
	},
	/// Diverging same-line edits preserved non-destructively on
	/// `intent-conflict/*` with zero bytes lost and `CONFLICT_DETECTED`
	/// broadcast to the intent shard.
	PreservedConflictBranch {
		/// Non-destructive conflict branch
		/// (`intent-conflict/<intent_id>/<stamp>`).
		branch:            String,
		/// Commit SHA on the conflict branch containing 100% of local bytes.
		local_commit_sha:  String,
		/// Competing remote tip SHA on `intent/<intent_id>`.
		remote_tip_sha:    String,
		/// Conflicting paths reported by `git merge-tree`.
		conflicting_files: Vec<String>,
	},
}

impl ConflictSyncResult {
	/// Returns the branch produced or updated by this sync operation.
	#[must_use]
	pub fn branch(&self) -> &str {
		match self {
			Self::NoOp { branch, .. }
			| Self::Synced { branch, .. }
			| Self::MergedAndSynced { branch, .. }
			| Self::PreservedConflictBranch { branch, .. } => branch,
		}
	}

	/// Returns `true` when sync diverged into a non-destructive conflict branch.
	#[must_use]
	pub const fn is_conflict(&self) -> bool {
		matches!(self, Self::PreservedConflictBranch { .. })
	}
}

/// Receipt returned after attaching a linked Construction Git worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedWorktreeReceipt {
	/// Owning intent slug.
	pub intent_id:     String,
	/// Construction unit identifier.
	pub unit_id:       String,
	/// Created worktree branch (`intent/<intent_id>-<unit_id>`).
	pub branch:        String,
	/// Filesystem path of the linked worktree.
	pub worktree_path: PathBuf,
	/// Resolved commit SHA checked out in the linked worktree.
	pub head_commit:   String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncWatermark {
	intent_id:            String,
	base_sync_commit_sha: String,
	last_synced_at_iso:   String,
}

struct GitOutput {
	status: i32,
	stdout: String,
	stderr: String,
}

/// Initializes a real bare Git remote repository with default branch `main`.
pub fn init_bare_remote(path: &Path) -> Result<PathBuf, MutError> {
	fs::create_dir_all(path)?;
	let out = run_git(path, &["init", "--bare", "--initial-branch=main"], &[], None)?;
	if out.status != 0 {
		return Err(MutError::Git(format!(
			"git init --bare failed in {}: {}",
			path.display(),
			out.stderr.trim()
		)));
	}
	Ok(path.to_path_buf())
}

/// Clones `remote` into `dst` and sets repository-local `user.name`,
/// `user.email`, and `commit.gpgsign = false` strictly inside `dst` (never
/// touching global Git config).
pub fn clone_worktree(
	remote: &Path,
	dst: &Path,
	actor_name: &str,
	actor_email: &str,
) -> Result<PathBuf, MutError> {
	if let Some(parent) = dst.parent() {
		fs::create_dir_all(parent)?;
	}
	let parent = dst.parent().unwrap_or_else(|| Path::new("."));
	let remote_str = remote.to_string_lossy();
	let dst_str = dst.to_string_lossy();
	let out = run_git(parent, &["clone", remote_str.as_ref(), dst_str.as_ref()], &[], None)?;
	if out.status != 0 {
		return Err(MutError::Git(format!("git clone failed: {}", out.stderr.trim())));
	}

	for (key, val) in [
		("user.name", actor_name),
		("user.email", actor_email),
		("commit.gpgsign", "false"),
		("tag.gpgsign", "false"),
	] {
		let cfg = run_git(dst, &["config", "--local", key, val], &[], None)?;
		if cfg.status != 0 {
			return Err(MutError::Git(format!(
				"git config --local {key} failed: {}",
				cfg.stderr.trim()
			)));
		}
	}
	Ok(dst.to_path_buf())
}

/// Seeds an initial commit on `main` (ignoring `aidlcx/active/` and
/// `aidlcx/.local/`) and pushes `origin main` so zero-checkout intent branches
/// have a shared base commit.
pub fn seed_initial_main_commit(repo: &Path) -> Result<String, MutError> {
	let gitignore = repo.join(".gitignore");
	if !gitignore.exists() {
		fs::write(&gitignore, "aidlcx/active/\naidlcx/.local/\n.worktrees/\n")?;
	}
	let readme = repo.join("README.md");
	if !readme.exists() {
		fs::write(&readme, "# Aiden Studio Team Workspace\n")?;
	}

	let branch_out = run_git(repo, &["symbolic-ref", "HEAD", "refs/heads/main"], &[], None)?;
	if branch_out.status != 0 {
		return Err(MutError::Git(format!("git symbolic-ref HEAD failed: {}", branch_out.stderr)));
	}
	let add = run_git(repo, &["add", ".gitignore", "README.md"], &[], None)?;
	if add.status != 0 {
		return Err(MutError::Git(format!("git add failed: {}", add.stderr)));
	}
	let commit = run_git(
		repo,
		&["-c", "commit.gpgsign=false", "commit", "-m", "chore: initialize workspace main"],
		&[],
		None,
	)?;
	if commit.status != 0 {
		return Err(MutError::Git(format!("git commit failed: {}", commit.stderr)));
	}
	let push = run_git(repo, &["push", "-u", "origin", "main"], &[], None)?;
	if push.status != 0 {
		return Err(MutError::Git(format!("git push origin main failed: {}", push.stderr)));
	}
	rev_parse(repo, "HEAD")
}

/// Returns the currently checked-out branch name (`HEAD`) of `repo`.
pub fn current_head_branch(repo: &Path) -> Result<String, MutError> {
	let out = run_git(repo, &["symbolic-ref", "--short", "HEAD"], &[], None)?;
	if out.status != 0 {
		return Err(MutError::Git(format!(
			"git symbolic-ref --short HEAD failed: {}",
			out.stderr.trim()
		)));
	}
	Ok(out.stdout.trim().to_owned())
}

/// Fetches `refs/heads/intent/<intent_id>` from `origin` and materializes its
/// files into `aidlcx/active/<intent_id>/` without moving `HEAD` off `main`.
pub fn pull_intent_branch_no_head_move(repo: &Path, intent_id: &str) -> Result<String, MutError> {
	validate_identifier(intent_id)?;
	let branch = format!("intent/{intent_id}");
	let refspec = format!("refs/heads/{branch}:refs/remotes/origin/{branch}");
	let fetch = run_git(repo, &["fetch", "origin", &refspec], &[], None)?;
	if fetch.status != 0 {
		return Err(MutError::Git(format!(
			"git fetch origin {branch} failed: {}",
			fetch.stderr.trim()
		)));
	}
	let remote_sha = rev_parse(repo, &format!("refs/remotes/origin/{branch}"))?;
	let (root_name, _) = discover_workspace(repo);
	materialize_commit_files(repo, &root_name, intent_id, &remote_sha)?;
	write_watermark(repo, &root_name, intent_id, &remote_sha)?;
	let _ = run_git(repo, &["update-ref", &format!("refs/heads/{branch}"), &remote_sha], &[], None);
	Ok(remote_sha)
}

fn materialize_commit_files(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	commit_sha: &str,
) -> Result<(), MutError> {
	let prefix = format!("{root_name}/intents/{intent_id}");
	let active_dir = repo.join(root_name).join("active").join(intent_id);
	fs::create_dir_all(active_dir.join("events"))?;
	fs::create_dir_all(active_dir.join("inception"))?;

	let tree_files = list_tree_files(repo, commit_sha, &prefix)?;
	for (rel, blob_sha) in tree_files {
		let blob = run_git_bytes(repo, &["cat-file", "blob", &blob_sha])?;
		let dst = active_dir.join(&rel);
		if let Some(parent) = dst.parent() {
			fs::create_dir_all(parent)?;
		}
		fs::write(&dst, blob)?;
	}
	Ok(())
}

/// Commits `aidlcx/active/<intent_id>` changes onto
/// `refs/heads/intent/<intent_id>` and pushes to `origin` WITHOUT moving the
/// checked-out `HEAD` branch off `main`.
///
/// On push rejection:
/// 1. Fetches the competing tip and runs an in-memory `git merge-tree
///    --write-tree`.
/// 2. If disjoint edits merge cleanly, mints a two-parent merge commit and
///    pushes.
/// 3. If a true same-line conflict occurs, preserves 100% of local bytes on a
///    non-destructive `intent-conflict/<intent_id>/<stamp>` branch on `origin`
///    and broadcasts `CONFLICT_DETECTED` in the actor's disjoint event shard.
pub fn sync_intent_branch_no_head_move(
	repo: &Path,
	intent_id: &str,
) -> Result<ConflictSyncResult, MutError> {
	validate_identifier(intent_id)?;
	let intent_dir = resolve_existing_intent_dir(repo, intent_id)?;
	let (root_name, _) = discover_workspace(repo);
	let branch = format!("intent/{intent_id}");
	let actor = read_local_git_actor(repo);

	let base_parent_sha = resolve_base_parent_sha(repo, &root_name, intent_id, &branch)?;
	let built = build_intent_commit(
		repo,
		&root_name,
		intent_id,
		&intent_dir,
		&base_parent_sha,
		&actor,
		&format!("aidlcx(sync): update {intent_id}"),
	)?;
	if !built.changed {
		return Ok(ConflictSyncResult::NoOp { branch, commit_sha: base_parent_sha });
	}

	let local_commit_sha = built.commit_sha;
	let push = run_git(
		repo,
		&["push", "origin", &format!("{local_commit_sha}:refs/heads/{branch}")],
		&[],
		None,
	)?;
	if push.status == 0 {
		update_local_tracking_refs(repo, &root_name, intent_id, &branch, &local_commit_sha)?;
		return Ok(ConflictSyncResult::Synced { branch, commit_sha: local_commit_sha });
	}

	// Non-fast-forward conflict: fetch remote tip and attempt in-memory 3-way
	// ORT merge.
	let fetch = run_git(
		repo,
		&["fetch", "origin", &format!("refs/heads/{branch}:refs/remotes/origin/{branch}")],
		&[],
		None,
	)?;
	if fetch.status != 0 {
		return Err(MutError::Git(format!(
			"git fetch origin {branch} failed after push rejection: {}",
			fetch.stderr.trim()
		)));
	}
	let remote_tip_sha = rev_parse(repo, &format!("refs/remotes/origin/{branch}"))?;
	let merge = merge_trees_in_memory(repo, &base_parent_sha, &remote_tip_sha, &local_commit_sha)?;

	if let Some(merged_tree) = merge.clean_tree_sha {
		let merge_commit = commit_tree(
			repo,
			&merged_tree,
			&[&remote_tip_sha, &local_commit_sha],
			&actor,
			&format!("aidlcx(sync): auto-merge concurrent updates for {intent_id}"),
		)?;
		let retry_push = run_git(
			repo,
			&["push", "origin", &format!("{merge_commit}:refs/heads/{branch}")],
			&[],
			None,
		)?;
		if retry_push.status == 0 {
			materialize_commit_files(repo, &root_name, intent_id, &merge_commit)?;
			update_local_tracking_refs(repo, &root_name, intent_id, &branch, &merge_commit)?;
			return Ok(ConflictSyncResult::MergedAndSynced { branch, commit_sha: merge_commit });
		}
	}

	// True same-line content conflict: preserve 100% of local bytes on a
	// non-destructive `intent-conflict/<intent_id>/<stamp>` branch!
	let stamp = Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
	let short = &local_commit_sha[..8.min(local_commit_sha.len())];
	let conflict_branch = format!("intent-conflict/{intent_id}/{stamp}-{short}");
	let side_push = run_git(
		repo,
		&["push", "origin", &format!("{local_commit_sha}:refs/heads/{conflict_branch}")],
		&[],
		None,
	)?;
	if side_push.status != 0 {
		return Err(MutError::Git(format!(
			"failed pushing non-destructive conflict branch {conflict_branch}: {}",
			side_push.stderr.trim()
		)));
	}
	let _ = run_git(
		repo,
		&["update-ref", &format!("refs/heads/{conflict_branch}"), &local_commit_sha],
		&[],
		None,
	);

	// Append `CONFLICT_DETECTED` to this actor's disjoint shard and broadcast it
	// on top of `remote_tip_sha` without touching any conflicting contract file.
	let receipt = record_conflict(
		repo,
		WriteMode::InteractiveWrite,
		intent_id,
		&actor,
		&conflict_branch,
		&remote_tip_sha,
		&local_commit_sha,
		&merge.conflicting_files,
	)?;
	let shard_rel = receipt
		.shard_path
		.strip_prefix(&intent_dir)
		.unwrap_or(&receipt.shard_path)
		.to_string_lossy()
		.replace('\\', "/");
	if let Ok(notify_commit) = commit_single_shard_onto(
		repo,
		&root_name,
		intent_id,
		&remote_tip_sha,
		&shard_rel,
		&receipt.shard_path,
		&actor,
		&format!("aidlcx(conflict): preserve {conflict_branch}"),
	) {
		let _ = run_git(
			repo,
			&["push", "origin", &format!("{notify_commit}:refs/heads/{branch}")],
			&[],
			None,
		);
		let _ = update_local_tracking_refs(repo, &root_name, intent_id, &branch, &notify_commit);
	}

	Ok(ConflictSyncResult::PreservedConflictBranch {
		branch: conflict_branch,
		local_commit_sha,
		remote_tip_sha,
		conflicting_files: merge.conflicting_files,
	})
}

/// Attaches a real linked Git worktree for `unit_id` via
/// `git worktree add -b intent/<intent_id>-<unit_id> <wt_path>` without
/// altering the parent repository's checked-out branch.
pub fn attach_unit_worktree(
	repo: &Path,
	intent_id: &str,
	unit_id: &str,
	wt_path: &Path,
) -> Result<LinkedWorktreeReceipt, MutError> {
	validate_identifier(intent_id)?;
	validate_identifier(unit_id)?;
	if let Some(parent) = wt_path.parent() {
		fs::create_dir_all(parent)?;
	}

	let branch = format!("intent/{intent_id}-{unit_id}");
	let wt_str = wt_path.to_string_lossy();
	let out = run_git(repo, &["worktree", "add", "-b", &branch, wt_str.as_ref()], &[], None)?;
	if out.status != 0 {
		return Err(MutError::Git(format!(
			"git worktree add -b {branch} {} failed: {}",
			wt_path.display(),
			out.stderr.trim()
		)));
	}
	let head_commit = rev_parse(wt_path, "HEAD")?;
	Ok(LinkedWorktreeReceipt {
		intent_id: intent_id.to_owned(),
		unit_id: unit_id.to_owned(),
		branch,
		worktree_path: wt_path.to_path_buf(),
		head_commit,
	})
}

struct BuiltCommit {
	commit_sha: String,
	changed:    bool,
}

fn build_intent_commit(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	intent_dir: &Path,
	parent_sha: &str,
	actor: &Actor,
	message: &str,
) -> Result<BuiltCommit, MutError> {
	let prefix = format!("{root_name}/intents/{intent_id}");
	let outbound = collect_outbound_files(intent_dir)?;

	let tmp = tempdir()?;
	let idx_path = tmp.path().join("index");
	let idx_str = idx_path.to_string_lossy().into_owned();
	let idx_env = [("GIT_INDEX_FILE", idx_str.as_str())];

	let read_tree = run_git(repo, &["read-tree", parent_sha], &idx_env, None)?;
	if read_tree.status != 0 {
		return Err(MutError::Git(format!("git read-tree failed: {}", read_tree.stderr.trim())));
	}

	// Remove prior entries under `<root>/intents/<intent_id>/` so deletions
	// propagate.
	let existing = list_tree_files(repo, parent_sha, &prefix)?;
	if !existing.is_empty() {
		let mut stdin_buf = String::new();
		for rel in existing.keys() {
			stdin_buf.push_str(&prefix);
			stdin_buf.push('/');
			stdin_buf.push_str(rel);
			stdin_buf.push('\n');
		}
		let rm = run_git(
			repo,
			&["update-index", "--force-remove", "--stdin"],
			&idx_env,
			Some(stdin_buf.as_bytes()),
		)?;
		if rm.status != 0 {
			return Err(MutError::Git(format!(
				"git update-index --force-remove failed: {}",
				rm.stderr.trim()
			)));
		}
	}

	let mut index_info = String::new();
	for (rel, path) in outbound {
		let bytes = fs::read(&path)?;
		let hashed = run_git(repo, &["hash-object", "-w", "--stdin"], &[], Some(&bytes))?;
		if hashed.status != 0 {
			return Err(MutError::Git(format!(
				"git hash-object failed for {rel}: {}",
				hashed.stderr.trim()
			)));
		}
		let blob_sha = hashed.stdout.trim();
		index_info.push_str("100644 ");
		index_info.push_str(blob_sha);
		index_info.push('\t');
		index_info.push_str(&prefix);
		index_info.push('/');
		index_info.push_str(&rel);
		index_info.push('\n');
	}
	if !index_info.is_empty() {
		let upd =
			run_git(repo, &["update-index", "--index-info"], &idx_env, Some(index_info.as_bytes()))?;
		if upd.status != 0 {
			return Err(MutError::Git(format!(
				"git update-index --index-info failed: {}",
				upd.stderr.trim()
			)));
		}
	}

	let wt = run_git(repo, &["write-tree"], &idx_env, None)?;
	if wt.status != 0 {
		return Err(MutError::Git(format!("git write-tree failed: {}", wt.stderr.trim())));
	}
	let tree_sha = wt.stdout.trim().to_owned();
	let parent_tree = rev_parse(repo, &format!("{parent_sha}^{{tree}}"))?;
	if tree_sha == parent_tree {
		return Ok(BuiltCommit { commit_sha: parent_sha.to_owned(), changed: false });
	}

	let commit_sha = commit_tree(repo, &tree_sha, &[parent_sha], actor, message)?;
	Ok(BuiltCommit { commit_sha, changed: true })
}

fn commit_single_shard_onto(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	parent_sha: &str,
	shard_rel: &str,
	shard_path: &Path,
	actor: &Actor,
	message: &str,
) -> Result<String, MutError> {
	let tmp = tempdir()?;
	let idx_path = tmp.path().join("index");
	let idx_str = idx_path.to_string_lossy().into_owned();
	let idx_env = [("GIT_INDEX_FILE", idx_str.as_str())];

	let rt = run_git(repo, &["read-tree", parent_sha], &idx_env, None)?;
	if rt.status != 0 {
		return Err(MutError::Git(format!("git read-tree failed: {}", rt.stderr.trim())));
	}
	let bytes = fs::read(shard_path)?;
	let hashed = run_git(repo, &["hash-object", "-w", "--stdin"], &[], Some(&bytes))?;
	if hashed.status != 0 {
		return Err(MutError::Git(format!("git hash-object failed: {}", hashed.stderr.trim())));
	}
	let blob_sha = hashed.stdout.trim();
	let target = format!("{root_name}/intents/{intent_id}/{shard_rel}");
	let line = format!("100644 {blob_sha}\t{target}\n");
	let upd = run_git(repo, &["update-index", "--index-info"], &idx_env, Some(line.as_bytes()))?;
	if upd.status != 0 {
		return Err(MutError::Git(format!("git update-index failed: {}", upd.stderr.trim())));
	}
	let wt = run_git(repo, &["write-tree"], &idx_env, None)?;
	if wt.status != 0 {
		return Err(MutError::Git(format!("git write-tree failed: {}", wt.stderr.trim())));
	}
	commit_tree(repo, wt.stdout.trim(), &[parent_sha], actor, message)
}

struct MergeTreeResult {
	clean_tree_sha:    Option<String>,
	conflicting_files: Vec<String>,
}

fn merge_trees_in_memory(
	repo: &Path,
	merge_base_sha: &str,
	remote_tip_sha: &str,
	local_commit_sha: &str,
) -> Result<MergeTreeResult, MutError> {
	let base_flag = format!("--merge-base={merge_base_sha}");
	let out = run_git(
		repo,
		&["merge-tree", "--write-tree", "--name-only", &base_flag, remote_tip_sha, local_commit_sha],
		&[],
		None,
	)?;
	let lines: Vec<&str> = out.stdout.lines().collect();
	let first = lines.first().copied().unwrap_or("").trim();
	if out.status == 0 && is_sha40(first) {
		return Ok(MergeTreeResult {
			clean_tree_sha:    Some(first.to_owned()),
			conflicting_files: Vec::new(),
		});
	}
	let mut conflicting = Vec::new();
	for line in lines.iter().skip(1) {
		let trimmed = line.trim();
		if trimmed.is_empty() {
			break;
		}
		conflicting.push(trimmed.to_owned());
	}
	Ok(MergeTreeResult { clean_tree_sha: None, conflicting_files: conflicting })
}

fn commit_tree(
	repo: &Path,
	tree_sha: &str,
	parents: &[&str],
	actor: &Actor,
	message: &str,
) -> Result<String, MutError> {
	let mut args: Vec<&str> = vec!["-c", "commit.gpgsign=false", "commit-tree", tree_sha];
	for parent in parents {
		args.push("-p");
		args.push(parent);
	}
	args.push("-m");
	args.push(message);

	let email = actor.normalized_email();
	let env = [
		("GIT_AUTHOR_NAME", actor.name.as_str()),
		("GIT_AUTHOR_EMAIL", email.as_str()),
		("GIT_COMMITTER_NAME", actor.name.as_str()),
		("GIT_COMMITTER_EMAIL", email.as_str()),
	];
	let out = run_git(repo, &args, &env, None)?;
	if out.status != 0 {
		return Err(MutError::Git(format!("git commit-tree failed: {}", out.stderr.trim())));
	}
	Ok(out.stdout.trim().to_owned())
}

fn collect_outbound_files(intent_dir: &Path) -> Result<Vec<(String, PathBuf)>, MutError> {
	let mut out = Vec::new();
	for top in ["intent.json", "HANDOFF.md", "README.md"] {
		let p = intent_dir.join(top);
		if p.is_file() {
			out.push((String::from(top), p));
		}
	}
	for dir_name in ["events", "inception", "construction", "operations", "artifacts"] {
		let sub = intent_dir.join(dir_name);
		if sub.is_dir() {
			collect_dir_files(intent_dir, &sub, &mut out)?;
		}
	}
	out.sort_by(|a, b| a.0.cmp(&b.0));
	Ok(out)
}

fn collect_dir_files(
	root: &Path,
	dir: &Path,
	out: &mut Vec<(String, PathBuf)>,
) -> Result<(), MutError> {
	let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
		.filter_map(Result::ok)
		.map(|e| e.path())
		.collect();
	entries.sort();
	for path in entries {
		let meta = fs::symlink_metadata(&path)?;
		if meta.file_type().is_symlink() {
			continue;
		}
		if meta.is_dir() {
			collect_dir_files(root, &path, out)?;
		} else if meta.is_file() {
			let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
			if is_forbidden_secret_filename(name) {
				continue;
			}
			let rel = path
				.strip_prefix(root)
				.unwrap_or(&path)
				.to_string_lossy()
				.replace('\\', "/");
			out.push((rel, path));
		}
	}
	Ok(())
}

fn list_tree_files(
	repo: &Path,
	commit_sha: &str,
	prefix: &str,
) -> Result<BTreeMap<String, String>, MutError> {
	let out = run_git(repo, &["ls-tree", "-r", commit_sha, "--", prefix], &[], None)?;
	let mut map = BTreeMap::new();
	if out.status != 0 {
		return Ok(map);
	}
	let prefix_slash = format!("{prefix}/");
	for line in out.stdout.lines() {
		let Some((meta, full_path)) = line.split_once('\t') else {
			continue;
		};
		let Some(blob_sha) = meta.split_whitespace().nth(2) else {
			continue;
		};
		if let Some(rel) = full_path.strip_prefix(&prefix_slash) {
			map.insert(rel.to_owned(), blob_sha.to_owned());
		}
	}
	Ok(map)
}

fn resolve_base_parent_sha(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	branch: &str,
) -> Result<String, MutError> {
	if let Some(wm) = read_watermark(repo, root_name, intent_id)
		&& is_sha40(&wm.base_sync_commit_sha)
	{
		return Ok(wm.base_sync_commit_sha);
	}
	for candidate in [
		format!("refs/remotes/origin/{branch}"),
		format!("refs/heads/{branch}"),
		String::from("refs/remotes/origin/main"),
		String::from("refs/heads/main"),
		String::from("HEAD"),
	] {
		if let Ok(sha) = rev_parse(repo, &candidate) {
			return Ok(sha);
		}
	}
	Err(MutError::Git(String::from("repository has no valid base commit on main or HEAD")))
}

fn update_local_tracking_refs(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	branch: &str,
	commit_sha: &str,
) -> Result<(), MutError> {
	let _ = run_git(repo, &["update-ref", &format!("refs/heads/{branch}"), commit_sha], &[], None);
	let _ = run_git(
		repo,
		&["update-ref", &format!("refs/remotes/origin/{branch}"), commit_sha],
		&[],
		None,
	);
	write_watermark(repo, root_name, intent_id, commit_sha)
}

fn watermark_path(repo: &Path, root_name: &str, intent_id: &str) -> PathBuf {
	repo
		.join(root_name)
		.join(".local")
		.join("sync-state")
		.join(format!("{intent_id}.json"))
}

fn read_watermark(repo: &Path, root_name: &str, intent_id: &str) -> Option<SyncWatermark> {
	let raw = fs::read_to_string(watermark_path(repo, root_name, intent_id)).ok()?;
	serde_json::from_str(&raw).ok()
}

fn write_watermark(
	repo: &Path,
	root_name: &str,
	intent_id: &str,
	commit_sha: &str,
) -> Result<(), MutError> {
	let path = watermark_path(repo, root_name, intent_id);
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	let wm = SyncWatermark {
		intent_id:            intent_id.to_owned(),
		base_sync_commit_sha: commit_sha.to_owned(),
		last_synced_at_iso:   Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
	};
	let mut json = serde_json::to_string_pretty(&wm)?;
	json.push('\n');
	fs::write(path, json)?;
	Ok(())
}

fn read_local_git_actor(repo: &Path) -> Actor {
	let name = run_git(repo, &["config", "user.name"], &[], None)
		.ok()
		.filter(|o| o.status == 0 && !o.stdout.trim().is_empty())
		.map_or_else(|| String::from("Aiden Engineer"), |o| o.stdout.trim().to_owned());
	let email = run_git(repo, &["config", "user.email"], &[], None)
		.ok()
		.filter(|o| o.status == 0 && !o.stdout.trim().is_empty())
		.map_or_else(|| String::from("engineer@rbc.com"), |o| o.stdout.trim().to_owned());
	Actor::new(email, name)
}

fn rev_parse(repo: &Path, rev: &str) -> Result<String, MutError> {
	let out = run_git(repo, &["rev-parse", "--verify", rev], &[], None)?;
	let sha = out.stdout.trim().to_owned();
	if out.status == 0 && is_sha40(&sha) {
		Ok(sha)
	} else {
		Err(MutError::Git(format!("git rev-parse {rev} failed: {}", out.stderr.trim())))
	}
}

fn is_sha40(raw: &str) -> bool {
	raw.len() == 40 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn run_git(
	cwd: &Path,
	args: &[&str],
	envs: &[(&str, &str)],
	stdin_bytes: Option<&[u8]>,
) -> Result<GitOutput, MutError> {
	let mut cmd = Command::new("git");
	cmd.args(args)
		.current_dir(cwd)
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());
	for &(k, v) in envs {
		cmd.env(k, v);
	}
	if stdin_bytes.is_some() {
		cmd.stdin(Stdio::piped());
	} else {
		cmd.stdin(Stdio::null());
	}

	let mut child = cmd.spawn()?;
	if let Some(input) = stdin_bytes
		&& let Some(mut stdin) = child.stdin.take()
	{
		stdin.write_all(input)?;
	}
	let output = child.wait_with_output()?;
	Ok(GitOutput {
		status: output.status.code().unwrap_or(1),
		stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
		stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
	})
}

fn run_git_bytes(cwd: &Path, args: &[&str]) -> Result<Vec<u8>, MutError> {
	let output = Command::new("git")
		.args(args)
		.current_dir(cwd)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.output()?;
	if !output.status.success() {
		return Err(MutError::Git(format!(
			"git {} failed: {}",
			args.join(" "),
			String::from_utf8_lossy(&output.stderr).trim()
		)));
	}
	Ok(output.stdout)
}
