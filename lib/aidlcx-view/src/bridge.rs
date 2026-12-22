//! Zero-port `stdio` NDJSON bridge to the approved Artifactory TypeScript
//! `aidlcx` / `aidlcx-team-sync` mutation engine.
//!
//! Never opens a localhost HTTP port. Every mutating team or lifecycle command
//! enforces optimistic concurrency (`expected_revision` + `expected_epoch`) and
//! fails closed in `read_only_observer` mode.

use std::{
	env,
	io::{BufRead, BufReader, Write},
	path::{Path, PathBuf},
	process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};

use crate::model::QuotedArtifact;

/// Environment override naming the approved `stdio` NDJSON adapter command
/// (e.g. `bun /path/to/team-sync-adapter.ts` or `/opt/rbc/bin/aidlcx-sync`).
pub const BRIDGE_CMD_ENV: &str = "AIDEN_AIDLCX_BRIDGE_CMD";

/// Write capability mode of the bridge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
	/// Mutating commands are permitted through the approved TS engine.
	#[default]
	InteractiveWrite,
	/// Cryptographic/structural read-only observer mode: every mutation fails closed.
	ReadOnlyObserver,
}

/// Additive Protocol v1 command surface dispatched over zero-port `stdio` NDJSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum AidlcxCommand {
	/// Trigger `pullAllActiveIntents` without moving `HEAD` off `main`.
	SyncTeam {
		/// Workspace root.
		workspace: String,
	},
	/// Select active intent in safe observe/contribute mode.
	SelectIntent {
		/// Intent slug.
		intent_id: String,
	},
	/// Losslessly answer an open question and emit `HUMAN_TURN` reply.
	AnswerQuestion {
		/// Intent slug.
		intent_id:         String,
		/// Question ID (`Q1`, ...).
		question_id:       String,
		/// Chosen answer value.
		answer:            String,
		/// Expected snapshot revision.
		expected_revision: u64,
		/// Expected monotonic lease epoch.
		expected_epoch:    u64,
	},
	/// Hand off an intent (push WIP refs, generate `HANDOFF.md`, bump epoch).
	HandoffIntent {
		/// Intent slug.
		intent_id:         String,
		/// Target teammate email.
		to:                String,
		/// Next-step note.
		next_note:         String,
		/// Expected snapshot revision.
		expected_revision: u64,
		/// Expected monotonic lease epoch.
		expected_epoch:    u64,
	},
	/// Explicitly take over an intent lease.
	TakeIntent {
		/// Intent slug.
		intent_id:         String,
		/// Explicit confirmation when `dirty_code_warning` is true.
		confirm_dirty:     bool,
		/// Expected snapshot revision.
		expected_revision: u64,
		/// Expected monotonic lease epoch.
		expected_epoch:    u64,
	},
	/// Atomically claim one Construction unit (`U1..Un`) and attach sibling linked worktrees.
	ClaimUnit {
		/// Intent slug.
		intent_id:         String,
		/// Construction unit ID.
		unit_id:           String,
		/// Expected snapshot revision.
		expected_revision: u64,
		/// Expected monotonic unit lease epoch.
		expected_epoch:    u64,
	},
	/// Fork a completed or active intent preserving Inception artifacts and `forkedFrom`.
	ForkIntent {
		/// Source intent slug.
		source_intent_id:  String,
		/// New child intent slug.
		new_intent_id:     String,
		/// Expected snapshot revision.
		expected_revision: u64,
	},
	/// Promote a `--local` scratch draft onto `intent/<id>`.
	PublishLocalIntent {
		/// Draft intent slug.
		intent_id:         String,
		/// Expected snapshot revision.
		expected_revision: u64,
	},
	/// Archive a completed or stale intent.
	ArchiveIntent {
		/// Intent slug.
		intent_id:         String,
		/// Expected snapshot revision.
		expected_revision: u64,
		/// Expected monotonic lease epoch.
		expected_epoch:    u64,
	},
	/// Dispatch a Universal Click-to-Steer (`QuotedArtifact`) Click-4 redirect.
	ClickToSteer {
		/// Active intent slug.
		intent_id:         String,
		/// Pinned artifact coordinates.
		artifact:          QuotedArtifact,
		/// Plain-words steering instruction.
		instruction:       String,
		/// Expected snapshot revision.
		expected_revision: u64,
	},
}

impl AidlcxCommand {
	/// Returns `true` when this command mutates disk, Git refs, or leases.
	#[must_use]
	pub const fn is_mutating(&self) -> bool {
		!matches!(self, Self::SelectIntent { .. })
	}
}

/// Pre-wired workspace tab recipe returned on 1-click Atomic Unit Checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtomicCheckoutPlan {
	/// Claimed intent slug.
	pub intent_id:      String,
	/// Claimed unit ID.
	pub unit_id:        String,
	/// Attached linked worktree path.
	pub worktree_path:  String,
	/// Sibling repository worktrees attached.
	pub linked_repos:   Vec<String>,
	/// Command to launch inside the newly spawned Aiden Code tab (`harness`).
	pub agent_command:  String,
	/// New monotonic lease epoch after claim.
	pub new_epoch:      u64,
}

/// Structured response returned by the zero-port `stdio` bridge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeResponse {
	/// Whether the command succeeded.
	pub ok:            bool,
	/// Optional human-readable status message.
	pub message:       String,
	/// Optional new monotonic epoch after mutation.
	pub new_epoch:     Option<u64>,
	/// Optional stale-epoch rejection flag (signals immediate refresh).
	#[serde(default)]
	pub stale_epoch:   bool,
	/// Optional 1-click Atomic Unit Checkout plan for spawning a pre-wired tab.
	pub checkout_plan: Option<AtomicCheckoutPlan>,
}

