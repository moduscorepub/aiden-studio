//! Read-side operations on [`GitRepo`](super::GitRepo).

use std::{collections::HashSet, path::Path};

use super::GitRepo;
use crate::{error::Result, types::HeadState};

impl GitRepo {
	/// Resolve the repository HEAD, preserving an unborn symbolic branch.
	pub fn head(&self) -> Result<HeadState> {
		if self.is_reftable() {
			let symbolic = cli_try(self.root(), &["symbolic-ref", "HEAD"])?;
			let commit = cli_try(self.root(), &["rev-parse", "--verify", "HEAD"])?;
			return Ok(match symbolic {
				Some(ref_name) => HeadState::Ref {
					branch: ref_name.strip_prefix("refs/heads/").map(str::to_owned),
					ref_name,
					commit,
				},
				None => HeadState::Detached { commit },
			});
		}
		let content = std::fs::read_to_string(&self.info().head_path)?;
		let value = content.trim();
		if let Some(ref_name) = value.strip_prefix("ref:").map(str::trim) {
			return Ok(HeadState::Ref {
				ref_name: ref_name.to_owned(),
				branch:   ref_name.strip_prefix("refs/heads/").map(str::to_owned),
				commit:   self.peel_symbolic(self.read_ref(ref_name)?)?,
			});
		}
		Ok(HeadState::Detached { commit: nonempty(value) })
	}

	/// Return the commit currently named by HEAD, if HEAD is born.
	pub fn head_sha(&self) -> Result<Option<String>> {
		Ok(self.head()?.commit().map(str::to_owned))
	}

	/// Resolve a ref name or revision expression to its object id.
	pub fn resolve_ref(&self, name: &str) -> Result<Option<String>> {
		if name == "HEAD" {
			return self.head_sha();
		}
		if self.is_reftable() {
			return cli_try(self.root(), &["rev-parse", "--verify", name]);
		}
		if name.starts_with("refs/") {
			return self
				.read_ref(name)
				.and_then(|value| self.peel_symbolic(value));
		}
		let repo = self.gix()?;
		match repo.rev_parse_single(name) {
			Ok(id) => Ok(Some(id.detach().to_string())),
			Err(_) => Ok(None),
		}
	}

	fn read_ref(&self, name: &str) -> Result<Option<String>> {
		if !valid_ref_path(name) {
			return Ok(None);
		}
		if self.is_reftable() {
			if let Some(target) = cli_try(self.root(), &["symbolic-ref", name])? {
				return Ok(Some(format!("ref: {target}")));
			}
			return cli_try(self.root(), &["rev-parse", "--verify", name]);
		}
		for dir in [&self.info().git_dir, &self.info().common_dir] {
			if let Ok(value) = std::fs::read_to_string(dir.join(name))
				&& let Some(value) = nonempty(value.trim())
			{
				return Ok(Some(value));
			}
		}
		for dir in [&self.info().git_dir, &self.info().common_dir] {
			let Ok(content) = std::fs::read_to_string(dir.join("packed-refs")) else {
				continue;
			};
			for line in content
				.lines()
				.map(str::trim)
				.filter(|line| !line.is_empty() && !line.starts_with(['#', '^']))
			{
				if let Some((sha, ref_name)) = line.split_once(' ')
					&& ref_name == name
				{
					return Ok(Some(sha.to_owned()));
				}
			}
		}
		Ok(None)
	}

	fn peel_symbolic(&self, value: Option<String>) -> Result<Option<String>> {
		let mut value = value;
		let mut seen = HashSet::new();
		while let Some(current) = value {
			let Some(target) = current.strip_prefix("ref:").map(str::trim) else {
				return Ok(Some(current));
			};
			if !seen.insert(target.to_owned()) {
				return Ok(None);
			}
			value = self.read_ref(target)?;
		}
		Ok(None)
	}
}

fn nonempty(value: &str) -> Option<String> {
	(!value.is_empty()).then(|| value.to_owned())
}

fn valid_ref_path(name: &str) -> bool {
	!name.is_empty()
		&& !name.starts_with('/')
		&& !name.contains('\\')
		&& name
			.split('/')
			.all(|component| !matches!(component, "" | "." | ".."))
}

fn cli_try(cwd: &Path, args: &[&str]) -> Result<Option<String>> {
	let owned: Vec<_> = args.iter().map(|v| (*v).to_owned()).collect();
	let out = super::cli::run_sync(cwd, &owned, super::cli::SYNC_TIMEOUT)?;
	if out.exit_code != 0 {
		return Ok(None);
	}
	Ok(nonempty(out.stdout.trim()))
}

#[cfg(test)]
mod tests {
	use std::{fs, process::Command};

	use tempfile::TempDir;

	use super::*;

	type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

