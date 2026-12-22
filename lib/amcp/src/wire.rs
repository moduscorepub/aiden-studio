//! Locked `amcp/v1` wire schema for Aiden Mobile Companion Protocol frames.
//!
//! Defines [`DeviceIdentity`], [`PersonaMask`], the tagged [`AmcpPayload`]
//! command/event union, and the authenticated [`SignedEnvelope`] container.

use aiden_policy::PersonaMode;
use serde::{Deserialize, Serialize};

/// Locked wire protocol identifier for Aiden Mobile Companion Protocol v1.
pub const PROTOCOL_VERSION: &str = "amcp/v1";

/// Canonical entity label for sanitized zero-data blueprint transfers that may
/// cross legal-entity ring-fence boundaries.
pub const ZERO_DATA_ENTITY: &str = "ZERO-DATA-BLUEPRINT";

/// Bit flag for the `Aiden Code` engineering persona.
pub const PERSONA_BIT_CODE: u8 = 1 << 0;
/// Bit flag for the `Aiden Workbench` business-analyst persona.
pub const PERSONA_BIT_WORKBENCH: u8 = 1 << 1;
/// Bit flag for the `Aiden Desk` front-office trader/sales persona.
pub const PERSONA_BIT_DESK: u8 = 1 << 2;
/// Bit flag for the `Aiden Governance` read-only observer and approver persona.
pub const PERSONA_BIT_GOVERNANCE_OBSERVER: u8 = 1 << 3;

/// Role-scoped persona entitlements granted to a paired mobile companion
/// device.
///
/// Serialized as explicit boolean fields for unambiguous cross-runtime JSON
/// interoperability (Rust, Swift, Go), with compact bitmask conversions via
/// [`Self::bits`] and [`Self::from_bits`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersonaMask {
	/// Permitted to view and interact with `Aiden Code` sessions.
	pub code:                bool,
	/// Permitted to view and interact with zero-terminal `Aiden Workbench`
	/// sessions.
	pub workbench:           bool,
	/// Permitted to view and interact with zero-terminal `Aiden Desk` sessions.
	pub desk:                bool,
	/// Permitted to observe and sign formal approval gates in `Aiden
	/// Governance`.
	pub governance_observer: bool,
}

impl PersonaMask {
	/// Returns a mask with no personas enabled.
	#[must_use]
	pub const fn none() -> Self {
		Self {
			code:                false,
			workbench:           false,
			desk:                false,
			governance_observer: false,
		}
	}

	/// Returns a mask with all four institutional personas enabled.
	#[must_use]
	pub const fn all() -> Self {
		Self {
			code:                true,
			workbench:           true,
			desk:                true,
			governance_observer: true,
		}
	}

	/// Returns a mask permitting only the given [`PersonaMode`].
	#[must_use]
	pub const fn for_persona(mode: PersonaMode) -> Self {
		match mode {
			PersonaMode::Code => Self {
				code:                true,
				workbench:           false,
				desk:                false,
				governance_observer: false,
			},
			PersonaMode::Workbench => Self {
				code:                false,
				workbench:           true,
				desk:                false,
				governance_observer: false,
			},
			PersonaMode::Desk => Self {
				code:                false,
				workbench:           false,
				desk:                true,
				governance_observer: false,
			},
			PersonaMode::Governance => Self {
				code:                false,
				workbench:           false,
				desk:                false,
				governance_observer: true,
			},
		}
	}

	/// Constructs a [`PersonaMask`] from its compact 4-bit representation.
	#[must_use]
	pub const fn from_bits(bits: u8) -> Self {
		Self {
			code:                (bits & PERSONA_BIT_CODE) != 0,
			workbench:           (bits & PERSONA_BIT_WORKBENCH) != 0,
			desk:                (bits & PERSONA_BIT_DESK) != 0,
			governance_observer: (bits & PERSONA_BIT_GOVERNANCE_OBSERVER) != 0,
		}
	}

	/// Encodes this mask into its compact 4-bit representation.
	#[must_use]
	pub const fn bits(self) -> u8 {
		let mut out = 0u8;
		if self.code {
			out |= PERSONA_BIT_CODE;
		}
		if self.workbench {
			out |= PERSONA_BIT_WORKBENCH;
		}
		if self.desk {
			out |= PERSONA_BIT_DESK;
		}
		if self.governance_observer {
			out |= PERSONA_BIT_GOVERNANCE_OBSERVER;
		}
		out
	}

	/// Returns `true` when at least one persona bit is enabled.
	#[must_use]
	pub const fn any(self) -> bool {
		self.bits() != 0
	}

	/// Returns `true` when `mode` is authorized by this mask.
	#[must_use]
	pub const fn permits(self, mode: PersonaMode) -> bool {
		match mode {
			PersonaMode::Code => self.code,
			PersonaMode::Workbench => self.workbench,
			PersonaMode::Desk => self.desk,
			PersonaMode::Governance => self.governance_observer,
		}
	}
}

/// Cryptographic and institutional identity of a paired mobile companion
/// device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceIdentity {
	/// Stable unique identifier of the paired device.
	pub device_id:      String,
	/// Standard Base64-encoded 32-byte Ed25519 public verifying key.
	pub public_key_b64: String,
	/// Bound institutional legal-entity identifier (for example `CA-TOR`,
	/// `UK-LDN`).
	pub legal_entity:   String,
	/// Role-scoped personas authorized for this device.
	pub persona_mask:   PersonaMask,
	/// Mobile application bundle identifier (for example `ca.rbc.aiden.mobile`).
	pub app_bundle_id:  String,
}

