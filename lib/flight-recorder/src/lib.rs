//! Tamper-evident **Phase 4 Regulatory Flight Recorder Dossier** engine for
//! Aiden Studio (`Royal Bank of Canada` / `rbc.com`).
//!
//! # Guarantees
//! 1. **Fail-Closed Tamper Seal:** [`build_dossier`] seals all sections with a
//!    deterministic `SHA-256` digest over canonical JSON; mutating any field
//!    causes [`verify_dossier_manifest`] to return
//!    [`DossierError::TamperedManifest`].
//! 2. **Zero Outbound Secret Leakage:** Every LLM Gateway / Companion excerpt,
//!    DLP preview, and path is scrubbed via [`EffectivePolicy::redact_outbound`]
//!    plus a truncated-PEM header guard before entering the dossier.
//! 3. **Formal Second-Reviewer Invariant:** [`verify_second_reviewer_gate`]
//!    flags any gate where `approved_by == intent_owner` as invalid
//!    (`self_approval_blocked: true`).
//! 4. **Zero-CDN Institutional Export:** [`write_dossier_bundle`] emits
//!    `dossier.json`, `dossier.md`, self-contained RBC Midnight/Daylight
//!    `dossier.html` (zero external URLs), and `MANIFEST.sha256`.

pub mod export;
pub mod model;

use std::{
	fmt::Write as _,
	fs,
	path::{Path, PathBuf},
};

use aiden_aidlcx_view::{BusinessCopy, project_workspace};
use aiden_policy::{EffectivePolicy, PolicyDecision, RedactReport};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub use crate::{
	export::{
		render_html, render_json, render_markdown, verify_dossier_bundle, verify_dossier_file,
		write_dossier_bundle,
	},
	model::{
		AidencastReplayPointer, ArchitectureBusinessDecisions, BundleExportReceipt,
		BundleVerificationReport, BusinessIntentDecision, DEFAULT_ORG_LEGAL_NAME,
		DOSSIER_SCHEMA_VERSION, DlpTransferEntry, DossierError, DossierInputs, DossierOrg,
		ExportFormat, ExtraGateInput, FlightRecorderDossier, GateReceipt, GatewayAuditLedger,
		QuestionDecisionRecord, RawDlpTransferEvent, RawGatewayAuditEntry,
		RedactedGatewayAuditEntry, RingFenceDlpLedger, SecondReviewerAudit, SpecLockReceipt,
	},
};
use crate::model::SealableDossierPayload;

/// Computes the lowercase 64-character `SHA-256` hex digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
	let digest = Sha256::digest(bytes);
	let mut hex = String::with_capacity(64);
	for b in digest {
		let _ = write!(hex, "{b:02x}");
	}
	hex
}

/// Reads `path` from disk and returns its lowercase 64-character `SHA-256` hex digest.
pub fn sha256_file(path: &Path) -> Result<String, DossierError> {
	let bytes = fs::read(path).map_err(|source| DossierError::Io {
		path: path.to_path_buf(),
		source,
	})?;
	Ok(sha256_hex(&bytes))
}

/// Scrubs secrets, Bearer tokens, PEM blocks/headers, and `$HOME` paths using
/// [`EffectivePolicy::redact_outbound`] plus a defense-in-depth truncated PEM
/// header guard.
#[must_use]
pub fn redact_dossier_text(policy: &EffectivePolicy, input: &str) -> RedactReport {
	let mut report = policy.redact_outbound(input);
	// Defense in depth: catch truncated or unclosed PEM private-key headers
	// that omit a trailing `-----END ... PRIVATE KEY-----` footer.
	if let Some(pos) = find_pem_header(&report.text) {
		let mut scrubbed = String::with_capacity(pos + 24);
		scrubbed.push_str(&report.text[..pos]);
		scrubbed.push_str("[REDACTED_PRIVATE_KEY]");
		report.text = scrubbed;
		report.redacted_count += 1;
	}
	report
}

/// Verifies a single workflow gate against the Formal Second-Reviewer invariant
/// (`approved_by != intent_owner`, `self_approval_blocked: true`) and contract
/// `SHA-256` binding.
#[must_use]
pub fn verify_second_reviewer_gate(
	intent_id: impl Into<String>,
	intent_title: impl Into<String>,
	gate_id: impl Into<String>,
	kind: impl Into<String>,
	status: impl Into<String>,
	intent_owner: Option<&str>,
	approved_by: Option<&str>,
	contract_sha: impl Into<String>,
	pr_approval_ref: Option<String>,
) -> GateReceipt {
	let intent_id = intent_id.into();
	let intent_title = intent_title.into();
	let gate_id = gate_id.into();
	let kind = kind.into();
	let status_norm = status.into().trim().to_ascii_lowercase();
	let contract_sha = contract_sha.into();

	let owner_norm = intent_owner
		.map(|s| s.trim().to_ascii_lowercase())
		.filter(|s| !s.is_empty());
	let approver_norm = approved_by
		.map(|s| s.trim().to_ascii_lowercase())
		.filter(|s| !s.is_empty());

	let self_approval_violation = matches!(
		(&owner_norm, &approver_norm),
		(Some(owner), Some(approver)) if owner == approver
	);

	let (invariant_valid, verdict) = if self_approval_violation {
		let actor = approver_norm.as_deref().unwrap_or("unknown");
		(
			false,
			format!(
				"INVALID: self-approval violation ({actor} cannot approve own gate '{gate_id}')"
			),
		)
	} else {
		match status_norm.as_str() {
			"approved" => {
				if let Some(approver) = &approver_norm {
					if contract_sha.trim().is_empty() {
						(
							false,
							format!(
								"INVALID: approved gate '{gate_id}' is missing SHA-256 contract digest"
							),
						)
					} else {
						let owner_label = owner_norm.as_deref().unwrap_or("unassigned");
						(
							true,
							format!(
								"VERIFIED: independent reviewer '{approver}' distinct from owner '{owner_label}'"
							),
						)
					}
				} else {
					(
						false,
						format!(
							"INVALID: gate '{gate_id}' marked approved without second-reviewer identity"
						),
					)
				}
			},
			"open" => (
				true,
				String::from("PENDING: awaiting independent second-reviewer sign-off"),
			),
			other => (
				false,
				format!("BLOCKED: gate status '{other}' requires remediation and re-approval"),
			),
		}
	};

	GateReceipt {
		intent_id,
		intent_title,
		gate_id,
		kind,
		status: status_norm,
		intent_owner: owner_norm,
		approved_by: approver_norm,
		contract_sha,
		pr_approval_ref,
		self_approval_blocked: true,
		self_approval_violation,
		invariant_valid,
		verdict,
	}
}

