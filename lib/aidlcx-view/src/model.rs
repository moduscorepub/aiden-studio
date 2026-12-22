//! Canonical AI-DLC 1.0.55 & `aidlcx-team-sync` structural model with
//! type-enforced Business Lens jargon isolation and Click-to-Steer payloads.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Exact AI-DLC 1.0.55 6 primary scopes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeName {
	/// Build a new feature or system capability.
	#[default]
	Build,
	/// Fix a bug with a pinned failing regression baseline (`TS-1`).
	Fix,
	/// Explore, spike, and produce an interactive specification.
	Discover,
	/// Multi-lens PR & `codekb/` seam review.
	Review,
	/// Generate and execute verification & regression suites.
	Test,
	/// Rehearse and seal a 6-document production release (`deploy --yes`).
	Deploy,
}

impl ScopeName {
	/// Parses a scope name case-insensitively.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"build" => Some(Self::Build),
			"fix" => Some(Self::Fix),
			"discover" => Some(Self::Discover),
			"review" => Some(Self::Review),
			"test" => Some(Self::Test),
			"deploy" => Some(Self::Deploy),
			_ => None,
		}
	}

	/// Canonical lowercase string.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Build => "build",
			Self::Fix => "fix",
			Self::Discover => "discover",
			Self::Review => "review",
			Self::Test => "test",
			Self::Deploy => "deploy",
		}
	}
}

/// Exact AI-DLC 1.0.55 5 lifecycle phases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhaseId {
	/// Stages 0.1 – 0.3.
	Initialization,
	/// Stages 1.0 – 1.6.
	Ideation,
	/// Stages 2.1 – 2.7.
	#[default]
	Inception,
	/// Stages 3.1 – 3.11.
	Construction,
	/// Stages 4.1 – 4.4.
	Operation,
}

impl PhaseId {
	/// Ordered list of all 5 AI-DLC phases.
	pub const ALL: [Self; 5] = [
		Self::Initialization,
		Self::Ideation,
		Self::Inception,
		Self::Construction,
		Self::Operation,
	];

	/// Parses a phase identifier.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"initialization" | "init" => Some(Self::Initialization),
			"ideation" => Some(Self::Ideation),
			"inception" => Some(Self::Inception),
			"construction" => Some(Self::Construction),
			"operation" | "operations" | "deploy" => Some(Self::Operation),
			_ => None,
		}
	}

	/// Human-readable phase label.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Initialization => "Initialization",
			Self::Ideation => "Ideation",
			Self::Inception => "Inception",
			Self::Construction => "Construction",
			Self::Operation => "Operation",
		}
	}

	/// Canonical lowercase slug.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Initialization => "initialization",
			Self::Ideation => "ideation",
			Self::Inception => "inception",
			Self::Construction => "construction",
			Self::Operation => "operation",
		}
	}
}

/// Exact AI-DLC 1.0.55 4 phase states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhaseStatus {
	/// Not yet started.
	#[default]
	Pending,
	/// Currently executing.
	Active,
	/// Completed and verified by gate/sensors.
	Verified,
	/// Skipped for the active scope.
	Skipped,
}

/// Exact AI-DLC 1.0.55 6 stage markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StageMarker {
	/// `[ ]` pending.
	#[default]
	#[serde(rename = " ")]
	Pending,
	/// `[-]` active.
	#[serde(rename = "-")]
	Active,
	/// `[?]` awaiting human gate/approval.
	#[serde(rename = "?")]
	AwaitingApproval,
	/// `[R]` revising after feedback.
	#[serde(rename = "R")]
	Revising,
	/// `[x]` completed.
	#[serde(rename = "x")]
	Completed,
	/// `[S]` skipped.
	#[serde(rename = "S")]
	Skipped,
}