/// Tagged `amcp/v1` protocol payload covering workstation-to-mobile and
/// mobile-to-workstation interactions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AmcpPayload {
	/// Handshake frame announcing workstation identity, legal entity, and
	/// features.
	Hello {
		/// Protocol identifier (must match [`PROTOCOL_VERSION`]).
		protocol:       String,
		/// Sovereign workstation identifier.
		workstation_id: String,
		/// Active institutional legal entity on the workstation.
		entity:         String,
		/// Advertised capability identifiers.
		capabilities:   Vec<String>,
	},
	/// Workstation-issued authentication challenge carrying a one-time random
	/// nonce.
	AuthChallenge {
		/// Base64url-encoded random challenge nonce.
		nonce_b64:       String,
		/// Challenge expiry timestamp in Unix epoch seconds.
		expires_epoch_s: u64,
	},
	/// Mobile device cryptographic proof signing the issued authentication
	/// nonce.
	AuthProof {
		/// Paired device identifier answering the challenge.
		device_id:         String,
		/// Echoed challenge nonce from [`Self::AuthChallenge`].
		nonce_b64:         String,
		/// Standard Base64-encoded Ed25519 signature over the challenge
		/// transcript.
		challenge_sig_b64: String,
	},
	/// Live operational persona and `AIDLCx` attention counter snapshot.
	PersonaSync {
		/// Active operational persona mode.
		persona:         PersonaMode,
		/// Active `AIDLCx` intent identifier or display title, if any.
		active_intent:   Option<String>,
		/// Current AI-DLC phase label (`Inception`, `Construction`,
		/// `Operations`).
		phase:           String,
		/// Current stage validity indicator (`valid`, `stale`, `blocked`).
		validity:        String,
		/// Count of open approval gates awaiting human review.
		attention_gates: u32,
		/// Count of construction units requiring operator attention.
		attention_units: u32,
	},
	/// Workstation request inviting an independent second reviewer to decide a
	/// gate.
	GateApprovalRequest {
		/// Target `AIDLCx` intent identifier.
		intent_id:        String,
		/// Target gate identifier.
		gate_id:          String,
		/// Hex-encoded SHA-256 digest of the locked specification or contract.
		contract_sha256:  String,
		/// Corporate email of the intent author (barred from self-approval).
		author_email:     String,
		/// Jargon-free business-lens summary of the proposed change.
		summary_business: String,
	},
	/// Signed second-reviewer gate decision returned from the mobile companion.
	GateApprovalSigned {
		/// Target `AIDLCx` intent identifier.
		intent_id:       String,
		/// Target gate identifier.
		gate_id:         String,
		/// Hex-encoded SHA-256 digest of the reviewed specification or contract.
		contract_sha256: String,
		/// Corporate email of the human reviewer signing this decision.
		approver_email:  String,
		/// `true` to approve the gate, `false` to reject or hold it.
		approved:        bool,
		/// Optional reviewer compliance note.
		note:            Option<String>,
	},
	/// Voice-transcribed operational wish pushed from mobile to the workstation.
	VoiceWishPush {
		/// Correlation reference linking the wish to a desk card or calm signal.
		signal_ref: String,
		/// Institutional legal-entity scope of the voice wish.
		entity:     String,
		/// Transcribed natural-language wish text.
		transcript: String,
		/// `true` when the wish carries zero client or entity-restricted data.
		zero_data:  bool,
	},
	/// Emergency halt or resume directive for an active trading or automation
	/// signal.
	KillSwitchCommand {
		/// Target signal or automated workflow identifier.
		signal_id: String,
		/// `true` to immediately halt execution; `false` to lift a halt.
		halt:      bool,
		/// Operator rationale recorded into the regulatory audit ledger.
		reason:    String,
	},
	/// Enterprise DLP and Tier-1 MDM lock state synchronized to the companion
	/// device.
	DlpPolicySync {
		/// Active institutional legal entity.
		entity:                String,
		/// Whether cross-entity clipboard and handoff DLP is enforced.
		enforce_clipboard_dlp: bool,
		/// Sorted list of policy keys locked by Tier-1 MDM.
		mdm_locked_keys:       Vec<String>,
	},
	/// Keepalive frame confirming peer liveness and advancing the sequence
	/// counter.
	Heartbeat {
		/// Heartbeat sequence number.
		seq:               u64,
		/// Sender Unix epoch timestamp in seconds.
		timestamp_epoch_s: u64,
	},
}

/// Authenticated `amcp/v1` wire envelope signed with an Ed25519 device key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEnvelope {
	/// Locked wire protocol identifier (must equal [`PROTOCOL_VERSION`]).
	pub protocol:         String,
	/// Strictly increasing per-session replay-protection sequence number.
	pub seq:              u64,
	/// Identifier of the signing device or workstation.
	pub sender_device_id: String,
	/// Source institutional legal entity of the frame.
	pub source_entity:    String,
	/// Destination institutional legal entity of the frame.
	pub target_entity:    String,
	/// Typed `amcp/v1` protocol payload.
	pub payload:          AmcpPayload,
	/// Standard Base64-encoded 64-byte Ed25519 signature over the canonical
	/// signing preimage.
	pub signature_b64:    String,
}
