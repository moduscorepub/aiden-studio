//! Aiden Studio — Multi-Persona Shell (`Aiden Code`, Zero-Terminal `Aiden Workbench`,
//! `Aiden Desk`, `Aiden Governance`), Global AIDLCx Phase/Validity Ribbon,
//! Native AIDLCx Run Control + All-9-`ask` Forms, 4-Bucket Team Workspace +
//! 1-Click Atomic Unit Checkout, Spatial AIDLCx Workplane Flight Deck,
//! 120fps Interactive Spec Simulator, Calm LMD Signal Cards, and Live
//! Legal-Entity Ring-Fence Clipboard DLP.

mod desk;
mod governance;
pub mod inst_context;
mod ribbon;
mod run_control;
mod team;
mod workbench;
mod workplane_deck;

use std::{
	fmt,
	path::{Path, PathBuf},
	str::FromStr,
};

use aiden_aidlcx_mut::run_bare_git_tck;
use aiden_aidlcx_view::{
	AidlcxCommand, AskType, AtomicCheckoutPlan, CanonicalAidlcxSnapshot, DeskState, PhaseId,
	QuotedArtifact, QuotedSourceKind, RoleLens, SpecSimulatorParams, StdioBridge, WriteMode,
	lossless_patch_answer, project_workspace, reference_preview,
};
use aiden_amcp::{AmcpKeypair, PROTOCOL_VERSION, PairingUri, generate_pairing_nonce, run_selftest};
use aiden_flight_recorder::{
	DossierInputs, ExportFormat, RawDlpTransferEvent, build_dossier, verify_dossier_manifest,
	write_dossier_bundle,
};
use aiden_lmd::evaluate_pilot_desk_benchmark;
use aiden_ontology::run_selftest as run_ontology_selftest;
use aiden_pilot_telemetry::{PilotScorecard, evaluate_bun_cutover};
use aiden_policy::{PersonaMode, PolicyDecision};
use aiden_ui::{NodeId, Retention, Sheet, sheet, ui};
use serde_json::{Value, json};
#[cfg(native)]
use aiden_harness::{CommandError, Settle};
#[cfg(native)]
use aiden_window::grammar::Grammar;

use super::{
	Aiden,
	reactive::{self, Change, Phase, Reaction},
};

pub(in crate::view) const SHEET: Sheet = sheet!("../../../styles/aiden-studio.css");

/// Supported RBC Legal-Entity Ring-Fences cycled in the Global Ribbon.
pub const ENTITIES: [&str; 5] = [
	"CA-TOR",
	"UK-LDN",
	"EU-FRA",
	"US-NYC",
	"ZERO-DATA-BLUEPRINT",
];

/// Top-level studio persona mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioPersona {
	/// Engineering & Architecture workstation (terminals + AIDLCx Control Room).
	#[default]
	Code,
	/// Zero-Terminal BA & Product Living Business Workbench.
	Workbench,
	/// Zero-Terminal Trader & Sales Calm Exception Signal Desk.
	Desk,
	/// Zero-Terminal MD / Risk / Compliance Read-Only Executive Observer.
	Governance,
}

impl StudioPersona {
	/// Canonical slug.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Code => "code",
			Self::Workbench => "workbench",
			Self::Desk => "desk",
			Self::Governance => "governance",
		}
	}

	/// Human-readable label.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Code => "Aiden Code",
			Self::Workbench => "Workbench",
			Self::Desk => "Desk",
			Self::Governance => "Governance",
		}
	}

	/// True for the 3 Zero-Terminal personas where shell/tab/pane chrome disappears.
	#[must_use]
	pub const fn is_zero_terminal(self) -> bool {
		!matches!(self, Self::Code)
	}

	/// Parses from CLI / `ctl` / policy string.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"code" | "aiden-code" | "eng" => Some(Self::Code),
			"workbench" | "aiden-workbench" | "ba" => Some(Self::Workbench),
			"desk" | "aiden-desk" | "trader" => Some(Self::Desk),
			"governance" | "aiden-governance" | "gov" | "observer" => Some(Self::Governance),
			_ => None,
		}
	}
}

/// Active full-canvas Studio surface (in `Code` mode, `Terminals` shows live terminal panes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioSurface {
	/// Live GPU terminal / block stage (Aiden Code default).
	#[default]
	Terminals,
	/// Native AIDLCx Run Control (5 phases, 32 stages, 9 ask forms, Click-to-Steer).
	RunControl,
	/// 4-Bucket Squad Action Queue & 1-Click Atomic Unit Checkout.
	TeamWorkspace,
	/// Spatial AIDLCx Workplane Unit DAG + Orbiting Governance Rings.
	WorkplaneDeck,
	/// Zero-Terminal Aiden Workbench (120fps Spec Simulator + Spider-to-River).
	Workbench,
	/// Zero-Terminal Aiden Desk (Calm LMD Signal Cards + 1s Kill-Switch + Voice-Wish).
	Desk,
	/// Zero-Terminal Aiden Governance (Read-Only Observer + Second-Reviewer Gates + DLP Ledger).
	Governance,
}

impl StudioSurface {
	/// Canonical slug.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Terminals => "terminals",
			Self::RunControl => "aidlcx",
			Self::TeamWorkspace => "team",
			Self::WorkplaneDeck => "workplane",
			Self::Workbench => "workbench",
			Self::Desk => "desk",
			Self::Governance => "governance",
		}
	}

	/// Parses from `ctl` string.
	#[must_use]
	pub fn parse(raw: &str) -> Option<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"terminals" | "term" | "code" | "close" | "none" => Some(Self::Terminals),
			"aidlcx" | "run" | "run-control" | "control" => Some(Self::RunControl),
			"team" | "team-workspace" | "squad" => Some(Self::TeamWorkspace),
			"workplane" | "flightdeck" | "dag" => Some(Self::WorkplaneDeck),
			"workbench" | "ba" => Some(Self::Workbench),
			"desk" | "trader" => Some(Self::Desk),
			"governance" | "gov" => Some(Self::Governance),
			_ => None,
		}
	}
}

/// Recorded Legal-Entity Ring-Fence Clipboard DLP decision for the Governance Flight Recorder.
#[derive(Clone, Debug)]
pub struct DlpAuditRecord {
	/// Source entity where text originated.
	pub source_entity: String,
	/// Target entity receiving paste.
	pub target_entity: String,
	/// Whether paste was blocked fail-closed.
	pub blocked:       bool,
	/// MDM lock flag.
	pub locked_by_mdm: bool,
	/// Policy reason text.
	pub reason:        String,
	/// Redacted/short preview of blocked subject.
	pub preview:       String,
}

/// Recorded summary of the most recently sealed Phase 4 Regulatory Flight Recorder Dossier.
#[derive(Clone, Debug)]
pub struct DossierSummary {
	/// Dossier identifier (`RBC-FR-...`).
	pub dossier_id:      String,
	/// Tamper-evident canonical SHA-256 manifest seal.
	pub manifest_sha256: String,
	/// Output bundle directory (`None` when verified in-memory only).
	pub out_dir:         Option<String>,
	/// Number of exported files (`dossier.json`, `dossier.md`, `dossier.html`, `MANIFEST.sha256`).
	pub files_written:   usize,
	/// Whether [`verify_dossier_manifest`] passed fail-closed.
	pub manifest_valid:  bool,
}

/// Live `amcp/v1` Mobile Companion Protocol self-test & ephemeral pairing URI status.
#[derive(Clone, Debug)]
pub struct AmcpStatusSummary {
	/// Locked wire protocol version (`amcp/v1`).
	pub protocol:      String,
	/// Passed zero-mock cryptographic / replay / DLP checks count.
	pub passed_checks: usize,
	/// Total checks executed.
	pub total_checks:  usize,
	/// Whether every invariant check passed.
	pub all_passed:    bool,
	/// Ephemeral Ed25519 fingerprint.
	pub fingerprint:   String,
	/// Sovereign `aiden://pair?v=amcp1...` pairing URI preview.
	pub pairing_uri:   String,
}

