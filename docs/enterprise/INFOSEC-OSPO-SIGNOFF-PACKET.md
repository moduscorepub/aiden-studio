# RBC Aiden Studio InfoSec and OSPO Sign-Off Packet

This document gives Royal Bank of Canada Information Security (InfoSec) and the Open Source Program Office (OSPO) the architecture, control matrix, cryptographic invariants, license provenance, and verification commands needed to approve RBC Aiden Studio for enterprise deployment.

| Field | Value |
| --- | --- |
| Product | RBC Aiden Studio (`ca.rbc.aidenstudio`, URL scheme `aiden://`) |
| Workspace Version | `0.1.0` (`Cargo.toml` workspace) |
| Pinned Toolchain | Rust `nightly-2026-12-13` (`rust-toolchain.toml`) |
| Architecture | Native Rust GPU workstation (Metal, Direct3D 11, Vulkan, OpenGL, WebGPU) with zero bundled Chromium |
| Release Repository | `https://artifactory.rbc.com/artifactory/aiden-release` |
| Cargo Registry Mirror | `https://artifactory.rbc.com/artifactory/api/cargo/rust-virtual` |
| Signing Key Identity | `ed25519:rbc-aiden-release-2026` |
| Audit Gate Tool | `tools/audit/aiden-audit.py` (Gates A1 to A6) |

---

## 1. Executive Architecture and Air-Gap Supply Chain Posture

RBC Aiden Studio is a single native Rust workspace that serves four operational personas from one desktop runtime: Aiden Code for engineers, Aiden Workbench for business analysts and product managers, Aiden Desk for front office traders and sales teams, and Aiden Governance for managing directors, risk officers, and compliance reviewers. The last three personas run in zero-terminal mode, where shell panes and command lines are hidden.

The repository enforces strict air-gap and clean-room supply chain boundaries.

| Control | Measured State | Enforcement Mechanism |
| --- | --- | --- |
| External Git dependencies | `0` in `Cargo.toml` and `Cargo.lock` | `tools/audit/aiden-audit.py` Gate A2 |
| Locked Rust packages | `986` entries in `Cargo.lock` (`20` patched crates vendored under `vendor/`) | `--locked` builds against internal Artifactory mirror |
| Engine crate isolation | `0` dependency violations across `lib/*` crates (`86` core crates plus `lib/flight-recorder` and `lib/amcp`) | `tools/engine-boundary.py` via Gate A4 |
| Desktop AIDLCx bridge ports | `0` open localhost TCP or HTTP ports | `lib/aidlcx-view/src/bridge.rs` (`StdioBridge` NDJSON over `stdin`/`stdout`) |
| Telemetry egress | Disabled (`telemetry_enabled = false`) | Locked by Tier 1 MDM policy in `lib/policy/src/lib.rs` |
| External plugins and themes | Disabled (`allow_external_plugins = false`, `allow_public_theme_import = false`) | Fail-closed policy check routing installs to Artifactory |
| Automatic self-updates | Disabled by default (`auto_update_channel = "off"`) | Jamf and Intune manage workstation upgrades |

### Zero-Port Desktop AIDLCx Bridge

Desktop mutation commands for the AI-DLC 1.0.55 lifecycle do not listen on localhost sockets. `StdioBridge` in `lib/aidlcx-view/src/bridge.rs` communicates with the approved Artifactory TypeScript sync engine strictly over child-process `stdin` and `stdout` newline-delimited JSON. Every mutating command requires optimistic concurrency (`expected_revision` and `expected_epoch`) and fails closed with `BridgeError::ReadOnlyObserver` whenever the session runs in `WriteMode::ReadOnlyObserver`.

### Sovereign Distribution and Offline Packaging

Mac and Windows installers are built from deterministic scripts that embed `LICENSE`, `THIRD-PARTY-NOTICES.txt`, and the Tier 1 MDM policy sample, compute SHA-256 manifests (`SHA256SUMS.txt`), and generate CycloneDX 1.5 JSON software bills of materials (`.cdx.json`).

- macOS packaging script: `tools/build/package-rbc-macos-dmg.sh` builds `Aiden Studio.app` (`ca.rbc.aidenstudio`) and compressed `.dmg` images signed with Developer ID Application certificates for Jamf distribution.
- Windows packaging script: `tools/build/package-rbc-windows-msi.ps1` packages `AidenStudio.exe`, `aiden.com`, Artifactory-mirrored ConPTY binaries (`conpty.dll` and `OpenConsole.exe` verified by SHA-256), a WiX v4 `.msi` installer, and a Microsoft Intune Win32 deployment bundle (`install-intune.ps1`, `uninstall-intune.ps1`, `detect-intune.ps1`, `intune-app-manifest.json`).

