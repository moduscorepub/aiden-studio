//! Live `amcp/v1` HTTP/JSON Companion Endpoint & Pairling Enterprise Bridge
//! for `aiden web serve --amcp`.
//!
//! # Routes (Authenticated via `?token=` or `Authorization: Bearer ...`)
//! - `GET /amcp/pair-uri`: Issues a sovereign `aiden://pair?v=amcp1&...` URI
//!   bound to this server's ephemeral Ed25519 host key, active legal entity,
//!   and one-time pairing challenge nonce.
//! - `POST /amcp/pair`: Completes the Ed25519 challenge-response handshake
//!   ([`aiden_amcp::verify_challenge_proof`]), pins the mobile companion's
//!   [`DeviceIdentity`], and initializes a stateful fail-closed
//!   [`AmcpSessionGuard`]. Forbidden (HTTP `403`) in `--view` read-only mode.
//! - `POST /amcp/frame`: Accepts a real [`SignedEnvelope`], enforces strict
//!   Ed25519 curve verification (`verify_strict`), strictly monotonic replay
//!   protection (`seq > last_seq`), Legal-Entity Ring-Fence DLP, and Formal
//!   Second-Reviewer self-approval bans (`approver_email != author_email`).
//!   Forbidden (HTTP `403`) in `--view` read-only mode.
//! - `GET /amcp/status`: Returns paired companion devices, accepted verified
//!   events (`GateApprovalSigned`, `VoiceWishPush`, `KillSwitchCommand`), and
//!   fail-closed rejection counters.

use std::{
	collections::HashMap,
	io::{Read as _, Write as _},
	net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
	path::PathBuf,
	sync::{
		Arc,
		atomic::AtomicUsize,
	},
	time::Duration,
};

use aiden_amcp::{
	AmcpError, AmcpKeypair, AmcpPayload, AmcpSessionGuard, DeviceIdentity, PROTOCOL_VERSION,
	PairingUri, PersonaMask, SignedEnvelope, ZERO_DATA_ENTITY, fingerprint_of_public_key,
	generate_pairing_nonce, verify_challenge_proof, verifying_key_from_b64,
};
use aiden_policy::EffectivePolicy;
use serde::{Deserialize, Serialize};

use super::{
	Body, Client, Head, Response, Server, accept, fonts, log, observer, origin_allowed,
	token_matches,
};

/// Default formal second-reviewer intent seeded for live enterprise bridge sessions.
pub const DEFAULT_BRIDGE_INTENT_ID: &str = "INT-401";
/// Default formal second-reviewer gate seeded for live enterprise bridge sessions.
pub const DEFAULT_BRIDGE_GATE_ID: &str = "GATE-ARCH-01";
/// Default locked specification SHA-256 bound to [`DEFAULT_BRIDGE_GATE_ID`].
pub const DEFAULT_BRIDGE_CONTRACT_SHA: &str =
	"8f4e2a91c307d1b64290a5e8f1c4b2d9a3e7f6012c4b8a9d5e6f708192a3b4c5";
/// Default workstation intent author email (cryptographically banned from self-approving).
pub const DEFAULT_BRIDGE_AUTHOR_EMAIL: &str = "author@rbc.com";

/// Whether `path` belongs to the `amcp/v1` companion bridge (`/amcp/*`).
pub(super) fn is_amcp_path(path: &str) -> bool {
	path == "/amcp" || path.starts_with("/amcp/")
}

/// Optional pending gate registration supplied during device pairing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateSeed {
	/// Target intent identifier.
	pub intent_id:       String,
	/// Target gate identifier.
	pub gate_id:         String,
	/// Expected locked contract SHA-256 digest.
	pub contract_sha256: String,
	/// Intent author email banned from self-approval.
	pub author_email:    String,
}

/// Request body accepted by `POST /amcp/pair`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairRequest {
	/// Mobile companion cryptographic and institutional identity.
	pub device:            DeviceIdentity,
	/// Echoed one-time challenge nonce obtained from `GET /amcp/pair-uri`.
	pub nonce:             String,
	/// Standard Base64 Ed25519 signature over the challenge transcript.
	pub challenge_sig_b64: String,
	/// Optional additional formal second-reviewer gates to bind to this session.
	#[serde(default)]
	pub pending_gates:     Vec<GateSeed>,
}

/// Public summary of a paired companion device exposed by `GET /amcp/status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDeviceSummary {
	/// Stable unique device identifier.
	pub device_id:       String,
	/// `SHA256:<base64url>` fingerprint of the pinned Ed25519 public key.
	pub fingerprint:     String,
	/// Institutional legal entity bound to this device.
	pub legal_entity:    String,
	/// Mobile application bundle identifier.
	pub app_bundle_id:   String,
	/// Role-scoped persona entitlements.
	pub persona_mask:    PersonaMask,
	/// Highest strictly monotonic envelope sequence accepted so far.
	pub last_seq:        u64,
	/// Count of verified frames accepted from this device.
	pub accepted_frames: usize,
}