/// Errors produced by the zero-port `stdio` bridge.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
	/// Observer mode rejected a mutating command fail-closed.
	#[error("mutation blocked: bridge is in read_only_observer mode (HTTP 403 equivalent)")]
	ReadOnlyObserver,
	/// Outbound policy blocked an untrusted command or path.
	#[error("policy denied bridge invocation: {0}")]
	PolicyDenied(String),
	/// No approved TypeScript `aidlcx` bridge binary was configured or found.
	#[error("no approved aidlcx stdio bridge found; set {BRIDGE_CMD_ENV} or install aidlcx-sync from Artifactory")]
	BridgeUnavailable,
	/// Subprocess I/O error.
	#[error("bridge stdio I/O failed: {0}")]
	Io(#[from] std::io::Error),
	/// Invalid JSON returned by the bridge.
	#[error("bridge returned invalid NDJSON: {0}")]
	Json(#[from] serde_json::Error),
}

/// Zero-port `stdio` NDJSON client driving the approved Artifactory TS engine.
#[derive(Clone, Debug)]
pub struct StdioBridge {
	/// Target workspace directory.
	pub workspace:  PathBuf,
	/// Write mode (`interactive_write` vs fail-closed `read_only_observer`).
	pub write_mode: WriteMode,
	/// Optional explicit bridge command tokens (`[program, arg1, ...]`).
	pub command:    Option<Vec<String>>,
}

impl StdioBridge {
	/// Creates a new zero-port bridge for `workspace`.
	#[must_use]
	pub fn new(workspace: impl Into<PathBuf>, write_mode: WriteMode) -> Self {
		let command = env::var(BRIDGE_CMD_ENV)
			.ok()
			.map(|raw| raw.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
			.filter(|v| !v.is_empty());
		Self { workspace: workspace.into(), write_mode, command }
	}

	/// Creates a bridge pinned to an explicit command vector (for zero-mock integration tests).
	#[must_use]
	pub fn with_command(
		workspace: impl Into<PathBuf>,
		write_mode: WriteMode,
		command: Vec<String>,
	) -> Self {
		Self { workspace: workspace.into(), write_mode, command: Some(command) }
	}

	/// Sends one NDJSON command over `stdin` to the approved TS engine and reads
	/// its single-line NDJSON response from `stdout` (zero localhost ports).
	///
	/// # Errors
	/// Fails closed in `ReadOnlyObserver` mode for any mutating command, or if
	/// the subprocess cannot be spawned or returns malformed NDJSON.
	pub fn execute(&self, cmd: &AidlcxCommand) -> Result<BridgeResponse, BridgeError> {
		if self.write_mode == WriteMode::ReadOnlyObserver && cmd.is_mutating() {
			return Err(BridgeError::ReadOnlyObserver);
		}
		let argv = self.resolve_command().ok_or(BridgeError::BridgeUnavailable)?;
		let (program, args) = argv.split_first().ok_or(BridgeError::BridgeUnavailable)?;

		let mut child = Command::new(program)
			.args(args)
			.current_dir(&self.workspace)
			.env("AIDEN_AIDLCX_MODE", "stdio")
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()?;

		let payload = serde_json::to_string(cmd)?;
		if let Some(mut stdin) = child.stdin.take() {
			writeln!(stdin, "{payload}")?;
			stdin.flush()?;
		}

		let stdout = child
			.stdout
			.take()
			.ok_or_else(|| std::io::Error::other("missing child stdout"))?;
		let mut reader = BufReader::new(stdout);
		let mut line = String::new();
		reader.read_line(&mut line)?;
		let _ = child.wait();

		if line.trim().is_empty() {
			return Err(BridgeError::Io(std::io::Error::new(
				std::io::ErrorKind::UnexpectedEof,
				"bridge closed stdout without an NDJSON reply",
			)));
		}
		let parsed: BridgeResponse = serde_json::from_str(line.trim())?;
		Ok(parsed)
	}

	/// Builds an [`AtomicCheckoutPlan`] for a claimed unit cleanly using RBC policy defaults.
	#[must_use]
	pub fn build_atomic_checkout_plan(
		workspace: &Path,
		intent_id: &str,
		unit_id: &str,
		repos: Vec<String>,
		new_epoch: u64,
	) -> AtomicCheckoutPlan {
		let wt = workspace
			.join(".worktrees")
			.join(format!("{intent_id}-{unit_id}"))
			.display()
			.to_string();
		AtomicCheckoutPlan {
			intent_id: intent_id.to_owned(),
			unit_id: unit_id.to_owned(),
			worktree_path: wt,
			linked_repos: repos,
			agent_command: String::from("harness"),
			new_epoch,
		}
	}

	fn resolve_command(&self) -> Option<Vec<String>> {
		if let Some(cmd) = &self.command {
			return Some(cmd.clone());
		}
		// Discover approved Artifactory CLI on PATH (`aidlcx-sync` or `aidlcx`)
		for bin in ["aidlcx-sync", "aidlcx"] {
			if which_on_path(bin) {
				return Some(vec![bin.to_owned(), String::from("--stdio")]);
			}
		}
		None
	}
}

fn which_on_path(bin: &str) -> bool {
	let Some(paths) = env::var_os("PATH") else {
		return false;
	};
	env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
}
