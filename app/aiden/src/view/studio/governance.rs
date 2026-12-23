//! Governance: the title counts the gates nobody has signed. Beside them stand
//! the checks an auditor runs, and under both what the ring-fence held back,
//! the sums behind it all and the policy in force. Nothing here changes the
//! workspace.

use aiden_ui::{NodeId, ui};

use super::{
	DossierSummary, StudioAction,
	page::{self, Dot, Fold},
};
use crate::view::Aiden;

struct Gate {
	key:    String,
	intent: String,
	/// Who has the work, and so can't sign it.
	owner:  Option<String>,
	/// Who signed it; `None` while it waits.
	signed: Option<String>,
	digest: String,
}

/// Something an auditor can run, and how its last run went.
struct Check {
	name:   &'static str,
	dot:    Dot,
	note:   String,
	press:  &'static str,
	action: StudioAction,
}

fn host(url: &str) -> String {
	url.trim_start_matches("https://")
		.trim_end_matches('/')
		.to_owned()
}

/// Where a sealed dossier's files are, or how to get some.
fn files(dossier: &DossierSummary) -> String {
	dossier.out_dir.as_ref().map_or_else(
		|| String::from("Kept in this window. To write one to disk: aiden dossier --out ./dossier"),
		|dir| format!("{} in {dir}", page::count(dossier.files_written, "file", "files")),
	)
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let policy = crate::policy::current();
	let gates: Vec<Gate> = snap
		.team_workspace
		.intents
		.iter()
		.flat_map(|c| {
			c.gates.iter().map(|g| Gate {
				key:    format!("{}-{}", c.intent_id, g.gate_id),
				intent: c.title.clone(),
				owner:  c.owner.as_deref().map(|o| page::person(o).to_owned()),
				signed: (g.status == "approved").then(|| {
					g.approved_by
						.as_deref()
						.map_or("someone", page::person)
						.to_owned()
				}),
				digest: g.artifact_digest.clone(),
			})
		})
		.collect();
	let waiting: Vec<&Gate> = gates.iter().filter(|g| g.signed.is_none()).collect();
	let title = match waiting.len() {
		_ if gates.is_empty() => String::from("No gates here yet"),
		0 => String::from("Every gate is signed"),
		1 => String::from("One gate isn’t signed"),
		n => format!("{n} gates aren’t signed"),
	};
	let say = waiting.first().map_or_else(String::new, |g| {
		let who = match g.owner.as_deref() {
			None => String::from("The author can’t sign it."),
			Some("you") => String::from("You own it, so someone else has to sign."),
			Some(name) => format!("{name} owns it, so someone else has to sign."),
		};
		format!("{} needs a second reviewer. {who}", g.intent)
	});

	let passed = |ok: bool| if ok { Dot::Done } else { Dot::Stop };
	let (dossier, phone, parity) = (&s.last_dossier, &s.amcp_status, &s.rust_parity);
	let checks = [
		Check {
			name:   "Flight recorder",
			dot:    dossier
				.as_ref()
				.map_or(Dot::Open, |d| passed(d.manifest_valid)),
			note:   String::from(match dossier {
				None => "Not sealed",
				Some(d) if d.manifest_valid => "Sealed, and the seal holds",
				Some(_) => "The seal is broken",
			}),
			press:  if dossier.is_some() {
				"Seal again"
			} else {
				"Seal"
			},
			action: StudioAction::ExportDossier(None),
		},
		Check {
			name:   "Engine parity",
			dot:    parity
				.as_ref()
				.map_or(Dot::Open, |p| passed(p.bun_free_cutover_ready)),
			note:   parity.as_ref().map_or_else(
				|| String::from("Not run"),
				|p| {
					format!(
						"{} of {} drills match, {}",
						p.drills_passed,
						p.drills_total,
						if p.bun_free_cutover_ready {
							"ready to switch"
						} else {
							"not ready to switch"
						}
					)
				},
			),
			press:  "Run",
			action: StudioAction::RunRustParityAndPilot,
		},
		Check {
			name:   "Phone link",
			dot:    phone.as_ref().map_or(Dot::Open, |p| passed(p.all_passed)),
			note:   phone.as_ref().map_or_else(
				|| String::from("Not tested"),
				|p| format!("{} of {} checks passed", p.passed_checks, p.total_checks),
			),
			press:  "Test",
			action: StudioAction::RunAmcpSelftest,
		},
		Check {
			name:   "Ring-fence",
			dot:    if s.dlp_history.is_empty() {
				Dot::Open
			} else {
				Dot::Done
			},
			note:   String::from(if s.dlp_history.is_empty() {
				"Checks every paste between entities"
			} else {
				"Held a paste back, as it should"
			}),
			press:  "Test",
			action: StudioAction::SimulateDlpTransfer {
				src: String::from("UK-LDN"),
				dst: String::from("EU-FRA"),
			},
		},
	];
	let held = if s.dlp_history.is_empty() {
		String::from("Nothing held back this session")
	} else {
		format!("{} held back this session", page::count(s.dlp_history.len(), "paste", "pastes"))
	};
	let mut sums: Vec<(&'static str, String)> = Vec::new();
	if let Some(g) = waiting.first() {
		sums.push(("Unsigned contract", g.digest.clone()));
	}
	if let Some(d) = dossier {
		sums.push(("Dossier", d.dossier_id.clone()));
		sums.push(("Its checksum", d.manifest_sha256.clone()));
		sums.push(("Its files", files(d)));
	}
	if let Some(p) = parity {
		sums.push(("Lead time", format!("{:.1}% shorter in the pilot", p.lead_time_compression)));
		sums.push(("Gate turnaround", format!("{:.1} minutes", p.gate_turnaround_min)));
	}
	if let Some(p) = phone {
		sums.push(("Phone protocol", p.protocol.clone()));
		sums.push(("Phone test key", p.fingerprint.clone()));
		sums.push(("Phone sample link", p.pairing_uri.clone()));
	}
	sums.push(("Browser view", String::from("aiden web serve --view, read only")));
	let rules = [
		("Locked settings", policy.locked_keys.len().to_string()),
		("Model gateway", host(&policy.gateway.url)),
		("Artifacts", host(&policy.artifactory.base_url)),
		("Releases sealed", snap.deploy_ledger_count.to_string()),
	];

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools"><span>"Read only"</span></div>
				<header class="pg-head">
					<h1 class="pg-h">{title}</h1>
					if !say.is_empty() { <p class="pg-say">{say}</p> }
				</header>
				<div class="pg-cols pg-wide">
					<section class="pg-units" aria-label="Gates" role="list">
						for g in &gates, key = g.key.clone() {
							<div class="pg-row" class:past={g.signed.is_some()} role="listitem">
								<span class={if g.signed.is_some() { Dot::Done.class() } else { Dot::You.class() }} role="img" aria-label={if g.signed.is_some() { "Signed" } else { "Not signed" }}/>
								<span class="pg-t">{g.intent.as_str()}</span>
								<span class="pg-note">{g.signed.as_ref().map_or_else(|| String::from("Needs a second reviewer"), |by| format!("Signed by {by}"))}</span>
							</div>
						}
					</section>
					<section aria-label="Checks" role="list">
						for c in checks, key = c.name {
							<div class="pg-check" role="listitem">
								<span class="pg-mark"><span class={c.dot.class()} role="img" aria-label={match c.dot {
									Dot::Done => "Passed",
									Dot::Stop => "Failed",
									_ => "Not run",
								}}/></span>
								<span class="pg-pair"><span class="pg-t">{c.name}</span><span class="pg-under">{c.note}</span></span>
								<button class="btn sm" type="button" on:click={c.action}>{c.press}</button>
							</div>
						}
					</section>
				</div>
				<div class="pg-folds">
					<div>{|doc, parent| page::fold(doc, parent, Fold::Held, s.opened(Fold::Held), &held)}</div>
					if s.opened(Fold::Held) {
						<div class="pg-body">
							if s.dlp_history.is_empty() {
								<p class="pg-copy">"Text copied in one legal entity can’t be pasted in another unless the policy allows it."</p>
							}
							for (n, r) in s.dlp_history.iter().enumerate(), key = n {
								<div class="pg-item">
									<p class="pg-h2">{format!("{} to {}", page::place(&r.source_entity), page::place(&r.target_entity))}</p>
									<p class="pg-copy">{r.preview.as_str()}</p>
									<p class="pg-under">{if r.locked_by_mdm { "Blocked by your organization" } else { "Blocked by policy" }}</p>
								</div>
							}
						</div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Sums, s.opened(Fold::Sums), "Checksums and keys")}</div>
					if s.opened(Fold::Sums) {
						<div class="pg-body">{|doc, parent| page::facts(doc, parent, &sums)}</div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Policy, s.opened(Fold::Policy), "Policy in force")}</div>
					if s.opened(Fold::Policy) {
						<div class="pg-body">{|doc, parent| page::facts(doc, parent, &rules)}</div>
					}
				</div>
			</div>
		</div>
	);
}