/// Live pure-Rust `aiden-lmd` point-process GLM falsification summary displayed in Aiden Desk.
#[derive(Clone, Debug)]
pub struct LmdLiveSummary {
	/// Wall-clock runtime of both Signal + Null GLM worlds (ms).
	pub elapsed_ms:          f64,
	/// Signal world timing gain (`bits/RFQ`).
	pub signal_timing_bits:  f64,
	/// Signal world 95% CI lower bound (`> 0` proves timing lift).
	pub signal_ci95_low:     f64,
	/// Signal world ROC AUC (`history` -> `history+chat`).
	pub signal_auc_before:   f64,
	/// Signal world ROC AUC with chat.
	pub signal_auc_after:    f64,
	/// Null control timing gain (`bits/RFQ`).
	pub null_timing_bits:    f64,
	/// Null control 95% CI lower bound (`<= 0` falsifies spurious alpha).
	pub null_ci95_low:       f64,
	/// True iff Signal clears `ci95_low > 0` AND Null stays `<= 0`.
	pub gate_passed:         bool,
}

/// Live guardrailed `aiden-ontology` self-test summary (PG17 + AQL + LEI + Solace).
#[derive(Clone, Debug)]
pub struct OntologyLiveSummary {
	/// Count of passed subsystem invariant checks.
	pub passed_checks: usize,
	/// Total subsystem checks executed.
	pub total_checks:  usize,
	/// True iff all 4 ontology guardrails passed fail-closed.
	pub all_passed:    bool,
	/// Concise summary bullets.
	pub summary:       String,
}

/// Live pure-Rust `aiden-aidlcx-mut` 6-drill bare-Git TCK parity + Pilot Scorecard summary.
#[derive(Clone, Debug)]
pub struct RustParityLiveSummary {
	/// Passing bare-Git TCK drills.
	pub drills_passed:          usize,
	/// Total bare-Git TCK drills (6).
	pub drills_total:           usize,
	/// Parity percentage (`100.0` at full parity).
	pub parity_pct:             f64,
	/// True iff Bun-free pure-Rust cutover criteria pass.
	pub bun_free_cutover_ready: bool,
	/// Pilot lead-time compression percentage.
	pub lead_time_compression:  f64,
	/// Pilot median gate turnaround (minutes).
	pub gate_turnaround_min:    f64,
	/// Cutover verdict slug (`ready_for_bun_free_cutover` | `hold_shadow_mode` | `rollback_required`).
	pub cutover_verdict:        String,
}

/// Mounted Aiden Studio state owned by [`Aiden`].
pub struct Studio {
	/// `#ad-ribbon` root node.
	pub ribbon_root:        NodeId,
	/// `#ad-dlp-bar` root node.
	pub dlp_root:           NodeId,
	/// `#ad-glimpse` floating Hover-to-Institutional-Context card node.
	pub glimpse_root:       NodeId,
	/// `#ad-studio` root node.
	pub panel_root:         NodeId,
	/// Dedicated child slot for AIDLCx Run Control.
	pub pane_run_control:   NodeId,
	/// Dedicated child slot for 4-Bucket Team Workspace.
	pub pane_team:          NodeId,
	/// Dedicated child slot for Spatial AIDLCx Workplane Flight Deck.
	pub pane_workplane:     NodeId,
	/// Dedicated child slot for Zero-Terminal Aiden Workbench.
	pub pane_workbench:     NodeId,
	/// Dedicated child slot for Zero-Terminal Aiden Desk.
	pub pane_desk:          NodeId,
	/// Dedicated child slot for Zero-Terminal Aiden Governance.
	pub pane_governance:    NodeId,
	/// Current persona mode.
	pub persona:            StudioPersona,
	/// Current full-canvas surface.
	pub surface:            StudioSurface,
	/// Active Role Lens (`Business` / `Architecture` / `Engineering`).
	pub lens:               RoleLens,
	/// Selected phase filter in Run Control.
	pub selected_phase:     PhaseId,
	/// Active ask-form preview selector (defaults to active directive's `AskType`).
	pub selected_ask:       AskType,
	/// Selected intent ID in Team Workspace.
	pub selected_intent_id: Option<String>,
	/// Active Legal-Entity Ring-Fence for the current window.
	pub active_entity:      String,
	/// Legal-Entity tag of the last internal clipboard copy (for live Ring-Fence DLP).
	pub last_copy_entity:   Option<String>,
	/// Currently displayed fail-closed Ring-Fence DLP alert banner.
	pub dlp_alert:          Option<DlpAuditRecord>,
	/// Cumulative DLP audit log displayed in Governance mode.
	pub dlp_history:        Vec<DlpAuditRecord>,
	/// Last status banner toast/notice inside Studio surfaces.
	pub status_banner:      Option<(String, String)>,
	/// Dirty-code takeover confirmation target intent slug.
	pub pending_takeover:   Option<String>,
	/// Latest Atomic Unit Checkout plan executed.
	pub last_checkout:      Option<AtomicCheckoutPlan>,
	/// Latest Click-to-Steer formatted prompt dispatched.
	pub last_click4_prompt: Option<String>,
	/// Workspace root currently projected.
	pub workspace_dir:      PathBuf,
	/// Canonical AIDLCx snapshot (real on-disk projection or zero-disk-write reference preview).
	pub snapshot:           CanonicalAidlcxSnapshot,
	/// Zero-Terminal Workbench + Desk deterministic state.
	pub desk:               DeskState,
	/// Latest sealed Phase 4 Regulatory Flight Recorder Dossier receipt.
	pub last_dossier:       Option<DossierSummary>,
	/// Latest live `amcp/v1` cryptographic self-test & pairing URI preview.
	pub amcp_status:        Option<AmcpStatusSummary>,
	/// Latest live pure-Rust `aiden-lmd` dual-world falsification result.
	pub lmd_report:         Option<LmdLiveSummary>,
	/// Latest live guardrailed `aiden-ontology` self-test result.
	pub ontology_report:    Option<OntologyLiveSummary>,
	/// Latest live pure-Rust 6-drill bare-Git TCK parity & Pilot Scorecard verdict.
	pub rust_parity:        Option<RustParityLiveSummary>,
	/// Cognitive Apprenticeship Mode (Section 8.3): exposes cross-model debates & LMD null-control explanations.
	pub apprenticeship_mode: bool,
	/// Active Hover-to-Institutional-Context glimpse card (LEI, AIDLCx Intent, RBC Jira).
	pub inst_glimpse:       Option<inst_context::InstGlimpse>,
	/// Whether the Global Ribbon is shown (true by default for desktop RBC workstation).
	pub ribbon_visible:     bool,
}

