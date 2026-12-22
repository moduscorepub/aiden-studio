//! Guardrailed RBC Desk Ontology & Reconciliation Connector (`aiden-ontology`).
//!
//! Combines four zero-mock institutional subsystems for Front-Office desk
//! reconciliation and live market telemetry:
//! 1. [`counterparty`] — Two-tier counterparty hierarchy (`FirmGroup` recall vs
//!    exact `LegalEntity` `LP`/`LLC` booking) with cycle-safe `GLEIF` parent
//!    walks, deterministic 9-step precedence ladder, and automatic unmapped
//!    exception queueing.
//! 2. [`aql`] — Strictly read-only guardrailed `ArangoDB` AQL builder enforcing
//!    identifier validation, `@bind_vars`-only parameterization, mutation
//!    rejection, and hard window/cardinality caps (`24h`, `50` rooms, `1000`
//!    messages).
//! 3. [`pg17`] — `PostgreSQL` 17 Class-A append-only reconciliation ledger with
//!    `single_count_attribution` (`<= 1.0` share across desks per
//!    `execution_event_id`), `supersedes_id` linear lineage, `SHA-256`-sealed
//!    `JSONL` persistence, and strictly `SELECT`-only `$1..$N` SQL builder.
//! 4. [`solace`] — `Solace` Event Mesh / `Bloomberg` IB `NDJSON` stream adapter
//!    enforcing the 7 AM stale-feed safety circuit breaker (`1500ms` lag cap +
//!    heartbeat watchdog) and
//!    [`EffectivePolicy::is_clipboard_transfer_allowed`] legal-entity
//!    ring-fence DLP.

pub mod aql;
pub mod counterparty;
pub mod pg17;
pub mod solace;

use std::{
	io::{BufReader, Write as _},
	net::{Shutdown, TcpListener, TcpStream},
};

use aiden_policy::EffectivePolicy;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub use crate::{
	aql::{
		AqlError, AqlQuery, ArangoSchemaConfig, MAX_MESSAGES, MAX_ROOMS, MAX_WINDOW_HOURS,
		ParticipantWindowParams, assert_read_only_aql, build_header_inspection_query,
		build_participant_window_query,
	},
	counterparty::{
		AliasKind, CounterpartyError, CounterpartyQuery, CounterpartyResolver,
		DEFAULT_MAX_GLEIF_DEPTH, FirmGroup, LegalEntity, ResolutionMethod, ResolutionResult,
		UnmappedRecord, extract_core_name, normalize_email_domain, normalize_token, validate_lei,
	},
	pg17::{
		AttributionRecord, ClassAEvidenceLedger, DerivationMethod, EvidenceLabel, ExecutionEvent,
		LedgerEntry, LinkTier, MAX_PG17_LIMIT, PG17_SCHEMA, Pg17Error, Pg17EvidenceQueryFilter,
		Pg17EvidenceTable, Pg17Param, Pg17Query, RevenueBasis, TimeKind, TradeChatLink,
		VerificationStage, assert_read_only_sql, build_pg17_readonly_evidence_query,
	},
	solace::{
		BreakerState, DEFAULT_HEARTBEAT_TIMEOUT_MS, DEFAULT_MAX_LAG_MS, IngestedFeedEvent,
		RejectedFeedLine, SolaceError, SolaceFeedMessage, StaleFeedBreaker, StreamIngestSummary,
	},
};

/// Single diagnostic check inside [`OntologySelftestReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntologyCheck {
	/// Short machine-readable check name.
	pub name:   String,
	/// `true` when the invariant passed fail-closed.
	pub passed: bool,
	/// Concise quantitative summary of the verified behavior.
	pub detail: String,
}

/// Aggregated result of [`run_selftest`] covering all four ontology subsystems.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OntologySelftestReport {
	/// `true` iff every subsystem invariant passed.
	pub all_passed: bool,
	/// Individual check verdicts.
	pub checks:     Vec<OntologyCheck>,
}

