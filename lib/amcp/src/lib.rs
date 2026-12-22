//! Locked Aiden Mobile Companion Protocol (`amcp/v1`) for sovereign RBC
//! workstation-to-mobile integration and future iOS / Pairling enterprise
//! companion bridges.
//!
//! # Security Invariants
//! 1. **Strict Ed25519 Signatures:** Every [`SignedEnvelope`] signs
//!    `{protocol}|{seq}|{sender_device_id}|{source_entity}|{target_entity}|{sha256(canonical_json(payload))}`
//!    and verifies with strict curve checks (`verify_strict`).
//! 2. **Monotonic Replay Protection:** [`AmcpSessionGuard`] enforces strictly
//!    increasing sequence numbers (`seq > last_seq`) and commits state strictly
//!    after all checks succeed.
//! 3. **Legal-Entity Ring-Fence DLP:** Every cross-entity frame is evaluated
//!    fail-closed against
//!    [`aiden_policy::EffectivePolicy::is_clipboard_transfer_allowed`].
//! 4. **Formal Second-Reviewer Governance:**
//!    [`AmcpPayload::GateApprovalSigned`] rejects self-approval
//!    (`approver_email == author_email`), contract digest tampering, and
//!    unregistered gates fail-closed.
//! 5. **Sovereign Pairing URIs:** [`PairingUri`] enforces the `aiden://pair`
//!    scheme, `v=amcp1`, and RBC allowlist / private LAN host validation via
//!    [`aiden_policy::EffectivePolicy`].

pub mod crypto;
pub mod pairing;
pub mod wire;

use aiden_policy::EffectivePolicy;
pub use crypto::{
	AmcpKeypair, AmcpSessionGuard, PendingGate, canonical_json, canonical_signing_bytes,
	fingerprint_of_public_key, payload_sha256_hex, verify_challenge_proof,
	verify_envelope_signature, verifying_key_from_b64,
};
pub use pairing::{
	MAX_PAIRING_URI_LEN, PAIRING_NONCE_BYTES, PAIRING_URI_SCHEME, PAIRING_URI_VERSION, PairingUri,
	generate_pairing_nonce, is_amcp_pair_uri,
};
use serde::{Deserialize, Serialize};
pub use wire::{
	AmcpPayload, DeviceIdentity, PERSONA_BIT_CODE, PERSONA_BIT_DESK,
	PERSONA_BIT_GOVERNANCE_OBSERVER, PERSONA_BIT_WORKBENCH, PROTOCOL_VERSION, PersonaMask,
	SignedEnvelope, ZERO_DATA_ENTITY,
};

