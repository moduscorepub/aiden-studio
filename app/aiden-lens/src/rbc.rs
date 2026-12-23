//! RBC Institutional command lenses: `aidlcx` / `aidlcx-sync`, `solace` /
//! `aiden ontology`, and `jira` / `rbc-jira`.

use aiden_term::{Lens, OutputLine};

use crate::{
	Builtin, Ctx, Family,
	build::{self, Col, MAX_ROWS, Node, NodeExt, Span, span},
	collect_done,
	command::Command,
};

/// Flags requesting machine-readable output (leave raw stdout untouched).
const RAW_DECLINE: &[&str] = &["--json", "--raw", "-o", "--output", "--help", "-h"];

/// RBC Institutional workflow, event-mesh, and governance lenses.
pub const FAMILY: Family = Family {
	title_key: "families.rbc_institutional",
	lenses: &[
		Builtin {
			id:           "rbc.aidlcx",
			name_key:     "builtins.rbc_aidlcx_name",
			commands_key: "builtins.rbc_aidlcx_commands",
		},
		Builtin {
			id:           "rbc.solace",
			name_key:     "builtins.rbc_solace_name",
			commands_key: "builtins.rbc_solace_commands",
		},
		Builtin {
			id:           "rbc.jira",
			name_key:     "builtins.rbc_jira_name",
			commands_key: "builtins.rbc_jira_commands",
		},
	],
	open,
};

/// Recognizes RBC institutional commands (`aidlcx`, `aidlcx-sync`, `solace`,
/// `jira`, and `aiden aidlcx` / `aiden ontology`).
pub fn open(cmd: &Command<'_>) -> Option<Box<dyn Lens>> {
	if cmd.flag(RAW_DECLINE) {
		return None;
	}
	let ctx = || Ctx::of(cmd);
	match cmd.program.as_str() {
		"aidlcx" | "aidlcx-sync" => Some(collect_done("rbc.aidlcx", render_aidlcx, ctx())),
		"solace" | "solace-cli" => Some(collect_done("rbc.solace", render_solace, ctx())),
		"jira" | "rbc-jira" => Some(collect_done("rbc.jira", render_jira, ctx())),
		"aiden" => match cmd.sub(&[]) {
			Some("aidlcx" | "aidlcx-mut") => Some(collect_done("rbc.aidlcx", render_aidlcx, ctx())),
			Some("ontology") => Some(collect_done("rbc.solace", render_solace, ctx())),
			_ => None,
		},
		_ => None,
	}
}

fn render_aidlcx(lines: &[OutputLine], status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	render_kv_table("AIDLCx Workflow", lines, status, |key, val| {
		let lower = val.to_ascii_lowercase();
		if lower.contains("conflict") || lower.contains("fail") || lower.contains("stale") {
			Some("error")
		} else if lower.contains("open") || lower.contains("awaiting") || lower.contains("dirty") {
			Some("warning")
		} else if key.contains("Validity")
			|| lower.contains("current")
			|| lower.contains("pass")
			|| lower.contains("100.0%")
		{
			Some("success")
		} else {
			None
		}
	})
}

fn render_solace(lines: &[OutputLine], status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	render_kv_table("Solace & Ontology Guard", lines, status, |_key, val| {
		let lower = val.to_ascii_lowercase();
		if lower.contains("tripped") || lower.contains("denied") || lower.contains("fail") {
			Some("error")
		} else if lower.contains("unmapped") || lower.contains("warn") {
			Some("warning")
		} else if lower.contains("pass") || lower.contains("healthy") || lower.contains("matched") {
			Some("success")
		} else {
			None
		}
	})
}

fn render_jira(lines: &[OutputLine], status: Option<i32>, _ctx: &Ctx) -> Option<Node> {
	let mut rows: Vec<Vec<Vec<Span>>> = Vec::new();
	for line in lines {
		let trimmed = line.text.trim();
		if trimmed.is_empty() {
			continue;
		}
		let mut parts = trimmed.splitn(3, |c: char| c.is_whitespace());
		let key = parts.next().unwrap_or("");
		if !key.starts_with("RBC-") {
			continue;
		}
		let st = parts.next().unwrap_or("OPEN");
		let summary = parts.next().unwrap_or("").trim();
		let st_style = if st.eq_ignore_ascii_case("DONE") {
			"success"
		} else if st.eq_ignore_ascii_case("BLOCKED") {
			"error"
		} else {
			"warning"
		};
		rows.push(vec![
			vec![span(key, "accent")],
			vec![span(st, st_style)],
			vec![span(summary, "")],
		]);
		if rows.len() >= MAX_ROWS {
			break;
		}
	}
	if rows.is_empty() {
		return render_kv_table("RBC Jira", lines, status, |_k, _v| None);
	}
	let count = rows.len();
	let tone = if status.unwrap_or(0) == 0 { "accent" } else { "error" };
	let cols = vec![
		Col::new("key", "Key"),
		Col::new("status", "Status"),
		Col { grow: 1.0, ..Col::new("summary", "Summary") },
	];
	let header = build::row(vec![
		build::badge("RBC Jira", tone),
		build::badge(format!("{count} issue(s)"), "muted"),
	])
	.prop("align", "center");
	Some(build::col(vec![header, build::table(cols, rows)]))
}