/// Runs a live zero-mock self-test across all four `aiden-ontology` subsystems.
///
/// Exercises two-tier counterparty resolution, read-only `ArangoDB` AQL guards,
/// `PG17` Class-A single-count attribution and read-only SQL guards, plus real
/// loopback TCP `Solace` stale-feed breaker and legal-entity ring-fence DLP.
#[must_use]
pub fn run_selftest(policy: &EffectivePolicy) -> OntologySelftestReport {
	let mut checks = Vec::with_capacity(4);

	// 1. Two-tier counterparty resolver check (LP vs LLC + GLEIF + unmapped
	//    queue)
	let mut resolver = CounterpartyResolver::rbc_pilot_directory();
	let lp =
		resolver.resolve_trade_counterparty(Some("213800THAMESLDFLP001"), None, None, "selftest");
	let llc =
		resolver.resolve_trade_counterparty(Some("213800THAMESLDFLL002"), None, None, "selftest");
	let gleif =
		resolver.resolve_trade_counterparty(Some("213800THAMESSUBFD003"), None, None, "selftest");
	let unseen = resolver.resolve_token("UNSEEN DESK COUNTERPARTY", "selftest");
	let cp_ok = lp.matched
		&& llc.matched
		&& lp.firm_group_id == llc.firm_group_id
		&& lp
			.legal_entity
			.as_ref()
			.and_then(|e| e.entity_form.as_deref())
			== Some("LP")
		&& llc
			.legal_entity
			.as_ref()
			.and_then(|e| e.entity_form.as_deref())
			== Some("LLC")
		&& gleif.method == ResolutionMethod::GleifParentLei
		&& !unseen.matched
		&& resolver.unmapped_count() == 1;
	checks.push(OntologyCheck {
		name:   String::from("counterparty_two_tier_and_gleif"),
		passed: cp_ok,
		detail: format!(
			"groups={} leis={} lp_vs_llc_preserved={} gleif_parent={} unmapped_queued={}",
			resolver.group_count(),
			resolver.legal_entity_lei_count(),
			lp.legal_entity.as_ref().map(|e| &e.lei) != llc.legal_entity.as_ref().map(|e| &e.lei),
			gleif.method.as_str(),
			resolver.unmapped_count(),
		),
	});

	// 2. Read-only ArangoDB AQL guard + bounded query builder
	let schema = ArangoSchemaConfig::default();
	let aql_rejects_remove = assert_read_only_aql("FOR m IN messages REMOVE m IN messages").is_err();
	let aql_rejects_upsert =
		assert_read_only_aql("UPSERT { _key: '1' } INSERT {} UPDATE {} IN messages").is_err();
	let start = "2026-12-07T08:00:00Z"
		.parse::<Timestamp>()
		.expect("valid start");
	let end = "2026-12-07T10:00:00Z"
		.parse::<Timestamp>()
		.expect("valid end");
	let params = ParticipantWindowParams::new(
		vec![String::from("sp-uk-01")],
		vec![String::from("90422"), String::from("THAMES LDI")],
		start,
		end,
	);
	let built_aql = build_participant_window_query(&params, &schema);
	let aql_ok = aql_rejects_remove
		&& aql_rejects_upsert
		&& built_aql
			.as_ref()
			.is_ok_and(|q| q.query.contains("DATE_TIMESTAMP") && q.bind_vars.len() == 9);
	checks.push(OntologyCheck {
		name:   String::from("arango_readonly_aql_guard"),
		passed: aql_ok,
		detail: format!(
			"remove_blocked={aql_rejects_remove} upsert_blocked={aql_rejects_upsert} bind_vars={}",
			built_aql.map_or(0, |q| q.bind_vars.len()),
		),
	});

	// 3. PG17 Class-A single-count attribution + append-only + read-only SQL
	//    guard
	let mut ledger = ClassAEvidenceLedger::new();
	let exec_ok = ledger
		.append_execution_event(ExecutionEvent {
			exec_event_id:     1,
			trade_id:          Some(String::from("UTI-SELFTEST-01")),
			inquiry_id:        Some(String::from("INQ-ST-01")),
			correlation_id:    Some(String::from("CORR-ST-01")),
			desk_id:           Some(String::from("UK_GILT_RATES")),
			source_system:     String::from("OMS_RATES"),
			time_kind:         TimeKind::TradeExecution,
			derivation_method: DerivationMethod::Captured,
			event_time_utc:    String::from("2026-12-07T09:15:00Z"),
			original_tz:       String::from("UTC"),
			source_clock:      String::from("OMS_CLOCK"),
			confidence:        Some(1.0),
			evidence_msg_id:   None,
			evidence_quote:    None,
			supersedes_id:     None,
			recorded_at_utc:   String::from("2026-12-07T09:15:01Z"),
			idempotency_key:   String::from("ST:EXEC:1"),
		})
		.is_ok();
	let attr_a = ledger
		.append_attribution(AttributionRecord {
			attribution_id:         1,
			execution_event_id:     1,
			trade_id:               String::from("UTI-SELFTEST-01"),
			method_version:         String::from("v1.0"),
			link_id:                1,
			evidence_label:         EvidenceLabel::Linked,
			desk_id:                String::from("UK_GILT_SALES"),
			attributed_share:       0.70,
			revenue_basis:          RevenueBasis::GrossSalesCredit,
			booked_revenue_usd:     70_000.0,
			idea_recorded_at_utc:   String::from("2026-12-07T09:10:00Z"),
			earliest_exec_time_utc: String::from("2026-12-07T09:15:00Z"),
			supersedes_id:          None,
			recorded_at_utc:        String::from("2026-12-07T09:16:00Z"),
		})
		.is_ok();
	let double_count_blocked = ledger
		.append_attribution(AttributionRecord {
			attribution_id:         2,
			execution_event_id:     1,
			trade_id:               String::from("UTI-SELFTEST-01"),
			method_version:         String::from("v1.0"),
			link_id:                1,
			evidence_label:         EvidenceLabel::Linked,
			desk_id:                String::from("EU_RATES_SALES"),
			attributed_share:       0.40,
			revenue_basis:          RevenueBasis::GrossSalesCredit,
			booked_revenue_usd:     40_000.0,
			idea_recorded_at_utc:   String::from("2026-12-07T09:11:00Z"),
			earliest_exec_time_utc: String::from("2026-12-07T09:15:00Z"),
			supersedes_id:          None,
			recorded_at_utc:        String::from("2026-12-07T09:16:05Z"),
		})
		.is_err();
	let sql_drop_blocked = assert_read_only_sql("DROP TABLE trade_recon.attribution").is_err();
	let mut filter = Pg17EvidenceQueryFilter::for_table(Pg17EvidenceTable::Attribution);
	filter.trade_id = Some(String::from("UTI-SELFTEST-01"));
	let built_sql = build_pg17_readonly_evidence_query(&filter);
	let pg_ok = exec_ok && attr_a && double_count_blocked && sql_drop_blocked && built_sql.is_ok();
	checks.push(OntologyCheck {
		name:   String::from("pg17_class_a_and_readonly_sql"),
		passed: pg_ok,
		detail: format!(
			"double_count_blocked={double_count_blocked} drop_blocked={sql_drop_blocked} \
			 active_share={:.2}",
			ledger.active_attribution_share(1, "v1.0"),
		),
	});

	// 4. Real loopback TCP Solace stream + 7 AM stale-feed breaker +
	//    UK-LDN->EU-FRA ring-fence
	let solace_check = run_solace_loopback_selftest(policy);
	checks.push(solace_check);

	let all_passed = checks.iter().all(|c| c.passed);
	OntologySelftestReport { all_passed, checks }
}