/// Fail-closed error taxonomy for `amcp/v1` wire, cryptographic, replay, DLP,
/// governance, and pairing checks.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AmcpError {
	/// Ed25519 signature failed strict cryptographic verification or was
	/// malformed.
	#[error("invalid Ed25519 signature")]
	InvalidSignature,
	/// Envelope sequence number did not strictly advance beyond the session
	/// watermark.
	#[error("replay attack detected: envelope seq {seq} <= last verified seq {last_seq}")]
	ReplayDetected {
		/// Received envelope sequence number.
		seq:      u64,
		/// Highest previously accepted sequence number.
		last_seq: u64,
	},
	/// Legal-entity ring-fence DLP blocked a cross-entity mobile frame.
	#[error("legal-entity ring-fence denied {source_entity} -> {target_entity}: {reason}")]
	RingFenceDenied {
		/// Source legal entity declared by the frame.
		source_entity: String,
		/// Target legal entity declared by the frame.
		target_entity: String,
		/// Policy audit reason.
		reason:        String,
		/// Whether the DLP rule is locked by Tier-1 MDM policy.
		locked_by_mdm: bool,
	},
	/// Formal second-reviewer invariant rejected an author attempting
	/// self-approval.
	#[error("self-approval blocked on intent '{intent_id}' gate '{gate_id}' for '{email}'")]
	SelfApprovalBlocked {
		/// Target intent identifier.
		intent_id: String,
		/// Target gate identifier.
		gate_id:   String,
		/// Email matching both author and approver.
		email:     String,
	},
	/// A signed gate decision referenced a gate not registered on this session
	/// guard.
	#[error("unregistered gate approval for intent '{intent_id}' gate '{gate_id}'")]
	UnknownGateRequest {
		/// Target intent identifier.
		intent_id: String,
		/// Target gate identifier.
		gate_id:   String,
	},
	/// A signed gate decision carried a different contract SHA-256 than
	/// requested.
	#[error(
		"contract SHA-256 mismatch on intent '{intent_id}' gate '{gate_id}': expected {expected}, \
		 got {actual}"
	)]
	ContractDigestMismatch {
		/// Target intent identifier.
		intent_id: String,
		/// Target gate identifier.
		gate_id:   String,
		/// Expected locked contract SHA-256.
		expected:  String,
		/// Received contract SHA-256.
		actual:    String,
	},
	/// Envelope or handshake declared an unsupported protocol identifier.
	#[error("unsupported AMCP protocol '{actual}' (expected '{expected}')")]
	UnsupportedProtocol {
		/// Locked protocol version expected by this build.
		expected: String,
		/// Protocol identifier supplied by the peer.
		actual:   String,
	},
	/// Envelope sender device identifier did not match the pinned session peer.
	#[error("device identity mismatch: expected '{expected}', got '{actual}'")]
	DeviceMismatch {
		/// Pinned peer device identifier.
		expected: String,
		/// Sender device identifier carried in the envelope.
		actual:   String,
	},
	/// Public or private Ed25519 key material could not be decoded or validated.
	#[error("invalid Ed25519 key: {0}")]
	InvalidKey(String),
	/// Envelope header field contained forbidden delimiters or control
	/// characters.
	#[error("invalid envelope header field '{field}': {reason}")]
	InvalidHeaderField {
		/// Header field name.
		field:  &'static str,
		/// Validation failure detail.
		reason: String,
	},
	/// Payload failed structural or semantic invariant checks.
	#[error("invalid AMCP payload: {0}")]
	InvalidPayload(String),
	/// Pairing URI used a scheme other than `aiden://`.
	#[error("untrusted pairing URI scheme '{scheme}' (expected 'aiden')")]
	UntrustedPairingScheme {
		/// Rejected URI scheme.
		scheme: String,
	},
	/// Pairing URI declared an unsupported `v=` version tag.
	#[error("unsupported pairing URI version '{version}' (expected '{PAIRING_URI_VERSION}')")]
	UnsupportedPairingVersion {
		/// Rejected version tag.
		version: String,
	},
	/// Pairing URI targeted a host outside the RBC allowlist and private LAN
	/// ranges.
	#[error("untrusted pairing host '{host}': {reason}")]
	UntrustedPairingHost {
		/// Rejected host authority.
		host:   String,
		/// Policy or validation explanation.
		reason: String,
	},
	/// Pairing URI failed structural syntax or parameter validation.
	#[error("invalid pairing URI: {0}")]
	InvalidPairingUri(String),
	/// Operating system cryptographic randomness source returned an error.
	#[error("cryptographic entropy failure: {0}")]
	EntropyFailure(String),
	/// Canonical JSON serialization failed.
	#[error("canonical JSON serialization error: {0}")]
	Serialization(String),
}

/// Result of a single live cryptographic or policy check in [`SelftestReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelftestCheck {
	/// Machine-readable check identifier.
	pub name:   String,
	/// `true` when the invariant behaved as required.
	pub passed: bool,
	/// Human-readable verification evidence.
	pub detail: String,
}

/// Complete live diagnostics report produced by [`run_selftest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelftestReport {
	/// Locked wire protocol version verified.
	pub protocol:    String,
	/// Ephemeral Ed25519 public key fingerprint generated during this run.
	pub fingerprint: String,
	/// Whether every zero-mock security invariant check passed.
	pub all_passed:  bool,
	/// Individual verification checks executed with live keys and envelopes.
	pub checks:      Vec<SelftestCheck>,
}

