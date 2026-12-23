//! `aiden lmd` CLI — Pure-Rust Latent Market Decoder (`bits/RFQ` point-process
//! GLM, time-shift falsification control, and 95% bin-block bootstrap CI).

use std::{env, path::PathBuf, process::ExitCode};

use aiden_lmd::{
	EvalConfig, EvaluationReport, InfoGain, WorldConfig, evaluate_dataset,
	evaluate_pilot_desk_benchmark, export_events_csv, generate_world, load_events_csv_with_tz,
};

/// Entry point for `aiden lmd [--json] [synth | eval <CSV>]`.
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut subcommand: Option<&str> = None;
	let mut csv_input: Option<PathBuf> = None;
	let mut csv_export: Option<PathBuf> = None;
	let mut bin_hourly = false;
	let mut tz_offset = 0.0_f64;
	let mut test_frac = 0.4_f64;
	let mut max_clients = 2_000_usize;
	let mut max_buckets = 60_usize;
	let mut seed = 1_u64;
	let mut n_boot = 2_000_usize;
	let mut custom_synth = false;
	let mut synth_days = 60_usize;
	let mut synth_clients = 36_usize;
	let mut synth_buckets = 8_usize;
	let mut synth_p_talk = 0.60_f64;
	let mut synth_base_rate = 0.35_f64;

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
			cmd @ ("synth" | "eval") if subcommand.is_none() => {
				subcommand = Some(cmd);
				i += 1;
			},
			"--full" => {
				custom_synth = true;
				synth_clients = 300;
				synth_buckets = 24;
				synth_days = 80;
				synth_p_talk = 0.30;
				synth_base_rate = 0.08;
				i += 1;
			},
			"--days" => {
				let Some(val) = parse_next_usize(&args, i, "--days") else {
					return ExitCode::FAILURE;
				};
				custom_synth = true;
				synth_days = val;
				i += 2;
			},
			"--clients" => {
				let Some(val) = parse_next_usize(&args, i, "--clients") else {
					return ExitCode::FAILURE;
				};
				custom_synth = true;
				synth_clients = val;
				i += 2;
			},
			"--buckets" => {
				let Some(val) = parse_next_usize(&args, i, "--buckets") else {
					return ExitCode::FAILURE;
				};
				custom_synth = true;
				synth_buckets = val;
				i += 2;
			},
			"--p-talk" => {
				let Some(val) = parse_next_f64(&args, i, "--p-talk") else {
					return ExitCode::FAILURE;
				};
				custom_synth = true;
				synth_p_talk = val;
				i += 2;
			},
			"--csv" => {
				let Some(path) = args.get(i + 1) else {
					eprintln!("aiden lmd: --csv requires an output file path");
					return ExitCode::FAILURE;
				};
				csv_export = Some(PathBuf::from(path));
				i += 2;
			},
			"--bin" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden lmd: --bin requires 'day' or 'hour'");
					return ExitCode::FAILURE;
				};
				match raw.as_str() {
					"day" => bin_hourly = false,
					"hour" => bin_hourly = true,
					other => {
						eprintln!("aiden lmd: unknown --bin '{other}' (expected 'day' or 'hour')");
						return ExitCode::FAILURE;
					},
				}
				i += 2;
			},
			"--tz-offset" => {
				let Some(val) = parse_next_f64(&args, i, "--tz-offset") else {
					return ExitCode::FAILURE;
				};
				tz_offset = val;
				i += 2;
			},
			"--test-frac" => {
				let Some(val) = parse_next_f64(&args, i, "--test-frac") else {
					return ExitCode::FAILURE;
				};
				test_frac = val;
				i += 2;
			},
			"--max-clients" => {
				let Some(val) = parse_next_usize(&args, i, "--max-clients") else {
					return ExitCode::FAILURE;
				};
				max_clients = val;
				i += 2;
			},
			"--max-buckets" => {
				let Some(val) = parse_next_usize(&args, i, "--max-buckets") else {
					return ExitCode::FAILURE;
				};
				max_buckets = val;
				i += 2;
			},
			"--seed" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden lmd: --seed requires an integer seed");
					return ExitCode::FAILURE;
				};
				let Ok(parsed) = raw.parse::<u64>() else {
					eprintln!("aiden lmd: invalid --seed '{raw}'");
					return ExitCode::FAILURE;
				};
				seed = parsed;
				i += 2;
			},
			"--n-boot" => {
				let Some(val) = parse_next_usize(&args, i, "--n-boot") else {
					return ExitCode::FAILURE;
				};
				n_boot = val;
				i += 2;
			},
			other if subcommand == Some("eval") && csv_input.is_none() && !other.starts_with('-') => {
				csv_input = Some(PathBuf::from(other));
				i += 1;
			},
			other => {
				eprintln!("aiden lmd: unknown argument '{other}'");
				print_usage();
				return ExitCode::FAILURE;
			},
		}
	}

	match subcommand.unwrap_or("synth") {
		"synth" => {
			if !custom_synth && csv_export.is_none() {
				let report = evaluate_pilot_desk_benchmark(seed);
				if json_out {
					println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
				} else {
					println!(
						"Aiden Studio Latent Market Decoder — Pilot Desk Falsification Benchmark \
						 (seed={}, {:.1} ms)",
						report.seed, report.elapsed_ms
					);
					print_report(&report.signal_world);
					print_report(&report.null_world);
					println!(
						"\n  Falsification Gate: {}",
						if report.falsification_gate_passed {
							"PASS"
						} else {
							"FAIL"
						}
					);
				}
				if report.falsification_gate_passed {
					ExitCode::SUCCESS
				} else {
					ExitCode::FAILURE
				}
			} else {
				let sig_cfg = WorldConfig {
					clients: synth_clients,
					buckets: synth_buckets,
					days: synth_days,
					base_need_rate: synth_base_rate,
					p_talk: synth_p_talk,
					lead: 1.5,
					noise: 1.0,
					null_world: false,
					seed,
				};
				let null_cfg = WorldConfig { null_world: true, ..sig_cfg };
				let eval_cfg = EvalConfig { test_frac, seed, n_boot, ..EvalConfig::default() };

				let sig_ds = match generate_world(&sig_cfg) {
					Ok(ds) => ds,
					Err(err) => {
						eprintln!("aiden lmd: failed generating signal world: {err}");
						return ExitCode::FAILURE;
					},
				};
				if let Some(ref csv_path) = csv_export
					&& let Err(err) = export_events_csv(csv_path, &sig_ds, seed)
				{
					eprintln!("aiden lmd: failed exporting CSV '{}': {err}", csv_path.display());
					return ExitCode::FAILURE;
				}
				let null_ds = match generate_world(&null_cfg) {
					Ok(ds) => ds,
					Err(err) => {
						eprintln!("aiden lmd: failed generating null world: {err}");
						return ExitCode::FAILURE;
					},
				};
				let sig_rep = match evaluate_dataset(&sig_ds, &eval_cfg) {
					Ok(rep) => rep,
					Err(err) => {
						eprintln!("aiden lmd: signal world evaluation failed: {err}");
						return ExitCode::FAILURE;
					},
				};
				let null_rep = match evaluate_dataset(&null_ds, &eval_cfg) {
					Ok(rep) => rep,
					Err(err) => {
						eprintln!("aiden lmd: null world evaluation failed: {err}");
						return ExitCode::FAILURE;
					},
				};

				let gate_passed = sig_rep.verdict == aiden_lmd::SignalVerdict::VerifiedTimingLift
					&& null_rep.verdict != aiden_lmd::SignalVerdict::VerifiedTimingLift;
				if json_out {
					let payload = serde_json::json!({
						"seed": seed,
						"falsification_gate_passed": gate_passed,
						"signal_world": sig_rep,
						"null_world": null_rep,
						"exported_csv": csv_export,
					});
					println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
				} else {
					print_report(&sig_rep);
					if let Some(ref csv_path) = csv_export {
						println!("  wrote {}", csv_path.display());
					}
					print_report(&null_rep);
					println!(
						"\n  Falsification Gate: {}",
						if gate_passed { "PASS" } else { "FAIL" }
					);
				}
				if gate_passed {
					ExitCode::SUCCESS
				} else {
					ExitCode::FAILURE
				}
			}
		},
		"eval" => {
			let Some(path) = csv_input else {
				eprintln!("aiden lmd: eval requires a path to an events CSV file");
				print_usage();
				return ExitCode::FAILURE;
			};
			let ds =
				match load_events_csv_with_tz(&path, bin_hourly, tz_offset, max_clients, max_buckets) {
					Ok(ds) => ds,
					Err(err) => {
						eprintln!("aiden lmd: failed loading '{}': {err}", path.display());
						return ExitCode::FAILURE;
					},
				};
			let eval_cfg = EvalConfig { test_frac, seed, n_boot, ..EvalConfig::default() };
			let report = match evaluate_dataset(&ds, &eval_cfg) {
				Ok(rep) => rep,
				Err(err) => {
					eprintln!("aiden lmd: evaluation failed: {err}");
					return ExitCode::FAILURE;
				},
			};
			if json_out {
				println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
			} else {
				print_report(&report);
			}
			ExitCode::SUCCESS
		},
		_ => ExitCode::FAILURE,
	}
}

