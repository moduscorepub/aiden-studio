//! Pure-Rust canonical append-only event shard & portable intent mutation
//! engine matching `aiden-aidlcx-view::fold` 100%.

use std::{
	fmt::Write as _,
	fs::{self, OpenOptions},
	io::Write as _,
	path::{Path, PathBuf},
	process::Command,
	str::FromStr as _,
};

use aiden_aidlcx_view::{
	PhaseId, ScopeName, TeamIntentCard, WriteMode, discover_workspace, fold_intent_dir,
};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::handoff::{HandoffContext, write_handoff_markdown};

/// Canonical actor identity written to append-only event shards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Actor {
	/// Corporate email address (normalized lowercase on disk).
	pub email: String,
	/// Human-readable display name.
	pub name:  String,
	/// Optional role label (`business`, `architecture`, `engineering`,
	/// `reviewer`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub role:  Option<String>,
}

impl Actor {
	/// Creates a new actor with email and display name.
	#[must_use]
	pub fn new(email: impl Into<String>, name: impl Into<String>) -> Self {
		Self { email: email.into(), name: name.into(), role: None }
	}

	/// Creates a new actor with an explicit role tag.
	#[must_use]
	pub fn with_role(
		email: impl Into<String>,
		name: impl Into<String>,
		role: impl Into<String>,
	) -> Self {
		Self { email: email.into(), name: name.into(), role: Some(role.into()) }
	}

	/// Returns the normalized lowercase corporate email.
	#[must_use]
	pub fn normalized_email(&self) -> String {
		normalize_email(&self.email)
	}

	/// Returns the filesystem-safe shard slug derived from the email local part.
	#[must_use]
	pub fn slug(&self) -> String {
		actor_slug(&self.email)
	}
}

/// Gate verification strength recorded on `GATE_OPENED` events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
	/// Standard single-reviewer gate bound to the SHA-256 contract digest.
	Lightweight,
	/// Formal gate prohibiting self-approval by the intent owner or gate opener.
	FormalSecondReviewer,
}

impl GateKind {
	/// Canonical wire string matching `aiden-aidlcx-view::fold`.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Lightweight => "lightweight",
			Self::FormalSecondReviewer => "formal_second_reviewer",
		}
	}
}

/// Typed errors returned by the pure-Rust `AIDLCx` mutation & Git sync engine.
#[derive(Debug, thiserror::Error)]
pub enum MutError {
	/// Fail-closed rejection when the engine is operating in observer mode.
	#[error("mutation blocked: write mode is read_only_observer")]
	ReadOnlyObserver,
	/// Optimistic concurrency fencing failure against folded disk state.
	#[error("stale epoch: expected {expected}, actual {actual}")]
	StaleEpoch {
		/// Lease epoch expected by the caller.
		expected: u64,
		/// Current lease epoch folded from disk shards.
		actual:   u64,
	},
	/// Takeover blocked until caller confirms awareness of dirty local changes.
	#[error(
		"dirty worktree confirmation required before taking intent '{intent_id}' (dirty units: \
		 {dirty_units:?})"
	)]
	DirtyWorktreeConfirmationRequired {
		/// Target intent slug.
		intent_id:   String,
		/// Construction units reporting uncommitted local edits.
		dirty_units: Vec<String>,
	},
	/// Formal second-reviewer gate rejected self-approval.
	#[error(
		"formal second-reviewer gate '{gate_id}' forbids self-approval by '{approver}' \
		 (owner/opener: '{owner}')"
	)]
	SelfApprovalForbidden {
		/// Gate identifier.
		gate_id:  String,
		/// Normalized approver email.
		approver: String,
		/// Conflicting owner or gate opener email.
		owner:    String,
	},
	/// Contract SHA-256 mismatch due to caller drift or post-open artifact
	/// edits.
	#[error("contract digest mismatch on gate '{gate_id}': expected {expected}, actual {actual}")]
	ContractDigestMismatch {
		/// Gate identifier.
		gate_id:  String,
		/// Expected SHA-256 hex digest.
		expected: String,
		/// Recomputed SHA-256 hex digest on disk.
		actual:   String,
	},
	/// Attempted to create or fork into an intent slug that already exists.
	#[error("intent '{intent_id}' already exists on disk")]
	IntentAlreadyExists {
		/// Existing intent slug.
		intent_id: String,
	},
	/// Requested intent directory could not be found under the workspace.
	#[error("intent '{intent_id}' not found under workspace")]
	IntentNotFound {
		/// Missing intent slug.
		intent_id: String,
	},
	/// Requested Construction unit has not been defined on the intent.
	#[error("unit '{unit_id}' not found in intent '{intent_id}'")]
	UnitNotFound {
		/// Intent slug.
		intent_id: String,
		/// Missing unit identifier.
		unit_id:   String,
	},
	/// Requested gate has not been opened on the intent.
	#[error("gate '{gate_id}' not found in intent '{intent_id}'")]
	GateNotFound {
		/// Intent slug.
		intent_id: String,
		/// Missing gate identifier.
		gate_id:   String,
	},
	/// Path traversal or malformed identifier rejected fail-closed.
	#[error("invalid identifier '{value}': {reason}")]
	InvalidIdentifier {
		/// Rejected identifier token.
		value:  String,
		/// Human-readable validation reason.
		reason: &'static str,
	},
	/// Underlying filesystem error.
	#[error("filesystem I/O error: {0}")]
	Io(#[from] std::io::Error),
	/// JSON encoding or decoding failure.
	#[error("JSON serialization error: {0}")]
	Json(#[from] serde_json::Error),
	/// Real Git CLI command failure.
	#[error("git command failed: {0}")]
	Git(String),
}

/// Parent provenance recorded in `intent.json` when forking an intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkOrigin {
	/// Parent intent UUID.
	pub parent_uuid:       String,
	/// Parent intent slug.
	pub parent_id:         String,
	/// Stage at which the parent intent was forked.
	pub checkpoint_stage:  String,
	/// Parent Git commit SHA (or 40 zeroes when workspace is not a Git repo).
	pub parent_commit_sha: String,
}

