//! Ed25519 envelope signing, canonical JSON hashing, replay protection,
//! legal-entity ring-fence DLP, and formal second-reviewer self-approval guard
//! for `amcp/v1`.

use std::{collections::BTreeMap, fmt};

use aiden_policy::{EffectivePolicy, PolicyDecision};
use base64::{
	Engine as _,
	engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::{
	AmcpError,
	wire::{AmcpPayload, PROTOCOL_VERSION, SignedEnvelope, ZERO_DATA_ENTITY},
};

/// Hex-encodes a 32-byte digest into lowercase ASCII characters.
fn hex_lower(bytes: &[u8]) -> String {
	const HEX: &[u8; 16] = b"0123456789abcdef";
	let mut out = String::with_capacity(bytes.len() * 2);
	for &byte in bytes {
		out.push(HEX[usize::from(byte >> 4)] as char);
		out.push(HEX[usize::from(byte & 0x0f)] as char);
	}
	out
}

/// Validates that an envelope header field contains no delimiter or control
/// characters that could create signing-preimage ambiguity.
fn validate_header_field(field: &'static str, value: &str) -> Result<(), AmcpError> {
	if value.is_empty() {
		return Err(AmcpError::InvalidHeaderField {
			field,
			reason: String::from("field must not be empty"),
		});
	}
	if value
		.bytes()
		.any(|b| b == b'|' || b == b'\n' || b == b'\r' || b < 0x20 || b == 0x7f)
	{
		return Err(AmcpError::InvalidHeaderField {
			field,
			reason: String::from("field must not contain '|', newlines, or ASCII control bytes"),
		});
	}
	Ok(())
}

/// Recursively writes a [`serde_json::Value`] in canonical compact JSON form
/// with object keys sorted lexicographically.
fn write_canonical_value(value: &Value, out: &mut String) -> Result<(), AmcpError> {
	match value {
		Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
			let encoded = serde_json::to_string(value)
				.map_err(|err| AmcpError::Serialization(err.to_string()))?;
			out.push_str(&encoded);
		},
		Value::Array(items) => {
			out.push('[');
			for (idx, item) in items.iter().enumerate() {
				if idx > 0 {
					out.push(',');
				}
				write_canonical_value(item, out)?;
			}
			out.push(']');
		},
		Value::Object(map) => {
			// Workspace `serde_json` enables `preserve_order`, so sort explicitly
			// via `BTreeMap` for byte-for-byte cross-runtime determinism.
			let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
			out.push('{');
			for (idx, (key, val)) in sorted.iter().enumerate() {
				if idx > 0 {
					out.push(',');
				}
				let encoded_key = serde_json::to_string(key)
					.map_err(|err| AmcpError::Serialization(err.to_string()))?;
				out.push_str(&encoded_key);
				out.push(':');
				write_canonical_value(val, out)?;
			}
			out.push('}');
		},
	}
	Ok(())
}

/// Serializes an [`AmcpPayload`] into deterministic, key-sorted compact JSON.
pub fn canonical_json(payload: &AmcpPayload) -> Result<String, AmcpError> {
	let value =
		serde_json::to_value(payload).map_err(|err| AmcpError::Serialization(err.to_string()))?;
	let mut out = String::new();
	write_canonical_value(&value, &mut out)?;
	Ok(out)
}

/// Computes the lowercase hex SHA-256 digest of [`canonical_json`] for
/// `payload`.
pub fn payload_sha256_hex(payload: &AmcpPayload) -> Result<String, AmcpError> {
	let canonical = canonical_json(payload)?;
	let digest = Sha256::digest(canonical.as_bytes());
	Ok(hex_lower(&digest))
}