fn print_usage() {
	println!(
		"Usage:\n  aiden lmd [--json] synth [--full] [--days N] [--clients N] [--buckets N] \
		 [--p-talk F] [--seed N] [--csv PATH]\n  aiden lmd [--json] eval <CSV> [--bin day|hour] \
		 [--tz-offset H] [--test-frac F] [--max-clients N] [--max-buckets N] [--seed N] [--n-boot N]"
	);
}

fn parse_next_usize(args: &[String], i: usize, flag: &str) -> Option<usize> {
	let Some(raw) = args.get(i + 1) else {
		eprintln!("aiden lmd: {flag} requires an integer value");
		return None;
	};
	raw.parse::<usize>().ok().or_else(|| {
		eprintln!("aiden lmd: invalid integer for {flag}: '{raw}'");
		None
	})
}

fn parse_next_f64(args: &[String], i: usize, flag: &str) -> Option<f64> {
	let Some(raw) = args.get(i + 1) else {
		eprintln!("aiden lmd: {flag} requires a numeric value");
		return None;
	};
	raw.parse::<f64>().ok().or_else(|| {
		eprintln!("aiden lmd: invalid number for {flag}: '{raw}'");
		None
	})
}

fn format_gain(g: InfoGain) -> String {
	format!("{:+.3}  [{:+.3}, {:+.3}]", g.estimate, g.ci95_low, g.ci95_high)
}