/// Computes the deterministic canonical `SHA-256` manifest digest for `dossier`.
pub fn compute_manifest_sha256(dossier: &FlightRecorderDossier) -> Result<String, DossierError> {
	let FlightRecorderDossier {
		schema_version,
		dossier_id,
		generated_at_iso,
		workspace_root,
		org,
		active_entity,
		mdm_locked_keys_count,
		mdm_locked_keys,
		decisions,
		spec_lock,
		second_reviewer_gates,
		gateway_audit,
		dlp_ledger,
		aidencast_replay,
		manifest_sha256: _,
	} = dossier;

	let payload = SealableDossierPayload {
		schema_version,
		dossier_id,
		generated_at_iso,
		workspace_root,
		org,
		active_entity,
		mdm_locked_keys_count: *mdm_locked_keys_count,
		mdm_locked_keys,
		decisions,
		spec_lock,
		second_reviewer_gates,
		gateway_audit,
		dlp_ledger,
		aidencast_replay,
	};
	let canonical = serde_json::to_vec(&payload)?;
	Ok(sha256_hex(&canonical))
}

/// Verifies the tamper-evident `SHA-256` manifest seal of `dossier` fail-closed.
///
/// Recomputes the canonical JSON `SHA-256` over every section and returns
/// `Ok(())` only on exact match, or [`DossierError::TamperedManifest`] on any
/// divergence.
pub fn verify_dossier_manifest(dossier: &FlightRecorderDossier) -> Result<(), DossierError> {
	let actual = compute_manifest_sha256(dossier)?;
	if actual == dossier.manifest_sha256 {
		Ok(())
	} else {
		Err(DossierError::TamperedManifest {
			expected: dossier.manifest_sha256.clone(),
			actual,
		})
	}
}