/// Constructs the exact UTF-8 signing preimage for an `amcp/v1` envelope:
///
/// `{protocol}|{seq}|{sender_device_id}|{source_entity}|{target_entity}|{sha256(canonical_json(payload))}`
pub fn canonical_signing_bytes(
	protocol: &str,
	seq: u64,
	sender_device_id: &str,
	source_entity: &str,
	target_entity: &str,
	payload: &AmcpPayload,
) -> Result<Vec<u8>, AmcpError> {
	validate_header_field("protocol", protocol)?;
	validate_header_field("sender_device_id", sender_device_id)?;
	validate_header_field("source_entity", source_entity)?;
	validate_header_field("target_entity", target_entity)?;
	let payload_hash = payload_sha256_hex(payload)?;
	Ok(format!("{protocol}|{seq}|{sender_device_id}|{source_entity}|{target_entity}|{payload_hash}")
		.into_bytes())
}

/// Computes the `SHA256:<base64url-no-pad>` fingerprint of an Ed25519 verifying
/// key.
#[must_use]
pub fn fingerprint_of_public_key(verifying_key: &VerifyingKey) -> String {
	let digest = Sha256::digest(verifying_key.as_bytes());
	format!("SHA256:{}", URL_SAFE_NO_PAD.encode(digest))
}

/// Decodes a standard Base64-encoded 32-byte Ed25519 verifying key.
pub fn verifying_key_from_b64(public_key_b64: &str) -> Result<VerifyingKey, AmcpError> {
	let raw = STANDARD
		.decode(public_key_b64.trim())
		.map_err(|err| AmcpError::InvalidKey(format!("invalid Base64 public key: {err}")))?;
	let bytes: [u8; 32] = raw.try_into().map_err(|v: Vec<u8>| {
		AmcpError::InvalidKey(format!("expected 32-byte Ed25519 public key, got {} bytes", v.len()))
	})?;
	VerifyingKey::from_bytes(&bytes)
		.map_err(|err| AmcpError::InvalidKey(format!("invalid Ed25519 curve point: {err}")))
}

/// Builds the domain-separated signing transcript for `AuthChallenge` /
/// `AuthProof`.
fn auth_challenge_bytes(device_id: &str, nonce_b64: &str) -> Result<Vec<u8>, AmcpError> {
	validate_header_field("device_id", device_id)?;
	validate_header_field("nonce_b64", nonce_b64)?;
	Ok(format!("{PROTOCOL_VERSION}|auth_challenge|{device_id}|{nonce_b64}").into_bytes())
}

/// Verifies an Ed25519 signature over an [`AmcpPayload::AuthProof`] challenge
/// transcript.
pub fn verify_challenge_proof(
	verifying_key: &VerifyingKey,
	device_id: &str,
	nonce_b64: &str,
	challenge_sig_b64: &str,
) -> Result<(), AmcpError> {
	let raw_sig = STANDARD
		.decode(challenge_sig_b64.trim())
		.map_err(|_| AmcpError::InvalidSignature)?;
	let sig_bytes: [u8; 64] = raw_sig
		.try_into()
		.map_err(|_| AmcpError::InvalidSignature)?;
	let signature = Signature::from_bytes(&sig_bytes);
	let transcript = auth_challenge_bytes(device_id, nonce_b64)?;
	verifying_key
		.verify_strict(&transcript, &signature)
		.map_err(|_| AmcpError::InvalidSignature)
}

/// Verifies the Ed25519 signature of a [`SignedEnvelope`] using strict curve
/// checks.
pub fn verify_envelope_signature(
	verifying_key: &VerifyingKey,
	envelope: &SignedEnvelope,
) -> Result<(), AmcpError> {
	let raw_sig = STANDARD
		.decode(envelope.signature_b64.trim())
		.map_err(|_| AmcpError::InvalidSignature)?;
	let sig_bytes: [u8; 64] = raw_sig
		.try_into()
		.map_err(|_| AmcpError::InvalidSignature)?;
	let signature = Signature::from_bytes(&sig_bytes);
	let preimage = canonical_signing_bytes(
		&envelope.protocol,
		envelope.seq,
		&envelope.sender_device_id,
		&envelope.source_entity,
		&envelope.target_entity,
		&envelope.payload,
	)?;
	verifying_key
		.verify_strict(&preimage, &signature)
		.map_err(|_| AmcpError::InvalidSignature)
}

