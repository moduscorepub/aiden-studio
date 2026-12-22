//! Zero-PII institutional pilot desk productivity & governance telemetry
//! ledger and safety-constrained Bun-free cutover scorecard for RBC Aiden
//! Studio (`Royal Bank of Canada` / `rbc.com`).
//!
//! # Guarantees
//! 1. **Zero-PII Outbound Scrubbing:** Every free-text audit note and entity
//!    label passes through [`aiden_policy::EffectivePolicy::redact_outbound`]
//!    plus a truncated-PEM header guard before writing to disk.
//! 2. **Tamper-Evident `SHA-256` Hash-Chained `JSONL`:** Every appended record
//!    links to the previous record's canonical `SHA-256` digest; mutating,
//!    reordering, or truncating any line causes
//!    [`PilotTelemetryStore::read_all`] and [`verify_chain`] to fail closed.
//! 3. **Fail-Closed Bun-Free Cutover Gate:** [`evaluate_bun_cutover`] requires
//!    zero regression escapes, zero `DLP` escapes, `100%` shadow parity across
//!    at least `6` bare-Git `TCK` drills with `0` divergences, and positive
//!    insight-to-spec lead-time compression before authorizing cutover.

pub mod metrics;
pub mod scorecard;

pub use crate::{
	metrics::{
		ChainVerificationReport, GENESIS_CHAIN_HASH, PilotEvent, PilotPod, PilotTelemetryRecord,
		PilotTelemetryStore, TELEMETRY_SCHEMA_VERSION, TelemetryError, build_chained_records,
		compute_record_hash, scrub_telemetry_text, sha256_hex, verify_chain, verify_record_hash,
	},
	scorecard::{CutoverVerdict, MIN_SHADOW_PARITY_DRILLS, PilotScorecard, evaluate_bun_cutover},
};

#[cfg(test)]
mod tests {
	use std::fs;

	use aiden_policy::EffectivePolicy;

	use super::*;

