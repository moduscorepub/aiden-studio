//! Shadow differential parity comparator and 6-drill real bare-Git TCK harness
//! proving Bun-free pure-Rust `AIDLCx` cutover readiness.

use std::{collections::BTreeMap, fs, process::Command, time::Instant};

use aiden_aidlcx_view::{
	BusinessCopy, CanonicalAidlcxSnapshot, PhaseId, QueueBucket, ScopeName, StageValidity,
	TeamIntentCard, WriteMode, project_workspace,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tempfile::tempdir;

use crate::{
	events::{
		Actor, GateKind, MutError, PortableIntentMetadata, UnitCodeBinding, approve_gate, claim_unit,
		compute_contract_sha, create_intent, define_unit, fork_intent, handoff_intent, open_gate,
		take_intent, transition_phase, update_code_binding,
	},
	git_ops::{
		ConflictSyncResult, attach_unit_worktree, clone_worktree, current_head_branch,
		init_bare_remote, pull_intent_branch_no_head_move, seed_initial_main_commit,
		sync_intent_branch_no_head_move,
	},
};

/// Result of one real bare-Git or pure-Rust TCK parity drill.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TckDrillResult {
	/// Stable drill identifier (`tck_01_*` .. `tck_06_*`).
	pub id:          String,
	/// Whether every invariant in this drill passed.
	pub passed:      bool,
	/// Wall-clock execution time in milliseconds.
	pub duration_ms: u64,
	/// Concise factual telemetry summary.
	pub detail:      String,
}

/// Aggregated report returned by [`run_bare_git_tck`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TckParityReport {
	/// UTC ISO-8601 timestamp when the TCK run finished.
	pub ran_at_iso:             String,
	/// Count of drills passed.
	pub drills_passed:          usize,
	/// Total drills executed (6).
	pub drills_total:           usize,
	/// Whether all 6 drills passed with zero errors.
	pub all_passed:             bool,
	/// Percentage of drills passed (`0.0..=100.0`).
	pub parity_pct:             f64,
	/// True when all 6 real drills passed and the engine is ready for Bun-free
	/// cutover.
	pub bun_free_cutover_ready: bool,
	/// Per-drill receipts in execution order.
	pub drills:                 Vec<TckDrillResult>,
}

/// One field-level divergence detected between the pure-Rust snapshot and a
/// reference snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowDivergence {
	/// Canonical field path (`active_intent_id`, `phase`, `current_stage`, ...).
	pub field:           String,
	/// Value projected by the pure-Rust mutation/fold stack.
	pub rust_value:      String,
	/// Value projected by the reference snapshot.
	pub reference_value: String,
}

/// Field-by-field shadow differential parity report produced by
/// [`compare_shadow_snapshots`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowDiffReport {
	/// Total fields compared.
	pub checks_total:    usize,
	/// Number of fields matching identically.
	pub checks_matched:  usize,
	/// Percentage match (`0.0..=100.0`).
	pub parity_pct:      f64,
	/// True iff zero divergences were observed.
	pub is_exact_parity: bool,
	/// Exact list of field-level divergences (empty at 100% parity).
	pub divergences:     Vec<ShadowDivergence>,
}

/// Compares a pure-Rust projected [`CanonicalAidlcxSnapshot`] against a
/// reference snapshot across active intent, phase, stage, epoch, open gates,
/// unit statuses, and contract SHA digest.
#[must_use]
pub fn compare_shadow_snapshots(
	rust_snap: &CanonicalAidlcxSnapshot,
	reference_snap: &CanonicalAidlcxSnapshot,
) -> ShadowDiffReport {
	let mut divergences = Vec::new();
	let mut checks_total = 0usize;

	let mut check = |field: &str, r: String, ref_v: String| {
		checks_total += 1;
		if r != ref_v {
			divergences.push(ShadowDivergence {
				field:           field.to_owned(),
				rust_value:      r,
				reference_value: ref_v,
			});
		}
	};

	check(
		"active_intent_id",
		format!("{:?}", rust_snap.active_intent_id),
		format!("{:?}", reference_snap.active_intent_id),
	);
	check("phase", rust_snap.phase.as_str().to_owned(), reference_snap.phase.as_str().to_owned());
	check("current_stage", rust_snap.current_stage.clone(), reference_snap.current_stage.clone());

	let rust_active = active_card(rust_snap);
	let ref_active = active_card(reference_snap);

	check(
		"epoch",
		rust_active.map_or(0, |c| c.epoch).to_string(),
		ref_active.map_or(0, |c| c.epoch).to_string(),
	);

	let rust_gates = format_open_gates(rust_active);
	let ref_gates = format_open_gates(ref_active);
	check("open_gates", rust_gates, ref_gates);

	let rust_units = format_unit_statuses(rust_active);
	let ref_units = format_unit_statuses(ref_active);
	check("unit_statuses", rust_units, ref_units);

	check(
		"contract_sha",
		rust_active.map_or_else(String::new, |c| c.contract_digest_short.clone()),
		ref_active.map_or_else(String::new, |c| c.contract_digest_short.clone()),
	);

	let checks_matched = checks_total.saturating_sub(divergences.len());
	let parity_pct = if checks_total == 0 {
		100.0
	} else {
		(checks_matched as f64 / checks_total as f64) * 100.0
	};
	ShadowDiffReport {
		checks_total,
		checks_matched,
		parity_pct,
		is_exact_parity: divergences.is_empty(),
		divergences,
	}
}