/// Ed25519 device or workstation keypair used to sign `amcp/v1` envelopes.
pub struct AmcpKeypair {
	signing_key: SigningKey,
}

impl fmt::Debug for AmcpKeypair {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("AmcpKeypair")
			.field("fingerprint", &self.fingerprint())
			.finish_non_exhaustive()
	}
}

impl AmcpKeypair {
	/// Generates a fresh Ed25519 keypair using OS cryptographic randomness
	/// (`getrandom`).
	pub fn generate() -> Result<Self, AmcpError> {
		let mut seed = [0u8; 32];
		getrandom::fill(&mut seed)
			.map_err(|err| AmcpError::EntropyFailure(format!("OS randomness failed: {err}")))?;
		Ok(Self::from_seed(seed))
	}

	/// Reconstructs an [`AmcpKeypair`] from a 32-byte Ed25519 secret seed.
	#[must_use]
	pub fn from_seed(seed: [u8; 32]) -> Self {
		Self { signing_key: SigningKey::from_bytes(&seed) }
	}

	/// Returns the public [`VerifyingKey`] paired with this signing key.
	#[must_use]
	pub fn verifying_key(&self) -> VerifyingKey {
		self.signing_key.verifying_key()
	}

	/// Returns the raw 32-byte compressed Ed25519 public key.
	#[must_use]
	pub fn public_key_bytes(&self) -> [u8; 32] {
		self.verifying_key().to_bytes()
	}

	/// Returns the standard Base64-encoded 32-byte Ed25519 public key.
	#[must_use]
	pub fn public_key_b64(&self) -> String {
		STANDARD.encode(self.public_key_bytes())
	}

	/// Returns the `SHA256:<base64url>` fingerprint of this keypair's public
	/// key.
	#[must_use]
	pub fn fingerprint(&self) -> String {
		fingerprint_of_public_key(&self.verifying_key())
	}

	/// Signs an `amcp/v1` authentication challenge nonce for
	/// [`AmcpPayload::AuthProof`].
	pub fn sign_challenge(&self, device_id: &str, nonce_b64: &str) -> Result<String, AmcpError> {
		let transcript = auth_challenge_bytes(device_id, nonce_b64)?;
		let signature: Signature = self.signing_key.sign(&transcript);
		Ok(STANDARD.encode(signature.to_bytes()))
	}

	/// Signs a payload and returns a complete [`SignedEnvelope`] pinned to
	/// [`PROTOCOL_VERSION`].
	pub fn sign_envelope(
		&self,
		seq: u64,
		sender_device_id: impl Into<String>,
		source_entity: impl Into<String>,
		target_entity: impl Into<String>,
		payload: AmcpPayload,
	) -> Result<SignedEnvelope, AmcpError> {
		let sender_device_id = sender_device_id.into();
		let source_entity = source_entity.into();
		let target_entity = target_entity.into();
		let preimage = canonical_signing_bytes(
			PROTOCOL_VERSION,
			seq,
			&sender_device_id,
			&source_entity,
			&target_entity,
			&payload,
		)?;
		let signature: Signature = self.signing_key.sign(&preimage);
		Ok(SignedEnvelope {
			protocol: PROTOCOL_VERSION.to_owned(),
			seq,
			sender_device_id,
			source_entity,
			target_entity,
			payload,
			signature_b64: STANDARD.encode(signature.to_bytes()),
		})
	}
}

/// Authoritative record of an open approval gate awaiting a second-reviewer
/// signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingGate {
	/// Corporate email of the intent or contract author (ineligible to approve).
	pub author_email:    String,
	/// Expected hex-encoded SHA-256 digest of the locked specification/contract.
	pub contract_sha256: String,
}