/// Canonical portable `intent.json` schema compatible with `aiden-aidlcx-view`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableIntentMetadata {
	/// Schema version (`1`).
	pub schema_version: u32,
	/// Collision-proof time-ordered intent UUID.
	pub uuid:           String,
	/// Human-readable intent identifier (`<YYMMDD>-<slug>`).
	pub id:             String,
	/// Normalized slug component.
	pub slug:           String,
	/// Display title.
	pub title:          String,
	/// Workflow scope (`build`, `fix`, `discover`, `review`, `test`, `deploy`).
	pub scope:          ScopeName,
	/// Visibility (`team` or `local`).
	pub visibility:     String,
	/// Creator normalized email.
	pub created_by:     String,
	/// Creation UTC ISO-8601 timestamp.
	pub created_at_iso: String,
	/// Bound code repository names.
	pub repos:          Vec<String>,
	/// Optional lineage record populated by [`fork_intent`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub forked_from:    Option<ForkOrigin>,
}

/// Serialized actor object embedded in each event shard line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventActorRecord {
	/// Normalized lowercase email.
	pub email:  String,
	/// Display name.
	pub name:   String,
	/// Optional role label.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub role:   Option<String>,
	/// Event emitter identifier (`aiden-rust`).
	pub source: String,
}

/// One newline-delimited JSON event record stored in
/// `events/<actor-slug>.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentEventRecord {
	/// Schema version (`1`).
	pub schema_version:  u32,
	/// Deterministic collision-resistant event identifier.
	pub event_id:        String,
	/// Owning intent UUID.
	pub intent_uuid:     String,
	/// Monotonic sequence number within this actor's shard.
	pub seq:             u64,
	/// Lease epoch carried by this event.
	pub epoch:           u64,
	/// Canonical event type (`INTENT_CREATED`, `UNIT_CLAIMED`,
	/// `HANDOFF_CREATED`, ...).
	#[serde(rename = "type")]
	pub kind:            String,
	/// Actor who produced this event.
	pub actor:           EventActorRecord,
	/// Strictly monotonic UTC ISO-8601 timestamp.
	pub occurred_at_iso: String,
	/// Optional Construction unit scope (`U1`, `U2`, ...).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub unit_id:         Option<String>,
	/// Event-specific JSON payload.
	pub payload:         Value,
}

/// Portable `construction/units/<unit_id>/code-binding.json` record matching
/// `aiden-aidlcx-view::fold`'s exact deserialization schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitCodeBinding {
	/// Schema version (`1`).
	#[serde(default = "default_schema_version")]
	pub schema_version:      u32,
	/// Construction unit identifier.
	pub unit_id:             String,
	/// Bound repository names.
	#[serde(default)]
	pub repos:               Vec<String>,
	/// Whether local uncommitted edits exist in the owner's worktree.
	#[serde(default)]
	pub dirty_local_changes: bool,
	/// Number of dirty files in the owner's worktree.
	#[serde(default)]
	pub dirty_file_count:    usize,
	/// Linked feature/intent branch name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branch:              Option<String>,
	/// Isolated WIP ref (`aidlcx/wip/<intent>/<unit>`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub wip_ref:             Option<String>,
	/// Attached linked worktree path.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub worktree_path:       Option<String>,
	/// Unit owner email at capture time.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub owner:               Option<String>,
	/// Unit lease epoch at capture time.
	#[serde(default)]
	pub epoch:               u64,
	/// Capture UTC ISO-8601 timestamp.
	#[serde(default)]
	pub captured_at_iso:     String,
}

const fn default_schema_version() -> u32 {
	1
}

/// Structured receipt returned after every successful pure-Rust `AIDLCx`
/// mutation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationReceipt {
	/// Target intent slug.
	pub intent_id:    String,
	/// Appended event identifier.
	pub event_id:     String,
	/// Appended event type string.
	pub event_type:   String,
	/// Resulting monotonic lease epoch after mutation.
	pub new_epoch:    u64,
	/// Path of the actor event shard updated on disk.
	pub shard_path:   PathBuf,
	/// Current full 64-character SHA-256 contract digest of the intent.
	pub contract_sha: String,
	/// Freshly folded [`TeamIntentCard`] produced by `aiden-aidlcx-view`.
	pub card:         TeamIntentCard,
}

/// Stateful wrapper combining a workspace root with a fail-closed
/// [`WriteMode`].
#[derive(Clone, Debug)]
pub struct MutationEngine {
	workspace:  PathBuf,
	write_mode: WriteMode,
}

impl MutationEngine {
	/// Creates a new pure-Rust mutation engine bound to `workspace` and
	/// `write_mode`.
	#[must_use]
	pub fn new(workspace: impl Into<PathBuf>, write_mode: WriteMode) -> Self {
		Self { workspace: workspace.into(), write_mode }
	}

	/// Returns the workspace root directory.
	#[must_use]
	pub fn workspace(&self) -> &Path {
		&self.workspace
	}

