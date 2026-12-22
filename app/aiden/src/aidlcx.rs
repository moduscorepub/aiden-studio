//! `aiden aidlcx` CLI — Pure-Rust Zero-Invention AI-DLC 1.0.55 & Team Workspace
//! inspector with Role-Lens projection (`business`, `architecture`, `engineering`).

use std::{env, path::PathBuf, process::ExitCode};

use aiden_aidlcx_view::{RoleLens, project_workspace};

/// Entry point for `aiden aidlcx [--json] [--workspace PATH] [--lens business|architecture|engineering]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut workspace = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
	let mut lens = RoleLens::Engineering;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--workspace" | "-w" => {
				let Some(dir) = args.get(i + 1) else {
					eprintln!("aiden aidlcx: --workspace requires a directory path");
					return ExitCode::FAILURE;
				};
				workspace = PathBuf::from(dir);
				i += 2;
			},
			"--lens" | "-l" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden aidlcx: --lens requires business|architecture|engineering");
					return ExitCode::FAILURE;
				};
				let Some(parsed) = RoleLens::parse(raw) else {
					eprintln!("aiden aidlcx: unknown lens '{raw}' (expected business|architecture|engineering)");
					return ExitCode::FAILURE;
				};
				lens = parsed;
				i += 2;
			},
			"--help" | "-h" => {
				println!(
					"Usage: aiden aidlcx [--json] [--workspace DIR] [--lens business|architecture|engineering]"
				);
				return ExitCode::SUCCESS;
			},
			other => {
				eprintln!("aiden aidlcx: unknown argument '{other}'");
				return ExitCode::FAILURE;
			},
		}
	}

	let snapshot = project_workspace(&workspace);
	if json_out {
		let payload = serde_json::json!({
			"lens": lens.label().to_lowercase(),
			"snapshot": snapshot,
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
		return ExitCode::SUCCESS;
	}

	println!(
		"Aiden Studio AIDLCx 1.0.55 Projection (Lens: {}, On-Disk: {})",
		lens.label(),
		snapshot.found_on_disk
	);
	println!("  Workspace:     {}", snapshot.workspace_root);
	println!("  Record Root:   {}", snapshot.root_dir);
	println!(
		"  Active Intent: {} [{}] · Phase {} ({}) · Validity: {}",
		snapshot.active_intent_title,
		snapshot.scope.as_str(),
		snapshot.phase.label(),
		snapshot.current_stage,
		snapshot.validity.as_str()
	);
	let attn = snapshot.team_workspace.attention;
	println!(
		"  Attention:     {} open gates · {} open questions · {} handoffs ready · {} unclaimed units · {} conflicts",
		attn.open_gates,
		attn.open_questions,
		attn.handoffs_ready,
		attn.unclaimed_units,
		attn.conflicts
	);
	for card in &snapshot.team_workspace.intents {
		println!(
			"  - [{}] {} ({}, epoch {}): {}",
			card.queue_bucket.title(),
			card.title,
			card.intent_id,
			card.epoch,
			card.role_copy.for_lens(lens)
		);
		for unit in &card.units {
			println!(
				"      Unit {} ({}) — {} [epoch {}, repos: {}]",
				unit.unit_id,
				unit.status,
				unit.title,
				unit.epoch,
				unit.repos.join(", ")
			);
		}
	}
	ExitCode::SUCCESS
}