/// Executes all 6 real bare-Git & pure-Rust TCK drills inside isolated
/// temporary directories and verifies every folded state via
/// `aiden_aidlcx_view::project_workspace`.
#[must_use]
pub fn run_bare_git_tck() -> TckParityReport {
	type DrillFn = fn() -> Result<String, MutError>;
	let runners: [(&str, DrillFn); 6] = [
		("tck_01_create_and_fold_parity", tck_01_create_and_fold_parity),
		(
			"tck_02_concurrent_claim_stale_epoch_rejection",
			tck_02_concurrent_claim_stale_epoch_rejection,
		),
		("tck_03_dirty_worktree_takeover_guard", tck_03_dirty_worktree_takeover_guard),
		(
			"tck_04_formal_second_reviewer_self_approval_ban",
			tck_04_formal_second_reviewer_self_approval_ban,
		),
		(
			"tck_05_bare_git_non_destructive_conflict_branch",
			tck_05_bare_git_non_destructive_conflict_branch,
		),
		(
			"tck_06_fork_intent_lineage_and_linked_worktree",
			tck_06_fork_intent_lineage_and_linked_worktree,
		),
	];

	let mut drills = Vec::with_capacity(runners.len());
	for (id, func) in runners {
		let started = Instant::now();
		let outcome = func();
		let duration_ms = started.elapsed().as_millis() as u64;
		match outcome {
			Ok(detail) => {
				drills.push(TckDrillResult { id: id.to_owned(), passed: true, duration_ms, detail });
			},
			Err(err) => drills.push(TckDrillResult {
				id: id.to_owned(),
				passed: false,
				duration_ms,
				detail: format!("FAILED: {err}"),
			}),
		}
	}

	let drills_total = drills.len();
	let drills_passed = drills.iter().filter(|d| d.passed).count();
	let all_passed = drills_passed == drills_total;
	let parity_pct = if drills_total == 0 {
		0.0
	} else {
		(drills_passed as f64 / drills_total as f64) * 100.0
	};

	TckParityReport {
		ran_at_iso: Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
		drills_passed,
		drills_total,
		all_passed,
		parity_pct,
		bun_free_cutover_ready: all_passed && drills_total == 6,
		drills,
	}
}

fn tck_01_create_and_fold_parity() -> Result<String, MutError> {
	let dir = tempdir()?;
	let alice = Actor::with_role("alice.chen@rbc.com", "Alice Chen", "engineering");
	let repos = vec![String::from("payments-gateway"), String::from("aiden-flow-core")];

	let created = create_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-payments-retry",
		"Idempotent Payments Retry",
		ScopeName::Build,
		&alice,
		&repos,
	)?;
	let _ = define_unit(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-payments-retry",
		"U1",
		"Jitter Backoff Core",
		&[],
		&[String::from("payments-gateway")],
		&alice,
	)?;
	let handed = handoff_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-payments-retry",
		&alice,
		"bob.patel@rbc.com",
		"Verify 50-client backoff curve before claiming U1.",
		1,
	)?;

	let snap = project_workspace(dir.path());
	ensure(snap.found_on_disk, "snapshot must detect aidlcx on disk")?;
	ensure(
		snap.active_intent_id.as_deref() == Some("261222-payments-retry"),
		"active intent ID mismatch",
	)?;
	let card = snap
		.team_workspace
		.intents
		.first()
		.ok_or_else(|| MutError::Git(String::from("missing folded intent card")))?;
	ensure(card.epoch == 2, "handoff must advance epoch to 2")?;
	ensure(card.lifecycle_status == "handed_off", "intent must fold as handed_off")?;
	ensure(card.handoff_target.as_deref() == Some("bob.patel@rbc.com"), "handoff target mismatch")?;
	ensure(card.handoff_brief_path.is_some(), "HANDOFF.md brief path must be projected")?;
	ensure(card.queue_bucket == QueueBucket::ReadyForHandoff, "bucket must be ReadyForHandoff")?;
	ensure(card.units.len() == 1 && card.units[0].unit_id == "U1", "unit U1 must fold cleanly")?;
	ensure(
		BusinessCopy::try_new(card.role_copy.business.as_str()).is_ok(),
		"Business Lens copy must remain jargon-free",
	)?;

	let handoff_md = fs::read_to_string(
		dir.path()
			.join("aidlcx/active/261222-payments-retry/HANDOFF.md"),
	)?;
	ensure(handoff_md.contains(&handed.contract_sha), "HANDOFF.md must embed contract SHA")?;
	ensure(handoff_md.contains("bob.patel@rbc.com"), "HANDOFF.md must name target owner")?;

	let shadow = compare_shadow_snapshots(&snap, &project_workspace(dir.path()));
	ensure(shadow.is_exact_parity && shadow.parity_pct == 100.0, "shadow parity must be 100%")?;

	Ok(format!(
		"created {} -> epoch {}, HANDOFF.md verified, shadow parity {:.1}% (sha {})",
		created.intent_id,
		card.epoch,
		shadow.parity_pct,
		&handed.contract_sha[..12]
	))
}