	/// Returns the configured [`WriteMode`].
	#[must_use]
	pub const fn write_mode(&self) -> WriteMode {
		self.write_mode
	}

	/// Creates a new portable intent directory with `intent.json` and
	/// `INTENT_CREATED`.
	pub fn create_intent(
		&self,
		intent_id: &str,
		title: &str,
		scope: ScopeName,
		actor: &Actor,
		repos: &[String],
	) -> Result<MutationReceipt, MutError> {
		create_intent(&self.workspace, self.write_mode, intent_id, title, scope, actor, repos)
	}

	/// Transitions an intent to a new lifecycle phase and stage.
	pub fn transition_phase(
		&self,
		intent_id: &str,
		actor: &Actor,
		to_phase: PhaseId,
		stage: &str,
		expected_epoch: u64,
	) -> Result<MutationReceipt, MutError> {
		transition_phase(
			&self.workspace,
			self.write_mode,
			intent_id,
			actor,
			to_phase,
			stage,
			expected_epoch,
		)
	}

	/// Appends a `UNIT_DEFINED` shard event and initializes clean
	/// `code-binding.json`.
	pub fn define_unit(
		&self,
		intent_id: &str,
		unit_id: &str,
		title: &str,
		depends_on: &[String],
		repos: &[String],
		actor: &Actor,
	) -> Result<MutationReceipt, MutError> {
		define_unit(
			&self.workspace,
			self.write_mode,
			intent_id,
			unit_id,
			title,
			depends_on,
			repos,
			actor,
		)
	}

	/// Claims a Construction unit with optimistic epoch fencing and writes
	/// `code-binding.json`.
	pub fn claim_unit(
		&self,
		intent_id: &str,
		unit_id: &str,
		actor: &Actor,
		expected_epoch: u64,
	) -> Result<MutationReceipt, MutError> {
		claim_unit(&self.workspace, self.write_mode, intent_id, unit_id, actor, expected_epoch)
	}

	/// Writes or updates `construction/units/<unit_id>/code-binding.json`.
	pub fn update_code_binding(
		&self,
		intent_id: &str,
		binding: &UnitCodeBinding,
	) -> Result<PathBuf, MutError> {
		update_code_binding(&self.workspace, self.write_mode, intent_id, binding)
	}

	/// Hands off an intent, writing `HANDOFF.md` and incrementing the lease
	/// epoch.
	pub fn handoff_intent(
		&self,
		intent_id: &str,
		actor: &Actor,
		to_email: &str,
		next_note: &str,
		expected_epoch: u64,
	) -> Result<MutationReceipt, MutError> {
		handoff_intent(
			&self.workspace,
			self.write_mode,
			intent_id,
			actor,
			to_email,
			next_note,
			expected_epoch,
		)
	}

	/// Takes over an intent lease with optimistic epoch and dirty-worktree
	/// guards.
	pub fn take_intent(
		&self,
		intent_id: &str,
		actor: &Actor,
		confirm_dirty: bool,
		expected_epoch: u64,
	) -> Result<MutationReceipt, MutError> {
		take_intent(&self.workspace, self.write_mode, intent_id, actor, confirm_dirty, expected_epoch)
	}

	/// Opens a gate bound to the current SHA-256 contract digest.
	pub fn open_gate(
		&self,
		intent_id: &str,
		gate_id: &str,
		kind: GateKind,
		actor: &Actor,
	) -> Result<MutationReceipt, MutError> {
		open_gate(&self.workspace, self.write_mode, intent_id, gate_id, kind, actor)
	}

	/// Approves an open gate after enforcing second-reviewer and contract-digest
	/// checks.
	pub fn approve_gate(
		&self,
		intent_id: &str,
		gate_id: &str,
		actor: &Actor,
		expected_contract_sha: &str,
		pr_approval_ref: Option<&str>,
	) -> Result<MutationReceipt, MutError> {
		approve_gate(
			&self.workspace,
			self.write_mode,
			intent_id,
			gate_id,
			actor,
			expected_contract_sha,
			pr_approval_ref,
		)
	}

	/// Forks an existing intent's Inception artifacts into a new portable intent
	/// directory.
	pub fn fork_intent(
		&self,
		source_intent_id: &str,
		new_intent_id: &str,
		new_title: &str,
		actor: &Actor,
	) -> Result<MutationReceipt, MutError> {
		fork_intent(
			&self.workspace,
			self.write_mode,
			source_intent_id,
			new_intent_id,
			new_title,
			actor,
		)
	}
}

/// Creates a portable intent directory (`intent.json` + `INTENT_CREATED` shard
/// event).
pub fn create_intent(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	title: &str,
	scope: ScopeName,
	actor: &Actor,
	repos: &[String],
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;

	let intent_dir = active_intent_dir(workspace, intent_id);
	if intent_dir.join("intent.json").is_file() {
		return Err(MutError::IntentAlreadyExists { intent_id: intent_id.to_owned() });
	}
	fs::create_dir_all(intent_dir.join("events"))?;
	fs::create_dir_all(intent_dir.join("inception"))?;

	let now_iso = format_timestamp_ns(Timestamp::now());
	let intent_uuid =
		generate_deterministic_uuid("intent", intent_id, &actor.normalized_email(), &now_iso, 1);
	let meta = PortableIntentMetadata {
		schema_version: 1,
		uuid: intent_uuid.clone(),
		id: intent_id.to_owned(),
		slug: intent_id.to_owned(),
		title: title.to_owned(),
		scope,
		visibility: String::from("team"),
		created_by: actor.normalized_email(),
		created_at_iso: now_iso,
		repos: repos.to_vec(),
		forked_from: None,
	};
	write_json_pretty(&intent_dir.join("intent.json"), &meta)?;

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&intent_uuid,
		1,
		"INTENT_CREATED",
		actor,
		None,
		json!({
			"phase": PhaseId::Inception.as_str(),
			"stage": "2.1",
			"title": title,
			"scope": scope.as_str(),
		}),
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, 1)
}