impl StageMarker {
	/// Symbolic bracket glyph (`[ ]`, `[-]`, `[?]`, `[R]`, `[x]`, `[S]`).
	#[must_use]
	pub const fn glyph(self) -> &'static str {
		match self {
			Self::Pending => "[ ]",
			Self::Active => "[-]",
			Self::AwaitingApproval => "[?]",
			Self::Revising => "[R]",
			Self::Completed => "[x]",
			Self::Skipped => "[S]",
		}
	}

	/// Maps to [`StageState`].
	#[must_use]
	pub const fn state(self) -> StageState {
		match self {
			Self::Pending => StageState::Pending,
			Self::Active => StageState::Active,
			Self::AwaitingApproval => StageState::AwaitingApproval,
			Self::Revising => StageState::Revising,
			Self::Completed => StageState::Completed,
			Self::Skipped => StageState::Skipped,
		}
	}
}

/// Stage execution state derived 1:1 from [`StageMarker`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
	/// Pending.
	#[default]
	Pending,
	/// Active.
	Active,
	/// Awaiting human approval.
	AwaitingApproval,
	/// Revising.
	Revising,
	/// Completed.
	Completed,
	/// Skipped.
	Skipped,
}

/// Exact stage plan mode (`EXECUTE` / `SKIP`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum StagePlanMode {
	/// Execute this stage.
	#[default]
	Execute,
	/// Skip this stage.
	Skip,
}

/// Exact AI-DLC 1.0.55 workflow statuses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowStatus {
	/// Active workflow.
	#[default]
	Running,
	/// Completed workflow.
	Completed,
	/// Archived workflow.
	Archived,
	/// Parked awaiting resume.
	#[serde(rename = "parked")]
	Parked,
}

/// Exact AI-DLC 1.0.55 4 validity states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StageValidity {
	/// Up to date with current artifacts.
	#[default]
	#[serde(rename = "current")]
	Current,
	/// Upstream dependency changed; stage is stale.
	#[serde(rename = "stale")]
	Stale,
	/// Needs explicit revalidation.
	#[serde(rename = "needs revalidation")]
	NeedsRevalidation,
	/// No validity hash tracked.
	#[serde(rename = "untracked")]
	Untracked,
}

impl StageValidity {
	/// Human-readable display badge.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Current => "current",
			Self::Stale => "stale",
			Self::NeedsRevalidation => "needs revalidation",
			Self::Untracked => "untracked",
		}
	}
}

/// Exact AI-DLC 1.0.55 11 engine directives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DirectiveKind {
	/// Execute the active stage.
	RunStage,
	/// Dispatch an isolated subagent.
	DispatchSubagent,
	/// Invoke parallel unit swarm.
	InvokeSwarm,
	/// Present formal or lightweight gate.
	PresentGate,
	/// Ask a structured human decision (`AskType`).
	Ask,
	/// Load steering/contract rules.
	LoadSteering,
	/// Print informational card.
	Print,
	/// Show non-blocking notice.
	Notice,
	/// Workflow parked.
	Parked,
	/// Workflow complete.
	Done,
	/// Blocking engine error.
	Error,
}

/// Exact AI-DLC 1.0.55 9 structured `ask` types rendered as native forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AskType {
	/// Confirm inferred scope (`build|fix|discover|review|test|deploy`).
	ScopeConfirm,
	/// Pick an existing active intent or start new.
	IntentPick,
	/// Route new work (`new intent`, `attach`, `fork`).
	NewWorkRouting,
	/// Confirm greenfield vs brownfield project type.
	ProjectType,
	/// Approve stage execution plan (`EXECUTE` / `SKIP`).
	PlanApproval,
	/// Approve deliverable package & SHA-256 contract.
	PackageApproval,
	/// Claim an unclaimed Construction unit (`U1..Un`).
	UnitClaim,
	/// Resume or hand off a paused Construction unit.
	UnitPaused,
	/// Recover from a failed guard/sensor or stale epoch conflict.
	GuardRecovery,
}

