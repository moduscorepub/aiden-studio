//! `aiden dossier` CLI — Phase 4 Regulatory Flight Recorder Dossier builder,
//! exporter (`dossier.json`, `dossier.md`, `dossier.html`, `MANIFEST.sha256`),
//! and fail-closed tamper verifier.

use std::{
	env,
	path::{Path, PathBuf},
	process::ExitCode,
};

use aiden_flight_recorder::{
	DossierInputs, ExportFormat, build_dossier, render_html, render_json, render_markdown,
	verify_dossier_bundle, verify_dossier_file, write_dossier_bundle,
};
use aiden_policy::EffectivePolicy;

/// Entry point for `aiden dossier [--workspace DIR] [--out DIR] [--format json|md|html|all] [--verify FILE] [--aidencast FILE] [--entity ENTITY] [--json]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut workspace: Option<PathBuf> = None;
	let mut out_dir: Option<PathBuf> = None;
	let mut format = ExportFormat::All;
	let mut format_explicit = false;
	let mut verify_target: Option<PathBuf> = None;
	let mut aidencast_path: Option<PathBuf> = None;
	let mut entity_override: Option<String> = None;
	let mut json_out = false;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--workspace" | "-w" => {
				let Some(dir) = args.get(i + 1) else {
					eprintln!("aiden dossier: --workspace requires a directory path");
					return ExitCode::FAILURE;
				};
				workspace = Some(PathBuf::from(dir));
				i += 2;
			},
			"--out" | "-o" => {
				let Some(dir) = args.get(i + 1) else {
					eprintln!("aiden dossier: --out requires an output directory path");
					return ExitCode::FAILURE;
				};
				out_dir = Some(PathBuf::from(dir));
				i += 2;
			},
			"--format" | "-f" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden dossier: --format requires json|md|html|all");
					return ExitCode::FAILURE;
				};
				let Some(parsed) = ExportFormat::parse(raw) else {
					eprintln!(
						"aiden dossier: unknown format '{raw}' (expected json|md|html|all)"
					);
					return ExitCode::FAILURE;
				};
				format = parsed;
				format_explicit = true;
				i += 2;
			},
			"--verify" => {
				let Some(path) = args.get(i + 1) else {
					eprintln!("aiden dossier: --verify requires a dossier.json or bundle path");
					return ExitCode::FAILURE;
				};
				verify_target = Some(PathBuf::from(path));
				i += 2;
			},
			"--aidencast" => {
				let Some(path) = args.get(i + 1) else {
					eprintln!("aiden dossier: --aidencast requires a recording file path");
					return ExitCode::FAILURE;
				};
				aidencast_path = Some(PathBuf::from(path));
				i += 2;
			},
			"--entity" => {
				let Some(ent) = args.get(i + 1) else {
					eprintln!("aiden dossier: --entity requires a legal entity code");
					return ExitCode::FAILURE;
				};
				entity_override = Some(ent.clone());
				i += 2;
			},
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--help" | "-h" => {
				println!(
					"Usage: aiden dossier [--workspace DIR] [--out DIR] [--format json|md|html|all] [--verify FILE|DIR] [--aidencast FILE] [--entity ENTITY] [--json]"
				);
				return ExitCode::SUCCESS;
			},
			other => {
				eprintln!("aiden dossier: unknown argument '{other}'");
				return ExitCode::FAILURE;
			},
		}
	}

	if let Some(target) = verify_target {
		return run_verify(&target, json_out);
	}

	let default_policy = crate::policy::current();
	let (workspace_dir, policy) = match workspace {
		Some(dir) => {
			let resolved = EffectivePolicy::load_for(Some(&dir))
				.unwrap_or_else(|_| (*default_policy).clone());
			(dir, resolved)
		},
		None => (
			env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
			(*default_policy).clone(),
		),
	};

	let mut inputs = DossierInputs::for_workspace(&workspace_dir, policy);
	if let Some(entity) = entity_override {
		inputs = inputs.with_active_entity(entity);
	}
	if let Some(cast) = aidencast_path {
		inputs = inputs.with_aidencast_path(cast);
	}

	let dossier = match build_dossier(&inputs) {
		Ok(d) => d,
		Err(error) => {
			eprintln!("aiden dossier: failed to build dossier: {error}");
			return ExitCode::FAILURE;
		},
	};

	if let Some(dir) = out_dir {
		let receipt = match write_dossier_bundle(&dir, &dossier, format) {
			Ok(r) => r,
			Err(error) => {
				eprintln!("aiden dossier: failed to write bundle: {error}");
				return ExitCode::FAILURE;
			},
		};
		if json_out {
			println!("{}", serde_json::to_string_pretty(&receipt).unwrap_or_default());
		} else {
			println!(
				"Sealed Regulatory Flight Recorder Dossier {} ({})",
				receipt.dossier_id,
				receipt.format.as_str()
			);
			println!("  Output Dir:      {}", receipt.out_dir.display());
			println!("  Manifest SHA256: {}", receipt.manifest_sha256);
			for (name, digest) in &receipt.files {
				println!("  - {name:<14} {digest}");
			}
			println!("  Checksum Table:  {}", receipt.manifest_path.display());
		}
		return ExitCode::SUCCESS;
	}

	if json_out || (format_explicit && format == ExportFormat::Json) {
		match render_json(&dossier) {
			Ok(json) => {
				print!("{json}");
				return ExitCode::SUCCESS;
			},
			Err(error) => {
				eprintln!("aiden dossier: failed to render JSON: {error}");
				return ExitCode::FAILURE;
			},
		}
	}

	if format_explicit && format == ExportFormat::Markdown {
		print!("{}", render_markdown(&dossier));
		return ExitCode::SUCCESS;
	}

	if format_explicit && format == ExportFormat::Html {
		print!("{}", render_html(&dossier));
		return ExitCode::SUCCESS;
	}

	println!(
		"Aiden Studio Phase 4 Regulatory Flight Recorder Dossier ({} / {})",
		dossier.org.name, dossier.org.domain
	);
	println!("  Dossier ID:      {}", dossier.dossier_id);
	println!("  Generated At:    {}", dossier.generated_at_iso);
	println!("  Active Entity:   {}", dossier.active_entity);
	println!("  Workspace:       {}", dossier.workspace_root);
	println!("  MDM Locks:       {} keys", dossier.mdm_locked_keys_count);
	println!(
		"  Spec Lock SHA:   {} (all probes passed: {})",
		dossier.spec_lock.spec_lock_sha, dossier.spec_lock.all_probes_passed
	);
	println!(
		"  2nd-Rev Gates:   {}/{} approved · {} violations · valid={}",
		dossier.second_reviewer_gates.approved_gates,
		dossier.second_reviewer_gates.total_gates,
		dossier.second_reviewer_gates.self_approval_violations,
		dossier.second_reviewer_gates.all_invariants_valid
	);
	println!(
		"  Gateway Audit:   {} events · {} secrets/paths scrubbed",
		dossier.gateway_audit.total_events, dossier.gateway_audit.total_redacted_tokens
	);
	println!(
		"  Ring-Fence DLP:  {} allowed · {} blocked · {} Zero-Data clones",
		dossier.dlp_ledger.allowed_count,
		dossier.dlp_ledger.blocked_count,
		dossier.dlp_ledger.zero_data_blueprint_clones
	);
	println!("  Manifest SHA256: {}", dossier.manifest_sha256);
	ExitCode::SUCCESS
}