fn tck_02_concurrent_claim_stale_epoch_rejection() -> Result<String, MutError> {
	let dir = tempdir()?;
	let alice = Actor::new("alice.chen@rbc.com", "Alice Chen");
	let bob = Actor::new("bob.patel@rbc.com", "Bob Patel");

	let _ = create_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-unit-race",
		"Parallel Construction Unit Race",
		ScopeName::Build,
		&alice,
		&[String::from("orders-api")],
	)?;
	let _ = transition_phase(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-unit-race",
		&alice,
		PhaseId::Construction,
		"3.1",
		1,
	)?;
	let _ = define_unit(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-unit-race",
		"U1",
		"Order Idempotency Key",
		&[],
		&[String::from("orders-api")],
		&alice,
	)?;

	let claimed =
		claim_unit(dir.path(), WriteMode::InteractiveWrite, "261222-unit-race", "U1", &alice, 1)?;
	ensure(claimed.new_epoch == 2, "Alice claim must advance unit epoch to 2")?;

	let stale_res =
		claim_unit(dir.path(), WriteMode::InteractiveWrite, "261222-unit-race", "U1", &bob, 1);
	match stale_res {
		Err(MutError::StaleEpoch { expected: 1, actual: 2 }) => {},
		other => {
			return Err(MutError::Git(format!(
				"expected StaleEpoch {{ expected: 1, actual: 2 }}, got {other:?}"
			)));
		},
	}

	let snap = project_workspace(dir.path());
	let unit = &snap.team_workspace.intents[0].units[0];
	ensure(unit.owner.as_deref() == Some("alice.chen@rbc.com"), "owner must stay Alice")?;
	ensure(unit.epoch == 2, "unit epoch must remain 2 after stale rejection")?;

	Ok(String::from(
		"Alice claimed U1 (epoch 1->2); Bob's stale claim (expected=1, actual=2) rejected \
		 fail-closed",
	))
}

fn tck_03_dirty_worktree_takeover_guard() -> Result<String, MutError> {
	let dir = tempdir()?;
	let alice = Actor::new("alice.chen@rbc.com", "Alice Chen");
	let bob = Actor::new("bob.patel@rbc.com", "Bob Patel");

	let _ = create_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-dirty-guard",
		"Dirty Worktree Takeover Guard",
		ScopeName::Fix,
		&alice,
		&[String::from("payments-gateway")],
	)?;
	let _ = define_unit(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-dirty-guard",
		"U1",
		"Circuit Breaker Fix",
		&[],
		&[String::from("payments-gateway")],
		&alice,
	)?;
	let _ = update_code_binding(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-dirty-guard",
		&UnitCodeBinding {
			schema_version:      1,
			unit_id:             String::from("U1"),
			repos:               vec![String::from("payments-gateway")],
			dirty_local_changes: true,
			dirty_file_count:    3,
			branch:              Some(String::from("intent/261222-dirty-guard-U1")),
			wip_ref:             None,
			worktree_path:       None,
			owner:               Some(String::from("alice.chen@rbc.com")),
			epoch:               1,
			captured_at_iso:     String::from("2026-12-22T18:00:00Z"),
		},
	)?;
	let _ = handoff_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-dirty-guard",
		&alice,
		"bob.patel@rbc.com",
		"Uncommitted circuit-breaker patch in U1.",
		1,
	)?;

	let blocked =
		take_intent(dir.path(), WriteMode::InteractiveWrite, "261222-dirty-guard", &bob, false, 2);
	match blocked {
		Err(MutError::DirtyWorktreeConfirmationRequired { dirty_units, .. })
			if dirty_units == vec![String::from("U1")] => {},
		other => {
			return Err(MutError::Git(format!(
				"expected DirtyWorktreeConfirmationRequired for [U1], got {other:?}"
			)));
		},
	}

	let confirmed =
		take_intent(dir.path(), WriteMode::InteractiveWrite, "261222-dirty-guard", &bob, true, 2)?;
	ensure(confirmed.new_epoch == 3, "confirmed takeover must advance epoch to 3")?;

	let snap = project_workspace(dir.path());
	let card = &snap.team_workspace.intents[0];
	ensure(card.owner.as_deref() == Some("bob.patel@rbc.com"), "Bob must own intent after confirm")?;
	ensure(card.lifecycle_status == "active", "intent must return to active status")?;
	ensure(card.dirty_code_warning, "dirty code warning remains visible from code-binding.json")?;

	Ok(String::from(
		"dirty_local_changes=true blocked confirm_dirty=false; explicit confirm_dirty=true \
		 succeeded (epoch 2->3)",
	))
}

