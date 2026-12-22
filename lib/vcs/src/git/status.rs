//! The working tree's state: [`GitRepo::status`] lists every changed path,
//! [`GitRepo::summary`] only counts them. Both run one
//! `git status --porcelain=v2 --branch -z --no-renames
//! --untracked-files=normal` through the same parser.

use super::{
	GitRepo,
	cli::{OUTPUT_LIMIT_BYTES, SYNC_TIMEOUT, run_sync_bytes},
};
use crate::{
	error::{Error, Result},
	types::{FileStatus, PathStatus, WorktreeStatus, WorktreeSummary},
};

/// Retention cap for [`GitRepo::status`]: a full listing of a mass change
/// (every file of a large tree touched) is far larger than the summary's
/// working set, and a cut listing would silently show changed paths clean.
const STATUS_LIMIT_BYTES: usize = 64 * 1024 * 1024;

impl GitRepo {
	/// Every changed path with the branch summary, from one
	/// `git status --porcelain=v2 --branch -z --no-renames
	/// --untracked-files=normal`.
	///
	/// A path changed in the index and the working tree is
	/// [`FileStatus::Modified`]; changed in the index only,
	/// [`FileStatus::Staged`]; unmerged, [`FileStatus::Conflicted`]; untracked,
	/// [`FileStatus::Untracked`] (an untracked directory once, with `dir` set).
	/// Paths deleted from the working tree are still listed. Renames are not
	/// detected: a staged rename is a deletion and an addition.
	///
	/// # Errors
	/// Git could not run, timed out, failed (a corrupt repository), or listed
	/// more than 64 MiB of changes ([`Error::OutputTooLarge`]).
	pub fn status(&self) -> Result<WorktreeStatus> {
		let _span = tracing::debug_span!("status").entered();
		let out = self.run_status(STATUS_LIMIT_BYTES)?;
		if out.truncated {
			return Err(Error::OutputTooLarge {
				operation: "gitStatus",
				limit:     STATUS_LIMIT_BYTES,
			});
		}
		let mut entries = Vec::new();
		let summary = parse(&out.stdout, |path, status, dir| {
			entries.push(PathStatus { path: path.to_vec(), status, dir });
		});
		Ok(WorktreeStatus { summary, entries })
	}

	/// The branch, its distance from its upstream and the counts of staged,
	/// modified, untracked and conflicted paths: [`GitRepo::status`] without
	/// the path list.
	///
	/// Renames are not detected (a staged rename counts as a deletion and an
	/// addition), which keeps the read cheap enough to repeat on a timer. A
	/// listing past the capture cap is counted up to the cut.
	///
	/// # Errors
	/// Git could not run, timed out, or failed (a corrupt repository).
	pub fn summary(&self) -> Result<WorktreeSummary> {
		let _span = tracing::debug_span!("summary").entered();
		let out = self.run_status(OUTPUT_LIMIT_BYTES)?;
		// A cut listing ends mid-record: count only the complete ones.
		let complete = if out.truncated {
			out.stdout
				.iter()
				.rposition(|&b| b == 0)
				.map_or_default(|end| &out.stdout[..=end])
		} else {
			&out.stdout[..]
		};
		Ok(parse(complete, |_, _, _| {}))
	}

	/// Runs the status read, keeping at most `limit` bytes of its output.
	fn run_status(&self, limit: usize) -> Result<super::cli::CliBytes> {
		let args =
			["status", "--porcelain=v2", "--branch", "-z", "--no-renames", "--untracked-files=normal"]
				.map(str::to_owned);
		let out = run_sync_bytes(self.root(), &args, SYNC_TIMEOUT, limit)?;
		if out.exit_code != 0 {
			return Err(Error::backend(
				"git status",
				aiden_i18n::tr!("git.exited", status = out.exit_code),
			));
		}
		Ok(out)
	}
}

/// Parses `git status --porcelain=v2 --branch -z` output into its summary,
/// calling `each` with every listed path (repository-relative, no trailing
/// `/`), its status and whether it is a collapsed untracked directory.
fn parse<'a>(out: &'a [u8], mut each: impl FnMut(&'a [u8], FileStatus, bool)) -> WorktreeSummary {
	let mut s = WorktreeSummary::default();
	let mut records = out.split(|&b| b == 0);
	while let Some(record) = records.next() {
		let Some((&kind, rest)) = record.split_first() else {
			continue;
		};
		match kind {
			b'#' => header(&mut s, rest.strip_prefix(b" ").unwrap_or(rest)),
			// Ordinary (`1`) and renamed or copied (`2`) entries: `XY` then
			// six fields before the path (`2` adds a score and carries its
			// original path as the next record).
			b'1' | b'2' => {
				let fields = if kind == b'1' { 8 } else { 9 };
				let (Some(xy), Some(path)) = (field(record, 1), field(record, fields)) else {
					continue;
				};
				let (staged, changed) = (xy.first() != Some(&b'.'), xy.get(1) != Some(&b'.'));
				s.staged += u32::from(staged);
				s.modified += u32::from(changed);
				if changed {
					each(path, FileStatus::Modified, false);
				} else if staged {
					each(path, FileStatus::Staged, false);
				}
				if kind == b'2' {
					records.next();
				}
			},
			b'u' => {
				s.conflicted += 1;
				if let Some(path) = field(record, 10) {
					each(path, FileStatus::Conflicted, false);
				}
			},
			b'?' => {
				s.untracked += 1;
				let path = rest.strip_prefix(b" ").unwrap_or(rest);
				match path.strip_suffix(b"/") {
					Some(dir) => each(dir, FileStatus::Untracked, true),
					None => each(path, FileStatus::Untracked, false),
				}
			},
			_ => {},
		}
	}
	s
}