impl AskType {
	/// All 9 canonical `ask` types.
	pub const ALL: [Self; 9] = [
		Self::ScopeConfirm,
		Self::IntentPick,
		Self::NewWorkRouting,
		Self::ProjectType,
		Self::PlanApproval,
		Self::PackageApproval,
		Self::UnitClaim,
		Self::UnitPaused,
		Self::GuardRecovery,
	];

	/// Canonical kebab-case label.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::ScopeConfirm => "scope-confirm",
			Self::IntentPick => "intent-pick",
			Self::NewWorkRouting => "new-work-routing",
			Self::ProjectType => "project-type",
			Self::PlanApproval => "plan-approval",
			Self::PackageApproval => "package-approval",
			Self::UnitClaim => "unit-claim",
			Self::UnitPaused => "unit-paused",
			Self::GuardRecovery => "guard-recovery",
		}
	}

	/// Plain-language form title for the active `ask` type.
	#[must_use]
	pub const fn form_title(self) -> &'static str {
		match self {
			Self::ScopeConfirm => "Confirm Workflow Scope",
			Self::IntentPick => "Select Active Intent",
			Self::NewWorkRouting => "Route New Work Item",
			Self::ProjectType => "Confirm Codebase Profile",
			Self::PlanApproval => "Approve Stage Execution Plan",
			Self::PackageApproval => "Approve Locked Specification Package",
			Self::UnitClaim => "Claim Construction Unit",
			Self::UnitPaused => "Resume or Hand Off Paused Unit",
			Self::GuardRecovery => "Resolve Guard / Concurrency Conflict",
		}
	}
}

/// Interactive choice presented inside a native `ask` or `present-gate` form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskOption {
	/// Option identifier.
	pub id:          String,
	/// Human-readable option label.
	pub label:       String,
	/// Canonical `HUMAN_TURN` reply string dispatched on selection.
	pub reply:       String,
	/// Short impact description.
	pub description: String,
}

/// Active AI-DLC directive awaiting human turn or execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveDirective {
	/// Directive kind.
	pub kind:     DirectiveKind,
	/// Optional structured `ask` kind when `kind == DirectiveKind::Ask`.
	pub ask_type: Option<AskType>,
	/// Target stage slug/number.
	pub stage:    Option<String>,
	/// Display title.
	pub title:    String,
	/// Plain-language explanation.
	pub message:  String,
	/// Selectable options rendered as native buttons/radios.
	pub options:  Vec<AskOption>,
	/// Non-empty warning banner (e.g. dirty local edits or stale contract).
	pub warning:  Option<String>,
}

/// Sensor verification result (`project-checks`, regression baseline `TS-1`, etc.).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensorResult {
	/// Sensor identifier (`project-checks`, `regression-ts1`, `security-gate`).
	pub name:     String,
	/// Status (`passed`, `failed`, `warn`, `skipped`, `unknown`).
	pub status:   String,
	/// Whether failures block stage promotion.
	pub blocking: bool,
	/// Short factual summary.
	pub summary:  String,
}

/// One of the 32 canonical AI-DLC stages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageEntry {
	/// Stage number (`0.1`..`4.4`).
	pub number:         String,
	/// Canonical slug.
	pub slug:           String,
	/// Human-readable title.
	pub title:          String,
	/// Owning lifecycle phase.
	pub phase:          PhaseId,
	/// Current marker (`[ ]`..`[S]`).
	pub marker:         StageMarker,
	/// Execution plan mode.
	pub plan:           StagePlanMode,
	/// Artifact validity state.
	pub validity:       StageValidity,
	/// Attached sensor receipts.
	pub sensors:        Vec<SensorResult>,
	/// Open question count in this stage.
	pub open_questions: usize,
}

/// Structured open or answered question parsed losslessly from `*-questions.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionEntry {
	/// Stable question ID (`Q1`, `Q2`, ...).
	pub id:          String,
	/// Question prompt text.
	pub prompt:      String,
	/// Target role (`business`, `architecture`, `engineering`), if tagged.
	pub target_role: Option<String>,
	/// Available choices extracted from bullet options.
	pub choices:     Vec<String>,
	/// Current `[Answer]:` value (`None` when unanswered).
	pub answer:      Option<String>,
	/// Actor who answered.
	pub answered_by: Option<String>,
	/// Relative file path on disk (for lossless patching).
	pub file_path:   Option<String>,
}

