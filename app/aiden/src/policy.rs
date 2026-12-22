//! Runtime enterprise policy handle and `aiden policy` CLI diagnostics.

use std::{
	env,
	process::ExitCode,
	sync::{Arc, OnceLock},
};

pub use aiden_policy::{
	BlockKind, EffectivePolicy, PersonaMode, PolicyDecision, RedactReport, current_ad_groups,
};

static ACTIVE: OnceLock<Arc<EffectivePolicy>> = OnceLock::new();

/// Returns the active 3-tier enterprise policy for this process.
///
/// Loads Tier 1 MDM (`/etc/aiden/policy.toml`), Tier 2 Workspace
/// (`.aiden/workspace.toml`), and Tier 3 User overrides on first call, falling
/// back cleanly to sovereign RBC defaults when a tier file is absent or
/// unreadable.
#[must_use]
pub fn current() -> Arc<EffectivePolicy> {
	Arc::clone(ACTIVE.get_or_init(|| {
		let cwd = env::current_dir().ok();
		match EffectivePolicy::load_for(cwd.as_deref()) {
			Ok(policy) => Arc::new(policy),
			Err(error) => {
				tracing::warn!(%error, "failed loading enterprise policy; enforcing RBC defaults");
				Arc::new(EffectivePolicy::default())
			},
		}
	}))
}

/// Entry point for `aiden policy [--json] [--check-url URL] [--check-block BLOCK] [--check-transfer SRC DST] [--redact TEXT]`.
#[must_use]
pub fn main() -> ExitCode {
	let args: Vec<String> = env::args().skip(2).collect();
	let cwd = env::current_dir().ok();
	let policy = match EffectivePolicy::load_for(cwd.as_deref()) {
		Ok(p) => p,
		Err(error) => {
			eprintln!("aiden policy: {error}");
			return ExitCode::FAILURE;
		},
	};
	let groups = current_ad_groups();
	let json_out = args.iter().any(|a| a == "--json");

	let mut i = 0;
	while i < args.len() {
		match args[i].as_str() {
			"--json" => i += 1,
			"--check-url" => {
				let Some(url) = args.get(i + 1) else {
					eprintln!("aiden policy: --check-url requires a URL");
					return ExitCode::FAILURE;
				};
				return report_decision("url", url, &policy.is_url_allowed(url), json_out);
			},
			"--check-block" => {
				let Some(raw) = args.get(i + 1) else {
					eprintln!("aiden policy: --check-block requires a block name");
					return ExitCode::FAILURE;
				};
				let Some(kind) = BlockKind::parse(raw) else {
					eprintln!("aiden policy: unknown block '{raw}'");
					return ExitCode::FAILURE;
				};
				return report_decision(
					"block",
					kind.as_str(),
					&policy.is_block_allowed(kind, &groups),
					json_out,
				);
			},
			"--check-transfer" => {
				let (Some(src), Some(dst)) = (args.get(i + 1), args.get(i + 2)) else {
					eprintln!("aiden policy: --check-transfer requires SRC DST");
					return ExitCode::FAILURE;
				};
				let decision = policy.is_clipboard_transfer_allowed(src, dst);
				return report_decision("transfer", &format!("{src}->{dst}"), &decision, json_out);
			},
			"--redact" => {
				let Some(text) = args.get(i + 1) else {
					eprintln!("aiden policy: --redact requires text");
					return ExitCode::FAILURE;
				};
				let report = policy.redact_outbound(text);
				if json_out {
					println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
				} else {
					println!("{}", report.text);
				}
				return ExitCode::SUCCESS;
			},
			other => {
				eprintln!("aiden policy: unknown option '{other}'");
				return ExitCode::FAILURE;
			},
		}
	}

	if json_out {
		let payload = serde_json::json!({
			"policy": policy,
			"ad_groups": groups,
			"effective_persona": policy.default_persona(&groups),
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		println!("Aiden Studio Enterprise Policy ({} / {})", policy.org.name, policy.org.domain);
		println!("  Gateway:       {} ({})", policy.gateway.name, policy.gateway.url);
		println!("  Knowledge KB:  {} ({})", policy.knowledge_base.name, policy.knowledge_base.url);
		println!("  Artifactory:   {}", policy.artifactory.base_url);
		println!("  Relay:         {}", policy.network.relay_url);
		println!("  Persona:       {:?} (AD groups: {:?})", policy.default_persona(&groups), groups);
		println!(
			"  Ring-Fence:    {} (Clipboard DLP: {}, Outbound Redaction: {})",
			policy.ring_fence.default_entity,
			policy.ring_fence.enforce_clipboard_dlp,
			policy.ring_fence.redact_secrets_outbound,
		);
		println!("  MDM Locks:     {} keys locked", policy.locked_keys.len());
		println!(
			"  Sources:       system={:?} workspace={:?} user={:?}",
			policy.sources.system_path, policy.sources.workspace_path, policy.sources.user_path,
		);
	}
	ExitCode::SUCCESS
}

fn report_decision(kind: &str, subject: &str, decision: &PolicyDecision, json_out: bool) -> ExitCode {
	if json_out {
		let payload = serde_json::json!({
			"kind": kind,
			"subject": subject,
			"result": decision,
		});
		println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
	} else {
		match decision {
			PolicyDecision::Allowed => println!("ALLOWED [{kind}] {subject}"),
			PolicyDecision::AllowlistOnly { hosts } => {
				println!("ALLOWLIST_ONLY [{kind}] {subject} ({})", hosts.join(", "));
			},
			PolicyDecision::Denied { reason, locked_by_mdm } => {
				let lock = if *locked_by_mdm { " [MDM-LOCKED]" } else { "" };
				eprintln!("DENIED{lock} [{kind}] {subject}: {reason}");
			},
		}
	}
	if decision.is_allowed() {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}