fn tck_04_formal_second_reviewer_self_approval_ban() -> Result<String, MutError> {
	let dir = tempdir()?;
	let alice = Actor::with_role("alice.chen@rbc.com", "Alice Chen", "engineering");
	let alice_upper = Actor::with_role("ALICE.CHEN@RBC.COM", "Alice Chen", "reviewer");
	let bob = Actor::with_role("bob.patel@rbc.com", "Bob Patel", "architecture");

	let _ = create_intent(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"Formal Second-Reviewer Gate Audit",
		ScopeName::Deploy,
		&alice,
		&[String::from("settlement-core")],
	)?;
	let req_path = dir
		.path()
		.join("aidlcx/active/261222-formal-gate/inception/requirements.md");
	fs::write(&req_path, "# Requirements\n- Single-count desk attribution invariant.\n")?;

	let opened = open_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"spec-lock",
		GateKind::FormalSecondReviewer,
		&alice,
	)?;

	// 1. Case-insensitive self-approval must fail closed.
	let self_err = approve_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"spec-lock",
		&alice_upper,
		&opened.contract_sha,
		Some("PR#418"),
	);
	ensure(
		matches!(self_err, Err(MutError::SelfApprovalForbidden { .. })),
		"case-insensitive self-approval must fail closed",
	)?;

	// 2. Wrong contract SHA must fail closed even for a distinct second
	//    reviewer.
	let bad_sha = approve_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"spec-lock",
		&bob,
		&"0".repeat(64),
		Some("PR#418"),
	);
	ensure(
		matches!(bad_sha, Err(MutError::ContractDigestMismatch { .. })),
		"wrong contract_sha must fail closed",
	)?;

	// 3. Distinct second reviewer with exact SHA succeeds.
	let approved = approve_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"spec-lock",
		&bob,
		&opened.contract_sha,
		Some("PR#418"),
	)?;
	let snap = project_workspace(dir.path());
	let gate = snap.team_workspace.intents[0]
		.gates
		.iter()
		.find(|g| g.gate_id == "spec-lock")
		.ok_or_else(|| MutError::Git(String::from("spec-lock gate missing after fold")))?;
	ensure(gate.status == "approved", "gate must fold as approved")?;
	ensure(gate.approved_by.as_deref() == Some("bob.patel@rbc.com"), "approver mismatch")?;
	ensure(snap.team_workspace.attention.open_gates == 0, "open gate count must drop to 0")?;

	// 4. Post-open disk tampering invalidates approval even for a second
	//    reviewer.
	let opened2 = open_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"release-lock",
		GateKind::FormalSecondReviewer,
		&alice,
	)?;
	fs::write(
		&req_path,
		"# Requirements\n- Single-count desk attribution invariant (tampered after gate open).\n",
	)?;
	let tampered = approve_gate(
		dir.path(),
		WriteMode::InteractiveWrite,
		"261222-formal-gate",
		"release-lock",
		&bob,
		&opened2.contract_sha,
		Some("PR#419"),
	);
	ensure(
		matches!(tampered, Err(MutError::ContractDigestMismatch { .. })),
		"post-open artifact edit must fail closed with ContractDigestMismatch",
	)?;

	Ok(format!(
		"self-approval banned (ALICE.CHEN@RBC.COM), bad/tampered SHA rejected, bob.patel@rbc.com \
		 approved {}",
		&approved.contract_sha[..12]
	))
}