	#[test]
	fn outbound_secret_scrubbing_jsonl_append_reload_and_chain_integrity() {
		let dir = tempfile::tempdir().expect("tempdir");
		let ledger_path = dir.path().join("pilot-telemetry.jsonl");
		let store = PilotTelemetryStore::open(&ledger_path);
		let policy = EffectivePolicy::default();

		// Append record 1 containing raw API keys, Bearer token, PEM key, and
		// workstation path.
		let dirty_note = "spec note key=sk-ant-api03-secretvalue1234567890 \
		                  gh=ghp_1234567890abcdefghij1234567890 auth=Bearer \
		                  eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig \
		                  path=/Users/trader42/desk-book.csv -----BEGIN RSA PRIVATE \
		                  KEY-----\nMIIEpAIBAAKCAQEA\n-----END RSA PRIVATE KEY-----";
		let rec1 = store
			.append_at(
				PilotEvent::SpecLocked {
					pod:                   PilotPod::CoreEngineeringAidenCode,
					entity:                String::from("CA-TOR"),
					insight_to_spec_hours: 8.5,
					baseline_hours:        40.0,
				},
				Some(dirty_note),
				"2026-12-22T09:00:00Z",
				&policy,
			)
			.expect("append rec1");

		assert_eq!(rec1.seq, 1);
		assert_eq!(rec1.prev_hash, GENESIS_CHAIN_HASH);
		assert!(rec1.redacted_tokens >= 5);
		let scrubbed = rec1.note.as_deref().expect("scrubbed note");
		assert!(!scrubbed.contains("sk-ant-"));
		assert!(!scrubbed.contains("ghp_"));
		assert!(!scrubbed.contains("eyJhbGci"));
		assert!(!scrubbed.contains("/Users/trader42"));
		assert!(!scrubbed.contains("MIIEpAIBAAKCAQEA"));
		assert!(scrubbed.contains("[REDACTED_API_KEY]"));
		assert!(scrubbed.contains("Bearer [REDACTED_TOKEN]"));
		assert!(scrubbed.contains("$HOME/desk-book.csv"));
		assert!(scrubbed.contains("[REDACTED_PRIVATE_KEY]"));

		// Verify raw disk file also contains zero secret leakage.
		let raw_on_disk = fs::read_to_string(&ledger_path).expect("read ledger");
		assert!(!raw_on_disk.contains("sk-ant-"));
		assert!(!raw_on_disk.contains("ghp_"));
		assert!(!raw_on_disk.contains("eyJhbGci"));
		assert!(!raw_on_disk.contains("/Users/trader42"));
		assert!(!raw_on_disk.contains("MIIEpAIBAAKCAQEA"));

		// Append record 2 with a truncated PEM header (no closing END block).
		let rec2 = store
			.append_at(
				PilotEvent::ShadowParityRun { drills_passed: 6, drills_total: 6, divergences: 0 },
				Some("debug -----BEGIN EC PRIVATE KEY----- truncated-bytes"),
				"2026-12-22T10:00:00Z",
				&policy,
			)
			.expect("append rec2");

		assert_eq!(rec2.seq, 2);
		assert_eq!(rec2.prev_hash, rec1.record_hash);
		assert_eq!(rec2.redacted_tokens, 1);
		assert!(
			!rec2
				.note
				.as_deref()
				.expect("rec2 note")
				.contains("truncated-bytes")
		);

		// Reload and verify entire SHA-256 chain cleanly.
		let loaded = store.read_all().expect("reload clean ledger");
		assert_eq!(loaded.len(), 2);
		assert_eq!(loaded[0], rec1);
		assert_eq!(loaded[1], rec2);
		let verification = store.verify_ledger().expect("verify clean chain");
		assert!(verification.chain_valid);
		assert_eq!(verification.record_count, 2);
		assert_eq!(verification.head_hash, rec2.record_hash);

		// Tamper with a single numeric metric on disk and assert fail-closed
		// rejection.
		let tampered = raw_on_disk
			+ &fs::read_to_string(&ledger_path)
				.expect("read")
				.lines()
				.nth(1)
				.expect("line 2")
				.replace("\"drills_passed\":6", "\"drills_passed\":5")
			+ "\n";
		fs::write(&ledger_path, tampered).expect("write tampered ledger");
		let err = store
			.read_all()
			.expect_err("tampered record must fail closed");
		assert!(matches!(err, TelemetryError::TamperedRecordHash { seq: 2, .. }));

		// Rewrite with a broken prev_hash link on record 2 and verify
		// BrokenChainLink failure.
		let mut forged_rec2 = rec2;
		forged_rec2.prev_hash = String::from(GENESIS_CHAIN_HASH);
		forged_rec2.record_hash = compute_record_hash(&forged_rec2).expect("rehash");
		let broken_chain_jsonl = format!(
			"{}\n{}\n",
			serde_json::to_string(&rec1).expect("json1"),
			serde_json::to_string(&forged_rec2).expect("json2"),
		);
		fs::write(&ledger_path, broken_chain_jsonl).expect("write broken chain");
		let chain_err = store
			.read_all()
			.expect_err("broken prev_hash link must fail closed");
		assert!(matches!(chain_err, TelemetryError::BrokenChainLink { seq: 2, .. }));

		// Rewrite with a sequence number gap and verify InvalidSequence failure.
		let mut gapped_rec2 = forged_rec2;
		gapped_rec2.seq = 3;
		gapped_rec2.prev_hash.clone_from(&rec1.record_hash);
		gapped_rec2.record_hash = compute_record_hash(&gapped_rec2).expect("rehash");
		let gapped_jsonl = format!(
			"{}\n{}\n",
			serde_json::to_string(&rec1).expect("json1"),
			serde_json::to_string(&gapped_rec2).expect("json2"),
		);
		fs::write(&ledger_path, gapped_jsonl).expect("write gapped chain");
		let seq_err = store.read_all().expect_err("sequence gap must fail closed");
		assert!(matches!(seq_err, TelemetryError::InvalidSequence {
			index:    2,
			expected: 2,
			actual:   3,
		}));
	}

