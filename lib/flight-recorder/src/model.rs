//! Canonical data structures, inputs, errors, and tamper-evident seal payloads
//! for the Phase 4 Regulatory Flight Recorder Dossier.

use std::path::PathBuf;

use aiden_aidlcx_view::{
	BusinessCopy, CanonicalAidlcxSnapshot, PhaseId, ScopeName, SpecSimulatorParams, SpecTestProbe,
	StageValidity,
};
use aiden_policy::EffectivePolicy;
use serde::{Deserialize, Serialize};

/// Canonical dossier schema identifier embedded in every sealed packet.
pub const DOSSIER_SCHEMA_VERSION: &str = "aiden-flight-recorder/v1";

/// Institutional default legal name normalized from short `"RBC"` policy defaults.
pub const DEFAULT_ORG_LEGAL_NAME: &str = "Royal Bank of Canada";

/// Errors returned while constructing, exporting, or verifying a dossier.
#[derive(Debug, thiserror::Error)]
pub enum DossierError {
	/// The recomputed canonical `SHA-256` digest does not match `manifest_sha256`.
	#[error("tamper-evident dossier manifest mismatch: expected {expected}, actual {actual}")]
	TamperedManifest {
		/// Digest recorded in the dossier's `manifest_sha256` field.
		expected: String,
		/// Digest recomputed from canonical section JSON.
		actual:   String,
	},
	/// JSON serialization or deserialization failed.
	#[error("dossier JSON serialization failure: {0}")]
	Serialization(#[from] serde_json::Error),
	/// Filesystem read or write failed.
	#[error("dossier I/O failure at {path}: {source}")]
	Io {
		/// File or directory path involved.
		path:   PathBuf,
		/// Underlying I/O error.
		source: std::io::Error,
	},
	/// An exported file's on-disk `SHA-256` digest diverged from `MANIFEST.sha256`.
	#[error("bundle checksum mismatch for '{file}': expected {expected}, actual {actual}")]
	ChecksumMismatch {
		/// Bundle-relative filename.
		file:     String,
		/// Expected `SHA-256` hex digest from `MANIFEST.sha256`.
		expected: String,
		/// Actual on-disk `SHA-256` hex digest.
		actual:   String,
	},
	/// A malformed or missing line was encountered inside `MANIFEST.sha256`.
	#[error("invalid MANIFEST.sha256 entry: {detail}")]
	InvalidManifestFile {
		/// Diagnostic description.
		detail: String,
	},
	/// Caller supplied an unknown export format flag.
	#[error("unknown dossier export format '{value}' (expected json|md|html|all)")]
	InvalidFormat {
		/// Unrecognized format token.
		value: String,
	},
}

/// Output formats supported by [`crate::write_dossier_bundle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
	/// Canonical structured `dossier.json` plus `MANIFEST.sha256`.
	Json,
	/// Executive Markdown compliance packet `dossier.md` plus `MANIFEST.sha256`.
	Markdown,
	/// Self-contained zero-CDN institutional `dossier.html` plus `MANIFEST.sha256`.
	Html,
	/// Full compliance packet (`dossier.json`, `dossier.md`, `dossier.html`, `MANIFEST.sha256`).
	#[default]
	All,
}

impl ExportFormat {
	/// Parses a CLI format flag (`json`, `md`, `markdown`, `html`, `all`).
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"json" => Some(Self::Json),
			"md" | "markdown" => Some(Self::Markdown),
			"html" => Some(Self::Html),
			"all" => Some(Self::All),
			_ => None,
		}
	}

	/// Canonical lowercase label.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Json => "json",
			Self::Markdown => "md",
			Self::Html => "html",
			Self::All => "all",
		}
	}
}

/// Institutional organization and sovereign infrastructure metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DossierOrg {
	/// Legal organization name (e.g. `"Royal Bank of Canada"`).
	pub name:            String,
	/// Primary corporate domain (e.g. `"rbc.com"`).
	pub domain:          String,
	/// Default BCP-47 locale tag.
	pub default_locale:  String,
	/// Configured enterprise LLM Gateway URL.
	pub gateway_url:     String,
	/// Configured internal Artifactory supply-chain URL.
	pub artifactory_url: String,
}

