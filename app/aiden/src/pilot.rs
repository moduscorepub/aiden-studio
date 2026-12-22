//! `aiden pilot` CLI — Zero-PII Phase 4 Pilot Productivity & Governance
//! Scorecard and Fail-Closed Bun-Free Cutover Gate.

use std::{env, path::PathBuf, process::ExitCode};

use aiden_pilot_telemetry::{
	CutoverVerdict, PilotScorecard, PilotTelemetryStore, evaluate_bun_cutover,
};

/// Entry point for `aiden pilot [--json] [--ledger PATH] [scorecard |
/// cutover-check]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut ledger_path: Option<PathBuf> = None;
	let mut subcommand: Option<&str> = None;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--ledger" | "-l" => {
				let Some(path) = args.get(i + 1) else {
					eprintln!("aiden pilot: --ledger requires a JSONL ledger path");
					return ExitCode::FAILURE;
				};
				ledger_path = Some(PathBuf::from(path));
				i += 2;
			},
			"--help" | "-h" | "help" => {
				print_usage();
				return ExitCode::SUCCESS;
			},
			cmd @ ("scorecard" | "cutover-check") => {
				if subcommand.is_some() {
					eprintln!("aiden pilot: multiple subcommands specified ('{cmd}')");
					return ExitCode::FAILURE;
				}
				subcommand = Some(cmd);
				i += 1;
			},
			other => {
				eprintln!("aiden pilot: unknown argument '{other}'");
				print_usage();
				return ExitCode::FAILURE;
			},
		}
	}

	let (source_label, scorecard) = if let Some(path) = ledger_path {
		let store = PilotTelemetryStore::open(&path);
		match store.read_all() {
			Ok(records) => {
				(format!("ledger:{}", path.display()), PilotScorecard::from_records(&records))
			},
			Err(err) => {
				if json_out {
					let payload = serde_json::json!({
						"error": err.to_string(),
						"ledger_path": path.display().to_string(),
						"chain_valid": false,
					});
					println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
				} else {
					eprintln!(
						"aiden pilot: failed reading/verifying ledger '{}': {err}",
						path.display()
					);
				}
				return ExitCode::FAILURE;
			},
		}
	} else {
		(String::from("rbc_pilot_baseline"), PilotScorecard::rbc_pilot_baseline())
	};

	let policy = crate::policy::current();
	let verdict = evaluate_bun_cutover(&scorecard);

	match subcommand.unwrap_or("scorecard") {
		"scorecard" => {
			if json_out {
				let payload = serde_json::json!({
					"org": policy.org.name,
					"domain": policy.org.domain,
					"default_entity": policy.ring_fence.default_entity,
					"telemetry_egress_enabled": policy.network.telemetry_enabled,
					"source": source_label,
					"scorecard": scorecard,
					"cutover_verdict": verdict,
				});
				println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
			} else {
				print_scorecard_human(
					&policy.org.name,
					&policy.org.domain,
					&source_label,
					&scorecard,
					&verdict,
				);
			}
			ExitCode::SUCCESS
		},
		"cutover-check" => {
			if json_out {
				let payload = serde_json::json!({
					"source": source_label,
					"ready_for_bun_free_cutover": verdict.is_ready(),
					"requires_rollback": verdict.requires_rollback(),
					"cutover_verdict": verdict,
					"shadow_parity_pct": scorecard.shadow_parity_pct,
					"shadow_parity_drills_passed": scorecard.shadow_parity_drills_passed,
					"shadow_parity_drills_total": scorecard.shadow_parity_drills_total,
					"shadow_parity_divergences": scorecard.shadow_parity_divergences,
					"regression_escapes": scorecard.regression_escapes,
					"dlp_escapes": scorecard.dlp_escapes,
					"lead_time_compression_pct": scorecard.lead_time_compression_pct,
				});
				println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
			} else {
				print_cutover_human(&source_label, &scorecard, &verdict);
			}
			if verdict.is_ready() {
				ExitCode::SUCCESS
			} else {
				ExitCode::FAILURE
			}
		},
		_ => ExitCode::FAILURE,
	}
}

fn print_usage() {
	println!("Usage: aiden pilot [--json] [--ledger PATH] [scorecard | cutover-check]");
}

fn print_scorecard_human(
	org_name: &str,
	org_domain: &str,
	source: &str,
	card: &PilotScorecard,
	verdict: &CutoverVerdict,
) {
	println!("Aiden Studio Phase 4 Pilot Scorecard ({org_name} / {org_domain})");
	println!("  Source:                 {source}");
	println!(
		"  Events:                 {} total (Pod 1: {}, Pod 2: {})",
		card.total_events, card.pod1_events, card.pod2_events
	);
	println!(
		"  Insight-to-Spec Median: {:.2}h vs {:.2}h baseline ({:+.2}% compression)",
		card.median_insight_to_spec_hours,
		card.baseline_insight_to_spec_hours,
		card.lead_time_compression_pct
	);
	println!(
		"  2nd-Reviewer Gates:     {:.1} min median turnaround · {} self-approvals blocked",
		card.median_gate_turnaround_minutes, card.self_approval_attempts_blocked
	);
	println!(
		"  TS-1 Regression Gate:   {:.1}% catch rate · {} production escapes",
		card.ts1_regression_catch_rate_pct, card.regression_escapes
	);
	println!(
		"  LMD Timing Signal:      {:.1}% verified lift · {:.4} mean bits/RFQ",
		card.lmd_verified_timing_lift_pct, card.mean_timing_bits_per_rfq
	);
	println!(
		"  Shadow Parity (TCK):    {}/{} drills passed · {} divergences ({:.2}%)",
		card.shadow_parity_drills_passed,
		card.shadow_parity_drills_total,
		card.shadow_parity_divergences,
		card.shadow_parity_pct
	);
	println!("  Ring-Fence DLP:         {} blocked · {} escapes", card.dlp_blocks, card.dlp_escapes);
	if let Some(head) = &card.chain_head_hash {
		println!("  Ledger SHA-256 Head:    {head}");
	}
	println!("  Cutover Verdict:        {}", verdict.as_str());
}

fn print_cutover_human(source: &str, card: &PilotScorecard, verdict: &CutoverVerdict) {
	match verdict {
		CutoverVerdict::ReadyForBunFreeCutover => {
			println!(
				"PASS [READY_FOR_BUN_FREE_CUTOVER] ({source}): {}/{} TCK drills ({:.2}% parity), 0 \
				 divergences, 0 escapes, {:.2}% lead-time compression",
				card.shadow_parity_drills_passed,
				card.shadow_parity_drills_total,
				card.shadow_parity_pct,
				card.lead_time_compression_pct
			);
		},
		CutoverVerdict::HoldShadowMode { blockers } => {
			eprintln!("HOLD [HOLD_SHADOW_MODE] ({source}):");
			for b in blockers {
				eprintln!("  - {b}");
			}
		},
		CutoverVerdict::RollbackRequired { violations } => {
			eprintln!("FAIL [ROLLBACK_REQUIRED] ({source}):");
			for v in violations {
				eprintln!("  - {v}");
			}
		},
	}
}