	#[test]
	fn cutover_gate_ready_hold_and_rollback_verdicts() {
		// 1. Seeded RBC Day 61-90 baseline passes all cutover criteria cleanly.
		let baseline = PilotScorecard::rbc_pilot_baseline();
		assert!(baseline.lead_time_compression_pct > 70.0);
		assert_eq!(baseline.shadow_parity_drills_passed, 12);
		assert_eq!(baseline.shadow_parity_drills_total, 12);
		assert_eq!(baseline.shadow_parity_divergences, 0);
		assert_eq!(baseline.shadow_parity_pct, 100.0);
		assert_eq!(baseline.regression_escapes, 0);
		assert_eq!(baseline.dlp_escapes, 0);
		assert_eq!(baseline.lmd_verified_timing_lift_pct, 75.0);
		assert_eq!(baseline.self_approval_attempts_blocked, 2);
		assert!(baseline.chain_head_hash.is_some());
		assert_eq!(evaluate_bun_cutover(&baseline), CutoverVerdict::ReadyForBunFreeCutover);

		// 2. A single shadow parity divergence forces HoldShadowMode.
		let mut one_divergence = baseline.clone();
		one_divergence.shadow_parity_divergences = 1;
		one_divergence.shadow_parity_pct = (11.0 / 12.0) * 100.0;
		let hold_div = evaluate_bun_cutover(&one_divergence);
		assert!(
			matches!(hold_div, CutoverVerdict::HoldShadowMode { ref blockers } if !blockers.is_empty())
		);
		assert!(!hold_div.is_ready());
		assert!(!hold_div.requires_rollback());

		// 3. Fewer than 6 passing drills forces HoldShadowMode even with 0
		//    divergences.
		let under_drilled = PilotScorecard::from_events(&[
			PilotEvent::SpecLocked {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				insight_to_spec_hours: 10.0,
				baseline_hours:        40.0,
			},
			PilotEvent::ShadowParityRun { drills_passed: 5, drills_total: 5, divergences: 0 },
		]);
		assert!(matches!(
			evaluate_bun_cutover(&under_drilled),
			CutoverVerdict::HoldShadowMode { ref blockers } if !blockers.is_empty()
		));

		// 4. A single DLP escape triggers RollbackRequired (even if shadow parity
		//    is 100%).
		let mut dlp_escape = baseline;
		dlp_escape.dlp_escapes = 1;
		let dlp_verdict = evaluate_bun_cutover(&dlp_escape);
		assert!(matches!(
			dlp_verdict,
			CutoverVerdict::RollbackRequired { ref violations }
				if violations.iter().any(|v| v.contains("DLP escape"))
		));
		assert!(dlp_verdict.requires_rollback());

		// 5. A single production regression escape triggers RollbackRequired (and
		//    outranks Hold).
		let mut reg_escape = one_divergence;
		reg_escape.regression_escapes = 1;
		let reg_verdict = evaluate_bun_cutover(&reg_escape);
		assert!(matches!(
			reg_verdict,
			CutoverVerdict::RollbackRequired { ref violations }
				if violations.iter().any(|v| v.contains("regression escape"))
		));
		assert!(reg_verdict.requires_rollback());

		// 6. An empty scorecard holds shadow mode fail-closed.
		let empty = PilotScorecard::from_events(&[]);
		assert!(matches!(
			evaluate_bun_cutover(&empty),
			CutoverVerdict::HoldShadowMode { ref blockers } if blockers.len() >= 2
		));
	}

	#[test]
	fn scorecard_aggregates_medians_lmd_truthfulness_and_pod_counts() {
		let events = vec![
			PilotEvent::SpecLocked {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				insight_to_spec_hours: 6.0,
				baseline_hours:        30.0,
			},
			PilotEvent::SpecLocked {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("UK-LDN"),
				insight_to_spec_hours: 12.0,
				baseline_hours:        50.0,
			},
			PilotEvent::SpecLocked {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("US-NYC"),
				insight_to_spec_hours: 18.0,
				baseline_hours:        40.0,
			},
			PilotEvent::GateReviewed {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				turnaround_minutes:    10.0,
				self_approval_blocked: true,
			},
			PilotEvent::GateReviewed {
				pod:                   PilotPod::FrontOfficeAlphaDesk,
				entity:                String::from("UK-LDN"),
				turnaround_minutes:    30.0,
				self_approval_blocked: false,
			},
			PilotEvent::RegressionCheck {
				pod:             PilotPod::CoreEngineeringAidenCode,
				ts1_caught:      true,
				escaped_to_prod: false,
			},
			PilotEvent::RegressionCheck {
				pod:             PilotPod::FrontOfficeAlphaDesk,
				ts1_caught:      false,
				escaped_to_prod: false,
			},
			// Mislabelled verified_lift=true with non-positive ci95_low must NOT
			// count as verified!
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("EU-FRA"),
				timing_bits_per_rfq: 0.010,
				ci95_low:            -0.002,
				verified_lift:       true,
			},
			PilotEvent::LmdSignalScored {
				pod:                 PilotPod::FrontOfficeAlphaDesk,
				entity:              String::from("UK-LDN"),
				timing_bits_per_rfq: 0.050,
				ci95_low:            0.020,
				verified_lift:       true,
			},
			PilotEvent::ShadowParityRun { drills_passed: 6, drills_total: 6, divergences: 0 },
			PilotEvent::DlpEnforcement { blocked: true, escaped: false },
		];