/// Verified `amcp/v1` event recorded after all cryptographic, replay, DLP, and
/// second-reviewer checks succeeded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedAmcpEvent {
	/// Monotonic envelope sequence number.
	pub seq:              u64,
	/// Verified sender device identifier.
	pub sender_device_id: String,
	/// Declared source legal entity.
	pub source_entity:    String,
	/// Declared target legal entity.
	pub target_entity:    String,
	/// Event kind (`gate_approval_signed`, `voice_wish_push`, `kill_switch_command`, etc.).
	pub event_type:       String,
	/// Human-readable institutional audit summary.
	pub summary:          String,
}

/// Registered companion session protected by a stateful [`AmcpSessionGuard`].
struct RegisteredDevice {
	identity:        DeviceIdentity,
	fingerprint:     String,
	guard:           AmcpSessionGuard,
	accepted_frames: usize,
}

/// Mutable bridge session ledger guarded by a mutex on [`Server`].
struct AmcpBridgeInner {
	devices:        HashMap<String, RegisteredDevice>,
	accepted:       Vec<AcceptedAmcpEvent>,
	rejected_count: usize,
	last_rejection: Option<String>,
}

/// Shared `amcp/v1` companion bridge state mounted on [`Server`].
pub(super) struct AmcpBridgeState {
	enabled:       bool,
	listen_host:   String,
	host_key:      AmcpKeypair,
	pairing_nonce: String,
	entity:        String,
	policy:        EffectivePolicy,
	inner:         parking_lot::Mutex<AmcpBridgeInner>,
}

impl AmcpBridgeState {
	/// Creates a disabled bridge state (routes return HTTP `404` when `--amcp`
	/// is not active).
	#[cfg(test)]
	pub(super) fn disabled(policy: EffectivePolicy) -> Self {
		let host_key =
			AmcpKeypair::generate().unwrap_or_else(|_| AmcpKeypair::from_seed([0xA1; 32]));
		let pairing_nonce =
			generate_pairing_nonce().unwrap_or_else(|_| String::from("aiden-disabled-nonce"));
		let entity = policy.ring_fence.default_entity.clone();
		Self {
			enabled: false,
			listen_host: String::from("127.0.0.1:8377"),
			host_key,
			pairing_nonce,
			entity,
			policy,
			inner: parking_lot::Mutex::new(AmcpBridgeInner {
				devices:        HashMap::new(),
				accepted:       Vec::new(),
				rejected_count: 0,
				last_rejection: None,
			}),
		}
	}

	/// Creates a live `amcp/v1` companion bridge state bound to `listen_host`
	/// with a fresh OS-random Ed25519 host keypair and one-time pairing nonce.
	pub(super) fn new(
		enabled: bool,
		listen_host: String,
		policy: EffectivePolicy,
	) -> Result<Self, String> {
		let host_key = AmcpKeypair::generate()
			.map_err(|err| format!("failed generating AMCP host Ed25519 keypair: {err}"))?;
		let pairing_nonce = generate_pairing_nonce()
			.map_err(|err| format!("failed generating AMCP pairing nonce: {err}"))?;
		let entity = policy.ring_fence.default_entity.clone();
		Ok(Self {
			enabled,
			listen_host,
			host_key,
			pairing_nonce,
			entity,
			policy,
			inner: parking_lot::Mutex::new(AmcpBridgeInner {
				devices:        HashMap::new(),
				accepted:       Vec::new(),
				rejected_count: 0,
				last_rejection: None,
			}),
		})
	}

	/// Returns whether the `--amcp` bridge is enabled on this server.
	pub(super) const fn is_enabled(&self) -> bool {
		self.enabled
	}

	/// Computes the sovereign `aiden://pair?v=amcp1&...` URI for this server.
	pub(super) fn pair_uri(&self) -> Result<String, AmcpError> {
		let fingerprint = self.host_key.fingerprint();
		let pairing = PairingUri::new(
			self.listen_host.as_str(),
			fingerprint.as_str(),
			self.entity.as_str(),
			self.pairing_nonce.as_str(),
			None,
		);
		pairing.encode(&self.policy)
	}
}

/// Builds a `200 OK` JSON response honoring `HEAD`.
fn json_ok(head: &Head, extra_headers: &str, body: String) -> Response {
	Response {
		head: format!(
			"HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: \
			 {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: \
			 nosniff\r\nReferrer-Policy: no-referrer\r\n{extra_headers}Connection: close\r\n\r\n",
			body.len()
		),
		body: (head.method != "HEAD").then(|| Body::Bytes(body.into())),
	}
}

