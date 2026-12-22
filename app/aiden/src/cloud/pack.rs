//! Packs a cloud tab's current checkouts and conversations for bring back.
//! `back.json` is the completion marker and is written only after every
//! artifact.

use std::{
	fs,
	path::{Path, PathBuf},
	process::{Command, ExitCode, Stdio},
};

use serde::{Deserialize, Serialize};
use aiden_git::{GitConfig, Repo};

use super::capture::Capture;

const REQUEST: &str = "request.json";
const BACK: &str = "back.json";
const REF: &str = "refs/aiden/back";

/// Machine-side packing instructions stored in `request.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
	/// Checkouts and their exact sent prerequisites.
	pub checkouts:     Vec<CheckoutRequest>,
	/// Current omp session files to archive.
	pub conversations: Vec<ConversationRequest>,
	/// Ignored-file patterns included in checkout snapshots.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub include:       Vec<String>,
}

/// A machine checkout and the commit the local receiver already has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutRequest {
	/// Checkout directory on the machine.
	pub dir:  String,
	/// Exact HEAD recorded when the checkout was sent.
	pub head: String,
}

/// An omp conversation to pack for a saved layout leaf.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationRequest {
	/// Pane index in the saved tab's reading order.
	pub pane: usize,
	/// Current session JSONL file on the machine.
	pub file: String,
}

/// Completed return artifacts, written last as `back.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Back {
	/// Captured checkout states and their bundles.
	pub checkouts:     Vec<Checkout>,
	/// Packed conversations and their layout leaves.
	pub conversations: Vec<Conversation>,
}

/// A checkout's current committed, staged and working-tree state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
	/// Checkout directory on the machine.
	pub dir:      String,
	/// Current branch, absent for detached HEAD.
	pub branch:   Option<String>,
	/// Current HEAD commit.
	pub head:     String,
	/// Synthetic commit capturing the index.
	pub index:    String,
	/// Synthetic commit capturing the working tree.
	pub worktree: String,
	/// Bundle file name in the job directory.
	pub bundle:   String,
}

/// An archived conversation belonging to a saved layout leaf.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
	/// Pane index in the saved tab's reading order.
	pub pane:    usize,
	/// Archive file name in the job directory.
	pub archive: String,
}

/// Runs `aiden cloud pack DIR`, returning a failing status on packing errors.
pub fn run(dir: &Path) -> ExitCode {
	match execute(dir) {
		Ok(_) => ExitCode::SUCCESS,
		Err(why) => {
			tracing::error!("aiden cloud pack: {why}");
			ExitCode::FAILURE
		},
	}
}

/// Packs the request in `dir`, returning the manifest also written to
/// `back.json`.
pub fn execute(dir: &Path) -> Result<Back, String> {
	execute_with(dir, &crate::session::home_dir(), || {
		crate::omp::command().ok_or_else(|| {
			aiden_i18n::tr!("daemon.cloud_pack.omp_isn_installed_machine",).into_owned()
		})
	})
}