/// Business-safe summary of a single projected AI-DLC intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusinessIntentDecision {
	/// Intent slug (e.g. `"261222-payments-retry"`).
	pub intent_id:             String,
	/// Stable `UUIDv7` identifier.
	pub intent_uuid:           String,
	/// Human-readable intent title.
	pub title:                 String,
	/// AI-DLC workflow scope.
	pub scope:                 ScopeName,
	/// Current lifecycle phase.
	pub phase:                 PhaseId,
	/// Current stage number or slug.
	pub stage:                 String,
	/// Lifecycle status (`active`, `handed_off`, `completed`, `archived`).
	pub lifecycle_status:      String,
	/// Current or original intent owner email, if recorded.
	pub owner:                 Option<String>,
	/// Monotonic lease epoch.
	pub epoch:                 u64,
	/// Short `SHA-256` artifact contract digest.
	pub contract_digest_short: String,
	/// Type-enforced jargon-free Business Lens summary.
	pub business_summary:      BusinessCopy,
	/// Architecture-level summary (boundaries, contract digest, gate/repo counts).
	pub architecture_summary:  String,
	/// Bound repository names.
	pub repos:                 Vec<String>,
	/// Number of Construction units tracked under this intent.
	pub unit_count:            usize,
}

/// Answered stakeholder decision captured from `*-questions.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionDecisionRecord {
	/// Stable question identifier (`Q1`, `Q2`, ...).
	pub id:          String,
	/// Outbound-redacted question prompt text.
	pub prompt:      String,
	/// Target stakeholder lens (`business`, `architecture`, `engineering`), if tagged.
	pub target_role: Option<String>,
	/// Outbound-redacted recorded `[Answer]:` value.
	pub answer:      String,
	/// Actor who recorded the decision, if known.
	pub answered_by: Option<String>,
	/// Outbound-redacted relative question file path.
	pub file_path:   Option<String>,
}

/// Architecture and business decisions projected from [`CanonicalAidlcxSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureBusinessDecisions {
	/// Whether real AI-DLC records existed on disk at projection time.
	pub found_on_disk:       bool,
	/// Resolved AI-DLC record root (`aidlcx` or `aidlc`).
	pub root_dir:            String,
	/// Active intent slug, if any.
	pub active_intent_id:    Option<String>,
	/// Active intent display title.
	pub active_intent_title: String,
	/// Active workflow scope.
	pub scope:               ScopeName,
	/// Active lifecycle phase.
	pub phase:               PhaseId,
	/// Active stage number or slug.
	pub current_stage:       String,
	/// Current artifact validity badge.
	pub validity:            StageValidity,
	/// Count of sealed release records in `deploy-ledger.jsonl`.
	pub deploy_ledger_count: usize,
	/// Count of still-open unanswered questions.
	pub open_question_count: usize,
	/// Business-safe summaries of all projected intents.
	pub intent_summaries:    Vec<BusinessIntentDecision>,
	/// Answered `*-questions.md` decision records.
	pub answered_decisions:  Vec<QuestionDecisionRecord>,
}

/// Deterministic `SHA-256` Spec Lock receipt derived from [`SpecSimulatorParams::evaluate`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpecLockReceipt {
	/// Locked simulator parameters.
	pub params:              SpecSimulatorParams,
	/// Predicted thundering-herd collision rate (%).
	pub collision_rate_pct:  f64,
	/// Predicted p99 recovery latency (ms).
	pub p99_recovery_ms:     u32,
	/// Predicted peak gateway saturation (%).
	pub peak_saturation_pct: u32,
	/// Whether the circuit breaker remains closed (healthy).
	pub breaker_healthy:     bool,
	/// Deterministic `SHA-256` spec-lock digest prefix for this parameter tuple.
	pub spec_lock_sha:       String,
	/// True iff every probe (`TC-001`, `TC-002`, `TS-1`) passed.
	pub all_probes_passed:   bool,
	/// Executable test probe verdicts (`TC-001`, `TC-002`, `TS-1`).
	pub probes:              Vec<SpecTestProbe>,
}