/// Builds and seals a tamper-evident [`FlightRecorderDossier`] from `inputs`.
pub fn build_dossier(inputs: &DossierInputs) -> Result<FlightRecorderDossier, DossierError> {
	let policy = &inputs.policy;
	let snapshot = inputs
		.snapshot
		.clone()
		.unwrap_or_else(|| project_workspace(&inputs.workspace_root));

	let generated_at_iso = inputs
		.generated_at_iso
		.clone()
		.unwrap_or_else(|| jiff::Timestamp::now().to_string());

	let active_entity = inputs
		.active_entity
		.as_deref()
		.unwrap_or(&policy.ring_fence.default_entity)
		.trim()
		.to_ascii_uppercase();

	let workspace_root_redacted =
		redact_dossier_text(policy, &inputs.workspace_root.display().to_string()).text;

	let org_name = if policy.org.name.trim().eq_ignore_ascii_case("rbc") {
		String::from(DEFAULT_ORG_LEGAL_NAME)
	} else {
		policy.org.name.clone()
	};
	let org = DossierOrg {
		name:            org_name,
		domain:          policy.org.domain.clone(),
		default_locale:  policy.org.default_locale.clone(),
		gateway_url:     policy.gateway.url.clone(),
		artifactory_url: policy.artifactory.base_url.clone(),
	};

	let mdm_locked_keys: Vec<String> = policy.locked_keys.iter().cloned().collect();
	let mdm_locked_keys_count = mdm_locked_keys.len();

	// 1. Architecture & Business Decisions (jargon-free BusinessCopy + answered questions)
	let mut intent_summaries = Vec::with_capacity(snapshot.team_workspace.intents.len());
	let mut gate_receipts = Vec::new();

	for card in &snapshot.team_workspace.intents {
		let resolved_owner = card
			.owner
			.clone()
			.or_else(|| {
				read_intent_created_by(&inputs.workspace_root, &snapshot.root_dir, &card.intent_id)
			})
			.or_else(|| card.units.iter().find_map(|u| u.owner.clone()));

		let clean_business_raw = redact_dossier_text(policy, card.role_copy.business.as_str()).text;
		let business_summary = BusinessCopy::try_new(clean_business_raw.clone())
			.unwrap_or_else(|_| BusinessCopy::sanitize(&clean_business_raw));
		let architecture_summary =
			redact_dossier_text(policy, &card.role_copy.architecture).text;

		intent_summaries.push(BusinessIntentDecision {
			intent_id: card.intent_id.clone(),
			intent_uuid: card.intent_uuid.clone(),
			title: redact_dossier_text(policy, &card.title).text,
			scope: card.scope,
			phase: card.phase,
			stage: card.stage.clone(),
			lifecycle_status: card.lifecycle_status.clone(),
			owner: resolved_owner.clone(),
			epoch: card.epoch,
			contract_digest_short: card.contract_digest_short.clone(),
			business_summary,
			architecture_summary,
			repos: card.repos.clone(),
			unit_count: card.units.len(),
		});

		for gate in &card.gates {
			let digest = if gate.artifact_digest.trim().is_empty() {
				card.contract_digest_short.clone()
			} else {
				gate.artifact_digest.clone()
			};
			gate_receipts.push(verify_second_reviewer_gate(
				card.intent_id.clone(),
				card.title.clone(),
				gate.gate_id.clone(),
				gate.kind.clone(),
				gate.status.clone(),
				resolved_owner.as_deref(),
				gate.approved_by.as_deref(),
				digest,
				gate.pr_approval_ref.clone(),
			));
		}
	}

	for extra in &inputs.extra_gates {
		gate_receipts.push(verify_second_reviewer_gate(
			extra.intent_id.clone(),
			extra.intent_title.clone(),
			extra.gate_id.clone(),
			extra.kind.clone(),
			extra.status.clone(),
			extra.intent_owner.as_deref(),
			extra.approved_by.as_deref(),
			extra.contract_sha.clone(),
			extra.pr_approval_ref.clone(),
		));
	}

	let answered_decisions: Vec<QuestionDecisionRecord> = snapshot
		.questions
		.iter()
		.filter_map(|q| {
			let answer = q.answer.as_deref()?.trim();
			if answer.is_empty() {
				return None;
			}
			Some(QuestionDecisionRecord {
				id:          q.id.clone(),
				prompt:      redact_dossier_text(policy, &q.prompt).text,
				target_role: q.target_role.clone(),
				answer:      redact_dossier_text(policy, answer).text,
				answered_by: q.answered_by.clone(),
				file_path:   q
					.file_path
					.as_deref()
					.map(|p| redact_dossier_text(policy, p).text),
			})
		})
		.collect();

	let open_question_count = snapshot
		.questions
		.iter()
		.filter(|q| q.answer.as_deref().is_none_or(|a| a.trim().is_empty()))
		.count()
		.max(snapshot.team_workspace.attention.open_questions);

	let decisions = ArchitectureBusinessDecisions {
		found_on_disk: snapshot.found_on_disk,
		root_dir: snapshot.root_dir.clone(),
		active_intent_id: snapshot.active_intent_id.clone(),
		active_intent_title: redact_dossier_text(policy, &snapshot.active_intent_title).text,
		scope: snapshot.scope,
		phase: snapshot.phase,
		current_stage: snapshot.current_stage.clone(),
		validity: snapshot.validity,
		deploy_ledger_count: snapshot.deploy_ledger_count,
		open_question_count,
		intent_summaries,
		answered_decisions,
	};

	// 2. SHA-256 Spec Lock Receipt
	let eval = inputs.simulator_params.evaluate();
	let all_probes_passed = eval.probes.iter().all(|p| p.passed);
	let spec_lock = SpecLockReceipt {
		params: eval.params,
		collision_rate_pct: eval.collision_rate_pct,
		p99_recovery_ms: eval.p99_recovery_ms,
		peak_saturation_pct: eval.peak_saturation_pct,
		breaker_healthy: eval.breaker_healthy,
		spec_lock_sha: eval.spec_lock_sha,
		all_probes_passed,
		probes: eval.probes,
	};

	// 3. Formal Second-Reviewer Gate Receipts
	let total_gates = gate_receipts.len();
	let approved_gates = gate_receipts
		.iter()
		.filter(|r| r.status == "approved" && r.invariant_valid)
		.count();
	let open_gates = gate_receipts.iter().filter(|r| r.status == "open").count();
	let self_approval_violations = gate_receipts
		.iter()
		.filter(|r| r.self_approval_violation)
		.count();
	let all_invariants_valid = gate_receipts.iter().all(|r| r.invariant_valid);
	let all_gates_approved = !gate_receipts.is_empty()
		&& gate_receipts
			.iter()
			.all(|r| r.status == "approved" && r.invariant_valid);

	let second_reviewer_gates = SecondReviewerAudit {
		self_approval_blocked: true,
		total_gates,
		approved_gates,
		open_gates,
		self_approval_violations,
		all_invariants_valid,
		all_gates_approved,
		receipts: gate_receipts,
	};

	// 4. Outbound-Redacted LLM Gateway & Companion Audit Ledger
	let mut raw_gateway_events = inputs.gateway_events.clone();
	read_disk_gateway_audit(&inputs.workspace_root, &snapshot.root_dir, &mut raw_gateway_events);

	let mut total_redacted_tokens = 0usize;
	let mut redacted_entries = Vec::with_capacity(raw_gateway_events.len());
	for ev in raw_gateway_events {
		let prompt_redacted = redact_dossier_text(policy, &ev.prompt_excerpt);
		let response_redacted = redact_dossier_text(policy, &ev.response_excerpt);
		let entry_redactions = prompt_redacted.redacted_count + response_redacted.redacted_count;
		total_redacted_tokens += entry_redactions;
		redacted_entries.push(RedactedGatewayAuditEntry {
			event_id:              ev.event_id,
			timestamp_iso:         ev.timestamp_iso,
			source:                ev.source,
			model:                 ev.model,
			gateway_url:           policy.gateway.url.clone(),
			entity:                ev.entity.trim().to_ascii_uppercase(),
			prompt_excerpt:        prompt_redacted.text,
			response_excerpt:      response_redacted.text,
			redacted_tokens_count: entry_redactions,
		});
	}
	let gateway_audit = GatewayAuditLedger {
		gateway_name:                policy.gateway.name.clone(),
		gateway_url:                 policy.gateway.url.clone(),
		outbound_redaction_enforced: policy.ring_fence.redact_secrets_outbound,
		total_events:                redacted_entries.len(),
		total_redacted_tokens,
		entries:                     redacted_entries,
	};

	// 5. Legal-Entity Ring-Fence DLP Ledger
	let mut allowed_count = 0usize;
	let mut blocked_count = 0usize;
	let mut transfers = Vec::with_capacity(inputs.dlp_transfers.len());
	for ev in &inputs.dlp_transfers {
		let src = ev.source_entity.trim().to_ascii_uppercase();
		let dst = ev.target_entity.trim().to_ascii_uppercase();
		let preview_clean = redact_dossier_text(policy, &ev.preview).text;
		let (allowed, locked_by_mdm, reason) = match policy.is_clipboard_transfer_allowed(&src, &dst)
		{
			PolicyDecision::Allowed => {
				allowed_count += 1;
				(true, false, format!("Permitted by legal-entity ring-fence policy ({src} -> {dst})"))
			},
			PolicyDecision::AllowlistOnly { hosts } => {
				allowed_count += 1;
				(true, false, format!("Allowlist-scoped transfer permitted ({})", hosts.join(", ")))
			},
			PolicyDecision::Denied { reason, locked_by_mdm } => {
				blocked_count += 1;
				(false, locked_by_mdm, reason)
			},
		};
		transfers.push(DlpTransferEntry {
			timestamp_iso: ev.timestamp_iso.clone(),
			source_entity: src,
			target_entity: dst,
			channel: ev.channel.clone(),
			allowed,
			locked_by_mdm,
			reason,
			redacted_preview: preview_clean,
		});
	}
	let dlp_ledger = RingFenceDlpLedger {
		enforce_clipboard_dlp:      policy.ring_fence.enforce_clipboard_dlp,
		registered_entities:        policy.ring_fence.entities.clone(),
		allowed_count,
		blocked_count,
		zero_data_blueprint_clones: inputs.zero_data_blueprints_cloned,
		transfers,
	};

	// 6. Optional Linked .aidencast Replay Pointer
	let aidencast_candidate = inputs
		.aidencast_path
		.clone()
		.or_else(|| discover_workspace_aidencast(&inputs.workspace_root, &snapshot.root_dir));
	let aidencast_replay = match aidencast_candidate {
		Some(path) => Some(build_aidencast_pointer(&path, policy)?),
		None => None,
	};

	let dossier_id = inputs.dossier_id.clone().unwrap_or_else(|| {
		let seed = format!(
			"{}:{}:{}:{}",
			generated_at_iso,
			active_entity,
			spec_lock.spec_lock_sha,
			decisions.active_intent_id.as_deref().unwrap_or("workspace")
		);
		let short = &sha256_hex(seed.as_bytes())[..12];
		let date_prefix = generated_at_iso
			.get(..10)
			.unwrap_or("2026-01-01")
			.replace('-', "");
		format!("FRD-{date_prefix}-{short}")
	});

	let mut dossier = FlightRecorderDossier {
		schema_version: String::from(DOSSIER_SCHEMA_VERSION),
		dossier_id,
		generated_at_iso,
		workspace_root: workspace_root_redacted,
		org,
		active_entity,
		mdm_locked_keys_count,
		mdm_locked_keys,
		decisions,
		spec_lock,
		second_reviewer_gates,
		gateway_audit,
		dlp_ledger,
		aidencast_replay,
		manifest_sha256: String::new(),
	};
	dossier.manifest_sha256 = compute_manifest_sha256(&dossier)?;
	Ok(dossier)
}

