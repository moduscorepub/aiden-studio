//! `aiden ontology` CLI — Guardrailed Desk Ontology & Reconciliation Connector
//! diagnostics (`resolve <token>`, `aql-check`, `pg17-check`, `selftest`).

use std::{env, process::ExitCode};

use aiden_ontology::{
	ArangoSchemaConfig, AttributionRecord, ClassAEvidenceLedger, CounterpartyResolver,
	DerivationMethod, EvidenceLabel, ExecutionEvent, ParticipantWindowParams,
	Pg17EvidenceQueryFilter, Pg17EvidenceTable, RevenueBasis, TimeKind, assert_read_only_aql,
	assert_read_only_sql, build_participant_window_query, build_pg17_readonly_evidence_query,
	run_selftest,
};
use jiff::Timestamp;

/// Entry point for `aiden ontology [--json] [resolve <token> | aql-check |
/// pg17-check | selftest]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut subcommand: Option<&str> = None;
	let mut resolve_token: Option<String> = None;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--help" | "-h" | "help" => {
				print_usage();
				return ExitCode::SUCCESS;
			},
			"resolve" => {
				if subcommand.is_some() {
					eprintln!("aiden ontology: multiple subcommands specified ('resolve')");
					return ExitCode::FAILURE;
				}
				let Some(token) = args.get(i + 1) else {
					eprintln!("aiden ontology: 'resolve' requires a <token> argument");
					return ExitCode::FAILURE;
				};
				subcommand = Some("resolve");
				resolve_token = Some(token.clone());
				i += 2;
			},
			cmd @ ("aql-check" | "pg17-check" | "selftest") => {
				if subcommand.is_some() {
					eprintln!("aiden ontology: multiple subcommands specified ('{cmd}')");
					return ExitCode::FAILURE;
				}
				subcommand = Some(cmd);
				i += 1;
			},
			other => {
				eprintln!("aiden ontology: unknown argument '{other}'");
				print_usage();
				return ExitCode::FAILURE;
			},
		}
	}

	match subcommand.unwrap_or("selftest") {
		"resolve" => run_resolve(resolve_token.as_deref().unwrap_or(""), json_out),
		"aql-check" => run_aql_check(json_out),
		"pg17-check" => run_pg17_check(json_out),
		"selftest" => run_ontology_selftest(json_out),
		_ => ExitCode::FAILURE,
	}
}

fn print_usage() {
	println!("Usage: aiden ontology [--json] [resolve <token> | aql-check | pg17-check | selftest]");
}

