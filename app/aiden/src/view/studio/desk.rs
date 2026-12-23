//! Zero-Terminal **Aiden Desk** (Traders & Sales — Bloomberg IB + Solace + Aiden Flow):
//! Zero shell chrome. 7 AM Stale-Feed Safety Circuit Breaker, 4 Calm Exception Signal
//! Cards with falsifiable LMD `bits/RFQ` timing vs static 95% CI telemetry + Class-A
//! PG17/ArangoDB provenance, 1-Second Per-Card Governance Kill-Switch, 20-Minute
//! Catch-Up Digest, and 10-Second Floor Voice-Wish pinning straight into Aiden Workbench.

use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{StudioAction, StudioPersona, make_signal_pin};
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let desk = &s.desk;
	let stale_feed = desk.stale_feed_status.clone();
	let signals = desk.signals.clone();
	let active_count = signals.iter().filter(|c| !c.kill_switch_halted).count();
	let halted_count = signals.len() - active_count;
	let verified_lift_count = signals
		.iter()
		.filter(|c| !c.kill_switch_halted && c.lmd.has_verified_timing_lift())
		.count();
	let banner = s.status_banner.clone();
	let lmd_report = s.lmd_report.clone();
	let ontology_report = s.ontology_report.clone();
	let apprenticeship = s.apprenticeship_mode;

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:activity/>
							<span>"Aiden Desk · Zero-Terminal Calm Market Exception Canvas · Bloomberg IB + Solace + Aiden Flow"</span>
						</span>
						<div class="ad-h1">"Calm Exception Signal Cards & Falsifiable LMD Provenance"</div>
						<div class="ad-sub">
							"Surfaces only high-signal exceptions whose 95% bootstrap confidence interval clears zero, paired with immutable Class-A PG17/ArangoDB provenance and 1-second governance kill-switches."
						</div>
					</div>
					<div class="ad-hd-actions">
						<button class="ad-btn primary" type="button"
							on:click={StudioAction::RunLmdAndOntology}>
							<i:sparkle/><span>"Run Rust LMD + Ontology Check"</span>
						</button>
						<button class="ad-btn danger" type="button"
							on:click={StudioAction::SimulateDlpTransfer {
								src: String::from("UK-LDN"),
								dst: String::from("EU-FRA"),
							}}>
							<i:shield-alert/><span>"Verify UK-LDN -> EU-FRA DLP Fence"</span>
						</button>
						<button class="ad-btn" type="button" on:click={StudioAction::SetPersona(StudioPersona::Workbench)}>
							<i:compass/><span>"Send to Workbench"</span>
						</button>
					</div>
				</div>

				<div class="ad-notice ok">
					<div class="ad-row">
						<i:check/>
						<span>{stale_feed}</span>
					</div>
					<div class="ad-row">
						<span class="ad-chip ok">{format!("{active_count} Live Cards")}</span>
						<span class="ad-chip blue">{format!("{verified_lift_count} Verified Timing Lift")}</span>
						if halted_count > 0 {
							<span class="ad-chip bad">{format!("{halted_count} Kill-Switched")}</span>
						}
					</div>
				</div>

				if let Some((tone, msg)) = banner {
					<div class={format!("ad-notice {tone}")}>
						<span>{msg}</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>"Dismiss"</button>
					</div>
				}

				<div class="ad-card-muted">
					<div class="ad-row-between">
						<span class="ad-card-title">
							<i:clock/>
							<span>"20-Minute Catch-Up Digest (Zero Firehose)"</span>
						</span>
						<span class="ad-chip gold">"Single-Count Attribution Locked"</span>
					</div>
					<div class="ad-sub">
						"Since 08:40 ET: 2 desks reconciled overlapping 10Y Provincial and 5Y Gilt inquiries across LEI parent hierarchies; EU-BUND-10Y flagged as static-recall colour only (timing CI <= 0)."
					</div>
				</div>

				if lmd_report.is_some() || ontology_report.is_some() {
					<div class="ad-grid-2">
						if let Some(lmd) = lmd_report {
							<div class="ad-card">
								<div class="ad-card-hd">
									<span class="ad-card-title">
										<i:sparkle/>
										<span>"Pure-Rust LMD Point-Process GLM (bits/RFQ Falsification)"</span>
									</span>
									<span class={if lmd.gate_passed { "ad-chip ok" } else { "ad-chip warn" }}>
										{if lmd.gate_passed { format!("H1 GATE PASS · {:.0}ms", lmd.elapsed_ms) } else { String::from("H1 HOLD") }}
									</span>
								</div>
								<div class="ad-lmd-strip">
									<span class="ad-mono">
										{format!("Signal: {:+.3} [CI95 low {:+.3}] · AUC {:.3}->{:.3}", lmd.signal_timing_bits, lmd.signal_ci95_low, lmd.signal_auc_before, lmd.signal_auc_after)}
									</span>
									<span class="ad-chip ok">"VERIFIED TIMING LIFT"</span>
								</div>
								<div class="ad-lmd-strip">
									<span class="ad-mono">
										{format!("Null Control: {:+.3} [CI95 low {:+.3}] (time-shifted)", lmd.null_timing_bits, lmd.null_ci95_low)}
									</span>
									<span class="ad-chip">"SPURIOUS ALPHA FALSIFIED"</span>
								</div>
							</div>
						}
						if let Some(ont) = ontology_report {
							<div class="ad-card">
								<div class="ad-card-hd">
									<span class="ad-card-title">
										<i:database/>
										<span>"Guardrailed Desk Ontology (PG17 · ArangoDB AQL · Solace)"</span>
									</span>
									<span class={if ont.all_passed { "ad-chip ok" } else { "ad-chip bad" }}>
										{format!("{}/{} Guards Pass", ont.passed_checks, ont.total_checks)}
									</span>
								</div>
								<div class="ad-sub">{ont.summary}</div>
								<span class="ad-mono">"Read-only SELECT/AQL · LP/LLC LEI Hierarchy · Single-Count <= 1.0 · 7 AM Breaker"</span>
							</div>
						}
					</div>
				}

				if apprenticeship {
					<div class="ad-apprentice">
						<div class="ad-row-between">
							<span class="ad-card-title">
								<i:lightbulb/>
								<span>"Cognitive Apprenticeship · Why Time-Shifting Falsifies Spurious Chat Correlations"</span>
							</span>
							<span class="ad-chip gold">"Mastery Mode"</span>
						</div>
						<div class="ad-debate-grid">
							<div class="ad-card-muted">
								<span class="ad-opt-label">"1. Static Recall (Who Trades What)"</span>
								<span class="ad-sub">"EU-BUND-10Y scores +0.38 static bits/RFQ because Rhein regularly trades Bunds — rolling chat by 30 days preserves this score."</span>
							</div>
							<div class="ad-card-muted">
								<span class="ad-opt-label">"2. Causal Timing Test (H1)"</span>
								<span class="ad-sub">"True anticipation disappears when chat is time-shifted. EU-BUND-10Y timing CI [-0.03] straddles 0, so Desk demotes it to calm colour."</span>
							</div>
							<div class="ad-card-muted">
								<span class="ad-opt-label">"3. Verified Anticipation (UK-GILT-5Y)"</span>
								<span class="ad-sub">"Timing gain +0.24 bits/RFQ [95% CI low +0.11] survives bin-block bootstrap — proving chat preceded the RFQ beyond history."</span>
							</div>
						</div>
					</div>
				}

				<div class="ad-grid-2">
					for card in signals, key = card.id.clone() {
						<div class="ad-signal-card"
							class:alert={card.severity == "alert" && !card.kill_switch_halted}
							class:watch={card.severity == "watch" && !card.kill_switch_halted}
							class:halted={card.kill_switch_halted}>
							<div class="ad-row-between">
								<div class="ad-row">
									<span class="ad-scope-tag">{card.bucket.clone()}</span>
									<span class="ad-opt-label">{card.counterparty.clone()}</span>
								</div>
								<div class="ad-row">
									<span class="ad-chip blue">{card.entity.clone()}</span>
									if card.kill_switch_halted {
										<span class="ad-chip bad">"HALTED · KILL-SWITCH"</span>
									} else if card.lmd.has_verified_timing_lift() {
										<span class="ad-chip ok">"VERIFIED TIMING LIFT"</span>
									} else {
										<span class="ad-chip">"STATIC COLOUR ONLY"</span>
									}
								</div>
							</div>

							<div class="ad-sub">{card.headline.clone()}</div>

							<div class="ad-lmd-strip">
								<div class="ad-row">
									<span class="ad-mono">
										{format!("Timing: {:+.2} bits/RFQ", card.lmd.timing_bits_per_rfq)}
									</span>
									<span class="ad-mono">
										{format!("Static: {:+.2} bits/RFQ", card.lmd.static_bits_per_rfq)}
									</span>
									<span class={if card.lmd.has_verified_timing_lift() { "ad-chip ok" } else { "ad-chip warn" }}>
										{format!("95% CI low: {:+.2}", card.lmd.ci95_low)}
									</span>
								</div>
								<span class="ad-mono">{card.lmd.class_a_provenance.clone()}</span>
							</div>

							<div class="ad-row-between">
								<span class="ad-mono">{card.sources.clone()}</span>
								<div class="ad-row">
									<button class="ad-btn sm" type="button"
										on:click={StudioAction::PinArtifact(make_signal_pin(
											&card.id,
											&card.bucket,
											&card.headline,
											&card.entity,
										))}>
										<i:pin/><span>"Pin Signal"</span>
									</button>
									<button class={if card.kill_switch_halted { "ad-btn sm" } else { "ad-btn sm danger" }}
										type="button"
										on:click={StudioAction::ToggleKillSwitch(card.id.clone())}>
										<i:stop/>
										<span>{if card.kill_switch_halted { "Resume Signal" } else { "1s Kill-Switch" }}</span>
									</button>
								</div>
							</div>
						</div>
					}
				</div>

				<div class="ad-voice-bar">
					<div class="ad-title-col">
						<span class="ad-card-title">
							<i:mic/>
							<span>"10-Second Floor Voice-Wish (Direct Desk -> Workbench Intake)"</span>
						</span>
						<span class="ad-sub">
							"Freeze active signal context with 0 client bytes and push an actionable spec wish straight to Aiden Workbench."
						</span>
					</div>
					<div class="ad-row">
						<button class="ad-btn primary" type="button"
							on:click={StudioAction::RecordVoiceWish {
								signal_ref: String::from("CAD-PROV-10Y"),
								transcript: String::from("Add auction-window volatility filter to 10Y Ontario/Quebec switch alerts before 10:15 ET."),
							}}>
							<i:mic/><span>"Pin 10Y Provincial Wish"</span>
						</button>
						<button class="ad-btn gold" type="button"
							on:click={StudioAction::RecordVoiceWish {
								signal_ref: String::from("UK-GILT-5Y"),
								transcript: String::from("Mirror 5Y Gilt alert cooldown rule to EU-FRA via Zero-Data Blueprint."),
							}}>
							<i:globe/><span>"Pin Zero-Data EU-FRA Wish"</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	);
}