/// Stateful fail-closed verifier for an authenticated `amcp/v1` session.
///
/// Enforces four non-bypassable security invariants on every received frame:
/// 1. Strict Ed25519 signature validity over the canonical signing preimage.
/// 2. Strictly monotonic sequence numbers (`seq > last_seq`) to block replay
///    attacks.
/// 3. Legal-entity ring-fence DLP via
///    [`EffectivePolicy::is_clipboard_transfer_allowed`].
/// 4. Formal second-reviewer self-approval ban (`approver_email !=
///    author_email`) and contract digest binding on
///    [`AmcpPayload::GateApprovalSigned`].
#[derive(Clone, Debug)]
pub struct AmcpSessionGuard {
	peer_verifying_key:   VerifyingKey,
	expected_device_id:   Option<String>,
	policy:               EffectivePolicy,
	last_seq:             u64,
	default_author_email: Option<String>,
	pending_gates:        BTreeMap<(String, String), PendingGate>,
}

impl AmcpSessionGuard {
	/// Creates a new stateful session guard for `peer_verifying_key` under
	/// `policy`.
	#[must_use]
	pub const fn new(peer_verifying_key: VerifyingKey, policy: EffectivePolicy) -> Self {
		Self {
			peer_verifying_key,
			expected_device_id: None,
			policy,
			last_seq: 0,
			default_author_email: None,
			pending_gates: BTreeMap::new(),
		}
	}

	/// Creates a session guard from a Base64-encoded Ed25519 peer public key.
	pub fn from_public_key_b64(
		public_key_b64: &str,
		policy: EffectivePolicy,
	) -> Result<Self, AmcpError> {
		let key = verifying_key_from_b64(public_key_b64)?;
		Ok(Self::new(key, policy))
	}

	/// Pins an expected `sender_device_id` that every verified envelope must
	/// match.
	#[must_use]
	pub fn with_expected_device_id(mut self, device_id: impl Into<String>) -> Self {
		self.expected_device_id = Some(device_id.into());
		self
	}

	/// Sets a session-level workstation author email used as fallback when
	/// checking [`AmcpPayload::GateApprovalSigned`] if no per-gate request was
	/// pre-registered.
	#[must_use]
	pub fn with_default_author_email(mut self, author_email: impl Into<String>) -> Self {
		self.default_author_email = Some(author_email.into());
		self
	}

	/// Registers an open gate request so incoming
	/// [`AmcpPayload::GateApprovalSigned`] frames are verified against its
	/// `author_email` and locked `contract_sha256`.
	pub fn register_gate_request(
		&mut self,
		intent_id: impl Into<String>,
		gate_id: impl Into<String>,
		contract_sha256: impl Into<String>,
		author_email: impl Into<String>,
	) {
		self
			.pending_gates
			.insert((intent_id.into(), gate_id.into()), PendingGate {
				author_email:    author_email.into(),
				contract_sha256: contract_sha256.into(),
			});
	}

	/// Registers an open gate directly from an
	/// [`AmcpPayload::GateApprovalRequest`] payload.
	pub fn register_gate_payload(&mut self, payload: &AmcpPayload) -> Result<(), AmcpError> {
		if let AmcpPayload::GateApprovalRequest {
			intent_id,
			gate_id,
			contract_sha256,
			author_email,
			..
		} = payload
		{
			self.register_gate_request(
				intent_id.clone(),
				gate_id.clone(),
				contract_sha256.clone(),
				author_email.clone(),
			);
			Ok(())
		} else {
			Err(AmcpError::InvalidPayload(String::from(
				"expected GateApprovalRequest payload for gate registration",
			)))
		}
	}

	/// Returns the highest verified sequence number accepted so far.
	#[must_use]
	pub const fn last_seq(&self) -> u64 {
		self.last_seq
	}