---

## 2. Three-Tier Sovereign Policy and MDM Lock Matrix

`lib/policy/src/lib.rs` implements monotonic three-tier policy evaluation. Lower tiers cannot weaken or override any key defined in Tier 1.

| Tier | Deployment System | File Path | Override Env Variable | Precedence |
| --- | --- | --- | --- | --- |
| Tier 1 (System MDM) | Jamf Pro (macOS/Linux) or Microsoft Intune (Windows) | `/etc/aiden/policy.toml` or `%ProgramData%\RBC\AidenStudio\policy.toml` | `AIDEN_POLICY_SYSTEM_PATH` | Highest (locks every defined key) |
| Tier 2 (Desk Pack) | Repository or line of business | `.aiden/workspace.toml` (discovered walking up from workspace) | `AIDEN_POLICY_WORKSPACE_PATH` | Middle (subordinate to Tier 1 locks) |
| Tier 3 (User) | Individual workstation preferences | `~/.aiden/policy-user.toml` | `AIDEN_POLICY_USER_PATH` | Lowest (subordinate to Tier 1 and Tier 2) |

### Sovereign Endpoint Defaults (`enterprise/policy.toml`)

- Internal LLM Gateway: `https://llm-gateway.rbc.com` with client header `aiden-studio` and credential variables `RBC_ANTHROPIC_API_KEY` and `RBC_OPENAI_API_KEY`.
- Internal Engineering Knowledge Base: `https://kb.rbc.com/api` with credential variable `RBC_KB_API_KEY` and `top_k = 5`.
- Internal Relay: `wss://aiden-relay.rbc.com`.
- Network Egress Allowlist: `*.rbc.com`, `artifactory.rbc.com`, `github.rbc.com`, `jira.rbc.com`, `confluence.rbc.com`, `localhost`, and `127.0.0.1`. Any host outside this list returns `PolicyDecision::Denied`.

### Block Kill-Switch Matrix

| Block Capability | Default Mode | Runtime Enforcement Behavior |
| --- | --- | --- |
| `webview` | `allowlist_only` | Permits navigation strictly to hosts matching `network.egress_allow`. |
| `notebook` | `entitlement` | Requires an Active Directory group explicitly granting `notebook` or `*`. |
| `screen_share` | `entitlement` | Requires an Active Directory group explicitly granting `screen_share` or `*`. |
| `compute_sandbox` | `self_hosted_only` | Restricted to `https://sandbox.rbc.com`; fails closed if self-hosted URL is blank. |

Any block can be set to `disabled` in Tier 1 MDM to enforce an immediate organization-wide kill-switch with `locked_by_mdm = true`.

### Active Directory Group Entitlements (`AIDEN_AD_GROUPS`)

Explicit denials always win over allows.

| Active Directory Group | Default Persona | Allowed Blocks | Denied Blocks | Denied Agent Tools | Terminal Toggle |
| --- | --- | --- | --- | --- | --- |
| `RBC-GENAI-CONTRACTORS` | Workspace default | None beyond unguarded core | `screen_share`, `webview` | `devin_session`, `browser` | Policy default |
| `RBC-CAPITAL-MARKETS-DESK` | `desk` | `notebook`, `db`, `canvas`, `webview` | None | None | `true` |
| `RBC-BUSINESS-ANALYSTS` | `workbench` | `canvas`, `board`, `db`, `webview` | None | None | `true` |
| `RBC-ENGINEERING` | `code` | `*` (all non-disabled blocks) | None | None | `true` |

---

## 3. Legal-Entity Ring-Fence Clipboard DLP and Outbound Redaction

Cross-jurisdiction data segregation is enforced at the policy engine layer (`EffectivePolicy::is_clipboard_transfer_allowed`) and surfaced directly in the Aiden Desk and Aiden Governance interfaces.

### Registered Legal Entities

`enterprise/policy.toml` registers five ring-fence contexts: `CA-TOR`, `US-NYC`, `UK-LDN`, `EU-FRA`, and `ZERO-DATA-BLUEPRINT`.

