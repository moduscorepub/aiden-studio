//! Spatial AIDLCx Workplane Flight Deck:
//! Renders Construction Units (`U1..Un`) in topological dependency lanes with
//! orbiting 4-agent governance rings (`Coding Harness`, `Cross-Model Reviewer`,
//! `Continuous Advisor`, `project-checks`), wing telemetry, and 1-click Atomic Claim.

use aiden_aidlcx_view::{QuotedArtifact, QuotedSourceKind, UnitDagNode};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{StudioAction, StudioSurface};
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let intent_id = snap
		.active_intent_id
		.clone()
		.unwrap_or_else(|| String::from("261222-payments-retry"));
	let intent_title = snap.active_intent_title.clone();
	let entity = s.active_entity.clone();
	let banner = s.status_banner.clone();

	// Partition Unit DAG cleanly into 3 topological lanes (roots -> parallel mid -> convergence).
	let mut lane_roots: Vec<UnitDagNode> = Vec::new();
	let mut lane_mid: Vec<UnitDagNode> = Vec::new();
	let mut lane_sink: Vec<UnitDagNode> = Vec::new();
	for node in &snap.unit_dag {
		if node.depends_on.is_empty() {
			lane_roots.push(node.clone());
		} else if node.depends_on.len() >= 2 {
			lane_sink.push(node.clone());
		} else {
			lane_mid.push(node.clone());
		}
	}
	let lanes = [
		("Lane 1 · Foundation Units (0 upstream deps)", lane_roots),
		("Lane 2 · Parallel Construction Waves", lane_mid),
		("Lane 3 · Convergence, TS-1 Storm & Release Gate", lane_sink),
	];

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:layers/>
							<span>"Spatial AIDLCx Workplane · Construction Unit Flight Deck"</span>
						</span>
						<div class="ad-h1">{format!("{intent_title} — Unit DAG & Orbiting Governance Rings")}</div>
						<div class="ad-sub">
							"Every Construction Unit orbits 4 sovereign subagents (Coding Harness, Cross-Model Reviewer, Continuous Advisor, project-checks) with SHA-256 gate guards."
						</div>
					</div>
					<div class="ad-hd-actions">
						<button class="ad-btn primary" type="button" on:click={StudioAction::OpenRealWorkplane}>
							<i:sparkle/><span>"Open Interactive GPU Canvas Workplane"</span>
						</button>
						<button class="ad-btn" type="button" on:click={StudioAction::SetSurface(StudioSurface::TeamWorkspace)}>
							<i:users/><span>"Team Workspace"</span>
						</button>
						<button class="ad-btn" type="button" on:click={StudioAction::SetSurface(StudioSurface::Terminals)}>
							<i:terminal/><span>"Terminals"</span>
						</button>
					</div>
				</div>

				if let Some((tone, msg)) = banner {
					<div class={format!("ad-notice {tone}")}>
						<span>{msg}</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>"Dismiss"</button>
					</div>
				}

				<div class="ad-flight-deck">
					<div class="ad-row-between">
						<div class="ad-row">
							<span class="ad-chip blue">{format!("Intent: {intent_id}")}</span>
							<span class="ad-chip ok">{format!("{} Construction Units Mapped", snap.unit_dag.len())}</span>
							<span class="ad-chip gold">"Edge Topology: U1 -> (U2, U3) -> U4"</span>
						</div>
						<span class="ad-mono">{format!("Ring-Fence: {entity}")}</span>
					</div>

					<div class="ad-dag-lanes">
						for (lane_title, nodes) in lanes, key = lane_title {
							<div class="ad-dag-lane">
								<div class="ad-lane-label">{lane_title}</div>
								for node in nodes, key = node.unit_id.clone() {
									<div class="ad-dag-sheet"
										class:completed={node.status == "completed"}
										class:claimed={node.status == "claimed"}
										class:unclaimed={node.status == "unclaimed"}>
										<div class="ad-row-between">
											<div class="ad-row">
												<span class="ad-scope-tag">{node.unit_id.clone()}</span>
												<span class="ad-opt-label">{node.title.clone()}</span>
											</div>
											<span class={match node.status.as_str() {
												"completed" => "ad-chip ok",
												"claimed" => "ad-chip blue",
												_ => "ad-chip gold",
											}}>{node.status.clone()}</span>
										</div>

										<div class="ad-row">
											if node.depends_on.is_empty() {
												<span class="ad-chip ok">"Root Unit · Ready Immediately"</span>
											} else {
												<span class="ad-chip blue">
													{format!("Depends on: {}", node.depends_on.join(" + "))}
												</span>
											}
											if let Some(owner) = &node.owner {
												<span class="ad-mono">{owner.clone()}</span>
											} else {
												<span class="ad-chip gold">"Unclaimed Lease"</span>
											}
										</div>

										<div class="ad-orbital-ring">
											for (agent_name, agent_state) in node.ring_agents.clone(), key = format!("{}-{agent_name}", node.unit_id) {
												<div class="ad-orbit-pill">
													<span>{agent_name}</span>
													<span class={match agent_state.as_str() {
														"done" | "clean" => "ad-chip ok",
														"working" | "watching" => "ad-chip blue",
														"dirty" => "ad-chip warn",
														_ => "ad-chip",
													}}>{agent_state}</span>
												</div>
											}
										</div>

										<div class="ad-row-between">
											<span class="ad-mono">{node.wing_summary.clone()}</span>
											if let Some(gate) = &node.blocked_gate {
												<span class="ad-chip warn">{format!("Gate: {gate}")}</span>
											}
										</div>

										<div class="ad-row">
											if node.status == "unclaimed" {
												<button class="ad-btn sm primary" type="button"
													on:click={StudioAction::ClaimUnit {
														intent_id: intent_id.clone(),
														unit_id:   node.unit_id.clone(),
													}}>
													<i:rocket/><span>{format!("Claim {}", node.unit_id)}</span>
												</button>
											}
											<button class="ad-btn sm" type="button"
												on:click={StudioAction::PinArtifact(QuotedArtifact {
													kind:       QuotedSourceKind::UnitNode,
													reference:  format!("aidlcx/active/{intent_id}/construction/units/{}", node.unit_id),
													line_start: None,
													line_end:   None,
													label:      format!("Unit {} · {}", node.unit_id, node.title),
													excerpt:    node.wing_summary.clone(),
													entity_tag: entity.clone(),
												})}>
												<i:pin/><span>"Pin Unit (Click-4)"</span>
											</button>
										</div>
									</div>
								}
							</div>
						}
					</div>
				</div>
			</div>
		</div>
	);
}