	/// Returns the active [`EffectivePolicy`] enforced by this session guard.
	#[must_use]
	pub const fn policy(&self) -> &EffectivePolicy {
		&self.policy
	}

	/// Verifies an incoming [`SignedEnvelope`] against every fail-closed
	/// invariant.
	///
	/// The replay sequence watermark (`last_seq`) advances strictly after every
	/// cryptographic, replay, ring-fence DLP, and governance check succeeds.
	pub fn verify(&mut self, envelope: &SignedEnvelope) -> Result<(), AmcpError> {
		// 1. Locked protocol version check.
		if envelope.protocol != PROTOCOL_VERSION {
			return Err(AmcpError::UnsupportedProtocol {
				expected: PROTOCOL_VERSION.to_owned(),
				actual:   envelope.protocol.clone(),
			});
		}

		// 2. Optional pinned peer device identity check.
		if let Some(expected) = &self.expected_device_id
			&& &envelope.sender_device_id != expected
		{
			return Err(AmcpError::DeviceMismatch {
				expected: expected.clone(),
				actual:   envelope.sender_device_id.clone(),
			});
		}

		// 3. Strict Ed25519 signature verification before trusting any field.
		verify_envelope_signature(&self.peer_verifying_key, envelope)?;

		// 4. Strictly monotonic replay protection (`seq > last_seq`).
		if envelope.seq <= self.last_seq {
			return Err(AmcpError::ReplayDetected { seq: envelope.seq, last_seq: self.last_seq });
		}

		// 5. Fail-closed Legal-Entity Ring-Fence DLP check.
		self.enforce_ring_fence(envelope)?;

		// 6. Payload-specific invariants (protocol match, auth proof,
		//    self-approval ban).
		let consumed_gate = self.enforce_payload_invariants(envelope)?;

		// Commit state updates strictly after all checks pass.
		self.last_seq = envelope.seq;
		if let Some(gate_key) = consumed_gate {
			self.pending_gates.remove(&gate_key);
		}
		Ok(())
	}

	/// Verifies a [`SignedEnvelope`] carrying
	/// [`AmcpPayload::GateApprovalSigned`] against an explicit `author_email`
	/// without requiring prior registration.
	pub fn verify_gate_approval(
		&mut self,
		envelope: &SignedEnvelope,
		author_email: &str,
	) -> Result<(), AmcpError> {
		let AmcpPayload::GateApprovalSigned { intent_id, gate_id, contract_sha256, .. } =
			&envelope.payload
		else {
			return Err(AmcpError::InvalidPayload(String::from(
				"expected GateApprovalSigned payload",
			)));
		};
		let key = (intent_id.clone(), gate_id.clone());
		let inserted = if self.pending_gates.contains_key(&key) {
			false
		} else {
			self.register_gate_request(
				intent_id.clone(),
				gate_id.clone(),
				contract_sha256.clone(),
				author_email.to_owned(),
			);
			true
		};
		let result = self.verify(envelope);
		if result.is_err() && inserted {
			self.pending_gates.remove(&key);
		}
		result
	}

	fn enforce_ring_fence(&self, envelope: &SignedEnvelope) -> Result<(), AmcpError> {
		let src = envelope.source_entity.trim();
		let dst = envelope.target_entity.trim();
		if src.is_empty() || dst.is_empty() {
			return Err(AmcpError::RingFenceDenied {
				source_entity: envelope.source_entity.clone(),
				target_entity: envelope.target_entity.clone(),
				reason:        String::from("source_entity and target_entity must be non-empty"),
				locked_by_mdm: self
					.policy
					.locked_keys
					.contains("ring_fence.enforce_clipboard_dlp"),
			});
		}

		check_entity_transfer(&self.policy, src, dst)?;

		// Prevent smuggling restricted entity content inside a
		// `ZERO-DATA-BLUEPRINT` outer envelope via `VoiceWishPush`.
		if let AmcpPayload::VoiceWishPush { entity, zero_data, .. } = &envelope.payload {
			let inner = entity.trim();
			if !zero_data {
				if inner.is_empty() {
					return Err(AmcpError::RingFenceDenied {
						source_entity: entity.clone(),
						target_entity: envelope.target_entity.clone(),
						reason:        String::from(
							"non-zero-data VoiceWishPush must declare a legal entity",
						),
						locked_by_mdm: self
							.policy
							.locked_keys
							.contains("ring_fence.enforce_clipboard_dlp"),
					});
				}
				check_entity_transfer(&self.policy, inner, dst)?;
			} else if !inner.is_empty() && !inner.eq_ignore_ascii_case(ZERO_DATA_ENTITY) {
				check_entity_transfer(&self.policy, inner, dst)?;
			}
		}
		Ok(())
	}