| Source Entity | Destination Entity | Decision (`enforce_clipboard_dlp = true`) | Rationale |
| --- | --- | --- | --- |
| Same entity (e.g. `UK-LDN`) | Same entity (`UK-LDN`) | `Allowed` | Data remains within the same legal entity boundary. |
| Distinct entities (e.g. `UK-LDN`) | Distinct entity (`EU-FRA`) | `Denied` (`locked_by_mdm` when Tier 1 locked) | Blocks cross-border client data transfer across panes, editors, drafts, and Companion handoffs. |
| Any entity (e.g. `UK-LDN`) | `ZERO-DATA-BLUEPRINT` | `Allowed` | Exports pure operational rules and spec parameters with zero client bytes. |
| `ZERO-DATA-BLUEPRINT` | Any entity (e.g. `EU-FRA`) | `Allowed` | Imports sanitized blueprint rules without moving protected client records. |

Every blocked clipboard or handoff attempt is recorded in the Governance DLP audit ledger (`DlpAuditRecord`) with source entity, target entity, MDM lock state, policy reason, and a redacted preview.

### Fail-Closed Outbound Secret Redaction

When `ring_fence.redact_secrets_outbound` is `true` (default), `EffectivePolicy::redact_outbound` scrubs sensitive material before prompts, handoffs, or dossier excerpts leave the process.

| Secret or Identifier Class | Pattern Coverage | Replacement Token |
| --- | --- | --- |
| API Keys and Cloud Keys | `sk-ant-...`, `sk-...`, `ghp_`/`gho_`/`ghu_`/`ghs_`/`ghr_...`, `AKIA...` | `[REDACTED_API_KEY]` |
| HTTP Bearer Tokens | Case-insensitive `Bearer <token>` (16 or more token characters) | `Bearer [REDACTED_TOKEN]` |
| PEM Private Keys | `-----BEGIN ... PRIVATE KEY-----` through `-----END ... PRIVATE KEY-----` | `[REDACTED_PRIVATE_KEY]` |
| Local Workstation Home Paths | `/Users/<user>`, `/home/<user>`, `C:\Users\<user>` | `$HOME` |

---

## 4. Phase 4 Regulatory Flight Recorder Dossier

The `lib/flight-recorder` crate (`aiden-flight-recorder`) and `aiden dossier` CLI produce tamper-evident compliance packages for internal audit, Model Risk Management, and regulatory examinations.

### Dossier Structure and Cryptographic Invariants

- **SHA-256 Tamper-Evident Manifest Seal:** `build_dossier` computes a deterministic `manifest_sha256` over the canonical JSON representation of every section. `verify_dossier_manifest` recomputes the digest and fails closed with `DossierError::TamperedManifest` if any byte in any section is modified after export.
- **Formal Second-Reviewer Cryptographic Block:** Gate receipts record `intent_owner`, `approved_by`, and artifact contract SHA-256 digests. The verifier enforces `approved_by != intent_owner` (`self_approval_blocked = true`), rejecting self-approval attempts fail-closed.
- **Executable Specification and `TS-1` Proofs:** Captures deterministic `SpecSimulatorParams::evaluate()` metrics (`collision_rate_pct`, `p99_recovery_ms`, `peak_saturation_pct`, `spec_lock_sha`) along with executable probe verdicts for `TC-001` (50-client HTTP 504 collision cap at or below `12.0%`), `TC-002` (`p99` recovery at or below `1500 ms`), and `TS-1` (stale-feed and retry circuit breaker closed below `circuit_breaker_pct`).
- **Pre-Export Outbound Redaction:** Every prompt, response, and companion excerpt passes through `EffectivePolicy::redact_outbound` prior to serialization so no raw API keys, Bearer tokens, PEM blocks, or workstation home paths enter the dossier.
- **Linked `.aidencast` Integrity Pointer:** When a session recording is attached, the dossier stores the file path and SHA-256 digest of the `.aidencast` artifact.
- **Self-Contained Output Bundle:** `write_dossier_bundle` writes `dossier.json`, `dossier.md`, `dossier.html` (styled offline with zero external CDN links), and `MANIFEST.sha256`.

---

## 5. Executive Web Observer and `amcp/v1` Mobile Companion Protocol

### Executive Web Observer (`aiden web serve --view`)

The browser observer server in `app/aiden/src/daemon/web/observer.rs` gives executives and risk officers live visibility into AIDLCx intents, second-reviewer gates, simulator proofs, and Desk signals without granting write access to developer workstations.