/// Maps an [`AmcpError`] to a stable structured HTTP error code and status.
fn amcp_error_code(err: &AmcpError) -> (&'static str, &'static str, u16) {
	match err {
		AmcpError::InvalidSignature => ("403 Forbidden", "invalid_signature", 403),
		AmcpError::ReplayDetected { .. } => ("403 Forbidden", "replay_detected", 403),
		AmcpError::RingFenceDenied { .. } => ("403 Forbidden", "ring_fence_denied", 403),
		AmcpError::SelfApprovalBlocked { .. } => ("403 Forbidden", "self_approval_blocked", 403),
		AmcpError::UnknownGateRequest { .. } => ("403 Forbidden", "unknown_gate_request", 403),
		AmcpError::ContractDigestMismatch { .. } => {
			("403 Forbidden", "contract_digest_mismatch", 403)
		},
		AmcpError::UnsupportedProtocol { .. } => ("400 Bad Request", "unsupported_protocol", 400),
		AmcpError::DeviceMismatch { .. } => ("403 Forbidden", "device_mismatch", 403),
		AmcpError::InvalidKey(_) => ("400 Bad Request", "invalid_key", 400),
		AmcpError::InvalidHeaderField { .. } => ("400 Bad Request", "invalid_header_field", 400),
		AmcpError::InvalidPayload(_) => ("400 Bad Request", "invalid_payload", 400),
		AmcpError::UntrustedPairingScheme { .. }
		| AmcpError::UnsupportedPairingVersion { .. }
		| AmcpError::UntrustedPairingHost { .. }
		| AmcpError::InvalidPairingUri(_) => ("403 Forbidden", "untrusted_pairing_uri", 403),
		AmcpError::EntropyFailure(_) | AmcpError::Serialization(_) => {
			("500 Internal Server Error", "internal_error", 500)
		},
	}
}

/// Summarizes an accepted [`AmcpPayload`] for audit logs and `/amcp/status`.
fn summarize_payload(payload: &AmcpPayload) -> (&'static str, String) {
	match payload {
		AmcpPayload::Hello { workstation_id, entity, .. } => {
			("hello", format!("Handshake from {workstation_id} ({entity})"))
		},
		AmcpPayload::AuthChallenge { .. } => ("auth_challenge", String::from("Auth challenge")),
		AmcpPayload::AuthProof { device_id, .. } => {
			("auth_proof", format!("Authenticated device {device_id}"))
		},
		AmcpPayload::PersonaSync { persona, phase, validity, .. } => {
			("persona_sync", format!("Persona {persona:?} ({phase}, {validity})"))
		},
		AmcpPayload::GateApprovalRequest { intent_id, gate_id, .. } => {
			("gate_approval_request", format!("Gate request {intent_id}/{gate_id}"))
		},
		AmcpPayload::GateApprovalSigned {
			intent_id,
			gate_id,
			approver_email,
			approved,
			..
		} => (
			"gate_approval_signed",
			format!(
				"Gate {intent_id}/{gate_id} {} by {approver_email}",
				if *approved { "APPROVED" } else { "REJECTED" }
			),
		),
		AmcpPayload::VoiceWishPush { signal_ref, zero_data, transcript, .. } => {
			let snippet: String = transcript.chars().take(64).collect();
			(
				"voice_wish_push",
				format!(
					"Voice wish {signal_ref} (zero_data={zero_data}): {snippet}"
				),
			)
		},
		AmcpPayload::KillSwitchCommand { signal_id, halt, reason } => (
			"kill_switch_command",
			format!(
				"Kill-switch {signal_id} -> {}: {reason}",
				if *halt { "HALTED" } else { "RESUMED" }
			),
		),
		AmcpPayload::DlpPolicySync { entity, enforce_clipboard_dlp, .. } => (
			"dlp_policy_sync",
			format!("DLP sync {entity} (clipboard_dlp={enforce_clipboard_dlp})"),
		),
		AmcpPayload::Heartbeat { seq, timestamp_epoch_s } => {
			("heartbeat", format!("Heartbeat seq={seq} ts={timestamp_epoch_s}"))
		},
	}
}

/// Serves `/amcp/pair-uri`, `/amcp/pair`, `/amcp/frame`, and `/amcp/status`.
pub(super) fn serve(
	server: &Server,
	head: &Head,
	body: &[u8],
	peer: SocketAddr,
	local: IpAddr,
) -> Response {
	let origin = head.header("origin");
	if let Some(origin) = origin
		&& !origin_allowed(Some(origin), head.header("host"), &server.allow_origin)
	{
		log(Some(peer), &format!("amcp denied: disallowed origin {origin}"));
		return observer::json_error(
			"403 Forbidden",
			"",
			"disallowed_origin",
			"Origin is not allowed for this Aiden Studio AMCP endpoint",
			403,
		);
	}
	if let Err(why) = server.authorize(head, peer, local) {
		log(Some(peer), &format!("amcp denied: {why}"));
		return observer::json_error(
			"401 Unauthorized",
			"",
			"unauthorized",
			"A valid token is required (?token=... or Authorization: Bearer ...)",
			401,
		);
	}

	let cors = origin.map_or_default(|o| {
		format!("Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\n")
	});

	if !server.amcp.is_enabled() {
		return observer::json_error(
			"404 Not Found",
			&cors,
			"amcp_disabled",
			"AMCP companion bridge is not enabled on this listener (start with `aiden web serve --amcp`)",
			404,
		);
	}

	match (head.method.as_str(), head.path.as_str()) {
		("GET" | "HEAD", "/amcp/pair-uri") => handle_pair_uri(server, head, &cors),
		("POST", "/amcp/pair") => handle_pair(server, head, body, &cors, peer),
		("POST", "/amcp/frame") => handle_frame(server, head, body, &cors, peer),
		("GET" | "HEAD", "/amcp/status") => handle_status(server, head, &cors),
		(_, "/amcp/pair" | "/amcp/frame") => observer::json_error(
			"405 Method Not Allowed",
			&format!("Allow: POST\r\n{cors}"),
			"method_not_allowed",
			"Use POST for /amcp/pair and /amcp/frame",
			405,
		),
		(_, "/amcp/pair-uri" | "/amcp/status") => observer::json_error(
			"405 Method Not Allowed",
			&format!("Allow: GET, HEAD\r\n{cors}"),
			"method_not_allowed",
			"Only GET and HEAD are allowed on this AMCP endpoint",
			405,
		),
		_ => observer::json_error("404 Not Found", &cors, "not_found", "No such AMCP route", 404),
	}
}