fn print_report(r: &EvaluationReport) {
	let unit = r.bin_unit.as_str();
	println!("\n{}", r.label);
	println!(
		"  {} {}s, {} clients, {} buckets, {} side(s); {} RFQs ({:.1}/{unit}), {} chat intents \
		 ({:.1}/{unit}); {:.0}% of RFQ cells had prior 3-{unit} chat",
		r.summary.t_bins,
		unit,
		r.summary.clients,
		r.summary.buckets,
		r.summary.sides,
		r.summary.total_rfqs,
		r.summary.rfqs_per_bin,
		r.summary.total_chat_intents,
		r.summary.chat_per_bin,
		r.summary.rfq_cells_with_prior_3bin_chat_pct,
	);
	println!(
		"  held-out information, bits/RFQ ({} RFQ cells; 95% CI by bin-block bootstrap over {}s):",
		r.held_out_rfq_cells, unit
	);
	println!("    {:<38} {}", "history alone, vs constant rate", format_gain(r.skill_history));
	println!("    {:<38} {}", "history + chat, vs constant rate", format_gain(r.skill_history_chat));
	println!("    {:<38} {}", "chat on top of history", format_gain(r.chat_total));
	println!("    {:<38} {}", "  static: who trades what", format_gain(r.chat_static));
	println!("    {:<38} {}", "  timing: what comes next   <- H1", format_gain(r.chat_timing));
	println!(
		"  top {} cells/{unit}: hit rate {:.0}x base on history, {:.0}x with chat; AUC {:.3} -> \
		 {:.3}",
		r.top_k, r.lift_history, r.lift_history_chat, r.auc_history, r.auc_history_chat
	);
	println!(
		"  calibration: top 1% pred {:.3} vs obs {:.3}; top 0.1% pred {:.3} vs obs {:.3}",
		r.calibration_top_1pct.predicted_mean,
		r.calibration_top_1pct.observed_mean,
		r.calibration_top_0_1pct.predicted_mean,
		r.calibration_top_0_1pct.observed_mean
	);
	println!(
		"  verdict: {} (Newton iters: {}/{}/{}, max |grad|_inf: {:.2e})",
		r.verdict.as_str(),
		r.fit_diagnostics.history_iters,
		r.fit_diagnostics.history_chat_iters,
		r.fit_diagnostics.history_shifted_chat_iters,
		r.fit_diagnostics.max_grad_inf_norm
	);
}
