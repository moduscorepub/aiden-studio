//! Keeping a checkout's default branch fast-forwarded to its upstream
//! (Settings › Git › Fast-forward the default branch): after a fetch, the
//! remote's default branch moves to what the remote has whenever nothing
//! can be lost. It is never merged, never moved under uncommitted changes
//! or a running merge, rebase, cherry-pick or revert, and never while
//! something works in the checkout.
//!
//! Checked out, it moves with `git merge --ff-only`; otherwise only its ref
//! moves (`git update-ref` from the old commit), unless another worktree
//! has it checked out.

use crate::{GitError, Repo};

/// The remote's default branch as the checkout has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultBranch {
	/// The local branch (`main`).
	pub branch:   String,
	/// Its upstream (`origin/main`), the remote's `HEAD`.
	pub upstream: String,
}

/// What [`decide`] looks at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
	/// The checked-out branch (`None`: detached).
	pub head:      Option<String>,
	/// The remote's default branch, when a local branch of that name tracks
	/// it.
	pub default:   Option<DefaultBranch>,
	/// Commits the local default branch has that its upstream lacks.
	pub ahead:     u32,
	/// Commits its upstream has that it lacks.
	pub behind:    u32,
	/// Tracked files have uncommitted changes.
	pub dirty:     bool,
	/// A merge, rebase, cherry-pick or revert runs, or the index is locked.
	pub operation: bool,
	/// Something in the app works in the checkout (an agent's turn, a
	/// running command).
	pub busy:      bool,
	/// Another worktree has the default branch checked out.
	pub elsewhere: bool,
}

/// Why a fast-forward does not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
	/// No local branch tracks the remote's default branch, or the remote's
	/// `HEAD` is unknown.
	NoDefault,
	/// The upstream has nothing new.
	UpToDate,
	/// Tracked files have uncommitted changes.
	Dirty,
	/// A merge, rebase, cherry-pick or revert runs, or the index is locked.
	Operation,
	/// Something works in the checkout.
	Busy,
	/// Another worktree has the branch checked out.
	Elsewhere,
}

/// What to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
	/// Fast-forward the checked-out default branch by `commits`.
	Checkout {
		/// It and its upstream.
		default: DefaultBranch,
		/// How many commits it gains.
		commits: u32,
	},
	/// Move the default branch's ref (another branch, or none, is checked
	/// out) by `commits`.
	Ref {
		/// It and its upstream.
		default: DefaultBranch,
		/// How many commits it gains.
		commits: u32,
	},
	/// Both sides have commits the other lacks: only a merge would join them.
	Diverged(DefaultBranch),
	/// Nothing to do now.
	Skip(Skip),
}

/// What a checkout's state allows.
pub fn decide(facts: &Facts) -> Plan {
	let Some(default) = facts.default.clone() else {
		return Plan::Skip(Skip::NoDefault);
	};
	if facts.ahead > 0 && facts.behind > 0 {
		return Plan::Diverged(default);
	}
	// Local commits alone are the user's to push.
	if facts.behind == 0 {
		return Plan::Skip(Skip::UpToDate);
	}
	let commits = facts.behind;
	if facts.head.as_deref() == Some(default.branch.as_str()) {
		if facts.dirty {
			Plan::Skip(Skip::Dirty)
		} else if facts.operation {
			Plan::Skip(Skip::Operation)
		} else if facts.busy {
			Plan::Skip(Skip::Busy)
		} else {
			Plan::Checkout { default, commits }
		}
	} else if facts.elsewhere {
		Plan::Skip(Skip::Elsewhere)
	} else if facts.operation {
		Plan::Skip(Skip::Operation)
	} else {
		Plan::Ref { default, commits }
	}
}

/// What [`run`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
	/// `branch` gained `commits`.
	Moved {
		/// The branch.
		branch:  String,
		/// How many commits.
		commits: u32,
	},
	/// `branch` and its upstream diverged; `key` names the two commits, so
	/// the same divergence is told once.
	Diverged {
		/// The branch.
		branch: String,
		/// Both tips.
		key:    String,
	},
	/// Nothing moved.
	Skipped(Skip),
}

/// The remote whose default branch is kept: `origin`, else the only
/// remote.
fn remote(repo: &Repo) -> Result<Option<String>, GitError> {
	let out = repo.git(&["remote"])?;
	let remotes: Vec<&str> = out
		.lines()
		.map(str::trim)
		.filter(|r| !r.is_empty())
		.collect();
	Ok(match remotes.as_slice() {
		[one] => Some((*one).to_owned()),
		_ => remotes.contains(&"origin").then(|| String::from("origin")),
	})
}