fn handle_pair_uri(server: &Server, head: &Head, cors: &str) -> Response {
	let uri = match server.amcp.pair_uri() {
		Ok(u) => u,
		Err(err) => {
			let (http, code, status) = amcp_error_code(&err);
			return observer::json_error(http, cors, code, &err.to_string(), status);
		},
	};
	let payload = serde_json::json!({
		"protocol": PROTOCOL_VERSION,
		"uri": uri,
		"host": server.amcp.listen_host,
		"entity": server.amcp.entity,
		"fingerprint": server.amcp.host_key.fingerprint(),
		"public_key_b64": server.amcp.host_key.public_key_b64(),
		"nonce": server.amcp.pairing_nonce,
		"read_only": server.read_only,
	});
	json_ok(head, cors, payload.to_string())
}

fn handle_pair(
	server: &Server,
	head: &Head,
	body: &[u8],
	cors: &str,
	peer: SocketAddr,
) -> Response {
	if server.read_only {
		return observer::read_only_forbidden();
	}
	let req: PairRequest = match serde_json::from_slice(body) {
		Ok(r) => r,
		Err(err) => {
			return observer::json_error(
				"400 Bad Request",
				cors,
				"invalid_json",
				&format!("Invalid /amcp/pair JSON body: {err}"),
				400,
			);
		},
	};
	if !token_matches(req.nonce.trim(), server.amcp.pairing_nonce.as_str()) {
		let mut inner = server.amcp.inner.lock();
		inner.rejected_count += 1;
		inner.last_rejection = Some(String::from("pairing_nonce_mismatch"));
		return observer::json_error(
			"403 Forbidden",
			cors,
			"invalid_pairing_nonce",
			"Pairing nonce did not match active workstation challenge",
			403,
		);
	}
	let verifying_key = match verifying_key_from_b64(&req.device.public_key_b64) {
		Ok(vk) => vk,
		Err(err) => {
			let mut inner = server.amcp.inner.lock();
			inner.rejected_count += 1;
			inner.last_rejection = Some(err.to_string());
			let (http, code, status) = amcp_error_code(&err);
			return observer::json_error(http, cors, code, &err.to_string(), status);
		},
	};
	if let Err(err) = verify_challenge_proof(
		&verifying_key,
		&req.device.device_id,
		&req.nonce,
		&req.challenge_sig_b64,
	) {
		let mut inner = server.amcp.inner.lock();
		inner.rejected_count += 1;
		inner.last_rejection = Some(err.to_string());
		log(Some(peer), &format!("amcp pair rejected for {}: {err}", req.device.device_id));
		let (http, code, status) = amcp_error_code(&err);
		return observer::json_error(http, cors, code, &err.to_string(), status);
	}

	let device_fingerprint = fingerprint_of_public_key(&verifying_key);
	let mut guard = AmcpSessionGuard::new(verifying_key, server.amcp.policy.clone())
		.with_expected_device_id(req.device.device_id.clone())
		.with_default_author_email(DEFAULT_BRIDGE_AUTHOR_EMAIL);

	// Seed default formal second-reviewer gate plus any explicitly requested gates.
	guard.register_gate_request(
		DEFAULT_BRIDGE_INTENT_ID,
		DEFAULT_BRIDGE_GATE_ID,
		DEFAULT_BRIDGE_CONTRACT_SHA,
		DEFAULT_BRIDGE_AUTHOR_EMAIL,
	);
	let mut registered_gates = vec![format!("{DEFAULT_BRIDGE_INTENT_ID}/{DEFAULT_BRIDGE_GATE_ID}")];
	for seed in &req.pending_gates {
		guard.register_gate_request(
			seed.intent_id.clone(),
			seed.gate_id.clone(),
			seed.contract_sha256.clone(),
			seed.author_email.clone(),
		);
		registered_gates.push(format!("{}/{}", seed.intent_id, seed.gate_id));
	}

	let device_id = req.device.device_id.clone();
	{
		let mut inner = server.amcp.inner.lock();
		inner.devices.insert(device_id.clone(), RegisteredDevice {
			identity: req.device,
			fingerprint: device_fingerprint.clone(),
			guard,
			accepted_frames: 0,
		});
	}

	log(Some(peer), &format!("amcp paired companion device {device_id} ({device_fingerprint})"));
	let payload = serde_json::json!({
		"paired": true,
		"protocol": PROTOCOL_VERSION,
		"device_id": device_id,
		"device_fingerprint": device_fingerprint,
		"host_fingerprint": server.amcp.host_key.fingerprint(),
		"entity": server.amcp.entity,
		"registered_gates": registered_gates,
	});
	json_ok(head, cors, payload.to_string())
}

