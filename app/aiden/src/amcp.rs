//! `aiden amcp` CLI — Locked `amcp/v1` Mobile Companion Protocol diagnostics,
//! live Ed25519 + replay + legal-entity DLP self-test, and ephemeral pairing
//! URI generator.

use std::{env, process::ExitCode};

use aiden_amcp::{AmcpKeypair, PROTOCOL_VERSION, PairingUri, generate_pairing_nonce, run_selftest};

/// Default loopback authority used when generating a local diagnostic pairing
/// URI.
const DEFAULT_PAIR_HOST: &str = "localhost:9443";

/// Entry point for `aiden amcp [--json] [pair-uri | verify-selftest]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let mut json_out = false;
	let mut subcommand: Option<&str> = None;
	let mut host_override: Option<String> = None;
	let mut entity_override: Option<String> = None;
	let mut expires_epoch_s: Option<u64> = None;

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => {
				json_out = true;
				i += 1;
			},
			"--host" => {
				let Some(host) = args.get(i + 1) else {
					eprintln!("aiden amcp: --host requires HOST[:PORT]");
					return ExitCode::FAILURE;
				};
				host_override = Some(host.clone());
				i += 2;
			},
			"--entity" => {
				let Some(entity) = args.get(i + 1) else {
					eprintln!("aiden amcp: --entity requires a legal entity (e.g. CA-TOR)");
					return ExitCode::FAILURE;
				};
				entity_override = Some(entity.clone());
				i += 2;
			},
			"--exp" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden amcp: --exp requires Unix epoch seconds");
					return ExitCode::FAILURE;
				};
				let Ok(parsed) = raw.parse::<u64>() else {
					eprintln!("aiden amcp: invalid --exp value '{raw}'");
					return ExitCode::FAILURE;
				};
				expires_epoch_s = Some(parsed);
				i += 2;
			},
			"--help" | "-h" | "help" => {
				print_usage();
				return ExitCode::SUCCESS;
			},
			cmd @ ("pair-uri" | "verify-selftest" | "bridge-demo") => {
				if subcommand.is_some() {
					eprintln!("aiden amcp: multiple subcommands specified ('{cmd}')");
					return ExitCode::FAILURE;
				}
				subcommand = Some(cmd);
				i += 1;
			},
			other => {
				eprintln!("aiden amcp: unknown argument '{other}'");
				print_usage();
				return ExitCode::FAILURE;
			},
		}
	}

	let policy = crate::policy::current();
	match subcommand.unwrap_or("verify-selftest") {
		"pair-uri" => {
			let host = host_override
				.or_else(|| {
					env::var("AIDEN_AMCP_HOST")
						.ok()
						.filter(|v| !v.trim().is_empty())
				})
				.unwrap_or_else(|| String::from(DEFAULT_PAIR_HOST));
			let entity = entity_override.unwrap_or_else(|| policy.ring_fence.default_entity.clone());
			run_pair_uri(&host, &entity, expires_epoch_s, &policy, json_out)
		},
		"verify-selftest" => run_verify_selftest(&policy, json_out),
		"bridge-demo" => run_bridge_demo(&policy, json_out),
		_ => ExitCode::FAILURE,
	}
}

fn print_usage() {
	println!(
		"Usage: aiden amcp [--json] [verify-selftest | bridge-demo | pair-uri [--host HOST[:PORT]] \
		 [--entity ENTITY] [--exp UNIX_S]]"
	);
}

fn run_pair_uri(
	host: &str,
	entity: &str,
	expires_epoch_s: Option<u64>,
	policy: &aiden_policy::EffectivePolicy,
	json_out: bool,
) -> ExitCode {
	let keypair = match AmcpKeypair::generate() {
		Ok(kp) => kp,
		Err(err) => {
			eprintln!("aiden amcp: failed generating ephemeral Ed25519 keypair: {err}");
			return ExitCode::FAILURE;
		},
	};
	let nonce = match generate_pairing_nonce() {
		Ok(n) => n,
		Err(err) => {
			eprintln!("aiden amcp: failed generating pairing nonce: {err}");
			return ExitCode::FAILURE;
		},
	};
	let fingerprint = keypair.fingerprint();
	let pairing =
		PairingUri::new(host, fingerprint.as_str(), entity, nonce.as_str(), expires_epoch_s);
	let uri = match pairing.encode(policy) {
		Ok(encoded) => encoded,
		Err(err) => {
			eprintln!("aiden amcp: pairing URI rejected by enterprise policy: {err}");
			return ExitCode::FAILURE;
		},
	};
	if let Err(err) = PairingUri::parse(&uri, policy) {
		eprintln!("aiden amcp: internal pairing URI verification failed: {err}");
		return ExitCode::FAILURE;
	}

	if json_out {
		let payload = serde_json::json!({
			"protocol": PROTOCOL_VERSION,
			"uri": uri,
			"host": pairing.host,
			"entity": pairing.entity,
			"fingerprint": fingerprint,
			"public_key_b64": keypair.public_key_b64(),
			"nonce": nonce,
			"expires_epoch_s": expires_epoch_s,
			"ephemeral": true,
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		println!("Aiden Studio AMCP Pairing URI ({PROTOCOL_VERSION} · Ephemeral Keypair)");
		println!("  URI:         {uri}");
		println!("  Host:        {}", pairing.host);
		println!("  Entity:      {}", pairing.entity);
		println!("  Fingerprint: {fingerprint}");
		println!("  Public Key:  {}", keypair.public_key_b64());
		if let Some(exp) = expires_epoch_s {
			println!("  Expires:     {exp} (Unix epoch s)");
		}
	}
	ExitCode::SUCCESS
}

fn run_verify_selftest(policy: &aiden_policy::EffectivePolicy, json_out: bool) -> ExitCode {
	let report = match run_selftest(policy) {
		Ok(rep) => rep,
		Err(err) => {
			eprintln!("aiden amcp: selftest failed to execute: {err}");
			return ExitCode::FAILURE;
		},
	};

	if json_out {
		println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
	} else {
		let status = if report.all_passed { "PASS" } else { "FAIL" };
		println!(
			"Aiden Studio AMCP Self-Test ({} · Key {}) — {}",
			report.protocol, report.fingerprint, status
		);
		for check in &report.checks {
			let badge = if check.passed { "PASS" } else { "FAIL" };
			println!("  [{badge}] {}: {}", check.name, check.detail);
		}
	}

	if report.all_passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}

fn run_bridge_demo(policy: &aiden_policy::EffectivePolicy, json_out: bool) -> ExitCode {
	let report = match crate::daemon::web::run_live_bridge_demo(policy) {
		Ok(rep) => rep,
		Err(err) => {
			eprintln!("aiden amcp bridge-demo: execution failed: {err}");
			return ExitCode::FAILURE;
		},
	};

	if json_out {
		println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
	} else {
		let status = if report.all_passed { "PASS" } else { "FAIL" };
		println!(
			"Aiden Studio <-> Pairling AMCP Bridge Demo ({} · {}) — {}",
			report.protocol, report.endpoint, status
		);
		println!("  Mobile Client:   {}", report.mobile_device);
		println!("  Pairing URI:     {}", report.pairing_uri);
		println!(
			"  Audit Ledger:    {} accepted, {} fail-closed rejections",
			report.accepted_events, report.rejected_count
		);
		for check in &report.checks {
			let badge = if check.passed { "PASS" } else { "FAIL" };
			println!(
				"  [{badge}] {} (HTTP {}): {}",
				check.name, check.http_status, check.detail
			);
		}
	}

	if report.all_passed {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}