/// Optional additional gate record supplied directly via [`DossierInputs`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraGateInput {
	/// Owning intent slug.
	pub intent_id:       String,
	/// Owning intent display title.
	pub intent_title:    String,
	/// Gate identifier (`plan-approval`, `spec-lock`, `deploy-prod`, ...).
	pub gate_id:         String,
	/// Gate class (`formal_second_reviewer` or `lightweight`).
	pub kind:            String,
	/// Current gate status (`open`, `approved`, `rejected`, `stale`).
	pub status:          String,
	/// Intent owner / author email.
	pub intent_owner:    Option<String>,
	/// Approving reviewer email.
	pub approved_by:     Option<String>,
	/// Bound `SHA-256` contract digest.
	pub contract_sha:    String,
	/// Optional draft PR approval reference.
	pub pr_approval_ref: Option<String>,
}

/// Cryptographic second-reviewer verification receipt for one workflow gate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReceipt {
	/// Owning intent slug.
	pub intent_id:               String,
	/// Owning intent display title.
	pub intent_title:            String,
	/// Gate identifier.
	pub gate_id:                 String,
	/// Gate class (`formal_second_reviewer` or `lightweight`).
	pub kind:                    String,
	/// Gate lifecycle status (`open`, `approved`, `rejected`, `stale`).
	pub status:                  String,
	/// Normalized intent owner / author email.
	pub intent_owner:            Option<String>,
	/// Normalized approving reviewer email.
	pub approved_by:             Option<String>,
	/// Bound `SHA-256` artifact contract digest.
	pub contract_sha:            String,
	/// Optional draft PR approval reference.
	pub pr_approval_ref:         Option<String>,
	/// Unconditional institutional policy flag: self-approval is blocked (`true`).
	pub self_approval_blocked:   bool,
	/// True if `approved_by` matched `intent_owner` (fail-closed violation).
	pub self_approval_violation: bool,
	/// True iff the gate satisfies second-reviewer and contract-digest invariants.
	pub invariant_valid:         bool,
	/// Plain-language audit verdict for compliance reviewers.
	pub verdict:                 String,
}

/// Aggregated Formal Second-Reviewer Gate audit summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondReviewerAudit {
	/// Institutional invariant: `approved_by != intent_owner` is strictly enforced.
	pub self_approval_blocked:    bool,
	/// Total workflow gates audited.
	pub total_gates:              usize,
	/// Count of validly approved gates with an independent second reviewer.
	pub approved_gates:           usize,
	/// Count of open gates awaiting second-reviewer sign-off.
	pub open_gates:               usize,
	/// Count of gates that failed the self-approval ban (`approved_by == intent_owner`).
	pub self_approval_violations: usize,
	/// True iff zero self-approval violations and zero invalid/rejected/stale gates exist.
	pub all_invariants_valid:     bool,
	/// True iff at least one gate exists and every gate is validly approved.
	pub all_gates_approved:       bool,
	/// Per-gate verification receipts.
	pub receipts:                 Vec<GateReceipt>,
}

/// Unredacted LLM Gateway or Aiden Companion event submitted to [`crate::build_dossier`].
///
/// Never stored verbatim in [`FlightRecorderDossier`]: every prompt and response
/// excerpt is scrubbed through [`EffectivePolicy::redact_outbound`] plus a
/// fail-closed PEM-header guard before entering [`GatewayAuditLedger`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawGatewayAuditEntry {
	/// Stable audit event identifier.
	pub event_id:         String,
	/// UTC ISO-8601 timestamp.
	pub timestamp_iso:    String,
	/// Originating surface (`coding_harness`, `aiden_companion`, `cross_model_reviewer`).
	pub source:           String,
	/// Routed model identifier.
	pub model:            String,
	/// Legal-entity context tag (`CA-TOR`, `UK-LDN`, ...).
	pub entity:           String,
	/// Raw prompt excerpt prior to mandatory outbound redaction.
	pub prompt_excerpt:   String,
	/// Raw response excerpt prior to mandatory outbound redaction.
	pub response_excerpt: String,
}

/// Outbound-redacted LLM Gateway / Companion ledger entry stored in the dossier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedGatewayAuditEntry {
	/// Stable audit event identifier.
	pub event_id:              String,
	/// UTC ISO-8601 timestamp.
	pub timestamp_iso:         String,
	/// Originating surface.
	pub source:                String,
	/// Routed model identifier.
	pub model:                 String,
	/// Sovereign gateway URL enforced by active enterprise policy.
	pub gateway_url:           String,
	/// Legal-entity context tag.
	pub entity:                String,
	/// Scrubbed prompt excerpt.
	pub prompt_excerpt:        String,
	/// Scrubbed response excerpt.
	pub response_excerpt:      String,
	/// Count of sensitive tokens, keys, or home paths scrubbed in this entry.
	pub redacted_tokens_count: usize,
}