/// Executes a live zero-mock Ed25519, replay-protection, ring-fence DLP,
/// second-reviewer self-approval, and sovereign pairing URI self-test against
/// `policy`.
pub fn run_selftest(policy: &EffectivePolicy) -> Result<SelftestReport, AmcpError> {
	let mobile_key = AmcpKeypair::generate()?;
	let workstation_key = AmcpKeypair::generate()?;
	let device_id = "ios-companion-selftest";
	let mut guard = AmcpSessionGuard::new(mobile_key.verifying_key(), policy.clone())
		.with_expected_device_id(device_id);

	let mut checks = Vec::new();

	// 1. Live Ed25519 sign + verify across GateApprovalSigned, VoiceWishPush,
	//    KillSwitchCommand.
	let contract_sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
	guard.register_gate_request("INT-401", "GATE-ARCH-01", contract_sha, "author@rbc.com");
	let gate_env = mobile_key.sign_envelope(
		1,
		device_id,
		"CA-TOR",
		"CA-TOR",
		AmcpPayload::GateApprovalSigned {
			intent_id:       String::from("INT-401"),
			gate_id:         String::from("GATE-ARCH-01"),
			contract_sha256: String::from(contract_sha),
			approver_email:  String::from("reviewer@rbc.com"),
			approved:        true,
			note:            Some(String::from("Independent risk review approved")),
		},
	)?;
	guard.verify(&gate_env)?;

	let wish_env = mobile_key.sign_envelope(
		2,
		device_id,
		ZERO_DATA_ENTITY,
		"EU-FRA",
		AmcpPayload::VoiceWishPush {
			signal_ref: String::from("SIG-DESK-09"),
			entity:     String::from(ZERO_DATA_ENTITY),
			transcript: String::from("Prepare zero-data latency blueprint for Frankfurt desk"),
			zero_data:  true,
		},
	)?;
	guard.verify(&wish_env)?;

	let kill_env = mobile_key.sign_envelope(
		3,
		device_id,
		"CA-TOR",
		"CA-TOR",
		AmcpPayload::KillSwitchCommand {
			signal_id: String::from("ALGO-FX-12"),
			halt:      true,
			reason:    String::from("Desk volatility breach kill-switch test"),
		},
	)?;
	guard.verify(&kill_env)?;

	checks.push(SelftestCheck {
		name:   String::from("ed25519_roundtrip"),
		passed: guard.last_seq() == 3,
		detail: String::from(
			"Ed25519 strict sign+verify succeeded across GateApprovalSigned, VoiceWishPush \
			 (ZERO-DATA-BLUEPRINT->EU-FRA), and KillSwitchCommand",
		),
	});

	// 2. Tampered payload rejected fail-closed.
	let mut tampered = kill_env.clone();
	tampered.seq = 4;
	let tamper_rejected = matches!(guard.verify(&tampered), Err(AmcpError::InvalidSignature));
	checks.push(SelftestCheck {
		name:   String::from("tamper_rejection"),
		passed: tamper_rejected,
		detail: String::from("Mutated envelope rejected with AmcpError::InvalidSignature"),
	});

	// 3. Replay attack rejected fail-closed.
	let replay_rejected =
		matches!(guard.verify(&kill_env), Err(AmcpError::ReplayDetected { seq: 3, last_seq: 3 }));
	checks.push(SelftestCheck {
		name:   String::from("replay_protection"),
		passed: replay_rejected,
		detail: String::from("Replayed seq=3 rejected with AmcpError::ReplayDetected"),
	});

	// 4. Cross-entity UK-LDN -> EU-FRA rejected fail-closed by Legal-Entity
	//    Ring-Fence DLP.
	let cross_entity =
		mobile_key.sign_envelope(4, device_id, "UK-LDN", "EU-FRA", AmcpPayload::VoiceWishPush {
			signal_ref: String::from("SIG-LDN-77"),
			entity:     String::from("UK-LDN"),
			transcript: String::from("Cross-border transfer attempt"),
			zero_data:  false,
		})?;
	let dlp_rejected = matches!(guard.verify(&cross_entity), Err(AmcpError::RingFenceDenied { .. }));
	checks.push(SelftestCheck {
		name:   String::from("ring_fence_dlp"),
		passed: dlp_rejected,
		detail: String::from(
			"UK-LDN -> EU-FRA frame blocked with AmcpError::RingFenceDenied while \
			 ZERO-DATA-BLUEPRINT -> EU-FRA passed",
		),
	});

	// 5. Formal second-reviewer self-approval blocked fail-closed.
	guard.register_gate_request("INT-402", "GATE-RISK-02", contract_sha, "same.user@rbc.com");
	let self_approve = mobile_key.sign_envelope(
		5,
		device_id,
		"CA-TOR",
		"CA-TOR",
		AmcpPayload::GateApprovalSigned {
			intent_id:       String::from("INT-402"),
			gate_id:         String::from("GATE-RISK-02"),
			contract_sha256: String::from(contract_sha),
			approver_email:  String::from("SAME.USER@rbc.com"),
			approved:        true,
			note:            None,
		},
	)?;
	let self_approval_blocked =
		matches!(guard.verify(&self_approve), Err(AmcpError::SelfApprovalBlocked { .. }));
	checks.push(SelftestCheck {
		name:   String::from("second_reviewer_self_approval_ban"),
		passed: self_approval_blocked,
		detail: String::from("Author self-approval blocked with AmcpError::SelfApprovalBlocked"),
	});

	// 6. Sovereign pairing URI round-trip & untrusted scheme/host rejection.
	let nonce = generate_pairing_nonce()?;
	let uri = PairingUri::new(
		"workstation-tor.rbc.com:9443",
		workstation_key.fingerprint(),
		&policy.ring_fence.default_entity,
		nonce,
		Some(1_900_000_000),
	);
	let encoded = uri.encode(policy)?;
	let decoded = PairingUri::parse(&encoded, policy)?;
	let bad_scheme_rejected = matches!(
		PairingUri::parse(&encoded.replacen("aiden://", "https://", 1), policy),
		Err(AmcpError::UntrustedPairingScheme { .. })
	);
	let bad_host_rejected = matches!(
		PairingUri::parse(
			&format!(
				"aiden://pair?v=amcp1&host=evil.example.com:9443&fp={}&entity=CA-TOR&nonce={}",
				workstation_key.fingerprint(),
				uri.nonce
			),
			policy
		),
		Err(AmcpError::UntrustedPairingHost { .. })
	);
	checks.push(SelftestCheck {
		name:   String::from("sovereign_pairing_uri"),
		passed: decoded == uri && bad_scheme_rejected && bad_host_rejected,
		detail: String::from(
			"aiden://pair?v=amcp1 round-trip succeeded; non-aiden scheme and non-RBC host rejected",
		),
	});

	let all_passed = checks.iter().all(|c| c.passed);
	Ok(SelftestReport {
		protocol: PROTOCOL_VERSION.to_owned(),
		fingerprint: mobile_key.fingerprint(),
		all_passed,
		checks,
	})
}