fn run_resolve(token: &str, json_out: bool) -> ExitCode {
	let mut resolver = CounterpartyResolver::rbc_pilot_directory();
	let result = resolver.resolve_token(token, "cli:aiden-ontology");
	let unmapped_queued = resolver.unmapped_count();

	if json_out {
		let payload = serde_json::json!({
			"query_token": token,
			"result": result,
			"unmapped_queued": unmapped_queued,
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		let status = if result.matched {
			"MATCHED"
		} else {
			"UNMAPPED"
		};
		println!("Aiden Desk Ontology Counterparty Resolution — {status}");
		println!("  Token:         {token}");
		println!("  Method:        {}", result.method.as_str());
		println!("  Confidence:    {:.2}", result.confidence);
		println!(
			"  Firm Group:    {}",
			result
				.firm_group_id
				.as_deref()
				.unwrap_or("none (queued for review)")
		);
		if let Some(ref entity) = result.legal_entity {
			println!("  Legal Entity:  {}", entity.legal_name);
			println!("  Entity Form:   {}", entity.entity_form.as_deref().unwrap_or("n/a"));
			println!("  LEI:           {}", entity.lei.as_deref().unwrap_or("n/a"));
			println!("  Client Ref:    {}", entity.client_ref_id.as_deref().unwrap_or("n/a"));
		}
		if !result.note.is_empty() {
			println!("  Note:          {}", result.note);
		}
		println!("  Unmapped Q:    {unmapped_queued} pending");
	}

	if result.matched {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

fn run_aql_check(json_out: bool) -> ExitCode {
	let schema = ArangoSchemaConfig::default();
	let schema_valid = schema.validate().is_ok();
	let remove_blocked = assert_read_only_aql("FOR m IN messages REMOVE m IN messages").is_err();
	let upsert_blocked =
		assert_read_only_aql("UPSERT { _key: '1' } INSERT {} UPDATE {} IN messages").is_err();

	let start: Timestamp = "2026-12-07T08:00:00Z".parse().expect("valid start");
	let end: Timestamp = "2026-12-07T10:00:00Z".parse().expect("valid end");
	let wide_end: Timestamp = "2026-12-08T09:00:00Z".parse().expect("valid wide end");

	let wide_blocked = build_participant_window_query(
		&ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("90422")],
			start,
			wide_end,
		),
		&schema,
	)
	.is_err();

	let mut over_rooms = ParticipantWindowParams::new(
		vec![String::from("sp-uk-01")],
		vec![String::from("90422")],
		start,
		end,
	);
	over_rooms.max_rooms = 51;
	let rooms_blocked = build_participant_window_query(&over_rooms, &schema).is_err();

	let valid_query = build_participant_window_query(
		&ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("90422"), String::from("THAMES LDI")],
			start,
			end,
		),
		&schema,
	);

	let passed = schema_valid
		&& remove_blocked
		&& upsert_blocked
		&& wide_blocked
		&& rooms_blocked
		&& valid_query.is_ok();

	if json_out {
		let payload = serde_json::json!({
			"passed": passed,
			"schema_valid": schema_valid,
			"remove_blocked": remove_blocked,
			"upsert_blocked": upsert_blocked,
			"window_over_24h_blocked": wide_blocked,
			"rooms_over_50_blocked": rooms_blocked,
			"sample_query": valid_query.ok(),
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		let badge = if passed { "PASS" } else { "FAIL" };
		println!("Aiden Desk Ontology ArangoDB Read-Only AQL Check — {badge}");
		println!("  Schema Valid:         {schema_valid}");
		println!("  REMOVE Guard:         blocked={remove_blocked}");
		println!("  UPSERT Guard:         blocked={upsert_blocked}");
		println!("  >24h Window Guard:    blocked={wide_blocked}");
		println!("  >50 Rooms Guard:      blocked={rooms_blocked}");
		if let Ok(q) = valid_query {
			println!("  Sample Bind Vars:     {} parameterized variables", q.bind_vars.len());
		}
	}

	if passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

fn run_pg17_check(json_out: bool) -> ExitCode {
	let mut ledger = ClassAEvidenceLedger::new();
	let exec_appended = ledger
		.append_execution_event(ExecutionEvent {
			exec_event_id:     100,
			trade_id:          Some(String::from("UTI-CLI-CHECK-01")),
			inquiry_id:        Some(String::from("INQ-CLI-01")),
			correlation_id:    Some(String::from("CORR-CLI-01")),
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
			idempotency_key:   String::from("CLI:EXEC:100"),
		})
		.is_ok();
	let first_attr = ledger
		.append_attribution(AttributionRecord {
			attribution_id:         1,
			execution_event_id:     100,
			trade_id:               String::from("UTI-CLI-CHECK-01"),
			method_version:         String::from("v1.0"),
			link_id:                10,
			evidence_label:         EvidenceLabel::Linked,
			desk_id:                String::from("UK_GILT_SALES"),
			attributed_share:       0.60,
			revenue_basis:          RevenueBasis::GrossSalesCredit,
			booked_revenue_usd:     60_000.0,
			idea_recorded_at_utc:   String::from("2026-12-07T09:10:00Z"),
			earliest_exec_time_utc: String::from("2026-12-07T09:15:00Z"),
			supersedes_id:          None,
			recorded_at_utc:        String::from("2026-12-07T09:16:00Z"),
		})
		.is_ok();
	let double_count_blocked = ledger
		.append_attribution(AttributionRecord {
			attribution_id:         2,
			execution_event_id:     100,
			trade_id:               String::from("UTI-CLI-CHECK-01"),
			method_version:         String::from("v1.0"),
			link_id:                10,
			evidence_label:         EvidenceLabel::Linked,
			desk_id:                String::from("EU_RATES_SALES"),
			attributed_share:       0.50,
			revenue_basis:          RevenueBasis::GrossSalesCredit,
			booked_revenue_usd:     50_000.0,
			idea_recorded_at_utc:   String::from("2026-12-07T09:11:00Z"),
			earliest_exec_time_utc: String::from("2026-12-07T09:15:00Z"),
			supersedes_id:          None,
			recorded_at_utc:        String::from("2026-12-07T09:16:05Z"),
		})
		.is_err();
	let update_blocked = ledger.reject_update("execution_event", 100).is_err();
	let dml_blocked = assert_read_only_sql("DELETE FROM trade_recon.attribution").is_err();

	let mut filter = Pg17EvidenceQueryFilter::for_table(Pg17EvidenceTable::Attribution);
	filter.trade_id = Some(String::from("UTI-CLI-CHECK-01"));
	filter.method_version = Some(String::from("v1.0"));
	let built_sql = build_pg17_readonly_evidence_query(&filter);

	let passed = exec_appended
		&& first_attr
		&& double_count_blocked
		&& update_blocked
		&& dml_blocked
		&& built_sql.is_ok();

	if json_out {
		let payload = serde_json::json!({
			"passed": passed,
			"single_count_double_attribution_blocked": double_count_blocked,
			"append_only_update_blocked": update_blocked,
			"sql_mutation_guard_blocked": dml_blocked,
			"active_share": ledger.active_attribution_share(100, "v1.0"),
			"sample_query": built_sql.ok(),
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		let badge = if passed { "PASS" } else { "FAIL" };
		println!("Aiden Desk Ontology PG17 Class-A & Read-Only SQL Check — {badge}");
		println!("  Single-Count Guard:   blocked={double_count_blocked}");
		println!("  Append-Only Guard:    blocked={update_blocked}");
		println!("  Read-Only SQL Guard:  blocked={dml_blocked}");
		if let Ok(q) = built_sql {
			println!("  Sample Query:         {}", q.sql);
			println!("  Bound Parameters:     {} ($1..${})", q.params.len(), q.params.len());
		}
	}

	if passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

fn run_ontology_selftest(json_out: bool) -> ExitCode {
	let policy = crate::policy::current();
	let report = run_selftest(&policy);

	if json_out {
		println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
	} else {
		let badge = if report.all_passed { "PASS" } else { "FAIL" };
		println!("Aiden Desk Ontology Self-Test — {badge}");
		for check in &report.checks {
			let mark = if check.passed { "PASS" } else { "FAIL" };
			println!("  [{mark}] {}: {}", check.name, check.detail);
		}
	}

	if report.all_passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}