/// Transitions an intent to `to_phase` / `stage` with optimistic epoch fencing.
pub fn transition_phase(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	actor: &Actor,
	to_phase: PhaseId,
	stage: &str,
	expected_epoch: u64,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	if card.epoch != expected_epoch {
		return Err(MutError::StaleEpoch { expected: expected_epoch, actual: card.epoch });
	}

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		card.epoch,
		"PHASE_CHANGED",
		actor,
		None,
		json!({
			"toPhase": to_phase.as_str(),
			"stage": stage,
		}),
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, card.epoch)
}

/// Appends a `UNIT_DEFINED` event and initializes
/// `construction/units/<unit_id>/code-binding.json`.
pub fn define_unit(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	unit_id: &str,
	title: &str,
	depends_on: &[String],
	repos: &[String],
	actor: &Actor,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;
	validate_identifier(unit_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	let effective_repos = if repos.is_empty() {
		card.repos.clone()
	} else {
		repos.to_vec()
	};

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		1,
		"UNIT_DEFINED",
		actor,
		Some(unit_id),
		json!({
			"unitId": unit_id,
			"title": title,
			"dependsOn": depends_on,
			"repos": effective_repos,
		}),
	)?;

	let unit_dir = intent_dir.join("construction").join("units").join(unit_id);
	fs::create_dir_all(&unit_dir)?;
	let binding = UnitCodeBinding {
		schema_version:      1,
		unit_id:             unit_id.to_owned(),
		repos:               effective_repos,
		dirty_local_changes: false,
		dirty_file_count:    0,
		branch:              None,
		wip_ref:             None,
		worktree_path:       None,
		owner:               None,
		epoch:               1,
		captured_at_iso:     ev.occurred_at_iso.clone(),
	};
	write_json_pretty(&unit_dir.join("code-binding.json"), &binding)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, 1)
}

/// Claims a Construction unit (`UNIT_CLAIMED`, `epoch + 1`) with optimistic
/// concurrency fencing and updates
/// `construction/units/<unit_id>/code-binding.json`.
pub fn claim_unit(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	unit_id: &str,
	actor: &Actor,
	expected_epoch: u64,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;
	validate_identifier(unit_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	let unit = card
		.units
		.iter()
		.find(|u| u.unit_id == unit_id)
		.ok_or_else(|| MutError::UnitNotFound {
			intent_id: intent_id.to_owned(),
			unit_id:   unit_id.to_owned(),
		})?;

	if unit.epoch != expected_epoch {
		return Err(MutError::StaleEpoch { expected: expected_epoch, actual: unit.epoch });
	}

	let new_epoch = expected_epoch.saturating_add(1);
	let branch_name = unit
		.branch
		.clone()
		.unwrap_or_else(|| format!("intent/{intent_id}-{unit_id}"));
	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		new_epoch,
		"UNIT_CLAIMED",
		actor,
		Some(unit_id),
		json!({
			"unitId": unit_id,
			"branch": branch_name,
		}),
	)?;

	let unit_dir = intent_dir.join("construction").join("units").join(unit_id);
	fs::create_dir_all(&unit_dir)?;
	let binding_path = unit_dir.join("code-binding.json");
	let existing = fs::read_to_string(&binding_path)
		.ok()
		.and_then(|raw| serde_json::from_str::<UnitCodeBinding>(&raw).ok());
	let binding = UnitCodeBinding {
		schema_version:      1,
		unit_id:             unit_id.to_owned(),
		repos:               if unit.repos.is_empty() {
			card.repos.clone()
		} else {
			unit.repos.clone()
		},
		dirty_local_changes: existing.as_ref().is_some_and(|b| b.dirty_local_changes),
		dirty_file_count:    existing.as_ref().map_or(0, |b| b.dirty_file_count),
		branch:              Some(branch_name),
		wip_ref:             existing.as_ref().and_then(|b| b.wip_ref.clone()),
		worktree_path:       existing.as_ref().and_then(|b| b.worktree_path.clone()),
		owner:               Some(actor.normalized_email()),
		epoch:               new_epoch,
		captured_at_iso:     ev.occurred_at_iso.clone(),
	};
	write_json_pretty(&binding_path, &binding)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, new_epoch)
}

/// Writes or updates `construction/units/<unit_id>/code-binding.json`.
pub fn update_code_binding(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	binding: &UnitCodeBinding,
) -> Result<PathBuf, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;
	validate_identifier(&binding.unit_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let unit_dir = intent_dir
		.join("construction")
		.join("units")
		.join(&binding.unit_id);
	fs::create_dir_all(&unit_dir)?;
	let path = unit_dir.join("code-binding.json");
	write_json_pretty(&path, binding)?;
	Ok(path)
}

