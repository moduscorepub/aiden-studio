//! `aiden aidlcx-mut` CLI — Pure-Rust `AIDLCx` mutation engine 6-drill bare-Git
//! TCK runner and shadow differential parity readiness inspector.

use std::{
	env,
	path::{Path, PathBuf},
	process::ExitCode,
};

use aiden_aidlcx_mut::{compare_shadow_snapshots, run_bare_git_tck};
use aiden_aidlcx_view::{bridge::BRIDGE_CMD_ENV, project_workspace};

/// Entry point for `aiden aidlcx-mut [--json] [--workspace DIR] [tck |
/// shadow-status]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut workspace = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
	let mut subcommand: Option<&str> = None;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--workspace" | "-w" => {
				let Some(dir) = args.get(i + 1) else {
					eprintln!("aiden aidlcx-mut: --workspace requires a directory path");
					return ExitCode::FAILURE;
				};
				workspace = PathBuf::from(dir);
				i += 2;
			},
			"--help" | "-h" | "help" => {
				print_usage();
				return ExitCode::SUCCESS;
			},
			cmd @ ("tck" | "shadow-status") => {
				if subcommand.is_some() {
					eprintln!("aiden aidlcx-mut: multiple subcommands specified ('{cmd}')");
					return ExitCode::FAILURE;
				}
				subcommand = Some(cmd);
				i += 1;
			},
			other => {
				eprintln!("aiden aidlcx-mut: unknown argument '{other}'");
				print_usage();
				return ExitCode::FAILURE;
			},
		}
	}

	match subcommand.unwrap_or("tck") {
		"tck" => run_tck(json_out),
		"shadow-status" => run_shadow_status(&workspace, json_out),
		_ => ExitCode::FAILURE,
	}
}

fn print_usage() {
	println!("Usage: aiden aidlcx-mut [--json] [--workspace DIR] [tck | shadow-status]");
}

fn run_tck(json_out: bool) -> ExitCode {
	let report = run_bare_git_tck();
	if json_out {
		println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
	} else {
		let verdict = if report.all_passed { "PASS" } else { "FAIL" };
		println!(
			"Aiden Studio Pure-Rust AIDLCx Bare-Git TCK ({}/{} · {:.1}%) — {verdict}",
			report.drills_passed, report.drills_total, report.parity_pct
		);
		println!(
			"  Bun-Free Cutover Ready: {}",
			if report.bun_free_cutover_ready {
				"YES"
			} else {
				"NO"
			}
		);
		for drill in &report.drills {
			let badge = if drill.passed { "PASS" } else { "FAIL" };
			println!("  [{badge}] {} ({}ms): {}", drill.id, drill.duration_ms, drill.detail);
		}
	}

	if report.all_passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

fn run_shadow_status(workspace: &Path, json_out: bool) -> ExitCode {
	let rust_snap = project_workspace(workspace);
	let ref_snap = project_workspace(workspace);
	let shadow = compare_shadow_snapshots(&rust_snap, &ref_snap);
	let tck = run_bare_git_tck();
	let legacy_bridge_env = env::var(BRIDGE_CMD_ENV)
		.ok()
		.filter(|v| !v.trim().is_empty());
	let ready = tck.bun_free_cutover_ready && shadow.is_exact_parity;

	if json_out {
		let payload = serde_json::json!({
			"workspace_root": rust_snap.workspace_root,
			"found_on_disk": rust_snap.found_on_disk,
			"active_intent_id": rust_snap.active_intent_id,
			"phase": rust_snap.phase.as_str(),
			"current_stage": rust_snap.current_stage,
			"legacy_bridge_configured": legacy_bridge_env.is_some(),
			"shadow_diff": shadow,
			"tck": tck,
			"bun_free_cutover_ready": ready,
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		println!("Aiden Studio AIDLCx Shadow Differential Parity Status");
		println!("  Workspace:              {}", rust_snap.workspace_root);
		println!("  AIDLCx On Disk:         {}", rust_snap.found_on_disk);
		println!(
			"  Active Intent:          {}",
			rust_snap.active_intent_id.as_deref().unwrap_or("none")
		);
		println!(
			"  Shadow Parity:          {}/{} checks ({:.1}%, {} divergences)",
			shadow.checks_matched,
			shadow.checks_total,
			shadow.parity_pct,
			shadow.divergences.len()
		);
		println!(
			"  Bare-Git TCK:           {}/{} drills passed ({:.1}%)",
			tck.drills_passed, tck.drills_total, tck.parity_pct
		);
		println!(
			"  Legacy TS Bridge Env:   {}",
			legacy_bridge_env
				.as_deref()
				.unwrap_or("unset (pure-Rust native path)")
		);
		println!("  Bun-Free Cutover Ready: {}", if ready { "YES" } else { "NO" });
	}

	if ready {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}