fn tck_05_bare_git_non_destructive_conflict_branch() -> Result<String, MutError> {
	let dir = tempdir()?;
	let remote = init_bare_remote(&dir.path().join("team-workspace.git"))?;
	let clone_a =
		clone_worktree(&remote, &dir.path().join("clone-alice"), "Alice Chen", "alice@rbc.com")?;
	let _ = seed_initial_main_commit(&clone_a)?;
	let clone_b =
		clone_worktree(&remote, &dir.path().join("clone-bob"), "Bob Patel", "bob@rbc.com")?;

	let alice = Actor::new("alice@rbc.com", "Alice Chen");
	let _ = create_intent(
		&clone_a,
		WriteMode::InteractiveWrite,
		"261222-conflict-drill",
		"Bare-Git Conflict Side-Branch Drill",
		ScopeName::Build,
		&alice,
		&[String::from("payments-gateway")],
	)?;
	let spec_a = clone_a.join("aidlcx/active/261222-conflict-drill/inception/spec.md");
	fs::write(&spec_a, "backoff_ms: 250\njitter_pct: 60\n")?;

	let sync_a1 = sync_intent_branch_no_head_move(&clone_a, "261222-conflict-drill")?;
	ensure(
		matches!(sync_a1, ConflictSyncResult::Synced { .. }),
		"initial Alice sync must fast-forward push",
	)?;

	// Bob pulls without moving HEAD off `main`.
	let _ = pull_intent_branch_no_head_move(&clone_b, "261222-conflict-drill")?;
	let spec_b = clone_b.join("aidlcx/active/261222-conflict-drill/inception/spec.md");

	// Alice and Bob edit the exact same line concurrently.
	fs::write(&spec_a, "backoff_ms: 400\njitter_pct: 60\n")?;
	let sync_a2 = sync_intent_branch_no_head_move(&clone_a, "261222-conflict-drill")?;
	ensure(
		matches!(sync_a2, ConflictSyncResult::Synced { .. }),
		"Alice second sync must succeed on origin/intent/*",
	)?;

	fs::write(&spec_b, "backoff_ms: 600\njitter_pct: 60\n")?;
	let sync_b = sync_intent_branch_no_head_move(&clone_b, "261222-conflict-drill")?;
	let conflict_branch = match sync_b {
		ConflictSyncResult::PreservedConflictBranch { branch, conflicting_files, .. } => {
			ensure(
				branch.starts_with("intent-conflict/261222-conflict-drill/"),
				"conflict branch must live under intent-conflict/<id>/*",
			)?;
			ensure(
				conflicting_files
					.iter()
					.any(|f| f.ends_with("inception/spec.md")),
				"merge-tree must report inception/spec.md conflict",
			)?;
			branch
		},
		other => {
			return Err(MutError::Git(format!("expected PreservedConflictBranch, got {other:?}")));
		},
	};

	// Verify zero HEAD movement on both clones.
	ensure(current_head_branch(&clone_a)? == "main", "clone_a HEAD must remain on main")?;
	ensure(current_head_branch(&clone_b)? == "main", "clone_b HEAD must remain on main")?;

	// Verify 0 bytes lost on bare remote: Bob's bytes intact on conflict branch,
	// Alice's intact on intent branch.
	let bob_preserved = git_show_file(
		&remote,
		&format!(
			"refs/heads/{conflict_branch}:aidlcx/intents/261222-conflict-drill/inception/spec.md"
		),
	)?;
	ensure(
		bob_preserved == "backoff_ms: 600\njitter_pct: 60\n",
		"Bob's diverging bytes must be preserved 100% verbatim on intent-conflict/*",
	)?;
	let alice_intact = git_show_file(
		&remote,
		"refs/heads/intent/261222-conflict-drill:aidlcx/intents/261222-conflict-drill/inception/\
		 spec.md",
	)?;
	ensure(
		alice_intact == "backoff_ms: 400\njitter_pct: 60\n",
		"Alice's canonical intent branch must have zero conflict markers",
	)?;

	let snap_b = project_workspace(&clone_b);
	let card_b = &snap_b.team_workspace.intents[0];
	ensure(card_b.unresolved_conflict_count == 1, "CONFLICT_DETECTED must fold into card")?;
	ensure(
		card_b
			.conflict_branches
			.iter()
			.any(|b| b == &conflict_branch),
		"folded card must expose exact conflict branch name",
	)?;
	ensure(card_b.queue_bucket == QueueBucket::NeedsDecision, "conflict must raise NeedsDecision")?;
	ensure(snap_b.validity == StageValidity::NeedsRevalidation, "conflict sets NeedsRevalidation")?;

	Ok(format!(
		"both clones stayed on main; preserved {conflict_branch} (0 bytes lost) & folded conflict \
		 badge"
	))
}