/// Hands off an intent with optimistic epoch fencing, writes structured
/// `HANDOFF.md`, and appends the canonical `HANDOFF_CREATED` event (`epoch +
/// 1`).
pub fn handoff_intent(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	actor: &Actor,
	to_email: &str,
	next_note: &str,
	expected_epoch: u64,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	if card.epoch != expected_epoch {
		return Err(MutError::StaleEpoch { expected: expected_epoch, actual: card.epoch });
	}

	let new_epoch = expected_epoch.saturating_add(1);
	let target_email = normalize_email(to_email);
	let contract_sha = compute_contract_sha(&intent_dir)?;

	// Canonical event type folded by both `aiden-aidlcx-view::fold` and
	// `aidlcx-team-sync`.
	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		new_epoch,
		"HANDOFF_CREATED",
		actor,
		None,
		json!({
			"target": target_email,
			"nextNote": next_note,
			"handoffBrief": "HANDOFF.md",
			"contractSha": contract_sha,
		}),
	)?;

	let updated_card = fold_existing(&intent_dir, intent_id)?;
	write_handoff_markdown(&intent_dir, &HandoffContext {
		card: &updated_card,
		handed_off_by: actor,
		to_email: &target_email,
		next_note,
		contract_sha: &contract_sha,
	})?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, new_epoch)
}

/// Takes over an intent lease (`LEASE_CLAIMED`, `epoch + 1`) after verifying
/// optimistic concurrency and failing closed if any unit reports dirty local
/// edits while `confirm_dirty == false`.
pub fn take_intent(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	actor: &Actor,
	confirm_dirty: bool,
	expected_epoch: u64,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	if card.epoch != expected_epoch {
		return Err(MutError::StaleEpoch { expected: expected_epoch, actual: card.epoch });
	}

	let dirty_units: Vec<String> = card
		.units
		.iter()
		.filter(|u| u.dirty_local_changes)
		.map(|u| u.unit_id.clone())
		.collect();
	if (card.dirty_code_warning || !dirty_units.is_empty()) && !confirm_dirty {
		return Err(MutError::DirtyWorktreeConfirmationRequired {
			intent_id: intent_id.to_owned(),
			dirty_units,
		});
	}

	let new_epoch = expected_epoch.saturating_add(1);
	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		new_epoch,
		"LEASE_CLAIMED",
		actor,
		None,
		json!({
			"confirmDirty": confirm_dirty,
			"previousOwner": card.owner,
		}),
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, new_epoch)
}

/// Opens a gate (`GATE_OPENED`) cryptographically bound to the current
/// SHA-256 contract digest across intent artifacts.
pub fn open_gate(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	gate_id: &str,
	kind: GateKind,
	actor: &Actor,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;
	validate_identifier(gate_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	let contract_sha = compute_contract_sha(&intent_dir)?;

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		card.epoch,
		"GATE_OPENED",
		actor,
		None,
		json!({
			"gateId": gate_id,
			"kind": kind.as_str(),
			"artifactTreeSha": contract_sha,
			"openedBy": actor.normalized_email(),
		}),
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, card.epoch)
}

/// Approves an open gate (`GATE_APPROVED`) after enforcing:
/// 1. Cryptographic second-reviewer self-approval ban (case-insensitive check
///    against the intent owner and gate opener on formal gates).
/// 2. Exact SHA-256 contract digest equality against both the opened gate
///    binding and the live contract files on disk.
pub fn approve_gate(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	gate_id: &str,
	actor: &Actor,
	expected_contract_sha: &str,
	pr_approval_ref: Option<&str>,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;
	validate_identifier(gate_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;
	let gate_record = find_latest_gate_opened(&intent_dir, gate_id).ok_or_else(|| {
		MutError::GateNotFound { intent_id: intent_id.to_owned(), gate_id: gate_id.to_owned() }
	})?;

	let approver = actor.normalized_email();
	if gate_record.kind == GateKind::FormalSecondReviewer {
		if let Some(owner) = card.owner.as_deref()
			&& owner.eq_ignore_ascii_case(&approver)
		{
			return Err(MutError::SelfApprovalForbidden {
				gate_id: gate_id.to_owned(),
				approver,
				owner: owner.to_owned(),
			});
		}
		if gate_record.opened_by.eq_ignore_ascii_case(&approver) {
			return Err(MutError::SelfApprovalForbidden {
				gate_id: gate_id.to_owned(),
				approver,
				owner: gate_record.opened_by,
			});
		}
	}

	let current_sha = compute_contract_sha(&intent_dir)?;
	if !current_sha.eq_ignore_ascii_case(&gate_record.artifact_tree_sha) {
		return Err(MutError::ContractDigestMismatch {
			gate_id:  gate_id.to_owned(),
			expected: gate_record.artifact_tree_sha,
			actual:   current_sha,
		});
	}
	let supplied = expected_contract_sha.trim();
	if !supplied.eq_ignore_ascii_case(&current_sha) {
		return Err(MutError::ContractDigestMismatch {
			gate_id:  gate_id.to_owned(),
			expected: supplied.to_owned(),
			actual:   current_sha,
		});
	}

	let mut payload = json!({
		"gateId": gate_id,
		"artifactTreeSha": current_sha,
	});
	if let Some(pr_ref) = pr_approval_ref
		&& let Some(obj) = payload.as_object_mut()
	{
		obj.insert(String::from("prApprovalRef"), json!(pr_ref));
	}

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		card.epoch,
		"GATE_APPROVED",
		actor,
		None,
		payload,
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, card.epoch)
}

