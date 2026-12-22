# Aiden Mobile Companion Protocol (`amcp/v1`) — Locked Specification

- **Status:** Locked (`v1`)
- **Protocol Identifier:** `amcp/v1`
- **Reference Implementation:** `lib/amcp` (`aiden-amcp` Rust workspace crate)
- **CLI Diagnostics:** `aiden amcp [--json] [verify-selftest | pair-uri]`
- **Enterprise Scope:** Royal Bank of Canada (RBC) sovereign workstation-to-mobile control plane and future native iOS / Pairling enterprise companion integration

---

## 1. Charter & Security Architecture

`amcp/v1` defines the authenticated wire schema, Ed25519 signature envelope, stateful replay-protection guard, Legal-Entity Ring-Fence DLP enforcement, formal second-reviewer governance gate, and sovereign pairing URI grammar connecting an RBC **Aiden Studio** workstation with a managed iOS companion client (including RBC's future native SwiftUI + Liquid Glass companion built on the **Pairling** enterprise transport bridge).

### Non-Negotiable Invariants

1. **Zero-Trust Cryptographic Authenticity:** Every frame is wrapped in a `SignedEnvelope` authenticated with a 32-byte Ed25519 device key using strict curve verification (`verify_strict`).
2. **Deterministic Cross-Runtime Canonicalization:** Payloads are canonicalized into compact, lexicographically key-sorted JSON before SHA-256 hashing so Rust (`aiden-amcp`), Swift (`CryptoKit` + `JSONEncoder`), and Go (`crypto/ed25519` + `encoding/json`) produce byte-identical signatures.
3. **Strict Monotonic Replay Protection:** Every session maintains a sequence watermark (`last_seq: u64`). Frames with `seq <= last_seq` fail closed with `ReplayDetected`. The watermark advances strictly **after** signature, replay, ring-fence DLP, and governance checks all succeed.
4. **Fail-Closed Legal-Entity Ring-Fence DLP:** Cross-entity mobile frames (for example `UK-LDN -> EU-FRA`) are evaluated via `aiden_policy::EffectivePolicy::is_clipboard_transfer_allowed(source_entity, target_entity)`. Cross-border transfers fail closed (`RingFenceDenied`) unless explicitly scoped as `ZERO-DATA-BLUEPRINT` or matching the same legal entity.
5. **Formal Second-Reviewer Governance:** `GateApprovalSigned` frames enforce three fail-closed checks: (a) the gate must be registered on the session guard (or bound to a known workstation author), (b) `contract_sha256` must match the locked specification digest, and (c) `approver_email` must differ case-insensitively from `author_email` (`SelfApprovalBlocked`).
6. **Sovereign Air-Gap Transport:** Pairing URIs (`aiden://pair?v=amcp1&...`) reject non-`aiden://` schemes and reject any target host outside RBC's `EffectivePolicy` egress allowlist (`*.rbc.com`, `localhost`, `127.0.0.1`) and private RFC 1918 / RFC 4193 / RFC 6598 corporate LAN ranges. All enterprise relay traffic routes strictly through RBC-internal infrastructure (`wss://aiden-relay.rbc.com`).

---

## 2. Wire Schema (`lib/amcp/src/wire.rs`)

All wire frames serialize as UTF-8 JSON.

### 2.1 `PersonaMask`

Encodes the institutional personas a paired mobile device is entitled to observe or drive. Serialized as explicit booleans for unambiguous Swift/Go/Rust decoding, with a 4-bit compact bitmask mapping:

| Field | Bit | Value | Operational Persona |
| --- | --- | --- | --- |
| `code` | `0` | `0x01` | Aiden Code (Engineering & Architecture workstation) |
| `workbench` | `1` | `0x02` | Aiden Workbench (Zero-terminal Business Analyst / Product studio) |
| `desk` | `2` | `0x04` | Aiden Desk (Zero-terminal Front-Office Trader & Sales studio) |
| `governance_observer` | `3` | `0x08` | Aiden Governance (Zero-terminal MD, Risk & Compliance observer/approver) |

```json
{
  "code": false,
  "workbench": true,
  "desk": true,
  "governance_observer": true
}
```

### 2.2 `DeviceIdentity`

Bound to each paired mobile client during onboarding and persisted in the workstation's authorized device store:

| Field | Type | Description |
| --- | --- | --- |
| `device_id` | `string` | Stable unique device identifier (e.g., `iphone-16-pro-tor-01`) |
| `public_key_b64` | `string` | Standard Base64-encoded 32-byte Ed25519 verifying key |
| `legal_entity` | `string` | Bound RBC legal entity (e.g., `CA-TOR`, `US-NYC`, `UK-LDN`, `EU-FRA`) |
| `persona_mask` | `PersonaMask` | Role-scoped persona entitlements granted by AD/MDM |
| `app_bundle_id` | `string` | Mobile application bundle identifier (e.g., `ca.rbc.aiden.mobile`) |

### 2.3 `SignedEnvelope`

Every `amcp/v1` protocol message travels inside a `SignedEnvelope`:

| Field | Type | Constraints |
| --- | --- | --- |
| `protocol` | `string` | Must equal `"amcp/v1"` |
| `seq` | `u64` | Strictly increasing per session (`seq > last_seq`; starts at `1`) |
| `sender_device_id` | `string` | Non-empty; must not contain `\|`, CR/LF, or ASCII control bytes |
| `source_entity` | `string` | Non-empty source legal entity; no `\|` or control bytes |
| `target_entity` | `string` | Non-empty destination legal entity; no `\|` or control bytes |
| `payload` | `AmcpPayload` | Internally tagged (`"type": "<snake_case>"`) payload variant |
| `signature_b64` | `string` | Standard Base64-encoded 64-byte Ed25519 signature |

### 2.4 `AmcpPayload` Variants

`AmcpPayload` uses serde's internal tag `#[serde(tag = "type", rename_all = "snake_case")]`:

| `"type"` Tag | Direction | Fields |
| --- | --- | --- |
| `hello` | Workstation ↔ Mobile | `protocol: string`, `workstation_id: string`, `entity: string`, `capabilities: string[]` |
| `auth_challenge` | Workstation → Mobile | `nonce_b64: string`, `expires_epoch_s: u64` |
| `auth_proof` | Mobile → Workstation | `device_id: string`, `nonce_b64: string`, `challenge_sig_b64: string` |
| `persona_sync` | Workstation → Mobile | `persona: "code"\|"workbench"\|"desk"\|"governance"`, `active_intent: string\|null`, `phase: string`, `validity: string`, `attention_gates: u32`, `attention_units: u32` |
| `gate_approval_request` | Workstation → Mobile | `intent_id: string`, `gate_id: string`, `contract_sha256: string`, `author_email: string`, `summary_business: string` |
| `gate_approval_signed` | Mobile → Workstation | `intent_id: string`, `gate_id: string`, `contract_sha256: string`, `approver_email: string`, `approved: bool`, `note: string\|null` |
| `voice_wish_push` | Mobile → Workstation | `signal_ref: string`, `entity: string`, `transcript: string`, `zero_data: bool` |
| `kill_switch_command` | Mobile → Workstation | `signal_id: string`, `halt: bool`, `reason: string` |
| `dlp_policy_sync` | Workstation → Mobile | `entity: string`, `enforce_clipboard_dlp: bool`, `mdm_locked_keys: string[]` |
| `heartbeat` | Bidirectional | `seq: u64`, `timestamp_epoch_s: u64` |

#### Example `SignedEnvelope` (`gate_approval_signed`)

```json
{
  "protocol": "amcp/v1",
  "seq": 1,
  "sender_device_id": "iphone-16-pro-tor-01",
  "source_entity": "CA-TOR",
  "target_entity": "CA-TOR",
  "payload": {
    "type": "gate_approval_signed",
    "intent_id": "INT-2026-014",
    "gate_id": "GATE-SEC-01",
    "contract_sha256": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
    "approver_email": "bob.risk@rbc.com",
    "approved": true,
    "note": "Approved with TS-1 latency proof"
  },
  "signature_b64": "<88-char standard Base64 Ed25519 signature>"
}
```

---

## 3. Canonical JSON & Ed25519 Signature Contract (`lib/amcp/src/crypto.rs`)

### 3.1 Canonical Payload Serialization

1. Serialize `payload` to its JSON value tree (`type` tag included).
2. Recursively sort every JSON object's keys in ascending UTF-8 / Unicode code point order (`BTreeMap<&str, &Value>`).
3. Preserve array element ordering verbatim.
4. Emit compact JSON with zero insignificant whitespace and unescaped forward slashes (`/`).
   - **Swift (`iOS` / `Pairling`):** Configure `JSONEncoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]`.
   - **Go (`connectd`):** Marshal via `encoding/json` from `map[string]any` (keys sorted lexicographically by default) with `SetEscapeHTML(false)`.
   - **Python:** `json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`.

### 3.2 Envelope Signing Preimage

Compute:

```text
payload_sha256 = lowercase_hex(SHA-256(UTF8(canonical_json(payload))))
preimage       = UTF8("{protocol}|{seq}|{sender_device_id}|{source_entity}|{target_entity}|{payload_sha256}")
```

Header fields (`protocol`, `sender_device_id`, `source_entity`, `target_entity`) MUST be non-empty and MUST NOT contain `|`, `\n`, `\r`, or ASCII control bytes (`< 0x20` or `0x7f`). This guarantees an injective, non-malleable field framing with zero ambiguity.

### 3.3 Ed25519 Signature & Public Key Fingerprint

- **Key Generation:** 32-byte seed drawn from OS CSPRNG (`getrandom` on desktop/server; Apple Keychain / Secure Enclave-backed key generation on iOS).
- **Signature Encoding:** 64 raw signature bytes encoded as standard Base64 (`RFC 4648 §4`, padded).
- **Verification Mode:** Strict Ed25519 verification (`VerifyingKey::verify_strict`), rejecting small-order public keys and malleable signatures.
- **Key Fingerprint (`fp`):**
  ```text
  fp = "SHA256:" + base64url_nopad(SHA-256(public_key_32_bytes))
  ```

### 3.4 Challenge Authentication Transcript (`auth_proof`)

When answering an `AuthChallenge`, the mobile device signs a domain-separated transcript:

```text
challenge_preimage = UTF8("amcp/v1|auth_challenge|{device_id}|{nonce_b64}")
challenge_sig_b64  = base64_std(Ed25519_Sign(device_sk, challenge_preimage))
```

The resulting `AuthProof` payload is then itself transmitted inside a `SignedEnvelope` so both session sequence protection and challenge binding are enforced simultaneously.

---

## 4. Stateful Verification Pipeline (`AmcpSessionGuard`)

`AmcpSessionGuard::verify(&mut self, envelope: &SignedEnvelope)` executes six ordered fail-closed stages. Any failure returns an `AmcpError` immediately **without** mutating `last_seq` or consuming pending gates:

| Order | Stage | Condition | Failure Error |
| --- | --- | --- | --- |
| 1 | Protocol Lock | `envelope.protocol == "amcp/v1"` | `UnsupportedProtocol` |
| 2 | Peer Identity | If pinned, `sender_device_id == expected_device_id` | `DeviceMismatch` |
| 3 | Cryptographic Proof | `verify_strict(preimage, signature_b64)` | `InvalidSignature` |
| 4 | Replay Window | `envelope.seq > self.last_seq` | `ReplayDetected` |
| 5 | Ring-Fence DLP | `policy.is_clipboard_transfer_allowed(source_entity, target_entity)` + inner `VoiceWishPush` entity consistency | `RingFenceDenied` |
| 6 | Payload Invariants | `Hello.protocol == "amcp/v1"`, `AuthProof` challenge signature & device match, `GateApprovalSigned` registered gate + `contract_sha256` match + `approver_email != author_email` | `UnsupportedProtocol`, `InvalidSignature`, `UnknownGateRequest`, `ContractDigestMismatch`, `SelfApprovalBlocked` |

### 4.1 Legal-Entity Ring-Fence Rules

Evaluated directly through `aiden-policy`:

- **Same Entity (`CA-TOR -> CA-TOR`, `UK-LDN -> UK-LDN`):** `Allowed`.
- **Zero-Data Blueprint (`ZERO-DATA-BLUEPRINT -> EU-FRA`, `UK-LDN -> ZERO-DATA-BLUEPRINT`):** `Allowed`, provided an inner `VoiceWishPush` with `zero_data: false` does not attempt to smuggle a restricted entity (e.g., `entity: "UK-LDN"`) inside a `ZERO-DATA-BLUEPRINT` outer envelope.
- **Cross-Entity (`UK-LDN -> EU-FRA`, `CA-TOR -> US-NYC`):** `Denied` fail-closed with `AmcpError::RingFenceDenied` (carrying `locked_by_mdm` provenance from Tier-1 `/etc/aiden/policy.toml`).

---

## 5. Sovereign Pairing URI (`lib/amcp/src/pairing.rs`)

### 5.1 Grammar

```text
aiden://pair?v=amcp1&host=<host[:port]>&fp=<SHA256:base64url>&entity=<ENTITY>&nonce=<base64url>[&exp=<unix_epoch_s>]
```

| Parameter | Required | Validation Rule |
| --- | --- | --- |
| Scheme & Authority | Yes | Must be exactly `aiden://pair` (no userinfo, port, path, or fragment on outer URI); non-`aiden` schemes return `UntrustedPairingScheme` |
| `v` | Yes | Must equal `"amcp1"`; otherwise `UnsupportedPairingVersion` |
| `host` | Yes | Must be a clean `host[:port]` authority (no `@`, `/`, `?`, `#`) accepted either by `EffectivePolicy::is_url_allowed("https://<host>")` (e.g., `*.rbc.com`, `localhost`, `127.0.0.1`) OR a private LAN / corporate overlay IP (`127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `100.64.0.0/10`, `::1`, `fc00::/7`, `fe80::/10`). All public domains/IPs fail closed with `UntrustedPairingHost` |
| `fp` | Yes | `SHA256:<base64url-no-pad>` decoding to exactly 32 bytes |
| `entity` | Yes | Registered institutional entity in `policy.ring_fence.entities` (normalized uppercase) |
| `nonce` | Yes | Base64url-no-pad random token decoding to at least 16 bytes (generator mints 32 bytes / 256 bits) |
| `exp` | No | Optional unsigned 64-bit Unix epoch expiration timestamp |

Total URI length is capped at `1024` bytes. Unknown or duplicate query parameters are rejected fail-closed.

---

## 6. iOS / Pairling Enterprise Bridge Blueprint

`amcp/v1` is intentionally decoupled from transport framing so RBC's future iOS companion application and **Pairling** enterprise daemon stack can adopt it without altering desktop security semantics:

### 6.1 Transport & Endpoint Binding

| Layer | Desktop Side (Aiden Studio) | Mobile Side (iOS / Pairling Enterprise Adapter) |
| --- | --- | --- |
| **Discovery & Onboarding** | Renders `aiden://pair?v=amcp1&...` QR code via `aiden-amcp::PairingUri` | Native iOS camera / App Clip scans `aiden://pair`, validates scheme & corporate host allowlist, pins workstation `fp` |
| **Transport Carrier** | Corporate LAN TLS/QUIC or RBC internal relay (`wss://aiden-relay.rbc.com`) | Pairling transport adapter (LAN direct / corporate tailnet / RBC E2EE relay) carrying length-prefixed JSON `SignedEnvelope` frames |
| **Key Storage** | Workstation Ed25519 key in macOS Keychain / Windows DPAPI | Device Ed25519 signing key in Apple Keychain (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`) gated by `LAContext` Face ID / Touch ID for `GateApprovalSigned` & `KillSwitchCommand` |
| **UI Surface** | Native Aiden Studio window (Code / Workbench / Desk / Governance) | Native SwiftUI + Liquid Glass iOS views strictly filtered by `DeviceIdentity.persona_mask` (zero terminal PTY exposure for Workbench/Desk/Governance personas) |
| **Audit Sink** | Phase 4 Regulatory Flight Recorder (`aiden-flight-recorder`) | Every signed gate decision and kill-switch receipt is archived with its Ed25519 signature and `contract_sha256` inside the tamper-evident dossier |

### 6.2 Onboarding & Biometric Gate Approval Flow

```mermaid
sequenceDiagram
    participant WS as Aiden Studio Workstation (CA-TOR)
    participant Relay as RBC Internal Relay (wss://aiden-relay.rbc.com)
    participant Mobile as iOS / Pairling Companion (Face ID)

    WS->>Mobile: QR Code: aiden://pair?v=amcp1&host=ws-tor.rbc.com:9443&fp=SHA256:...&entity=CA-TOR&nonce=...
    Mobile->>WS: SignedEnvelope(seq=1, Hello) via LAN or Relay
    WS->>Mobile: SignedEnvelope(seq=1, AuthChallenge{nonce_b64, expires_epoch_s})
    Mobile->>WS: SignedEnvelope(seq=2, AuthProof{device_id, nonce_b64, challenge_sig_b64})
    WS->>Mobile: SignedEnvelope(seq=2, DlpPolicySync{entity=CA-TOR, enforce_clipboard_dlp=true, mdm_locked_keys})
    WS->>Mobile: SignedEnvelope(seq=3, GateApprovalRequest{intent_id, gate_id, contract_sha256, author_email, summary_business})
    Note over Mobile: Reviewer confirms business summary & unlocks Ed25519 key via Face ID
    Mobile->>WS: SignedEnvelope(seq=3, GateApprovalSigned{intent_id, gate_id, contract_sha256, approver_email, approved=true})
    Note over WS: AmcpSessionGuard verifies Ed25519, seq>2, CA-TOR==CA-TOR, contract_sha256 match, approver != author
    WS->>Mobile: SignedEnvelope(seq=4, PersonaSync{attention_gates=0, validity="valid"})
```

### 6.3 Cross-Entity Ring-Fence Rejection Flow

```mermaid
sequenceDiagram
    participant Mobile as iOS Desk Companion (UK-LDN)
    participant Guard as AmcpSessionGuard (EU-FRA Workstation)

    Mobile->>Guard: SignedEnvelope(seq=4, source_entity="UK-LDN", target_entity="EU-FRA", VoiceWishPush{zero_data=false})
    Note over Guard: Ed25519 OK -> seq 4 > 3 OK -> EffectivePolicy::is_clipboard_transfer_allowed("UK-LDN","EU-FRA") = DENIED
    Guard-->>Mobile: Reject: AmcpError::RingFenceDenied (last_seq remains 3)
    Mobile->>Guard: SignedEnvelope(seq=5, source_entity="ZERO-DATA-BLUEPRINT", target_entity="EU-FRA", VoiceWishPush{zero_data=true})
    Note over Guard: Ed25519 OK -> seq 5 > 3 OK -> ZERO-DATA-BLUEPRINT -> EU-FRA = ALLOWED
    Guard-->>Mobile: Accepted (last_seq advances to 5)
```

---

## 7. Verification & Diagnostics

Run the zero-mock cryptographic unit test suite:

```bash
export PATH="$(dirname "$(rustup which rustc)"):$PATH"
cargo test -p aiden-amcp
```

Run the live CLI self-test or mint an ephemeral diagnostic pairing URI:

```bash
# Execute live Ed25519 + replay + DLP + self-approval + pairing URI self-test
aiden amcp verify-selftest
aiden amcp --json verify-selftest

# Generate a live ephemeral Ed25519 pairing URI validated against active 3-tier MDM policy
aiden amcp pair-uri --host workstation-tor.rbc.com:9443 --entity CA-TOR
aiden amcp --json pair-uri --host 10.42.8.15:9443 --entity UK-LDN
```
