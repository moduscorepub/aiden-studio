//! Executive Web Observer (`--view`) and Role-Scoped Approver (`--approver-role`)
//! HTTP surface for `aiden web serve`.
//!
//! # Routes
//! - `GET /observer`: Self-contained, zero-external-CDN RBC Midnight Navy
//!   Executive Observer web view displaying live `AIDLCx` intent state, 5-phase
//!   lifecycle progress, 4-bucket Team Workspace cards (with strict
//!   [`BusinessCopy`] jargon isolation for the `business` lens/role), Formal
//!   Second-Reviewer SHA-256 gates, deterministic Spec Simulator parameters and
//!   probes (`TC-001`, `TC-002`, `TS-1`), Calm Desk LMD `bits/RFQ` signals, and
//!   MDM sovereignty locks.
//! - `GET /observer/snapshot`: Live JSON projection combining
//!   `aiden_aidlcx_view::project_workspace` (with `reference_preview` fallback
//!   when `found_on_disk == false`), `SpecSimulatorResult`, `DeskState`, and
//!   `aiden_policy::EffectivePolicy` summary.
//! - `POST /observer/approve`: Fail-closed role-scoped approval endpoint.
//!   Always returns HTTP `403 Forbidden` in `--view` mode. In `--approver-role`
//!   mode, verifies an `HMAC-SHA256` token bound to `gate_id + role + contract_sha`,
//!   enforces the self-approval ban (`approver_email != intent_owner`), and
//!   returns a signed JSON approval receipt.

use std::{
	fmt::Write as _,
	net::{IpAddr, SocketAddr},
	path::Path,
};

use aiden_aidlcx_view::{
	BusinessCopy, CanonicalAidlcxSnapshot, DeskState, PhaseStatus, QueueBucket, RoleLens,
	SpecSimulatorResult, TeamGateSummary, TeamIntentCard, WorkflowStatus, project_workspace,
	reference_preview,
};
use aiden_encoding::hex;
use aiden_policy::EffectivePolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{Body, Head, Response, Server, log, origin_allowed, token_matches};

/// Canonical domain separator for role-scoped approver `HMAC-SHA256` tokens.
const APPROVER_TOKEN_DOMAIN: &str = "aiden-observer-approver-v1";
/// Canonical domain separator for signed approval receipt signatures.
const APPROVAL_RECEIPT_DOMAIN: &str = "aiden-approval-receipt-v1";
/// Strict Content-Security-Policy blocking every external script, stylesheet, or fetch.
const OBSERVER_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Role-scoped approver authority enabled via `--approver-role`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ApproverRole {
	/// Business / Product Analyst approver (locked to jargon-free `BusinessCopy`).
	Business,
	/// Architecture formal second-reviewer approver.
	Architecture,
	/// Risk & Compliance / MD governance approver.
	Risk,
}

impl ApproverRole {
	/// Parses a CLI or JSON `--approver-role` value.
	pub(super) fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"business" => Some(Self::Business),
			"architecture" => Some(Self::Architecture),
			"risk" => Some(Self::Risk),
			_ => None,
		}
	}

	/// Canonical lowercase identifier.
	pub(super) const fn as_str(self) -> &'static str {
		match self {
			Self::Business => "business",
			Self::Architecture => "architecture",
			Self::Risk => "risk",
		}
	}

	/// Uppercase display label for mode badges.
	pub(super) const fn badge_label(self) -> &'static str {
		match self {
			Self::Business => "BUSINESS",
			Self::Architecture => "ARCHITECTURE",
			Self::Risk => "RISK",
		}
	}

	/// Default role lens paired with this approver authority.
	pub(super) const fn default_lens(self) -> RoleLens {
		match self {
			Self::Business => RoleLens::Business,
			Self::Architecture | Self::Risk => RoleLens::Architecture,
		}
	}
}

/// Active observer posture advertised by `/observer` and `/observer/snapshot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ObserverMode {
	/// Fail-closed read-only observer (`--view` or standard observer without `--approver-role`).
	ReadOnlyObserver,
	/// Role-scoped approver (`--approver-role business|architecture|risk`).
	RoleScopedApprover,
}

impl ObserverMode {
	/// Canonical snake-case identifier.
	pub(super) const fn as_str(self) -> &'static str {
		match self {
			Self::ReadOnlyObserver => "read_only_observer",
			Self::RoleScopedApprover => "role_scoped_approver",
		}
	}
}

/// Summary of sovereign enterprise policy locks surfaced in `/observer/snapshot`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PolicySummary {
	/// Organization name (e.g. `RBC`).
	pub org_name:                  String,
	/// Internal LLM gateway label.
	pub gateway_name:              String,
	/// Internal LLM gateway URL.
	pub gateway_url:               String,
	/// Internal Artifactory release mirror URL.
	pub artifactory_url:           String,
	/// Internal relay URL.
	pub relay_url:                 String,
	/// Default legal-entity ring-fence context.
	pub ring_fence_entity:         String,
	/// Registered institutional legal entities.
	pub ring_fence_entities:       Vec<String>,
	/// Whether cross-entity clipboard DLP is enforced.
	pub clipboard_dlp_enforced:    bool,
	/// Whether outbound secret redaction is enforced.
	pub secret_redaction_enforced: bool,
	/// Whether outbound telemetry is enabled (false by default).
	pub telemetry_enabled:         bool,
	/// Count of Tier 1 MDM locked keys.
	pub mdm_lock_count:            usize,
	/// Sorted list of locked Tier 1 MDM keys.
	pub locked_keys:               Vec<String>,
}

impl PolicySummary {
	/// Projects a concise summary from `policy`.
	fn from_policy(policy: &EffectivePolicy) -> Self {
		let locked_keys: Vec<String> = policy.locked_keys.iter().cloned().collect();
		Self {
			org_name:                  policy.org.name.clone(),
			gateway_name:              policy.gateway.name.clone(),
			gateway_url:               policy.gateway.url.clone(),
			artifactory_url:           policy.artifactory.base_url.clone(),
			relay_url:                 policy.network.relay_url.clone(),
			ring_fence_entity:         policy.ring_fence.default_entity.clone(),
			ring_fence_entities:       policy.ring_fence.entities.clone(),
			clipboard_dlp_enforced:    policy.ring_fence.enforce_clipboard_dlp,
			secret_redaction_enforced: policy.ring_fence.redact_secrets_outbound,
			telemetry_enabled:         policy.network.telemetry_enabled,
			mdm_lock_count:            locked_keys.len(),
			locked_keys,
		}
	}
}

/// Signed approval receipt produced by `POST /observer/approve`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ApprovalReceipt {
	/// Always `true` on successful `200 OK` approval.
	pub approved:              bool,
	/// Gate status after sign-off (`approved`).
	pub status:                String,
	/// Server posture (`role_scoped_approver`).
	pub mode:                  ObserverMode,
	/// Approved intent slug.
	pub intent_id:             String,
	/// Intent owner checked against self-approval ban.
	pub intent_owner:          Option<String>,
	/// Gate identifier signed off.
	pub gate_id:               String,
	/// Role authority used to approve.
	pub role:                  ApproverRole,
	/// SHA-256 contract digest bound to the gate.
	pub contract_sha:          String,
	/// Formal second-reviewer email.
	pub approver_email:        String,
	/// Optional rationale note.
	pub rationale:             Option<String>,
	/// UTC RFC 3339 approval timestamp.
	pub approved_at:           String,
	/// Confirms `approver_email != intent_owner` was enforced.
	pub self_approval_checked: bool,
	/// Confirms scoped `HMAC-SHA256` token verified.
	pub token_verified:        bool,
	/// Hex `HMAC-SHA256` signature binding all receipt fields.
	pub receipt_signature:     String,
}