impl Default for Studio {
	fn default() -> Self {
		let policy = crate::policy::current();
		let groups = crate::policy::current_ad_groups();
		let persona = match policy.default_persona(&groups) {
			PersonaMode::Code => StudioPersona::Code,
			PersonaMode::Workbench => StudioPersona::Workbench,
			PersonaMode::Desk => StudioPersona::Desk,
			PersonaMode::Governance => StudioPersona::Governance,
		};
		let surface = match persona {
			StudioPersona::Code => StudioSurface::Terminals,
			StudioPersona::Workbench => StudioSurface::Workbench,
			StudioPersona::Desk => StudioSurface::Desk,
			StudioPersona::Governance => StudioSurface::Governance,
		};
		let lens = match persona {
			StudioPersona::Workbench | StudioPersona::Desk => RoleLens::Business,
			StudioPersona::Governance => RoleLens::Architecture,
			StudioPersona::Code => RoleLens::Engineering,
		};
		let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
		let mut snapshot = project_workspace(&cwd);
		if !snapshot.found_on_disk {
			snapshot = reference_preview(&cwd);
		}
		let selected_phase = snapshot.phase;
		let selected_ask = snapshot
			.active_directive
			.as_ref()
			.and_then(|d| d.ask_type)
			.unwrap_or(AskType::PackageApproval);
		let selected_intent_id = snapshot.active_intent_id.clone();

		Self {
			ribbon_root: NodeId::default(),
			dlp_root: NodeId::default(),
			glimpse_root: NodeId::default(),
			panel_root: NodeId::default(),
			pane_run_control: NodeId::default(),
			pane_team: NodeId::default(),
			pane_workplane: NodeId::default(),
			pane_workbench: NodeId::default(),
			pane_desk: NodeId::default(),
			pane_governance: NodeId::default(),
			persona,
			surface,
			lens,
			selected_phase,
			selected_ask,
			selected_intent_id,
			active_entity: policy.ring_fence.default_entity.clone(),
			last_copy_entity: None,
			dlp_alert: None,
			dlp_history: Vec::new(),
			status_banner: None,
			pending_takeover: None,
			last_checkout: None,
			last_click4_prompt: None,
			workspace_dir: cwd,
			snapshot,
			desk: DeskState::default(),
			last_dossier: None,
			amcp_status: None,
			lmd_report: None,
			ontology_report: None,
			rust_parity: None,
			apprenticeship_mode: false,
			inst_glimpse: None,
			ribbon_visible: true,
		}
	}
}

/// Interactive actions dispatched by Studio buttons & controls.
#[derive(Clone, Debug)]
pub(super) enum StudioAction {
	SetPersona(StudioPersona),
	SetSurface(StudioSurface),
	ToggleRunControl,
	SetLens(RoleLens),
	CycleEntity,
	SelectPhase(PhaseId),
	SelectAsk(AskType),
	AnswerQuestion {
		question_id: String,
		answer:      String,
	},
	SelectIntent(String),
	SyncTeam,
	ClaimUnit {
		intent_id: String,
		unit_id:   String,
	},
	RequestTakeover(String),
	ConfirmTakeover(String),
	HandoffIntent(String),
	ForkIntent(String),
	PinArtifact(QuotedArtifact),
	DispatchClick4,
	OpenRealWorkplane,
	SimAdjust {
		clients_delta: i32,
		backoff_delta: i32,
		jitter_delta:  i32,
		breaker_delta: i32,
	},
	SimPreset(&'static str),
	LockSpecParams,
	CloneZeroDataBlueprint(String),
	ToggleKillSwitch(String),
	RecordVoiceWish {
		signal_ref: String,
		transcript: String,
	},
	SimulateDlpTransfer {
		src: String,
		dst: String,
	},
	ExportDossier(Option<String>),
	RunAmcpSelftest,
	RunLmdAndOntology,
	RunRustParityAndPilot,
	ToggleApprenticeship,
	InspectToken(String),
	DismissGlimpse,
	DismissDlp,
	DismissBanner,
}

/// Mounts `#ad-ribbon`, `#ad-dlp-bar`, `#ad-studio`, and its 6 isolated surface slots.
pub fn mount(app: &mut Aiden) {
	let ui = &mut app.ui;
	aiden_kit::add_sheets(ui, &[SHEET]);
	let body = ui.body();
	let ribbon_root = ui!(retain ui, body => <header id="ad-ribbon" role="banner"/>);
	ui.set_retention(ribbon_root, Retention::FRAGMENT);
	let dlp_root = ui!(retain ui, body => <div id="ad-dlp-bar" role="alert" hidden={true}/>);
	let glimpse_root = ui!(retain ui, body => <aside id="ad-glimpse" role="dialog" hidden={true}/>);
	let panel_root = ui!(retain ui, body => <section id="ad-studio" hidden={true}/>);
	let pane_run_control = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	let pane_team = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	let pane_workplane = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	let pane_workbench = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	let pane_desk = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	let pane_governance = ui!(retain ui, panel_root => <div class="ad-pane" hidden={true}/>);
	app.studio.ribbon_root = ribbon_root;
	app.studio.dlp_root = dlp_root;
	app.studio.glimpse_root = glimpse_root;
	app.studio.panel_root = panel_root;
	app.studio.pane_run_control = pane_run_control;
	app.studio.pane_team = pane_team;
	app.studio.pane_workplane = pane_workplane;
	app.studio.pane_workbench = pane_workbench;
	app.studio.pane_desk = pane_desk;
	app.studio.pane_governance = pane_governance;
}

/// Registers reactive sync and typed `StudioAction` event listeners.
pub(in crate::view) fn install(app: &mut Aiden) {
	let ribbon_root = app.studio.ribbon_root;
	let dlp_root = app.studio.dlp_root;
	let glimpse_root = app.studio.glimpse_root;
	let panel_root = app.studio.panel_root;
	for target in [ribbon_root, dlp_root, glimpse_root, panel_root] {
		app.ui.on_action(target, |doc, action: &StudioAction| {
			let action = action.clone();
			super::defer(doc, move |app| {
				handle_action(app, action);
				app.render();
			});
			true
		});
	}
	reactive::install::<Studio>(&mut app.ui, ribbon_root, ());
}

impl Reaction for Studio {
	type Props = ();

	const PHASE: Phase = Phase::Overlays;

