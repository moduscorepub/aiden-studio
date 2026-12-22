# RBC Aiden Studio Phase 4 Pilot Rollout Runbook (Days 61 to 90)

This runbook governs the Day 61 to Day 90 institutional pilot of RBC Aiden Studio across two pilot pods, defines the zero-PII local telemetry scorecard, and establishes the fail-closed criteria required to cut over from dual-engine Shadow Mode to pure-Rust Bun-free `AIDLCx` execution.

| Field | Value |
| --- | --- |
| Scope | Phase 4 Institutional Pilot (Days 61 to 90) |
| Organization | Royal Bank of Canada (`rbc.com`) |
| Pilot Cohorts | Pod 1 (`CoreEngineeringAidenCode`) and Pod 2 (`FrontOfficeAlphaDesk`) |
| Telemetry Posture | Zero-PII local append-only `SHA-256` hash-chained `JSONL` (`network.telemetry_enabled = false`) |
| Legal-Entity Ring-Fence | `CA-TOR`, `US-NYC`, `UK-LDN`, `EU-FRA`, `ZERO-DATA-BLUEPRINT` |
| Cutover Gate Engine | `lib/pilot-telemetry` (`aiden pilot cutover-check`) and `lib/aidlcx-mut` (`aiden aidlcx-mut tck`) |
| CI Sovereignty Gate | `tools/audit/aiden-audit.py --phase4` (Gates A1 to A7) |

---

## 1. Zero-PII Pilot Governance Posture

All Phase 4 pilot instrumentation operates strictly inside the RBC workstation boundary with zero outbound telemetry egress.

- **MDM-Locked Zero Egress:** Tier 1 MDM policy (`enterprise/policy.toml`) locks `network.telemetry_enabled = false`, `allow_external_plugins = false`, and `allow_public_theme_import = false`.
- **Mandatory Outbound Scrubbing:** Every free-text audit note and entity tag written to the local pilot telemetry ledger (`lib/pilot-telemetry`) passes through `EffectivePolicy::redact_outbound` plus a truncated-PEM header guard before serialization. Raw API keys, Bearer tokens, PEM private keys, and local workstation home paths cannot enter disk records.
- **Tamper-Evident `SHA-256` Ledger Chain:** Each `JSONL` line in `PilotTelemetryStore` seals its canonical payload with the previous record's `record_hash` starting from `GENESIS_CHAIN_HASH`. Any single-byte edit, sequence gap, or line deletion causes `aiden pilot` to fail closed.
- **Read-Only Governance Visibility:** Managing Directors, Risk, and Compliance officers inspect pilot metrics and approve formal gates through Aiden Governance or `aiden web serve --view` (HTTP `403 Forbidden` mutation guard, zero external CDN links).

---

## 2. Pilot Cohort Architecture

### Pod 1: Core Engineering and Architecture (`Aiden Code`)

- **Target Cohort:** Core platform engineers, principal architects, and release leads assigned to Active Directory group `RBC-ENGINEERING`.
- **Operational Persona:** `Aiden Code` (full GPU workstation with terminal, code editor, Git review, `AIDLCx` canvas, and zero-port `StdioBridge`).
- **Primary Workflow:**
  1. Convert architecture and operational insights into portable `aidlcx/active/<intent-id>/intent.json` specifications with executable `TS-1` simulator probes (`TC-001` collision cap, `TC-002` `p99` recovery cap, `TS-1` retry saturation circuit breaker).
  2. Enforce formal second-reviewer `SHA-256` gates (`approved_by != intent_owner`, self-approval blocked fail-closed).
  3. Execute dual-engine Shadow Mode (`lib/aidlcx-mut` compared field-by-field against the approved Artifactory TypeScript sync engine) across linked Git worktrees and non-destructive `intent-conflict/*` push drills.
  4. Export tamper-evident Phase 4 Regulatory Flight Recorder Dossiers (`aiden dossier --format all`) for Model Risk and Internal Audit.

### Pod 2: Front-Office Alpha Desk (`Aiden Workbench` and `Aiden Desk`)