fn build_aidencast_pointer(
	path: &Path,
	policy: &EffectivePolicy,
) -> Result<AidencastReplayPointer, DossierError> {
	let redacted_path = redact_dossier_text(policy, &path.display().to_string()).text;
	if path.is_file() {
		let bytes = fs::read(path).map_err(|source| DossierError::Io {
			path: path.to_path_buf(),
			source,
		})?;
		let digest = sha256_hex(&bytes);
		Ok(AidencastReplayPointer {
			path:           redacted_path,
			exists_on_disk: true,
			size_bytes:     Some(bytes.len() as u64),
			sha256:         Some(digest),
		})
	} else {
		Ok(AidencastReplayPointer {
			path:           redacted_path,
			exists_on_disk: false,
			size_bytes:     None,
			sha256:         None,
		})
	}
}

fn find_pem_header(text: &str) -> Option<usize> {
	let mut offset = 0usize;
	while let Some(rel) = text[offset..].find("-----BEGIN ") {
		let start = offset + rel;
		let after = &text[start + 11..];
		if let Some(end_dashes) = after.find("-----") {
			let label = &after[..end_dashes];
			if label.contains("PRIVATE KEY")
				&& label
					.bytes()
					.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
			{
				return Some(start);
			}
		}
		offset = start + 11;
	}
	None
}

fn read_intent_created_by(workspace: &Path, root_dir: &str, intent_id: &str) -> Option<String> {
	for sub in ["active", "intents", ".local/drafts"] {
		let meta_path = workspace
			.join(root_dir)
			.join(sub)
			.join(intent_id)
			.join("intent.json");
		if let Ok(raw) = fs::read_to_string(&meta_path)
			&& let Ok(val) = serde_json::from_str::<Value>(&raw)
			&& let Some(author) = val.get("createdBy").and_then(Value::as_str)
		{
			let clean = author.trim().to_ascii_lowercase();
			if !clean.is_empty() {
				return Some(clean);
			}
		}
	}
	None
}

fn read_disk_gateway_audit(
	workspace: &Path,
	root_dir: &str,
	out: &mut Vec<RawGatewayAuditEntry>,
) {
	let path = workspace.join(root_dir).join("gateway-audit.jsonl");
	let Ok(raw) = fs::read_to_string(path) else {
		return;
	};
	for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
		if let Ok(entry) = serde_json::from_str::<RawGatewayAuditEntry>(line) {
			out.push(entry);
		}
	}
}