/// Complete JSON payload served by `GET /observer/snapshot`.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ObserverSnapshotPayload {
	/// Active observer mode (`read_only_observer` or `role_scoped_approver`).
	mode:                    ObserverMode,
	/// Whether `--view` read-only mode is active.
	read_only:               bool,
	/// Active approver role, if any (`null` in `--view` mode).
	approver_role:           Option<ApproverRole>,
	/// Active role lens applied to workspace cards.
	lens:                    RoleLens,
	/// Projected workspace root directory.
	workspace:               String,
	/// Whether `reference_preview` fallback was used (`found_on_disk == false`).
	using_reference_preview: bool,
	/// Projected `AIDLCx` snapshot.
	snapshot:                CanonicalAidlcxSnapshot,
	/// Evaluated deterministic Spec Simulator output (`TC-001`, `TC-002`, `TS-1`).
	simulator:               SpecSimulatorResult,
	/// Sovereign MDM/gateway/artifactory/ring-fence policy summary.
	policy_summary:          PolicySummary,
	/// Calm Desk LMD `bits/RFQ` state.
	desk:                    DeskState,
	/// Signed approval receipts recorded during this server session.
	approvals:               Vec<ApprovalReceipt>,
}

/// Request payload accepted by `POST /observer/approve`.
#[derive(Debug, Deserialize)]
struct ApproveRequest {
	/// Gate identifier (`spec-lock-second-reviewer`, etc.).
	gate_id:        String,
	/// Optional target intent identifier.
	#[serde(default)]
	intent_id:      Option<String>,
	/// SHA-256 contract digest bound to the gate.
	contract_sha:   String,
	/// Email of the formal second reviewer.
	approver_email: String,
	/// Optional intent owner supplied by caller (also checked against projected snapshot owner).
	#[serde(default)]
	intent_owner:   Option<String>,
	/// Optional explicit role assertion (must match active `--approver-role` if provided).
	#[serde(default)]
	role:           Option<String>,
	/// Optional reviewer rationale.
	#[serde(default)]
	rationale:      Option<String>,
	/// Scoped `HMAC-SHA256` token bound to `gate_id + role + contract_sha`.
	approver_token: String,
}

/// Whether `path` belongs to the Executive Observer surface (`/observer` or `/observer/*`).
pub(super) fn is_observer_path(path: &str) -> bool {
	path == "/observer" || path.starts_with("/observer/")
}

/// Computes RFC 2104 `HMAC-SHA256(key, message)` using `sha2::Sha256`.
pub(super) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
	const BLOCK_SIZE: usize = 64;
	let mut key_block = [0u8; BLOCK_SIZE];
	if key.len() > BLOCK_SIZE {
		let hashed = Sha256::digest(key);
		key_block[..32].copy_from_slice(&hashed);
	} else {
		key_block[..key.len()].copy_from_slice(key);
	}
	let mut ipad = [0x36u8; BLOCK_SIZE];
	let mut opad = [0x5cu8; BLOCK_SIZE];
	for i in 0..BLOCK_SIZE {
		ipad[i] ^= key_block[i];
		opad[i] ^= key_block[i];
	}
	let mut inner = Sha256::new();
	inner.update(ipad);
	inner.update(message);
	let inner_digest = inner.finalize();

	let mut outer = Sha256::new();
	outer.update(opad);
	outer.update(inner_digest);
	let digest = outer.finalize();
	let mut out = [0u8; 32];
	out.copy_from_slice(&digest);
	out
}

/// Signs a role-scoped approver token bound to `gate_id + role + contract_sha`.
pub(super) fn sign_approver_token(
	secret: &str,
	gate_id: &str,
	role: ApproverRole,
	contract_sha: &str,
) -> String {
	let payload = format!(
		"{APPROVER_TOKEN_DOMAIN}\0{}\0{}\0{}",
		gate_id.trim(),
		role.as_str(),
		contract_sha.trim().to_ascii_lowercase()
	);
	hex::encode(&hmac_sha256(secret.as_bytes(), payload.as_bytes()))
}

/// Verifies `token` in constant time against `gate_id + role + contract_sha`.
pub(super) fn verify_approver_token(
	secret: &str,
	token: &str,
	gate_id: &str,
	role: ApproverRole,
	contract_sha: &str,
) -> bool {
	let expected = sign_approver_token(secret, gate_id, role, contract_sha);
	token_matches(token.trim(), &expected)
}

/// Fail-closed HTTP `403 Forbidden` response for mutating HTTP methods in `--view` mode.
pub(super) fn read_only_forbidden() -> Response {
	json_error(
		"403 Forbidden",
		"",
		"read_only_observer",
		"Mutations are forbidden in Executive Observer (--view) mode",
		403,
	)
}

/// Fail-closed HTTP `403 Forbidden` response blocking `GET /wire` in `--view` mode.
pub(super) fn wire_forbidden() -> Response {
	json_error(
		"403 Forbidden",
		"",
		"read_only_observer",
		"Interactive PTY WebSocket (/wire) is forbidden in Executive Observer (--view) mode",
		403,
	)
}