/// `git <args>`, `None` when git says no (an unset ref or upstream).
fn ask(repo: &Repo, args: &[&str]) -> Result<Option<String>, GitError> {
	match repo.git(args) {
		Ok(out) => Ok(Some(out.trim().to_owned()).filter(|s| !s.is_empty())),
		Err(GitError::Failed { .. }) => Ok(None),
		Err(error) => Err(error),
	}
}

/// The default branch of `remote`, when a local branch of its name tracks
/// it.
fn default_branch(repo: &Repo, remote: &str) -> Result<Option<DefaultBranch>, GitError> {
	let head = format!("refs/remotes/{remote}/HEAD");
	let Some(upstream) = ask(repo, &["symbolic-ref", "--quiet", "--short", &head])? else {
		return Ok(None);
	};
	let Some(branch) = upstream
		.strip_prefix(&format!("{remote}/"))
		.map(str::to_owned)
	else {
		return Ok(None);
	};
	// `@{upstream}` takes a branch's short name: `refs/heads/main@{upstream}`
	// names no branch.
	let tracked = format!("{branch}@{{upstream}}");
	let tracks = ask(repo, &["rev-parse", "--abbrev-ref", &tracked])?;
	Ok((tracks.as_deref() == Some(upstream.as_str())).then_some(DefaultBranch { branch, upstream }))
}