fn handle_frame(
	server: &Server,
	head: &Head,
	body: &[u8],
	cors: &str,
	peer: SocketAddr,
) -> Response {
	if server.read_only {
		return observer::read_only_forbidden();
	}
	let envelope: SignedEnvelope = match serde_json::from_slice(body) {
		Ok(env) => env,
		Err(err) => {
			return observer::json_error(
				"400 Bad Request",
				cors,
				"invalid_json",
				&format!("Invalid /amcp/frame SignedEnvelope JSON: {err}"),
				400,
			);
		},
	};

	let mut inner = server.amcp.inner.lock();
	let Some(device) = inner.devices.get_mut(&envelope.sender_device_id) else {
		inner.rejected_count += 1;
		let msg = format!("Unpaired companion device '{}'", envelope.sender_device_id);
		inner.last_rejection = Some(msg.clone());
		return observer::json_error("403 Forbidden", cors, "unpaired_device", &msg, 403);
	};

	if let Err(err) = device.guard.verify(&envelope) {
		inner.rejected_count += 1;
		inner.last_rejection = Some(err.to_string());
		log(
			Some(peer),
			&format!(
				"amcp frame rejected (seq={}, device={}): {err}",
				envelope.seq, envelope.sender_device_id
			),
		);
		let (http, code, status) = amcp_error_code(&err);
		return observer::json_error(http, cors, code, &err.to_string(), status);
	}

	device.accepted_frames += 1;
	let last_verified_seq = device.guard.last_seq();
	let (event_type, summary) = summarize_payload(&envelope.payload);
	let record = AcceptedAmcpEvent {
		seq:              envelope.seq,
		sender_device_id: envelope.sender_device_id.clone(),
		source_entity:    envelope.source_entity.clone(),
		target_entity:    envelope.target_entity.clone(),
		event_type:       event_type.to_owned(),
		summary:          summary.clone(),
	};
	inner.accepted.push(record);

	log(
		Some(peer),
		&format!(
			"amcp frame verified (seq={}, device={}, type={}): {summary}",
			envelope.seq, envelope.sender_device_id, event_type
		),
	);

	let response = serde_json::json!({
		"accepted": true,
		"protocol": PROTOCOL_VERSION,
		"seq": envelope.seq,
		"last_verified_seq": last_verified_seq,
		"sender_device_id": envelope.sender_device_id,
		"source_entity": envelope.source_entity,
		"target_entity": envelope.target_entity,
		"event_type": event_type,
		"summary": summary,
		"signature_verified": true,
		"ring_fence_verified": true,
	});
	json_ok(head, cors, response.to_string())
}

fn handle_status(server: &Server, head: &Head, cors: &str) -> Response {
	let inner = server.amcp.inner.lock();
	let mut paired_devices: Vec<PairedDeviceSummary> = inner
		.devices
		.values()
		.map(|d| PairedDeviceSummary {
			device_id:       d.identity.device_id.clone(),
			fingerprint:     d.fingerprint.clone(),
			legal_entity:    d.identity.legal_entity.clone(),
			app_bundle_id:   d.identity.app_bundle_id.clone(),
			persona_mask:    d.identity.persona_mask,
			last_seq:        d.guard.last_seq(),
			accepted_frames: d.accepted_frames,
		})
		.collect();
	paired_devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));

	let payload = serde_json::json!({
		"enabled": server.amcp.enabled,
		"protocol": PROTOCOL_VERSION,
		"host": server.amcp.listen_host,
		"host_fingerprint": server.amcp.host_key.fingerprint(),
		"entity": server.amcp.entity,
		"read_only": server.read_only,
		"paired_devices": paired_devices,
		"accepted_events": inner.accepted,
		"rejected_count": inner.rejected_count,
		"last_rejection": inner.last_rejection,
	});
	json_ok(head, cors, payload.to_string())
}

/// Single check result returned by [`run_live_bridge_demo`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeDemoCheck {
	/// Machine-readable check name.
	pub name:        String,
	/// HTTP status code received over live loopback TCP.
	pub http_status: u16,
	/// Whether the check met its exact pass/fail-closed requirement.
	pub passed:      bool,
	/// Human-readable verification evidence.
	pub detail:      String,
}

/// End-to-end report produced by `aiden amcp bridge-demo [--json]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeDemoReport {
	/// Locked wire protocol identifier (`amcp/v1`).
	pub protocol:        String,
	/// Live loopback TCP endpoint exercised (`127.0.0.1:<port>`).
	pub endpoint:        String,
	/// Simulated Pairling enterprise iOS 26 client identity.
	pub mobile_device:   String,
	/// Sovereign pairing URI fetched live from `GET /amcp/pair-uri`.
	pub pairing_uri:     String,
	/// Whether every live TCP handshake and adversarial attack test passed.
	pub all_passed:      bool,
	/// Verified event count recorded on the server.
	pub accepted_events: usize,
	/// Fail-closed rejection count recorded on the server.
	pub rejected_count:  usize,
	/// Ordered live verification checks.
	pub checks:          Vec<BridgeDemoCheck>,
}