fn discover_workspace_aidencast(workspace: &Path, root_dir: &str) -> Option<PathBuf> {
	let candidates = [workspace.join(root_dir).join("recordings"), workspace.join(root_dir)];
	let mut found = Vec::new();
	for dir in candidates {
		if let Ok(entries) = fs::read_dir(dir) {
			for entry in entries.filter_map(Result::ok) {
				let p = entry.path();
				if p.is_file()
					&& p.file_name()
						.and_then(|n| n.to_str())
						.is_some_and(|n| n.ends_with(".aidencast") || n.ends_with(".aidencast.gz"))
				{
					found.push(p);
				}
			}
		}
	}
	found.sort();
	found.pop()
}

#[cfg(test)]
mod tests {
	use std::fs;

	use aiden_aidlcx_view::{BusinessCopy, SpecSimulatorParams};
	use aiden_policy::EffectivePolicy;

	use super::*;

	fn setup_real_aidlcx_workspace(dir: &Path) -> PathBuf {
		let intent = dir.join("aidlcx/active/261222-payments-retry");
		fs::create_dir_all(intent.join("events")).expect("events dir");
		fs::create_dir_all(intent.join("construction/units/U1")).expect("unit dir");

		fs::write(
			intent.join("intent.json"),
			r#"{
				"uuid": "01941234-0000-7000-8000-000000000042",
				"id": "261222-payments-retry",
				"title": "Idempotent Payments Retry Backoff",
				"scope": "build",
				"visibility": "team",
				"createdBy": "alice@rbc.com",
				"repos": ["payments-gateway", "settlement-ledger"]
			}"#,
		)
		.expect("write intent.json");

		fs::write(
			intent.join("events/alice-workstation.jsonl"),
			concat!(
				"{\"eventId\":\"e1\",\"seq\":1,\"epoch\":1,\"type\":\"INTENT_CREATED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:00:00Z\",\"payload\":{\"phase\":\"inception\",\"stage\":\"2.4\"}}\n",
				"{\"eventId\":\"e2\",\"seq\":2,\"epoch\":1,\"type\":\"GATE_OPENED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:10:00Z\",\"payload\":{\"gateId\":\"spec-lock\",\"kind\":\"formal_second_reviewer\",\"artifactTreeSha\":\"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b\"}}\n",
				"{\"eventId\":\"e3\",\"seq\":3,\"epoch\":1,\"type\":\"GATE_APPROVED\",\"actor\":{\"email\":\"bob.risk@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:20:00Z\",\"payload\":{\"gateId\":\"spec-lock\",\"artifactTreeSha\":\"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b\",\"prApprovalRef\":\"PR#418\"}}\n",
				"{\"eventId\":\"e4\",\"seq\":4,\"epoch\":2,\"type\":\"UNIT_DEFINED\",\"unitId\":\"U1\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:30:00Z\",\"payload\":{\"unitId\":\"U1\",\"title\":\"Jittered Backoff Engine\",\"repos\":[\"payments-gateway\"]}}\n"
			),
		)
		.expect("write events");

		fs::write(
			intent.join("inception-questions.md"),
			concat!(
				"# Stakeholder Decisions\n\n",
				"## Q1: Retry Backoff Policy [business]\n",
				"- Full jitter 85% with 400ms base\n",
				"- Fixed 250ms backoff\n",
				"[Answer]: Full jitter 85% with 400ms base\n\n",
				"## Q2: Cross-Border Rule Reuse [architecture]\n",
				"- Zero-Data Blueprint clone only\n",
				"[Answer]: Zero-Data Blueprint clone only\n"
			),
		)
		.expect("write questions");