/// Role perspective over the single underlying AIDLCx graph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoleLens {
	/// Strictly jargon-free plain business language (enforced by [`BusinessCopy`]).
	Business,
	/// System seams, contract digests, and formal second-reviewer gates.
	Architecture,
	/// Full Git branches, worktree paths, epochs, WIP refs, and sensor diagnostics.
	#[default]
	Engineering,
}

impl RoleLens {
	/// Parses a role lens flag.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"business" | "ba" => Some(Self::Business),
			"architecture" | "arch" => Some(Self::Architecture),
			"engineering" | "eng" => Some(Self::Engineering),
			_ => None,
		}
	}

	/// Display label.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Business => "Business",
			Self::Architecture => "Architecture",
			Self::Engineering => "Engineering",
		}
	}
}

/// Jargon detected inside a candidate Business Lens copy string.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Business Lens jargon isolation violation ({kind}): '{matched}'")]
pub struct JargonViolation {
	/// Category (`git_sha`, `glob_pattern`, `cli_flag`, `git_ref`, `stack_trace`).
	pub kind:    &'static str,
	/// Offending token.
	pub matched: String,
}

/// Type-enforced jargon-free Business Lens copy.
///
/// Can only be constructed via [`BusinessCopy::try_new`] (fail-closed validation)
/// or [`BusinessCopy::sanitize`] (deterministic redaction of engineering tokens).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BusinessCopy(String);

impl BusinessCopy {
	fn patterns() -> &'static [(&'static str, Regex)] {
		static RX: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
			vec![
				("git_sha", Regex::new(r"\b[0-9a-f]{40}\b").expect("sha regex")),
				("glob_pattern", Regex::new(r"\*\*/[A-Za-z0-9_.*-]+").expect("glob regex")),
				("cli_flag", Regex::new(r"--[a-z][a-z0-9-]*(?:=[A-Za-z0-9_./-]+)?").expect("flag regex")),
				("git_ref", Regex::new(r"\brefs/(?:heads|remotes|tags)/[^\s]+").expect("ref regex")),
				("stack_trace", Regex::new(r"\bat\s+[A-Za-z0-9_.$]+\s*\([^)]+:\d+(?::\d+)?\)").expect("trace regex")),
			]
		});
		&RX
	}

	/// Validates `raw` fail-closed against Business Lens jargon rules.
	///
	/// # Errors
	/// Returns [`JargonViolation`] if engineering jargon is present.
	pub fn try_new(raw: impl Into<String>) -> Result<Self, JargonViolation> {
		let s = raw.into();
		for (kind, rx) in Self::patterns() {
			if let Some(m) = rx.find(&s) {
				return Err(JargonViolation { kind, matched: m.as_str().to_owned() });
			}
		}
		Ok(Self(s))
	}

	/// Deterministically strips engineering jargon to produce guaranteed-clean Business copy.
	#[must_use]
	pub fn sanitize(raw: &str) -> Self {
		let mut out = raw.to_owned();
		for (kind, rx) in Self::patterns() {
			let repl = match *kind {
				"git_sha" => "verified snapshot",
				"glob_pattern" => "protected scope",
				"git_ref" => "team workspace branch",
				"stack_trace" => "",
				_ => "",
			};
			out = rx.replace_all(&out, repl).into_owned();
		}
		let normalized = out.split_whitespace().collect::<Vec<_>>().join(" ");
		Self(normalized)
	}

	/// Borrows the validated plain-language text.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

/// Role-specific copy triad attached to every card so the Business Lens never leaks jargon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleCopySet {
	/// Plain business summary guaranteed jargon-free by [`BusinessCopy`].
	pub business:     BusinessCopy,
	/// Architecture summary (system boundaries, contract digest, formal gate status).
	pub architecture: String,
	/// Full engineering summary (branch, epoch, unit worktrees, dirty count).
	pub engineering:  String,
}