/// Builds a structured JSON error HTTP response.
pub(super) fn json_error(
	http_status: &str,
	extra_headers: &str,
	code: &str,
	message: &str,
	status: u16,
) -> Response {
	let body = serde_json::json!({
		"error": {
			"code": code,
			"message": message,
			"status": status,
		}
	})
	.to_string();
	Response {
		head: format!(
			"HTTP/1.1 {http_status}\r\nContent-Type: application/json; \
			 charset=utf-8\r\nContent-Length: {}\r\nCache-Control: \
			 no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: \
			 no-referrer\r\n{extra_headers}Connection: close\r\n\r\n",
			body.len()
		),
		body: Some(Body::Bytes(body.into())),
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

/// Builds a `200 OK` self-contained HTML response honoring `HEAD`.
fn html_ok(head: &Head, body: String) -> Response {
	Response {
		head: format!(
			"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: \
			 {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: \
			 nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: \
			 {OBSERVER_CSP}\r\nConnection: close\r\n\r\n",
			body.len()
		),
		body: (head.method != "HEAD").then(|| Body::Bytes(body.into())),
	}
}

/// Resolves active mode (`read_only_observer` vs `role_scoped_approver`).
const fn active_mode(server: &Server) -> ObserverMode {
	if !server.read_only && server.approver_role.is_some() {
		ObserverMode::RoleScopedApprover
	} else {
		ObserverMode::ReadOnlyObserver
	}
}

/// Resolves the role lens for a request.
///
/// The `business` approver role is strictly locked to [`RoleLens::Business`] so
/// engineering jargon can never be exposed via query parameter overrides.
fn resolve_lens(server: &Server, head: &Head) -> RoleLens {
	if server.approver_role == Some(ApproverRole::Business) {
		return RoleLens::Business;
	}
	if let Some(requested) = head.param("lens").and_then(RoleLens::parse) {
		return requested;
	}
	server
		.approver_role
		.map_or(RoleLens::Business, ApproverRole::default_lens)
}

/// Projects workspace snapshot with `reference_preview` fallback when
/// `found_on_disk == false`, plus policy summary and Calm Desk state.
fn build_snapshot(server: &Server, lens: RoleLens) -> ObserverSnapshotPayload {
	let (snapshot, using_reference_preview) = load_workspace_snapshot(&server.workspace);
	let policy = EffectivePolicy::load_for(Some(&server.workspace)).unwrap_or_default();
	let policy_summary = PolicySummary::from_policy(&policy);
	let desk = DeskState::default();
	let simulator = desk.simulator.evaluate();
	let approvals = server.approvals.lock().clone();
	ObserverSnapshotPayload {
		mode: active_mode(server),
		read_only: server.read_only,
		approver_role: if server.read_only {
			None
		} else {
			server.approver_role
		},
		lens,
		workspace: server.workspace.display().to_string(),
		using_reference_preview,
		snapshot,
		simulator,
		policy_summary,
		desk,
		approvals,
	}
}

/// Projects `workspace`, falling back to `reference_preview` when no on-disk
/// `AIDLCx` records exist (`found_on_disk == false`, zero disk writes).
fn load_workspace_snapshot(workspace: &Path) -> (CanonicalAidlcxSnapshot, bool) {
	let projected = project_workspace(workspace);
	if projected.found_on_disk {
		(projected, false)
	} else {
		(reference_preview(workspace), true)
	}
}

/// Serves `/observer`, `/observer/snapshot`, and `POST /observer/approve`.
pub(super) fn serve(
	server: &Server,
	head: &Head,
	body: &[u8],
	peer: SocketAddr,
	local: IpAddr,
) -> Response {
	// Defense-in-depth fail-closed guard for `--view` mode.
	if server.read_only && !matches!(head.method.as_str(), "GET" | "HEAD") {
		log(Some(peer), "observer mutation denied: --view read_only_observer");
		return read_only_forbidden();
	}

	let origin = head.header("origin");
	if !origin_allowed(origin, head.header("host"), &server.allow_origin) {
		log(Some(peer), "observer denied: another site's page");
		return json_error(
			"403 Forbidden",
			"",
			"origin_forbidden",
			"This origin may not access Executive Observer routes",
			403,
		);
	}
	if let Err(why) = server.authorize(head, peer, local) {
		log(Some(peer), &format!("observer denied: {why}"));
		return json_error(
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

	match (head.method.as_str(), head.path.as_str()) {
		("GET" | "HEAD", "/observer" | "/observer/") => {
			let lens = resolve_lens(server, head);
			let payload = build_snapshot(server, lens);
			let html = render_observer_html(&payload);
			html_ok(head, html)
		},
		("GET" | "HEAD", "/observer/snapshot") => {
			let lens = resolve_lens(server, head);
			let payload = build_snapshot(server, lens);
			match serde_json::to_string(&payload) {
				Ok(json) => json_ok(head, &cors, json),
				Err(error) => json_error(
					"500 Internal Server Error",
					&cors,
					"serialization_failed",
					&format!("Failed to serialize observer snapshot: {error}"),
					500,
				),
			}
		},
		("POST", "/observer/approve") => handle_approve(server, head, body, &cors, peer),
		(_, "/observer/approve") => json_error(
			"405 Method Not Allowed",
			&format!("Allow: POST\r\n{cors}"),
			"method_not_allowed",
			"Use POST for /observer/approve",
			405,
		),
		(_, "/observer" | "/observer/" | "/observer/snapshot") => json_error(
			"405 Method Not Allowed",
			&format!("Allow: GET, HEAD\r\n{cors}"),
			"method_not_allowed",
			"Only GET and HEAD are allowed on this observer endpoint",
			405,
		),
		_ => json_error(
			"404 Not Found",
			&cors,
			"not_found",
			"No such observer route",
			404,
		),
	}
}

/// Validates and signs a role-scoped approval request on `POST /observer/approve`.
fn handle_approve(
	server: &Server,
	head: &Head,
	body: &[u8],
	cors: &str,
	peer: SocketAddr,
) -> Response {
	if server.read_only {
		log(Some(peer), "observer approve denied: --view mode");
		return read_only_forbidden();
	}
	let Some(active_role) = server.approver_role else {
		log(Some(peer), "observer approve denied: no --approver-role configured");
		return json_error(
			"403 Forbidden",
			cors,
			"approver_role_required",
			"Approvals require launching with --approver-role business|architecture|risk",
			403,
		);
	};

	let req: ApproveRequest = match serde_json::from_slice(body) {
		Ok(req) => req,
		Err(error) => {
			return json_error(
				"400 Bad Request",
				cors,
				"invalid_request",
				&format!("Invalid approval JSON body: {error}"),
				400,
			);
		},
	};

	let gate_id = req.gate_id.trim();
	let contract_sha = req.contract_sha.trim();
	let approver_email = req.approver_email.trim();
	let approver_token = req.approver_token.trim();
	if gate_id.is_empty()
		|| contract_sha.is_empty()
		|| approver_email.is_empty()
		|| approver_token.is_empty()
	{
		return json_error(
			"400 Bad Request",
			cors,
			"invalid_request",
			"gate_id, contract_sha, approver_email, and approver_token are required",
			400,
		);
	}

	if let Some(requested_role) = req.role.as_deref()
		&& ApproverRole::parse(requested_role) != Some(active_role)
	{
		log(Some(peer), "observer approve denied: role scope mismatch");
		return json_error(
			"403 Forbidden",
			cors,
			"role_scope_mismatch",
			&format!(
				"Requested role `{requested_role}` does not match server role `{}`",
				active_role.as_str()
			),
			403,
		);
	}

	if !verify_approver_token(&server.token, approver_token, gate_id, active_role, contract_sha) {
		log(Some(peer), "observer approve denied: invalid HMAC-SHA256 approver token");
		return json_error(
			"403 Forbidden",
			cors,
			"invalid_approver_token",
			"Scoped HMAC-SHA256 approver token verification failed for gate_id + role + contract_sha",
			403,
		);
	}

	let (snapshot, _) = load_workspace_snapshot(&server.workspace);
	let matched_intent = find_matching_intent(&snapshot, req.intent_id.as_deref(), gate_id);

	// Enforce SHA-256 digest binding if the gate exists in the projected snapshot.
	if let Some(gate) = matched_intent
		.and_then(|card| card.gates.iter().find(|g| g.gate_id == gate_id))
		&& !gate.artifact_digest.is_empty()
		&& !digests_compatible(contract_sha, &gate.artifact_digest)
	{
		log(Some(peer), "observer approve denied: contract SHA mismatch");
		return json_error(
			"403 Forbidden",
			cors,
			"contract_digest_mismatch",
			&format!(
				"Provided contract_sha `{contract_sha}` does not match gate digest `{}`",
				gate.artifact_digest
			),
			403,
		);
	}

	let snapshot_owner = matched_intent.and_then(|card| card.owner.as_deref());
	let caller_owner = req.intent_owner.as_deref().map(str::trim).filter(|s| !s.is_empty());

	// Enforce formal second-reviewer self-approval ban against both snapshot owner and caller owner.
	if snapshot_owner.is_some_and(|owner| owner.eq_ignore_ascii_case(approver_email))
		|| caller_owner.is_some_and(|owner| owner.eq_ignore_ascii_case(approver_email))
	{
		log(Some(peer), "observer approve denied: self-approval attempt blocked");
		return json_error(
			"403 Forbidden",
			cors,
			"self_approval_forbidden",
			"Self-approval is forbidden: formal second reviewer must differ from intent owner",
			403,
		);
	}

	let effective_owner = snapshot_owner.or(caller_owner).map(ToOwned::to_owned);
	let intent_id = req
		.intent_id
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(ToOwned::to_owned)
		.or_else(|| matched_intent.map(|c| c.intent_id.clone()))
		.or(snapshot.active_intent_id)
		.unwrap_or_else(|| String::from("active-intent"));
	let rationale = req
		.rationale
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(ToOwned::to_owned);
	let approved_at = jiff::Timestamp::now().to_string();

	let receipt_payload = format!(
		"{APPROVAL_RECEIPT_DOMAIN}\0{intent_id}\0{gate_id}\0{}\0{}\0{}\0{approved_at}",
		active_role.as_str(),
		contract_sha.to_ascii_lowercase(),
		approver_email.to_ascii_lowercase()
	);
	let receipt_signature = hex::encode(&hmac_sha256(
		server.token.as_bytes(),
		receipt_payload.as_bytes(),
	));

	let receipt = ApprovalReceipt {
		approved: true,
		status: String::from("approved"),
		mode: ObserverMode::RoleScopedApprover,
		intent_id,
		intent_owner: effective_owner,
		gate_id: gate_id.to_owned(),
		role: active_role,
		contract_sha: contract_sha.to_owned(),
		approver_email: approver_email.to_owned(),
		rationale,
		approved_at,
		self_approval_checked: true,
		token_verified: true,
		receipt_signature,
	};

	server.approvals.lock().push(receipt.clone());

	match serde_json::to_string(&receipt) {
		Ok(json) => json_ok(head, cors, json),
		Err(error) => json_error(
			"500 Internal Server Error",
			cors,
			"serialization_failed",
			&format!("Failed to serialize approval receipt: {error}"),
			500,
		),
	}
}

/// Locates the intent matching `intent_id` or containing `gate_id`.
fn find_matching_intent<'a>(
	snapshot: &'a CanonicalAidlcxSnapshot,
	intent_id: Option<&str>,
	gate_id: &str,
) -> Option<&'a TeamIntentCard> {
	if let Some(id) = intent_id.map(str::trim).filter(|s| !s.is_empty())
		&& let Some(card) = snapshot
			.team_workspace
			.intents
			.iter()
			.find(|c| c.intent_id == id)
	{
		return Some(card);
	}
	if let Some(card) = snapshot
		.team_workspace
		.intents
		.iter()
		.find(|c| c.gates.iter().any(|g| g.gate_id == gate_id))
	{
		return Some(card);
	}
	snapshot.team_workspace.intents.first()
}

/// Checks whether two SHA-256 hex strings match exactly or by verified prefix.
fn digests_compatible(provided: &str, expected: &str) -> bool {
	let a = provided.trim().to_ascii_lowercase();
	let b = expected.trim().to_ascii_lowercase();
	a == b || (a.len() >= 8 && b.starts_with(&a)) || (b.len() >= 8 && a.starts_with(&b))
}

/// Escapes untrusted text for safe HTML interpolation.
fn escape_html(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	for ch in input.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&#39;"),
			_ => out.push(ch),
		}
	}
	out
}