fn render_kv_table(
	title: &str,
	lines: &[OutputLine],
	status: Option<i32>,
	classify: impl Fn(&str, &str) -> Option<&'static str>,
) -> Option<Node> {
	let mut rows: Vec<Vec<Vec<Span>>> = Vec::new();
	let mut headline: Option<String> = None;

	for line in lines {
		let trimmed = line.text.trim();
		if trimmed.is_empty() {
			continue;
		}
		if headline.is_none() && !trimmed.contains(':') {
			headline = Some(trimmed.to_owned());
			continue;
		}
		if let Some((k, v)) = trimmed.split_once(':') {
			let key = k.trim();
			let val = v.trim();
			let val_span = match classify(key, val) {
				Some(t) => span(val, t),
				None => span(val, ""),
			};
			rows.push(vec![vec![span(key, "muted")], vec![val_span]]);
		} else {
			rows.push(vec![vec![span("entry", "muted")], vec![span(trimmed, "")]]);
		}
		if rows.len() >= MAX_ROWS {
			break;
		}
	}
	if rows.is_empty() {
		return None;
	}
	let tone = if status.unwrap_or(0) == 0 { "accent" } else { "error" };
	let mut head = vec![build::badge(title, tone)];
	if let Some(h) = headline {
		head.push(build::text(vec![span(h, "bold")]));
	}
	let cols = vec![
		Col::new("field", "Field"),
		Col { grow: 1.0, ..Col::new("value", "Value") },
	];
	Some(build::col(vec![
		build::row(head).prop("align", "center"),
		build::table(cols, rows),
	]))
}

#[cfg(test)]
mod tests {
	use aiden_term::{Invocation, Lenses};

	use crate::{
		Registry,
		testing::{find, recognize, view},
	};

	#[test]
	fn recognizes_aidlcx_solace_and_jira_commands_and_declines_json() {
		assert_eq!(recognize("aidlcx status").as_deref(), Some("rbc.aidlcx"));
		assert_eq!(recognize("aiden aidlcx --lens business").as_deref(), Some("rbc.aidlcx"));
		assert_eq!(recognize("aiden aidlcx-mut tck").as_deref(), Some("rbc.aidlcx"));
		assert_eq!(recognize("solace topics").as_deref(), Some("rbc.solace"));
		assert_eq!(recognize("aiden ontology selftest").as_deref(), Some("rbc.solace"));
		assert_eq!(recognize("jira list").as_deref(), Some("rbc.jira"));
		assert_eq!(recognize("aiden aidlcx --json"), None);
		assert_eq!(recognize("aiden ontology selftest --json"), None);
	}

	#[test]
	fn renders_structured_tables_for_aidlcx_and_jira() {
		let reg = Registry::default();
		let aidlcx = reg
			.open(&Invocation { line: "aiden aidlcx", typed: "aiden aidlcx", cwd: None })
			.expect("aidlcx lens");
		let aidlcx_view = view(
			aidlcx,
			"Aiden Studio AIDLCx 1.0.55 Projection\n  Active Intent: Payments Retry [build]\n  Validity: current\n",
			0,
		)
		.expect("aidlcx view");
		assert_eq!(find(&aidlcx_view, "table").len(), 1);

		let jira = reg
			.open(&Invocation { line: "jira list", typed: "jira list", cwd: None })
			.expect("jira lens");
		let jira_view = view(
			jira,
			"RBC-4821 IN_PROGRESS Lock 50-client retry curve\nRBC-4822 DONE Zero-Data UK-LDN to EU-FRA clone\n",
			0,
		)
		.expect("jira view");
		assert_eq!(find(&jira_view, "table").len(), 1);
	}
}
