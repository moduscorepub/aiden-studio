//! Pure-Rust AI-DLC 1.0.55 & `aidlcx-team-sync` read/fold engine, Business Lens
//! jargon isolation, zero-port `stdio` NDJSON bridge to the approved Artifactory
//! TypeScript engine, and deterministic Spec Simulator / Calm Desk Signal models.
//!
//! # Charter Invariants
//! 1. **Zero Invention on Disk:** `fold` reads real `<rootDir>/`, `active/*/intent.json`,
//!    `events/*.jsonl`, `*-questions.md`, and `construction/units/*/code-binding.json`
//!    files without synthesizing sidecar manifests.
//! 2. **Respect `HUMAN_TURN`:** UI surfaces never advance workflow stages directly;
//!    state mutations dispatch over the zero-port `stdio` NDJSON bridge (`bridge`)
//!    with optimistic concurrency (`expected_revision` + `expected_epoch`).
//! 3. **Business Lens Jargon Isolation:** [`BusinessCopy`] enforces zero Git SHAs,
//!    file globs, CLI flags, or stack traces in business-facing copy.

pub mod bridge;
pub mod fold;
pub mod model;
pub mod simulator;

pub use bridge::{
	AidlcxCommand, AtomicCheckoutPlan, BridgeError, BridgeResponse, StdioBridge, WriteMode,
};
pub use fold::{
	discover_workspace, fold_intent_dir, lossless_patch_answer, project_workspace,
	reference_preview,
};
pub use model::{
	ActiveDirective, AskOption, AskType, BusinessCopy, CanonicalAidlcxSnapshot, DirectiveKind,
	JargonViolation, PhaseId, PhaseStatus, QuestionEntry, QueueBucket, QuotedArtifact,
	QuotedSourceKind, RoleCopySet, RoleLens, ScopeName, SensorResult, StageEntry, StageMarker,
	StagePlanMode, StageState, StageValidity, TeamAttentionSummary, TeamGateSummary,
	TeamIntentCard, TeamOwnershipMode, TeamUnitSummary, TeamWorkspaceView, UnitDagNode,
	WorkflowStatus,
};
pub use simulator::{
	COLLISION_CAP_PCT, CalmSignalCard, DeskState, DeskVoiceWish, GlossaryEntry, LmdEvidence,
	RECOVERY_BUDGET_MS, RiverNode, SpecSimulatorParams, SpecSimulatorResult, SpecTestProbe,
};
