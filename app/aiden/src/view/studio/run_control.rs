//! Native AIDLCx Run Control surface: 5-phase progress bar, 32-stage table,
//! Role Lens switcher (with type-enforced BusinessCopy jargon isolation),
//! All-9-`ask` native form renderer, lossless `*-questions.md` decision cards,
//! and Universal Click-to-Steer (`QuotedArtifact`) pin drawer.

use aiden_aidlcx_view::{
	AskType, PhaseStatus, QuotedArtifact, QuotedSourceKind, RoleLens, StageMarker,
};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{StudioAction, StudioSurface};
use crate::view::Aiden;

struct AskFormSpec {
	title:   &'static str,
	summary: &'static str,
	warning: Option<&'static str>,
	options: &'static [(&'static str, &'static str, &'static str)],
}

const fn ask_form_spec(ask: AskType) -> AskFormSpec {
	match ask {
		AskType::ScopeConfirm => AskFormSpec {
			title:   "Confirm Workflow Scope (scope-confirm)",
			summary: "Select the canonical AI-DLC 1.0.55 scope governing stage plan and verification gates.",
			warning: None,
			options: &[
				("build", "Build New Capability", "Full 5-phase lifecycle with Unit DAG and TS-1 checks."),
				("fix", "Fix Defect (TS-1 Baseline)", "Pins failing regression test before code modification."),
				("discover", "Discover & Interactive Spec", "Produces Business-lens What-If Spec Simulator."),
			],
		},
		AskType::IntentPick => AskFormSpec {
			title:   "Select Active Intent (intent-pick)",
			summary: "Bind this workstation to an active portable team intent from aidlcx/active/*/intent.json.",
			warning: None,
			options: &[
				("261222-payments-retry", "Idempotent Payments Retry & Jitter Cap", "Phase 3 Construction · epoch 4 · 1 formal gate open."),
				("261220-gilt-rfq-ringfence", "UK-LDN / EU-FRA Gilt RFQ Ring-Fence", "Ready for Handoff · 0 dirty files."),
			],
		},
		AskType::NewWorkRouting => AskFormSpec {
			title:   "Route New Work Item (new-work-routing)",
			summary: "Decide whether incoming business demand starts a fresh intent, attaches to an active unit, or forks a precedent.",
			warning: None,
			options: &[
				("new", "Start Portable Team Intent", "Creates aidlcx/active/<slug> via stdio TS engine."),
				("fork", "Fork Completed Precedent", "Preserves Inception contracts and forkedFrom audit trail."),
			],
		},
		AskType::ProjectType => AskFormSpec {
			title:   "Confirm Codebase Profile (project-type)",
			summary: "Confirm brownfield multi-repo binding vs greenfield scaffold prior to seam analysis.",
			warning: None,
			options: &[
				("brownfield", "Brownfield Multi-Repo (RBC Payments + Aiden Flow)", "Runs codekb/ seam & boundary guard first."),
				("greenfield", "Greenfield Sovereign Service", "Generates baseline RBC CI & policy manifests."),
			],
		},
		AskType::PlanApproval => AskFormSpec {
			title:   "Approve Stage Execution Plan (plan-approval)",
			summary: "Review EXECUTE / SKIP stage selections across Phases 1–4 before dispatching Construction agents.",
			warning: None,
			options: &[
				("approve-plan", "Approve Stage Plan (HUMAN_TURN)", "Unlocks Construction Units U1–U4 with project-checks."),
				("revise-plan", "Revise Stage Selection", "Return to stage plan editor without mutating Git."),
			],
		},
		AskType::PackageApproval => AskFormSpec {
			title:   "Approve Locked Specification Package (package-approval)",
			summary: "Cryptographically bind human approval to SHA-256 contract digest 8f4e2a91c307 across Inception specs.",
			warning: Some("Formal second-reviewer gate: author self-approval is cryptographically blocked."),
			options: &[
				("approve-pkg", "Sign Second-Reviewer Approval", "Appends signed GATE_APPROVED shard via stdio bridge."),
				("revise-pkg", "Request Revision (Click-4 Redirect)", "Attach QuotedArtifact pin to narrow exact edit."),
			],
		},
		AskType::UnitClaim => AskFormSpec {
			title:   "Claim Construction Unit (unit-claim)",
			summary: "Atomically lease an unclaimed Construction unit with expected_epoch fencing and multi-repo linked worktree.",
			warning: None,
			options: &[
				("claim-u3", "Claim U3 · UK-LDN / EU-FRA Telemetry", "Atomic checkout · epoch 2 -> 3 · launches harness."),
				("claim-u4", "Claim U4 · TS-1 50-Client Storm Verification", "Atomic checkout · depends on U2 + U3."),
			],
		},
		AskType::UnitPaused => AskFormSpec {
			title:   "Resume or Hand Off Paused Unit (unit-paused)",
			summary: "Unit U2 has 3 uncommitted files on intent/261222-payments-retry-u2. Choose safe continuity action.",
			warning: Some("Dirty local edits detected in worktree: WIP ref push preserves every local line."),
			options: &[
				("resume-u2", "Resume Unit U2 In-Place", "Reattaches linked worktree and restores active context."),
				("handoff-u2", "Push WIP Ref & Generate HANDOFF.md", "Bumps lease epoch cleanly for teammate pickup."),
			],
		},
		AskType::GuardRecovery => AskFormSpec {
			title:   "Resolve Guard / Concurrency Conflict (guard-recovery)",
			summary: "Non-destructive sync conflict branch intent-conflict/261218-solace-lmd-scoring preserved with zero bytes lost.",
			warning: Some("Stale epoch or sensor failure detected — HEAD was never force-moved."),
			options: &[
				("refresh-fold", "Refresh Remote Shards & Re-Fold", "Runs zero-port SyncTeam and recalculates contract SHA."),
				("inspect-conflict", "Inspect Conflict Side-Branch", "Opens diff view on intent-conflict/* safely."),
			],
		},
	}
}

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let lens = s.lens;
	let selected_phase = s.selected_phase;
	let selected_ask = s.selected_ask;
	let active_card = snap.team_workspace.intents.first();
	let lens_copy = active_card.map_or_else(
		|| String::from("No active intent projected yet."),
		|c| c.role_copy.for_lens(lens).to_owned(),
	);
	let contract_sha = active_card.map_or_else(
		|| String::from("untracked"),
		|c| c.contract_digest_short.clone(),
	);
	let active_intent_id = snap
		.active_intent_id
		.clone()
		.unwrap_or_else(|| String::from("none"));
	let title = snap.active_intent_title.clone();
	let scope_str = snap.scope.as_str().to_owned();
	let validity_str = snap.validity.as_str().to_owned();
	let turn_owner = snap.turn_owner.clone();
	let phases = snap.phases.clone();
	let stage_rows: Vec<_> = snap
		.stages
		.iter()
		.filter(|st| st.phase == selected_phase)
		.cloned()
		.collect();
	let total_stages = snap.stages.len();
	let done_stages = snap
		.stages
		.iter()
		.filter(|st| st.marker == StageMarker::Completed)
		.count();
	let questions = snap.questions.clone();
	let pins = snap.pinned_artifacts.clone();
	let banner = s.status_banner.clone();
	let last_click4 = s.last_click4_prompt.clone();
	let entity = s.active_entity.clone();
	let apprenticeship = s.apprenticeship_mode;
	let form = ask_form_spec(selected_ask);
	let disk_note = if snap.found_on_disk {
		format!("Live on-disk projection · {}/{}", snap.workspace_root, snap.root_dir)
	} else {
		format!("Zero-invention preview (0 files written to {})", snap.workspace_root)
	};

	let sample_pin = QuotedArtifact {
		kind:       QuotedSourceKind::EditorLine,
		reference:  String::from("payments-gateway/src/retry_policy.rs"),
		line_start: Some(42),
		line_end:   Some(68),
		label:      String::from("Jitter Backoff Ceiling (retry_policy.rs:42-68)"),
		excerpt:    String::from("let jitter = rng_jitter(base_ms, 0.60); // cap collision <= 12.0%"),
		entity_tag: entity,
	};

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:workflow/>
							<span>"AIDLCx 1.0.55 Native Run Control · Zero-Port stdio Engine"</span>
						</span>
						<div class="ad-h1">{title}</div>
						<div class="ad-sub">{disk_note}</div>
					</div>
					<div class="ad-hd-actions">
						<div class="ad-seg" role="tablist" aria-label="Role Lens">
							<button class="ad-seg-btn" class:on={lens == RoleLens::Business} type="button"
								on:click={StudioAction::SetLens(RoleLens::Business)}>
								<span>"Business Lens"</span>
							</button>
							<button class="ad-seg-btn" class:on={lens == RoleLens::Architecture} type="button"
								on:click={StudioAction::SetLens(RoleLens::Architecture)}>
								<span>"Architecture"</span>
							</button>
							<button class="ad-seg-btn" class:on={lens == RoleLens::Engineering} type="button"
								on:click={StudioAction::SetLens(RoleLens::Engineering)}>
								<span>"Engineering"</span>
							</button>
						</div>
						<button class="ad-btn" type="button" on:click={StudioAction::SetSurface(StudioSurface::TeamWorkspace)}>
							<i:users/><span>"Team Workspace"</span>
						</button>
						<button class="ad-btn" type="button" on:click={StudioAction::SetSurface(StudioSurface::Terminals)}>
							<i:terminal/><span>"Return to Terminals"</span>
						</button>
					</div>
				</div>

				if let Some((tone, msg)) = banner {
					<div class={format!("ad-notice {tone}")}>
						<span>{msg}</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>"Dismiss"</button>
					</div>
				}

				<div class="ad-phases">
					for (idx, (pid, pst)) in phases.into_iter().enumerate(), key = pid.as_str() {
						<button class="ad-phase-step"
							class:verified={pst == PhaseStatus::Verified}
							class:active={pst == PhaseStatus::Active}
							class:selected={pid == selected_phase}
							type="button"
							on:click={StudioAction::SelectPhase(pid)}>
							<div class="ad-row-between">
								<span class="ad-phase-num">{format!("Phase {idx}")}</span>
								<span class={match pst {
									PhaseStatus::Verified => "ad-chip ok",
									PhaseStatus::Active => "ad-chip blue",
									PhaseStatus::Pending => "ad-chip",
									PhaseStatus::Skipped => "ad-chip warn",
								}}>{format!("{pst:?}")}</span>
							</div>
							<span class="ad-phase-name">{pid.label()}</span>
						</button>
					}
				</div>

				if apprenticeship {
					<div class="ad-apprentice">
						<div class="ad-row-between">
							<span class="ad-card-title">
								<i:lightbulb/>
								<span>"Cognitive Apprenticeship · Visible Cross-Model Adversarial Debate (Unit U2)"</span>
							</span>
							<span class="ad-chip gold">"Anti-Rubber-Stamp Reasoning"</span>
						</div>
						<div class="ad-debate-grid">
							<div class="ad-card-muted">
								<span class="ad-opt-label">"Coding Harness Proposal"</span>
								<span class="ad-sub">"Proposed fixed 250ms retry backoff on HTTP 504 gateway timeouts to minimize single-client latency."</span>
							</div>
							<div class="ad-card-muted">
								<span class="ad-opt-label">"Cross-Model Reviewer Challenge"</span>
								<span class="ad-sub">"Rejected fixed backoff: under a 50-client storm it synchronizes retries into a 28% collision herd and trips TS-1."</span>
							</div>
							<div class="ad-card-muted">
								<span class="ad-opt-label">"Causal Resolution (SHA-256 Locked)"</span>
								<span class="ad-sub">"Switched to 60–85% full jitter verified in Spec Simulator (collision 5.3%, p99 1185ms, TS-1 PASS)."</span>
							</div>
						</div>
					</div>
				}

				<div class="ad-grid-split">
					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:list-checks/>
								<span>{format!("{} Stages ({done_stages}/{total_stages} complete)", selected_phase.label())}</span>
							</span>
							<div class="ad-row">
								<span class="ad-chip blue">{format!("scope:{scope_str}")}</span>
								<span class="ad-chip ok">{format!("validity:{validity_str}")}</span>
								<span class="ad-chip gold">{format!("turn:{turn_owner}")}</span>
								<span class="ad-mono">{format!("sha256:{contract_sha}")}</span>
							</div>
						</div>

						<div class="ad-card-muted">
							<div class="ad-row-between">
								<span class="ad-card-title">
									<i:eye/>
									<span>{format!("{} Perspective", lens.label())}</span>
								</span>
								if lens == RoleLens::Business {
									<span class="ad-chip ok">"BusinessCopy Verified · 0 Engineering Jargon"</span>
								} else {
									<span class="ad-mono">{active_intent_id.clone()}</span>
								}
							</div>
							<div class="ad-sub">{lens_copy}</div>
						</div>

						<div class="ad-stage-list">
							for st in stage_rows, key = st.number.clone() {
								<div class="ad-stage-row"
									class:active={st.marker == StageMarker::Active || st.marker == StageMarker::AwaitingApproval}
									class:done={st.marker == StageMarker::Completed}>
									<div class="ad-row">
										<span class="ad-marker"
											class:done={st.marker == StageMarker::Completed}
											class:wait={st.marker == StageMarker::AwaitingApproval}>
											{st.marker.glyph()}
										</span>
										<span class="ad-mono">{st.number}</span>
										<span>{st.title}</span>
									</div>
									<div class="ad-row">
										for sensor in st.sensors, key = sensor.name.clone() {
											<span class={if sensor.status == "passed" { "ad-chip ok" } else { "ad-chip warn" }}>
												{format!("{}: {}", sensor.name, sensor.status)}
											</span>
										}
										<span class="ad-chip">{st.validity.as_str()}</span>
									</div>
								</div>
							}
						</div>

						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:pin/>
								<span>"Universal Click-to-Steer (QuotedArtifact Drawer)"</span>
							</span>
							<div class="ad-row">
								<button class="ad-btn sm" type="button" on:click={StudioAction::PinArtifact(sample_pin)}>
									<i:pin/><span>"Pin Editor Range"</span>
								</button>
								<button class="ad-btn sm primary" type="button" on:click={StudioAction::DispatchClick4}>
									<i:send/><span>"Send Click-4 Redirect"</span>
								</button>
							</div>
						</div>

						for (idx, pin) in pins.into_iter().enumerate(), key = format!("pin-{idx}-{}", pin.reference) {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{pin.label}</span>
									<span class="ad-chip gold">{pin.entity_tag}</span>
								</div>
								<span class="ad-mono">{pin.reference}</span>
								<span class="ad-sub">{pin.excerpt}</span>
							</div>
						}

						if let Some(prompt) = last_click4 {
							<div class="ad-notice ok">
								<span class="ad-mono">{prompt}</span>
							</div>
						}
					</div>

					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:sparkle/>
								<span>"Native All-9-Ask Form Renderer (HUMAN_TURN)"</span>
							</span>
							<span class="ad-chip blue">{selected_ask.as_str()}</span>
						</div>

						<div class="ad-ask-tabs">
							for ask in AskType::ALL, key = ask.as_str() {
								<button class="ad-ask-tab" class:on={ask == selected_ask} type="button"
									on:click={StudioAction::SelectAsk(ask)}>
									{ask.as_str()}
								</button>
							}
						</div>

						<div class="ad-card-muted">
							<div class="ad-opt-label">{form.title}</div>
							<div class="ad-sub">{form.summary}</div>
							if let Some(warn) = form.warning {
								<div class="ad-notice warn">
									<span>{warn}</span>
								</div>
							}
							for &(opt_id, opt_lbl, opt_desc) in form.options, key = opt_id {
								<button class="ad-opt-btn" type="button"
									on:click={if opt_id == "claim-u3" {
										StudioAction::ClaimUnit {
											intent_id: active_intent_id.clone(),
											unit_id:   String::from("U3"),
										}
									} else if opt_id == "claim-u4" {
										StudioAction::ClaimUnit {
											intent_id: active_intent_id.clone(),
											unit_id:   String::from("U4"),
										}
									} else if opt_id == "refresh-fold" {
										StudioAction::SyncTeam
									} else {
										StudioAction::AnswerQuestion {
											question_id: String::from("Q1"),
											answer:      opt_lbl.to_owned(),
										}
									}}>
									<span class="ad-opt-label">{opt_lbl}</span>
									<span class="ad-opt-desc">{opt_desc}</span>
								</button>
							}
						</div>

						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:doc/>
								<span>"Lossless *-questions.md Decision Cards"</span>
							</span>
						</div>

						for q in questions, key = q.id.clone() {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{format!("{}: {}", q.id, q.prompt)}</span>
									if let Some(ans) = &q.answer {
										<span class="ad-chip ok">{format!("Answered: {ans}")}</span>
									} else {
										<span class="ad-chip warn">"Awaiting Decision"</span>
									}
								</div>
								<div class="ad-row">
									for choice in q.choices, key = choice.clone() {
										<button class="ad-btn sm" type="button"
											on:click={StudioAction::AnswerQuestion {
												question_id: q.id.clone(),
												answer:      choice.clone(),
											}}>
											{choice}
										</button>
									}
								</div>
							</div>
						}
					</div>
				</div>
			</div>
		</div>
	);
}