fn run_verify(target: &Path, json_out: bool) -> ExitCode {
	let is_manifest_bundle = target.is_dir()
		|| target
			.file_name()
			.and_then(|n| n.to_str())
			.is_some_and(|n| n.eq_ignore_ascii_case("MANIFEST.sha256"));

	if is_manifest_bundle {
		match verify_dossier_bundle(target) {
			Ok(report) => {
				if json_out {
					println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
				} else {
					println!(
						"VERIFIED bundle '{}' ({} files checked, manifest={})",
						report.bundle_dir.display(),
						report.verified_files,
						report.manifest_sha256.as_deref().unwrap_or("n/a")
					);
				}
				ExitCode::SUCCESS
			},
			Err(error) => {
				if json_out {
					let payload = serde_json::json!({
						"integrity_passed": false,
						"error": error.to_string(),
					});
					println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
				} else {
					eprintln!("FAILED verification: {error}");
				}
				ExitCode::FAILURE
			},
		}
	} else {
		match verify_dossier_file(target) {
			Ok(dossier) => {
				if json_out {
					let payload = serde_json::json!({
						"integrity_passed": true,
						"dossier_id": dossier.dossier_id,
						"manifest_sha256": dossier.manifest_sha256,
						"active_entity": dossier.active_entity,
						"all_invariants_valid": dossier.second_reviewer_gates.all_invariants_valid,
					});
					println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
				} else {
					println!(
						"VERIFIED dossier '{}' (id={}, manifest={})",
						target.display(),
						dossier.dossier_id,
						dossier.manifest_sha256
					);
				}
				ExitCode::SUCCESS
			},
			Err(error) => {
				if json_out {
					let payload = serde_json::json!({
						"integrity_passed": false,
						"error": error.to_string(),
					});
					println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
				} else {
					eprintln!("FAILED verification: {error}");
				}
				ExitCode::FAILURE
			},
		}
	}
}