/// Sends a real HTTP/1.1 request over loopback TCP and parses `(status_code, json_body)`.
fn send_loopback_http(
	addr: SocketAddr,
	method: &str,
	target: &str,
	token: &str,
	body: Option<&str>,
) -> Result<(u16, serde_json::Value), String> {
	let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
		.map_err(|err| format!("loopback TCP connect failed: {err}"))?;
	let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
	let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
	let payload = body.unwrap_or("");
	let req = format!(
		"{method} {target} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer \
		 {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: \
		 close\r\n\r\n{payload}",
		payload.len()
	);
	stream
		.write_all(req.as_bytes())
		.map_err(|err| format!("loopback TCP write failed: {err}"))?;
	let mut raw = String::new();
	stream
		.read_to_string(&mut raw)
		.map_err(|err| format!("loopback TCP read failed: {err}"))?;
	let (head, body_str) = raw
		.split_once("\r\n\r\n")
		.ok_or_else(|| format!("malformed HTTP response: {raw}"))?;
	let status_code = head
		.lines()
		.next()
		.and_then(|line| line.split_whitespace().nth(1))
		.and_then(|code| code.parse::<u16>().ok())
		.ok_or_else(|| format!("missing HTTP status code in: {head}"))?;
	let parsed: serde_json::Value = serde_json::from_str(body_str)
		.map_err(|err| format!("invalid JSON body ({status_code}): {err} -> {body_str}"))?;
	Ok((status_code, parsed))
}

/// Spawns a real loopback `Server` instance with `--amcp` enabled on `127.0.0.1:0`.
fn spawn_loopback_server(
	token: &str,
	read_only: bool,
	policy: &EffectivePolicy,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
	let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
		.map_err(|err| format!("bind loopback failed: {err}"))?;
	listener
		.set_nonblocking(true)
		.map_err(|err| format!("set_nonblocking failed: {err}"))?;
	let addr = listener
		.local_addr()
		.map_err(|err| format!("local_addr failed: {err}"))?;
	let amcp = AmcpBridgeState::new(true, addr.to_string(), policy.clone())?;
	let server = Arc::new(Server {
		socket:        PathBuf::new(),
		token:         token.to_owned(),
		client:        Client::Dir(PathBuf::from(".")),
		allow_origin:  Vec::new(),
		access:        None,
		pending:       AtomicUsize::new(0),
		fonts:         fonts::Fonts::new(),
		read_only,
		workspace:     std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
		approver_role: None,
		approvals:     parking_lot::Mutex::new(Vec::new()),
		amcp,
	});
	let handle = aiden_os::io(aiden_thread::Qos::User).spawn(async move {
		let _ = accept(server, listener).await;
	});
	Ok((addr, handle))
}