/// Records a non-destructive `CONFLICT_DETECTED` event in the actor's disjoint
/// shard.
pub fn record_conflict(
	workspace: &Path,
	write_mode: WriteMode,
	intent_id: &str,
	actor: &Actor,
	conflict_branch: &str,
	remote_tip_sha: &str,
	local_commit_sha: &str,
	conflicting_files: &[String],
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(intent_id)?;

	let intent_dir = resolve_existing_intent_dir(workspace, intent_id)?;
	let card = fold_existing(&intent_dir, intent_id)?;

	let (ev, shard_path) = append_shard_event(
		&intent_dir,
		&card.intent_uuid,
		card.epoch,
		"CONFLICT_DETECTED",
		actor,
		None,
		json!({
			"conflictBranch": conflict_branch,
			"remoteTipSha": remote_tip_sha,
			"localCommitSha": local_commit_sha,
			"files": conflicting_files,
		}),
	)?;

	build_receipt(&intent_dir, intent_id, &ev, shard_path, card.epoch)
}

/// Copies Inception artifacts from `source_intent_id` into a brand-new portable
/// intent directory `new_intent_id`, recording `forkedFrom` provenance without
/// mutating a single byte of the source intent.
pub fn fork_intent(
	workspace: &Path,
	write_mode: WriteMode,
	source_intent_id: &str,
	new_intent_id: &str,
	new_title: &str,
	actor: &Actor,
) -> Result<MutationReceipt, MutError> {
	ensure_writable(write_mode)?;
	validate_identifier(source_intent_id)?;
	validate_identifier(new_intent_id)?;

	let source_dir = resolve_existing_intent_dir(workspace, source_intent_id)?;
	let source_card = fold_existing(&source_dir, source_intent_id)?;

	let target_dir = active_intent_dir(workspace, new_intent_id);
	if target_dir.join("intent.json").is_file() {
		return Err(MutError::IntentAlreadyExists { intent_id: new_intent_id.to_owned() });
	}
	fs::create_dir_all(target_dir.join("events"))?;
	fs::create_dir_all(target_dir.join("inception"))?;

	// Copy Inception artifacts verbatim without touching the source intent.
	let src_inception = source_dir.join("inception");
	if src_inception.is_dir() {
		copy_dir_recursive(&src_inception, &target_dir.join("inception"))?;
	}

	let parent_commit_sha = resolve_git_head_sha(workspace).unwrap_or_else(|| "0".repeat(40));
	let now_iso = format_timestamp_ns(Timestamp::now());
	let new_uuid =
		generate_deterministic_uuid("fork", new_intent_id, &actor.normalized_email(), &now_iso, 1);

	let meta = PortableIntentMetadata {
		schema_version: 1,
		uuid:           new_uuid.clone(),
		id:             new_intent_id.to_owned(),
		slug:           new_intent_id.to_owned(),
		title:          new_title.to_owned(),
		scope:          source_card.scope,
		visibility:     String::from("team"),
		created_by:     actor.normalized_email(),
		created_at_iso: now_iso,
		repos:          source_card.repos.clone(),
		forked_from:    Some(ForkOrigin {
			parent_uuid: source_card.intent_uuid.clone(),
			parent_id: source_card.intent_id.clone(),
			checkpoint_stage: source_card.stage.clone(),
			parent_commit_sha,
		}),
	};
	write_json_pretty(&target_dir.join("intent.json"), &meta)?;

	let (ev, shard_path) = append_shard_event(
		&target_dir,
		&new_uuid,
		1,
		"INTENT_CREATED",
		actor,
		None,
		json!({
			"phase": PhaseId::Inception.as_str(),
			"stage": source_card.stage,
			"forkedFrom": source_card.intent_id,
		}),
	)?;

	let _ = append_shard_event(
		&target_dir,
		&new_uuid,
		1,
		"INTENT_FORKED",
		actor,
		None,
		json!({
			"parentUuid": source_card.intent_uuid,
			"parentId": source_card.intent_id,
			"checkpointStage": source_card.stage,
		}),
	)?;

	build_receipt(&target_dir, new_intent_id, &ev, shard_path, 1)
}

/// Computes the deterministic 64-character SHA-256 contract digest over
/// `intent.json` and allowlisted files under `inception/`, `construction/`,
/// `operations/`, and `artifacts/` (excluding `events/` and `HANDOFF.md`).
pub fn compute_contract_sha(intent_dir: &Path) -> Result<String, MutError> {
	let mut rel_files: Vec<(String, PathBuf)> = Vec::new();
	let meta_path = intent_dir.join("intent.json");
	if meta_path.is_file() {
		rel_files.push((String::from("intent.json"), meta_path));
	}
	for sub in ["inception", "construction", "operations", "artifacts"] {
		let sub_dir = intent_dir.join(sub);
		if sub_dir.is_dir() {
			collect_contract_files(intent_dir, &sub_dir, &mut rel_files)?;
		}
	}
	rel_files.sort_by(|a, b| a.0.cmp(&b.0));

	let mut outer = Sha256::new();
	for (rel, path) in rel_files {
		let bytes = fs::read(&path)?;
		let file_hex = sha256_hex(&bytes);
		outer.update(rel.as_bytes());
		outer.update(b"\0");
		outer.update(file_hex.as_bytes());
		outer.update(b"\n");
	}
	Ok(hex_encode(&outer.finalize()))
}

pub(crate) fn ensure_writable(write_mode: WriteMode) -> Result<(), MutError> {
	if write_mode == WriteMode::ReadOnlyObserver {
		return Err(MutError::ReadOnlyObserver);
	}
	Ok(())
}