	fn git(cwd: &Path, args: &[&str]) -> std::result::Result<String, Box<dyn std::error::Error>> {
		let output = Command::new("git").current_dir(cwd).args(args).output()?;
		if !output.status.success() {
			return Err(
				format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr))
					.into(),
			);
		}
		Ok(String::from_utf8(output.stdout)?)
	}

	fn identify(cwd: &Path) -> TestResult {
		git(cwd, &["config", "user.name", "Test User"])?;
		git(cwd, &["config", "user.email", "test@example.com"])?;
		Ok(())
	}

	fn repo() -> std::result::Result<(TempDir, GitRepo), Box<dyn std::error::Error>> {
		let dir = tempfile::tempdir()?;
		git(dir.path(), &["init", "-b", "main"])?;
		identify(dir.path())?;
		let repo = GitRepo::require(dir.path())?;
		Ok((dir, repo))
	}

	fn commit(cwd: &Path, name: &str, contents: &str, subject: &str) -> TestResult {
		fs::write(cwd.join(name), contents)?;
		git(cwd, &["add", name])?;
		git(cwd, &["commit", "-m", subject])?;
		Ok(())
	}

	/// Initialize a reftable repository, or report that this git cannot.
	///
	/// `--ref-format` arrived in git 2.45. There is no way to fake the fixture
	/// on an older binary: writing `extensions.refstorage = reftable` by hand
	/// makes git reject the repository outright, so every command in the test
	/// would fail for the wrong reason.
	fn init_reftable(root: &Path) -> std::result::Result<bool, Box<dyn std::error::Error>> {
		let out = Command::new("git")
			.current_dir(root)
			.args(["init", "-q", "-b", "main", "--ref-format=reftable"])
			.output()?;
		if out.status.success() {
			return Ok(true);
		}
		let stderr = String::from_utf8_lossy(&out.stderr);
		if stderr.contains("ref-format") {
			eprintln!("skipping reftable coverage: this git has no --ref-format ({})", stderr.trim());
			return Ok(false);
		}
		Err(format!("git init --ref-format=reftable failed: {stderr}").into())
	}

	#[test]
	fn reftable_refs_resolve_through_the_cli() -> TestResult {
		let dir = tempfile::tempdir()?;
		let root = dir.path();
		if !init_reftable(root)? {
			return Ok(());
		}
		identify(root)?;
		let repo = GitRepo::require(root)?;
		assert!(repo.is_reftable(), "fixture must use reftable ref storage");
		assert_eq!(repo.head()?, HeadState::Ref {
			ref_name: "refs/heads/main".to_owned(),
			branch:   Some("main".to_owned()),
			commit:   None,
		});

		commit(root, "one", "one\n", "one")?;
		let sha = git(root, &["rev-parse", "HEAD"])?.trim().to_owned();
		assert_eq!(repo.resolve_ref("HEAD")?, Some(sha.clone()));
		assert_eq!(repo.resolve_ref("refs/heads/main")?, Some(sha.clone()));
		assert_eq!(repo.resolve_ref("main")?, Some(sha));
		assert_eq!(repo.resolve_ref("does-not-exist")?, None);
		Ok(())
	}

	#[test]
	fn read_head_branch_detached_unborn_and_packed() -> TestResult {
		let (dir, repo) = repo()?;
		assert_eq!(repo.head()?, HeadState::Ref {
			ref_name: "refs/heads/main".to_owned(),
			branch:   Some("main".to_owned()),
			commit:   None,
		});
		commit(dir.path(), "one", "one\n", "one")?;
		let sha = git(dir.path(), &["rev-parse", "HEAD"])?.trim().to_owned();
		assert_eq!(repo.head_sha()?, Some(sha.clone()));
		git(dir.path(), &["pack-refs", "--all", "--prune"])?;
		assert_eq!(repo.head_sha()?, Some(sha.clone()));
		git(dir.path(), &["checkout", "--detach"])?;
		assert_eq!(repo.head()?, HeadState::Detached { commit: Some(sha) });
		Ok(())
	}

	#[test]
	fn resolve_ref_reads_refs_and_revision_expressions() -> TestResult {
		let (dir, repo) = repo()?;
		commit(dir.path(), "one", "one\n", "first subject")?;
		let first = repo.head_sha()?.ok_or("missing HEAD")?;
		commit(dir.path(), "two", "two\n", "second subject")?;
		let second = repo.head_sha()?.ok_or("missing HEAD")?;

		assert_eq!(repo.resolve_ref("main")?, Some(second.clone()));
		assert_eq!(repo.resolve_ref("refs/heads/main")?, Some(second));
		assert_eq!(repo.resolve_ref("HEAD~1")?, Some(first));
		assert_eq!(repo.resolve_ref("refs/heads/missing")?, None);
		assert_eq!(repo.resolve_ref("missing")?, None);
		// Path traversal never reaches the filesystem.
		assert_eq!(repo.resolve_ref("refs/../HEAD")?, None);
		Ok(())
	}
}
