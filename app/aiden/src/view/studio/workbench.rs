//! Zero-Terminal **Aiden Workbench** (BA, Product & Transformation Persona):
//! Zero shell/tab chrome. 3-column Living Business Workbench with Floor Intake
//! Queue + Living Desk Glossary, 120fps Interactive What-If Spec Simulator
//! (deterministic 50-client HTTP 504 collision model + TC-001/TC-002/TS-1 probes +
//! SHA-256 Spec Lock), strictly jargon-free BusinessCopy AIDLCx decisions,
//! Two-Level Spider-to-River (`A -> H`), and 1-Click Zero-Data Blueprint Clone.

use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{StudioAction, StudioPersona};
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let desk = &s.desk;
	let sim = desk.simulator.evaluate();
	let params = sim.params;
	let snap = &s.snapshot;
	let banner = s.status_banner.clone();
	let entity = s.active_entity.clone();
	let biz_summary = snap
		.team_workspace
		.intents
		.first()
		.map_or_else(
			|| String::from("Business specification ready for review."),
			|c| c.role_copy.business.as_str().to_owned(),
		);
	let open_q = snap.questions.first().cloned();
	let intake = desk.intake_queue.clone();
	let glossary = desk.glossary.clone();
	let river = desk.data_river.clone();
	let clones = desk.zero_data_clones_count;
	let apprenticeship = s.apprenticeship_mode;

	let coll_pct = sim.collision_rate_pct;
	let coll_bar = format!("{}%", coll_pct.clamp(2.0, 100.0).round() as u32);
	let p99_bar = format!("{}%", ((sim.p99_recovery_ms as f64 / 2000.0) * 100.0).clamp(4.0, 100.0).round() as u32);
	let sat_bar = format!("{}%", sim.peak_saturation_pct.clamp(4, 100));

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:compass/>
							<span>"Aiden Workbench · Zero-Terminal BA & Product Mode · Business Lens Enforced"</span>
						</span>
						<div class="ad-h1">"Living Business Specification & Interactive What-If Simulator"</div>
						<div class="ad-sub">
							"No terminal or command line visible. Tune operational thresholds live, verify executable test probes at 120fps, and lock parameters straight into an AIDLCx SHA-256 contract."
						</div>
					</div>
					<div class="ad-hd-actions">
						<span class="ad-chip ok">"0 Engineering Jargon (BusinessCopy)"</span>
						<span class="ad-chip blue">{format!("Entity: {entity}")}</span>
						<button class="ad-btn" type="button" on:click={StudioAction::SetPersona(StudioPersona::Desk)}>
							<i:activity/><span>"Open Aiden Desk"</span>
						</button>
					</div>
				</div>

				if let Some((tone, msg)) = banner {
					<div class={format!("ad-notice {tone}")}>
						<span>{msg}</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>"Dismiss"</button>
					</div>
				}

				if apprenticeship {
					<div class="ad-apprentice">
						<div class="ad-row-between">
							<span class="ad-card-title">
								<i:lightbulb/>
								<span>"Cognitive Apprenticeship · Why Interactive Failure-Mode Simulation Beats Static BRDs"</span>
							</span>
							<span class="ad-chip gold">"Mastery Mode"</span>
						</div>
						<div class="ad-sub">
							"Try clicking '120-Client Storm' below to observe TC-001 and TS-1 fail live before a single production line is deployed, then increase Full Jitter Spread to 85% and watch herd collision collapse below 6%."
						</div>
					</div>
				}

				<div class="ad-grid-3">
					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:mic/>
								<span>{format!("Floor Intake Queue ({})", intake.len())}</span>
							</span>
							<span class="ad-chip gold">"From Aiden Desk"</span>
						</div>

						for wish in intake, key = wish.id.clone() {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<div class="ad-row">
										<span class="ad-chip blue">{wish.id}</span>
										<span class="ad-opt-label">{wish.signal_ref}</span>
									</div>
									<span class="ad-chip ok">{wish.entity}</span>
								</div>
								<div class="ad-sub">{wish.transcript}</div>
								if wish.zero_data {
									<span class="ad-mono">"Zero-Data eligible · 0 client bytes"</span>
								}
							</div>
						}

						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:doc/>
								<span>"Living Desk Glossary"</span>
							</span>
						</div>

						for g in glossary, key = g.term.clone() {
							<div class="ad-card-muted">
								<div class="ad-row-between">
									<span class="ad-opt-label">{g.term}</span>
									<span class="ad-chip">{g.owner}</span>
								</div>
								<div class="ad-sub">{g.definition}</div>
							</div>
						}
					</div>

					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:sliders/>
								<span>"120fps Interactive Spec Simulator (HTTP 504 Retry Storm)"</span>
							</span>
							<span class="ad-mono">{format!("sha256:{}", sim.spec_lock_sha)}</span>
						</div>

						<div class="ad-row">
							<button class="ad-btn sm" type="button" on:click={StudioAction::SimPreset("default")}>
								"RBC Default"
							</button>
							<button class="ad-btn sm" type="button" on:click={StudioAction::SimPreset("calm")}>
								"50-Client Calm"
							</button>
							<button class="ad-btn sm danger" type="button" on:click={StudioAction::SimPreset("storm")}>
								"120-Client Storm"
							</button>
						</div>

						<div class="ad-sim-metrics">
							<div class="ad-metric-box">
								<span class="ad-kpi-lbl">"Collision Rate"</span>
								<span class={if coll_pct <= 12.0 { "ad-metric-num ok" } else { "ad-metric-num bad" }}>
									{format!("{coll_pct:.1}%")}
								</span>
								<div class="ad-bar-track">
									<div class={if coll_pct <= 12.0 { "ad-bar-fill ok" } else { "ad-bar-fill bad" }}
										style:width={&coll_bar}/>
								</div>
							</div>
							<div class="ad-metric-box">
								<span class="ad-kpi-lbl">"p99 Recovery"</span>
								<span class={if sim.p99_recovery_ms <= 1500 { "ad-metric-num ok" } else { "ad-metric-num bad" }}>
									{format!("{} ms", sim.p99_recovery_ms)}
								</span>
								<div class="ad-bar-track">
									<div class={if sim.p99_recovery_ms <= 1500 { "ad-bar-fill ok" } else { "ad-bar-fill warn" }}
										style:width={&p99_bar}/>
								</div>
							</div>
							<div class="ad-metric-box">
								<span class="ad-kpi-lbl">"Gateway Peak"</span>
								<span class="ad-metric-num">{format!("{}%", sim.peak_saturation_pct)}</span>
								<div class="ad-bar-track">
									<div class="ad-bar-fill" style:width={&sat_bar}/>
								</div>
							</div>
						</div>

						<div class="ad-stepper">
							<span>"Concurrent Client Burst"</span>
							<div class="ad-step-btns">
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: -10, backoff_delta: 0, jitter_delta: 0, breaker_delta: 0 }}>
									"-10"
								</button>
								<span class="ad-step-val">{format!("{}", params.client_count)}</span>
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 10, backoff_delta: 0, jitter_delta: 0, breaker_delta: 0 }}>
									"+10"
								</button>
							</div>
						</div>

						<div class="ad-stepper">
							<span>"Base Retry Backoff"</span>
							<div class="ad-step-btns">
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: -50, jitter_delta: 0, breaker_delta: 0 }}>
									"-50ms"
								</button>
								<span class="ad-step-val">{format!("{} ms", params.backoff_base_ms)}</span>
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: 50, jitter_delta: 0, breaker_delta: 0 }}>
									"+50ms"
								</button>
							</div>
						</div>

						<div class="ad-stepper">
							<span>"Full Jitter Spread"</span>
							<div class="ad-step-btns">
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: 0, jitter_delta: -10, breaker_delta: 0 }}>
									"-10%"
								</button>
								<span class="ad-step-val">{format!("{}%", params.jitter_pct)}</span>
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: 0, jitter_delta: 10, breaker_delta: 0 }}>
									"+10%"
								</button>
							</div>
						</div>

						<div class="ad-stepper">
							<span>"Circuit Breaker Trip Cap"</span>
							<div class="ad-step-btns">
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: 0, jitter_delta: 0, breaker_delta: -5 }}>
									"-5%"
								</button>
								<span class="ad-step-val">{format!("{}%", params.circuit_breaker_pct)}</span>
								<button class="ad-btn sm" type="button"
									on:click={StudioAction::SimAdjust { clients_delta: 0, backoff_delta: 0, jitter_delta: 0, breaker_delta: 5 }}>
									"+5%"
								</button>
							</div>
						</div>

						for probe in sim.probes, key = probe.id.clone() {
							<div class="ad-unit-mini">
								<div class="ad-row">
									<span class={if probe.passed { "ad-chip ok" } else { "ad-chip bad" }}>
										{if probe.passed { format!("{} PASS", probe.id) } else { format!("{} FAIL", probe.id) }}
									</span>
									<span>{probe.title}</span>
								</div>
								<span class="ad-mono">{probe.reading}</span>
							</div>
						}

						<button class="ad-btn primary" type="button" on:click={StudioAction::LockSpecParams}>
							<i:lock/><span>"Lock Parameters into SHA-256 AIDLCx Contract"</span>
						</button>
					</div>

					<div class="ad-card">
						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:check/>
								<span>"Business-Lens AIDLCx Decision"</span>
							</span>
							<span class="ad-chip ok">"Plain Language"</span>
						</div>

						<div class="ad-card-muted">
							<div class="ad-sub">{biz_summary}</div>
							if let Some(q) = open_q {
								<div class="ad-opt-label">{format!("{}: {}", q.id, q.prompt)}</div>
								for choice in q.choices, key = choice.clone() {
									<button class="ad-opt-btn"
										class:picked={q.answer.as_deref() == Some(choice.as_str())}
										type="button"
										on:click={StudioAction::AnswerQuestion {
											question_id: q.id.clone(),
											answer:      choice.clone(),
										}}>
										<span class="ad-opt-label">{choice}</span>
									</button>
								}
							}
						</div>

						<div class="ad-card-hd">
							<span class="ad-card-title">
								<i:flow/>
								<span>"Spider-to-River Pipeline (A -> H)"</span>
							</span>
							<span class="ad-chip gold">{format!("{clones} Zero-Data Clone(s)")}</span>
						</div>

						<div class="ad-river">
							for node in river, key = node.code.clone() {
								<div class="ad-river-node"
									class:amber={node.health == "amber_blocker"}
									class:live={node.health == "live"}>
									<div class="ad-row">
										<span class="ad-river-code">{node.code}</span>
										<span>{node.label}</span>
									</div>
									<span class={if node.health == "amber_blocker" { "ad-chip warn" } else { "ad-chip ok" }}>
										{node.entity}
									</span>
								</div>
							}
						</div>

						<button class="ad-btn gold" type="button"
							on:click={StudioAction::CloneZeroDataBlueprint(String::from("EU-FRA"))}>
							<i:globe/><span>"Clone Zero-Data Blueprint (UK-LDN -> EU-FRA · 0 Client Bytes)"</span>
						</button>
					</div>
				</div>
			</div>
		</div>
	);
}