- **Server-Side HTTP `403 Forbidden` Mutation Guard:** When started with `--view`, every non-`GET`/non-`HEAD` request (`POST`, `PUT`, `PATCH`, `DELETE`) to `/observer/*`, `/api`, or `/wire` fails closed with HTTP `403 Forbidden` and structured JSON error code `read_only_observer`.
- **Interactive PTY Socket Isolation:** In `--view` mode, `GET /wire` returns HTTP `403 Forbidden` so browser sessions cannot attach interactive terminal write sockets. WebSocket `/api` calls are restricted to read-only inspection verbs (`ls`, `inspect`, `capture`, `process`, `events`), rejecting all mutating RPCs.
- **Zero External CDN Fetches:** The `/observer` HTML, CSS, and JavaScript payload is compiled into the binary and served locally with zero external `http://` or `https://` `<script>` or `<link>` tags. Gate A6 in `tools/audit/aiden-audit.py` enforces this invariant in CI.
- **Role-Scoped Approver Mode (`--approver-role`):** Explicitly forbidden whenever `--view` is active. When enabled separately for authorized approvers (`business`, `architecture`, or `risk`), `POST /observer/approve` verifies an HMAC-SHA256 token bound to `gate_id`, `role`, and `contract_sha`, and rejects self-approval (`approver_email == intent_owner`) with HTTP `403 Forbidden`.

### Locked `amcp/v1` Mobile Companion Protocol (`lib/amcp`)

The `aiden-amcp` crate (`lib/amcp`) and specification (`docs/protocols/AMCP-V1-SPEC.md`) define the sovereign wire protocol for future iOS and Pairling enterprise mobile companion adoption.

| Security Control | Implementation in `lib/amcp` | Failure Behavior |
| --- | --- | --- |
| Identity and Frame Integrity | Ed25519 signatures (`ed25519-dalek`) over canonical `protocol`, `seq`, `sender_device_id`, `source_entity`, `target_entity`, and SHA-256 of canonical JSON payload | Rejects tampered payloads or invalid signatures with `AmcpError::InvalidSignature` |
| Replay Protection | Stateful `AmcpSessionGuard` requiring strictly monotonic sequence numbers (`seq > last_seq`) | Rejects replayed or out-of-order frames with `AmcpError::ReplayDetected` |
| Legal-Entity Ring-Fence DLP | Evaluates `EffectivePolicy::is_clipboard_transfer_allowed(source_entity, target_entity)` on cross-entity frames | Blocks cross-entity frames (e.g. `UK-LDN` to `EU-FRA`) with `AmcpError::RingFenceDenied` while permitting `ZERO-DATA-BLUEPRINT` |
| Self-Approval Prevention | Enforces `approver_email != author_email` on `GateApprovalSigned` frames | Fails closed before recording any mobile sign-off |
| Sovereign Pairing URI | `aiden://pair?v=amcp1&host=...&fp=...&entity=...&nonce=...` validated against `EffectivePolicy` | Rejects non-`aiden://` schemes and non-RBC/non-LAN hosts |

---

## 6. Open-Source License Provenance and Clean-Room Verification

RBC Aiden Studio complies with every open-source license obligation required by OSPO.

- **Proprietary RBC Extensions and Branding:** `LICENSE` establishes Royal Bank of Canada copyright for RBC proprietary extensions, policy enforcement, branding, and institutional integrations.
- **Verbatim MIT Attribution:** `THIRD-PARTY-NOTICES.txt` (`41,315` lines) preserves the full verbatim upstream MIT copyright and permission notice alongside license texts for all compiled Rust crates, vendored patches under `vendor/`, the Rust standard library, fonts, icons, grammars, and Windows ConPTY runtime notices.
- **Mandatory Package Inclusion:** Every macOS `.app`/`.dmg`, Windows `.msi`/Intune bundle, and Linux archive checks for `LICENSE` and `THIRD-PARTY-NOTICES.txt` before packaging and fails closed if either file is absent.
- **Automated Clean-Room Separation:** `tools/audit/aiden-audit.py` enforces six automated gates across source code, dependency manifests, license notices, crate boundaries, compiled binaries, and Phase 3 governance assets.