- **Target Cohort:** Front-office Business Analysts (`RBC-BUSINESS-ANALYSTS`) and Fixed Income / Rates Trader champions (`RBC-CAPITAL-MARKETS-DESK`).
- **Operational Personas:** Zero-terminal `Aiden Workbench` (BA specifications using jargon-free `BusinessCopy`) and zero-terminal `Aiden Desk` (live desk ontology, reconciliation, and falsified signal evaluation).
- **Guardrailed Institutional Data Connectors (`lib/ontology` and `lib/lmd`):**
  - **PostgreSQL 17 Class-A Reconciliation (`lib/ontology/src/pg17.rs`):** Strictly `SELECT`-only parameterized queries (`$1..$N`) over `trade_recon.*`. Any DDL or DML keyword (`INSERT`, `UPDATE`, `DELETE`, `DROP`, `ALTER`, `TRUNCATE`, `GRANT`) is rejected fail-closed. Enforces the single-count attribution invariant (`sum(share) <= 1.0` across desks per `execution_event_id`) and append-only `supersedes_id` lineage.
  - **ArangoDB Read-Only AQL (`lib/ontology/src/aql.rs`):** Strictly read-only queries checked by `assert_read_only_aql`, rejecting mutation verbs (`INSERT`, `UPDATE`, `REPLACE`, `REMOVE`, `UPSERT`, `DROP`, `TRUNCATE`, `CREATE`), enforcing regex-validated schema identifiers, parameterized `@bind_vars`, and hard bounds (`MAX_WINDOW_HOURS = 24`, `MAX_ROOMS = 50`, `MAX_MESSAGES = 1000`).
  - **Two-Tier Counterparty Hierarchy (`lib/ontology/src/counterparty.rs`):** Separates parent `FirmGroup` (for chat room recall) from 20-character LEI `LegalEntity` (`LP` vs `LLC` preserved for booking and allocations) via the nine-step precedence ladder, routing any unseen token to the explicit `UnmappedRecord` exception queue.
  - **Solace / Bloomberg IB 7 AM Stale-Feed Breaker (`lib/ontology/src/solace.rs`):** Trips fail-closed whenever stream lag exceeds `1500 ms` or heartbeats stall, and evaluates `EffectivePolicy::is_clipboard_transfer_allowed` on every ingested message to enforce legal-entity ring-fencing (`CA-TOR`, `US-NYC`, `UK-LDN`, `EU-FRA`, `ZERO-DATA-BLUEPRINT`).
  - **Pure-Rust Latent Market Decoder (`lib/lmd`):** Evaluates held-out `bits/RFQ` information gain via causal discrete-time point-process GLM (`tau = 1.0, 5.0, 30.0`) with time-shift falsification and 95% bin-block bootstrap confidence intervals. Reports `VerifiedTimingLift` strictly when `chat_timing.ci95_low > 0.0`, honestly demoting static chatter to `StaticColourOnly` or `NoChatSignal`.

---

## 3. Day 61 to Day 90 Phased Execution Timeline

| Window | Phase | Pod 1 (`Aiden Code`) Milestones | Pod 2 (`Aiden Workbench` / `Aiden Desk`) Milestones | Exit Evidence |
| --- | --- | --- | --- | --- |
| **Days 61 to 70** | Shadow Onboarding and Baseline Capture | Deploy Jamf/Intune Tier 1 MDM policy; record pre-pilot baseline hours alongside initial `SpecLocked` and `GateReviewed` events; run first 6-drill `aiden aidlcx-mut tck` shadow comparison. | Enable zero-terminal `Workbench` and `Desk`; validate Two-Tier Counterparty resolution, read-only PG17 and ArangoDB AQL guards, and Solace 7 AM breaker dry run; run `aiden lmd synth` signal vs null calibration. | Verified `SHA-256` ledger initialized; `0` DLP escapes; first `6/6` TCK drill baseline logged. |
| **Days 71 to 80** | Live Desk Calibration and Conflict Soak | Execute live bare-Git concurrent claim, dirty-worktree takeover, second-reviewer self-approval ban, and push-conflict preservation drills across active intents; verify `TS-1` regression probes on every release candidate. | Run held-out `LMD` evaluation on desk event CSVs (`aiden lmd eval`); audit `UnmappedRecord` counterparty exceptions; verify cross-entity `UK-LDN` to `EU-FRA` transfers route exclusively through `ZERO-DATA-BLUEPRINT`. | Cumulative shadow parity at `100%` with `0` divergences; `0` regression escapes; verified `LMD` CI separation between real timing lift and static colour controls. |
| **Days 81 to 90** | Cutover Readiness Gate and Bun-Free Promotion | Execute final pre-cutover 6-drill soak (`aiden aidlcx-mut tck`); seal Regulatory Flight Recorder Dossier (`aiden dossier`); run `aiden pilot cutover-check` and `aiden-audit.py --phase4`. | Complete Front-Office MD and Risk sign-off via Executive Web Observer (`aiden web serve --view`); confirm steady-state median gate turnaround and insight-to-spec compression across Pod 1 and Pod 2. | `CutoverVerdict::ReadyForBunFreeCutover` (`exit 0`); Gate A1 to A7 green; InfoSec, OSPO, and Model Risk sign-off recorded. |

---

## 4. Bun-Free Cutover Criteria and Rollback Protocol