#[cfg(test)]
mod tests {
	use aiden_policy::{EffectivePolicy, PersonaMode};

	use super::*;

	#[test]
	fn ed25519_sign_and_verify_roundtrip_across_core_mobile_payloads() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("generate Ed25519 keypair");
		let device_id = "iphone-16-pro-tor-01";
		let mut guard = AmcpSessionGuard::from_public_key_b64(&keypair.public_key_b64(), policy)
			.expect("decode peer public key")
			.with_expected_device_id(device_id);

		let contract_sha = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";
		let gate_req = AmcpPayload::GateApprovalRequest {
			intent_id:        String::from("INT-2026-014"),
			gate_id:          String::from("GATE-SEC-01"),
			contract_sha256:  String::from(contract_sha),
			author_email:     String::from("alice.engineer@rbc.com"),
			summary_business: String::from("Enable deterministic FX circuit breaker limit."),
		};
		guard
			.register_gate_payload(&gate_req)
			.expect("register gate request");

		// 1. GateApprovalSigned
		let approval = keypair
			.sign_envelope(1, device_id, "CA-TOR", "CA-TOR", AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-2026-014"),
				gate_id:         String::from("GATE-SEC-01"),
				contract_sha256: String::from(contract_sha),
				approver_email:  String::from("bob.risk@rbc.com"),
				approved:        true,
				note:            Some(String::from("Approved with TS-1 latency proof")),
			})
			.expect("sign GateApprovalSigned");
		guard.verify(&approval).expect("verify GateApprovalSigned");
		assert_eq!(guard.last_seq(), 1);

		// 2. VoiceWishPush
		let wish = keypair
			.sign_envelope(2, device_id, "CA-TOR", "CA-TOR", AmcpPayload::VoiceWishPush {
				signal_ref: String::from("SIG-DESK-42"),
				entity:     String::from("CA-TOR"),
				transcript: String::from("Show spread compression alert for CAD rates desk"),
				zero_data:  false,
			})
			.expect("sign VoiceWishPush");
		guard.verify(&wish).expect("verify VoiceWishPush");
		assert_eq!(guard.last_seq(), 2);

		// 3. KillSwitchCommand
		let kill = keypair
			.sign_envelope(3, device_id, "CA-TOR", "CA-TOR", AmcpPayload::KillSwitchCommand {
				signal_id: String::from("DESK-EXEC-07"),
				halt:      true,
				reason:    String::from("Manual trader halt after liquidity gap"),
			})
			.expect("sign KillSwitchCommand");
		guard.verify(&kill).expect("verify KillSwitchCommand");
		assert_eq!(guard.last_seq(), 3);

		// 4. AuthProof challenge verification round-trip
		let nonce = generate_pairing_nonce().expect("nonce");
		let challenge_sig = keypair
			.sign_challenge(device_id, &nonce)
			.expect("sign auth challenge");
		let auth_proof = keypair
			.sign_envelope(4, device_id, "CA-TOR", "CA-TOR", AmcpPayload::AuthProof {
				device_id:         String::from(device_id),
				nonce_b64:         nonce,
				challenge_sig_b64: challenge_sig,
			})
			.expect("sign AuthProof");
		guard.verify(&auth_proof).expect("verify AuthProof");
		assert_eq!(guard.last_seq(), 4);
	}

	#[test]
	fn tampered_payload_or_signature_fails_closed() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let mut guard = AmcpSessionGuard::new(keypair.verifying_key(), policy);

		let valid = keypair
			.sign_envelope(1, "ios-device-01", "CA-TOR", "CA-TOR", AmcpPayload::KillSwitchCommand {
				signal_id: String::from("SIG-01"),
				halt:      true,
				reason:    String::from("Emergency stop"),
			})
			.expect("sign envelope");

		// Tamper with payload field after signing.
		let mut tampered_payload = valid.clone();
		tampered_payload.payload = AmcpPayload::KillSwitchCommand {
			signal_id: String::from("SIG-01"),
			halt:      false,
			reason:    String::from("Emergency stop"),
		};
		assert_eq!(guard.verify(&tampered_payload), Err(AmcpError::InvalidSignature));
		assert_eq!(guard.last_seq(), 0, "failed frame must not advance sequence");

		// Tamper with signature bytes.
		let mut tampered_sig = valid.clone();
		let mut sig_chars: Vec<char> = tampered_sig.signature_b64.chars().collect();
		sig_chars[0] = if sig_chars[0] == 'A' { 'B' } else { 'A' };
		tampered_sig.signature_b64 = sig_chars.into_iter().collect();
		assert_eq!(guard.verify(&tampered_sig), Err(AmcpError::InvalidSignature));
		assert_eq!(guard.last_seq(), 0);

		// Different signer key must fail closed.
		let rogue_key = AmcpKeypair::generate().expect("rogue keypair");
		let rogue_env = rogue_key
			.sign_envelope(1, "ios-device-01", "CA-TOR", "CA-TOR", AmcpPayload::Heartbeat {
				seq:               1,
				timestamp_epoch_s: 1_760_000_000,
			})
			.expect("sign rogue");
		assert_eq!(guard.verify(&rogue_env), Err(AmcpError::InvalidSignature));

		// Original untampered frame still succeeds because watermark did not
		// move.
		guard.verify(&valid).expect("untampered frame succeeds");
		assert_eq!(guard.last_seq(), 1);
	}

	#[test]
	fn replay_attack_fails_closed() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let mut guard = AmcpSessionGuard::new(keypair.verifying_key(), policy);

		let frame_1 = keypair
			.sign_envelope(1, "ios-device-02", "CA-TOR", "CA-TOR", AmcpPayload::Heartbeat {
				seq:               1,
				timestamp_epoch_s: 1_760_000_001,
			})
			.expect("sign frame 1");
		let frame_5 = keypair
			.sign_envelope(5, "ios-device-02", "CA-TOR", "CA-TOR", AmcpPayload::Heartbeat {
				seq:               5,
				timestamp_epoch_s: 1_760_000_005,
			})
			.expect("sign frame 5");
		let frame_3 = keypair
			.sign_envelope(3, "ios-device-02", "CA-TOR", "CA-TOR", AmcpPayload::Heartbeat {
				seq:               3,
				timestamp_epoch_s: 1_760_000_003,
			})
			.expect("sign frame 3");

		guard.verify(&frame_1).expect("accept seq 1");
		// Exact duplicate replay (seq == last_seq).
		assert_eq!(guard.verify(&frame_1), Err(AmcpError::ReplayDetected { seq: 1, last_seq: 1 }));

		// Monotonic jump succeeds.
		guard.verify(&frame_5).expect("accept seq 5");
		assert_eq!(guard.last_seq(), 5);

		// Out-of-order older seq fails closed (seq < last_seq).
		assert_eq!(guard.verify(&frame_3), Err(AmcpError::ReplayDetected { seq: 3, last_seq: 5 }));
		assert_eq!(guard.last_seq(), 5);
	}

	#[test]
	fn cross_entity_ring_fence_blocks_uk_ldn_to_eu_fra_and_allows_zero_data_blueprint() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let mut guard = AmcpSessionGuard::new(keypair.verifying_key(), policy);

		// UK-LDN -> EU-FRA must fail closed.
		let cross = keypair
			.sign_envelope(1, "ios-desk-ldn", "UK-LDN", "EU-FRA", AmcpPayload::VoiceWishPush {
				signal_ref: String::from("SIG-LDN-01"),
				entity:     String::from("UK-LDN"),
				transcript: String::from("Copy client book pricing to Frankfurt"),
				zero_data:  false,
			})
			.expect("sign cross-entity frame");
		assert!(matches!(
			guard.verify(&cross),
			Err(AmcpError::RingFenceDenied {
				ref source_entity,
				ref target_entity,
				..
			}) if source_entity == "UK-LDN" && target_entity == "EU-FRA"
		));
		assert_eq!(guard.last_seq(), 0);

		// Smuggling non-zero-data UK-LDN payload inside ZERO-DATA-BLUEPRINT
		// envelope also fails.
		let smuggled = keypair
			.sign_envelope(1, "ios-desk-ldn", ZERO_DATA_ENTITY, "EU-FRA", AmcpPayload::VoiceWishPush {
				signal_ref: String::from("SIG-LDN-02"),
				entity:     String::from("UK-LDN"),
				transcript: String::from("Smuggled client payload"),
				zero_data:  false,
			})
			.expect("sign smuggled frame");
		assert!(matches!(guard.verify(&smuggled), Err(AmcpError::RingFenceDenied { .. })));

		// Authentic ZERO-DATA-BLUEPRINT -> EU-FRA passes.
		let blueprint = keypair
			.sign_envelope(2, "ios-desk-ldn", ZERO_DATA_ENTITY, "EU-FRA", AmcpPayload::VoiceWishPush {
				signal_ref: String::from("SIG-BP-01"),
				entity:     String::from(ZERO_DATA_ENTITY),
				transcript: String::from("Clone sanitized pricing formula blueprint to EU-FRA"),
				zero_data:  true,
			})
			.expect("sign zero-data blueprint frame");
		guard
			.verify(&blueprint)
			.expect("ZERO-DATA-BLUEPRINT -> EU-FRA must succeed");
		assert_eq!(guard.last_seq(), 2);
	}

	#[test]
	fn second_reviewer_self_approval_and_digest_tampering_fail_closed() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let mut guard = AmcpSessionGuard::new(keypair.verifying_key(), policy);

		let contract_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
		guard.register_gate_request("INT-900", "GATE-PROD-01", contract_sha, "author.dev@rbc.com");

		// Same author attempting self-approval (case-insensitive) fails closed.
		let self_signed = keypair
			.sign_envelope(1, "ios-author", "CA-TOR", "CA-TOR", AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-900"),
				gate_id:         String::from("GATE-PROD-01"),
				contract_sha256: String::from(contract_sha),
				approver_email:  String::from("AUTHOR.DEV@rbc.com"),
				approved:        true,
				note:            None,
			})
			.expect("sign self approval");
		assert!(matches!(guard.verify(&self_signed), Err(AmcpError::SelfApprovalBlocked { .. })));
		assert_eq!(guard.last_seq(), 0);

		// Independent reviewer signing wrong contract digest fails closed.
		let wrong_digest = keypair
			.sign_envelope(2, "ios-reviewer", "CA-TOR", "CA-TOR", AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-900"),
				gate_id:         String::from("GATE-PROD-01"),
				contract_sha256: String::from(
					"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
				),
				approver_email:  String::from("independent.md@rbc.com"),
				approved:        true,
				note:            None,
			})
			.expect("sign wrong digest");
		assert!(matches!(guard.verify(&wrong_digest), Err(AmcpError::ContractDigestMismatch { .. })));

		// Unregistered gate fails closed.
		let unknown_gate = keypair
			.sign_envelope(3, "ios-reviewer", "CA-TOR", "CA-TOR", AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-UNKNOWN"),
				gate_id:         String::from("GATE-999"),
				contract_sha256: String::from(contract_sha),
				approver_email:  String::from("independent.md@rbc.com"),
				approved:        true,
				note:            None,
			})
			.expect("sign unknown gate");
		assert!(matches!(guard.verify(&unknown_gate), Err(AmcpError::UnknownGateRequest { .. })));

		// Independent reviewer with matching digest succeeds.
		let legit = keypair
			.sign_envelope(4, "ios-reviewer", "CA-TOR", "CA-TOR", AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-900"),
				gate_id:         String::from("GATE-PROD-01"),
				contract_sha256: String::from(contract_sha),
				approver_email:  String::from("independent.md@rbc.com"),
				approved:        true,
				note:            Some(String::from("Reviewed and approved")),
			})
			.expect("sign independent approval");
		guard
			.verify(&legit)
			.expect("independent second-reviewer approval succeeds");
		assert_eq!(guard.last_seq(), 4);
	}

	#[test]
	fn pairing_uri_roundtrip_and_untrusted_scheme_or_host_rejection() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let nonce = generate_pairing_nonce().expect("nonce");

		// Valid RBC corporate host round-trip.
		let rbc_uri = PairingUri::new(
			"workstation-tor-01.rbc.com:9443",
			keypair.fingerprint(),
			"CA-TOR",
			nonce.clone(),
			Some(1_900_000_000),
		);
		let encoded = rbc_uri.encode(&policy).expect("encode RBC pairing URI");
		assert!(is_amcp_pair_uri(&encoded));
		assert!(encoded.starts_with("aiden://pair?v=amcp1&"));
		let parsed = PairingUri::parse(&encoded, &policy).expect("parse RBC pairing URI");
		assert_eq!(parsed, rbc_uri);

		// Valid private RFC 1918 LAN IP host round-trip.
		let lan_uri =
			PairingUri::new("10.42.8.15:9443", keypair.fingerprint(), "UK-LDN", nonce.clone(), None);
		let encoded_lan = lan_uri.encode(&policy).expect("encode LAN pairing URI");
		assert_eq!(PairingUri::parse(&encoded_lan, &policy).expect("parse LAN pairing URI"), lan_uri);

		// Reject non-aiden:// schemes fail-closed.
		let https_scheme = encoded.replacen("aiden://", "https://", 1);
		assert_eq!(
			PairingUri::parse(&https_scheme, &policy),
			Err(AmcpError::UntrustedPairingScheme { scheme: String::from("https") })
		);

		// Reject untrusted public domain and public IP fail-closed.
		let untrusted_domain = format!(
			"aiden://pair?v=amcp1&host=rogue.example.com:9443&fp={}&entity=CA-TOR&nonce={nonce}",
			keypair.fingerprint()
		);
		assert!(matches!(
			PairingUri::parse(&untrusted_domain, &policy),
			Err(AmcpError::UntrustedPairingHost { .. })
		));

		let untrusted_public_ip = format!(
			"aiden://pair?v=amcp1&host=203.0.113.42:9443&fp={}&entity=CA-TOR&nonce={nonce}",
			keypair.fingerprint()
		);
		assert!(matches!(
			PairingUri::parse(&untrusted_public_ip, &policy),
			Err(AmcpError::UntrustedPairingHost { .. })
		));

		// Reject spoofing via userinfo (`rbc.com@evil.example.com`).
		let spoofed_host = format!(
			"aiden://pair?v=amcp1&host=workstation.rbc.com@evil.example.com&fp={}&entity=CA-TOR&\
			 nonce={nonce}",
			keypair.fingerprint()
		);
		assert!(matches!(
			PairingUri::parse(&spoofed_host, &policy),
			Err(AmcpError::UntrustedPairingHost { .. })
		));
	}

	#[test]
	fn persona_mask_bit_conversions_and_canonical_json_determinism() {
		let mask = PersonaMask {
			code:                true,
			workbench:           false,
			desk:                true,
			governance_observer: true,
		};
		assert_eq!(PersonaMask::from_bits(mask.bits()), mask);
		assert!(mask.permits(PersonaMode::Code));
		assert!(!mask.permits(PersonaMode::Workbench));
		assert!(mask.permits(PersonaMode::Desk));
		assert!(mask.permits(PersonaMode::Governance));

		let payload = AmcpPayload::PersonaSync {
			persona:         PersonaMode::Governance,
			active_intent:   Some(String::from("INT-01")),
			phase:           String::from("Construction"),
			validity:        String::from("valid"),
			attention_gates: 2,
			attention_units: 3,
		};
		let cjson = canonical_json(&payload).expect("canonical json");
		// Keys must be lexicographically ordered regardless of struct field
		// order.
		assert_eq!(
			cjson,
			r#"{"active_intent":"INT-01","attention_gates":2,"attention_units":3,"persona":"governance","phase":"Construction","type":"persona_sync","validity":"valid"}"#
		);

		let report = run_selftest(&EffectivePolicy::default()).expect("run selftest");
		assert!(report.all_passed, "all live selftest checks must pass: {report:?}");
		assert_eq!(report.checks.len(), 6);
	}

	#[test]
	fn all_ten_payload_variants_and_device_identity_roundtrip_json_and_envelope_verify() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let device_id = "ios-pairling-bridge-01";
		let identity = DeviceIdentity {
			device_id:      String::from(device_id),
			public_key_b64: keypair.public_key_b64(),
			legal_entity:   String::from("CA-TOR"),
			persona_mask:   PersonaMask::all(),
			app_bundle_id:  String::from("ca.rbc.aiden.mobile"),
		};
		let identity_json = serde_json::to_string(&identity).expect("serialize DeviceIdentity");
		let identity_back: DeviceIdentity =
			serde_json::from_str(&identity_json).expect("deserialize DeviceIdentity");
		assert_eq!(identity_back, identity);

		let nonce = generate_pairing_nonce().expect("nonce");
		let challenge_sig = keypair
			.sign_challenge(device_id, &nonce)
			.expect("challenge sig");
		let contract_sha = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

		let mut guard = AmcpSessionGuard::from_public_key_b64(&identity.public_key_b64, policy)
			.expect("guard")
			.with_expected_device_id(device_id);

		let gate_req = AmcpPayload::GateApprovalRequest {
			intent_id:        String::from("INT-ALL-10"),
			gate_id:          String::from("GATE-01"),
			contract_sha256:  String::from(contract_sha),
			author_email:     String::from("dev.one@rbc.com"),
			summary_business: String::from("Approve bond desk spread guardrail update."),
		};
		guard
			.register_gate_payload(&gate_req)
			.expect("register gate request");

		let payloads = vec![
			AmcpPayload::Hello {
				protocol:       PROTOCOL_VERSION.to_owned(),
				workstation_id: String::from("ws-tor-01.rbc.com"),
				entity:         String::from("CA-TOR"),
				capabilities:   vec![
					String::from("ed25519"),
					String::from("ring_fence_dlp"),
					String::from("gate_sign"),
				],
			},
			AmcpPayload::AuthChallenge {
				nonce_b64:       nonce.clone(),
				expires_epoch_s: 1_900_000_120,
			},
			AmcpPayload::AuthProof {
				device_id:         String::from(device_id),
				nonce_b64:         nonce,
				challenge_sig_b64: challenge_sig,
			},
			AmcpPayload::PersonaSync {
				persona:         PersonaMode::Desk,
				active_intent:   Some(String::from("INT-ALL-10")),
				phase:           String::from("Construction"),
				validity:        String::from("valid"),
				attention_gates: 1,
				attention_units: 2,
			},
			gate_req,
			AmcpPayload::GateApprovalSigned {
				intent_id:       String::from("INT-ALL-10"),
				gate_id:         String::from("GATE-01"),
				contract_sha256: String::from(contract_sha),
				approver_email:  String::from("risk.lead@rbc.com"),
				approved:        true,
				note:            Some(String::from("Approved via mobile biometric key")),
			},
			AmcpPayload::VoiceWishPush {
				signal_ref: String::from("SIG-001"),
				entity:     String::from("CA-TOR"),
				transcript: String::from("Pin CAD swap curve monitor to desk panel"),
				zero_data:  false,
			},
			AmcpPayload::KillSwitchCommand {
				signal_id: String::from("SIG-001"),
				halt:      true,
				reason:    String::from("Volatility threshold exceeded"),
			},
			AmcpPayload::DlpPolicySync {
				entity:                String::from("CA-TOR"),
				enforce_clipboard_dlp: true,
				mdm_locked_keys:       vec![
					String::from("network.egress_allow"),
					String::from("ring_fence.enforce_clipboard_dlp"),
				],
			},
			AmcpPayload::Heartbeat { seq: 10, timestamp_epoch_s: 1_900_000_200 },
		];

		for (idx, payload) in payloads.into_iter().enumerate() {
			let seq = (idx + 1) as u64;
			let envelope = keypair
				.sign_envelope(seq, device_id, "CA-TOR", "CA-TOR", payload)
				.expect("sign envelope");
			let wire_json = serde_json::to_string(&envelope).expect("serialize SignedEnvelope");
			let decoded: SignedEnvelope =
				serde_json::from_str(&wire_json).expect("deserialize SignedEnvelope");
			assert_eq!(decoded, envelope);
			guard
				.verify(&decoded)
				.expect("verify round-tripped envelope");
		}
		assert_eq!(guard.last_seq(), 10);
	}

	#[test]
	fn header_delimiter_injection_and_invalid_pairing_edge_cases_fail_closed() {
		let policy = EffectivePolicy::default();
		let keypair = AmcpKeypair::generate().expect("keypair");
		let nonce = generate_pairing_nonce().expect("nonce");

		// Pipe delimiter in header field must fail closed during signing.
		let pipe_err =
			keypair.sign_envelope(1, "device|spoof", "CA-TOR", "CA-TOR", AmcpPayload::Heartbeat {
				seq:               1,
				timestamp_epoch_s: 1_760_000_000,
			});
		assert!(matches!(
			pipe_err,
			Err(AmcpError::InvalidHeaderField { field: "sender_device_id", .. })
		));

		// Duplicate pairing query parameter must fail closed.
		let dup_param = format!(
			"aiden://pair?v=amcp1&v=amcp1&host=localhost:9443&fp={}&entity=CA-TOR&nonce={nonce}",
			keypair.fingerprint()
		);
		assert!(matches!(
			PairingUri::parse(&dup_param, &policy),
			Err(AmcpError::InvalidPairingUri(_))
		));

		// Unsupported pairing version must fail closed.
		let bad_ver = format!(
			"aiden://pair?v=amcp2&host=localhost:9443&fp={}&entity=CA-TOR&nonce={nonce}",
			keypair.fingerprint()
		);
		assert_eq!(
			PairingUri::parse(&bad_ver, &policy),
			Err(AmcpError::UnsupportedPairingVersion { version: String::from("amcp2") })
		);

		// Unregistered legal entity must fail closed.
		let bad_entity = format!(
			"aiden://pair?v=amcp1&host=localhost:9443&fp={}&entity=OFFSHORE-99&nonce={nonce}",
			keypair.fingerprint()
		);
		assert!(matches!(
			PairingUri::parse(&bad_entity, &policy),
			Err(AmcpError::InvalidPairingUri(_))
		));

		// IPv6 loopback and corporate CGNAT/overlay LAN addresses succeed.
		let v6_uri = PairingUri::new("[::1]:9443", keypair.fingerprint(), "US-NYC", &nonce, None);
		let encoded_v6 = v6_uri.encode(&policy).expect("encode IPv6 loopback");
		assert_eq!(PairingUri::parse(&encoded_v6, &policy).expect("parse v6"), v6_uri);

		let overlay_uri =
			PairingUri::new("100.64.12.9:9443", keypair.fingerprint(), "EU-FRA", &nonce, None);
		let encoded_overlay = overlay_uri.encode(&policy).expect("encode overlay");
		assert_eq!(PairingUri::parse(&encoded_overlay, &policy).expect("parse overlay"), overlay_uri);
	}
}
