//! Pure-Rust `AIDLCx` mutation engine, real bare-Git sync & conflict drills,
//! deterministic `HANDOFF.md` generator, and shadow differential parity harness
//! for Bun-free cutover readiness.
//!
//! # Architectural Guarantees
//! 1. **Fail-Closed Observer Mode:** Every mutating entry point rejects
//!    [`WriteMode::ReadOnlyObserver`] with [`MutError::ReadOnlyObserver`]
//!    before touching disk or Git refs.
//! 2. **Optimistic Concurrency Fencing:** Intent handoffs, takeovers, and
//!    Construction unit claims check `expected_epoch` against the folded disk
//!    state and fail closed with [`MutError::StaleEpoch`].
//! 3. **Cryptographic Second-Reviewer Gates:** Formal gates enforce
//!    case-insensitive self-approval bans ([`MutError::SelfApprovalForbidden`])
//!    and SHA-256 contract digest verification
//!    ([`MutError::ContractDigestMismatch`]).
//! 4. **Zero-Checkout Bare-Git Sync:** [`sync_intent_branch_no_head_move`]
//!    commits `aidlcx/active/<intent_id>` onto `refs/heads/intent/<intent_id>`
//!    through a throwaway `GIT_INDEX_FILE` without moving `HEAD` off `main`,
//!    and preserves diverging edits onto `intent-conflict/<intent_id>/<stamp>`
//!    with zero bytes lost.

pub mod events;
pub mod git_ops;
pub mod handoff;
pub mod parity;

pub use aiden_aidlcx_view::WriteMode;
pub use events::{
	Actor, EventActorRecord, ForkOrigin, GateKind, IntentEventRecord, MutError, MutationEngine,
	MutationReceipt, PortableIntentMetadata, UnitCodeBinding, approve_gate, claim_unit,
	compute_contract_sha, create_intent, define_unit, fork_intent, handoff_intent, open_gate,
	record_conflict, take_intent, transition_phase, update_code_binding,
};
pub use git_ops::{
	ConflictSyncResult, LinkedWorktreeReceipt, attach_unit_worktree, clone_worktree,
	current_head_branch, init_bare_remote, pull_intent_branch_no_head_move,
	seed_initial_main_commit, sync_intent_branch_no_head_move,
};
pub use handoff::{HandoffContext, render_handoff_markdown, write_handoff_markdown};
pub use parity::{
	ShadowDiffReport, ShadowDivergence, TckDrillResult, TckParityReport, compare_shadow_snapshots,
	run_bare_git_tck,
};
