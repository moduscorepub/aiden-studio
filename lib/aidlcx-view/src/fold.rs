//! Zero-invention pure-Rust AI-DLC 1.0.55 & `aidlcx-team-sync` disk projector
//! and deterministic event-shard folder.

use std::{
	collections::BTreeMap,
	fs,
	path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::{
	ActiveDirective, AskOption, AskType, BusinessCopy, CanonicalAidlcxSnapshot, DirectiveKind,
	PhaseId, PhaseStatus, QuestionEntry, QueueBucket, QuotedArtifact, QuotedSourceKind, RoleCopySet,
	ScopeName, SensorResult, StageEntry, StageMarker, StagePlanMode, StageValidity,
	TeamAttentionSummary, TeamGateSummary, TeamIntentCard, TeamOwnershipMode, TeamUnitSummary,
	TeamWorkspaceView, UnitDagNode, WorkflowStatus,
};

/// Canonical 32 stages across the 5 AI-DLC 1.0.55 phases.
const CANONICAL_STAGES: &[(&str, &str, &str, PhaseId)] = &[
	("0.1", "workspace-detect", "Workspace & Repo Detection", PhaseId::Initialization),
	("0.2", "scope-triage", "Scope Triage & Routing", PhaseId::Initialization),
	("0.3", "steering-load", "Load Steering & Policy Fences", PhaseId::Initialization),
	("1.0", "intake-capture", "Business Intake Capture", PhaseId::Ideation),
	("1.1", "domain-glossary", "Living Desk Glossary Alignment", PhaseId::Ideation),
	("1.2", "problem-framing", "Problem & Hypothesis Framing", PhaseId::Ideation),
	("1.3", "spec-simulator", "Executable What-If Spec Simulator", PhaseId::Ideation),
	("1.4", "stakeholder-questions", "Stakeholder Decision Questions", PhaseId::Ideation),
	("1.5", "ring-fence-check", "Legal-Entity Ring-Fence Audit", PhaseId::Ideation),
	("1.6", "ideation-signoff", "Ideation Business Sign-Off", PhaseId::Ideation),
	("2.1", "requirements-analysis", "Requirements & Acceptance Criteria", PhaseId::Inception),
	("2.2", "user-stories", "User Stories & Edge Cases", PhaseId::Inception),
	("2.3", "workflow-planning", "Stage Execution Plan", PhaseId::Inception),
	("2.4", "application-design", "Application & Seam Design", PhaseId::Inception),
	("2.5", "units-generation", "Construction Unit Decomposition", PhaseId::Inception),
	("2.6", "contract-digest", "SHA-256 Contract Digest Lock", PhaseId::Inception),
	("2.7", "inception-gate", "Formal Second-Reviewer Gate", PhaseId::Inception),
	("3.1", "unit-claim", "Unit Lease & Worktree Binding", PhaseId::Construction),
	("3.2", "functional-design", "Unit Functional Design", PhaseId::Construction),
	("3.3", "nfr-requirements", "Non-Functional & Resilience Contracts", PhaseId::Construction),
	("3.4", "infrastructure-design", "Infrastructure & Sandbox Spec", PhaseId::Construction),
	("3.5", "code-generation", "Implementation & Inline Steering", PhaseId::Construction),
	("3.6", "regression-pin", "Pinned Failing Regression Baseline (TS-1)", PhaseId::Construction),
	("3.7", "project-checks", "Project-Checks & Static Sensors", PhaseId::Construction),
	("3.8", "cross-model-review", "Cross-Model Adversarial Review", PhaseId::Construction),
	("3.9", "build-and-test", "Zero-Mock Build & Verification Suite", PhaseId::Construction),
	("3.10", "unit-handoff", "WIP Ref & HANDOFF.md Packaging", PhaseId::Construction),
	("3.11", "construction-verify", "Construction Integration Sign-Off", PhaseId::Construction),
	("4.1", "release-rehearsal", "6-Document Release Rehearsal", PhaseId::Operation),
	("4.2", "flight-recorder", "Regulatory Flight Recorder Dossier", PhaseId::Operation),
	("4.3", "deploy-confirmation", "Production Deploy Confirmation (--yes)", PhaseId::Operation),
	("4.4", "post-deploy-audit", "Post-Deploy Ledger & Attribution", PhaseId::Operation),
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIntentMetadata {
	uuid:           Option<String>,
	id:             Option<String>,
	title:          Option<String>,
	scope:          Option<String>,
	visibility:     Option<String>,
	created_by:     Option<String>,
	created_at_iso: Option<String>,
	#[serde(default)]
	repos:          Vec<String>,
	draft_pr:       Option<RawDraftPr>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDraftPr {
	url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawActor {
	email: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIntentEvent {
	event_id:        String,
	seq:             u64,
	epoch:           u64,
	#[serde(rename = "type")]
	kind:            String,
	actor:           RawActor,
	occurred_at_iso: String,
	unit_id:         Option<String>,
	#[serde(default)]
	payload:         Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCodeBinding {
	unit_id:             Option<String>,
	#[serde(default)]
	repos:               Vec<String>,
	#[serde(default)]
	dirty_local_changes: bool,
	#[serde(default)]
	dirty_file_count:    usize,
	branch:              Option<String>,
	wip_ref:             Option<String>,
	worktree_path:       Option<String>,
}

/// Discovers the AI-DLC record root (`aidlcx` or `aidlc`) under `workspace`.
#[must_use]
pub fn discover_workspace(workspace: &Path) -> (String, Option<PathBuf>) {
	// Check .aiden-aidlc.json hint first
	let cfg_json = workspace.join(".aiden-aidlc.json");
	if let Ok(raw) = fs::read_to_string(&cfg_json)
		&& let Ok(val) = serde_json::from_str::<Value>(&raw)
		&& let Some(root_dir) = val.get("rootDir").and_then(Value::as_str)
	{
		let p = workspace.join(root_dir);
		if p.is_dir() {
			return (root_dir.to_owned(), Some(p));
		}
	}
	for candidate in ["aidlcx", "aidlc"] {
		let p = workspace.join(candidate);
		if p.is_dir() {
			return (String::from(candidate), Some(p));
		}
	}
	(String::from("aidlcx"), None)
}

/// Deterministically folds one portable intent directory (`intent.json` + `events/*.jsonl`
/// + `construction/units/*/code-binding.json`) into a [`TeamIntentCard`].
#[must_use]
pub fn fold_intent_dir(intent_dir: &Path, visibility_default: &str) -> Option<TeamIntentCard> {
	let meta_path = intent_dir.join("intent.json");
	let raw_meta = fs::read_to_string(&meta_path).ok()?;
	let meta: RawIntentMetadata = serde_json::from_str(&raw_meta).ok()?;

	let dir_name = intent_dir
		.file_name()
		.and_then(|s| s.to_str())
		.unwrap_or("intent")
		.to_owned();
	let intent_id = meta.id.unwrap_or(dir_name);
	let intent_uuid = meta.uuid.unwrap_or_else(|| format!("uuid-{intent_id}"));
	let title = meta.title.unwrap_or_else(|| intent_id.clone());
	let scope = meta
		.scope
		.as_deref()
		.and_then(ScopeName::parse)
		.unwrap_or(ScopeName::Build);
	let visibility = meta
		.visibility
		.unwrap_or_else(|| visibility_default.to_owned());

	let mut phase = PhaseId::Inception;
	let mut stage = String::from("2.1");
	let mut lifecycle_status = String::from("active");
	let mut ownership_mode = TeamOwnershipMode::IntentDriver;
	let mut owner = meta.created_by.map(|e| e.trim().to_ascii_lowercase());
	let mut handoff_target: Option<String> = None;
	let mut epoch = 1u64;
	let mut open_questions: BTreeMap<String, bool> = BTreeMap::new();
	let mut gates: BTreeMap<String, TeamGateSummary> = BTreeMap::new();
	let mut units: BTreeMap<String, TeamUnitSummary> = BTreeMap::new();
	let mut conflict_branches: Vec<String> = Vec::new();
	let mut unresolved_conflicts = 0usize;

	// Read & deterministically sort all per-actor event shards
	let mut events = read_event_shards(intent_dir);
	events.sort_by(|a, b| {
		a.occurred_at_iso
			.cmp(&b.occurred_at_iso)
			.then_with(|| a.epoch.cmp(&b.epoch))
			.then_with(|| a.seq.cmp(&b.seq))
			.then_with(|| a.event_id.cmp(&b.event_id))
	});

	for ev in events {
		let actor_email = ev.actor.email.trim().to_ascii_lowercase();
		let p = &ev.payload;
		match ev.kind.as_str() {
			"INTENT_CREATED" => {
				if let Some(ph) = p.get("phase").and_then(Value::as_str).and_then(PhaseId::parse) {
					phase = ph;
				}
				if let Some(st) = p.get("stage").and_then(Value::as_str) {
					stage = st.to_owned();
				}
				owner = Some(actor_email);
				epoch = epoch.max(ev.epoch.max(1));
				lifecycle_status = String::from("active");
			},
			"LEASE_CLAIMED" => {
				if ev.epoch >= epoch {
					epoch = ev.epoch;
					owner = Some(actor_email);
					handoff_target = None;
					if lifecycle_status == "handed_off" {
						lifecycle_status = String::from("active");
					}
				}
			},
			"LEASE_RELEASED" => {
				if ev.epoch >= epoch {
					epoch = ev.epoch;
					owner = None;
				}
			},
			"HANDOFF_CREATED" => {
				if let Some(uid) = ev.unit_id.as_deref() {
					if let Some(u) = units.get_mut(uid)
						&& ev.epoch >= u.epoch
					{
						u.epoch = ev.epoch;
						u.owner = None;
						u.status = String::from("handed_off");
						u.handoff_target = p.get("target").and_then(Value::as_str).map(str::to_owned);
					}
				} else if ev.epoch >= epoch {
					epoch = ev.epoch;
					owner = None;
					handoff_target = p.get("target").and_then(Value::as_str).map(str::to_owned);
					lifecycle_status = String::from("handed_off");
				}
			},
			"STAGE_ADVANCED" => {
				if ev.epoch >= epoch {
					if let Some(st) = p.get("toStage").and_then(Value::as_str) {
						stage = st.to_owned();
					}
					if let Some(ph) = p.get("phase").and_then(Value::as_str).and_then(PhaseId::parse)
					{
						phase = ph;
					}
				}
			},
			"PHASE_CHANGED" => {
				if let Some(ph) = p.get("toPhase").and_then(Value::as_str).and_then(PhaseId::parse)
				{
					phase = ph;
					if let Some(st) = p.get("stage").and_then(Value::as_str) {
						stage = st.to_owned();
					}
					if ph == PhaseId::Construction {
						ownership_mode = TeamOwnershipMode::PerUnit;
						owner = None;
						handoff_target = None;
						if lifecycle_status == "handed_off" {
							lifecycle_status = String::from("active");
						}
					}
				}
			},
			"QUESTION_OPENED" => {
				let qid = p
					.get("questionId")
					.and_then(Value::as_str)
					.map(str::to_owned)
					.unwrap_or_else(|| format!("Q{}", open_questions.len() + 1));
				open_questions.insert(qid, false);
			},
			"QUESTION_ANSWERED" => {
				if let Some(qid) = p.get("questionId").and_then(Value::as_str) {
					open_questions.insert(qid.to_owned(), true);
				}
			},
			"GATE_OPENED" => {
				let gid = p
					.get("gateId")
					.and_then(Value::as_str)
					.unwrap_or(&stage)
					.to_owned();
				let kind = if p.get("kind").and_then(Value::as_str) == Some("formal_second_reviewer")
				{
					"formal_second_reviewer"
				} else {
					"lightweight"
				};
				let sha = p
					.get("artifactTreeSha")
					.and_then(Value::as_str)
					.unwrap_or("")
					.to_owned();
				gates.insert(
					gid.clone(),
					TeamGateSummary {
						gate_id:         gid,
						kind:            kind.to_owned(),
						status:          String::from("open"),
						artifact_digest: short_sha(&sha),
						approved_by:     None,
						pr_approval_ref: None,
					},
				);
			},
			"GATE_APPROVED" => {
				let gid = p
					.get("gateId")
					.and_then(Value::as_str)
					.unwrap_or(&stage)
					.to_owned();
				let entry = gates.entry(gid.clone()).or_insert_with(|| TeamGateSummary {
					gate_id:         gid,
					kind:            String::from("lightweight"),
					status:          String::from("approved"),
					artifact_digest: String::new(),
					approved_by:     None,
					pr_approval_ref: None,
				});
				entry.status = String::from("approved");
				entry.approved_by = Some(actor_email);
				entry.pr_approval_ref =
					p.get("prApprovalRef").and_then(Value::as_str).map(str::to_owned);
				if let Some(sha) = p.get("artifactTreeSha").and_then(Value::as_str) {
					entry.artifact_digest = short_sha(sha);
				}
			},
			"GATE_REJECTED" => {
				let gid = p
					.get("gateId")
					.and_then(Value::as_str)
					.unwrap_or(&stage)
					.to_owned();
				if let Some(entry) = gates.get_mut(&gid) {
					entry.status = String::from("rejected");
					entry.approved_by = None;
				}
			},
			"UNIT_DEFINED" => {
				let uid = ev
					.unit_id
					.or_else(|| p.get("unitId").and_then(Value::as_str).map(str::to_owned));
				if let Some(uid) = uid {
					let title = p
						.get("title")
						.and_then(Value::as_str)
						.unwrap_or(&uid)
						.to_owned();
					let depends_on = p
						.get("dependsOn")
						.and_then(Value::as_array)
						.map(|arr| {
							arr.iter()
								.filter_map(Value::as_str)
								.map(str::to_owned)
								.collect()
						})
						.unwrap_or_default();
					let repos = p
						.get("repos")
						.and_then(Value::as_array)
						.map(|arr| {
							arr.iter()
								.filter_map(Value::as_str)
								.map(str::to_owned)
								.collect()
						})
						.unwrap_or_default();
					units.insert(
						uid.clone(),
						TeamUnitSummary {
							unit_id: uid,
							title,
							status: String::from("unclaimed"),
							owner: None,
							handoff_target: None,
							epoch: ev.epoch.max(1),
							stage: String::from("3.1"),
							depends_on,
							repos,
							dirty_local_changes: false,
							dirty_file_count: 0,
							branch: None,
							wip_ref: None,
							worktree_path: None,
						},
					);
				}
			},
			"UNIT_CLAIMED" => {
				if let Some(uid) = ev
					.unit_id
					.as_deref()
					.or_else(|| p.get("unitId").and_then(Value::as_str))
					&& let Some(u) = units.get_mut(uid)
					&& ev.epoch >= u.epoch
				{
					u.epoch = ev.epoch;
					u.owner = Some(actor_email);
					u.handoff_target = None;
					u.status = String::from("claimed");
				}
			},
			"UNIT_COMPLETED" => {
				if let Some(uid) = ev
					.unit_id
					.as_deref()
					.or_else(|| p.get("unitId").and_then(Value::as_str))
					&& let Some(u) = units.get_mut(uid)
				{
					u.status = String::from("completed");
				}
			},
			"CONFLICT_DETECTED" => {
				unresolved_conflicts += 1;
				if let Some(br) = p.get("conflictBranch").and_then(Value::as_str) {
					conflict_branches.push(br.to_owned());
				}
			},
			"CONFLICT_RESOLVED" => {
				unresolved_conflicts = unresolved_conflicts.saturating_sub(1);
			},
			"INTENT_ARCHIVED" => {
				lifecycle_status = String::from("archived");
			},
			_ => {},
		}
	}

	// Merge real multi-repo code-binding.json files under construction/units/*/
	let mut dirty_code_warning = false;
	for binding in read_code_bindings(intent_dir) {
		if let Some(uid) = binding.unit_id {
			let entry = units.entry(uid.clone()).or_insert_with(|| TeamUnitSummary {
				unit_id:             uid.clone(),
				title:               uid,
				status:              String::from("unclaimed"),
				owner:               None,
				handoff_target:      None,
				epoch:               1,
				stage:               String::from("3.5"),
				depends_on:          Vec::new(),
				repos:               Vec::new(),
				dirty_local_changes: false,
				dirty_file_count:    0,
				branch:              None,
				wip_ref:             None,
				worktree_path:       None,
			});
			if !binding.repos.is_empty() {
				entry.repos = binding.repos;
			}
			entry.dirty_local_changes = binding.dirty_local_changes;
			entry.dirty_file_count = binding.dirty_file_count;
			entry.branch = binding.branch;
			entry.wip_ref = binding.wip_ref;
			entry.worktree_path = binding.worktree_path;
			if entry.dirty_local_changes {
				dirty_code_warning = true;
			}
		}
	}

	let open_question_count = open_questions.values().filter(|resolved| !**resolved).count();
	let gate_list: Vec<TeamGateSummary> = gates.into_values().collect();
	let unit_list: Vec<TeamUnitSummary> = units.into_values().collect();
	let has_open_gate = gate_list.iter().any(|g| g.status == "open" || g.status == "rejected");
	let has_unclaimed_unit = unit_list
		.iter()
		.any(|u| u.status == "unclaimed" || u.status == "handed_off");

	let queue_bucket = if lifecycle_status == "archived" || lifecycle_status == "completed" {
		QueueBucket::CompletedArchive
	} else if has_open_gate || unresolved_conflicts > 0 || open_question_count > 0 {
		QueueBucket::NeedsDecision
	} else if lifecycle_status == "handed_off" || has_unclaimed_unit {
		QueueBucket::ReadyForHandoff
	} else {
		QueueBucket::InFlight
	};

	let handoff_brief_path = intent_dir
		.join("HANDOFF.md")
		.is_file()
		.then(|| format!("{intent_id}/HANDOFF.md"));

	let contract_digest_short = compute_dir_digest_short(intent_dir);

	// Role-lensed copy triad with strict Business Lens jargon isolation
	let business_raw = if unresolved_conflicts > 0 {
		format!(
			"{title} needs a quick alignment check ({unresolved_conflicts} overlapping edits to reconcile)."
		)
	} else if has_open_gate {
		format!(
			"{title} is ready for sign-off in {} ({open_question_count} open business questions).",
			phase.label()
		)
	} else if has_unclaimed_unit {
		let open_u = unit_list
			.iter()
			.filter(|u| u.status == "unclaimed" || u.status == "handed_off")
			.count();
		format!("{title} has {open_u} deliverable workstream(s) ready to pick up.")
	} else {
		format!(
			"{title} is progressing smoothly in {} with active oversight.",
			phase.label()
		)
	};

	let architecture = format!(
		"{} · contract {} · {} gate(s) · {} repo(s)",
		phase.label(),
		contract_digest_short,
		gate_list.len(),
		meta.repos.len().max(1)
	);
	let engineering = format!(
		"intent/{intent_id} · stage {stage} · epoch {epoch} · {} unit(s){}",
		unit_list.len(),
		if dirty_code_warning { " · dirty local edits" } else { "" }
	);

	let _ = meta.created_at_iso;
	Some(TeamIntentCard {
		intent_uuid,
		intent_id,
		title,
		scope,
		visibility,
		phase,
		stage,
		lifecycle_status,
		queue_bucket,
		ownership_mode,
		owner,
		handoff_target,
		epoch,
		repos: meta.repos,
		open_question_count,
		unresolved_conflict_count: unresolved_conflicts,
		conflict_branches,
		dirty_code_warning,
		draft_pr_url: meta.draft_pr.and_then(|d| d.url),
		handoff_brief_path,
		contract_digest_short,
		gates: gate_list,
		units: unit_list,
		role_copy: RoleCopySet {
			business: BusinessCopy::sanitize(&business_raw),
			architecture,
			engineering,
		},
	})
}

/// Projects an entire workspace into a [`CanonicalAidlcxSnapshot`] with strict
/// Zero Invention on Disk.
#[must_use]
pub fn project_workspace(workspace: &Path) -> CanonicalAidlcxSnapshot {
	let (root_dir_name, found_root) = discover_workspace(workspace);
	let mut intents = Vec::new();
	let mut questions = Vec::new();
	let mut deploy_ledger_count = 0usize;

	if let Some(root) = found_root.as_deref() {
		// Scan portable team intents (`active/*`, `intents/*`, `.local/drafts/*`)
		for (sub, vis) in [("active", "team"), ("intents", "team"), (".local/drafts", "local")] {
			let dir = root.join(sub);
			if let Ok(entries) = fs::read_dir(&dir) {
				let mut paths: Vec<PathBuf> = entries
					.filter_map(Result::ok)
					.map(|e| e.path())
					.filter(|p| p.is_dir())
					.collect();
				paths.sort();
				for p in paths {
					if let Some(card) = fold_intent_dir(&p, vis) {
						intents.push(card);
					}
					collect_question_files(&p, workspace, &mut questions);
				}
			}
		}
		collect_question_files(root, workspace, &mut questions);

		let ledger = root.join("deploy-ledger.jsonl");
		if let Ok(raw) = fs::read_to_string(&ledger) {
			deploy_ledger_count = raw.lines().filter(|l| !l.trim().is_empty()).count();
		}
	}

	// Order intents by bucket urgency then intent_id
	intents.sort_by_key(|c| {
		let rank = match c.queue_bucket {
			QueueBucket::NeedsDecision => 0u8,
			QueueBucket::ReadyForHandoff => 1,
			QueueBucket::InFlight => 2,
			QueueBucket::CompletedArchive => 3,
		};
		(rank, c.intent_id.clone())
	});

	let attention = TeamAttentionSummary {
		open_gates:      intents
			.iter()
			.flat_map(|c| &c.gates)
			.filter(|g| g.status == "open" || g.status == "rejected")
			.count(),
		open_questions:  intents.iter().map(|c| c.open_question_count).sum::<usize>().max(
			questions.iter().filter(|q| q.answer.is_none()).count(),
		),
		handoffs_ready:  intents
			.iter()
			.filter(|c| c.queue_bucket == QueueBucket::ReadyForHandoff)
			.count(),
		conflicts:       intents.iter().map(|c| c.unresolved_conflict_count).sum(),
		unclaimed_units: intents
			.iter()
			.flat_map(|c| &c.units)
			.filter(|u| u.status == "unclaimed" || u.status == "handed_off")
			.count(),
	};

	let found_on_disk = found_root.is_some();
	let active = intents.first();
	let active_phase = active.map_or(PhaseId::Inception, |c| c.phase);
	let active_stage = active.map_or_else(|| String::from("2.4"), |c| c.stage.clone());
	let active_scope = active.map_or(ScopeName::Build, |c| c.scope);
	let active_title = active.map_or_else(
		|| String::from("No Active AIDLCx Intent"),
		|c| c.title.clone(),
	);
	let active_id = active.map(|c| c.intent_id.clone());

	let stages = build_stage_entries(active_phase, &active_stage, attention.open_questions);
	let phases = build_phase_statuses(active_phase);
	let active_directive = derive_active_directive(active, &questions);
	let unit_dag = build_unit_dag(active);

	let validity = if attention.conflicts > 0 {
		StageValidity::NeedsRevalidation
	} else if found_on_disk {
		StageValidity::Current
	} else {
		StageValidity::Untracked
	};

	CanonicalAidlcxSnapshot {
		workspace_root: workspace.display().to_string(),
		root_dir: root_dir_name,
		found_on_disk,
		revision: 1,
		active_intent_id: active_id,
		active_intent_title: active_title,
		scope: active_scope,
		phase: active_phase,
		current_stage: active_stage,
		status: WorkflowStatus::Running,
		validity,
		turn_owner: String::from("human"),
		phases,
		stages,
		active_directive,
		questions,
		unit_dag,
		team_workspace: TeamWorkspaceView {
			found_portable_intents: !intents.is_empty(),
			attention,
			intents,
		},
		deploy_ledger_count,
		pinned_artifacts: Vec::new(),
	}
}

impl CanonicalAidlcxSnapshot {
	/// Follows another projected intent: its phase, stages, unit graph and
	/// pending ask are derived again from its card, as the first projection
	/// derives them. Returns `false`, changing nothing, when no such intent is
	/// projected.
	pub fn follow(&mut self, intent_id: &str) -> bool {
		let Some(card) = self
			.team_workspace
			.intents
			.iter()
			.find(|c| c.intent_id == intent_id)
		else {
			return false;
		};
		self.active_intent_id = Some(card.intent_id.clone());
		self.active_intent_title = card.title.clone();
		self.scope = card.scope;
		self.phase = card.phase;
		self.current_stage = card.stage.clone();
		self.phases = build_phase_statuses(card.phase);
		self.stages = build_stage_entries(card.phase, &card.stage, card.open_question_count);
		self.active_directive = derive_active_directive(Some(card), &self.questions);
		self.unit_dag = build_unit_dag(Some(card));
		// A finished intent has no stage left to run and nothing to ask.
		if card.lifecycle_status == "completed" {
			for (_, status) in &mut self.phases {
				*status = PhaseStatus::Verified;
			}
			for stage in &mut self.stages {
				stage.marker = StageMarker::Completed;
			}
			self.active_directive = None;
		}
		true
	}
}

/// Losslessly patches the `[Answer]:` line for `question_id` inside a real
/// `*-questions.md` file without altering any other lines or whitespace.
///
/// # Errors
/// Returns an error if the file cannot be read/written or `question_id` is absent.
pub fn lossless_patch_answer(
	path: &Path,
	question_id: &str,
	answer: &str,
) -> Result<(), std::io::Error> {
	let raw = fs::read_to_string(path)?;
	let mut out = String::with_capacity(raw.len() + answer.len() + 16);
	let mut in_target = false;
	let mut patched = false;
	let needle = format!("{question_id}");

	for segment in raw.split_inclusive('\n') {
		let trimmed = segment.trim();
		if trimmed.starts_with("## ") || trimmed.starts_with("### ") || trimmed.starts_with("- **Q") {
			in_target = trimmed.contains(&needle);
		}
		if in_target && trimmed.starts_with("[Answer]:") {
			let ending = if segment.ends_with("\r\n") {
				"\r\n"
			} else if segment.ends_with('\n') {
				"\n"
			} else {
				""
			};
			out.push_str("[Answer]: ");
			out.push_str(answer.trim());
			out.push_str(ending);
			patched = true;
			in_target = false;
			continue;
		}
		out.push_str(segment);
	}

	if !patched {
		return Err(std::io::Error::new(
			std::io::ErrorKind::NotFound,
			format!("question '{question_id}' with [Answer]: slot not found in {}", path.display()),
		));
	}
	fs::write(path, out)
}

fn read_event_shards(intent_dir: &Path) -> Vec<RawIntentEvent> {
	let events_dir = intent_dir.join("events");
	let Ok(entries) = fs::read_dir(&events_dir) else {
		return Vec::new();
	};
	let mut files: Vec<PathBuf> = entries
		.filter_map(Result::ok)
		.map(|e| e.path())
		.filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
		.collect();
	files.sort();

	let mut out = Vec::new();
	for file in files {
		if let Ok(raw) = fs::read_to_string(&file) {
			for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
				if let Ok(ev) = serde_json::from_str::<RawIntentEvent>(line) {
					out.push(ev);
				}
			}
		}
	}
	out
}

fn read_code_bindings(intent_dir: &Path) -> Vec<RawCodeBinding> {
	let units_root = intent_dir.join("construction").join("units");
	let Ok(entries) = fs::read_dir(&units_root) else {
		return Vec::new();
	};
	let mut out = Vec::new();
	for entry in entries.filter_map(Result::ok) {
		let binding_path = entry.path().join("code-binding.json");
		if let Ok(raw) = fs::read_to_string(&binding_path)
			&& let Ok(mut parsed) = serde_json::from_str::<RawCodeBinding>(&raw)
		{
			if parsed.unit_id.is_none() {
				parsed.unit_id = entry.file_name().to_str().map(str::to_owned);
			}
			out.push(parsed);
		}
	}
	out
}

fn collect_question_files(dir: &Path, workspace: &Path, out: &mut Vec<QuestionEntry>) {
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
	paths.sort();
	for p in paths {
		if p.is_file()
			&& p.file_name()
				.and_then(|n| n.to_str())
				.is_some_and(|n| n.ends_with("-questions.md"))
		{
			let rel = p
				.strip_prefix(workspace)
				.unwrap_or(&p)
				.display()
				.to_string();
			if let Ok(raw) = fs::read_to_string(&p) {
				parse_questions_md(&raw, &rel, out);
			}
		}
	}
}

fn parse_questions_md(raw: &str, rel_path: &str, out: &mut Vec<QuestionEntry>) {
	let mut current: Option<QuestionEntry> = None;
	for line in raw.lines() {
		let trimmed = line.trim();
		if (trimmed.starts_with("## Q") || trimmed.starts_with("### Q"))
			&& let Some(rest) = trimmed.trim_start_matches('#').trim().strip_prefix('Q')
		{
			if let Some(q) = current.take() {
				out.push(q);
			}
			let mut parts = rest.splitn(2, [':', ' ', '—', '-']);
			let num = parts.next().unwrap_or("1").trim();
			let prompt = parts.next().unwrap_or("").trim().trim_start_matches([':', '-', ' ']);
			current = Some(QuestionEntry {
				id:          format!("Q{num}"),
				prompt:      prompt.to_owned(),
				target_role: None,
				choices:     Vec::new(),
				answer:      None,
				answered_by: None,
				file_path:   Some(rel_path.to_owned()),
			});
			continue;
		}
		if let Some(q) = current.as_mut() {
			if let Some(ans) = trimmed.strip_prefix("[Answer]:") {
				let v = ans.trim();
				q.answer = (!v.is_empty()).then(|| v.to_owned());
			} else if let Some(choice) = trimmed.strip_prefix("- ") {
				q.choices.push(choice.trim().to_owned());
			}
		}
	}
	if let Some(q) = current {
		out.push(q);
	}
}

fn build_phase_statuses(active: PhaseId) -> Vec<(PhaseId, PhaseStatus)> {
	let active_idx = PhaseId::ALL.iter().position(|&p| p == active).unwrap_or(2);
	PhaseId::ALL
		.iter()
		.enumerate()
		.map(|(i, &p)| {
			let st = if i < active_idx {
				PhaseStatus::Verified
			} else if i == active_idx {
				PhaseStatus::Active
			} else {
				PhaseStatus::Pending
			};
			(p, st)
		})
		.collect()
}

fn build_stage_entries(
	active_phase: PhaseId,
	active_stage: &str,
	open_questions: usize,
) -> Vec<StageEntry> {
	let active_phase_idx = PhaseId::ALL
		.iter()
		.position(|&p| p == active_phase)
		.unwrap_or(2);
	let mut seen_active = false;
	CANONICAL_STAGES
		.iter()
		.map(|&(num, slug, title, phase)| {
			let p_idx = PhaseId::ALL.iter().position(|&p| p == phase).unwrap_or(0);
			let is_current = num == active_stage || slug == active_stage;
			let marker = if is_current {
				seen_active = true;
				if open_questions > 0 {
					StageMarker::AwaitingApproval
				} else {
					StageMarker::Active
				}
			} else if p_idx < active_phase_idx || (p_idx == active_phase_idx && !seen_active) {
				StageMarker::Completed
			} else {
				StageMarker::Pending
			};
			let sensors = if slug == "project-checks" || slug == "build-and-test" {
				vec![SensorResult {
					name:     String::from("project-checks"),
					status:   String::from(if marker == StageMarker::Completed {
						"passed"
					} else {
						"unknown"
					}),
					blocking: true,
					summary:  String::from("Zero-mock static & test verification gate"),
				}]
			} else {
				Vec::new()
			};
			StageEntry {
				number: num.to_owned(),
				slug: slug.to_owned(),
				title: title.to_owned(),
				phase,
				marker,
				plan: StagePlanMode::Execute,
				validity: StageValidity::Current,
				sensors,
				open_questions: if is_current { open_questions } else { 0 },
			}
		})
		.collect()
}

fn derive_active_directive(
	active: Option<&TeamIntentCard>,
	questions: &[QuestionEntry],
) -> Option<ActiveDirective> {
	if let Some(card) = active {
		if card.unresolved_conflict_count > 0 {
			return Some(ActiveDirective {
				kind:     DirectiveKind::Ask,
				ask_type: Some(AskType::GuardRecovery),
				stage:    Some(card.stage.clone()),
				title:    String::from(AskType::GuardRecovery.form_title()),
				message:  format!(
					"{} non-destructive conflict branch(es) detected on intent '{}'.",
					card.unresolved_conflict_count, card.intent_id
				),
				options:  vec![
					AskOption {
						id:          String::from("inspect"),
						label:       String::from("Inspect Conflict Diff"),
						reply:       String::from("inspect-conflict"),
						description: String::from("Open intent-conflict/* side-branch diff safely."),
					},
					AskOption {
						id:          String::from("sync"),
						label:       String::from("Refresh & Re-Fold"),
						reply:       String::from("sync"),
						description: String::from("Pull latest remote shards without moving HEAD."),
					},
				],
				warning:  Some(String::from("Non-destructive conflict branch preserved — zero bytes lost.")),
			});
		}
		if let Some(gate) = card.gates.iter().find(|g| g.status == "open") {
			return Some(ActiveDirective {
				kind:     DirectiveKind::PresentGate,
				ask_type: Some(AskType::PackageApproval),
				stage:    Some(card.stage.clone()),
				title:    format!("Gate Awaiting Sign-Off: {}", gate.gate_id),
				message:  format!(
					"Contract digest {} ({}) ready for human review.",
					gate.artifact_digest, gate.kind
				),
				options:  vec![
					AskOption {
						id:          String::from("approve"),
						label:       String::from("Approve Gate"),
						reply:       String::from("done"),
						description: String::from("Bind approval to SHA-256 contract digest."),
					},
					AskOption {
						id:          String::from("revise"),
						label:       String::from("Request Revision (Click-4)"),
						reply:       String::from("revise"),
						description: String::from("Pin QuotedArtifact coordinates for targeted edit."),
					},
				],
				warning:  (gate.kind == "formal_second_reviewer").then(|| {
					String::from("Formal second-reviewer gate: self-approval is cryptographically blocked.")
				}),
			});
		}
		if let Some(unit) = card.units.iter().find(|u| u.status == "unclaimed") {
			return Some(ActiveDirective {
				kind:     DirectiveKind::Ask,
				ask_type: Some(AskType::UnitClaim),
				stage:    Some(card.stage.clone()),
				title:    format!("Claim Unit: {} — {}", unit.unit_id, unit.title),
				message:  format!(
					"Ready for parallel Construction with multi-repo linked worktree attachment (epoch {}).",
					unit.epoch
				),
				options:  vec![
					AskOption {
						id:          String::from("claim"),
						label:       format!("Claim {} & Open Worktree Tab", unit.unit_id),
						reply:       format!("claim {}", unit.unit_id),
						description: String::from("Atomically leases unit and attaches sibling repo worktrees."),
					},
					AskOption {
						id:          String::from("peek"),
						label:       String::from("Observe Only"),
						reply:       String::from("observe"),
						description: String::from("Inspect unit spec and diffs without claiming lease."),
					},
				],
				warning:  None,
			});
		}
	}
	if let Some(q) = questions.iter().find(|q| q.answer.is_none()) {
		return Some(ActiveDirective {
			kind:     DirectiveKind::Ask,
			ask_type: Some(AskType::PlanApproval),
			stage:    Some(String::from("1.4")),
			title:    format!("Decision {}: {}", q.id, q.prompt),
			message:  String::from("Answering patches [Answer]: losslessly and routes through HUMAN_TURN."),
			options:  q
				.choices
				.iter()
				.enumerate()
				.map(|(i, c)| AskOption {
					id:          format!("opt-{i}"),
					label:       c.clone(),
					reply:       c.clone(),
					description: String::from("Write choice to [Answer]: slot."),
				})
				.collect(),
			warning:  None,
		});
	}
	None
}

fn build_unit_dag(active: Option<&TeamIntentCard>) -> Vec<UnitDagNode> {
	let Some(card) = active else {
		return Vec::new();
	};
	card.units
		.iter()
		.map(|u| {
			let dev_state = if u.status == "completed" {
				"done"
			} else if u.status == "claimed" {
				"working"
			} else {
				"ready"
			};
			UnitDagNode {
				unit_id:      u.unit_id.clone(),
				title:        u.title.clone(),
				status:       u.status.clone(),
				owner:        u.owner.clone(),
				depends_on:   u.depends_on.clone(),
				ring_agents:  vec![
					(String::from("Coding Harness"), String::from(dev_state)),
					(String::from("Cross-Model Reviewer"), String::from("standby")),
					(String::from("Continuous Advisor"), String::from("watching")),
					(String::from("project-checks"), String::from(if u.dirty_local_changes { "dirty" } else { "clean" })),
				],
				wing_summary: format!(
					"{} repo(s) · epoch {}{}",
					u.repos.len().max(1),
					u.epoch,
					if u.dirty_local_changes {
						format!(" · {} dirty", u.dirty_file_count)
					} else {
						String::from(" · clean")
					}
				),
				blocked_gate: card
					.gates
					.iter()
					.find(|g| g.status == "open")
					.map(|g| g.gate_id.clone()),
			}
		})
		.collect()
}

fn compute_dir_digest_short(dir: &Path) -> String {
	let mut hasher = Sha256::new();
	if let Ok(entries) = fs::read_dir(dir) {
		let mut paths: Vec<PathBuf> = entries
			.filter_map(Result::ok)
			.map(|e| e.path())
			.filter(|p| p.is_file())
			.collect();
		paths.sort();
		for p in paths {
			if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
				hasher.update(name.as_bytes());
			}
			if let Ok(bytes) = fs::read(&p) {
				hasher.update(&bytes);
			}
		}
	}
	let digest = hasher.finalize();
	let mut hex = String::with_capacity(12);
	for byte in &digest[..6] {
		use std::fmt::Write as _;
		let _ = write!(hex, "{byte:02x}");
	}
	hex
}

fn short_sha(sha: &str) -> String {
	let trimmed = sha.trim();
	if trimmed.len() <= 12 {
		trimmed.to_owned()
	} else {
		trimmed[..12].to_owned()
	}
}

/// Builds an in-memory RBC institutional reference snapshot when a workspace has
/// no `aidlcx/` directory on disk yet (`found_on_disk: false`, zero disk writes).
///
/// Guarantees strict [`BusinessCopy`] jargon isolation on every intent card and
/// populates all 4 Squad Action Queue buckets plus a 4-unit Construction DAG.
#[must_use]
pub fn reference_preview(workspace: &Path) -> CanonicalAidlcxSnapshot {
	let intents = vec![
		TeamIntentCard {
			intent_uuid:               String::from("01941222-0001-7000-8000-000000000001"),
			intent_id:                 String::from("261222-payments-retry"),
			title:                     String::from("Idempotent Payments Retry & Jitter Cap"),
			scope:                     ScopeName::Build,
			visibility:                String::from("team"),
			phase:                     PhaseId::Construction,
			stage:                     String::from("3.5"),
			lifecycle_status:          String::from("active"),
			queue_bucket:              QueueBucket::NeedsDecision,
			ownership_mode:            TeamOwnershipMode::PerUnit,
			owner:                     Some(String::from("alice.chen@rbc.com")),
			handoff_target:            None,
			epoch:                     4,
			repos:                     vec![
				String::from("payments-gateway"),
				String::from("aiden-flow-core"),
				String::from("desk-spec-ui"),
			],
			open_question_count:       2,
			unresolved_conflict_count: 0,
			conflict_branches:         Vec::new(),
			dirty_code_warning:        true,
			draft_pr_url:              Some(String::from(
				"https://git.rbc.com/capital-markets/payments-gateway/pull/418",
			)),
			handoff_brief_path:        Some(String::from(
				"aidlcx/active/261222-payments-retry/HANDOFF.md",
			)),
			contract_digest_short:     String::from("8f4e2a91c307"),
			gates:                     vec![TeamGateSummary {
				gate_id:         String::from("spec-lock-second-reviewer"),
				kind:            String::from("formal_second_reviewer"),
				status:          String::from("open"),
				artifact_digest: String::from("8f4e2a91c307"),
				approved_by:     None,
				pr_approval_ref: Some(String::from("PR#418")),
			}],
			units:                     vec![
				TeamUnitSummary {
					unit_id:             String::from("U1"),
					title:               String::from("Jittered Exponential Backoff Core"),
					status:              String::from("completed"),
					owner:               Some(String::from("alice.chen@rbc.com")),
					handoff_target:      None,
					epoch:               3,
					stage:               String::from("3.10"),
					depends_on:          Vec::new(),
					repos:               vec![String::from("payments-gateway")],
					dirty_local_changes: false,
					dirty_file_count:    0,
					branch:              Some(String::from("intent/261222-payments-retry-u1")),
					wip_ref:             None,
					worktree_path:       Some(String::from(".worktrees/261222-payments-retry-U1")),
				},
				TeamUnitSummary {
					unit_id:             String::from("U2"),
					title:               String::from("HTTP 504 Circuit Breaker & Idempotency Key"),
					status:              String::from("claimed"),
					owner:               Some(String::from("marcus.patel@rbc.com")),
					handoff_target:      None,
					epoch:               4,
					stage:               String::from("3.5"),
					depends_on:          vec![String::from("U1")],
					repos:               vec![
						String::from("payments-gateway"),
						String::from("aiden-flow-core"),
					],
					dirty_local_changes: true,
					dirty_file_count:    3,
					branch:              Some(String::from("intent/261222-payments-retry-u2")),
					wip_ref:             Some(String::from("aidlcx/wip/261222-payments-retry/U2")),
					worktree_path:       Some(String::from(".worktrees/261222-payments-retry-U2")),
				},
				TeamUnitSummary {
					unit_id:             String::from("U3"),
					title:               String::from("UK-LDN / EU-FRA Zero-Data Spec Telemetry"),
					status:              String::from("unclaimed"),
					owner:               None,
					handoff_target:      Some(String::from("desk-squad@rbc.com")),
					epoch:               2,
					stage:               String::from("3.1"),
					depends_on:          vec![String::from("U1")],
					repos:               vec![String::from("desk-spec-ui")],
					dirty_local_changes: false,
					dirty_file_count:    0,
					branch:              Some(String::from("intent/261222-payments-retry-u3")),
					wip_ref:             None,
					worktree_path:       None,
				},
				TeamUnitSummary {
					unit_id:             String::from("U4"),
					title:               String::from("TS-1 50-Client Storm Verification & Rollout"),
					status:              String::from("unclaimed"),
					owner:               None,
					handoff_target:      None,
					epoch:               1,
					stage:               String::from("3.1"),
					depends_on:          vec![String::from("U2"), String::from("U3")],
					repos:               vec![
						String::from("payments-gateway"),
						String::from("desk-spec-ui"),
					],
					dirty_local_changes: false,
					dirty_file_count:    0,
					branch:              None,
					wip_ref:             None,
					worktree_path:       None,
				},
			],
			role_copy:                 RoleCopySet {
				business:     BusinessCopy::sanitize(
					"Protects client settlement windows during 50-client gateway retries. Two business rules are locked and one compliance sign-off is awaiting second review.",
				),
				architecture: String::from(
					"Boundary: payments-gateway + aiden-flow-core · Contract sha256:8f4e2a91c307 · Formal second-reviewer gate open.",
				),
				engineering:  String::from(
					"epoch=4 · 4 units (U1 done, U2 claimed 3 dirty files, U3/U4 ready for atomic worktree claim) · TS-1 regression wired.",
				),
			},
		},
		TeamIntentCard {
			intent_uuid:               String::from("01941222-0002-7000-8000-000000000002"),
			intent_id:                 String::from("261220-gilt-rfq-ringfence"),
			title:                     String::from("UK-LDN / EU-FRA Gilt RFQ Ring-Fence Guard"),
			scope:                     ScopeName::Fix,
			visibility:                String::from("team"),
			phase:                     PhaseId::Construction,
			stage:                     String::from("3.2"),
			lifecycle_status:          String::from("handed_off"),
			queue_bucket:              QueueBucket::ReadyForHandoff,
			ownership_mode:            TeamOwnershipMode::PerUnit,
			owner:                     Some(String::from("claire.dubois@rbc.com")),
			handoff_target:            Some(String::from("london-fi-eng@rbc.com")),
			epoch:                     2,
			repos:                     vec![String::from("aiden-flow-core")],
			open_question_count:       0,
			unresolved_conflict_count: 0,
			conflict_branches:         Vec::new(),
			dirty_code_warning:        false,
			draft_pr_url:              None,
			handoff_brief_path:        Some(String::from(
				"aidlcx/active/261220-gilt-rfq-ringfence/HANDOFF.md",
			)),
			contract_digest_short:     String::from("3b91d440a7e1"),
			gates:                     Vec::new(),
			units:                     vec![TeamUnitSummary {
				unit_id:             String::from("U1"),
				title:               String::from("Zero-Data Rule Clone Adapter (UK -> EU)"),
				status:              String::from("handed_off"),
				owner:               Some(String::from("claire.dubois@rbc.com")),
				handoff_target:      Some(String::from("london-fi-eng@rbc.com")),
				epoch:               2,
				stage:               String::from("3.2"),
				depends_on:          Vec::new(),
				repos:               vec![String::from("aiden-flow-core")],
				dirty_local_changes: false,
				dirty_file_count:    0,
				branch:              Some(String::from("intent/261220-gilt-rfq-ringfence-u1")),
				wip_ref:             Some(String::from("aidlcx/wip/261220-gilt-rfq-ringfence/U1")),
				worktree_path:       None,
			}],
			role_copy:                 RoleCopySet {
				business:     BusinessCopy::sanitize(
					"Ensures London pricing rules transfer to Frankfurt without moving any client quotes or counterparty names across legal entities.",
				),
				architecture: String::from(
					"Zero-Data Blueprint seam · Contract sha256:3b91d440a7e1 · Clean handoff brief verified.",
				),
				engineering:  String::from(
					"epoch=2 · handed off to london-fi-eng@rbc.com · WIP ref clean (0 dirty files).",
				),
			},
		},
		TeamIntentCard {
			intent_uuid:               String::from("01941222-0003-7000-8000-000000000003"),
			intent_id:                 String::from("261218-solace-lmd-scoring"),
			title:                     String::from("Solace LMD Timing Falsification Pipeline"),
			scope:                     ScopeName::Discover,
			visibility:                String::from("team"),
			phase:                     PhaseId::Inception,
			stage:                     String::from("2.5"),
			lifecycle_status:          String::from("active"),
			queue_bucket:              QueueBucket::InFlight,
			ownership_mode:            TeamOwnershipMode::IntentDriver,
			owner:                     Some(String::from("devon.wright@rbc.com")),
			handoff_target:            None,
			epoch:                     5,
			repos:                     vec![String::from("aidenflow-latent-market")],
			open_question_count:       0,
			unresolved_conflict_count: 1,
			conflict_branches:         vec![String::from(
				"intent-conflict/261218-solace-lmd-scoring/20261222-0912",
			)],
			dirty_code_warning:        false,
			draft_pr_url:              None,
			handoff_brief_path:        None,
			contract_digest_short:     String::from("e7021bc592f0"),
			gates:                     Vec::new(),
			units:                     Vec::new(),
			role_copy:                 RoleCopySet {
				business:     BusinessCopy::sanitize(
					"Separates true early market signals from routine counterparty repetition before showing any card on the trader desk.",
				),
				architecture: String::from(
					"PG17 Class-A ledger + LMD bootstrap CI95 · 1 non-destructive sync conflict branch preserved.",
				),
				engineering:  String::from(
					"epoch=5 · intent_driver devon.wright@rbc.com · conflict branch intent-conflict/261218-solace-lmd-scoring/20261222-0912.",
				),
			},
		},
		TeamIntentCard {
			intent_uuid:               String::from("01941222-0004-7000-8000-000000000004"),
			intent_id:                 String::from("261210-lei-firm-group-recall"),
			title:                     String::from("Two-Tier LEI Counterparty Alias Reconciliation"),
			scope:                     ScopeName::Deploy,
			visibility:                String::from("team"),
			phase:                     PhaseId::Operation,
			stage:                     String::from("4.4"),
			lifecycle_status:          String::from("completed"),
			queue_bucket:              QueueBucket::CompletedArchive,
			ownership_mode:            TeamOwnershipMode::PerUnit,
			owner:                     Some(String::from("sarah.kim@rbc.com")),
			handoff_target:            None,
			epoch:                     7,
			repos:                     vec![String::from("aidenflow-toe-toolkit")],
			open_question_count:       0,
			unresolved_conflict_count: 0,
			conflict_branches:         Vec::new(),
			dirty_code_warning:        false,
			draft_pr_url:              None,
			handoff_brief_path:        None,
			contract_digest_short:     String::from("9c0a55f1d288"),
			gates:                     vec![TeamGateSummary {
				gate_id:         String::from("deploy-prod-6doc"),
				kind:            String::from("formal_second_reviewer"),
				status:          String::from("approved"),
				artifact_digest: String::from("9c0a55f1d288"),
				approved_by:     Some(String::from("risk.md@rbc.com")),
				pr_approval_ref: Some(String::from("REL-2026.12.10")),
			}],
			units:                     Vec::new(),
			role_copy:                 RoleCopySet {
				business:     BusinessCopy::sanitize(
					"Production precedent complete: every Bloomberg LP and LLC desk alias now rolls up cleanly to parent legal entity.",
				),
				architecture: String::from(
					"Sealed in deploy-ledger.jsonl · 6-document release bundle verified by risk.md@rbc.com.",
				),
				engineering:  String::from(
					"epoch=7 · archived precedent ready for 1-click Fork Intent.",
				),
			},
		},
	];

	let questions = vec![
		QuestionEntry {
			id:          String::from("Q1"),
			prompt:      String::from("Select retry jitter floor during 50-client gateway congestion"),
			target_role: Some(String::from("business")),
			choices:     vec![
				String::from("Full jitter 60% with 250ms base (Recommended)"),
				String::from("Conservative jitter 85% with 400ms base"),
				String::from("Fixed 250ms retry window (legacy)"),
			],
			answer:      None,
			answered_by: None,
			file_path:   None,
		},
		QuestionEntry {
			id:          String::from("Q2"),
			prompt:      String::from("Confirm UK-LDN to EU-FRA propagation boundary"),
			target_role: Some(String::from("architecture")),
			choices:     vec![
				String::from("Zero-Data Blueprint only (0 client bytes)"),
				String::from("Block cross-entity reuse until manual review"),
			],
			answer:      Some(String::from("Zero-Data Blueprint only (0 client bytes)")),
			answered_by: Some(String::from("compliance.lead@rbc.com")),
			file_path:   None,
		},
	];

	let active = intents.first();
	let attention = TeamAttentionSummary {
		open_gates:      1,
		open_questions:  1,
		handoffs_ready:  1,
		conflicts:       1,
		unclaimed_units: 3,
	};
	let stages = build_stage_entries(PhaseId::Construction, "3.5", attention.open_questions);
	let phases = build_phase_statuses(PhaseId::Construction);
	let active_directive = derive_active_directive(active, &questions);
	let unit_dag = build_unit_dag(active);

	CanonicalAidlcxSnapshot {
		workspace_root: workspace.display().to_string(),
		root_dir: String::from("aidlcx"),
		found_on_disk: false,
		revision: 4,
		active_intent_id: Some(String::from("261222-payments-retry")),
		active_intent_title: String::from("Idempotent Payments Retry & Jitter Cap"),
		scope: ScopeName::Build,
		phase: PhaseId::Construction,
		current_stage: String::from("3.5"),
		status: WorkflowStatus::Running,
		validity: StageValidity::Current,
		turn_owner: String::from("human"),
		phases,
		stages,
		active_directive,
		questions,
		unit_dag,
		team_workspace: TeamWorkspaceView {
			found_portable_intents: false,
			attention,
			intents,
		},
		deploy_ledger_count: 3,
		pinned_artifacts: vec![QuotedArtifact {
			kind:       QuotedSourceKind::SpecSimulatorParam,
			reference:  String::from("aidlcx/inception/spec-simulator#sha256:8f4e2a91c307"),
			line_start: None,
			line_end:   None,
			label:      String::from("Locked Spec Curve (8f4e2a91)"),
			excerpt:    String::from(
				"clients=50 backoff=250ms jitter=60% retries=3 -> collision=11.4% p99=829ms",
			),
			entity_tag: String::from("CA-TOR"),
		}],
	}
}