fn execute_with(
	dir: &Path,
	home: &Path,
	omp: impl Fn() -> Result<Command, String>,
) -> Result<Back, String> {
	let dir = std::path::absolute(expand(home, dir)).map_err(|e| {
		aiden_i18n::tr!(
			"daemon.cloud_pack.resolve",
			dir = aiden_i18n::Arg::display(&dir.display()),
			e = aiden_i18n::Arg::display(&e),
		)
	})?;
	let marker = dir.join(BACK);
	match fs::remove_file(&marker) {
		Ok(()) => {},
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
		Err(e) => {
			return Err(aiden_i18n::tr!(
				"daemon.cloud_pack.remove",
				marker = aiden_i18n::Arg::display(&marker.display()),
				e = aiden_i18n::Arg::display(&e),
			));
		},
	}
	let path = dir.join(REQUEST);
	let bytes = fs::read(&path).map_err(|e| {
		aiden_i18n::tr!(
			"daemon.cloud_pack.read",
			path = aiden_i18n::Arg::display(&path.display()),
			e = aiden_i18n::Arg::display(&e),
		)
	})?;
	let request: Request = serde_json::from_slice(&bytes).map_err(|e| {
		aiden_i18n::tr!(
			"daemon.cloud_pack.read",
			path = aiden_i18n::Arg::display(&path.display()),
			e = aiden_i18n::Arg::display(&e),
		)
	})?;
	let mut back = Back {
		checkouts:     Vec::with_capacity(request.checkouts.len()),
		conversations: Vec::with_capacity(request.conversations.len()),
	};
	for (number, requested) in request.checkouts.iter().enumerate() {
		let root = expand(home, Path::new(&requested.dir));
		let captured = Capture::new(&root, &request.include, GitConfig::default())?;
		let repo = Repo::open(&root, GitConfig::default()).map_err(|e| e.to_string())?;
		let bundle = format!("checkout-{number}.bundle");
		let path = dir.join(&bundle);
		// Resolve before update-ref: malformed revisions must never become git
		// options.
		let prerequisite = git(&repo, &[
			"rev-parse",
			"--verify",
			"--end-of-options",
			&format!("{}^{{commit}}", requested.head),
		])?;
		let head = captured.checkout.head.clone().ok_or_else(|| {
			aiden_i18n::tr!(
				"daemon.cloud_pack.has_no_committed_head",
				root = aiden_i18n::Arg::display(&root.display()),
			)
		})?;
		git(&repo, &["update-ref", REF, &captured.checkout.worktree])?;
		let created = (|| {
			let mut command = repo
				.command(&["bundle", "create"])
				.map_err(|e| e.to_string())?;
			command.arg(&path).arg(REF);
			command.arg(format!("^{prerequisite}"));
			aiden_git::run(command, &repo.config.program, &["bundle", "create"], None).map_err(
				|e| {
					aiden_i18n::tr!(
						"daemon.cloud_pack.pack",
						root = aiden_i18n::Arg::display(&root.display()),
						e = aiden_i18n::Arg::display(&e),
					)
				},
			)?;
			Ok::<(), String>(())
		})();
		let removed = git(&repo, &["update-ref", "-d", REF]);
		created?;
		removed?;
		let checkout = &captured.checkout;
		back.checkouts.push(Checkout {
			dir: requested.dir.clone(),
			branch: checkout.branch.clone(),
			head,
			index: checkout.index.clone(),
			worktree: checkout.worktree.clone(),
			bundle,
		});
	}
	for (number, conversation) in request.conversations.iter().enumerate() {
		let archive = format!("conversation-{number}.tar");
		let file = expand(home, Path::new(&conversation.file));
		let mut command = omp()?;
		command
			.args(["session", "pack"])
			.arg(&file)
			.arg(dir.join(&archive))
			.stdin(Stdio::null());
		let output = command.output().map_err(|e| {
			aiden_i18n::tr!(
				"daemon.cloud_pack.run_omp_session_pack",
				file = aiden_i18n::Arg::display(&file.display()),
				e = aiden_i18n::Arg::display(&e),
			)
		})?;
		if !output.status.success() {
			return Err(aiden_i18n::tr!(
				"daemon.cloud_pack.omp_session_pack_failed",
				file = aiden_i18n::Arg::display(&file.display()),
				status = aiden_i18n::Arg::display(&output.status),
				value_3 = aiden_i18n::Arg::display(&(String::from_utf8_lossy(&output.stderr).trim())),
			));
		}
		if !dir.join(&archive).is_file() {
			return Err(aiden_i18n::tr!(
				"daemon.cloud_pack.omp_session_pack_did_create",
				archive = aiden_i18n::Arg::display(&archive),
			));
		}
		back
			.conversations
			.push(Conversation { pane: conversation.pane, archive });
	}
	let bytes = serde_json::to_vec(&back).map_err(|e| {
		aiden_i18n::tr!("daemon.cloud_pack.encode_back_json", e = aiden_i18n::Arg::display(&e),)
	})?;
	fs::write(&marker, bytes).map_err(|e| {
		aiden_i18n::tr!(
			"daemon.cloud_pack.write",
			marker = aiden_i18n::Arg::display(&marker.display()),
			e = aiden_i18n::Arg::display(&e),
		)
	})?;
	Ok(back)
}

fn expand(home: &Path, path: &Path) -> PathBuf {
	if path == "~" {
		home.to_path_buf()
	} else if let Ok(relative) = path.strip_prefix("~") {
		home.join(relative)
	} else {
		path.to_path_buf()
	}
}

