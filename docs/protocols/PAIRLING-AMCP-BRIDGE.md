# Pairling ↔ Aiden Studio Enterprise Companion Bridge (`amcp/v1`)

## 1. Strict IP Separation Boundary (Blueprint §7.2)

- **Aiden Studio** (`ca.rbc.aidenstudio`) owns and publishes the open internal **`amcp/v1`** wire specification (`lib/amcp`) and the sovereign workstation HTTP/JSON companion endpoint (`aiden web serve --amcp`).
- **Pairling** remains an independent, separately procured iOS 26 / macOS mobile companion product. **Zero source code is shared or cross-imported** between Aiden Studio and Pairling; Pairling integrates solely as a certified `amcp/v1` client over the documented wire contract below.
- Any RBC-approved mobile client (or future internal SwiftUI client) implementing `amcp/v1` receives identical cryptographic, replay, legal-entity DLP, and formal second-reviewer enforcement.

## 2. Live Workstation Endpoints (`aiden web serve --amcp`)

Start the live sovereign listener on loopback or corporate LAN:

```bash
aiden web serve --amcp --listen 127.0.0.1:8377
```

Every endpoint requires authentication via `?token=<256-bit-hex>` or `Authorization: Bearer <token>` and enforces `Origin` validation. When combined with `--view` (Executive Read-Only Observer), `GET /amcp/pair-uri` and `GET /amcp/status` remain readable while every `POST` route fails closed with HTTP `403` (`read_only_observer`).

| Method & Path | Purpose | Security & Fail-Closed Guarantees |
| --- | --- | --- |
| `GET /amcp/pair-uri` | Issues live `aiden://pair?v=amcp1&host=...&fp=SHA256:...&entity=CA-TOR&nonce=...` | Validated against `aiden_policy::EffectivePolicy` (RBC domains / private RFC 1918 / loopback only). |
| `POST /amcp/pair` | Completes Ed25519 challenge-response pairing (`DeviceIdentity`, `nonce`, `challenge_sig_b64`) | Constant-time nonce check + strict `ed25519_dalek` `verify_strict` over `amcp/v1\|auth_challenge\|{device_id}\|{nonce_b64}`. |
| `POST /amcp/frame` | Accepts a signed `amcp/v1` `SignedEnvelope` (`GateApprovalSigned`, `VoiceWishPush`, `KillSwitchCommand`, etc.) | Enforces strict Ed25519 signature, monotonic `seq > last_seq`, Legal-Entity Ring-Fence DLP (`UK-LDN -> EU-FRA` blocked with `403`), and formal second-reviewer self-approval ban (`approver_email != author_email`). |
| `GET /amcp/status` | Live companion audit ledger | Lists paired devices, sequence watermarks, verified events, and fail-closed rejection count. |

## 3. Canonical Signing Preimage (Rust ↔ Swift CryptoKit Parity)

Every `SignedEnvelope` signs the exact UTF-8 preimage:

```text
{protocol}|{seq}|{sender_device_id}|{source_entity}|{target_entity}|{sha256_hex(canonical_json(payload))}
```

Where `canonical_json(payload)` serializes JSON object keys lexicographically in compact form with zero whitespace.

### Swift / iOS 26 Pairling Adapter Reference

```swift
import CryptoKit
import Foundation

struct AmcpClientAdapter {
    let privateKey: Curve25519.Signing.PrivateKey
    let deviceId: String

    func signChallenge(nonce: String) throws -> String {
        let transcript = "amcp/v1|auth_challenge|\(deviceId)|\(nonce)"
        let sig = try privateKey.signature(for: Data(transcript.utf8))
        return sig.base64EncodedString()
    }

    func signEnvelopePreimage(
        seq: UInt64,
        sourceEntity: String,
        targetEntity: String,
        canonicalPayloadJSON: String
    ) throws -> String {
        let digest = SHA256.hash(data: Data(canonicalPayloadJSON.utf8))
            .map { String(format: "%02x", $0) }
            .joined()
        let preimage = "amcp/v1|\(seq)|\(deviceId)|\(sourceEntity)|\(targetEntity)|\(digest)"
        let sig = try privateKey.signature(for: Data(preimage.utf8))
        return sig.base64EncodedString()
    }
}
```

## 4. Structured Fail-Closed Error Taxonomy

| HTTP Status | `error.code` | Trigger |
| --- | --- | --- |
| `401` | `unauthorized` | Missing or invalid bearer/query token |
| `403` | `read_only_observer` | Any `POST` on `--view` read-only listener |
| `403` | `unpaired_device` | Frame sent by an unregistered `sender_device_id` |
| `403` | `invalid_signature` | Ed25519 `verify_strict` failure or payload tampering |
| `403` | `replay_detected` | `envelope.seq <= last_verified_seq` |
| `403` | `ring_fence_denied` | Cross-entity frame violating Tier-1 MDM Ring-Fence DLP (e.g., `UK-LDN -> EU-FRA` without `ZERO-DATA-BLUEPRINT`) |
| `403` | `self_approval_blocked` | `approver_email == author_email` on `GateApprovalSigned` |
| `403` | `contract_digest_mismatch` | Signed `contract_sha256` does not match locked gate digest |

## 5. Zero-Mock Live Verification Command

Execute all 10 live loopback TCP handshake and adversarial attack checks (real sockets, real Ed25519 keys, zero mocks):

```bash
aiden amcp bridge-demo
aiden amcp bridge-demo --json
```