Cutting over from the Artifactory TypeScript/Bun sync subprocess to the pure-Rust `lib/aidlcx-mut` engine is gated fail-closed by `evaluate_bun_cutover` in `lib/pilot-telemetry/src/scorecard.rs`.

### Mandatory 6-Drill Bare-Git Shadow Parity Suite (`aiden aidlcx-mut tck`)

All six real bare-Git and pure-Rust TCK drills must pass with `0` field-level fold divergences against `aiden-aidlcx-view`:

1. `tck_01_create_and_fold_parity`: Portable `intent.json` creation and deterministic event shard fold.
2. `tck_02_concurrent_claim_stale_epoch_rejection`: Optimistic concurrency guard rejecting stale `expected_epoch`.
3. `tck_03_dirty_worktree_takeover_guard`: Fail-closed refusal of takeover when local worktree changes are unconfirmed.
4. `tck_04_formal_second_reviewer_self_approval_ban`: Cryptographic rejection of `approver == intent_owner` and contract `SHA-256` mismatch.
5. `tck_05_bare_git_non_destructive_conflict_branch`: Live two-clone race against a bare remote preserving `intent-conflict/*` with zero bytes lost.
6. `tck_06_fork_intent_lineage_and_linked_worktree`: Non-destructive `forkedFrom` lineage and real `git worktree add` attachment.

### Fail-Closed Cutover Decision Matrix

| Verdict | Trigger Conditions | Exit Code (`cutover-check`) | Required Operational Action |
| --- | --- | --- | --- |
| `ReadyForBunFreeCutover` | `shadow_parity_pct == 100.0`, `shadow_parity_drills_passed >= 6`, `shadow_parity_divergences == 0`, `regression_escapes == 0`, `dlp_escapes == 0`, and `lead_time_compression_pct > 0.0` | `0` | Authorize promotion to pure-Rust Bun-free `AIDLCx` mutation engine and retire the Artifactory TypeScript subprocess. |
| `HoldShadowMode` | Zero escapes, but any shadow divergence (`> 0`), fewer than `6` passing drills, `< 100%` parity, or non-positive lead-time compression | `1` | Keep dual-engine Shadow Mode active; inspect diff report from `aiden aidlcx-mut shadow-status` and remediate blockers before re-running soak. |
| `RollbackRequired` | Any `regression_escapes > 0` or any `dlp_escapes > 0` | `1` | Halt rollout immediately, pin Tier 1 MDM policy back to read-only observer or prior signed Artifactory build, seal a Flight Recorder Dossier for incident review, and require fresh InfoSec + Model Risk sign-off before resuming. |

---

## 5. Reproducible Pilot Verification Commands

Operators, desk champions, and auditors can reproduce every Phase 4 pilot check offline from an approved RBC workstation.

### A. Quantitative Pilot Scorecard and Bun-Free Cutover Gate

```bash
# Inspect Day 61-90 baseline scorecard (or supply a live hash-chained JSONL ledger)
aiden pilot scorecard
aiden pilot --json scorecard
aiden pilot --ledger "$HOME/.aiden/pilot-telemetry.jsonl" scorecard

# Run fail-closed Bun-free cutover gate (exits 0 only on ReadyForBunFreeCutover)
aiden pilot cutover-check
aiden pilot --ledger "$HOME/.aiden/pilot-telemetry.jsonl" --json cutover-check
```

### B. Pure-Rust AIDLCx Bare-Git TCK and Shadow Parity

```bash
# Run all 6 real bare-Git TCK drills in an isolated temporary workspace
aiden aidlcx-mut tck --json

# Inspect shadow differential parity status
aiden aidlcx-mut shadow-status --json
```

### C. Guardrailed Desk Ontology and Pure-Rust LMD Signal Falsification

```bash
# Verify Two-Tier Counterparty resolution, read-only AQL/PG17 guards, and Solace 7 AM breaker
aiden ontology selftest --json
aiden ontology aql-check --json
aiden ontology pg17-check --json

# Verify Signal World (VerifiedTimingLift) vs Null World (StaticColourOnly / rejected)
aiden lmd synth --json

# Evaluate a real desk event CSV (ts,client,bucket,side,kind)
aiden lmd eval /path/to/desk_events.csv --json
```

### D. Regulatory Dossier and Seven-Gate CI Sovereignty Audit

```bash
# Export and verify a tamper-evident Flight Recorder Dossier
aiden dossier --workspace "$PWD" --out /tmp/rbc-phase4-dossier --format all --json
aiden dossier --verify /tmp/rbc-phase4-dossier/dossier.json --json

# Run all seven clean-room sovereignty and Phase 4 integrity gates (A1 to A7)
export PATH="$(dirname "$(rustup which rustc)"):$PATH"
python3 tools/audit/aiden-audit.py --phase4
```