/// Runs a zero-mock end-to-end live loopback TCP Pairling ↔ Aiden Studio
/// `amcp/v1` bridge demonstration and adversarial verification gauntlet.
pub fn run_live_bridge_demo(policy: &EffectivePolicy) -> Result<BridgeDemoReport, String> {
	let token = format!(
		"rbc-amcp-bridge-{}",
		generate_pairing_nonce().map_err(|e| e.to_string())?
	);
	let (addr, server_handle) = spawn_loopback_server(&token, false, policy)?;
	let (ro_addr, ro_handle) = spawn_loopback_server(&token, true, policy)?;

	let mobile_key = AmcpKeypair::generate().map_err(|e| e.to_string())?;
	let device_id = "pairling-ios26-secure-enclave";
	let mut checks = Vec::new();

	// 1. Fetch sovereign pairing URI from live HTTP endpoint.
	let (st_uri, uri_json) = send_loopback_http(addr, "GET", "/amcp/pair-uri", &token, None)?;
	let pairing_uri = uri_json["uri"].as_str().unwrap_or("").to_owned();
	let nonce = uri_json["nonce"].as_str().unwrap_or("").to_owned();
	let uri_parsed = PairingUri::parse(&pairing_uri, policy).is_ok();
	checks.push(BridgeDemoCheck {
		name:        String::from("pair_uri_live_http_200"),
		http_status: st_uri,
		passed:      st_uri == 200 && uri_parsed && !nonce.is_empty(),
		detail:      format!("GET /amcp/pair-uri -> {pairing_uri}"),
	});

	// 2. Complete Ed25519 challenge-response pairing as simulated Pairling iOS 26 client.
	let challenge_sig_b64 = mobile_key
		.sign_challenge(device_id, &nonce)
		.map_err(|e| e.to_string())?;
	let pair_req = PairRequest {
		device: DeviceIdentity {
			device_id:      device_id.to_owned(),
			public_key_b64: mobile_key.public_key_b64(),
			legal_entity:   String::from("CA-TOR"),
			persona_mask:   PersonaMask::all(),
			app_bundle_id:  String::from("dev.pairling.enterprise.amcp"),
		},
		nonce,
		challenge_sig_b64,
		pending_gates: Vec::new(),
	};
	let (st_pair, pair_json) = send_loopback_http(
		addr,
		"POST",
		"/amcp/pair",
		&token,
		Some(&serde_json::to_string(&pair_req).map_err(|e| e.to_string())?),
	)?;
	checks.push(BridgeDemoCheck {
		name:        String::from("pair_ed25519_challenge_http_200"),
		http_status: st_pair,
		passed:      st_pair == 200 && pair_json["paired"] == true,
		detail:      format!(
			"Paired {device_id} (fingerprint {})",
			pair_json["device_fingerprint"].as_str().unwrap_or("?")
		),
	});

	// 3. Face ID formal second-reviewer GateApprovalSigned (seq=1, HTTP 200).
	let gate_env = mobile_key
		.sign_envelope(
			1,
			device_id,
			"CA-TOR",
			"CA-TOR",
			AmcpPayload::GateApprovalSigned {
				intent_id:       DEFAULT_BRIDGE_INTENT_ID.to_owned(),
				gate_id:         DEFAULT_BRIDGE_GATE_ID.to_owned(),
				contract_sha256: DEFAULT_BRIDGE_CONTRACT_SHA.to_owned(),
				approver_email:  String::from("md.reviewer@rbc.com"),
				approved:        true,
				note:            Some(String::from("Face ID second-reviewer approval via Pairling AMCP")),
			},
		)
		.map_err(|e| e.to_string())?;
	let gate_body = serde_json::to_string(&gate_env).map_err(|e| e.to_string())?;
	let (st_gate, gate_json) =
		send_loopback_http(addr, "POST", "/amcp/frame", &token, Some(&gate_body))?;
	checks.push(BridgeDemoCheck {
		name:        String::from("faceid_gate_approval_http_200"),
		http_status: st_gate,
		passed:      st_gate == 200
			&& gate_json["accepted"] == true
			&& gate_json["event_type"] == "gate_approval_signed",
		detail:      gate_json["summary"].as_str().unwrap_or("gate approval").to_owned(),
	});

	// 4. 10-second VoiceWishPush using ZERO-DATA-BLUEPRINT across CA-TOR -> EU-FRA (seq=2, HTTP 200).
	let wish_env = mobile_key
		.sign_envelope(
			2,
			device_id,
			ZERO_DATA_ENTITY,
			"EU-FRA",
			AmcpPayload::VoiceWishPush {
				signal_ref: String::from("UK-GILT-5Y"),
				entity:     ZERO_DATA_ENTITY.to_owned(),
				transcript: String::from(
					"Generate sanitized zero-data retry latency spec for Frankfurt desk",
				),
				zero_data:  true,
			},
		)
		.map_err(|e| e.to_string())?;
	let (st_wish, wish_json) = send_loopback_http(
		addr,
		"POST",
		"/amcp/frame",
		&token,
		Some(&serde_json::to_string(&wish_env).map_err(|e| e.to_string())?),
	)?;
	checks.push(BridgeDemoCheck {
		name:        String::from("voice_wish_zero_data_http_200"),
		http_status: st_wish,
		passed:      st_wish == 200
			&& wish_json["accepted"] == true
			&& wish_json["event_type"] == "voice_wish_push",
		detail:      wish_json["summary"].as_str().unwrap_or("voice wish").to_owned(),
	});

	// 5. 1-second Desk KillSwitchCommand (seq=3, HTTP 200).
	let kill_env = mobile_key
		.sign_envelope(
			3,
			device_id,
			"CA-TOR",
			"CA-TOR",
			AmcpPayload::KillSwitchCommand {
				signal_id: String::from("CAD-PROV-10Y"),
				halt:      true,
				reason:    String::from("Mobile MD volatility kill-switch engagement"),
			},
		)
		.map_err(|e| e.to_string())?;
	let (st_kill, kill_json) = send_loopback_http(
		addr,
		"POST",
		"/amcp/frame",
		&token,
		Some(&serde_json::to_string(&kill_env).map_err(|e| e.to_string())?),
	)?;
	checks.push(BridgeDemoCheck {
		name:        String::from("desk_kill_switch_http_200"),
		http_status: st_kill,
		passed:      st_kill == 200
			&& kill_json["accepted"] == true
			&& kill_json["event_type"] == "kill_switch_command",
		detail:      kill_json["summary"].as_str().unwrap_or("kill-switch").to_owned(),
	});

	// 6. Adversarial: Replay exact seq=1 GateApprovalSigned frame -> HTTP 403 replay_detected.
	let (st_replay, replay_json) =
		send_loopback_http(addr, "POST", "/amcp/frame", &token, Some(&gate_body))?;
	checks.push(BridgeDemoCheck {
		name:        String::from("replay_attack_blocked_http_403"),
		http_status: st_replay,
		passed:      st_replay == 403 && replay_json["error"]["code"] == "replay_detected",
		detail:      replay_json["error"]["message"]
			.as_str()
			.unwrap_or("replay check")
			.to_owned(),
	});

	// 7. Adversarial: Cross-entity UK-LDN -> EU-FRA non-zero-data DLP -> HTTP 403 ring_fence_denied.
	let dlp_env = mobile_key
		.sign_envelope(
			4,
			device_id,
			"UK-LDN",
			"EU-FRA",
			AmcpPayload::VoiceWishPush {
				signal_ref: String::from("UK-GILT-5Y"),
				entity:     String::from("UK-LDN"),
				transcript: String::from("Export Thames LP UK client notional to Frankfurt"),
				zero_data:  false,
			},
		)
		.map_err(|e| e.to_string())?;
	let (st_dlp, dlp_json) = send_loopback_http(
		addr,
		"POST",
		"/amcp/frame",
		&token,
		Some(&serde_json::to_string(&dlp_env).map_err(|e| e.to_string())?),
	)?;
	checks.push(BridgeDemoCheck {
		name:        String::from("cross_entity_dlp_blocked_http_403"),
		http_status: st_dlp,
		passed:      st_dlp == 403 && dlp_json["error"]["code"] == "ring_fence_denied",
		detail:      dlp_json["error"]["message"]
			.as_str()
			.unwrap_or("ring-fence DLP")
			.to_owned(),
	});

	// 8. Adversarial: Author self-approval attempt -> HTTP 403 self_approval_blocked.
	let self_env = mobile_key
		.sign_envelope(
			5,
			device_id,
			"CA-TOR",
			"CA-TOR",
			AmcpPayload::GateApprovalSigned {
				intent_id:       DEFAULT_BRIDGE_INTENT_ID.to_owned(),
				gate_id:         DEFAULT_BRIDGE_GATE_ID.to_owned(),
				contract_sha256: DEFAULT_BRIDGE_CONTRACT_SHA.to_owned(),
				approver_email:  DEFAULT_BRIDGE_AUTHOR_EMAIL.to_owned(),
				approved:        true,
				note:            Some(String::from("Attempted author self-approval")),
			},
		)
		.map_err(|e| e.to_string())?;
	let (st_self, self_json) = send_loopback_http(
		addr,
		"POST",
		"/amcp/frame",
		&token,
		Some(&serde_json::to_string(&self_env).map_err(|e| e.to_string())?),
	)?;
	checks.push(BridgeDemoCheck {
		name:        String::from("self_approval_blocked_http_403"),
		http_status: st_self,
		passed:      st_self == 403 && self_json["error"]["code"] == "self_approval_blocked",
		detail:      self_json["error"]["message"]
			.as_str()
			.unwrap_or("self-approval guard")
			.to_owned(),
	});

	// 9. Verify live /amcp/status audit ledger reconciliation.
	let (st_status, status_json) = send_loopback_http(addr, "GET", "/amcp/status", &token, None)?;
	let accepted_events = status_json["accepted_events"]
		.as_array()
		.map_or(0, Vec::len);
	let rejected_count = status_json["rejected_count"]
		.as_u64()
		.map_or(0, |n| n as usize);
	let paired_count = status_json["paired_devices"]
		.as_array()
		.map_or(0, Vec::len);
	checks.push(BridgeDemoCheck {
		name:        String::from("status_audit_reconciled_http_200"),
		http_status: st_status,
		passed:      st_status == 200
			&& paired_count == 1
			&& accepted_events == 3
			&& rejected_count == 3,
		detail:      format!(
			"paired_devices={paired_count}, accepted_events={accepted_events}, \
			 rejected_count={rejected_count}"
		),
	});

	// 10. Verify --view Executive Observer mode fails closed (HTTP 403) on POST /amcp/frame.
	let (st_ro_uri, _) = send_loopback_http(ro_addr, "GET", "/amcp/pair-uri", &token, None)?;
	let (st_ro_post, ro_post_json) =
		send_loopback_http(ro_addr, "POST", "/amcp/frame", &token, Some(&gate_body))?;
	checks.push(BridgeDemoCheck {
		name:        String::from("view_mode_fails_closed_http_403"),
		http_status: st_ro_post,
		passed:      st_ro_uri == 200
			&& st_ro_post == 403
			&& ro_post_json["error"]["code"] == "read_only_observer",
		detail:      format!(
			"--view GET /amcp/pair-uri -> {st_ro_uri}, POST /amcp/frame -> {st_ro_post} ({})",
			ro_post_json["error"]["code"].as_str().unwrap_or("?")
		),
	});

	server_handle.abort();
	ro_handle.abort();

	let all_passed = checks.iter().all(|c| c.passed);
	Ok(BridgeDemoReport {
		protocol: PROTOCOL_VERSION.to_owned(),
		endpoint: addr.to_string(),
		mobile_device: device_id.to_owned(),
		pairing_uri,
		all_passed,
		accepted_events,
		rejected_count,
		checks,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn live_loopback_pairling_amcp_bridge_passes_all_ten_zero_mock_checks() {
		let policy = crate::policy::current();
		let report = run_live_bridge_demo(&policy).expect("live bridge demo runs");
		assert!(
			report.all_passed,
			"expected all 10 live AMCP bridge checks to pass: {:#?}",
			report.checks
		);
		assert_eq!(report.checks.len(), 10);
		assert_eq!(report.accepted_events, 3);
		assert_eq!(report.rejected_count, 3);
	}
}
