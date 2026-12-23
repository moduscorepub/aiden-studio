//! Global Institutional Phase/Validity Ribbon (`#ad-ribbon`) & Live Ring-Fence
//! Clipboard DLP Alert Bar (`#ad-dlp-bar`).

use aiden_aidlcx_view::StageValidity;
use aiden_studio_icons::Icon;
use aiden_ui::ui;

use super::{StudioAction, StudioPersona, StudioSurface};
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden) {
	let s = &app.studio;
	let persona = s.persona;
	let surface = s.surface;
	let snap = &s.snapshot;
	let attn = snap.team_workspace.attention;
	let scope_str = snap.scope.as_str().to_owned();
	let title = snap.active_intent_title.clone();
	let phase_idx = match snap.phase {
		aiden_aidlcx_view::PhaseId::Initialization => 0,
		aiden_aidlcx_view::PhaseId::Ideation => 1,
		aiden_aidlcx_view::PhaseId::Inception => 2,
		aiden_aidlcx_view::PhaseId::Construction => 3,
		aiden_aidlcx_view::PhaseId::Operation => 4,
	};
	let phase_label = format!("P{phase_idx} · {}", snap.current_stage);
	let validity = snap.validity;
	let validity_label = validity.as_str().to_owned();
	let attn_badge = format!(
		"{}G · {}Q · {}U",
		attn.open_gates, attn.open_questions, attn.unclaimed_units
	);
	let entity = s.active_entity.clone();
	let entity_class = if entity.eq_ignore_ascii_case("EU-FRA") {
		"ad-rib-btn entity entity-eu"
	} else if entity.eq_ignore_ascii_case("UK-LDN") {
		"ad-rib-btn entity entity-uk"
	} else {
		"ad-rib-btn entity"
	};
	let pin_count = snap.pinned_artifacts.len();
	let pin_label = format!("{pin_count} Pin{}", if pin_count == 1 { "" } else { "s" });
	let disk_badge = if snap.found_on_disk { "DISK" } else { "PREVIEW" };
	let apprenticeship = s.apprenticeship_mode;
	let dlp_alert = s.dlp_alert.clone();

	let ribbon_root = s.ribbon_root;
	let dlp_root = s.dlp_root;
	let doc = &mut app.ui;

	ui!(patch doc, ribbon_root =>
		<header id="ad-ribbon" role="banner">
			<div class="ad-rib-left">
				<span class="ad-brand">
					<i:aiden/>
					<span>"Aiden Studio"</span>
					<span class="ad-brand-badge">"RBC"</span>
				</span>
				<div class="ad-seg" role="tablist" aria-label="Persona Mode">
					<button class="ad-seg-btn" class:on={persona == StudioPersona::Code} type="button"
						on:click={StudioAction::SetPersona(StudioPersona::Code)}>
						<i:terminal/><span>"Aiden Code"</span>
					</button>
					<button class="ad-seg-btn" class:on={persona == StudioPersona::Workbench} type="button"
						on:click={StudioAction::SetPersona(StudioPersona::Workbench)}>
						<i:compass/><span>"Workbench"</span>
					</button>
					<button class="ad-seg-btn" class:on={persona == StudioPersona::Desk} type="button"
						on:click={StudioAction::SetPersona(StudioPersona::Desk)}>
						<i:activity/><span>"Desk"</span>
					</button>
					<button class="ad-seg-btn" class:on={persona == StudioPersona::Governance} type="button"
						on:click={StudioAction::SetPersona(StudioPersona::Governance)}>
						<i:shield/><span>"Governance"</span>
					</button>
				</div>
			</div>

			<div class="ad-rib-center">
				<button class="ad-phase-pill" class:on={surface == StudioSurface::RunControl} type="button"
					title="Open Native AIDLCx Run Control"
					on:click={StudioAction::ToggleRunControl}>
					<span class="ad-scope-tag">{scope_str}</span>
					<span class="ad-phase-title">{title}</span>
					<span class="ad-mono">{phase_label}</span>
					<span class="ad-val-dot"
						class:warn={validity == StageValidity::Stale || validity == StageValidity::NeedsRevalidation}
						class:bad={attn.conflicts > 0}/>
					<span>{validity_label}</span>
					<span class="ad-mono">{attn_badge}</span>
					<span class="ad-brand-badge">{disk_badge}</span>
				</button>
			</div>

			<div class="ad-rib-right">
				<button class="ad-rib-btn" class:on={surface == StudioSurface::TeamWorkspace} type="button"
					title="Open 4-Bucket Team Workspace"
					on:click={StudioAction::SetSurface(StudioSurface::TeamWorkspace)}>
					<i:users/><span>"Team"</span>
				</button>
				<button class="ad-rib-btn" class:on={surface == StudioSurface::WorkplaneDeck} type="button"
					title="Open Spatial AIDLCx Workplane Flight Deck"
					on:click={StudioAction::SetSurface(StudioSurface::WorkplaneDeck)}>
					<i:layers/><span>"Workplane"</span>
				</button>
				<button class="ad-rib-btn" class:on={apprenticeship} type="button"
					title="Toggle Cognitive Apprenticeship Mode (Cross-Model Debates & Causal Explainers)"
					on:click={StudioAction::ToggleApprenticeship}>
					<i:lightbulb/><span>"Coach"</span>
				</button>
				<button class="ad-rib-btn pin-badge" type="button"
					title="Universal Click-to-Steer Pinned Artifacts"
					on:click={StudioAction::SetSurface(StudioSurface::RunControl)}>
					<i:pin/><span>{pin_label}</span>
				</button>
				<button class={entity_class} type="button"
					title="Active Legal-Entity Ring-Fence (Click to cycle)"
					on:click={StudioAction::CycleEntity}>
					<i:lock/><span>{entity}</span>
				</button>
			</div>
		</header>
	);

	let has_dlp = dlp_alert.is_some();
	let dlp_summary = dlp_alert.as_ref().map_or_else(String::new, |r| {
		let mdm = if r.locked_by_mdm { " [MDM-LOCKED]" } else { "" };
		format!(
			"BLOCKED{mdm} {} -> {} · {} · Redacted preview: \"{}\"",
			r.source_entity, r.target_entity, r.reason, r.preview
		)
	});

	ui!(patch doc, dlp_root =>
		<div id="ad-dlp-bar" role="alert" hidden={!has_dlp}>
			<div class="ad-dlp-main">
				<i:shield-alert/>
				<span class="ad-dlp-tag">"RING-FENCE DLP"</span>
				<span>{dlp_summary}</span>
			</div>
			<button class="ad-btn sm danger" type="button" on:click={StudioAction::DismissDlp}>
				<i:x/><span>"Acknowledge"</span>
			</button>
		</div>
	);
}