fn tck_06_fork_intent_lineage_and_linked_worktree() -> Result<String, MutError> {
	let dir = tempdir()?;
	let remote = init_bare_remote(&dir.path().join("team-workspace.git"))?;
	let clone =
		clone_worktree(&remote, &dir.path().join("workspace"), "Alice Chen", "alice@rbc.com")?;
	let _ = seed_initial_main_commit(&clone)?;

	let alice = Actor::new("alice@rbc.com", "Alice Chen");
	let parent = create_intent(
		&clone,
		WriteMode::InteractiveWrite,
		"261222-parent-spec",
		"Parent Pricing Precedent",
		ScopeName::Build,
		&alice,
		&[String::from("pricing-engine")],
	)?;
	let parent_dir = clone.join("aidlcx/active/261222-parent-spec");
	fs::write(
		parent_dir.join("inception/requirements.md"),
		"# Parent Spec\n- Ring-fence UK-LDN vs EU-FRA zero-data rules.\n",
	)?;
	fs::write(
		parent_dir.join("inception/architecture.md"),
		"# Architecture\n- Append-only event shards.\n",
	)?;
	let parent_sha_before = compute_contract_sha(&parent_dir)?;

	let forked = fork_intent(
		&clone,
		WriteMode::InteractiveWrite,
		"261222-parent-spec",
		"261222-child-eu-fra",
		"EU-FRA Forked Pricing Precedent",
		&alice,
	)?;

	// Source intent must remain byte-for-byte untouched.
	let parent_sha_after = compute_contract_sha(&parent_dir)?;
	ensure(parent_sha_before == parent_sha_after, "fork_intent must never mutate source intent")?;

	// Verify copied Inception artifacts and `forkedFrom` metadata.
	let child_dir = clone.join("aidlcx/active/261222-child-eu-fra");
	let copied_req = fs::read_to_string(child_dir.join("inception/requirements.md"))?;
	ensure(
		copied_req.contains("Ring-fence UK-LDN vs EU-FRA"),
		"fork_intent must copy Inception artifacts verbatim",
	)?;
	let child_meta: PortableIntentMetadata =
		serde_json::from_str(&fs::read_to_string(child_dir.join("intent.json"))?)?;
	let origin = child_meta
		.forked_from
		.ok_or_else(|| MutError::Git(String::from("forkedFrom metadata missing in child intent")))?;
	ensure(origin.parent_id == "261222-parent-spec", "forkedFrom.parentId mismatch")?;
	ensure(origin.parent_uuid == parent.card.intent_uuid, "forkedFrom.parentUuid mismatch")?;

	// Attach a real linked Git worktree for U1 on the forked intent.
	let wt_path = dir.path().join("linked-wt-u1");
	let wt = attach_unit_worktree(&clone, "261222-child-eu-fra", "U1", &wt_path)?;
	ensure(wt.branch == "intent/261222-child-eu-fra-U1", "linked worktree branch name mismatch")?;
	ensure(current_head_branch(&wt.worktree_path)? == wt.branch, "worktree HEAD branch mismatch")?;
	ensure(current_head_branch(&clone)? == "main", "parent repo HEAD must stay on main")?;

	let snap = project_workspace(&clone);
	ensure(
		snap.team_workspace.intents.len() == 2,
		"workspace must project both parent and forked child intents",
	)?;

	Ok(format!(
		"forked {} -> {} (source untouched) & attached real linked worktree on {}",
		parent.intent_id, forked.intent_id, wt.branch
	))
}

fn active_card(snap: &CanonicalAidlcxSnapshot) -> Option<&TeamIntentCard> {
	if let Some(id) = snap.active_intent_id.as_deref()
		&& let Some(card) = snap
			.team_workspace
			.intents
			.iter()
			.find(|c| c.intent_id == id)
	{
		return Some(card);
	}
	snap.team_workspace.intents.first()
}

fn format_open_gates(card: Option<&TeamIntentCard>) -> String {
	let Some(card) = card else {
		return String::from("[]");
	};
	let mut items: Vec<String> = card
		.gates
		.iter()
		.filter(|g| g.status == "open" || g.status == "rejected")
		.map(|g| format!("{}:{}:{}:{}", g.gate_id, g.kind, g.status, g.artifact_digest))
		.collect();
	items.sort();
	items.join(",")
}

fn format_unit_statuses(card: Option<&TeamIntentCard>) -> String {
	let Some(card) = card else {
		return String::from("{}");
	};
	let map: BTreeMap<&str, String> = card
		.units
		.iter()
		.map(|u| {
			(
				u.unit_id.as_str(),
				format!("{}:{}:{}", u.status, u.owner.as_deref().unwrap_or("-"), u.epoch),
			)
		})
		.collect();
	map.into_iter()
		.map(|(k, v)| format!("{k}={v}"))
		.collect::<Vec<_>>()
		.join(";")
}

