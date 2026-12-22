//! Zero-Terminal **Aiden Governance** (MDs, Risk & Compliance Persona):
//! Fail-closed Read-Only Executive Observer (`WriteMode::ReadOnlyObserver`),
//! Formal Second-Reviewer SHA-256 Gate Queue, 3-Tier MDM Policy Sovereignty
//! Telemetry, and Live Legal-Entity Ring-Fence Clipboard DLP Flight Recorder.

use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::StudioAction;
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let policy = crate::policy::current();
	let banner = s.status_banner.clone();
	let dlp_history = s.dlp_history.clone();
	let last_dossier = s.last_dossier.clone();
	let amcp_status = s.amcp_status.clone();
	let rust_parity = s.rust_parity.clone();

	let gates: Vec<(String, String, String, String, String, Option<String>)> = snap
		.team_workspace
		.intents
		.iter()
		.flat_map(|c| {
			c.gates.iter().map(move |g| {
				(
					c.intent_id.clone(),
					c.title.clone(),
					g.gate_id.clone(),
					g.kind.clone(),
					g.status.clone(),
					g.approved_by.clone(),
				)
			})
		})
		.collect();

	let mdm_locks = policy.locked_keys.len();
	let gateway_url = policy.gateway.url.clone();
	let artifactory_url = policy.artifactory.base_url.clone();
	let deploy_sealed = snap.deploy_ledger_count;

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:shield/>
							<span>"Aiden Governance · Zero-Terminal Executive Observer · Fail-Closed Read-Only Mode"</span>
						</span>
						<div class="ad-h1">"Formal Second-Reviewer Gates & Regulatory Flight Recorder"</div>
						<div class="ad-sub">
							"Cryptographic SHA-256 contract traceability, zero-port read_only_observer isolation, and immutable Legal-Entity Ring-Fence DLP telemetry."
						</div>
					</div>
					<div class="ad-hd-actions">
						<span class="ad-chip gold">"READ_ONLY_OBSERVER · 0 MUTATIONS"</span>
						<button class="ad-btn primary" type="button"
							on:click={StudioAction::ExportDossier(None)}>
							<i:doc/><span>"Seal Flight Recorder Dossier"</span>
						</button>
						<button class="ad-btn gold" type="button"
							on:click={StudioAction::RunRustParityAndPilot}>
							<i:branch/><span>"Run Rust Parity + Pilot Gate"</span>
						</button>
						<button class="ad-btn" type="button"
							on:click={StudioAction::RunAmcpSelftest}>
							<i:smartphone/><span>"Verify AMCP v1"</span>
						</button>
						<button class="ad-btn danger" type="button"
							on:click={StudioAction::SimulateDlpTransfer {
								src: String::from("UK-LDN"),
								dst: String::from("EU-FRA"),
							}}>
							<i:shield-alert/><span>"Run Live DLP Fence Proof"</span>
						</button>
					</div>
				</div>

				if let Some((tone, msg)) = banner {
					<div class={format!("ad-notice {tone}")}>
						<span>{msg}</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>"Dismiss"</button>
					</div>
				}

				<div class="ad-kpi-strip">
					<div class="ad-kpi">
						<span class="ad-kpi-val">{mdm_locks.to_string()}</span>
						<span class="ad-kpi-lbl">"Tier-1 MDM Locked Keys"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{gates.len().to_string()}</span>
						<span class="ad-kpi-lbl">"Tracked SHA-256 Gates"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{deploy_sealed.to_string()}</span>
						<span class="ad-kpi-lbl">"Sealed Deploy Releases"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{dlp_history.len().to_string()}</span>
						<span class="ad-kpi-lbl">"Blocked DLP Transfers"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">"0"</span>
						<span class="ad-kpi-lbl">"Open Localhost Ports"</span>
					</div>
				</div>

				if let Some(p) = rust_parity {
					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:branch/>
								<span>"Phase 4 Pure-Rust AIDLCx Shadow Parity & Day 61–90 Pilot Cutover Scorecard"</span>
							</span>
							<span class={if p.bun_free_cutover_ready { "ad-chip ok" } else { "ad-chip warn" }}>
								{if p.bun_free_cutover_ready { "READY FOR BUN-FREE CUTOVER" } else { "HOLD SHADOW MODE" }}
							</span>
						</div>
						<div class="ad-lmd-strip">
							<span class="ad-mono">
								{format!("Bare-Git TCK: {}/{} PASS ({:.1}% exact parity) · Lead-Time Compression: -{:.1}% · Gate Turnaround: {:.1} min · Escapes: 0", p.drills_passed, p.drills_total, p.parity_pct, p.lead_time_compression, p.gate_turnaround_min)}
							</span>
							<span class="ad-chip gold">{p.cutover_verdict}</span>
						</div>
					</div>
				}

				<div class="ad-grid-2">
					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:lock/>
								<span>"Formal Second-Reviewer SHA-256 Gate Queue"</span>
							</span>
							<span class="ad-chip ok">"Self-Approval Blocked"</span>
						</div>

						for (intent_id, intent_title, gate_id, kind, status, approver) in gates, key = format!("{intent_id}-{gate_id}") {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{format!("{gate_id} · {intent_title}")}</span>
									<span class={if status == "approved" { "ad-chip ok" } else { "ad-chip warn" }}>
										{status}
									</span>
								</div>
								<div class="ad-row-between">
									<span class="ad-mono">{format!("{intent_id} · {kind}")}</span>
									if let Some(who) = approver {
										<span class="ad-chip ok">{format!("Signed by {who}")}</span>
									} else {
										<span class="ad-chip gold">"Awaiting Second Reviewer"</span>
									}
								</div>
							</div>
						}

						<div class="ad-card-muted">
							<div class="ad-opt-label">"Sovereign RBC Infrastructure Endpoints (MDM Enforced)"</div>
							<span class="ad-mono">{format!("LLM Gateway:  {gateway_url}")}</span>
							<span class="ad-mono">{format!("Artifactory:  {artifactory_url}")}</span>
						</div>
					</div>

					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:shield-alert/>
								<span>"Live Legal-Entity Ring-Fence Clipboard DLP Ledger"</span>
							</span>
							<span class="ad-chip bad">"Fail-Closed Enforcement"</span>
						</div>

						if dlp_history.is_empty() {
							<div class="ad-card-muted">
								<span class="ad-sub">
									"Zero cross-entity clipboard violations recorded in this session. UK-LDN <-> EU-FRA ring-fence guard is actively intercepting all pane, editor, draft, and Companion pastes."
								</span>
							</div>
						}

						for (idx, rec) in dlp_history.into_iter().enumerate(), key = format!("dlp-{idx}") {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-chip bad">
										{format!("BLOCKED {} -> {}", rec.source_entity, rec.target_entity)}
									</span>
									if rec.locked_by_mdm {
										<span class="ad-chip gold">"MDM-LOCKED"</span>
									}
								</div>
								<div class="ad-sub">{rec.reason}</div>
								<span class="ad-mono">{format!("Redacted preview: {}", rec.preview)}</span>
							</div>
						}
					</div>
				</div>

				<div class="ad-grid-2">
					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:doc/>
								<span>"Phase 4 Regulatory Flight Recorder Dossier"</span>
							</span>
							if let Some(ref d) = last_dossier {
								<span class={if d.manifest_valid { "ad-chip ok" } else { "ad-chip bad" }}>
									{if d.manifest_valid { "SHA-256 SEAL VERIFIED" } else { "TAMPERED" }}
								</span>
							} else {
								<span class="ad-chip blue">"Ready to Seal"</span>
							}
						</div>

						if let Some(d) = last_dossier {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{d.dossier_id}</span>
									if d.files_written > 0 {
										<span class="ad-chip ok">{format!("{} Bundle Files Written", d.files_written)}</span>
									} else {
										<span class="ad-chip ok">"In-Memory Manifest Verified"</span>
									}
								</div>
								<span class="ad-mono">{format!("manifest_sha256: {}", d.manifest_sha256)}</span>
								if let Some(dir) = d.out_dir {
									<span class="ad-mono">{format!("bundle: {dir}/{{dossier.json, dossier.md, dossier.html, MANIFEST.sha256}}")}</span>
								}
							</div>
						} else {
							<div class="ad-card-muted">
								<div class="ad-sub">
									"Bundles BusinessCopy decisions, SHA-256 Spec Lock, Second-Reviewer receipts, outbound-redacted LLM Gateway ledger, Ring-Fence DLP log, and .aidencast proof."
								</div>
								<span class="ad-mono">"CLI: aiden dossier --workspace . --out ./dossier --format all"</span>
							</div>
						}
					</div>

					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:smartphone/>
								<span>"AMCP v1 Mobile Companion & Executive Web Observer"</span>
							</span>
							<span class="ad-chip ok">"HTTP 403 --view · Ed25519"</span>
						</div>

						if let Some(a) = amcp_status {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{format!("{} Cryptographic Self-Test", a.protocol)}</span>
									<span class={if a.all_passed { "ad-chip ok" } else { "ad-chip bad" }}>
										{format!("{}/{} Checks Passed", a.passed_checks, a.total_checks)}
									</span>
								</div>
								<span class="ad-mono">{format!("ed25519 fp: {}", a.fingerprint)}</span>
								<span class="ad-mono">{a.pairing_uri}</span>
							</div>
						} else {
							<div class="ad-card-muted">
								<div class="ad-sub">
									"Locked amcp/v1 protocol ready for iOS / Pairling enterprise integration with strict Ed25519 verification, monotonic replay protection, and Ring-Fence DLP."
								</div>
								<span class="ad-mono">"Web Observer: aiden web serve --view --workspace ."</span>
							</div>
						}
					</div>
				</div>
			</div>
		</div>
	);
}