/// Outbound-redacted LLM Gateway and Aiden Companion audit ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayAuditLedger {
	/// Enterprise LLM Gateway display name.
	pub gateway_name:                String,
	/// Enterprise LLM Gateway URL.
	pub gateway_url:                 String,
	/// Whether policy-level outbound secret redaction was active.
	pub outbound_redaction_enforced: bool,
	/// Total audited LLM/Companion interactions.
	pub total_events:                usize,
	/// Total sensitive secrets/tokens/paths scrubbed across all entries.
	pub total_redacted_tokens:       usize,
	/// Redacted audit entries.
	pub entries:                     Vec<RedactedGatewayAuditEntry>,
}

/// Candidate legal-entity transfer event submitted for Ring-Fence DLP auditing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawDlpTransferEvent {
	/// UTC ISO-8601 timestamp of the transfer attempt.
	pub timestamp_iso: String,
	/// Source legal entity (`UK-LDN`, `CA-TOR`, `ZERO-DATA-BLUEPRINT`, ...).
	pub source_entity: String,
	/// Target legal entity (`EU-FRA`, `UK-LDN`, ...).
	pub target_entity: String,
	/// Channel (`clipboard`, `handoff`, `companion`, `zero_data_blueprint`).
	pub channel:       String,
	/// Raw subject preview (always outbound-redacted before entering the dossier).
	pub preview:       String,
}

/// Evaluated Legal-Entity Ring-Fence DLP transfer verdict stored in the dossier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DlpTransferEntry {
	/// UTC ISO-8601 timestamp.
	pub timestamp_iso:    String,
	/// Normalized uppercase source legal entity.
	pub source_entity:    String,
	/// Normalized uppercase target legal entity.
	pub target_entity:    String,
	/// Transfer channel.
	pub channel:          String,
	/// True iff permitted by [`EffectivePolicy::is_clipboard_transfer_allowed`].
	pub allowed:          bool,
	/// True iff blocked by a non-overridable Tier-1 MDM lock.
	pub locked_by_mdm:    bool,
	/// Policy decision rationale.
	pub reason:           String,
	/// Outbound-redacted preview snippet.
	pub redacted_preview: String,
}

/// Legal-Entity Ring-Fence DLP audit ledger and `Zero-Data Blueprint` tally.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingFenceDlpLedger {
	/// Whether fail-closed cross-entity clipboard DLP is enforced.
	pub enforce_clipboard_dlp:      bool,
	/// Registered legal entities configured in enterprise policy.
	pub registered_entities:        Vec<String>,
	/// Count of allowed transfer events.
	pub allowed_count:              usize,
	/// Count of fail-closed blocked transfer events.
	pub blocked_count:              usize,
	/// Count of `Zero-Data Blueprint` cross-entity rule clones (0 client bytes transferred).
	pub zero_data_blueprint_clones: usize,
	/// Evaluated transfer records.
	pub transfers:                  Vec<DlpTransferEntry>,
}

/// Cryptographic pointer to an optional linked `.aidencast` replay recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AidencastReplayPointer {
	/// Outbound-redacted path to the `.aidencast` (or `.aidencast.gz`) file.
	pub path:           String,
	/// Whether the recording file existed on disk when the dossier was sealed.
	pub exists_on_disk: bool,
	/// Recording byte length when present on disk.
	pub size_bytes:     Option<u64>,
	/// Lowercase `SHA-256` hex digest of the recording bytes when present on disk.
	pub sha256:         Option<String>,
}

