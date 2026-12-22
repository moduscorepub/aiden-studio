//! Deterministic `HANDOFF.md` generator preserving Business-Lens clarity,
//! owner, target, SHA-256 contract digest, unit states, and next steps.

use std::{
	fmt::Write as _,
	fs,
	path::{Path, PathBuf},
};

use aiden_aidlcx_view::{BusinessCopy, TeamIntentCard};

use crate::events::{Actor, MutError};

/// Maximum number of lines emitted in the bounded next-steps reasoning digest.
const MAX_NEXT_NOTE_LINES: usize = 30;

/// Inputs required to render a deterministic `HANDOFF.md` brief.
#[derive(Clone, Copy, Debug)]
pub struct HandoffContext<'a> {
	/// Folded team intent card reflecting post-handoff epoch and unit states.
	pub card:          &'a TeamIntentCard,
	/// Actor performing the handoff.
	pub handed_off_by: &'a Actor,
	/// Normalized recipient email (or open queue label).
	pub to_email:      &'a str,
	/// Concise next-step guidance for the incoming owner.
	pub next_note:     &'a str,
	/// Full 64-character SHA-256 contract digest across intent artifacts.
	pub contract_sha:  &'a str,
}

/// Renders a deterministic, two-part `HANDOFF.md` document preserving
/// Business-Lens clarity alongside exact engineering handoff coordinates.
#[must_use]
pub fn render_handoff_markdown(ctx: &HandoffContext<'_>) -> String {
	let card = ctx.card;
	let business_summary = BusinessCopy::sanitize(card.role_copy.business.as_str());
	let target_display = if ctx.to_email.trim().is_empty() {
		"Open squad queue (any eligible teammate can take)"
	} else {
		ctx.to_email.trim()
	};
	let short_sha = if ctx.contract_sha.len() > 16 {
		&ctx.contract_sha[..16]
	} else {
		ctx.contract_sha
	};

	let mut out = String::with_capacity(2048);
	let _ = writeln!(out, "# Handoff Brief: {}", card.title);
	out.push('\n');

	out.push_str("## Business Summary (Plain Language)\n\n");
	let _ = writeln!(out, "{}\n", business_summary.as_str());

	out.push_str("## 1. Factual State (Deterministic)\n\n");
	let _ = writeln!(out, "- **Intent ID:** `{}` (`{}`)", card.intent_id, card.intent_uuid);
	let _ = writeln!(
		out,
		"- **Scope & Phase:** `{}` · {} (stage `{}`)",
		card.scope.as_str(),
		card.phase.label(),
		card.stage
	);
	let _ = writeln!(
		out,
		"- **Handed Off By:** {} <{}>",
		ctx.handed_off_by.name.trim(),
		ctx.handed_off_by.normalized_email()
	);
	let _ = writeln!(out, "- **Target Owner:** {target_display}");
	let _ = writeln!(out, "- **Lease Epoch:** `{}`", card.epoch);
	let _ = writeln!(out, "- **Contract SHA-256:** `{}` (`{short_sha}`)", ctx.contract_sha);
	let _ = writeln!(
		out,
		"- **Dirty Local Worktree:** {}",
		if card.dirty_code_warning {
			"YES (confirm_dirty required before takeover)"
		} else {
			"Clean"
		}
	);

	out.push_str("\n### Gates\n\n");
	if card.gates.is_empty() {
		out.push_str("- No gates opened yet.\n");
	} else {
		for gate in &card.gates {
			let approver = gate.approved_by.as_deref().unwrap_or("pending");
			let _ = writeln!(
				out,
				"- **{}** (`{}`): status=`{}` · digest=`{}` · approver={approver}",
				gate.gate_id, gate.kind, gate.status, gate.artifact_digest
			);
		}
	}

	out.push_str("\n### Construction Units\n\n");
	if card.units.is_empty() {
		out.push_str("- No Construction units defined yet.\n");
	} else {
		out.push_str("| Unit | Title | Status | Owner | Epoch | Dirty | Branch |\n");
		out.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
		for unit in &card.units {
			let owner = unit.owner.as_deref().unwrap_or("unclaimed");
			let dirty = if unit.dirty_local_changes {
				format!("yes ({})", unit.dirty_file_count)
			} else {
				String::from("clean")
			};
			let branch = unit.branch.as_deref().unwrap_or("-");
			let _ = writeln!(
				out,
				"| `{}` | {} | `{}` | {} | `{}` | {} | `{}` |",
				unit.unit_id, unit.title, unit.status, owner, unit.epoch, dirty, branch
			);
		}
	}

	out.push_str("\n## 2. Next Steps\n\n");
	let cleaned_note = sanitize_next_note(ctx.next_note);
	if cleaned_note.is_empty() {
		out.push_str("- Inspect folded state and run explicit takeover when ready.\n");
	} else {
		out.push_str(&cleaned_note);
		out.push('\n');
	}

	out
}

/// Renders and writes `HANDOFF.md` inside `intent_dir`.
pub fn write_handoff_markdown(
	intent_dir: &Path,
	ctx: &HandoffContext<'_>,
) -> Result<PathBuf, MutError> {
	let content = render_handoff_markdown(ctx);
	let path = intent_dir.join("HANDOFF.md");
	fs::write(&path, content)?;
	Ok(path)
}

fn sanitize_next_note(raw: &str) -> String {
	let lines: Vec<String> = raw
		.lines()
		.map(str::trim)
		.filter(|l| !l.is_empty())
		.take(MAX_NEXT_NOTE_LINES)
		.map(redact_obvious_secrets)
		.collect();
	lines.join("\n")
}

fn redact_obvious_secrets(line: &str) -> String {
	let mut tokens: Vec<String> = Vec::new();
	for tok in line.split_whitespace() {
		let is_secret = tok.starts_with("ghp_")
			|| tok.starts_with("github_pat_")
			|| tok.starts_with("sk-")
			|| tok.starts_with("AKIA")
			|| tok.contains("BEGIN PRIVATE KEY");
		if is_secret {
			tokens.push(String::from("[REDACTED]"));
		} else {
			tokens.push(tok.to_owned());
		}
	}
	tokens.join(" ")
}