pub(crate) fn validate_identifier(raw: &str) -> Result<(), MutError> {
	if raw.is_empty() {
		return Err(MutError::InvalidIdentifier {
			value:  raw.to_owned(),
			reason: "identifier must not be empty",
		});
	}
	if raw == "." || raw == ".." || raw.contains('/') || raw.contains('\\') {
		return Err(MutError::InvalidIdentifier {
			value:  raw.to_owned(),
			reason: "identifier must not contain path separators or traversal segments",
		});
	}
	if !raw
		.bytes()
		.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
	{
		return Err(MutError::InvalidIdentifier {
			value:  raw.to_owned(),
			reason: "identifier must contain only ASCII [A-Za-z0-9._-]",
		});
	}
	Ok(())
}

pub(crate) fn normalize_email(raw: &str) -> String {
	raw.trim().to_ascii_lowercase()
}

pub(crate) fn actor_slug(email: &str) -> String {
	let norm = normalize_email(email);
	let local = norm.split('@').next().unwrap_or("user");
	let mut out = String::with_capacity(local.len().min(24));
	let mut prev_dash = false;
	for ch in local.chars() {
		if ch.is_ascii_alphanumeric() {
			out.push(ch);
			prev_dash = false;
		} else if !prev_dash && !out.is_empty() {
			out.push('-');
			prev_dash = true;
		}
		if out.len() >= 24 {
			break;
		}
	}
	let trimmed = out.trim_matches('-');
	if trimmed.is_empty() {
		String::from("user")
	} else {
		trimmed.to_owned()
	}
}

pub(crate) fn active_intent_dir(workspace: &Path, intent_id: &str) -> PathBuf {
	let (root_name, found) = discover_workspace(workspace);
	let root = found.unwrap_or_else(|| workspace.join(root_name));
	root.join("active").join(intent_id)
}

pub(crate) fn resolve_existing_intent_dir(
	workspace: &Path,
	intent_id: &str,
) -> Result<PathBuf, MutError> {
	let (root_name, found) = discover_workspace(workspace);
	let root = found.unwrap_or_else(|| workspace.join(root_name));
	for sub in ["active", "intents", ".local/drafts"] {
		let candidate = root.join(sub).join(intent_id);
		if candidate.join("intent.json").is_file() {
			return Ok(candidate);
		}
	}
	Err(MutError::IntentNotFound { intent_id: intent_id.to_owned() })
}

fn fold_existing(intent_dir: &Path, intent_id: &str) -> Result<TeamIntentCard, MutError> {
	fold_intent_dir(intent_dir, "team")
		.ok_or_else(|| MutError::IntentNotFound { intent_id: intent_id.to_owned() })
}

fn build_receipt(
	intent_dir: &Path,
	intent_id: &str,
	ev: &IntentEventRecord,
	shard_path: PathBuf,
	new_epoch: u64,
) -> Result<MutationReceipt, MutError> {
	let card = fold_existing(intent_dir, intent_id)?;
	let contract_sha = compute_contract_sha(intent_dir)?;
	Ok(MutationReceipt {
		intent_id: intent_id.to_owned(),
		event_id: ev.event_id.clone(),
		event_type: ev.kind.clone(),
		new_epoch,
		shard_path,
		contract_sha,
		card,
	})
}

fn append_shard_event(
	intent_dir: &Path,
	intent_uuid: &str,
	epoch: u64,
	kind: &str,
	actor: &Actor,
	unit_id: Option<&str>,
	payload: Value,
) -> Result<(IntentEventRecord, PathBuf), MutError> {
	let events_dir = intent_dir.join("events");
	fs::create_dir_all(&events_dir)?;

	let shard_name = format!("{}.jsonl", actor.slug());
	let shard_path = events_dir.join(shard_name);

	let seq = next_shard_seq(&shard_path);
	let occurred_at_iso = next_monotonic_timestamp_iso(&events_dir);
	let email = actor.normalized_email();
	let event_id = generate_deterministic_uuid(kind, intent_uuid, &email, &occurred_at_iso, seq);

	let record = IntentEventRecord {
		schema_version: 1,
		event_id,
		intent_uuid: intent_uuid.to_owned(),
		seq,
		epoch,
		kind: kind.to_owned(),
		actor: EventActorRecord {
			email,
			name: actor.name.trim().to_owned(),
			role: actor.role.clone(),
			source: String::from("aiden-rust"),
		},
		occurred_at_iso,
		unit_id: unit_id.map(str::to_owned),
		payload,
	};

	let mut line = serde_json::to_string(&record)?;
	line.push('\n');
	let mut file = OpenOptions::new()
		.create(true)
		.append(true)
		.open(&shard_path)?;
	file.write_all(line.as_bytes())?;
	file.flush()?;

	Ok((record, shard_path))
}

fn next_shard_seq(shard_path: &Path) -> u64 {
	let Ok(raw) = fs::read_to_string(shard_path) else {
		return 1;
	};
	let mut max_seq = 0u64;
	for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
		if let Ok(val) = serde_json::from_str::<Value>(line)
			&& let Some(seq) = val.get("seq").and_then(Value::as_u64)
		{
			max_seq = max_seq.max(seq);
		}
	}
	max_seq.saturating_add(1)
}

fn next_monotonic_timestamp_iso(events_dir: &Path) -> String {
	let mut max_existing: Option<Timestamp> = None;
	if let Ok(entries) = fs::read_dir(events_dir) {
		for entry in entries.filter_map(Result::ok) {
			let p = entry.path();
			if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
				continue;
			}
			if let Ok(raw) = fs::read_to_string(&p) {
				for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
					if let Ok(val) = serde_json::from_str::<Value>(line)
						&& let Some(ts_str) = val.get("occurredAtIso").and_then(Value::as_str)
						&& let Ok(ts) = Timestamp::from_str(ts_str)
					{
						max_existing = Some(match max_existing {
							Some(cur) if cur >= ts => cur,
							_ => ts,
						});
					}
				}
			}
		}
	}

	let now = Timestamp::now();
	let chosen = match max_existing {
		Some(prev) if now <= prev => prev
			.checked_add(SignedDuration::from_millis(1))
			.unwrap_or(now),
		_ => now,
	};
	format_timestamp_ns(chosen)
}