/// Inputs consumed by [`crate::build_dossier`] to construct a sealed dossier.
#[derive(Clone, Debug)]
pub struct DossierInputs {
	/// Workspace directory to project (and record in the dossier header).
	pub workspace_root:             PathBuf,
	/// Optional pre-projected [`CanonicalAidlcxSnapshot`]; projected from disk when `None`.
	pub snapshot:                   Option<CanonicalAidlcxSnapshot>,
	/// Resolved 3-tier enterprise policy.
	pub policy:                     EffectivePolicy,
	/// Optional active legal-entity override (defaults to `policy.ring_fence.default_entity`).
	pub active_entity:              Option<String>,
	/// Interactive Spec Simulator parameters evaluated for the `SHA-256` Spec Lock Receipt.
	pub simulator_params:           SpecSimulatorParams,
	/// Optional extra workflow gates to verify alongside gates folded from `snapshot`.
	pub extra_gates:                Vec<ExtraGateInput>,
	/// Raw LLM Gateway / Aiden Companion audit events (outbound-redacted during build).
	pub gateway_events:             Vec<RawGatewayAuditEntry>,
	/// Candidate legal-entity ring-fence transfer events to evaluate and record.
	pub dlp_transfers:              Vec<RawDlpTransferEvent>,
	/// Count of `Zero-Data Blueprint` clones executed across ring-fences.
	pub zero_data_blueprints_cloned: usize,
	/// Optional linked `.aidencast` replay recording path on disk.
	pub aidencast_path:             Option<PathBuf>,
	/// Optional deterministic dossier identifier override.
	pub dossier_id:                 Option<String>,
	/// Optional UTC ISO-8601 timestamp override.
	pub generated_at_iso:           Option<String>,
}

impl Default for DossierInputs {
	fn default() -> Self {
		Self {
			workspace_root:              PathBuf::from("."),
			snapshot:                    None,
			policy:                      EffectivePolicy::default(),
			active_entity:               None,
			simulator_params:            SpecSimulatorParams::default(),
			extra_gates:                 Vec::new(),
			gateway_events:              Vec::new(),
			dlp_transfers:               Vec::new(),
			zero_data_blueprints_cloned: 0,
			aidencast_path:              None,
			dossier_id:                  None,
			generated_at_iso:            None,
		}
	}
}

impl DossierInputs {
	/// Constructs inputs targeting `workspace_root` with the active `policy`.
	#[must_use]
	pub fn for_workspace(workspace_root: impl Into<PathBuf>, policy: EffectivePolicy) -> Self {
		Self { workspace_root: workspace_root.into(), policy, ..Self::default() }
	}

	/// Attaches an already-projected [`CanonicalAidlcxSnapshot`].
	#[must_use]
	pub fn with_snapshot(mut self, snapshot: CanonicalAidlcxSnapshot) -> Self {
		self.snapshot = Some(snapshot);
		self
	}

	/// Sets the active legal-entity ring-fence tag.
	#[must_use]
	pub fn with_active_entity(mut self, entity: impl Into<String>) -> Self {
		self.active_entity = Some(entity.into());
		self
	}

	/// Sets the Spec Simulator parameter tuple locked into this dossier.
	#[must_use]
	pub const fn with_simulator_params(mut self, params: SpecSimulatorParams) -> Self {
		self.simulator_params = params;
		self
	}

	/// Attaches raw LLM Gateway / Companion audit events (scrubbed fail-closed during build).
	#[must_use]
	pub fn with_gateway_events(mut self, events: Vec<RawGatewayAuditEntry>) -> Self {
		self.gateway_events = events;
		self
	}

	/// Attaches candidate legal-entity transfer events for DLP ledger evaluation.
	#[must_use]
	pub fn with_dlp_transfers(mut self, transfers: Vec<RawDlpTransferEvent>) -> Self {
		self.dlp_transfers = transfers;
		self
	}

	/// Records the `Zero-Data Blueprint` cross-entity clone count.
	#[must_use]
	pub const fn with_zero_data_blueprints_cloned(mut self, count: usize) -> Self {
		self.zero_data_blueprints_cloned = count;
		self
	}

	/// Links an optional `.aidencast` replay recording file.
	#[must_use]
	pub fn with_aidencast_path(mut self, path: impl Into<PathBuf>) -> Self {
		self.aidencast_path = Some(path.into());
		self
	}
}