/// Applies one `# branch.<key> <value>` header line.
fn header(s: &mut WorktreeSummary, line: &[u8]) {
	let (key, value) = match line.iter().position(|&b| b == b' ') {
		Some(space) => (&line[..space], &line[space + 1..]),
		None => (line, &[][..]),
	};
	let text = || String::from_utf8_lossy(value).into_owned();
	match key {
		b"branch.oid" => s.commit = (value != b"(initial)").then(text),
		b"branch.head" => s.branch = (value != b"(detached)").then(text),
		b"branch.upstream" => s.upstream = Some(text()),
		b"branch.ab" => {
			for part in value.split(|&b| b == b' ') {
				let (sign, digits) = part.split_first().unwrap_or((&0, &[]));
				let n = std::str::from_utf8(digits)
					.ok()
					.and_then(|n| n.parse().ok())
					.unwrap_or(0);
				match sign {
					b'+' => s.ahead = n,
					b'-' => s.behind = n,
					_ => {},
				}
			}
		},
		_ => {},
	}
}

/// The `n`th space-separated field of `record` (0-based), the last one
/// running to the end so a path may contain spaces.
fn field(record: &[u8], n: usize) -> Option<&[u8]> {
	record.splitn(n + 1, |&b| b == b' ').nth(n)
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

	/// One listed path as `parse` reports it.
	type Entry<'a> = (&'a [u8], FileStatus, bool);

	fn entries(out: &[u8]) -> (WorktreeSummary, Vec<Entry<'_>>) {
		let mut list = Vec::new();
		let s = parse(out, |path, status, dir| list.push((path, status, dir)));
		(s, list)
	}

	const H: &str = "1111111111111111111111111111111111111111";

	#[test]
	fn classifies_every_entry_kind_and_counts_each_side_of_a_change() {
		let out = format!(
			"# branch.oid {H}\0# branch.head feature/x\0# branch.upstream origin/feature/x\0# \
			 branch.ab +2 -3\01 M. N... 100644 100644 100644 {H} {H} staged.txt\01 A. N... 000000 \
			 100644 100644 {H} {H} added.txt\01 D. N... 100644 000000 000000 {H} {H} removed.txt\01 \
			 .M N... 100644 100644 100644 {H} {H} dirty.txt\01 .D N... 100644 100644 000000 {H} {H} \
			 gone.txt\01 MM N... 100644 100644 100644 {H} {H} both sides.txt\02 R. N... 100644 \
			 100644 100644 {H} {H} R100 new.txt\0old.txt\0u UU N... 100644 100644 100644 100644 {H} \
			 {H} {H} src/conflict.rs\0? notes/\0? scratch.md\0! target/\0"
		);
		let (s, list) = entries(out.as_bytes());
		assert_eq!(s, WorktreeSummary {
			branch:     Some("feature/x".to_owned()),
			commit:     Some(H.to_owned()),
			upstream:   Some("origin/feature/x".to_owned()),
			ahead:      2,
			behind:     3,
			staged:     5,
			modified:   3,
			untracked:  2,
			conflicted: 1,
		});
		let expected: [Entry<'_>; 10] = [
			(b"staged.txt", FileStatus::Staged, false),
			(b"added.txt", FileStatus::Staged, false),
			(b"removed.txt", FileStatus::Staged, false),
			(b"dirty.txt", FileStatus::Modified, false),
			(b"gone.txt", FileStatus::Modified, false),
			(b"both sides.txt", FileStatus::Modified, false),
			(b"new.txt", FileStatus::Staged, false),
			(b"src/conflict.rs", FileStatus::Conflicted, false),
			(b"notes", FileStatus::Untracked, true),
			(b"scratch.md", FileStatus::Untracked, false),
		];
		assert_eq!(list, expected);
	}

	#[test]
	fn a_detached_head_has_no_branch_and_an_unborn_one_no_commit() {
		let detached =
			parse(format!("# branch.oid {H}\0# branch.head (detached)\0").as_bytes(), |_, _, _| {});
		assert_eq!(detached.branch, None);
		assert!(detached.commit.is_some());
		let unborn = parse(b"# branch.oid (initial)\0# branch.head main\0", |_, _, _| {});
		assert_eq!((unborn.branch.as_deref(), unborn.commit), (Some("main"), None));
	}

	#[test]
	fn lists_a_real_working_tree_and_summary_agrees() -> TestResult {
		let dir = tempfile::tempdir()?;
		let root = dir.path();
		git(root, &["init", "-q", "-b", "main"])?;
		git(root, &["config", "user.name", "Test User"])?;
		git(root, &["config", "user.email", "test@example.com"])?;
		fs::write(root.join("tracked.txt"), "one\n")?;
		fs::write(root.join("moved.txt"), "a long enough body to be detected as a rename\n")?;
		git(root, &["add", "."])?;
		git(root, &["commit", "-q", "-m", "one"])?;
		fs::write(root.join("tracked.txt"), "two\n")?;
		fs::write(root.join("added.txt"), "new\n")?;
		git(root, &["add", "added.txt"])?;
		git(root, &["mv", "moved.txt", "renamed.txt"])?;
		fs::write(root.join("loose.txt"), "?\n")?;
		fs::create_dir_all(root.join("fresh/deeper"))?;
		fs::write(root.join("fresh/deeper/a.txt"), "?\n")?;
		fs::write(root.join(".gitignore"), "*.log\n")?;
		fs::write(root.join("noise.log"), "ignored\n")?;

		let repo = GitRepo::require(root)?;
		let status = repo.status()?;
		let mut got: Vec<_> = status
			.entries
			.iter()
			.map(|e| (e.path.as_slice(), e.status, e.dir))
			.collect();
		got.sort_unstable();
		let expected: [Entry<'_>; 7] = [
			(b".gitignore", FileStatus::Untracked, false),
			(b"added.txt", FileStatus::Staged, false),
			(b"fresh", FileStatus::Untracked, true),
			(b"loose.txt", FileStatus::Untracked, false),
			(b"moved.txt", FileStatus::Staged, false),
			(b"renamed.txt", FileStatus::Staged, false),
			(b"tracked.txt", FileStatus::Modified, false),
		];
		assert_eq!(got, expected);
		assert_eq!(status.summary.branch.as_deref(), Some("main"));
		assert_eq!(repo.summary()?, status.summary);
		let s = status.summary;
		assert_eq!((s.staged, s.modified, s.untracked, s.conflicted), (3, 1, 3, 0));
		assert_eq!((s.upstream, s.ahead, s.behind), (None, 0, 0));
		Ok(())
	}

	#[test]
	fn a_conflict_is_listed_as_conflicted() -> TestResult {
		let dir = tempfile::tempdir()?;
		let root = dir.path();
		git(root, &["init", "-q", "-b", "main"])?;
		git(root, &["config", "user.name", "Test User"])?;
		git(root, &["config", "user.email", "test@example.com"])?;
		fs::write(root.join("f.txt"), "base\n")?;
		git(root, &["add", "."])?;
		git(root, &["commit", "-q", "-m", "base"])?;
		git(root, &["checkout", "-q", "-b", "side"])?;
		fs::write(root.join("f.txt"), "side\n")?;
		git(root, &["commit", "-q", "-am", "side"])?;
		git(root, &["checkout", "-q", "main"])?;
		fs::write(root.join("f.txt"), "main\n")?;
		git(root, &["commit", "-q", "-am", "main"])?;
		assert!(git(root, &["merge", "-q", "side"]).is_err(), "the merge must conflict");

		let status = GitRepo::require(root)?.status()?;
		assert_eq!(status.entries, [PathStatus {
			path:   b"f.txt".to_vec(),
			status: FileStatus::Conflicted,
			dir:    false,
		}]);
		assert_eq!(status.summary.conflicted, 1);
		Ok(())
	}

	#[cfg(unix)]
	#[test]
	fn a_non_utf8_name_survives_byte_for_byte() -> TestResult {
		use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

		let dir = tempfile::tempdir()?;
		let root = dir.path();
		git(root, &["init", "-q", "-b", "main"])?;
		fs::write(root.join("body"), "x\n")?;
		let blob = Command::new("git")
			.current_dir(root)
			.args(["hash-object", "-w", "body"])
			.output()?;
		fs::remove_file(root.join("body"))?;
		let blob = String::from_utf8(blob.stdout)?;
		// Staged straight into the index: some filesystems (APFS) refuse to
		// create a file whose name is not UTF-8, but git paths are bytes.
		let name: &[u8] = b"caf\xe9 \xff.txt";
		let mut cacheinfo = b"100644,".to_vec();
		cacheinfo.extend_from_slice(blob.trim().as_bytes());
		cacheinfo.push(b',');
		cacheinfo.extend_from_slice(name);
		let added = Command::new("git")
			.current_dir(root)
			.args(["update-index", "--add", "--cacheinfo"])
			.arg(OsStr::from_bytes(&cacheinfo))
			.status()?;
		assert!(added.success());
		// Added to the index, missing from the working tree.
		let status = GitRepo::require(root)?.status()?;
		assert_eq!(status.entries, [PathStatus {
			path:   name.to_vec(),
			status: FileStatus::Modified,
			dir:    false,
		}]);
		Ok(())
	}
}