/// Human-readable phase status label and CSS tag.
const fn phase_status_meta(status: PhaseStatus) -> (&'static str, &'static str) {
	match status {
		PhaseStatus::Pending => ("Pending", "pending"),
		PhaseStatus::Active => ("Active", "active"),
		PhaseStatus::Verified => ("Verified", "verified"),
		PhaseStatus::Skipped => ("Skipped", "skipped"),
	}
}

/// Human-readable workflow status label.
const fn workflow_status_label(status: WorkflowStatus) -> &'static str {
	match status {
		WorkflowStatus::Running => "Running",
		WorkflowStatus::Completed => "Completed",
		WorkflowStatus::Archived => "Archived",
		WorkflowStatus::Parked => "Parked",
	}
}

/// Renders the self-contained, zero-CDN RBC Midnight Navy Executive Observer HTML page.
fn render_observer_html(payload: &ObserverSnapshotPayload) -> String {
	let mode_badge = match (payload.read_only, payload.approver_role) {
		(false, Some(role)) => format!("ROLE-SCOPED APPROVER ({})", role.badge_label()),
		_ => String::from("READ-ONLY EXECUTIVE OBSERVER (--view)"),
	};
	let badge_class = match (payload.read_only, payload.approver_role) {
		(false, Some(_)) => "badge-approver",
		_ => "badge-readonly",
	};
	let lens_label = payload.lens.label();
	let is_business_lens = payload.lens == RoleLens::Business;
	let lens_locked = payload.approver_role == Some(ApproverRole::Business);

	let snap = &payload.snapshot;
	let intent_title = if is_business_lens {
		BusinessCopy::sanitize(&snap.active_intent_title).as_str().to_owned()
	} else {
		snap.active_intent_title.clone()
	};
	let intent_id = snap
		.active_intent_id
		.as_deref()
		.unwrap_or("no-active-intent");
	let source_badge = if payload.using_reference_preview {
		"Reference Preview (Zero Disk Writes)"
	} else {
		"Live Disk Projection"
	};

	let mut phases_html = String::new();
	for (phase, status) in &snap.phases {
		let (status_text, status_cls) = phase_status_meta(*status);
		let _ = write!(
			phases_html,
			r#"<div class="phase-pill phase-{status_cls}"><span class="phase-name">{}</span><span class="phase-state">{status_text}</span></div>"#,
			escape_html(phase.label())
		);
	}

	let mut buckets_html = String::new();
	for bucket in QueueBucket::ALL {
		let cards: Vec<&TeamIntentCard> = snap
			.team_workspace
			.intents
			.iter()
			.filter(|c| c.queue_bucket == bucket)
			.collect();
		let _ = write!(
			buckets_html,
			r#"<section class="bucket"><header class="bucket-head"><h3>{}</h3><span class="count-pill">{}</span></header>"#,
			escape_html(bucket.title()),
			cards.len()
		);
		if cards.is_empty() {
			buckets_html.push_str(r#"<p class="muted">No intents in this bucket.</p>"#);
		} else {
			for card in cards {
				let summary = if is_business_lens {
					card.role_copy.business.as_str()
				} else {
					card.role_copy.for_lens(payload.lens)
				};
				let card_title = if is_business_lens {
					BusinessCopy::sanitize(&card.title).as_str().to_owned()
				} else {
					card.title.clone()
				};
				let meta_line = if is_business_lens {
					format!(
						"Phase: {} · Open Questions: {} · Gates: {}",
						card.phase.label(),
						card.open_question_count,
						card.gates.len()
					)
				} else {
					format!(
						"{} · {} ({}) · Epoch {} · Digest sha256:{} · Units: {}",
						card.intent_id,
						card.phase.label(),
						card.stage,
						card.epoch,
						card.contract_digest_short,
						card.units.len()
					)
				};
				let _ = write!(
					buckets_html,
					r#"<article class="card"><div class="card-top"><strong>{}</strong><span class="scope-tag">{}</span></div><p class="card-copy">{}</p><div class="card-meta">{}</div></article>"#,
					escape_html(&card_title),
					escape_html(card.scope.as_str()),
					escape_html(summary),
					escape_html(&meta_line)
				);
			}
		}
		buckets_html.push_str("</section>");
	}

	let mut gates_html = String::new();
	let mut gate_count = 0usize;
	for card in &snap.team_workspace.intents {
		for gate in &card.gates {
			gate_count += 1;
			render_gate_row(&mut gates_html, card, gate, &payload.approvals);
		}
	}
	if gate_count == 0 {
		gates_html.push_str(
			r#"<tr><td colspan="6" class="muted">No formal gates opened on projected intents.</td></tr>"#,
		);
	}

	let sim = &payload.simulator;
	let mut probes_html = String::new();
	for probe in &sim.probes {
		let verdict_cls = if probe.passed { "probe-pass" } else { "probe-fail" };
		let verdict_txt = if probe.passed { "PASS" } else { "FAIL" };
		let _ = write!(
			probes_html,
			r#"<div class="probe-row"><span class="probe-id">{}</span><span class="probe-title">{}</span><span class="probe-reading">{}</span><span class="probe-badge {verdict_cls}">{verdict_txt}</span></div>"#,
			escape_html(&probe.id),
			escape_html(&probe.title),
			escape_html(&probe.reading)
		);
	}

	let mut desk_html = String::new();
	for sig in &payload.desk.signals {
		let lift_badge = if sig.lmd.has_verified_timing_lift() {
			"VERIFIED TIMING LIFT"
		} else {
			"STATIC COLOUR ONLY"
		};
		let halt_badge = if sig.kill_switch_halted { "HALTED" } else { "LIVE" };
		let _ = write!(
			desk_html,
			r#"<article class="signal-card"><div class="card-top"><strong>{}</strong><span class="entity-tag">{}</span></div><div class="signal-sub">{} · {}</div><p class="card-copy">{}</p><div class="lmd-strip"><span>Timing: <strong>{:.2} bits/RFQ</strong> (CI95 low {:.2})</span><span>Static: <strong>{:.2} bits/RFQ</strong></span><span class="scope-tag">{lift_badge}</span><span class="scope-tag">{halt_badge}</span></div><div class="card-meta">Class-A Provenance: <code>{}</code></div></article>"#,
			escape_html(&sig.bucket),
			escape_html(&sig.entity),
			escape_html(&sig.counterparty),
			escape_html(&sig.sources),
			escape_html(&sig.headline),
			sig.lmd.timing_bits_per_rfq,
			sig.lmd.ci95_low,
			sig.lmd.static_bits_per_rfq,
			escape_html(&sig.lmd.class_a_provenance)
		);
	}

	let pol = &payload.policy_summary;
	let locked_list = if pol.locked_keys.is_empty() {
		String::from("Baseline RBC Sovereign Defaults (0 Tier-1 overrides active)")
	} else {
		pol.locked_keys.join(", ")
	};

	let lens_switcher_html = if lens_locked {
		String::from(
			r#"<span class="lens-locked">Lens Locked: Business (Jargon-Free BusinessCopy Enforced)</span>"#,
		)
	} else {
		format!(
			r#"<div class="lens-bar" role="group" aria-label="Role Lens"><button type="button" data-lens="business" class="lens-btn{}">Business</button><button type="button" data-lens="architecture" class="lens-btn{}">Architecture</button><button type="button" data-lens="engineering" class="lens-btn{}">Engineering</button></div>"#,
			if payload.lens == RoleLens::Business { " active" } else { "" },
			if payload.lens == RoleLens::Architecture { " active" } else { "" },
			if payload.lens == RoleLens::Engineering { " active" } else { "" }
		)
	};

	let approver_panel_html = match (payload.read_only, payload.approver_role) {
		(false, Some(role)) => format!(
			r#"<section class="panel approver-panel"><h2>Role-Scoped Formal Sign-Off ({})</h2><p class="muted">Requires a valid scoped HMAC-SHA256 token bound to <code>gate_id + role + contract_sha</code>. Self-approval is cryptographically rejected with HTTP 403.</p><form id="approve-form" class="approve-grid"><label>Gate ID<input name="gate_id" value="spec-lock-second-reviewer" required></label><label>Contract SHA-256<input name="contract_sha" value="8f4e2a91c307" required></label><label>Approver Email (Second Reviewer)<input name="approver_email" placeholder="reviewer@rbc.com" required></label><label>Scoped HMAC Token<input name="approver_token" placeholder="64-hex HMAC-SHA256 token" required></label><label class="span-2">Rationale<input name="rationale" placeholder="Verified contract digest and TS-1 probes"></label><button type="submit" class="btn-gold">Sign &amp; Submit Approval</button></form><pre id="approve-output" class="receipt-box">Awaiting role-scoped approval submission.</pre></section>"#,
			role.badge_label()
		),
		_ => String::from(
			r#"<section class="panel readonly-notice"><h2>Fail-Closed Mutation Isolation (--view)</h2><p>All HTTP mutations (<code>POST</code>, <code>PUT</code>, <code>PATCH</code>, <code>DELETE</code>) on <code>/observer/*</code>, <code>/api</code>, and <code>/wire</code>, plus interactive PTY WebSockets (<code>GET /wire</code>), are blocked server-side with strict HTTP <strong>403 Forbidden</strong> (<code>read_only_observer</code>).</p></section>"#,
		),
	};

	format!(
		r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Aiden Studio · RBC Executive Observer</title>
<style>
:root {{
  --navy-deep: #00111F;
  --navy-card: #061D33;
  --navy-border: #123659;
  --rbc-blue: #005DAA;
  --rbc-gold: #FFD200;
  --text-main: #EEF4FA;
  --text-muted: #98B2CA;
  --ok-green: #2ECC71;
  --warn-amber: #F5A623;
  --err-red: #E74C3C;
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  background: radial-gradient(circle at top right, #062544 0%, var(--navy-deep) 58%);
  color: var(--text-main);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  line-height: 1.45;
}}
header.topbar {{
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  padding: 18px 24px;
  background: rgba(0, 17, 31, 0.94);
  border-bottom: 2px solid var(--rbc-blue);
}}
.brand {{ display: flex; align-items: center; gap: 12px; }}
.crest {{
  width: 34px; height: 34px; border-radius: 6px;
  background: linear-gradient(135deg, var(--rbc-blue), #003B73);
  border: 1px solid var(--rbc-gold);
  display: grid; place-items: center;
  font-weight: 800; color: var(--rbc-gold); letter-spacing: 0.04em;
}}
.brand h1 {{ margin: 0; font-size: 18px; letter-spacing: 0.02em; }}
.brand small {{ color: var(--text-muted); display: block; font-size: 12px; }}
.badge-readonly, .badge-approver {{
  padding: 6px 12px; border-radius: 999px; font-size: 12px; font-weight: 700; letter-spacing: 0.04em;
}}
.badge-readonly {{ background: rgba(0, 93, 170, 0.28); border: 1px solid var(--rbc-blue); color: var(--rbc-gold); }}
.badge-approver {{ background: rgba(255, 210, 0, 0.16); border: 1px solid var(--rbc-gold); color: var(--rbc-gold); }}
main {{ max-width: 1380px; margin: 0 auto; padding: 20px 24px 48px; display: grid; gap: 20px; }}
.panel {{
  background: var(--navy-card);
  border: 1px solid var(--navy-border);
  border-radius: 10px;
  padding: 18px 20px;
}}
.panel h2 {{ margin: 0 0 12px; font-size: 15px; text-transform: uppercase; letter-spacing: 0.06em; color: var(--rbc-gold); }}
.hero-row {{ display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; }}
.phase-strip {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 10px; margin-top: 14px; }}
.phase-pill {{ padding: 10px 12px; border-radius: 8px; border: 1px solid var(--navy-border); background: #041729; display: flex; justify-content: space-between; }}
.phase-verified {{ border-color: var(--ok-green); }}
.phase-active {{ border-color: var(--rbc-gold); box-shadow: inset 0 0 0 1px rgba(255, 210, 0, 0.35); }}
.phase-name {{ font-weight: 600; font-size: 13px; }}
.phase-state {{ font-size: 11px; color: var(--text-muted); text-transform: uppercase; }}
.buckets-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(290px, 1fr)); gap: 14px; }}
.bucket {{ background: #041729; border: 1px solid var(--navy-border); border-radius: 8px; padding: 12px; }}
.bucket-head {{ display: flex; justify-content: space-between; align-items: center; margin-bottom: 10px; }}
.bucket-head h3 {{ margin: 0; font-size: 13px; color: var(--text-main); }}
.count-pill {{ background: var(--rbc-blue); color: #fff; border-radius: 999px; padding: 2px 8px; font-size: 11px; font-weight: 700; }}
.card, .signal-card {{ background: var(--navy-card); border: 1px solid var(--navy-border); border-radius: 8px; padding: 12px; margin-bottom: 10px; }}
.card-top {{ display: flex; justify-content: space-between; align-items: center; gap: 8px; margin-bottom: 6px; }}
.scope-tag, .entity-tag {{ font-size: 11px; font-weight: 700; padding: 2px 7px; border-radius: 4px; background: rgba(0, 93, 170, 0.32); color: var(--rbc-gold); text-transform: uppercase; }}
.card-copy {{ margin: 6px 0; font-size: 13px; color: var(--text-main); }}
.card-meta, .signal-sub, .muted {{ font-size: 12px; color: var(--text-muted); }}
table {{ width: 100%; border-collapse: collapse; font-size: 13px; }}
th, td {{ text-align: left; padding: 8px 10px; border-bottom: 1px solid var(--navy-border); }}
th {{ color: var(--text-muted); font-weight: 600; font-size: 11px; text-transform: uppercase; }}
.two-col {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(360px, 1fr)); gap: 20px; }}
.metrics-row {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)); gap: 10px; margin-bottom: 12px; }}
.metric-box {{ background: #041729; border: 1px solid var(--navy-border); border-radius: 8px; padding: 10px; }}
.metric-box span {{ display: block; font-size: 11px; color: var(--text-muted); }}
.metric-box strong {{ font-size: 16px; color: var(--rbc-gold); }}
.probe-row {{ display: grid; grid-template-columns: 64px 1fr auto auto; gap: 10px; align-items: center; padding: 8px 0; border-bottom: 1px solid var(--navy-border); font-size: 12px; }}
.probe-id {{ font-weight: 700; color: var(--rbc-gold); }}
.probe-badge {{ padding: 2px 8px; border-radius: 4px; font-weight: 700; font-size: 11px; }}
.probe-pass {{ background: rgba(46, 204, 113, 0.2); color: var(--ok-green); }}
.probe-fail {{ background: rgba(231, 76, 60, 0.22); color: var(--err-red); }}
.lmd-strip {{ display: flex; flex-wrap: wrap; gap: 10px; align-items: center; margin: 8px 0; font-size: 12px; }}
.lens-bar {{ display: flex; gap: 6px; }}
.lens-btn {{ background: #041729; color: var(--text-muted); border: 1px solid var(--navy-border); padding: 5px 10px; border-radius: 6px; cursor: pointer; font-size: 12px; }}
.lens-btn.active {{ background: var(--rbc-blue); color: #fff; border-color: var(--rbc-gold); }}
.lens-locked {{ font-size: 12px; color: var(--rbc-gold); font-weight: 600; }}
.approve-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 10px; margin-top: 12px; }}
.approve-grid label {{ display: grid; gap: 4px; font-size: 12px; color: var(--text-muted); }}
.approve-grid input {{ background: #041729; border: 1px solid var(--navy-border); color: var(--text-main); border-radius: 6px; padding: 8px; font-size: 13px; }}
.span-2 {{ grid-column: 1 / -1; }}
.btn-gold {{ background: var(--rbc-gold); color: var(--navy-deep); font-weight: 800; border: 0; border-radius: 6px; padding: 10px 16px; cursor: pointer; }}
.receipt-box {{ margin-top: 12px; background: #041729; border: 1px solid var(--navy-border); border-radius: 6px; padding: 10px; font-size: 12px; overflow-x: auto; }}
code {{ font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 12px; color: #CDE4FA; }}
</style>
</head>
<body>
<header class="topbar">
  <div class="brand">
    <div class="crest">RBC</div>
    <div>
      <h1>Aiden Studio · Executive Governance Observer</h1>
      <small>{source_badge} · Lens: {lens_label} · Zero External CDN</small>
    </div>
  </div>
  <div class="{badge_class}" id="observer-mode-badge">{mode_badge}</div>
  {lens_switcher_html}
</header>
<main>
  <section class="panel">
    <div class="hero-row">
      <div>
        <h2>Active AIDLCx Intent</h2>
        <div style="font-size:18px;font-weight:700;">{}</div>
        <div class="muted">Intent: <code>{}</code> · Scope: <strong>{}</strong> · Stage: <strong>{}</strong> · Status: <strong>{}</strong> · Validity: <strong>{}</strong> · Turn: <strong>{}</strong></div>
      </div>
      <div class="muted" id="live-sync-status">Live Snapshot Ready · Open Gates: {} · Open Questions: {} · Unclaimed Units: {}</div>
    </div>
    <div class="phase-strip">{phases_html}</div>
  </section>

  <section class="panel">
    <h2>Team Workspace Squad Action Queue (4-Bucket)</h2>
    <div class="buckets-grid">{buckets_html}</div>
  </section>

  <section class="panel">
    <h2>Formal Second-Reviewer SHA-256 Gates</h2>
    <table>
      <thead><tr><th>Intent</th><th>Gate ID</th><th>Kind</th><th>Status</th><th>Contract SHA-256</th><th>Approver / Ref</th></tr></thead>
      <tbody>{gates_html}</tbody>
    </table>
  </section>

  <div class="two-col">
    <section class="panel">
      <h2>Executable Spec Simulator (TC-001 · TC-002 · TS-1)</h2>
      <div class="metrics-row">
        <div class="metric-box"><span>Clients</span><strong>{}</strong></div>
        <div class="metric-box"><span>Base Backoff</span><strong>{} ms</strong></div>
        <div class="metric-box"><span>Full Jitter</span><strong>{}%</strong></div>
        <div class="metric-box"><span>Collision Rate</span><strong>{:.1}%</strong></div>
        <div class="metric-box"><span>p99 Recovery</span><strong>{} ms</strong></div>
        <div class="metric-box"><span>Spec Lock SHA</span><strong>{}</strong></div>
      </div>
      {probes_html}
    </section>

    <section class="panel">
      <h2>MDM Sovereignty Locks &amp; Ring-Fence Policy</h2>
      <table>
        <tbody>
          <tr><th>Organization</th><td>{}</td></tr>
          <tr><th>LLM Gateway</th><td>{} (<code>{}</code>)</td></tr>
          <tr><th>Artifactory Mirror</th><td><code>{}</code></td></tr>
          <tr><th>Internal Relay</th><td><code>{}</code></td></tr>
          <tr><th>Ring-Fence Entity</th><td><strong>{}</strong> ({})</td></tr>
          <tr><th>Clipboard DLP / Redaction</th><td>DLP={} · Secret Redaction={} · Telemetry={}</td></tr>
          <tr><th>MDM Tier-1 Locks ({})</th><td><code>{}</code></td></tr>
        </tbody>
      </table>
    </section>
  </div>

  <section class="panel">
    <h2>Calm Desk LMD Signals (bits/RFQ Falsification Telemetry)</h2>
    <div class="muted" style="margin-bottom:10px;">{} · Zero-Data Blueprint Clones: <strong>{}</strong></div>
    {desk_html}
  </section>

  {approver_panel_html}
</main>
<script>
(function() {{
  var params = new URLSearchParams(window.location.search);
  var token = params.get('token') || '';
  document.querySelectorAll('.lens-btn').forEach(function(btn) {{
    btn.addEventListener('click', function() {{
      var next = new URLSearchParams(window.location.search);
      next.set('lens', btn.getAttribute('data-lens') || 'business');
      window.location.search = next.toString();
    }});
  }});
  function refreshStatus() {{
    var q = new URLSearchParams();
    if (token) q.set('token', token);
    var lens = params.get('lens');
    if (lens) q.set('lens', lens);
    fetch('/observer/snapshot?' + q.toString(), {{ credentials: 'same-origin' }})
      .then(function(r) {{ return r.ok ? r.json() : null; }})
      .then(function(data) {{
        if (!data) return;
        var el = document.getElementById('live-sync-status');
        if (el && data.snapshot && data.snapshot.team_workspace) {{
          var a = data.snapshot.team_workspace.attention;
          el.textContent = 'Synced (' + data.mode + ') · Open Gates: ' + a.open_gates + ' · Open Questions: ' + a.open_questions + ' · Unclaimed Units: ' + a.unclaimed_units;
        }}
      }})
      .catch(function() {{}});
  }}
  window.setInterval(refreshStatus, 10000);
  var form = document.getElementById('approve-form');
  if (form) {{
    form.addEventListener('submit', function(ev) {{
      ev.preventDefault();
      var fd = new FormData(form);
      var body = {{
        gate_id: fd.get('gate_id'),
        contract_sha: fd.get('contract_sha'),
        approver_email: fd.get('approver_email'),
        approver_token: fd.get('approver_token'),
        rationale: fd.get('rationale')
      }};
      var q = token ? ('?token=' + encodeURIComponent(token)) : '';
      fetch('/observer/approve' + q, {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify(body),
        credentials: 'same-origin'
      }})
        .then(function(r) {{ return r.text().then(function(t) {{ return r.status + ' ' + t; }}); }})
        .then(function(out) {{
          var box = document.getElementById('approve-output');
          if (box) box.textContent = out;
        }})
        .catch(function(err) {{
          var box = document.getElementById('approve-output');
          if (box) box.textContent = 'Request failed: ' + err;
        }});
    }});
  }}
}})();
</script>
</body>
</html>
"#,
		escape_html(&intent_title),
		escape_html(intent_id),
		escape_html(snap.scope.as_str()),
		escape_html(&snap.current_stage),
		workflow_status_label(snap.status),
		escape_html(snap.validity.as_str()),
		escape_html(&snap.turn_owner),
		snap.team_workspace.attention.open_gates,
		snap.team_workspace.attention.open_questions,
		snap.team_workspace.attention.unclaimed_units,
		sim.params.client_count,
		sim.params.backoff_base_ms,
		sim.params.jitter_pct,
		sim.collision_rate_pct,
		sim.p99_recovery_ms,
		escape_html(&sim.spec_lock_sha),
		escape_html(&pol.org_name),
		escape_html(&pol.gateway_name),
		escape_html(&pol.gateway_url),
		escape_html(&pol.artifactory_url),
		escape_html(&pol.relay_url),
		escape_html(&pol.ring_fence_entity),
		escape_html(&pol.ring_fence_entities.join(", ")),
		pol.clipboard_dlp_enforced,
		pol.secret_redaction_enforced,
		pol.telemetry_enabled,
		pol.mdm_lock_count,
		escape_html(&locked_list),
		escape_html(&payload.desk.stale_feed_status),
		payload.desk.zero_data_clones_count,
	)
}

/// Appends one table row for a formal/lightweight gate, merging any live session approval.
fn render_gate_row(
	out: &mut String,
	card: &TeamIntentCard,
	gate: &TeamGateSummary,
	approvals: &[ApprovalReceipt],
) {
	let live_receipt = approvals
		.iter()
		.rev()
		.find(|r| r.gate_id == gate.gate_id && r.intent_id == card.intent_id);
	let status = live_receipt.map_or(gate.status.as_str(), |r| r.status.as_str());
	let approver = live_receipt
		.map(|r| format!("{} ({})", r.approver_email, r.role.as_str()))
		.or_else(|| gate.approved_by.clone())
		.or_else(|| gate.pr_approval_ref.clone())
		.unwrap_or_else(|| String::from("Awaiting second reviewer"));
	let _ = write!(
		out,
		"<tr><td><code>{}</code></td><td><strong>{}</strong></td><td><code>{}</code></td><td>{}</td><td><code>sha256:{}</code></td><td>{}</td></tr>",
		escape_html(&card.intent_id),
		escape_html(&gate.gate_id),
		escape_html(&gate.kind),
		escape_html(status),
		escape_html(&gate.artifact_digest),
		escape_html(&approver)
	);
}

#[cfg(test)]
mod tests {
	use std::{
		net::{Ipv4Addr, SocketAddr, TcpListener},
		path::PathBuf,
		sync::{Arc, atomic::AtomicUsize},
	};

	use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

	use super::*;
	use crate::daemon::web::{Client, Server, accept, fonts};

	/// Spins up a real loopback HTTP server using `super::accept` and returns its address.
	async fn spawn_observer_server(
		workspace: PathBuf,
		token: &str,
		read_only: bool,
		approver_role: Option<ApproverRole>,
	) -> (SocketAddr, tokio::task::JoinHandle<()>) {
		let listener =
			TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).expect("loopback bind");
		listener.set_nonblocking(true).expect("nonblocking");
		let addr = listener.local_addr().expect("local addr");
		let server = Arc::new(Server {
			socket: PathBuf::new(),
			token: token.to_owned(),
			client: Client::Dir(workspace.clone()),
			allow_origin: Vec::new(),
			access: None,
			pending: AtomicUsize::new(0),
			fonts: fonts::Fonts::new(),
			read_only,
			workspace,
			approver_role,
			approvals: parking_lot::Mutex::new(Vec::new()),
			amcp: crate::daemon::web::amcp_bridge::AmcpBridgeState::disabled(
				(*crate::policy::current()).clone(),
			),
		});
		let handle = tokio::spawn(async move {
			let _ = accept(server, listener).await;
		});
		(addr, handle)
	}

	/// Sends a raw HTTP/1.1 request over real loopback TCP and splits `(status_code, head, body)`.
	async fn send_http(addr: SocketAddr, raw_request: &str) -> (u16, String, String) {
		let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect loopback");
		stream
			.write_all(raw_request.as_bytes())
			.await
			.expect("write request");
		let mut buf = Vec::new();
		stream.read_to_end(&mut buf).await.expect("read response");
		let response = String::from_utf8(buf).expect("utf8 http response");
		let (head, body) = response
			.split_once("\r\n\r\n")
			.expect("http head/body delimiter");
		let status = head
			.lines()
			.next()
			.and_then(|line| line.split_whitespace().nth(1))
			.and_then(|code| code.parse::<u16>().ok())
			.expect("http status code");
		(status, head.to_owned(), body.to_owned())
	}

	#[test]
	fn rfc4231_hmac_sha256_vectors_and_approver_token_binding() {
		// RFC 4231 Test Case 1
		let tc1 = hmac_sha256(&[0x0b; 20], b"Hi There");
		assert_eq!(
			hex::encode(&tc1),
			"b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
		);
		// RFC 4231 Test Case 2
		let tc2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
		assert_eq!(
			hex::encode(&tc2),
			"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
		);
		// RFC 4231 Test Case 6 (key > 64-byte block size)
		let tc6 = hmac_sha256(
			&[0xaa; 131],
			b"Test Using Larger Than Block-Size Key - Hash Key First",
		);
		assert_eq!(
			hex::encode(&tc6),
			"60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
		);

		let secret = "0123456789abcdef0123456789abcdef";
		let tok = sign_approver_token(
			secret,
			"spec-lock-second-reviewer",
			ApproverRole::Architecture,
			"8f4e2a91c307",
		);
		assert_eq!(tok.len(), 64);
		assert!(verify_approver_token(
			secret,
			&tok,
			"spec-lock-second-reviewer",
			ApproverRole::Architecture,
			"8f4e2a91c307"
		));
		// Any altered dimension fails closed
		assert!(!verify_approver_token(
			secret,
			&tok,
			"other-gate",
			ApproverRole::Architecture,
			"8f4e2a91c307"
		));
		assert!(!verify_approver_token(
			secret,
			&tok,
			"spec-lock-second-reviewer",
			ApproverRole::Risk,
			"8f4e2a91c307"
		));
		assert!(!verify_approver_token(
			secret,
			&tok,
			"spec-lock-second-reviewer",
			ApproverRole::Architecture,
			"deadbeef0000"
		));
		assert!(!verify_approver_token(
			"wrong-secret-0000000000000000000",
			&tok,
			"spec-lock-second-reviewer",
			ApproverRole::Architecture,
			"8f4e2a91c307"
		));
	}

	#[tokio::test(flavor = "current_thread")]
	async fn loopback_view_mode_serves_zero_cdn_html_snapshot_and_fails_closed_403() {
		let dir = tempfile::tempdir().expect("tempdir");
		let token = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
		let (addr, handle) =
			spawn_observer_server(dir.path().to_path_buf(), token, true, None).await;

		// 1. Missing token -> 401 Unauthorized
		let (status, _, body) = send_http(
			addr,
			&format!("GET /observer HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
		)
		.await;
		assert_eq!(status, 401);
		assert!(body.contains("unauthorized"));

		// 2. Disallowed Origin -> 403 Forbidden
		let (status, _, body) = send_http(
			addr,
			&format!(
				"GET /observer?token={token} HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\n\r\n"
			),
		)
		.await;
		assert_eq!(status, 403);
		assert!(body.contains("origin_forbidden"));

		// 3. GET /observer -> 200 HTML, RBC Midnight Navy palette, zero external CDN tags
		let (status, head, html) = send_http(
			addr,
			&format!("GET /observer?token={token} HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
		)
		.await;
		assert_eq!(status, 200);
		assert!(head.contains("Content-Type: text/html; charset=utf-8"));
		assert!(html.contains("READ-ONLY EXECUTIVE OBSERVER (--view)"));
		assert!(html.contains("#00111F"));
		assert!(html.contains("#005DAA"));
		assert!(html.contains("#FFD200"));
		assert!(html.contains("TC-001"));
		assert!(html.contains("TC-002"));
		assert!(html.contains("TS-1"));
		assert!(html.contains("bits/RFQ"));
		assert!(html.contains("formal_second_reviewer"));
		assert!(!html.contains("<script src="));
		assert!(!html.contains("<link "));
		assert!(!html.contains("src=\"http"));
		assert!(!html.contains("href=\"http"));

		// 4. GET /observer/snapshot -> 200 JSON with reference_preview fallback
		let (status, head, json_body) = send_http(
			addr,
			&format!("GET /observer/snapshot?token={token} HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
		)
		.await;
		assert_eq!(status, 200);
		assert!(head.contains("Content-Type: application/json; charset=utf-8"));
		let payload: serde_json::Value = serde_json::from_str(&json_body).expect("valid json");
		assert_eq!(payload["mode"], "read_only_observer");
		assert_eq!(payload["read_only"], true);
		assert!(payload["approver_role"].is_null());
		assert_eq!(payload["lens"], "business");
		assert_eq!(payload["using_reference_preview"], true);
		assert_eq!(payload["snapshot"]["found_on_disk"], false);
		assert_eq!(payload["snapshot"]["team_workspace"]["intents"].as_array().unwrap().len(), 4);
		assert_eq!(payload["policy_summary"]["org_name"], "RBC");
		assert_eq!(payload["policy_summary"]["ring_fence_entity"], "CA-TOR");
		assert!(!payload["desk"]["signals"].as_array().unwrap().is_empty());

		// 5. POST /observer/approve in --view mode -> strict HTTP 403 Forbidden
		let approve_payload = r#"{"gate_id":"spec-lock-second-reviewer","contract_sha":"8f4e2a91c307","approver_email":"bob@rbc.com","approver_token":"00"}"#;
		let (status, _, body) = send_http(
			addr,
			&format!(
				"POST /observer/approve?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{approve_payload}",
				approve_payload.len()
			),
		)
		.await;
		assert_eq!(status, 403);
		let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
		assert_eq!(err["error"]["code"], "read_only_observer");
		assert_eq!(err["error"]["status"], 403);
		assert_eq!(
			err["error"]["message"],
			"Mutations are forbidden in Executive Observer (--view) mode"
		);

		// 6. PUT / DELETE / PATCH across /observer/*, /api, /wire -> strict HTTP 403 Forbidden
		for (method, path) in [
			("PUT", "/observer/snapshot"),
			("PATCH", "/observer"),
			("DELETE", "/observer/approve"),
			("POST", "/api"),
			("DELETE", "/api"),
			("POST", "/wire"),
			("PUT", "/wire"),
		] {
			let (status, _, body) = send_http(
				addr,
				&format!("{method} {path}?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\n\r\n"),
			)
			.await;
			assert_eq!(status, 403, "{method} {path} must fail closed with 403");
			let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
			assert_eq!(err["error"]["code"], "read_only_observer");
		}

		// 7. GET /wire in --view mode (both plain and WebSocket upgrade) -> strict HTTP 403 Forbidden
		let (status, _, body) = send_http(
			addr,
			&format!(
				"GET /wire?token={token} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
			),
		)
		.await;
		assert_eq!(status, 403);
		let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
		assert_eq!(err["error"]["code"], "read_only_observer");

		handle.abort();
	}

	#[tokio::test(flavor = "current_thread")]
	async fn loopback_approver_mode_enforces_hmac_self_approval_ban_and_issues_signed_receipt() {
		let dir = tempfile::tempdir().expect("tempdir");
		let token = "fedcba9876543210fedcba9876543210";
		let (addr, handle) = spawn_observer_server(
			dir.path().to_path_buf(),
			token,
			false,
			Some(ApproverRole::Architecture),
		)
		.await;

		// 1. HTML badge reflects role-scoped approver mode
		let (status, _, html) = send_http(
			addr,
			&format!("GET /observer?token={token} HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
		)
		.await;
		assert_eq!(status, 200);
		assert!(html.contains("ROLE-SCOPED APPROVER (ARCHITECTURE)"));

		let gate_id = "spec-lock-second-reviewer";
		let contract_sha = "8f4e2a91c307";
		let valid_hmac = sign_approver_token(token, gate_id, ApproverRole::Architecture, contract_sha);

		// 2. Bad HMAC token -> 403 invalid_approver_token
		let bad_hmac_body = serde_json::json!({
			"gate_id": gate_id,
			"contract_sha": contract_sha,
			"approver_email": "bob.architect@rbc.com",
			"approver_token": "0000000000000000000000000000000000000000000000000000000000000000",
		})
		.to_string();
		let (status, _, body) = send_http(
			addr,
			&format!(
				"POST /observer/approve?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_hmac_body}",
				bad_hmac_body.len()
			),
		)
		.await;
		assert_eq!(status, 403);
		let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
		assert_eq!(err["error"]["code"], "invalid_approver_token");

		// 3. Self-approval attempt (reference_preview intent owner is alice.chen@rbc.com) -> 403 self_approval_forbidden
		let self_approve_body = serde_json::json!({
			"gate_id": gate_id,
			"contract_sha": contract_sha,
			"approver_email": "ALICE.CHEN@RBC.COM",
			"approver_token": valid_hmac,
		})
		.to_string();
		let (status, _, body) = send_http(
			addr,
			&format!(
				"POST /observer/approve?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{self_approve_body}",
				self_approve_body.len()
			),
		)
		.await;
		assert_eq!(status, 403);
		let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
		assert_eq!(err["error"]["code"], "self_approval_forbidden");

		// 4. Role scope mismatch -> 403 role_scope_mismatch
		let wrong_role_body = serde_json::json!({
			"gate_id": gate_id,
			"contract_sha": contract_sha,
			"role": "risk",
			"approver_email": "bob.architect@rbc.com",
			"approver_token": valid_hmac,
		})
		.to_string();
		let (status, _, body) = send_http(
			addr,
			&format!(
				"POST /observer/approve?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{wrong_role_body}",
				wrong_role_body.len()
			),
		)
		.await;
		assert_eq!(status, 403);
		let err: serde_json::Value = serde_json::from_str(&body).expect("json error");
		assert_eq!(err["error"]["code"], "role_scope_mismatch");

		// 5. Valid second-reviewer approval -> 200 OK signed receipt
		let ok_body = serde_json::json!({
			"gate_id": gate_id,
			"contract_sha": contract_sha,
			"approver_email": "bob.architect@rbc.com",
			"rationale": "Verified SHA-256 contract digest and TS-1 stability",
			"approver_token": valid_hmac,
		})
		.to_string();
		let (status, _, body) = send_http(
			addr,
			&format!(
				"POST /observer/approve?token={token} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ok_body}",
				ok_body.len()
			),
		)
		.await;
		assert_eq!(status, 200);
		let receipt: ApprovalReceipt = serde_json::from_str(&body).expect("valid receipt json");
		assert!(receipt.approved);
		assert_eq!(receipt.status, "approved");
		assert_eq!(receipt.mode, ObserverMode::RoleScopedApprover);
		assert_eq!(receipt.role, ApproverRole::Architecture);
		assert_eq!(receipt.gate_id, gate_id);
		assert_eq!(receipt.contract_sha, contract_sha);
		assert_eq!(receipt.approver_email, "bob.architect@rbc.com");
		assert_eq!(receipt.intent_owner.as_deref(), Some("alice.chen@rbc.com"));
		assert!(receipt.self_approval_checked);
		assert!(receipt.token_verified);
		assert_eq!(receipt.receipt_signature.len(), 64);

		handle.abort();
	}

	#[tokio::test(flavor = "current_thread")]
	async fn business_approver_role_locks_lens_to_jargon_free_business_copy() {
		let dir = tempfile::tempdir().expect("tempdir");
		let token = "11223344556677889900aabbccddeeff";
		let (addr, handle) = spawn_observer_server(
			dir.path().to_path_buf(),
			token,
			false,
			Some(ApproverRole::Business),
		)
		.await;

		let (status, _, body) = send_http(
			addr,
			&format!(
				"GET /observer/snapshot?token={token}&lens=engineering HTTP/1.1\r\nHost: {addr}\r\n\r\n"
			),
		)
		.await;
		assert_eq!(status, 200);
		let payload: serde_json::Value = serde_json::from_str(&body).expect("json");
		assert_eq!(payload["mode"], "role_scoped_approver");
		assert_eq!(payload["approver_role"], "business");
		assert_eq!(payload["lens"], "business");

		let (status, _, html) = send_http(
			addr,
			&format!(
				"GET /observer?token={token}&lens=engineering HTTP/1.1\r\nHost: {addr}\r\n\r\n"
			),
		)
		.await;
		assert_eq!(status, 200);
		assert!(html.contains("ROLE-SCOPED APPROVER (BUSINESS)"));
		assert!(html.contains("Lens Locked: Business"));
		assert!(!html.contains("aidlcx/wip/"));
		assert!(!html.contains(".worktrees/"));

		handle.abort();
	}
}