/// Complete, tamper-evident Phase 4 Regulatory Flight Recorder Dossier.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlightRecorderDossier {
	/// Dossier schema version (`"aiden-flight-recorder/v1"`).
	pub schema_version:        String,
	/// Stable dossier identifier (`FRD-...`).
	pub dossier_id:            String,
	/// UTC ISO-8601 timestamp when sealed.
	pub generated_at_iso:      String,
	/// Outbound-redacted workspace root path.
	pub workspace_root:        String,
	/// Institutional organization metadata (`Royal Bank of Canada` / `rbc.com`).
	pub org:                   DossierOrg,
	/// Active legal-entity ring-fence (`CA-TOR`, `UK-LDN`, `EU-FRA`, `US-NYC`, ...).
	pub active_entity:         String,
	/// Count of Tier-1 IT/MDM locked policy keys active at seal time.
	pub mdm_locked_keys_count: usize,
	/// Deterministic sorted list of Tier-1 IT/MDM locked policy key names.
	pub mdm_locked_keys:       Vec<String>,
	/// Architecture and Business Decisions projected from [`CanonicalAidlcxSnapshot`].
	pub decisions:             ArchitectureBusinessDecisions,
	/// Deterministic `SHA-256` Spec Lock Receipt (`TC-001`, `TC-002`, `TS-1`).
	pub spec_lock:             SpecLockReceipt,
	/// Formal Second-Reviewer Gate Receipts enforcing `approved_by != intent_owner`.
	pub second_reviewer_gates: SecondReviewerAudit,
	/// Outbound-redacted LLM Gateway and Aiden Companion audit ledger.
	pub gateway_audit:         GatewayAuditLedger,
	/// Legal-Entity Ring-Fence DLP transfer ledger and `Zero-Data Blueprint` tally.
	pub dlp_ledger:            RingFenceDlpLedger,
	/// Optional linked `.aidencast` session replay pointer and `SHA-256` digest.
	pub aidencast_replay:      Option<AidencastReplayPointer>,
	/// Deterministic `SHA-256` hex seal computed over canonical JSON of all fields above.
	pub manifest_sha256:       String,
}

/// Canonical borrow view hashed to produce [`FlightRecorderDossier::manifest_sha256`].
///
/// Destructures every field of [`FlightRecorderDossier`] (except `manifest_sha256`) so
/// adding a new field without sealing it becomes a compile-time error.
#[derive(Serialize)]
pub(crate) struct SealableDossierPayload<'a> {
	pub schema_version:        &'a str,
	pub dossier_id:            &'a str,
	pub generated_at_iso:      &'a str,
	pub workspace_root:        &'a str,
	pub org:                   &'a DossierOrg,
	pub active_entity:         &'a str,
	pub mdm_locked_keys_count: usize,
	pub mdm_locked_keys:       &'a [String],
	pub decisions:             &'a ArchitectureBusinessDecisions,
	pub spec_lock:             &'a SpecLockReceipt,
	pub second_reviewer_gates: &'a SecondReviewerAudit,
	pub gateway_audit:         &'a GatewayAuditLedger,
	pub dlp_ledger:            &'a RingFenceDlpLedger,
	pub aidencast_replay:      &'a Option<AidencastReplayPointer>,
}

/// Receipt returned by [`crate::write_dossier_bundle`] listing all exported files and digests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleExportReceipt {
	/// Output directory containing the bundle files.
	pub out_dir:         PathBuf,
	/// Format requested by the caller.
	pub format:          ExportFormat,
	/// Dossier identifier sealed in the bundle.
	pub dossier_id:      String,
	/// Tamper-evident `manifest_sha256` of the sealed dossier.
	pub manifest_sha256: String,
	/// Exported `(filename, sha256_hex)` pairs recorded in `MANIFEST.sha256`.
	pub files:           Vec<(String, String)>,
	/// Path to the generated `MANIFEST.sha256` table.
	pub manifest_path:   PathBuf,
}

/// Outcome returned by [`crate::verify_dossier_bundle`] after checking disk checksums and seal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleVerificationReport {
	/// Bundle directory verified.
	pub bundle_dir:       PathBuf,
	/// Number of files verified against `MANIFEST.sha256`.
	pub verified_files:   usize,
	/// Dossier ID if `dossier.json` was present and verified.
	pub dossier_id:       Option<String>,
	/// Sealed `manifest_sha256` if `dossier.json` was present and verified.
	pub manifest_sha256:  Option<String>,
	/// True iff every file checksum and manifest seal passed.
	pub integrity_passed: bool,
}