| Audit Gate | Scope | Pass Criterion |
| --- | --- | --- |
| Gate A1: Source White-Label | `lib/`, `app/`, `sdk/`, `Cargo.toml`, `.cargo/` | `0` leaked upstream brand tokens or public external service URLs |
| Gate A2: Air-Gap Supply Chain | `Cargo.toml`, `Cargo.lock` | `0` direct external `git` URL or `source = "git+"` dependencies |
| Gate A3: MIT Legal Notices | `THIRD-PARTY-NOTICES.txt` | Verbatim MIT license header and permission clauses present |
| Gate A4: Engine Boundary | All `lib/*` crates via `tools/engine-boundary.py` | `0` reverse dependencies from `lib/*` to `app/*` or `sdk/*` |
| Gate A5: Binary Leak Scan | Compiled `aiden` executable (`--binary PATH`) | `0` hardcoded external service endpoints in binary strings |
| Gate A6: Phase 3 Governance and Zero-CDN | Phase 3 crates, compliance docs, `observer.rs`, `export.rs` | Required governance files present and `0` external CDN `<script>` or `<link>` references |

---

## 7. Reproducible Verification Commands for InfoSec and OSPO Auditors

Auditors can reproduce every claim in this packet from a clean offline checkout of the repository.

### A. Run the Six-Gate Sovereignty Audit

```bash
export PATH="$(dirname "$(rustup which rustc)"):$PATH"
python3 tools/audit/aiden-audit.py --phase3 --binary target/debug/aiden
```

### B. Verify 3-Tier Policy, Egress Allowlist, Ring-Fence DLP, and Outbound Redaction

```bash
export AIDEN_POLICY_SYSTEM_PATH="$PWD/enterprise/policy.toml"
export AIDEN_AD_GROUPS="RBC-GENAI-CONTRACTORS"

# Inspect effective policy and MDM locked key count
target/debug/aiden policy --json

# Verify RBC gateway URL is allowed (exit 0) and untrusted host is denied (exit 1)
target/debug/aiden policy --check-url "https://llm-gateway.rbc.com/v1" --json
target/debug/aiden policy --check-url "https://exfil.untrusted.invalid/drop" --json

# Verify contractor kill-switch blocks webview and screen_share (exit 1)
target/debug/aiden policy --check-block webview --json
target/debug/aiden policy --check-block screen_share --json

# Verify UK-LDN to EU-FRA clipboard transfer fails closed (exit 1) while Zero-Data Blueprint succeeds (exit 0)
target/debug/aiden policy --check-transfer UK-LDN EU-FRA --json
target/debug/aiden policy --check-transfer UK-LDN ZERO-DATA-BLUEPRINT --json

# Verify outbound redaction strips API keys, Bearer tokens, and workstation home paths
target/debug/aiden policy --redact "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 key=sk-ant-api03-1234567890abcdef path=/Users/trader1/book.csv" --json
```

### C. Run Zero-Mock Cryptographic, Policy, Dossier, and AMCP Unit Tests

```bash
export PATH="$(dirname "$(rustup which rustc)"):$PATH"
cargo test --locked -p aiden-policy -p aiden-aidlcx-view -p aiden-flight-recorder -p aiden-amcp
```

### D. Verify Phase 4 Dossier Tamper Seal, `amcp/v1` Self-Test, and Observer HTTP `403` Isolation

```bash
# Export and cryptographically verify a Flight Recorder Dossier
target/debug/aiden dossier --workspace "$PWD" --out /tmp/rbc-dossier-audit --format all --json
target/debug/aiden dossier --verify /tmp/rbc-dossier-audit/dossier.json --json

# Run live Ed25519, replay-guard, and ring-fence DLP self-test for amcp/v1
target/debug/aiden amcp verify-selftest --json

# Run the complete deterministic multi-persona executive walkthrough and HTTP 403 observer proof
tools/build/record-executive-demo.sh --bin target/debug/aiden --out /tmp/rbc-exec-proof --strict
```

### E. Verify Offline macOS Packaging, Notices, and SBOM Generation

```bash
tools/build/package-rbc-macos-dmg.sh \
  --stage-only \
  --bin target/debug/aiden \
  --out /tmp/rbc-macos-pkg-audit
shasum -a 256 -c /tmp/rbc-macos-pkg-audit/SHA256SUMS.txt
```

---

## Sign-Off Record

| Review Authority | Scope | Decision | Reviewer Name and Date |
| --- | --- | --- | --- |
| RBC Information Security (InfoSec) | Air-gap posture, MDM locks, DLP ring-fence, HTTP 403 observer, `amcp/v1` crypto | Pending Sign-Off | |
| RBC Open Source Program Office (OSPO) | `LICENSE`, `THIRD-PARTY-NOTICES.txt`, CycloneDX SBOM, Gates A1 to A6 | Pending Sign-Off | |
| RBC Model Risk and Compliance | Phase 4 Flight Recorder Dossier, second-reviewer block, `TS-1` proofs | Pending Sign-Off | |