	fn enforce_payload_invariants(
		&self,
		envelope: &SignedEnvelope,
	) -> Result<Option<(String, String)>, AmcpError> {
		match &envelope.payload {
			AmcpPayload::Hello { protocol, .. } => {
				if protocol != PROTOCOL_VERSION {
					return Err(AmcpError::UnsupportedProtocol {
						expected: PROTOCOL_VERSION.to_owned(),
						actual:   protocol.clone(),
					});
				}
				Ok(None)
			},
			AmcpPayload::AuthProof { device_id, nonce_b64, challenge_sig_b64 } => {
				if device_id != &envelope.sender_device_id {
					return Err(AmcpError::DeviceMismatch {
						expected: envelope.sender_device_id.clone(),
						actual:   device_id.clone(),
					});
				}
				verify_challenge_proof(
					&self.peer_verifying_key,
					device_id,
					nonce_b64,
					challenge_sig_b64,
				)?;
				Ok(None)
			},
			AmcpPayload::GateApprovalSigned {
				intent_id,
				gate_id,
				contract_sha256,
				approver_email,
				..
			} => {
				let approver = approver_email.trim();
				if approver.is_empty() {
					return Err(AmcpError::InvalidPayload(String::from(
						"GateApprovalSigned requires a non-empty approver_email",
					)));
				}
				let gate_key = (intent_id.clone(), gate_id.clone());
				let (author_email, consumed) = if let Some(pending) = self.pending_gates.get(&gate_key)
				{
					if !pending
						.contract_sha256
						.eq_ignore_ascii_case(contract_sha256.trim())
					{
						return Err(AmcpError::ContractDigestMismatch {
							intent_id: intent_id.clone(),
							gate_id:   gate_id.clone(),
							expected:  pending.contract_sha256.clone(),
							actual:    contract_sha256.clone(),
						});
					}
					(pending.author_email.as_str(), Some(gate_key))
				} else if let Some(default_author) = &self.default_author_email {
					(default_author.as_str(), None)
				} else {
					return Err(AmcpError::UnknownGateRequest {
						intent_id: intent_id.clone(),
						gate_id:   gate_id.clone(),
					});
				};

				if approver.eq_ignore_ascii_case(author_email.trim()) {
					return Err(AmcpError::SelfApprovalBlocked {
						intent_id: intent_id.clone(),
						gate_id:   gate_id.clone(),
						email:     approver.to_owned(),
					});
				}
				Ok(consumed)
			},
			_ => Ok(None),
		}
	}
}

fn check_entity_transfer(
	policy: &EffectivePolicy,
	source_entity: &str,
	target_entity: &str,
) -> Result<(), AmcpError> {
	match policy.is_clipboard_transfer_allowed(source_entity, target_entity) {
		PolicyDecision::Allowed | PolicyDecision::AllowlistOnly { .. } => Ok(()),
		PolicyDecision::Denied { reason, locked_by_mdm } => Err(AmcpError::RingFenceDenied {
			source_entity: source_entity.trim().to_ascii_uppercase(),
			target_entity: target_entity.trim().to_ascii_uppercase(),
			reason,
			locked_by_mdm,
		}),
	}
}