fn format_timestamp_ns(ts: Timestamp) -> String {
	ts.strftime("%Y-%m-%dT%H:%M:%S.%9fZ").to_string()
}

struct GateOpenedInfo {
	kind:              GateKind,
	artifact_tree_sha: String,
	opened_by:         String,
}

fn find_latest_gate_opened(intent_dir: &Path, gate_id: &str) -> Option<GateOpenedInfo> {
	let events_dir = intent_dir.join("events");
	let entries = fs::read_dir(&events_dir).ok()?;
	let mut events: Vec<IntentEventRecord> = Vec::new();
	for entry in entries.filter_map(Result::ok) {
		let p = entry.path();
		if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
			continue;
		}
		if let Ok(raw) = fs::read_to_string(&p) {
			for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
				if let Ok(ev) = serde_json::from_str::<IntentEventRecord>(line) {
					events.push(ev);
				}
			}
		}
	}
	events.sort_by(|a, b| {
		a.occurred_at_iso
			.cmp(&b.occurred_at_iso)
			.then_with(|| a.epoch.cmp(&b.epoch))
			.then_with(|| a.seq.cmp(&b.seq))
			.then_with(|| a.event_id.cmp(&b.event_id))
	});

	let mut latest: Option<GateOpenedInfo> = None;
	for ev in events {
		if ev.kind == "GATE_OPENED"
			&& ev.payload.get("gateId").and_then(Value::as_str) == Some(gate_id)
		{
			let kind =
				if ev.payload.get("kind").and_then(Value::as_str) == Some("formal_second_reviewer") {
					GateKind::FormalSecondReviewer
				} else {
					GateKind::Lightweight
				};
			let sha = ev
				.payload
				.get("artifactTreeSha")
				.and_then(Value::as_str)
				.unwrap_or("")
				.to_owned();
			let opened_by = ev
				.payload
				.get("openedBy")
				.and_then(Value::as_str)
				.map_or_else(|| normalize_email(&ev.actor.email), normalize_email);
			latest = Some(GateOpenedInfo { kind, artifact_tree_sha: sha, opened_by });
		}
	}
	latest
}

fn collect_contract_files(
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
			collect_contract_files(root, &path, out)?;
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

pub(crate) fn is_forbidden_secret_filename(name: &str) -> bool {
	if name
		.get(..4)
		.is_some_and(|prefix| prefix.eq_ignore_ascii_case(".env"))
	{
		return true;
	}
	Path::new(name)
		.extension()
		.and_then(|ext| ext.to_str())
		.is_some_and(|ext| {
			ext.eq_ignore_ascii_case("pem")
				|| ext.eq_ignore_ascii_case("key")
				|| ext.eq_ignore_ascii_case("p12")
				|| ext.eq_ignore_ascii_case("pfx")
		})
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), MutError> {
	fs::create_dir_all(dst)?;
	let mut entries: Vec<PathBuf> = fs::read_dir(src)?
		.filter_map(Result::ok)
		.map(|e| e.path())
		.collect();
	entries.sort();
	for path in entries {
		let meta = fs::symlink_metadata(&path)?;
		if meta.file_type().is_symlink() {
			continue;
		}
		let Some(name) = path.file_name() else {
			continue;
		};
		let target = dst.join(name);
		if meta.is_dir() {
			copy_dir_recursive(&path, &target)?;
		} else if meta.is_file() {
			fs::copy(&path, &target)?;
		}
	}
	Ok(())
}

fn resolve_git_head_sha(workspace: &Path) -> Option<String> {
	let output = Command::new("git")
		.args(["rev-parse", "--verify", "HEAD"])
		.current_dir(workspace)
		.output()
		.ok()?;
	if !output.status.success() {
		return None;
	}
	let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
	(sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sha)
}

fn write_json_pretty<T: Serialize>(path: &Path, value: &T) -> Result<(), MutError> {
	let mut json = serde_json::to_string_pretty(value)?;
	json.push('\n');
	fs::write(path, json)?;
	Ok(())
}

fn generate_deterministic_uuid(
	tag: &str,
	subject: &str,
	actor: &str,
	timestamp_iso: &str,
	seq: u64,
) -> String {
	let mut hasher = Sha256::new();
	hasher.update(tag.as_bytes());
	hasher.update(b"|");
	hasher.update(subject.as_bytes());
	hasher.update(b"|");
	hasher.update(actor.as_bytes());
	hasher.update(b"|");
	hasher.update(timestamp_iso.as_bytes());
	hasher.update(b"|");
	hasher.update(seq.to_le_bytes());
	let digest = hasher.finalize();
	let mut bytes = [0u8; 16];
	bytes.copy_from_slice(&digest[..16]);
	bytes[6] = (bytes[6] & 0x0f) | 0x70;
	bytes[8] = (bytes[8] & 0x3f) | 0x80;
	let hex = hex_encode(&bytes);
	format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
	hex_encode(&Sha256::digest(bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(bytes.len() * 2);
	for b in bytes {
		let _ = write!(out, "{b:02x}");
	}
	out
}