impl RoleCopySet {
	/// Selects the appropriate copy for `lens`.
	#[must_use]
	pub fn for_lens(&self, lens: RoleLens) -> &str {
		match lens {
			RoleLens::Business => self.business.as_str(),
			RoleLens::Architecture => &self.architecture,
			RoleLens::Engineering => &self.engineering,
		}
	}
}

/// 4-bucket Squad Action Queue grouping (action-first hierarchy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueBucket {
	/// Open gates, unresolved conflicts, or blocking decisions.
	NeedsDecision,
	/// Handed-off intents or unclaimed Construction units ready to pick up.
	ReadyForHandoff,
	/// Actively driven intents/units.
	#[default]
	InFlight,
	/// Completed or archived intents available for precedent forking.
	CompletedArchive,
}

impl QueueBucket {
	/// Ordered buckets matching `TEAM-WORKSPACE-DESIGN.md`.
	pub const ALL: [Self; 4] = [
		Self::NeedsDecision,
		Self::ReadyForHandoff,
		Self::InFlight,
		Self::CompletedArchive,
	];

	/// Display heading.
	#[must_use]
	pub const fn title(self) -> &'static str {
		match self {
			Self::NeedsDecision => "1. Needs Decision / Gate",
			Self::ReadyForHandoff => "2. Ready for Handoff / Open Units",
			Self::InFlight => "3. In Flight",
			Self::CompletedArchive => "4. Completed Archive",
		}
	}
}

/// Phase-adaptive ownership model (`intent_driver` during Inception, `per_unit` in Construction).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamOwnershipMode {
	/// One driver owns the intent during Inception.
	#[default]
	IntentDriver,
	/// Independent engineers claim parallel units during Construction.
	PerUnit,
}

/// Formal or lightweight gate summary bound to a SHA-256 artifact tree digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamGateSummary {
	/// Gate identifier (`plan-approval`, `spec-lock`, `deploy-prod`).
	pub gate_id:             String,
	/// `lightweight` or `formal_second_reviewer` (self-approval forbidden).
	pub kind:                String,
	/// `open`, `approved`, `rejected`, or `stale`.
	pub status:              String,
	/// Short SHA-256 contract digest prefix.
	pub artifact_digest:     String,
	/// Approving actor email (`None` while open).
	pub approved_by:         Option<String>,
	/// Draft PR approval reference, if bound.
	pub pr_approval_ref:     Option<String>,
}

/// Construction unit card (`U1..Un`) with multi-repo worktree binding & epoch fencing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamUnitSummary {
	/// Unit identifier (`U1`, `unit-api`, ...).
	pub unit_id:             String,
	/// Unit title.
	pub title:               String,
	/// `unclaimed`, `claimed`, `handed_off`, `in_review`, `completed`, `blocked`.
	pub status:              String,
	/// Current owner email.
	pub owner:               Option<String>,
	/// Handoff target email.
	pub handoff_target:      Option<String>,
	/// Monotonic lease epoch counter.
	pub epoch:               u64,
	/// Current stage slug.
	pub stage:               String,
	/// Dependency unit IDs (`U1..Un`) forming the Spatial Workplane DAG.
	pub depends_on:          Vec<String>,
	/// Bound code repositories from `code-binding.json`.
	pub repos:               Vec<String>,
	/// Whether local uncommitted edits exist in the owner's worktree.
	pub dirty_local_changes: bool,
	/// Count of dirty files.
	pub dirty_file_count:    usize,
	/// Linked branch name.
	pub branch:              Option<String>,
	/// Isolated WIP ref (`aidlcx/wip/<intent>/<unit>`).
	pub wip_ref:             Option<String>,
	/// Attached linked worktree path.
	pub worktree_path:       Option<String>,
}