fn git(repo: &Repo, args: &[&str]) -> Result<String, String> {
	let command = repo.command(args).map_err(|e| e.to_string())?;
	aiden_git::run(command, &repo.config.program, args, None)
		.map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
		.map_err(|e| {
			aiden_i18n::tr!(
				"daemon.cloud_pack.git",
				value_1 = aiden_i18n::Arg::display(&(args[0])),
				root = aiden_i18n::Arg::display(&repo.root.display()),
				e = aiden_i18n::Arg::display(&e),
			)
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wire_fixture_round_trips() {
		let request = r#"{"checkouts":[{"dir":"~/repo","head":"h"}],"conversations":[{"pane":2,"file":"~/session.jsonl"}]}"#;
		let parsed: Request = serde_json::from_str(request).unwrap();
		assert_eq!(serde_json::to_string(&parsed).unwrap(), request);
		let back = r#"{"checkouts":[{"dir":"~/repo","branch":"main","head":"h","index":"i","worktree":"w","bundle":"checkout-0.bundle"}],"conversations":[{"pane":2,"archive":"conversation-0.tar"}]}"#;
		let parsed: Back = serde_json::from_str(back).unwrap();
		assert_eq!(serde_json::to_string(&parsed).unwrap(), back);
	}

	#[test]
	fn checkout_fixture_preserves_index_worktree_and_exact_prerequisite() {
		let home = tempfile::tempdir().unwrap();
		let root = home.path().join("repo");
		fs::create_dir(&root).unwrap();
		let run = |args: &[&str]| {
			let output = Command::new("git")
				.current_dir(&root)
				.args(args)
				.env("GIT_AUTHOR_NAME", "Fixture")
				.env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
				.env("GIT_COMMITTER_NAME", "Fixture")
				.env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
				.env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
				.env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
				.output()
				.unwrap();
			assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
			String::from_utf8_lossy(&output.stdout).trim().to_owned()
		};
		run(&["init", "--quiet", "--initial-branch=main"]);
		fs::write(root.join("file"), "base\n").unwrap();
		run(&["add", "file"]);
		run(&["commit", "--quiet", "-m", "base"]);
		let sent = run(&["rev-parse", "HEAD"]);
		fs::write(root.join("file"), "staged\n").unwrap();
		run(&["add", "file"]);
		fs::write(root.join("file"), "working\n").unwrap();
		fs::write(root.join("untracked"), "new\n").unwrap();
		let index_before = run(&["ls-files", "--stage"]);
		let refs_before = run(&["show-ref"]);
		let job = home.path().join("job");
		fs::create_dir(&job).unwrap();
		fs::write(
			job.join(REQUEST),
			serde_json::to_vec(&Request {
				checkouts:     vec![CheckoutRequest { dir: "~/repo".into(), head: sent.clone() }],
				conversations: vec![],
				include:       vec![],
			})
			.unwrap(),
		)
		.unwrap();
		let back = execute_with(&job, home.path(), || panic!("no omp needed")).unwrap();
		let checkout = &back.checkouts[0];
		assert_eq!(checkout.head, sent);
		assert_eq!(checkout.branch.as_deref(), Some("main"));
		assert_eq!(run(&["show", &format!("{}:file", checkout.index)]), "staged");
		assert_eq!(run(&["show", &format!("{}:file", checkout.worktree)]), "working");
		assert_eq!(run(&["show", &format!("{}:untracked", checkout.worktree)]), "new");
		assert_eq!(run(&["ls-files", "--stage"]), index_before);
		assert_eq!(run(&["rev-parse", "HEAD"]), sent);
		assert_eq!(run(&["show-ref"]), refs_before);
		assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "working\n");
		assert!(!root.join(".git/refs/aiden/back").exists());
		let bundle = fs::read(job.join(&checkout.bundle)).unwrap();
		let header = String::from_utf8_lossy(&bundle);
		assert!(
			header
				.lines()
				.any(|line| line.starts_with(&format!("-{sent} ")))
		);
		assert!(
			header
				.lines()
				.any(|line| line == format!("{} refs/aiden/back", checkout.worktree))
		);
	}

	#[test]
	fn home_expansion_is_component_based() {
		let home = Path::new("/home/fixture");
		assert_eq!(expand(home, Path::new("~/repo")), home.join("repo"));
		assert_eq!(expand(home, Path::new("~")), home);
		assert_eq!(expand(home, Path::new("~someone/repo")), Path::new("~someone/repo"));
	}

	#[test]
	fn failure_removes_previous_completion_marker() {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join(BACK), b"stale").unwrap();
		fs::write(dir.path().join(REQUEST), b"invalid").unwrap();
		let error = execute_with(dir.path(), dir.path(), || panic!("no omp needed")).unwrap_err();
		assert!(error.contains("request.json"));
		assert!(!dir.path().join(BACK).exists());
	}

	#[cfg(unix)]
	#[test]
	fn conversation_fixture_expands_session_and_requires_archive() {
		let home = tempfile::tempdir().unwrap();
		let job = home.path().join("job");
		fs::create_dir(&job).unwrap();
		fs::write(home.path().join("session.jsonl"), "fixture session\n").unwrap();
		fs::write(
			job.join(REQUEST),
			serde_json::to_vec(&Request {
				checkouts:     vec![],
				conversations: vec![ConversationRequest { pane: 3, file: "~/session.jsonl".into() }],
				include:       vec![],
			})
			.unwrap(),
		)
		.unwrap();
		let back = execute_with(&job, home.path(), || {
			let mut command = Command::new("sh");
			command.args([
				"-c",
				"test \"$1\" = session && test \"$2\" = pack && cp \"$3\" \"$4\"",
				"fixture",
			]);
			Ok(command)
		})
		.unwrap();
		assert_eq!(back.conversations, vec![Conversation {
			pane:    3,
			archive: "conversation-0.tar".into(),
		}]);
		assert_eq!(fs::read_to_string(job.join("conversation-0.tar")).unwrap(), "fixture session\n");
		fs::remove_file(job.join("conversation-0.tar")).unwrap();
		let error = execute_with(&job, home.path(), || {
			let mut command = Command::new("sh");
			command.args(["-c", "exit 0", "fixture"]);
			Ok(command)
		})
		.unwrap_err();
		assert!(error.contains("did not create"));
		assert!(!job.join(BACK).exists());
	}

	#[test]
	fn empty_request_publishes_completion_last_without_omp() {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join(REQUEST), br#"{"checkouts":[],"conversations":[]}"#).unwrap();
		let back = execute_with(dir.path(), dir.path(), || panic!("no omp needed")).unwrap();
		assert_eq!(back, Back { checkouts: vec![], conversations: vec![] });
		assert_eq!(
			fs::read(dir.path().join(BACK)).unwrap(),
			br#"{"checkouts":[],"conversations":[]}"#
		);
	}
}