		let card = PilotScorecard::from_events(&events);
		assert_eq!(card.median_insight_to_spec_hours, 12.0);
		assert_eq!(card.baseline_insight_to_spec_hours, 40.0);
		assert!((card.lead_time_compression_pct - 70.0).abs() < 1e-9);
		assert_eq!(card.median_gate_turnaround_minutes, 20.0);
		assert_eq!(card.self_approval_attempts_blocked, 1);
		assert!((card.ts1_regression_catch_rate_pct - 50.0).abs() < 1e-9);
		assert_eq!(card.regression_escapes, 0);
		assert!((card.lmd_verified_timing_lift_pct - 50.0).abs() < 1e-9);
		assert!((card.mean_timing_bits_per_rfq - 0.030).abs() < 1e-9);
		assert_eq!(card.shadow_parity_pct, 100.0);
		assert_eq!(card.dlp_blocks, 1);
		assert_eq!(card.dlp_escapes, 0);
		assert_eq!(card.pod1_events, 3);
		assert_eq!(card.pod2_events, 6);
		assert_eq!(card.total_events, 11);
		assert_eq!(card.evaluate_cutover(), CutoverVerdict::ReadyForBunFreeCutover);
	}

	#[test]
	fn invalid_metrics_are_rejected_before_writing_to_disk() {
		let dir = tempfile::tempdir().expect("tempdir");
		let store = PilotTelemetryStore::open(dir.path().join("invalid.jsonl"));
		let policy = EffectivePolicy::default();

		let neg = store.append(
			PilotEvent::SpecLocked {
				pod:                   PilotPod::CoreEngineeringAidenCode,
				entity:                String::from("CA-TOR"),
				insight_to_spec_hours: -1.0,
				baseline_hours:        20.0,
			},
			None,
			&policy,
		);
		assert!(matches!(
			neg,
			Err(TelemetryError::InvalidMetric { field: "insight_to_spec_hours", .. })
		));

		let over_drilled = store.append(
			PilotEvent::ShadowParityRun { drills_passed: 7, drills_total: 6, divergences: 0 },
			None,
			&policy,
		);
		assert!(matches!(
			over_drilled,
			Err(TelemetryError::InvalidMetric { field: "drills_passed", .. })
		));
		assert!(!store.path().exists());
	}

	#[test]
	fn baseline_records_pass_cryptographic_chain_verification() {
		let records = PilotScorecard::rbc_pilot_baseline_records();
		let report = verify_chain(&records).expect("baseline chain valid");
		assert!(report.chain_valid);
		assert_eq!(report.record_count, records.len());
		assert_eq!(report.head_hash, records.last().expect("non-empty").record_hash);

		let dir = tempfile::tempdir().expect("tempdir");
		let path = dir.path().join("baseline.jsonl");
		let store = PilotTelemetryStore::open(&path);
		let entries: Vec<(PilotEvent, Option<String>, String)> = records
			.iter()
			.map(|r| (r.event.clone(), r.note.clone(), r.recorded_at_iso.clone()))
			.collect();
		store
			.append_batch_at(&entries, &EffectivePolicy::default())
			.expect("persist baseline batch");
		let reloaded = store.read_all().expect("reload baseline");
		let reloaded_card = PilotScorecard::from_records(&reloaded);
		assert_eq!(reloaded_card, PilotScorecard::rbc_pilot_baseline());
		assert_eq!(reloaded_card.evaluate_cutover(), CutoverVerdict::ReadyForBunFreeCutover);
	}

	#[test]
	fn live_timestamp_append_and_pod_parsing_round_trip() {
		let dir = tempfile::tempdir().expect("tempdir");
		let store = PilotTelemetryStore::open(dir.path().join("nested/live.jsonl"));
		let policy = EffectivePolicy::default();

		assert_eq!(PilotPod::parse("pod1"), Some(PilotPod::CoreEngineeringAidenCode));
		assert_eq!(PilotPod::parse("desk"), Some(PilotPod::FrontOfficeAlphaDesk));
		assert_eq!(PilotPod::parse("unknown"), None);

		let rec = store
			.append(
				PilotEvent::DlpEnforcement { blocked: true, escaped: false },
				Some("blocked transfer from /home/analyst9/positions.csv"),
				&policy,
			)
			.expect("live append");
		assert_eq!(rec.seq, 1);
		assert!(!rec.recorded_at_iso.is_empty());
		assert_eq!(rec.redacted_tokens, 1);
		assert_eq!(rec.note.as_deref(), Some("blocked transfer from $HOME/positions.csv"));
		let report = store.verify_ledger().expect("verify live ledger");
		assert!(report.chain_valid);
		assert_eq!(report.record_count, 1);
	}
}