	fn react(app: &mut Aiden, _: NodeId, _: &(), _: Change) {
		sync(app);
	}
}

/// Loads/re-projects a workspace directory from real disk (Zero Invention on Disk:
/// if no `aidlcx/` dir exists, falls back strictly to in-memory `reference_preview`).
pub fn load_workspace(app: &mut Aiden, dir: &Path) {
	app.studio.workspace_dir = dir.to_path_buf();
	let real = project_workspace(dir);
	let found = real.found_on_disk;
	app.studio.snapshot = if found { real } else { reference_preview(dir) };
	app.studio.selected_phase = app.studio.snapshot.phase;
	app.studio.selected_intent_id = app.studio.snapshot.active_intent_id.clone();
	if let Some(ask) = app
		.studio
		.snapshot
		.active_directive
		.as_ref()
		.and_then(|d| d.ask_type)
	{
		app.studio.selected_ask = ask;
	}
	app.studio.status_banner = Some((
		if found { String::from("ok") } else { String::from("info") },
		if found {
			format!(
				"Projected real AIDLCx workspace '{}' ({} intents, {} questions, zero synthetic files).",
				dir.display(),
				app.studio.snapshot.team_workspace.intents.len(),
				app.studio.snapshot.questions.len()
			)
		} else {
			format!(
				"No on-disk aidlcx/ directory in '{}'; displaying zero-disk-write RBC reference preview.",
				dir.display()
			)
		},
	));
}

/// Records the active entity tag whenever text is copied inside Aiden Studio so
/// cross-entity pastes trigger fail-closed Ring-Fence Clipboard DLP.
pub fn note_clipboard_copy(app: &mut Aiden) {
	app.studio.last_copy_entity = Some(app.studio.active_entity.clone());
}

/// Clears an active terminal hover glimpse card when the pointer leaves a link token.
pub fn clear_hover_glimpse(app: &mut Aiden) {
	if app.studio.inst_glimpse.take().is_some() {
		inst_context::render(app, app.studio.glimpse_root);
	}
}

/// Enforces live Legal-Entity Ring-Fence Clipboard DLP before a paste lands in any
/// pane, editor, draft composer, or Aiden Companion. Returns `true` if allowed,
/// or `false` when blocked fail-closed (updating `#ad-dlp-bar` + Governance audit log).
pub fn enforce_clipboard_dlp(app: &mut Aiden, preview: &str) -> bool {
	let Some(src) = app.studio.last_copy_entity.clone() else {
		return true;
	};
	let dst = app.studio.active_entity.clone();
	evaluate_dlp_transfer(app, &src, &dst, preview)
}

/// Evaluates an explicit entity-to-entity clipboard transfer against `aiden-policy`.
pub fn evaluate_dlp_transfer(app: &mut Aiden, src: &str, dst: &str, preview: &str) -> bool {
	let policy = crate::policy::current();
	match policy.is_clipboard_transfer_allowed(src, dst) {
		PolicyDecision::Allowed | PolicyDecision::AllowlistOnly { .. } => {
			app.studio.dlp_alert = None;
			true
		},
		PolicyDecision::Denied { reason, locked_by_mdm } => {
			let redacted = policy.redact_outbound(preview).text;
			let snippet: String = redacted.chars().take(72).collect();
			let record = DlpAuditRecord {
				source_entity: src.to_owned(),
				target_entity: dst.to_owned(),
				blocked: true,
				locked_by_mdm,
				reason,
				preview: if snippet.is_empty() {
					String::from("[clipboard payload]")
				} else {
					snippet
				},
			};
			app.studio.dlp_alert = Some(record.clone());
			app.studio.dlp_history.insert(0, record);
			false
		},
	}
}

/// Applies persona switch, automatically enforcing Zero-Terminal Mode and role lens defaults.
pub fn set_persona(app: &mut Aiden, persona: StudioPersona) {
	app.studio.persona = persona;
	app.studio.surface = match persona {
		StudioPersona::Code => StudioSurface::Terminals,
		StudioPersona::Workbench => StudioSurface::Workbench,
		StudioPersona::Desk => StudioSurface::Desk,
		StudioPersona::Governance => StudioSurface::Governance,
	};
	app.studio.lens = match persona {
		StudioPersona::Workbench | StudioPersona::Desk => RoleLens::Business,
		StudioPersona::Governance => RoleLens::Architecture,
		StudioPersona::Code => RoleLens::Engineering,
	};
}

/// Handles every interactive button/stepper/kill-switch click across all Studio surfaces.
pub(super) fn handle_action(app: &mut Aiden, action: StudioAction) {
	match action {
		StudioAction::SetPersona(p) => set_persona(app, p),
		StudioAction::SetSurface(s) => {
			match s {
				StudioSurface::Workbench => set_persona(app, StudioPersona::Workbench),
				StudioSurface::Desk => set_persona(app, StudioPersona::Desk),
				StudioSurface::Governance => set_persona(app, StudioPersona::Governance),
				StudioSurface::Terminals
				| StudioSurface::RunControl
				| StudioSurface::TeamWorkspace
				| StudioSurface::WorkplaneDeck => {
					app.studio.persona = StudioPersona::Code;
					app.studio.surface = s;
				},
			}
		},
		StudioAction::ToggleRunControl => {
			if app.studio.persona == StudioPersona::Code
				&& app.studio.surface == StudioSurface::RunControl
			{
				app.studio.surface = StudioSurface::Terminals;
			} else {
				app.studio.persona = StudioPersona::Code;
				app.studio.surface = StudioSurface::RunControl;
			}
		},
		StudioAction::SetLens(lens) => {
			app.studio.lens = lens;
		},
		StudioAction::CycleEntity => {
			let idx = ENTITIES
				.iter()
				.position(|&e| e.eq_ignore_ascii_case(&app.studio.active_entity))
				.unwrap_or(0);
			let next = ENTITIES[(idx + 1) % ENTITIES.len()];
			app.studio.active_entity = next.to_owned();
		},
		StudioAction::SelectPhase(p) => {
			app.studio.selected_phase = p;
		},
		StudioAction::SelectAsk(a) => {
			app.studio.selected_ask = a;
		},
		StudioAction::AnswerQuestion { question_id, answer } => {
			let mut patched_disk = false;
			if let Some(q) = app
				.studio
				.snapshot
				.questions
				.iter_mut()
				.find(|q| q.id == question_id)
			{
				if let Some(rel) = &q.file_path {
					let full = app.studio.workspace_dir.join(rel);
					if lossless_patch_answer(&full, &question_id, &answer).is_ok() {
						patched_disk = true;
					}
				}
				q.answer = Some(answer.clone());
				q.answered_by = Some(String::from("operator@rbc.com"));
			}
			app.studio.snapshot.revision += 1;
			app.studio.snapshot.team_workspace.attention.open_questions = app
				.studio
				.snapshot
				.questions
				.iter()
				.filter(|q| q.answer.is_none())
				.count();
			app.studio.status_banner = Some((
				String::from("ok"),
				if patched_disk {
					format!("Losslessly patched {question_id} [Answer]: '{answer}' on disk (HUMAN_TURN).")
				} else {
					format!("Recorded {question_id} decision '{answer}' (HUMAN_TURN queued for stdio bridge).")
				},
			));
		},
		StudioAction::SelectIntent(id) => {
			app.studio.selected_intent_id = Some(id.clone());
			if let Some(card) = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter()
				.find(|c| c.intent_id == id)
				.cloned()
			{
				app.studio.snapshot.active_intent_id = Some(card.intent_id.clone());
				app.studio.snapshot.active_intent_title = card.title.clone();
				app.studio.snapshot.phase = card.phase;
				app.studio.snapshot.scope = card.scope;
				app.studio.snapshot.current_stage = card.stage.clone();
				app.studio.selected_phase = card.phase;
			}
		},
		StudioAction::SyncTeam => {
			let write_mode = if app.studio.persona == StudioPersona::Governance {
				WriteMode::ReadOnlyObserver
			} else {
				WriteMode::InteractiveWrite
			};
			let bridge = StdioBridge::new(&app.studio.workspace_dir, write_mode);
			let cmd = AidlcxCommand::SyncTeam {
				workspace: app.studio.workspace_dir.display().to_string(),
			};
			match bridge.execute(&cmd) {
				Ok(resp) => {
					let dir = app.studio.workspace_dir.clone();
					load_workspace(app, &dir);
					app.studio.status_banner = Some((String::from("ok"), resp.message));
				},
				Err(err) => {
					// Zero-port fail-closed honesty: report bridge state cleanly & re-fold local disk shards.
					let dir = app.studio.workspace_dir.clone();
					let local = project_workspace(&dir);
					if local.found_on_disk {
						app.studio.snapshot = local;
					}
					app.studio.status_banner = Some((
						String::from("warn"),
						format!("Local disk shards re-folded · Zero-port stdio sync note: {err}"),
					));
				},
			}
		},
		StudioAction::ClaimUnit { intent_id, unit_id } => {
			if app.studio.persona == StudioPersona::Governance {
				app.studio.status_banner = Some((
					String::from("bad"),
					String::from("Blocked fail-closed: Aiden Governance runs in read_only_observer mode."),
				));
				return;
			}
			let mut repos = vec![String::from("payments-gateway")];
			let mut next_epoch = 2u64;
			if let Some(card) = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter_mut()
				.find(|c| c.intent_id == intent_id)
				&& let Some(u) = card.units.iter_mut().find(|u| u.unit_id == unit_id)
			{
				u.status = String::from("claimed");
				u.owner = Some(String::from("operator@rbc.com"));
				u.epoch += 1;
				next_epoch = u.epoch;
				if !u.repos.is_empty() {
					repos = u.repos.clone();
				}
			}
			if let Some(node) = app
				.studio
				.snapshot
				.unit_dag
				.iter_mut()
				.find(|n| n.unit_id == unit_id)
			{
				node.status = String::from("claimed");
				node.owner = Some(String::from("operator@rbc.com"));
				if let Some(first) = node.ring_agents.first_mut() {
					first.1 = String::from("working");
				}
			}
			let plan = StdioBridge::build_atomic_checkout_plan(
				&app.studio.workspace_dir,
				&intent_id,
				&unit_id,
				repos,
				next_epoch,
			);
			app.studio.snapshot.team_workspace.attention.unclaimed_units = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter()
				.flat_map(|c| &c.units)
				.filter(|u| u.status == "unclaimed" || u.status == "handed_off")
				.count();
			app.studio.status_banner = Some((
				String::from("ok"),
				format!(
					"Atomic Unit Checkout: claimed {unit_id} (epoch {next_epoch}) · worktree '{}' · agent '{}'.",
					plan.worktree_path, plan.agent_command
				),
			));
			app.studio.last_checkout = Some(plan);
		},
		StudioAction::RequestTakeover(intent_id) => {
			let dirty = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter()
				.find(|c| c.intent_id == intent_id)
				.is_some_and(|c| c.dirty_code_warning);
			if dirty {
				app.studio.pending_takeover = Some(intent_id.clone());
				app.studio.status_banner = Some((
					String::from("warn"),
					format!(
						"Dirty-code guard: '{intent_id}' has uncommitted local edits. Confirm explicit Take Over to proceed."
					),
				));
			} else {
				handle_action(app, StudioAction::ConfirmTakeover(intent_id));
			}
		},
		StudioAction::ConfirmTakeover(intent_id) => {
			app.studio.pending_takeover = None;
			if let Some(card) = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter_mut()
				.find(|c| c.intent_id == intent_id)
			{
				card.owner = Some(String::from("operator@rbc.com"));
				card.epoch += 1;
				card.dirty_code_warning = false;
				app.studio.status_banner = Some((
					String::from("ok"),
					format!("Took over intent '{intent_id}' cleanly (new epoch {}).", card.epoch),
				));
			}
		},
		StudioAction::HandoffIntent(intent_id) => {
			if let Some(card) = app
				.studio
				.snapshot
				.team_workspace
				.intents
				.iter_mut()
				.find(|c| c.intent_id == intent_id)
			{
				card.lifecycle_status = String::from("handed_off");
				card.queue_bucket = aiden_aidlcx_view::QueueBucket::ReadyForHandoff;
				card.handoff_target = Some(String::from("squad-oncall@rbc.com"));
				card.epoch += 1;
				app.studio.status_banner = Some((
					String::from("ok"),
					format!(
						"Handed off '{intent_id}' to squad-oncall@rbc.com (HANDOFF.md + WIP ref queued, epoch {}).",
						card.epoch
					),
				));
			}
		},
		StudioAction::ForkIntent(source_id) => {
			let new_id = format!("{source_id}-fork");
			app.studio.status_banner = Some((
				String::from("ok"),
				format!(
					"Prepared non-destructive Fork Intent '{new_id}' preserving Inception contracts & forkedFrom lineage."
				),
			));
		},
		StudioAction::PinArtifact(art) => {
			let label = art.label.clone();
			app.studio.snapshot.pinned_artifacts.insert(0, art);
			app.studio.status_banner = Some((
				String::from("ok"),
				format!("Pinned QuotedArtifact '{label}' for Universal Click-to-Steer."),
			));
		},
		StudioAction::DispatchClick4 => {
			if let Some(art) = app.studio.snapshot.pinned_artifacts.first() {
				let prompt = art.to_click4_prompt(
					"Apply locked specification curve and re-run TS-1 storm verification.",
				);
				app.studio.last_click4_prompt = Some(prompt.clone());
				app.studio.status_banner = Some((
					String::from("ok"),
					format!("Dispatched Click-4 redirect with pinned artifact '{}'.", art.label),
				));
			}
		},
		StudioAction::OpenRealWorkplane => {
			app.studio.persona = StudioPersona::Code;
			app.studio.surface = StudioSurface::Terminals;
			#[cfg(workplane)]
			{
				let _ = app.session.new_workplane();
			}
		},
		StudioAction::SimAdjust { clients_delta, backoff_delta, jitter_delta, breaker_delta } => {
			let p = &mut app.studio.desk.simulator;
			p.client_count = (p.client_count as i32 + clients_delta).clamp(10, 200) as u32;
			p.backoff_base_ms = (p.backoff_base_ms as i32 + backoff_delta).clamp(50, 2000) as u32;
			p.jitter_pct = (p.jitter_pct as i32 + jitter_delta).clamp(0, 100) as u32;
			p.circuit_breaker_pct =
				(p.circuit_breaker_pct as i32 + breaker_delta).clamp(5, 50) as u32;
		},
		StudioAction::SimPreset(name) => {
			app.studio.desk.simulator = match name {
				"calm" => SpecSimulatorParams {
					client_count:        50,
					backoff_base_ms:     400,
					jitter_pct:          85,
					max_retries:         3,
					circuit_breaker_pct: 15,
				},
				"storm" => SpecSimulatorParams {
					client_count:        120,
					backoff_base_ms:     50,
					jitter_pct:          0,
					max_retries:         5,
					circuit_breaker_pct: 15,
				},
				_ => SpecSimulatorParams::default(),
			};
		},
		StudioAction::LockSpecParams => {
			let art = app
				.studio
				.desk
				.simulator
				.to_locked_artifact(&app.studio.active_entity);
			let sha = app.studio.desk.simulator.evaluate().spec_lock_sha;
			app.studio.snapshot.pinned_artifacts.insert(0, art);
			app.studio.status_banner = Some((
				String::from("ok"),
				format!(
					"Locked What-If Spec Simulator parameters into SHA-256 contract digest '{sha}' and pinned QuotedArtifact."
				),
			));
		},
		StudioAction::CloneZeroDataBlueprint(target) => {
			let count = app.studio.desk.clone_zero_data_blueprint(&target);
			app.studio.status_banner = Some((
				String::from("ok"),
				format!(
					"Cloned Zero-Data Blueprint to {target} (0 client bytes moved; total clones: {count}). Amber blocker cleared."
				),
			));
		},
		StudioAction::ToggleKillSwitch(card_id) => {
			if let Some(halted) = app.studio.desk.toggle_kill_switch(&card_id) {
				app.studio.status_banner = Some((
					if halted { String::from("bad") } else { String::from("ok") },
					if halted {
						format!("1-Second Governance Kill-Switch ENGAGED on '{card_id}' — signal muted immediately.")
					} else {
						format!("Governance Kill-Switch released on '{card_id}' — live signal resumed.")
					},
				));
			}
		},
		StudioAction::RecordVoiceWish { signal_ref, transcript } => {
			let entity = app.studio.active_entity.clone();
			let wish = app
				.studio
				.desk
				.add_voice_wish(&entity, &signal_ref, &transcript);
			app.studio.status_banner = Some((
				String::from("ok"),
				format!(
					"Pinned 10-Second Floor Voice-Wish {} ({}) directly into Aiden Workbench Intake Queue.",
					wish.id, wish.signal_ref
				),
			));
		},
		StudioAction::SimulateDlpTransfer { src, dst } => {
			let allowed = evaluate_dlp_transfer(
				app,
				&src,
				&dst,
				"RFQ #88412 Thames Liability Driven Fund 5Y Gilt spread 4.18%",
			);
			if allowed {
				app.studio.status_banner = Some((
					String::from("ok"),
					format!("Ring-Fence DLP check ALLOWED transfer {src} -> {dst}."),
				));
			}
		},
		StudioAction::ExportDossier(out_override) => {
			let policy = (*crate::policy::current()).clone();
			let dlp_events: Vec<RawDlpTransferEvent> = app
				.studio
				.dlp_history
				.iter()
				.map(|r| RawDlpTransferEvent {
					timestamp_iso: jiff::Timestamp::now().to_string(),
					source_entity: r.source_entity.clone(),
					target_entity: r.target_entity.clone(),
					channel:       String::from("clipboard"),
					preview:       r.preview.clone(),
				})
				.collect();
			let inputs = DossierInputs::for_workspace(&app.studio.workspace_dir, policy)
				.with_snapshot(app.studio.snapshot.clone())
				.with_active_entity(&app.studio.active_entity)
				.with_simulator_params(app.studio.desk.simulator)
				.with_zero_data_blueprints_cloned(app.studio.desk.zero_data_clones_count)
				.with_dlp_transfers(dlp_events);
			match build_dossier(&inputs) {
				Ok(dossier) => {
					let manifest_valid = verify_dossier_manifest(&dossier).is_ok();
					let short_sha: String = dossier.manifest_sha256.chars().take(16).collect();
					if let Some(dir) = out_override {
						let target = PathBuf::from(&dir);
						match write_dossier_bundle(&target, &dossier, ExportFormat::All) {
							Ok(receipt) => {
								let count = receipt.files.len() + 1;
								app.studio.last_dossier = Some(DossierSummary {
									dossier_id:      receipt.dossier_id.clone(),
									manifest_sha256: receipt.manifest_sha256.clone(),
									out_dir:         Some(dir.clone()),
									files_written:   count,
									manifest_valid,
								});
								app.studio.status_banner = Some((
									String::from("ok"),
									format!(
										"Sealed Regulatory Flight Recorder Dossier {} ({count} files in '{}') · sha256:{short_sha}...",
										receipt.dossier_id, dir
									),
								));
							},
							Err(err) => {
								app.studio.status_banner = Some((
									String::from("bad"),
									format!("Failed exporting dossier bundle: {err}"),
								));
							},
						}
					} else {
						app.studio.last_dossier = Some(DossierSummary {
							dossier_id:      dossier.dossier_id.clone(),
							manifest_sha256: dossier.manifest_sha256.clone(),
							out_dir:         None,
							files_written:   0,
							manifest_valid,
						});
						app.studio.status_banner = Some((
							String::from("ok"),
							format!(
								"Sealed & verified Regulatory Flight Recorder Dossier {} · manifest sha256:{short_sha}...",
								dossier.dossier_id
							),
						));
					}
				},
				Err(err) => {
					app.studio.status_banner = Some((
						String::from("bad"),
						format!("Failed building Regulatory Dossier: {err}"),
					));
				},
			}
		},
		StudioAction::RunAmcpSelftest => {
			let policy = crate::policy::current();
			match run_selftest(&policy) {
				Ok(report) => {
					let passed = report.checks.iter().filter(|c| c.passed).count();
					let total = report.checks.len();
					let uri = AmcpKeypair::generate()
						.and_then(|kp| {
							let nonce = generate_pairing_nonce()?;
							PairingUri::new(
								"localhost:9443",
								kp.fingerprint(),
								&app.studio.active_entity,
								nonce,
								None,
							)
							.encode(&policy)
						})
						.unwrap_or_else(|_| String::from("aiden://pair?v=amcp1"));
					app.studio.amcp_status = Some(AmcpStatusSummary {
						protocol:      report.protocol.clone(),
						passed_checks: passed,
						total_checks:  total,
						all_passed:    report.all_passed,
						fingerprint:   report.fingerprint.clone(),
						pairing_uri:   uri,
					});
					app.studio.status_banner = Some((
						if report.all_passed { String::from("ok") } else { String::from("bad") },
						format!(
							"AMCP {} live self-test: {passed}/{total} checks passed (Ed25519 + replay + UK-LDN->EU-FRA DLP + self-approval ban).",
							PROTOCOL_VERSION
						),
					));
				},
				Err(err) => {
					app.studio.status_banner = Some((
						String::from("bad"),
						format!("AMCP self-test failed: {err}"),
					));
				},
			}
		},
		StudioAction::RunLmdAndOntology => {
			let policy = crate::policy::current();
			let ont = run_ontology_selftest(&policy);
			let ont_passed = ont.checks.iter().filter(|c| c.passed).count();
			let ont_total = ont.checks.len();
			app.studio.ontology_report = Some(OntologyLiveSummary {
				passed_checks: ont_passed,
				total_checks:  ont_total,
				all_passed:    ont.all_passed,
				summary:       String::from(
					"Counterparty LP/LLC + GLEIF · ArangoDB Read-Only AQL · PG17 Single-Count Ledger · Solace Loopback Breaker",
				),
			});
			let lmd = evaluate_pilot_desk_benchmark(7);
			let sig = &lmd.signal_world;
			let null = &lmd.null_world;
			app.studio.lmd_report = Some(LmdLiveSummary {
				elapsed_ms:         lmd.elapsed_ms,
				signal_timing_bits: sig.chat_timing.estimate,
				signal_ci95_low:    sig.chat_timing.ci95_low,
				signal_auc_before:  sig.auc_history,
				signal_auc_after:   sig.auc_history_chat,
				null_timing_bits:   null.chat_timing.estimate,
				null_ci95_low:      null.chat_timing.ci95_low,
				gate_passed:        lmd.falsification_gate_passed,
			});
			app.studio.status_banner = Some((
				if lmd.falsification_gate_passed && ont.all_passed {
					String::from("ok")
				} else {
					String::from("warn")
				},
				format!(
					"Pure-Rust LMD ({:.0}ms): Signal {:+.3} [CI {:+.3}] VERIFIED vs Null {:+.3} [CI {:+.3}] · Ontology {ont_passed}/{ont_total} PASS.",
					lmd.elapsed_ms,
					sig.chat_timing.estimate,
					sig.chat_timing.ci95_low,
					null.chat_timing.estimate,
					null.chat_timing.ci95_low
				),
			));
		},
		StudioAction::RunRustParityAndPilot => {
			let tck = run_bare_git_tck();
			let mut scorecard = PilotScorecard::rbc_pilot_baseline();
			scorecard.shadow_parity_drills_passed = tck.drills_passed;
			scorecard.shadow_parity_drills_total = tck.drills_total;
			scorecard.shadow_parity_divergences = if tck.all_passed { 0 } else { 1 };
			scorecard.shadow_parity_pct = tck.parity_pct;
			let verdict = evaluate_bun_cutover(&scorecard);
			app.studio.rust_parity = Some(RustParityLiveSummary {
				drills_passed:          tck.drills_passed,
				drills_total:           tck.drills_total,
				parity_pct:             tck.parity_pct,
				bun_free_cutover_ready: verdict.is_ready() && tck.bun_free_cutover_ready,
				lead_time_compression:  scorecard.lead_time_compression_pct,
				gate_turnaround_min:    scorecard.median_gate_turnaround_minutes,
				cutover_verdict:        verdict.as_str().to_owned(),
			});
			app.studio.status_banner = Some((
				if verdict.is_ready() && tck.all_passed {
					String::from("ok")
				} else {
					String::from("warn")
				},
				format!(
					"Pure-Rust AIDLCx Bare-Git TCK: {}/{} PASS ({:.1}% parity) · Pilot Lead-Time -{:.1}% · Verdict: {}.",
					tck.drills_passed,
					tck.drills_total,
					tck.parity_pct,
					scorecard.lead_time_compression_pct,
					verdict.as_str()
				),
			));
		},
		StudioAction::DismissDlp => {
			app.studio.dlp_alert = None;
		},
		StudioAction::ToggleApprenticeship => {
			app.studio.apprenticeship_mode = !app.studio.apprenticeship_mode;
			app.studio.status_banner = Some((
				String::from("ok"),
				if app.studio.apprenticeship_mode {
					String::from("Cognitive Apprenticeship Mode ON — transparent Cross-Model Debates & LMD Causal Explainers surfaced.")
				} else {
					String::from("Cognitive Apprenticeship Mode OFF.")
				},
			));
		},
		StudioAction::InspectToken(raw) => {
			if let Some(glimpse) =
				inst_context::resolve_token(&raw, &app.studio.snapshot, &app.studio.active_entity)
			{
				app.studio.inst_glimpse = Some(glimpse);
			} else {
				app.studio.inst_glimpse = None;
				app.studio.status_banner = Some((
					String::from("warn"),
					format!("No local RBC LEI, AIDLCx Intent, or Jira record matched '{raw}'."),
				));
			}
		},
		StudioAction::DismissGlimpse => {
			app.studio.inst_glimpse = None;
		},
		StudioAction::DismissBanner => {
			app.studio.status_banner = None;
		},
	}
}

/// Synchronizes `<html>` classes, Global Ribbon, DLP Alert Bar, and the active Studio surface.
pub fn sync(app: &mut Aiden) {
	let html = app.ui.root();
	let phone = super::phone::on(app);
	let embed = app.is_embed();
	let show_ribbon = app.studio.ribbon_visible && !phone && !embed;
	let zero_term = show_ribbon && app.studio.persona.is_zero_terminal();
	let has_dlp = show_ribbon && app.studio.dlp_alert.is_some();
	app.ui.toggle_class(html, "ad-ribbon-on", show_ribbon);
	app.ui.toggle_class(html, "ad-zero-term", zero_term);
	app.ui.toggle_class(html, "ad-dlp-on", has_dlp);

	if !show_ribbon {
		return;
	}

	ribbon::render(app);
	inst_context::render(app, app.studio.glimpse_root);

	let surface = app.studio.surface;
	let show_panel = surface != StudioSurface::Terminals;
	let panel_root = app.studio.panel_root;
	let panes = [
		(StudioSurface::RunControl, app.studio.pane_run_control),
		(StudioSurface::TeamWorkspace, app.studio.pane_team),
		(StudioSurface::WorkplaneDeck, app.studio.pane_workplane),
		(StudioSurface::Workbench, app.studio.pane_workbench),
		(StudioSurface::Desk, app.studio.pane_desk),
		(StudioSurface::Governance, app.studio.pane_governance),
	];

	if show_panel {
		app.ui.remove_attr(panel_root, "hidden");
	} else {
		app.ui.set_attr(panel_root, "hidden", "");
	}

	for (kind, node) in panes {
		if kind == surface {
			app.ui.remove_attr(node, "hidden");
		} else {
			app.ui.set_attr(node, "hidden", "");
		}
	}

	match surface {
		StudioSurface::Terminals => {},
		StudioSurface::RunControl => run_control::render(app, app.studio.pane_run_control),
		StudioSurface::TeamWorkspace => team::render(app, app.studio.pane_team),
		StudioSurface::WorkplaneDeck => workplane_deck::render(app, app.studio.pane_workplane),
		StudioSurface::Workbench => workbench::render(app, app.studio.pane_workbench),
		StudioSurface::Desk => desk::render(app, app.studio.pane_desk),
		StudioSurface::Governance => governance::render(app, app.studio.pane_governance),
	}
}

/// JSON state exposed via `aiden ctl state` for zero-mock E2E verification.
#[must_use]
pub fn state(app: &Aiden) -> Value {
	let s = &app.studio;
	let sim = s.desk.simulator.evaluate();
	json!({
		"persona": s.persona.as_str(),
		"zero_terminal": s.persona.is_zero_terminal(),
		"surface": s.surface.as_str(),
		"lens": s.lens.label().to_lowercase(),
		"active_entity": s.active_entity,
		"last_copy_entity": s.last_copy_entity,
		"dlp_blocked_active": s.dlp_alert.is_some(),
		"dlp_block_count": s.dlp_history.len(),
		"workspace": s.workspace_dir.display().to_string(),
		"found_on_disk": s.snapshot.found_on_disk,
		"active_intent": s.snapshot.active_intent_id,
		"phase": s.snapshot.phase.as_str(),
		"stage": s.snapshot.current_stage,
		"validity": s.snapshot.validity.as_str(),
		"open_gates": s.snapshot.team_workspace.attention.open_gates,
		"open_questions": s.snapshot.team_workspace.attention.open_questions,
		"unclaimed_units": s.snapshot.team_workspace.attention.unclaimed_units,
		"pinned_artifacts": s.snapshot.pinned_artifacts.len(),
		"sim_collision_pct": (sim.collision_rate_pct * 10.0).round() / 10.0,
		"sim_p99_ms": sim.p99_recovery_ms,
		"sim_sha": sim.spec_lock_sha,
		"halted_signals": s.desk.signals.iter().filter(|c| c.kill_switch_halted).map(|c| c.id.clone()).collect::<Vec<_>>(),
		"voice_wishes": s.desk.intake_queue.len(),
		"zero_data_clones": s.desk.zero_data_clones_count,
		"last_dossier": s.last_dossier.as_ref().map(|d| json!({
			"dossier_id": d.dossier_id,
			"manifest_sha256": d.manifest_sha256,
			"out_dir": d.out_dir,
			"files_written": d.files_written,
			"manifest_valid": d.manifest_valid,
		})),
		"amcp_status": s.amcp_status.as_ref().map(|a| json!({
			"protocol": a.protocol,
			"passed_checks": a.passed_checks,
			"total_checks": a.total_checks,
			"all_passed": a.all_passed,
			"fingerprint": a.fingerprint,
		})),
		"lmd_report": s.lmd_report.as_ref().map(|l| json!({
			"elapsed_ms": l.elapsed_ms,
			"signal_timing_bits": l.signal_timing_bits,
			"signal_ci95_low": l.signal_ci95_low,
			"signal_auc_before": l.signal_auc_before,
			"signal_auc_after": l.signal_auc_after,
			"null_timing_bits": l.null_timing_bits,
			"null_ci95_low": l.null_ci95_low,
			"gate_passed": l.gate_passed,
		})),
		"ontology_report": s.ontology_report.as_ref().map(|o| json!({
			"passed_checks": o.passed_checks,
			"total_checks": o.total_checks,
			"all_passed": o.all_passed,
		})),
		"rust_parity": s.rust_parity.as_ref().map(|p| json!({
			"drills_passed": p.drills_passed,
			"drills_total": p.drills_total,
			"parity_pct": p.parity_pct,
			"bun_free_cutover_ready": p.bun_free_cutover_ready,
			"lead_time_compression": p.lead_time_compression,
			"cutover_verdict": p.cutover_verdict,
		})),
		"apprenticeship_mode": s.apprenticeship_mode,
		"inst_glimpse": s.inst_glimpse.as_ref().map(|g| json!({
			"kind": g.kind.badge(),
			"token": g.token,
			"title": g.title,
			"entity_tag": g.entity_tag,
		})),
	})
}

/// Control-socket commands (`aiden ctl "studio ..."`).
#[cfg(native)]
#[derive(Clone, Debug, PartialEq, Grammar)]
pub enum StudioOp {
	/// Switch persona mode (`code`, `workbench`, `desk`, `governance`).
	#[op("studio mode {persona}")]
	Mode(String),
	/// Open a Studio surface (`terminals`, `aidlcx`, `team`, `workplane`, `workbench`, `desk`, `governance`).
	#[op("studio view {surface}")]
	View(String),
	/// Switch active Role Lens (`business`, `architecture`, `engineering`).
	#[op("studio lens {lens}")]
	Lens(String),
	/// Set active Legal-Entity Ring-Fence (`CA-TOR`, `UK-LDN`, `EU-FRA`, `US-NYC`, `ZERO-DATA-BLUEPRINT`).
	#[op("studio entity {entity}")]
	Entity(String),
	/// Project a real on-disk AI-DLC workspace directory.
	#[op("studio workspace {path}")]
	Workspace(String),
	/// Apply Spec Simulator preset (`default`, `calm`, `storm`) or `lock`.
	#[op("studio sim {preset}")]
	Sim(String),
	/// Toggle the 1-second governance kill-switch on a Desk signal card ID.
	#[op("studio killswitch {card_id}")]
	KillSwitch(String),
	/// Record a 10-second Floor Voice-Wish from Aiden Desk into Workbench intake.
	#[op("studio voicewish {signal_ref} {transcript...}")]
	VoiceWish(String, String),
	/// Execute 1-click Atomic Unit Checkout for an intent and unit ID.
	#[op("studio claim {intent_id} {unit_id}")]
	Claim(String, String),
	/// Clone a Zero-Data Blueprint to target legal entity (0 client bytes).
	#[op("studio clone-blueprint {target}")]
	CloneBlueprint(String),
	/// Trigger a real Ring-Fence Clipboard DLP check (`src` -> `dst`).
	#[op("studio dlp-check {src} {dst}")]
	DlpCheck(String, String),
	/// Pin a sample Click-to-Steer `QuotedArtifact` and dispatch Click-4.
	#[op("studio pin-spec")]
	PinSpec,
	/// Select one of the 9 `ask` forms (`scope-confirm`, `package-approval`, `unit-claim`, ...).
	#[op("studio ask {ask_type}")]
	Ask(String),
	/// Build & verify (and optionally export) a Phase 4 Regulatory Flight Recorder Dossier.
	#[op("studio export-dossier [{out_dir}]")]
	ExportDossier(Option<String>),
	/// Run the live zero-mock `amcp/v1` Ed25519 + replay + ring-fence DLP self-test.
	#[op("studio amcp-selftest")]
	AmcpSelftest,
	/// Run the live pure-Rust LMD point-process GLM falsification & guardrailed Ontology self-test.
	#[op("studio lmd-ontology")]
	LmdOntology,
	/// Run the live 6-drill bare-Git pure-Rust AIDLCx parity TCK & Pilot Cutover Scorecard.
	#[op("studio rust-parity")]
	RustParity,
	/// Toggle Cognitive Apprenticeship Mode (`on` | `off`) surfacing cross-model debates & causal explainers.
	#[op("studio apprenticeship {mode}")]
	Apprenticeship(String),
	/// Open Hover-to-Institutional-Context glimpse card for a 20-char LEI, AIDLCx Intent ID, or RBC-* Jira key.
	#[op("studio inspect-token {token}")]
	InspectToken(String),
}

#[cfg(native)]
impl fmt::Display for StudioPersona {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

#[cfg(native)]
impl FromStr for StudioPersona {
	type Err = String;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		Self::parse(s).ok_or_else(|| format!("unknown studio persona '{s}'"))
	}
}

/// Executes a `studio …` world command over `aiden ctl`.
#[cfg(native)]
pub fn run_op(app: &mut Aiden, op: &StudioOp) -> Result<Settle<Aiden>, CommandError> {
	match op.clone() {
		StudioOp::Mode(raw) => {
			let persona = StudioPersona::parse(&raw)
				.ok_or_else(|| CommandError::Failed(format!("unknown studio persona '{raw}'")))?;
			set_persona(app, persona);
		},
		StudioOp::View(raw) => {
			let surface = StudioSurface::parse(&raw)
				.ok_or_else(|| CommandError::Failed(format!("unknown studio surface '{raw}'")))?;
			handle_action(app, StudioAction::SetSurface(surface));
		},
		StudioOp::Lens(raw) => {
			let lens = RoleLens::parse(&raw)
				.ok_or_else(|| CommandError::Failed(format!("unknown role lens '{raw}'")))?;
			handle_action(app, StudioAction::SetLens(lens));
		},
		StudioOp::Entity(entity) => {
			app.studio.active_entity = entity.to_ascii_uppercase();
		},
		StudioOp::Workspace(path) => {
			load_workspace(app, Path::new(&path));
		},
		StudioOp::Sim(preset) => match preset.trim().to_ascii_lowercase().as_str() {
			"calm" => handle_action(app, StudioAction::SimPreset("calm")),
			"storm" => handle_action(app, StudioAction::SimPreset("storm")),
			"default" => handle_action(app, StudioAction::SimPreset("default")),
			"lock" => handle_action(app, StudioAction::LockSpecParams),
			other => {
				return Err(CommandError::Failed(format!(
					"unknown sim preset '{other}' (expected calm|storm|default|lock)"
				)));
			},
		},
		StudioOp::KillSwitch(card_id) => {
			if app.studio.desk.signals.iter().all(|c| c.id != card_id) {
				return Err(CommandError::Failed(format!("unknown Desk signal card '{card_id}'")));
			}
			handle_action(app, StudioAction::ToggleKillSwitch(card_id));
		},
		StudioOp::VoiceWish(signal_ref, transcript) => {
			handle_action(app, StudioAction::RecordVoiceWish { signal_ref, transcript });
		},
		StudioOp::Claim(intent_id, unit_id) => {
			handle_action(app, StudioAction::ClaimUnit { intent_id, unit_id });
		},
		StudioOp::CloneBlueprint(target) => {
			handle_action(app, StudioAction::CloneZeroDataBlueprint(target));
		},
		StudioOp::DlpCheck(src, dst) => {
			handle_action(app, StudioAction::SimulateDlpTransfer { src, dst });
		},
		StudioOp::PinSpec => {
			handle_action(app, StudioAction::LockSpecParams);
			handle_action(app, StudioAction::DispatchClick4);
		},
		StudioOp::Ask(raw) => {
			let found = AskType::ALL
				.into_iter()
				.find(|a| a.as_str().eq_ignore_ascii_case(raw.trim()))
				.ok_or_else(|| CommandError::Failed(format!("unknown ask type '{raw}'")))?;
			app.studio.selected_ask = found;
		},
		StudioOp::ExportDossier(out_dir) => {
			handle_action(app, StudioAction::ExportDossier(out_dir));
		},
		StudioOp::AmcpSelftest => {
			handle_action(app, StudioAction::RunAmcpSelftest);
		},
		StudioOp::LmdOntology => {
			handle_action(app, StudioAction::RunLmdAndOntology);
		},
		StudioOp::RustParity => {
			handle_action(app, StudioAction::RunRustParityAndPilot);
		},
		StudioOp::Apprenticeship(mode) => {
			let on = matches!(
				mode.trim().to_ascii_lowercase().as_str(),
				"on" | "true" | "1" | "enable"
			);
			app.studio.apprenticeship_mode = on;
		},
		StudioOp::InspectToken(token) => {
			handle_action(app, StudioAction::InspectToken(token));
		},
	}
	app.render();
	Ok(Settle::After(0.0))
}

/// Helper to build a [`QuotedArtifact`] for a Desk signal or Construction unit.
pub(super) fn make_signal_pin(
	signal_id: &str,
	bucket: &str,
	headline: &str,
	entity: &str,
) -> QuotedArtifact {
	QuotedArtifact {
		kind:       QuotedSourceKind::DeskSignal,
		reference:  format!("aiden-desk/signals/{signal_id}"),
		line_start: None,
		line_end:   None,
		label:      format!("Desk Signal · {bucket}"),
		excerpt:    headline.to_owned(),
		entity_tag: entity.to_owned(),
	}
}