/// Spatial Workplane DAG node pairing a Construction Unit with its orbiting subagents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitDagNode {
	/// Unit identifier.
	pub unit_id:      String,
	/// Title.
	pub title:        String,
	/// Status (`unclaimed`, `claimed`, `in_review`, `completed`, `blocked`).
	pub status:       String,
	/// Owner.
	pub owner:        Option<String>,
	/// Upstream dependencies.
	pub depends_on:   Vec<String>,
	/// Orbiting subagent roles on the Workplane ring (`Developer`, `Cross-Model Reviewer`, `Advisor`, `project-checks`).
	pub ring_agents:  Vec<(String, String)>,
	/// Wing telemetry badge (e.g. `TS-1 green · +142/-18`).
	pub wing_summary: String,
	/// Active gate blocking this unit, if any.
	pub blocked_gate: Option<String>,
}

/// Portable team intent card projected from `active/*/intent.json` + `events/*.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamIntentCard {
	/// Stable UUIDv7.
	pub intent_uuid:               String,
	/// Human-readable slug (`261216-payments-retry`).
	pub intent_id:                 String,
	/// Display title.
	pub title:                     String,
	/// Workflow scope (`build`, `fix`, ...).
	pub scope:                     ScopeName,
	/// `team` or `local` draft visibility.
	pub visibility:                String,
	/// Current phase.
	pub phase:                     PhaseId,
	/// Current stage slug.
	pub stage:                     String,
	/// Lifecycle status (`active`, `handed_off`, `completed`, `archived`).
	pub lifecycle_status:          String,
	/// Action queue bucket.
	pub queue_bucket:              QueueBucket,
	/// Ownership mode (`intent_driver` or `per_unit`).
	pub ownership_mode:            TeamOwnershipMode,
	/// Current intent owner email.
	pub owner:                     Option<String>,
	/// Target recipient of a handoff.
	pub handoff_target:            Option<String>,
	/// Monotonic lease epoch.
	pub epoch:                     u64,
	/// Linked repositories.
	pub repos:                     Vec<String>,
	/// Open question count.
	pub open_question_count:       usize,
	/// Unresolved conflict count (`intent-conflict/*`).
	pub unresolved_conflict_count: usize,
	/// Conflict side-branches.
	pub conflict_branches:         Vec<String>,
	/// True if previous owner has uncommitted local edits.
	pub dirty_code_warning:        bool,
	/// Draft PR URL if present.
	pub draft_pr_url:              Option<String>,
	/// Relative `HANDOFF.md` brief path if present.
	pub handoff_brief_path:        Option<String>,
	/// Short SHA-256 contract digest across intent artifacts.
	pub contract_digest_short:     String,
	/// Gates attached to this intent.
	pub gates:                     Vec<TeamGateSummary>,
	/// Construction units belonging to this intent.
	pub units:                     Vec<TeamUnitSummary>,
	/// Role-lensed copy triad (Business guaranteed jargon-free).
	pub role_copy:                 RoleCopySet,
}

/// Compact attention counts surfaced in the Global Phase Ribbon and tray pulse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAttentionSummary {
	/// Open gates awaiting sign-off.
	pub open_gates:      usize,
	/// Unanswered questions.
	pub open_questions:  usize,
	/// Intents/units ready for handoff or claim.
	pub handoffs_ready:  usize,
	/// Unresolved merge conflicts.
	pub conflicts:       usize,
	/// Unclaimed Construction units.
	pub unclaimed_units: usize,
}

/// Complete Squad Action Queue view.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamWorkspaceView {
	/// Whether real portable `active/*/intent.json` records were found on disk.
	pub found_portable_intents: bool,
	/// Attention summary counts.
	pub attention:              TeamAttentionSummary,
	/// Projected team intent cards ordered by queue priority.
	pub intents:                Vec<TeamIntentCard>,
}