fn run_solace_loopback_selftest(policy: &EffectivePolicy) -> OntologyCheck {
	let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
		return OntologyCheck {
			name:   String::from("solace_loopback_breaker_and_dlp"),
			passed: false,
			detail: String::from("failed binding 127.0.0.1:0 loopback socket"),
		};
	};
	let Ok(addr) = listener.local_addr() else {
		return OntologyCheck {
			name:   String::from("solace_loopback_breaker_and_dlp"),
			passed: false,
			detail: String::from("failed reading loopback address"),
		};
	};
	let Ok(client) = TcpStream::connect(addr) else {
		return OntologyCheck {
			name:   String::from("solace_loopback_breaker_and_dlp"),
			passed: false,
			detail: String::from("failed connecting to loopback listener"),
		};
	};
	let Ok((mut server, _)) = listener.accept() else {
		return OntologyCheck {
			name:   String::from("solace_loopback_breaker_and_dlp"),
			passed: false,
			detail: String::from("failed accepting loopback stream"),
		};
	};

	let base_ms: i64 = 1_796_626_800_000;
	let frames = [
		SolaceFeedMessage {
			topic:              String::from("SOLACE/RATES/EU-FRA/RFQ"),
			entity:             String::from("EU-FRA"),
			bucket:             String::from("BUND_10Y"),
			sender_firm:        String::from("RHEIN SOVEREIGN"),
			published_epoch_ms: base_ms,
			received_epoch_ms:  base_ms + 90,
			body_preview:       String::from("10y bund enquiry"),
		},
		SolaceFeedMessage {
			topic:              String::from("SOLACE/RATES/UK-LDN/RFQ"),
			entity:             String::from("UK-LDN"),
			bucket:             String::from("GILT_10Y"),
			sender_firm:        String::from("THAMES LDI"),
			published_epoch_ms: base_ms + 150,
			received_epoch_ms:  base_ms + 220,
			body_preview:       String::from("cross-entity blocked"),
		},
		SolaceFeedMessage {
			topic:              String::from("SOLACE/RATES/EU-FRA/RFQ"),
			entity:             String::from("EU-FRA"),
			bucket:             String::from("BUND_10Y"),
			sender_firm:        String::from("RHEIN SOVEREIGN"),
			published_epoch_ms: base_ms + 500,
			received_epoch_ms:  base_ms + 2_600,
			body_preview:       String::from("stale 7am spike"),
		},
	];
	for frame in &frames {
		if let Ok(json) = serde_json::to_string(frame) {
			let _ = writeln!(server, "{json}");
		}
	}
	let _ = server.shutdown(Shutdown::Write);
	drop(server);

	let mut breaker = StaleFeedBreaker::new("EU-FRA");
	match breaker.ingest_from_reader(BufReader::new(client), policy) {
		Ok(summary) => {
			let ring_fence_blocked = summary
				.rejected
				.iter()
				.any(|r| r.kind == "ring_fence_denied");
			let lag_tripped =
				summary.halted_by_breaker && summary.rejected.iter().any(|r| r.kind == "lag_exceeded");
			let ok = summary.accepted.len() == 1 && ring_fence_blocked && lag_tripped;
			OntologyCheck {
				name:   String::from("solace_loopback_breaker_and_dlp"),
				passed: ok,
				detail: format!(
					"accepted={} ring_fence_blocked={ring_fence_blocked} breaker_tripped={lag_tripped}",
					summary.accepted.len(),
				),
			}
		},
		Err(err) => OntologyCheck {
			name:   String::from("solace_loopback_breaker_and_dlp"),
			passed: false,
			detail: format!("loopback ingest error: {err}"),
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn full_ontology_selftest_passes_zero_mock() {
		let policy = EffectivePolicy::default();
		let report = run_selftest(&policy);
		assert!(report.all_passed, "selftest failed: {report:?}");
		assert_eq!(report.checks.len(), 4);
	}
}