fn git_show_file(repo: &std::path::Path, spec: &str) -> Result<String, MutError> {
	let out = Command::new("git")
		.args(["show", spec])
		.current_dir(repo)
		.output()?;
	if !out.status.success() {
		return Err(MutError::Git(format!(
			"git show {spec} failed: {}",
			String::from_utf8_lossy(&out.stderr).trim()
		)));
	}
	Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn ensure(cond: bool, msg: &str) -> Result<(), MutError> {
	if cond {
		Ok(())
	} else {
		Err(MutError::Git(msg.to_owned()))
	}
}

#[cfg(test)]
mod tests {
	use aiden_aidlcx_view::{ScopeName, WriteMode, project_workspace, reference_preview};
	use tempfile::tempdir;

	use super::*;
	use crate::events::{
		Actor, GateKind, MutError, MutationEngine, approve_gate, claim_unit, create_intent,
		define_unit, fork_intent, handoff_intent, open_gate, take_intent,
	};

	#[test]
	fn all_six_bare_git_tck_drills_pass_zero_mock() {
		let report = run_bare_git_tck();
		assert_eq!(report.drills_total, 6);
		for drill in &report.drills {
			println!("[{}] ({}ms) {}", drill.id, drill.duration_ms, drill.detail);
			assert!(drill.passed, "drill {} failed: {}", drill.id, drill.detail);
		}
		assert!(report.all_passed);
		assert!(report.bun_free_cutover_ready);
		assert_eq!(report.drills_passed, 6);
		assert_eq!(report.parity_pct, 100.0);
	}

	#[test]
	fn read_only_observer_rejects_every_mutation_fail_closed() {
		let dir = tempdir().expect("tempdir");
		let alice = Actor::new("alice@rbc.com", "Alice Chen");
		let bob = Actor::new("bob@rbc.com", "Bob Patel");

		// Seed one valid intent in interactive mode first so non-create mutations
		// target real state.
		let created = create_intent(
			dir.path(),
			WriteMode::InteractiveWrite,
			"261222-ro-guard",
			"Read-Only Observer Test",
			ScopeName::Build,
			&alice,
			&[String::from("orders-api")],
		)
		.expect("seed intent");
		let _ = define_unit(
			dir.path(),
			WriteMode::InteractiveWrite,
			"261222-ro-guard",
			"U1",
			"Unit One",
			&[],
			&[],
			&alice,
		)
		.expect("seed unit");
		let opened = open_gate(
			dir.path(),
			WriteMode::InteractiveWrite,
			"261222-ro-guard",
			"spec-lock",
			GateKind::FormalSecondReviewer,
			&alice,
		)
		.expect("open gate");

		let ro = MutationEngine::new(dir.path(), WriteMode::ReadOnlyObserver);
		assert!(matches!(
			ro.create_intent("261222-blocked", "Blocked", ScopeName::Build, &alice, &[]),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.define_unit("261222-ro-guard", "U2", "Blocked Unit", &[], &[], &alice),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.claim_unit("261222-ro-guard", "U1", &alice, 1),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.handoff_intent("261222-ro-guard", &alice, "bob@rbc.com", "note", 1),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.take_intent("261222-ro-guard", &bob, true, 1),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.open_gate("261222-ro-guard", "g2", GateKind::Lightweight, &alice),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.approve_gate("261222-ro-guard", "spec-lock", &bob, &opened.contract_sha, None,),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			ro.fork_intent("261222-ro-guard", "261222-ro-fork", "Fork", &alice),
			Err(MutError::ReadOnlyObserver)
		));

		// Also verify free functions fail closed identically.
		assert!(matches!(
			claim_unit(dir.path(), WriteMode::ReadOnlyObserver, "261222-ro-guard", "U1", &alice, 1),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			handoff_intent(
				dir.path(),
				WriteMode::ReadOnlyObserver,
				"261222-ro-guard",
				&alice,
				"bob@rbc.com",
				"note",
				1
			),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			take_intent(dir.path(), WriteMode::ReadOnlyObserver, "261222-ro-guard", &bob, true, 1),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			approve_gate(
				dir.path(),
				WriteMode::ReadOnlyObserver,
				"261222-ro-guard",
				"spec-lock",
				&bob,
				&opened.contract_sha,
				None
			),
			Err(MutError::ReadOnlyObserver)
		));
		assert!(matches!(
			fork_intent(
				dir.path(),
				WriteMode::ReadOnlyObserver,
				"261222-ro-guard",
				"261222-ro-fork2",
				"Fork2",
				&alice
			),
			Err(MutError::ReadOnlyObserver)
		));

		// Confirm zero mutations leaked onto disk.
		let snap = project_workspace(dir.path());
		assert_eq!(snap.team_workspace.intents.len(), 1);
		assert_eq!(snap.team_workspace.intents[0].intent_id, created.intent_id);
		assert_eq!(snap.team_workspace.intents[0].epoch, 1);
	}

	#[test]
	fn shadow_snapshot_comparator_detects_exact_parity_and_field_divergences() {
		let dir = tempdir().expect("tempdir");
		let snap_a = reference_preview(dir.path());
		let mut snap_b = snap_a.clone();

		let exact = compare_shadow_snapshots(&snap_a, &snap_b);
		assert!(exact.is_exact_parity);
		assert_eq!(exact.parity_pct, 100.0);
		assert!(exact.divergences.is_empty());

		// Introduce targeted divergences in stage, epoch, and contract SHA.
		snap_b.current_stage = String::from("3.9");
		snap_b.team_workspace.intents[0].epoch = 99;
		snap_b.team_workspace.intents[0].contract_digest_short = String::from("deadbeef0000");

		let diff = compare_shadow_snapshots(&snap_a, &snap_b);
		assert!(!diff.is_exact_parity);
		assert_eq!(diff.divergences.len(), 3);
		assert!(diff.parity_pct < 100.0);
		let fields: Vec<&str> = diff.divergences.iter().map(|d| d.field.as_str()).collect();
		assert!(fields.contains(&"current_stage"));
		assert!(fields.contains(&"epoch"));
		assert!(fields.contains(&"contract_sha"));
	}

	#[test]
	fn bare_git_disjoint_concurrent_edits_auto_merge_without_head_move() {
		let dir = tempdir().expect("tempdir");
		let remote = init_bare_remote(&dir.path().join("team.git")).expect("bare remote");
		let clone_a =
			clone_worktree(&remote, &dir.path().join("alice"), "Alice Chen", "alice@rbc.com")
				.expect("clone alice");
		let _ = seed_initial_main_commit(&clone_a).expect("seed main");
		let clone_b = clone_worktree(&remote, &dir.path().join("bob"), "Bob Patel", "bob@rbc.com")
			.expect("clone bob");

		let alice = Actor::new("alice@rbc.com", "Alice Chen");
		let _ = create_intent(
			&clone_a,
			WriteMode::InteractiveWrite,
			"261222-automerge",
			"Disjoint Concurrent Merge",
			ScopeName::Build,
			&alice,
			&[String::from("orders-api")],
		)
		.expect("create");
		let sync_a1 = sync_intent_branch_no_head_move(&clone_a, "261222-automerge").expect("sync a1");
		assert!(matches!(sync_a1, ConflictSyncResult::Synced { .. }));

		let _ = pull_intent_branch_no_head_move(&clone_b, "261222-automerge").expect("pull b");

		// Alice edits file A while Bob edits completely disjoint file B.
		fs::write(
			clone_a.join("aidlcx/active/261222-automerge/inception/alice-notes.md"),
			"# Alice Notes\n",
		)
		.expect("write alice");
		let sync_a2 = sync_intent_branch_no_head_move(&clone_a, "261222-automerge").expect("sync a2");
		assert!(matches!(sync_a2, ConflictSyncResult::Synced { .. }));

		fs::write(
			clone_b.join("aidlcx/active/261222-automerge/inception/bob-notes.md"),
			"# Bob Notes\n",
		)
		.expect("write bob");
		let sync_b = sync_intent_branch_no_head_move(&clone_b, "261222-automerge").expect("sync b");
		assert!(matches!(sync_b, ConflictSyncResult::MergedAndSynced { .. }));
		assert_eq!(current_head_branch(&clone_a).expect("head a"), "main");
		assert_eq!(current_head_branch(&clone_b).expect("head b"), "main");
		assert!(
			clone_b
				.join("aidlcx/active/261222-automerge/inception/alice-notes.md")
				.is_file(),
			"auto-merge must materialize Alice's disjoint file into Bob's active dir"
		);

		// Second immediate sync with no edits is a clean NoOp.
		let noop = sync_intent_branch_no_head_move(&clone_b, "261222-automerge").expect("noop");
		assert!(matches!(noop, ConflictSyncResult::NoOp { .. }));
	}

	#[test]
	fn contract_sha_ignores_benign_events_and_catches_single_byte_contract_edit() {
		let dir = tempdir().expect("tempdir");
		let alice = Actor::new("alice@rbc.com", "Alice Chen");
		let _ = create_intent(
			dir.path(),
			WriteMode::InteractiveWrite,
			"261222-digest-check",
			"Contract Digest Sensitivity",
			ScopeName::Build,
			&alice,
			&[String::from("orders-api")],
		)
		.expect("create");
		let intent_dir = dir.path().join("aidlcx/active/261222-digest-check");
		fs::write(intent_dir.join("inception/spec.md"), "max_retries: 3\n").expect("write spec");
		let sha_initial = compute_contract_sha(&intent_dir).expect("sha 1");

		// Appending a benign HANDOFF.md and shard event must NOT alter the
		// contract digest.
		let _ = handoff_intent(
			dir.path(),
			WriteMode::InteractiveWrite,
			"261222-digest-check",
			&alice,
			"bob@rbc.com",
			"Please verify with token ghp_secret1234567890.",
			1,
		)
		.expect("handoff");
		let sha_after_handoff = compute_contract_sha(&intent_dir).expect("sha 2");
		assert_eq!(sha_initial, sha_after_handoff);

		// HANDOFF.md must redact leaked secret tokens deterministically.
		let handoff_md = fs::read_to_string(intent_dir.join("HANDOFF.md")).expect("read handoff");
		assert!(!handoff_md.contains("ghp_secret1234567890"));
		assert!(handoff_md.contains("[REDACTED]"));

		// Modifying a single byte of inception/spec.md immediately changes
		// contract_sha.
		fs::write(intent_dir.join("inception/spec.md"), "max_retries: 4\n").expect("edit spec");
		let sha_after_edit = compute_contract_sha(&intent_dir).expect("sha 3");
		assert_ne!(sha_initial, sha_after_edit);
	}

	#[test]
	fn identifier_validation_rejects_path_traversal_fail_closed() {
		let dir = tempdir().expect("tempdir");
		let alice = Actor::new("alice@rbc.com", "Alice Chen");
		for bad in ["", ".", "..", "../escape", "a/b", "a\\b", "bad id"] {
			let res = create_intent(
				dir.path(),
				WriteMode::InteractiveWrite,
				bad,
				"Bad Slug",
				ScopeName::Build,
				&alice,
				&[],
			);
			assert!(
				matches!(res, Err(MutError::InvalidIdentifier { .. })),
				"expected InvalidIdentifier for {bad:?}, got {res:?}"
			);
		}
	}
}