/// Origin kind for a Universal Click-to-Steer [`QuotedArtifact`] pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotedSourceKind {
	/// Code editor file & line range.
	EditorLine,
	/// Git diff hunk.
	GitHunk,
	/// Canvas / Spider-to-River node.
	CanvasNode,
	/// Local SQLite / Parquet database row.
	DbRow,
	/// Interactive What-If Spec Simulator parameter lock.
	SpecSimulatorParam,
	/// Aiden Desk Calm Signal card.
	DeskSignal,
	/// AIDLCx Construction Unit.
	UnitNode,
}

/// Universal Click-to-Steer pin (`QuotedArtifact`) attached to an in-place Click-4 redirect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedArtifact {
	/// Source category.
	pub kind:       QuotedSourceKind,
	/// File path, node ID, or table reference.
	pub reference:  String,
	/// Optional start line.
	pub line_start: Option<u32>,
	/// Optional end line.
	pub line_end:   Option<u32>,
	/// Human-readable pin label.
	pub label:      String,
	/// Redacted excerpt or parameter payload.
	pub excerpt:    String,
	/// Active legal-entity classification tag (`CA-TOR`, `UK-LDN`, `ZERO-DATA-BLUEPRINT`, ...).
	pub entity_tag: String,
}

impl QuotedArtifact {
	/// Formats this pin as a canonical Click-4 plain-words redirect block for the active agent turn.
	#[must_use]
	pub fn to_click4_prompt(&self, instruction: &str) -> String {
		let loc = match (self.line_start, self.line_end) {
			(Some(a), Some(b)) if b > a => format!("{}:{a}-{b}", self.reference),
			(Some(a), _) => format!("{}:{a}", self.reference),
			_ => self.reference.clone(),
		};
		format!(
			"[QuotedArtifact kind={:?} ref={} entity={}] {}\nExcerpt: {}\nRedirect: {}",
			self.kind, loc, self.entity_tag, self.label, self.excerpt, instruction
		)
	}
}

/// Full zero-invention snapshot projected from disk for Aiden Studio chrome & views.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalAidlcxSnapshot {
	/// Workspace root inspected.
	pub workspace_root:      String,
	/// Resolved AIDLCx record root directory (`aidlcx` or `aidlc`).
	pub root_dir:            String,
	/// Whether real AI-DLC records exist on disk (false -> clean onboarding/demo guidance, zero synthetic writes).
	pub found_on_disk:       bool,
	/// Monotonic snapshot revision for optimistic concurrency.
	pub revision:            u64,
	/// Active intent ID.
	pub active_intent_id:    Option<String>,
	/// Active intent title.
	pub active_intent_title: String,
	/// Active scope (`build|fix|discover|review|test|deploy`).
	pub scope:               ScopeName,
	/// Active lifecycle phase.
	pub phase:               PhaseId,
	/// Active stage number/slug.
	pub current_stage:       String,
	/// Workflow status (`Running`, `Completed`, `Archived`, `parked`).
	pub status:              WorkflowStatus,
	/// Artifact validity badge (`current`, `stale`, `needs revalidation`, `untracked`).
	pub validity:            StageValidity,
	/// Turn owner (`human` | `agent`).
	pub turn_owner:          String,
	/// All 5 phase summaries.
	pub phases:              Vec<(PhaseId, PhaseStatus)>,
	/// Canonical stages for the active workflow.
	pub stages:              Vec<StageEntry>,
	/// Active directive (including `ask` form or `present-gate`).
	pub active_directive:    Option<ActiveDirective>,
	/// Parsed open & answered questions from `*-questions.md`.
	pub questions:           Vec<QuestionEntry>,
	/// Spatial Workplane Construction Unit DAG nodes.
	pub unit_dag:            Vec<UnitDagNode>,
	/// Portable Team Workspace Squad Action Queue.
	pub team_workspace:      TeamWorkspaceView,
	/// Count of sealed release records in `deploy-ledger.jsonl`.
	pub deploy_ledger_count: usize,
	/// Active pinned Click-to-Steer `QuotedArtifact`s.
	pub pinned_artifacts:    Vec<QuotedArtifact>,
}