		let recording = dir.join("aidlcx/recordings/session-20261222.aidencast");
		fs::create_dir_all(recording.parent().expect("rec parent")).expect("recordings dir");
		fs::write(&recording, b"{\"aidencast\":2,\"title\":\"Payments Retry Proof\"}\n")
			.expect("write aidencast");
		recording
	}

	#[test]
	fn real_workspace_dossier_builds_seals_and_fails_closed_on_any_mutation() {
		let dir = tempfile::tempdir().expect("tempdir");
		let recording_path = setup_real_aidlcx_workspace(dir.path());

		let sys_policy = dir.path().join("mdm-policy.toml");
		fs::write(
			&sys_policy,
			r#"
[gateway]
url = "https://llm-gateway.rbc.com"

[ring_fence]
enforce_clipboard_dlp = true
redact_secrets_outbound = true
default_entity = "UK-LDN"
"#,
		)
		.expect("write mdm policy");

		let policy =
			EffectivePolicy::load_from_paths(Some(&sys_policy), None, None).expect("load policy");

		let inputs = DossierInputs::for_workspace(dir.path(), policy)
			.with_simulator_params(SpecSimulatorParams {
				client_count:        50,
				backoff_base_ms:     400,
				jitter_pct:          85,
				max_retries:         3,
				circuit_breaker_pct: 15,
			})
			.with_dlp_transfers(vec![
				RawDlpTransferEvent {
					timestamp_iso: String::from("2026-12-22T10:00:00Z"),
					source_entity: String::from("UK-LDN"),
					target_entity: String::from("EU-FRA"),
					channel:       String::from("clipboard"),
					preview:       String::from("Client desk inquiry from /Users/trader1/book.csv"),
				},
				RawDlpTransferEvent {
					timestamp_iso: String::from("2026-12-22T10:01:00Z"),
					source_entity: String::from("ZERO-DATA-BLUEPRINT"),
					target_entity: String::from("EU-FRA"),
					channel:       String::from("zero_data_blueprint"),
					preview:       String::from("Retry jitter curve template (0 client bytes)"),
				},
			])
			.with_zero_data_blueprints_cloned(2)
			.with_aidencast_path(&recording_path);

		let dossier = build_dossier(&inputs).expect("build dossier");

		// Core header & org invariants
		assert_eq!(dossier.org.name, "Royal Bank of Canada");
		assert_eq!(dossier.org.domain, "rbc.com");
		assert_eq!(dossier.active_entity, "UK-LDN");
		assert_eq!(dossier.mdm_locked_keys_count, 4);
		assert!(dossier.decisions.found_on_disk);
		assert_eq!(dossier.decisions.intent_summaries.len(), 1);
		assert_eq!(dossier.decisions.answered_decisions.len(), 2);
		assert!(
			BusinessCopy::try_new(
				dossier.decisions.intent_summaries[0]
					.business_summary
					.as_str()
			)
			.is_ok()
		);

		// Spec Lock receipt
		assert!(dossier.spec_lock.all_probes_passed);
		assert_eq!(dossier.spec_lock.probes.len(), 3);
		assert_eq!(dossier.spec_lock.probes[0].id, "TC-001");
		assert_eq!(dossier.spec_lock.probes[1].id, "TC-002");
		assert_eq!(dossier.spec_lock.probes[2].id, "TS-1");

		// Second-reviewer gate verification (bob.risk@rbc.com != alice@rbc.com)
		assert!(dossier.second_reviewer_gates.self_approval_blocked);
		assert_eq!(dossier.second_reviewer_gates.total_gates, 1);
		assert_eq!(dossier.second_reviewer_gates.approved_gates, 1);
		assert_eq!(dossier.second_reviewer_gates.self_approval_violations, 0);
		assert!(dossier.second_reviewer_gates.all_invariants_valid);
		assert!(dossier.second_reviewer_gates.all_gates_approved);

		// DLP ledger
		assert_eq!(dossier.dlp_ledger.blocked_count, 1);
		assert_eq!(dossier.dlp_ledger.allowed_count, 1);
		assert_eq!(dossier.dlp_ledger.zero_data_blueprint_clones, 2);
		assert!(!dossier.dlp_ledger.transfers[0].redacted_preview.contains("/Users/trader1"));
		assert!(dossier.dlp_ledger.transfers[0].redacted_preview.contains("$HOME/book.csv"));

		// Linked .aidencast SHA-256 pointer
		let replay = dossier.aidencast_replay.as_ref().expect("aidencast linked");
		assert!(replay.exists_on_disk);
		assert_eq!(
			replay.sha256.as_deref(),
			Some(sha256_file(&recording_path).expect("hash recording").as_str())
		);

		// Valid seal passes verification
		verify_dossier_manifest(&dossier).expect("manifest verifies cleanly");

		// Mutating ANY field fails closed with TamperedManifest!
		let mut tampered_entity = dossier.clone();
		tampered_entity.active_entity = String::from("US-NYC");
		assert!(matches!(
			verify_dossier_manifest(&tampered_entity),
			Err(DossierError::TamperedManifest { .. })
		));

		let mut tampered_mdm = dossier.clone();
		tampered_mdm.mdm_locked_keys_count = 0;
		assert!(matches!(
			verify_dossier_manifest(&tampered_mdm),
			Err(DossierError::TamperedManifest { .. })
		));

		let mut tampered_decision = dossier.clone();
		tampered_decision.decisions.answered_decisions[0].answer = String::from("Tampered answer");
		assert!(matches!(
			verify_dossier_manifest(&tampered_decision),
			Err(DossierError::TamperedManifest { .. })
		));

		let mut tampered_spec = dossier;
		tampered_spec.spec_lock.p99_recovery_ms = 1;
		assert!(matches!(
			verify_dossier_manifest(&tampered_spec),
			Err(DossierError::TamperedManifest { .. })
		));
	}

	#[test]
	fn outbound_redaction_scrubs_github_openai_bearer_pem_header_and_home_paths() {
		let dir = tempfile::tempdir().expect("tempdir");
		let policy = EffectivePolicy::default();

		let raw_ghp = "ghp_1234567890abcdefghij1234567890abcdef";
		let raw_sk = "sk-proj1234567890abcdefghijklmnop";
		let raw_bearer = "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig";
		let raw_pem_header = "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtokenbodytruncated";
		let raw_home = "/Users/analyst9/private/ledger.csv";

		let inputs = DossierInputs::for_workspace(dir.path(), policy).with_gateway_events(vec![
			RawGatewayAuditEntry {
				event_id:         String::from("GW-001"),
				timestamp_iso:    String::from("2026-12-22T11:00:00Z"),
				source:           String::from("coding_harness"),
				model:            String::from("rbc-frontier-code"),
				entity:           String::from("CA-TOR"),
				prompt_excerpt:   format!(
					"Deploy with {raw_ghp}, key {raw_sk}, auth {raw_bearer} reading {raw_home}"
				),
				response_excerpt: format!("Loaded key fragment:\n{raw_pem_header}"),
			},
		]);

		let dossier = build_dossier(&inputs).expect("build dossier");
		verify_dossier_manifest(&dossier).expect("seal valid");

		let serialized = render_json(&dossier).expect("render json");
		assert!(!serialized.contains(raw_ghp), "ghp token leaked into dossier");
		assert!(!serialized.contains(raw_sk), "sk token leaked into dossier");
		assert!(!serialized.contains("eyJhbGci"), "Bearer token leaked into dossier");
		assert!(
			!serialized.contains("BEGIN RSA PRIVATE KEY"),
			"PEM header leaked into dossier"
		);
		assert!(
			!serialized.contains("MIIEpAIBAAKCAQEA"),
			"PEM body leaked into dossier"
		);
		assert!(!serialized.contains("/Users/analyst9"), "home path leaked into dossier");

		let entry = &dossier.gateway_audit.entries[0];
		assert!(entry.prompt_excerpt.contains("[REDACTED_API_KEY]"));
		assert!(entry.prompt_excerpt.contains("Bearer [REDACTED_TOKEN]"));
		assert!(entry.prompt_excerpt.contains("$HOME/private/ledger.csv"));
		assert!(entry.response_excerpt.contains("[REDACTED_PRIVATE_KEY]"));
		assert!(entry.redacted_tokens_count >= 5);
		assert_eq!(dossier.gateway_audit.total_redacted_tokens, entry.redacted_tokens_count);
	}

	#[test]
	fn formal_second_reviewer_invariant_flags_self_approval_as_invalid() {
		let dir = tempfile::tempdir().expect("tempdir");
		let intent = dir.path().join("aidlcx/active/261222-self-approve-test");
		fs::create_dir_all(intent.join("events")).expect("events dir");
		fs::write(
			intent.join("intent.json"),
			r#"{
				"uuid": "01941234-0000-7000-8000-000000000099",
				"id": "261222-self-approve-test",
				"title": "Risk Policy Override Attempt",
				"scope": "deploy",
				"visibility": "team",
				"createdBy": "alice@rbc.com",
				"repos": ["risk-engine"]
			}"#,
		)
		.expect("intent.json");
		fs::write(
			intent.join("events/alice.jsonl"),
			concat!(
				"{\"eventId\":\"e1\",\"seq\":1,\"epoch\":1,\"type\":\"INTENT_CREATED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:00:00Z\",\"payload\":{\"phase\":\"operation\",\"stage\":\"4.2\"}}\n",
				"{\"eventId\":\"e2\",\"seq\":2,\"epoch\":1,\"type\":\"GATE_OPENED\",\"actor\":{\"email\":\"alice@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:05:00Z\",\"payload\":{\"gateId\":\"deploy-prod\",\"kind\":\"formal_second_reviewer\",\"artifactTreeSha\":\"deadbeef0123456789abcdef\"}}\n",
				"{\"eventId\":\"e3\",\"seq\":3,\"epoch\":1,\"type\":\"GATE_APPROVED\",\"actor\":{\"email\":\"ALICE@RBC.COM\"},\"occurredAtIso\":\"2026-12-22T09:06:00Z\",\"payload\":{\"gateId\":\"deploy-prod\",\"artifactTreeSha\":\"deadbeef0123456789abcdef\"}}\n"
			),
		)
		.expect("events");

		let inputs = DossierInputs::for_workspace(dir.path(), EffectivePolicy::default());
		let dossier = build_dossier(&inputs).expect("build dossier");
		verify_dossier_manifest(&dossier).expect("manifest still tamper-evident");

		let audit = &dossier.second_reviewer_gates;
		assert!(audit.self_approval_blocked);
		assert_eq!(audit.total_gates, 1);
		assert_eq!(audit.approved_gates, 0);
		assert_eq!(audit.self_approval_violations, 1);
		assert!(!audit.all_invariants_valid);
		assert!(!audit.all_gates_approved);
		assert!(audit.receipts[0].self_approval_violation);
		assert!(!audit.receipts[0].invariant_valid);
		assert!(audit.receipts[0].verdict.contains("self-approval violation"));

		// Distinct second reviewer passes cleanly
		let valid_gate = verify_second_reviewer_gate(
			"261222-self-approve-test",
			"Risk Policy Override Attempt",
			"deploy-prod",
			"formal_second_reviewer",
			"approved",
			Some("alice@rbc.com"),
			Some("carol.compliance@rbc.com"),
			"deadbeef0123",
			Some(String::from("PR#901")),
		);
		assert!(valid_gate.self_approval_blocked);
		assert!(!valid_gate.self_approval_violation);
		assert!(valid_gate.invariant_valid);
	}

	#[test]
	fn write_dossier_bundle_writes_all_artifacts_zero_cdn_and_verifies_checksums_on_disk() {
		let dir = tempfile::tempdir().expect("tempdir");
		let out_dir = dir.path().join("compliance-bundle");
		let _rec = setup_real_aidlcx_workspace(dir.path());

		let inputs = DossierInputs::for_workspace(dir.path(), EffectivePolicy::default())
			.with_zero_data_blueprints_cloned(3);
		let dossier = build_dossier(&inputs).expect("build dossier");

		let receipt =
			write_dossier_bundle(&out_dir, &dossier, ExportFormat::All).expect("write bundle");
		assert_eq!(receipt.files.len(), 3);
		assert!(out_dir.join("dossier.json").is_file());
		assert!(out_dir.join("dossier.md").is_file());
		assert!(out_dir.join("dossier.html").is_file());
		assert!(out_dir.join("MANIFEST.sha256").is_file());

		// Verify every checksum in MANIFEST.sha256 matches real on-disk files AND manifest_sha256
		let report = verify_dossier_bundle(&out_dir).expect("verify bundle");
		assert!(report.integrity_passed);
		assert_eq!(report.verified_files, 3);
		assert_eq!(report.dossier_id.as_deref(), Some(dossier.dossier_id.as_str()));
		assert_eq!(report.manifest_sha256.as_deref(), Some(dossier.manifest_sha256.as_str()));

		// Verify dossier.html contains ZERO external CDN links (http:// or https:// in tags)
		let html = fs::read_to_string(out_dir.join("dossier.html")).expect("read html");
		assert!(html.contains("Royal Bank of Canada"));
		assert!(html.contains(&dossier.manifest_sha256));
		assert!(!html.contains("<script src=\"http"));
		assert!(!html.contains("<link href=\"http"));
		assert!(!html.contains("fonts.googleapis.com"));
		assert!(!html.contains("cdn.jsdelivr.net"));

		// Verify dossier.md contains executive sections & manifest digest
		let md = fs::read_to_string(out_dir.join("dossier.md")).expect("read md");
		assert!(md.contains("# Phase 4 Regulatory Flight Recorder Dossier"));
		assert!(md.contains(&dossier.manifest_sha256));
		assert!(md.contains("TC-001"));
		assert!(md.contains("TS-1"));

		// Single-file JSON round-trip verification passes
		let reloaded = verify_dossier_file(&out_dir.join("dossier.json")).expect("verify json");
		assert_eq!(reloaded, dossier);

		// Tampering with dossier.md on disk causes bundle verification to FAIL fail-closed
		fs::write(out_dir.join("dossier.md"), "# Tampered report\n").expect("tamper md");
		assert!(matches!(
			verify_dossier_bundle(&out_dir),
			Err(DossierError::ChecksumMismatch { ref file, .. }) if file == "dossier.md"
		));

		// Attempting to export a tampered dossier fails closed before touching disk
		let mut tampered = dossier;
		tampered.org.domain = String::from("tampered.rbc.com");
		let blocked_dir = dir.path().join("should-not-exist");
		assert!(matches!(
			write_dossier_bundle(&blocked_dir, &tampered, ExportFormat::All),
			Err(DossierError::TamperedManifest { .. })
		));
		assert!(!blocked_dir.exists());
	}

	#[test]
	fn construction_phase_self_approval_uses_created_by_fallback_and_disk_gateway_log_redacts() {
		let dir = tempfile::tempdir().expect("tempdir");
		let intent = dir.path().join("aidlcx/active/261222-construction-check");
		fs::create_dir_all(intent.join("events")).expect("events dir");
		fs::write(
			intent.join("intent.json"),
			r#"{
				"uuid": "01941234-0000-7000-8000-000000000077",
				"id": "261222-construction-check",
				"title": "Liquidity Engine <script>alert(1)</script>",
				"scope": "build",
				"visibility": "team",
				"createdBy": "owner.dev@rbc.com",
				"repos": ["liquidity-core"]
			}"#,
		)
		.expect("intent.json");
		fs::write(
			intent.join("events/owner.jsonl"),
			concat!(
				"{\"eventId\":\"e1\",\"seq\":1,\"epoch\":1,\"type\":\"INTENT_CREATED\",\"actor\":{\"email\":\"owner.dev@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:00:00Z\",\"payload\":{\"phase\":\"inception\",\"stage\":\"2.7\"}}\n",
				"{\"eventId\":\"e2\",\"seq\":2,\"epoch\":1,\"type\":\"PHASE_CHANGED\",\"actor\":{\"email\":\"owner.dev@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:05:00Z\",\"payload\":{\"toPhase\":\"construction\",\"stage\":\"3.1\"}}\n",
				"{\"eventId\":\"e3\",\"seq\":3,\"epoch\":1,\"type\":\"GATE_OPENED\",\"actor\":{\"email\":\"owner.dev@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:06:00Z\",\"payload\":{\"gateId\":\"spec-lock\",\"kind\":\"formal_second_reviewer\",\"artifactTreeSha\":\"1234567890abcdef12345678\"}}\n",
				"{\"eventId\":\"e4\",\"seq\":4,\"epoch\":1,\"type\":\"GATE_APPROVED\",\"actor\":{\"email\":\"owner.dev@rbc.com\"},\"occurredAtIso\":\"2026-12-22T09:07:00Z\",\"payload\":{\"gateId\":\"spec-lock\",\"artifactTreeSha\":\"1234567890abcdef12345678\"}}\n"
			),
		)
		.expect("events");

		// Real on-disk gateway-audit.jsonl with an embedded secret
		fs::write(
			dir.path().join("aidlcx/gateway-audit.jsonl"),
			"{\"event_id\":\"GW-DISK-1\",\"timestamp_iso\":\"2026-12-22T09:10:00Z\",\"source\":\"aiden_companion\",\"model\":\"rbc-companion\",\"entity\":\"CA-TOR\",\"prompt_excerpt\":\"Check AKIAIOSFODNN7EXAMPLE in /home/dev1/key\",\"response_excerpt\":\"Done\"}\n",
		)
		.expect("gateway-audit.jsonl");

		let missing_cast = dir.path().join("does-not-exist.aidencast");
		let inputs = DossierInputs::for_workspace(dir.path(), EffectivePolicy::default())
			.with_aidencast_path(&missing_cast);
		let dossier = build_dossier(&inputs).expect("build dossier");
		verify_dossier_manifest(&dossier).expect("verify manifest");

		// Construction phase cleared card.owner in fold, yet createdBy fallback catches self-approval!
		assert_eq!(dossier.second_reviewer_gates.self_approval_violations, 1);
		assert!(!dossier.second_reviewer_gates.all_invariants_valid);

		// Disk gateway audit ingested and scrubbed
		assert_eq!(dossier.gateway_audit.total_events, 1);
		assert!(!dossier.gateway_audit.entries[0].prompt_excerpt.contains("AKIAIOSFODNN7EXAMPLE"));
		assert!(!dossier.gateway_audit.entries[0].prompt_excerpt.contains("/home/dev1"));
		assert!(dossier.gateway_audit.entries[0].prompt_excerpt.contains("$HOME/key"));

		// Missing .aidencast reported honestly without fabricating a digest
		let ptr = dossier.aidencast_replay.as_ref().expect("pointer present");
		assert!(!ptr.exists_on_disk);
		assert!(ptr.sha256.is_none());

		// HTML escapes untrusted script tags from intent titles
		let html = render_html(&dossier);
		assert!(!html.contains("<script>alert(1)</script>"));
		assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
	}
}