/// Reads [`Facts`] (`busy` as given).
pub fn facts(repo: &Repo, remote: &str, busy: bool) -> Result<Facts, GitError> {
	let head = ask(repo, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
	let Some(default) = default_branch(repo, remote)? else {
		return Ok(Facts { head, busy, ..Facts::default() });
	};
	let range = format!("refs/heads/{0}...{0}@{{upstream}}", default.branch);
	let counts = repo.git(&["rev-list", "--left-right", "--count", &range])?;
	let mut counts = counts
		.split_whitespace()
		.map(|n| n.parse::<u32>().unwrap_or_default());
	let (ahead, behind) = (counts.next().unwrap_or_default(), counts.next().unwrap_or_default());
	let dirty = !repo
		.git(&["status", "--porcelain", "--untracked-files=no"])?
		.trim()
		.is_empty();
	let dir = repo.git_dir()?;
	let operation = [
		"MERGE_HEAD",
		"CHERRY_PICK_HEAD",
		"REVERT_HEAD",
		"rebase-merge",
		"rebase-apply",
		"index.lock",
	]
	.iter()
	.any(|name| dir.join(name).exists());
	let checked_out = format!("branch refs/heads/{}", default.branch);
	let elsewhere = head.as_deref() != Some(default.branch.as_str())
		&& repo
			.git(&["worktree", "list", "--porcelain"])?
			.lines()
			.any(|line| line == checked_out);
	Ok(Facts { head, default: Some(default), ahead, behind, dirty, operation, busy, elsewhere })
}

/// Fetches the checkout's remote (`prune`: `--prune`), then fast-forwards
/// its default branch when [`decide`] allows.
pub fn run(repo: &Repo, prune: bool, busy: bool) -> Result<Outcome, GitError> {
	let Some(remote) = remote(repo)? else {
		return Ok(Outcome::Skipped(Skip::NoDefault));
	};
	let mut fetch = vec!["fetch", "--quiet"];
	if prune {
		fetch.push("--prune");
	}
	fetch.push(&remote);
	repo.git(&fetch)?;
	let plan = decide(&facts(repo, &remote, busy)?);
	tracing::debug!(?plan, "default branch fast-forward");
	match plan {
		Plan::Checkout { default, commits } => {
			repo.git(&["merge", "--ff-only", "--quiet", &default.upstream])?;
			Ok(Outcome::Moved { branch: default.branch, commits })
		},
		Plan::Ref { default, commits } => {
			let local = format!("refs/heads/{}", default.branch);
			let old = repo.git(&["rev-parse", "--verify", &local])?;
			let upstream = format!("{}@{{upstream}}", default.branch);
			let new = repo.git(&["rev-parse", "--verify", &upstream])?;
			// From the commit read, so a branch that moved since stays.
			repo.git(&[
				"update-ref",
				"-m",
				"fast-forward to upstream",
				&local,
				new.trim(),
				old.trim(),
			])?;
			Ok(Outcome::Moved { branch: default.branch, commits })
		},
		Plan::Diverged(default) => {
			let local = format!("refs/heads/{}", default.branch);
			let upstream = format!("{}@{{upstream}}", default.branch);
			let tips = repo.git(&["rev-parse", &local, &upstream])?;
			let key = tips.split_whitespace().collect::<Vec<_>>().join("..");
			Ok(Outcome::Diverged { branch: default.branch, key })
		},
		Plan::Skip(skip) => Ok(Outcome::Skipped(skip)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ops::tests::TempRepo;

	fn main_branch() -> DefaultBranch {
		DefaultBranch { branch: String::from("main"), upstream: String::from("origin/main") }
	}

	/// On `main`, clean, 3 commits behind.
	fn behind() -> Facts {
		Facts {
			head: Some(String::from("main")),
			default: Some(main_branch()),
			behind: 3,
			..Facts::default()
		}
	}

	#[test]
	fn only_a_clean_idle_default_branch_without_local_commits_moves() {
		assert_eq!(decide(&behind()), Plan::Checkout { default: main_branch(), commits: 3 });
		assert_eq!(decide(&Facts { dirty: true, ..behind() }), Plan::Skip(Skip::Dirty));
		assert_eq!(decide(&Facts { operation: true, ..behind() }), Plan::Skip(Skip::Operation));
		assert_eq!(decide(&Facts { busy: true, ..behind() }), Plan::Skip(Skip::Busy));
		assert_eq!(decide(&Facts { ahead: 1, ..behind() }), Plan::Diverged(main_branch()));
		assert_eq!(decide(&Facts { ahead: 2, behind: 0, ..behind() }), Plan::Skip(Skip::UpToDate));
		assert_eq!(decide(&Facts { behind: 0, ..behind() }), Plan::Skip(Skip::UpToDate));
		assert_eq!(decide(&Facts { default: None, ..behind() }), Plan::Skip(Skip::NoDefault));
	}

	#[test]
	fn another_branch_checked_out_moves_only_the_ref_and_ignores_the_worktree() {
		let feature =
			Facts { head: Some(String::from("feature")), dirty: true, busy: true, ..behind() };
		assert_eq!(decide(&feature), Plan::Ref { default: main_branch(), commits: 3 });
		assert_eq!(decide(&Facts { head: None, ..feature.clone() }), Plan::Ref {
			default: main_branch(),
			commits: 3,
		});
		assert_eq!(
			decide(&Facts { elsewhere: true, ..feature.clone() }),
			Plan::Skip(Skip::Elsewhere)
		);
		assert_eq!(decide(&Facts { operation: true, ..feature }), Plan::Skip(Skip::Operation));
	}

	/// A checkout on `main` tracking a bare `origin` whose `HEAD` is `main`,
	/// one commit behind it.
	fn one_behind() -> TempRepo {
		let t = TempRepo::with_commit();
		t.with_origin();
		t.git(&["remote", "set-head", "origin", "main"]);
		t.write("b.txt", "two\n");
		t.commit("second");
		t.git(&["push", "-q", "origin", "main"]);
		t.git(&["reset", "-q", "--hard", "HEAD~1"]);
		t
	}

	#[test]
	fn fast_forwards_a_clean_checkout_and_leaves_a_dirty_one() {
		let t = one_behind();
		t.write("a.txt", "mine\n");
		assert_eq!(run(&t.repo, false, false).unwrap(), Outcome::Skipped(Skip::Dirty));
		assert_eq!(t.read("a.txt").as_deref(), Some("mine\n"));
		t.git(&["checkout", "-q", "--", "a.txt"]);
		assert_eq!(run(&t.repo, false, false).unwrap(), Outcome::Moved {
			branch:  String::from("main"),
			commits: 1,
		});
		assert_eq!(t.read("b.txt").as_deref(), Some("two\n"));
		assert_eq!(run(&t.repo, false, false).unwrap(), Outcome::Skipped(Skip::UpToDate));
	}

	#[test]
	fn moves_the_default_branch_ref_from_another_branch_and_reports_divergence() {
		let t = one_behind();
		t.git(&["checkout", "-q", "-b", "feature"]);
		t.write("a.txt", "feature work\n");
		assert!(matches!(run(&t.repo, false, false).unwrap(), Outcome::Moved { commits: 1, .. }));
		assert_eq!(t.rev("main"), t.rev("origin/main"));
		assert_eq!(t.read("a.txt").as_deref(), Some("feature work\n"), "the worktree stays");
		t.git(&["checkout", "-q", "--", "a.txt"]);
		t.git(&["checkout", "-q", "main"]);
		t.git(&["reset", "-q", "--hard", "HEAD~1"]);
		t.write("c.txt", "local\n");
		t.commit("local");
		assert!(matches!(run(&t.repo, false, false).unwrap(), Outcome::Diverged { .. }));
	}
}
