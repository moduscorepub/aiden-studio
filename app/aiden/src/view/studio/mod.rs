//! Aiden Studio: the places of an RBC workstation and the ring-fence around
//! its clipboard.
//!
//! The sidebar's head lists the places ([`places`]), and each is one page on
//! the window's raised panel, as the terminals are: the run
//! ([`run_control`]), the squad's work ([`team`]) and a run's units
//! ([`workplane_deck`]) for engineers, and three without a terminal, the
//! business owner's [`workbench`], the trader's [`desk`] and the read-only
//! [`governance`]. [`page`] is what the pages share, [`fence`] the word on a
//! paste held back, [`inst_context`] the card on an LEI, an intent or a Jira
//! key.

mod desk;
mod fence;
mod governance;
pub mod inst_context;
mod page;
mod places;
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
	QuotedArtifact, QuotedSourceKind, RoleLens, StdioBridge, TeamIntentCard, WriteMode,
	lossless_patch_answer, project_workspace, reference_preview,
};
use aiden_amcp::{AmcpKeypair, PairingUri, generate_pairing_nonce, run_selftest};
use aiden_flight_recorder::{
	DossierInputs, ExportFormat, RawDlpTransferEvent, build_dossier, verify_dossier_manifest,
	write_dossier_bundle,
};
#[cfg(native)]
use aiden_harness::{CommandError, Settle};
use aiden_kit::{MenuHandle, ToastLevel};
use aiden_lmd::evaluate_pilot_desk_benchmark;
use aiden_ontology::run_selftest as run_ontology_selftest;
use aiden_pilot_telemetry::{PilotScorecard, evaluate_bun_cutover};
use aiden_policy::{PersonaMode, PolicyDecision};
use aiden_ui::{Document, NodeId, Sheet, sheet, ui};
#[cfg(native)]
use aiden_window::grammar::Grammar;
use page::Fold;
use serde_json::{Value, json};
use workbench::Dial;

use super::{
	Aiden,
	reactive::{self, Change, Phase, Reaction},
};
use crate::settings::Layout;

pub(in crate::view) const SHEET: Sheet = sheet!("../../../styles/aiden-studio.css");

/// The legal entities a window can work in, as the sidebar's menu lists them.
pub const ENTITIES: [&str; 5] = ["CA-TOR", "UK-LDN", "EU-FRA", "US-NYC", "ZERO-DATA-BLUEPRINT"];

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

	/// True for the 3 Zero-Terminal personas where shell/tab/pane chrome
	/// disappears.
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

/// Active full-canvas Studio surface (in `Code` mode, `Terminals` shows live
/// terminal panes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioSurface {
	/// Live GPU terminal / block stage (Aiden Code default).
	#[default]
	Terminals,
	/// Native `AIDLCx` Run Control (5 phases, 32 stages, 9 ask forms,
	/// Click-to-Steer).
	RunControl,
	/// 4-Bucket Squad Action Queue & 1-Click Atomic Unit Checkout.
	TeamWorkspace,
	/// Spatial AIDLCx Workplane Unit DAG + Orbiting Governance Rings.
	WorkplaneDeck,
	/// Zero-Terminal Aiden Workbench (120fps Spec Simulator + Spider-to-River).
	Workbench,
	/// Zero-Terminal Aiden Desk (Calm LMD Signal Cards + 1s Kill-Switch +
	/// Voice-Wish).
	Desk,
	/// Zero-Terminal Aiden Governance (Read-Only Observer + Second-Reviewer
	/// Gates + DLP Ledger).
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

/// Recorded Legal-Entity Ring-Fence Clipboard DLP decision for the Governance
/// Flight Recorder.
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

/// Recorded summary of the most recently sealed Phase 4 Regulatory Flight
/// Recorder Dossier.
#[derive(Clone, Debug)]
pub struct DossierSummary {
	/// Dossier identifier (`RBC-FR-...`).
	pub dossier_id:      String,
	/// Tamper-evident canonical SHA-256 manifest seal.
	pub manifest_sha256: String,
	/// Output bundle directory (`None` when verified in-memory only).
	pub out_dir:         Option<String>,
	/// Number of exported files (`dossier.json`, `dossier.md`, `dossier.html`,
	/// `MANIFEST.sha256`).
	pub files_written:   usize,
	/// Whether [`verify_dossier_manifest`] passed fail-closed.
	pub manifest_valid:  bool,
}

/// Live `amcp/v1` Mobile Companion Protocol self-test & ephemeral pairing URI
/// status.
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

/// The pages that explain how their result came about.
const COACHED: [StudioSurface; 3] =
	[StudioSurface::RunControl, StudioSurface::Workbench, StudioSurface::Desk];

/// Mounted Aiden Studio state owned by [`Aiden`].
pub struct Studio {
	/// The places at the sidebar's head.
	places_root:            NodeId,
	/// The Settings row at its foot.
	settings_row:           NodeId,
	/// The legal entities, while they are listed.
	entity_menu:            Option<MenuHandle>,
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
	/// The block focused when the window last drew: another taking over leaves a
	/// page over it.
	block:                  Option<u64>,
	/// Active Role Lens (`Business` / `Architecture` / `Engineering`).
	pub lens:               RoleLens,
	/// The phase Run lays its stages out for.
	pub selected_phase:     PhaseId,
	/// The ask Run shows (the active directive's until another is picked).
	pub selected_ask:       AskType,
	/// What the reader chose in that ask.
	pub ask_reply:          Option<&'static str>,
	/// The answered question whose choices show again.
	pub open_question:      Option<String>,
	/// The intent Team has open.
	pub selected_intent_id: Option<String>,
	/// The signal Desk has open.
	pub open_signal:        Option<String>,
	/// Active Legal-Entity Ring-Fence for the current window.
	pub active_entity:      String,
	/// Legal-Entity tag of the last internal clipboard copy (for live Ring-Fence
	/// DLP).
	pub last_copy_entity:   Option<String>,
	/// The paste the ring-fence just held back, until it is dismissed.
	pub dlp_alert:          Option<DlpAuditRecord>,
	/// Cumulative DLP audit log displayed in Governance mode.
	pub dlp_history:        Vec<DlpAuditRecord>,
	/// Dirty-code takeover confirmation target intent slug.
	pub pending_takeover:   Option<String>,
	/// Latest Atomic Unit Checkout plan executed.
	pub last_checkout:      Option<AtomicCheckoutPlan>,
	/// Latest Click-to-Steer formatted prompt dispatched.
	pub last_click4_prompt: Option<String>,
	/// Workspace root currently projected.
	pub workspace_dir:      PathBuf,
	/// Canonical `AIDLCx` snapshot (real on-disk projection or zero-disk-write
	/// reference preview).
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
	/// The lines standing open, each on the page it was opened on.
	folds:                  Vec<(StudioSurface, Fold)>,
	/// The card on the ID under the pointer, gone once it leaves.
	glimpse:                Option<inst_context::Card>,
	/// The card kept open, until it is closed.
	kept:                   Option<inst_context::Card>,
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
		let selected_ask = ask_of(&snapshot);
		let selected_intent_id = snapshot.active_intent_id.clone();
		let desk = DeskState::default();

		Self {
			places_root: NodeId::default(),
			settings_row: NodeId::default(),
			entity_menu: None,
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
			block: None,
			lens,
			selected_phase,
			selected_ask,
			ask_reply: None,
			open_question: None,
			selected_intent_id,
			open_signal: None,
			active_entity: policy.ring_fence.default_entity.clone(),
			last_copy_entity: None,
			dlp_alert: None,
			dlp_history: Vec::new(),
			pending_takeover: None,
			last_checkout: None,
			last_click4_prompt: None,
			workspace_dir: cwd,
			snapshot,
			desk,
			last_dossier: None,
			amcp_status: None,
			lmd_report: None,
			ontology_report: None,
			rust_parity: None,
			folds: Vec::new(),
			glimpse: None,
			kept: None,
		}
	}
}

impl Studio {
	/// The card of the work this window follows.
	fn active_card(&self) -> Option<&TeamIntentCard> {
		card_of(&self.snapshot)
	}

	/// Whether `fold` stands open on the page that shows.
	fn opened(&self, fold: Fold) -> bool {
		self.folds.contains(&(self.surface, fold))
	}

	/// Whether every page that explains its result has that line open.
	fn coached(&self) -> bool {
		COACHED
			.iter()
			.all(|&page| self.folds.contains(&(page, Fold::Coach)))
	}

	/// The card that shows, and whether it is the one kept open, which the one
	/// on the ID under the pointer stands in for. Each shows only on the place
	/// it was opened on.
	fn card(&self) -> Option<(&inst_context::Card, bool)> {
		let here = |card: &&inst_context::Card| card.on == self.surface;
		let glimpse = self.glimpse.as_ref().filter(here);
		glimpse
			.map(|card| (card, false))
			.or_else(|| self.kept.as_ref().filter(here).map(|card| (card, true)))
	}

	/// Whether the run asks the reader something.
	fn run_waits(&self) -> bool {
		(self.snapshot.active_directive.is_some() && self.ask_reply.is_none())
			|| self.snapshot.questions.iter().any(|q| q.answer.is_none())
	}

	/// Signals that alert and nobody halted.
	fn live_alerts(&self) -> usize {
		self
			.desk
			.signals
			.iter()
			.filter(|c| c.severity == "alert" && !c.kill_switch_halted)
			.count()
	}

	/// Gates that still need their second signature.
	fn unsigned_gates(&self) -> usize {
		self
			.snapshot
			.team_workspace
			.intents
			.iter()
			.flat_map(|c| &c.gates)
			.filter(|g| g.status != "approved")
			.count()
	}

	/// Whether the page that shows marks something in gold itself. A window
	/// marks one thing, so the sidebar then leaves the run's dot plain.
	fn page_waits(&self) -> bool {
		match self.surface {
			StudioSurface::Terminals | StudioSurface::TeamWorkspace | StudioSurface::WorkplaneDeck => {
				false
			},
			StudioSurface::RunControl => run_control::waits(self),
			StudioSurface::Workbench => workbench::waits(self),
			StudioSurface::Desk => desk::waits(self),
			StudioSurface::Governance => self.unsigned_gates() > 0,
		}
	}
}

/// The ask `snapshot`'s run waits on; the approval of its package when it says
/// none.
fn ask_of(snapshot: &CanonicalAidlcxSnapshot) -> AskType {
	snapshot
		.active_directive
		.as_ref()
		.and_then(|d| d.ask_type)
		.unwrap_or(AskType::PackageApproval)
}

/// The card of the work `snapshot` follows.
fn card_of(snapshot: &CanonicalAidlcxSnapshot) -> Option<&TeamIntentCard> {
	let id = snapshot.active_intent_id.as_ref()?;
	snapshot
		.team_workspace
		.intents
		.iter()
		.find(|c| c.intent_id == *id)
}

/// What a press in the sidebar or on a page does.
#[derive(Clone, Debug)]
enum StudioAction {
	SetSurface(StudioSurface),
	SetLens(RoleLens),
	SetEntity(&'static str),
	SelectPhase(PhaseId),
	SelectAsk(AskType),
	/// Choosing an option of the ask that no engine command carries.
	Reply(&'static str),
	OpenQuestion(String),
	/// Opens or closes a line of the page that shows.
	Fold(Fold),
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
	CancelTakeover,
	HandoffIntent(String),
	ForkIntent(String),
	PinArtifact(QuotedArtifact),
	DispatchClick4,
	OpenRealWorkplane,
	SetDial(Dial, u32),
	StepDial(Dial, i32),
	SimPreset(&'static str),
	LockSpecParams,
	CloneZeroDataBlueprint(String),
	OpenSignal(String),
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
	DismissGlimpse,
	DismissDlp,
}

/// Mounts the sidebar's places, the ring-fence's bar and the panel with a slot
/// for each page.
pub fn mount(app: &mut Aiden) {
	aiden_kit::add_sheets(&mut app.ui, &[SHEET]);
	(app.studio.places_root, app.studio.settings_row) = places::mount(app);
	let ui = &mut app.ui;
	let body = ui.body();
	let dlp_root = ui!(retain ui, body => <div id="ad-dlp-bar" role="alert" hidden={true}/>);
	let glimpse_root = ui!(retain ui, body => <aside id="ad-glimpse" role="dialog" hidden={true}/>);
	let panel_root = ui!(retain ui, body => <section id="ad-studio" hidden={true}/>);
	let pane_run_control = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
	let pane_team = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
	let pane_workplane = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
	let pane_workbench = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
	let pane_desk = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
	let pane_governance = ui!(retain ui, panel_root => <div class="pg" hidden={true}/>);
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

/// Runs `action` once the event at hand is done, then draws what it changed.
fn dispatch(doc: &mut Document, action: StudioAction) {
	super::defer(doc, move |app| {
		handle_action(app, action);
		app.render();
	});
}

/// Registers reactive sync and typed `StudioAction` event listeners.
pub(in crate::view) fn install(app: &mut Aiden) {
	let s = &app.studio;
	let places_root = s.places_root;
	for target in [places_root, s.dlp_root, s.glimpse_root, s.panel_root] {
		app.ui.on_action(target, |doc, action: &StudioAction| {
			dispatch(doc, action.clone());
			true
		});
	}
	reactive::install::<Studio>(&mut app.ui, places_root, ());
}

impl Reaction for Studio {
	type Props = ();

	const PHASE: Phase = Phase::Overlays;

	fn react(app: &mut Aiden, _: NodeId, _: &(), _: Change) {
		sync(app);
	}
}

/// Loads/re-projects a workspace directory from real disk (Zero Invention on
/// Disk: if no `aidlcx/` dir exists, falls back strictly to in-memory
/// `reference_preview`).
pub fn load_workspace(app: &mut Aiden, dir: &Path) {
	app.studio.workspace_dir = dir.to_path_buf();
	let real = project_workspace(dir);
	let found = real.found_on_disk;
	app.studio.snapshot = if found { real } else { reference_preview(dir) };
	app.studio.selected_phase = app.studio.snapshot.phase;
	app.studio.selected_intent_id = app.studio.snapshot.active_intent_id.clone();
	app.studio.selected_ask = ask_of(&app.studio.snapshot);
	app.studio.ask_reply = None;
	let (text, sub) = if found {
		(
			format!("Reading {}", dir.display()),
			page::count(app.studio.snapshot.team_workspace.intents.len(), "intent", "intents"),
		)
	} else {
		(
			format!("No run in {}", dir.display()),
			String::from("Showing the reference preview. Nothing is written to disk."),
		)
	};
	say(app, ToastLevel::Info, &text, &sub);
}

/// Says what a press did where the page itself can't show it.
fn say(app: &mut Aiden, level: ToastLevel, text: &str, sub: &str) {
	aiden_kit::toast_level(&mut app.ui, level, text, sub);
}

/// Records the active entity tag whenever text is copied inside Aiden Studio so
/// cross-entity pastes trigger fail-closed Ring-Fence Clipboard DLP.
pub fn note_clipboard_copy(app: &mut Aiden) {
	app.studio.last_copy_entity = Some(app.studio.active_entity.clone());
}

/// Whether this window has the bar on a held paste and the card on an ID: a
/// phone's and an embed's have neither.
pub(super) const fn has_cards(app: &Aiden) -> bool {
	!super::phone::on(app) && !app.is_embed()
}

/// Draws what floats over the terminals: the bar on a held paste and the card
/// on an ID. The quick terminal has both, though it has no places.
pub(super) fn render_floats(app: &mut Aiden) {
	if has_cards(app) {
		fence::render(app);
		inst_context::render(app);
	}
}

/// Shows what the ID under the pointer, which is at `at`, stands for, or takes
/// that down. The card kept open already says its own.
pub(super) fn glimpse(
	app: &mut Aiden,
	says: Option<&inst_context::InstGlimpse>,
	at: aiden_math::Vec2,
) {
	let s = &mut app.studio;
	let on = s.surface;
	let says =
		says.filter(|&says| !matches!(&s.kept, Some(kept) if kept.on == on && kept.says == *says));
	if s.glimpse.as_ref().map(|card| &card.says) == says {
		return;
	}
	s.glimpse = says.map(|says| inst_context::Card { says: says.clone(), on, low: false });
	inst_context::render(app);
	// A row's room round it, as it is still sliding in when it is measured.
	let root = app.studio.glimpse_root;
	if let Some(card) = &mut app.studio.glimpse
		&& app.ui.rect(root).raw().outset(24.0).contains(at)
	{
		card.low = true;
		inst_context::render(app);
	}
}

/// Keeps the card on the ID under the pointer open until it is closed, so its
/// buttons can be pressed.
pub(super) fn keep_glimpse(app: &mut Aiden) {
	if let Some(card) = app.studio.glimpse.take() {
		app.studio.kept = Some(card);
		inst_context::render(app);
	}
}

/// Enforces live Legal-Entity Ring-Fence Clipboard DLP before a paste lands in
/// any pane, editor, draft composer, or Aiden Companion.
///
/// Returns `true` if allowed, or `false` when blocked fail-closed (updating
/// `#ad-dlp-bar` + Governance audit log).
pub fn enforce_clipboard_dlp(app: &mut Aiden, preview: &str) -> bool {
	let Some(src) = app.studio.last_copy_entity.clone() else {
		return true;
	};
	let dst = app.studio.active_entity.clone();
	evaluate_dlp_transfer(app, &src, &dst, preview)
}

/// Evaluates an explicit entity-to-entity clipboard transfer against
/// `aiden-policy`.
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

/// Applies persona switch, automatically enforcing Zero-Terminal Mode and role
/// lens defaults.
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

/// Runs one [`StudioAction`]. What a page shows changing (a claimed unit, an
/// answer, a halted signal) says itself; [`say`] is for the rest.
fn handle_action(app: &mut Aiden, action: StudioAction) {
	match action {
		StudioAction::SetSurface(s) => {
			if super::prefs::is_open(app) {
				super::prefs::close(app);
			}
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
			app.studio.block = app.session.focus_id();
		},
		StudioAction::SetLens(lens) => {
			app.studio.lens = lens;
		},
		StudioAction::SetEntity(entity) => {
			entity.clone_into(&mut app.studio.active_entity);
		},
		StudioAction::SelectPhase(p) => {
			app.studio.selected_phase = p;
		},
		StudioAction::SelectAsk(a) => {
			app.studio.selected_ask = a;
			app.studio.ask_reply = None;
		},
		StudioAction::Reply(label) => {
			app.studio.ask_reply = Some(label);
			say(
				app,
				ToastLevel::Info,
				"Kept in this window only",
				"No engine is connected to put it on the record.",
			);
		},
		StudioAction::OpenQuestion(id) => {
			let open = app.studio.open_question.as_ref() == Some(&id);
			app.studio.open_question = (!open).then_some(id);
		},
		StudioAction::Fold(fold) => {
			let key = (app.studio.surface, fold);
			let folds = &mut app.studio.folds;
			if let Some(at) = folds.iter().position(|f| *f == key) {
				folds.swap_remove(at);
			} else {
				folds.push(key);
			}
		},
		StudioAction::AnswerQuestion { question_id, answer } => {
			let studio = &mut app.studio;
			let Some(q) = studio
				.snapshot
				.questions
				.iter_mut()
				.find(|q| q.id == question_id)
			else {
				return;
			};
			// An answer the file did not take is not an answer.
			if let Some(rel) = &q.file_path
				&& let Err(err) =
					lossless_patch_answer(&studio.workspace_dir.join(rel), &question_id, &answer)
			{
				say(app, ToastLevel::Error, "Couldn't save the answer", &err.to_string());
				return;
			}
			q.answer = Some(answer);
			q.answered_by = Some(String::from(page::OPERATOR));
			studio.open_question = None;
			studio.snapshot.revision += 1;
			studio.snapshot.team_workspace.attention.open_questions = studio
				.snapshot
				.questions
				.iter()
				.filter(|q| q.answer.is_none())
				.count();
		},
		StudioAction::SelectIntent(id) => {
			let studio = &mut app.studio;
			studio.pending_takeover = None;
			if studio.snapshot.follow(&id) {
				studio.selected_phase = studio.snapshot.phase;
			}
			studio.selected_ask = ask_of(&studio.snapshot);
			studio.ask_reply = None;
			studio.selected_intent_id = Some(id);
		},
		StudioAction::SyncTeam => {
			let write_mode = if app.studio.persona == StudioPersona::Governance {
				WriteMode::ReadOnlyObserver
			} else {
				WriteMode::InteractiveWrite
			};
			let bridge = StdioBridge::new(&app.studio.workspace_dir, write_mode);
			let cmd =
				AidlcxCommand::SyncTeam { workspace: app.studio.workspace_dir.display().to_string() };
			match bridge.execute(&cmd) {
				Ok(resp) => {
					let dir = app.studio.workspace_dir.clone();
					load_workspace(app, &dir);
					say(app, ToastLevel::Success, "Team synced", &resp.message);
				},
				Err(err) => {
					// The team's events could not be fetched; the ones on disk still
					// can be read.
					let dir = app.studio.workspace_dir.clone();
					let local = project_workspace(&dir);
					if local.found_on_disk {
						app.studio.snapshot = local;
					}
					say(app, ToastLevel::Warning, "Couldn't sync the team", &err.to_string());
				},
			}
		},
		StudioAction::ClaimUnit { intent_id, unit_id } => {
			if app.studio.persona == StudioPersona::Governance {
				say(
					app,
					ToastLevel::Warning,
					"Governance is read only",
					"Claim the unit from Team or Workplane.",
				);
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
				u.owner = Some(String::from(page::OPERATOR));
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
				node.owner = Some(String::from(page::OPERATOR));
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
			app.studio.last_checkout = Some(plan);
			// Claiming one is the answer to which.
			if app.studio.selected_ask == AskType::UnitClaim {
				app.studio.ask_reply = Some("Claim");
			}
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
				app.studio.pending_takeover = Some(intent_id);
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
				card.owner = Some(String::from(page::OPERATOR));
				card.epoch += 1;
				card.dirty_code_warning = false;
			}
		},
		StudioAction::CancelTakeover => {
			app.studio.pending_takeover = None;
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
			}
		},
		StudioAction::ForkIntent(source_id) => {
			say(
				app,
				ToastLevel::Info,
				"Nothing is forked yet",
				&format!("{source_id}-fork would keep the approved contracts and a link back."),
			);
		},
		StudioAction::PinArtifact(art) => {
			let label = art.label.clone();
			app.studio.snapshot.pinned_artifacts.insert(0, art);
			app.studio.last_click4_prompt = None;
			say(app, ToastLevel::Success, "Pinned for the agent", &label);
		},
		StudioAction::DispatchClick4 => {
			if let Some(art) = app.studio.snapshot.pinned_artifacts.first() {
				let prompt = art.to_click4_prompt(
					"Apply locked specification curve and re-run TS-1 storm verification.",
				);
				app.studio.last_click4_prompt = Some(prompt);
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
		StudioAction::SetDial(dial, value) => {
			app.studio.desk.simulator = dial.with(app.studio.desk.simulator, value);
		},
		StudioAction::StepDial(dial, steps) => {
			app.studio.desk.simulator = dial.stepped(app.studio.desk.simulator, steps);
		},
		StudioAction::SimPreset(name) => {
			app.studio.desk.simulator = workbench::preset(name);
		},
		StudioAction::LockSpecParams => {
			let art = app
				.studio
				.desk
				.simulator
				.to_locked_artifact(&app.studio.active_entity);
			app.studio.snapshot.pinned_artifacts.insert(0, art);
			app.studio.last_click4_prompt = None;
		},
		StudioAction::CloneZeroDataBlueprint(target) => {
			app.studio.desk.clone_zero_data_blueprint(&target);
		},
		StudioAction::OpenSignal(id) => {
			app.studio.open_signal = Some(id);
		},
		StudioAction::ToggleKillSwitch(card_id) => {
			app.studio.desk.toggle_kill_switch(&card_id);
			// It stays up, so the same place resumes it.
			app.studio.open_signal = Some(card_id);
		},
		StudioAction::RecordVoiceWish { signal_ref, transcript } => {
			let entity = app.studio.active_entity.clone();
			let wish = app
				.studio
				.desk
				.add_voice_wish(&entity, &signal_ref, &transcript);
			say(app, ToastLevel::Success, "Sent to the Workbench", &wish.transcript);
		},
		StudioAction::SimulateDlpTransfer { src, dst } => {
			let allowed = evaluate_dlp_transfer(
				app,
				&src,
				&dst,
				"RFQ #88412 Thames Liability Driven Fund 5Y Gilt spread 4.18%",
			);
			if allowed {
				say(
					app,
					ToastLevel::Success,
					"The ring-fence let it through",
					&format!("{} to {}", page::place(&src), page::place(&dst)),
				);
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
					if let Some(dir) = out_override {
						let target = PathBuf::from(&dir);
						match write_dossier_bundle(&target, &dossier, ExportFormat::All) {
							Ok(receipt) => {
								let count = receipt.files.len() + 1;
								app.studio.last_dossier = Some(DossierSummary {
									dossier_id: receipt.dossier_id,
									manifest_sha256: receipt.manifest_sha256,
									out_dir: Some(dir),
									files_written: count,
									manifest_valid,
								});
							},
							Err(err) => {
								say(app, ToastLevel::Error, "The dossier wasn't written", &err.to_string());
							},
						}
					} else {
						app.studio.last_dossier = Some(DossierSummary {
							dossier_id: dossier.dossier_id,
							manifest_sha256: dossier.manifest_sha256,
							out_dir: None,
							files_written: 0,
							manifest_valid,
						});
					}
				},
				Err(err) => {
					say(app, ToastLevel::Error, "The dossier couldn't be built", &err.to_string());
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
						protocol:      report.protocol,
						passed_checks: passed,
						total_checks:  total,
						all_passed:    report.all_passed,
						fingerprint:   report.fingerprint,
						pairing_uri:   uri,
					});
				},
				Err(err) => {
					say(app, ToastLevel::Error, "The phone test couldn't run", &err.to_string());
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
		},
		StudioAction::DismissDlp => {
			app.studio.dlp_alert = None;
		},
		StudioAction::DismissGlimpse => {
			app.studio.kept = None;
		},
	}
}

/// Whether the window has the sidebar that lists the places: every desktop
/// window but the quick terminal.
pub(super) const fn present(app: &Aiden) -> bool {
	!super::phone::on(app) && !app.is_embed() && !app.is_quick()
}

/// Whether the sidebar's foot has the inbox and Settings. The dock keeps both
/// in its capsule, and Rail's own column of tabs among its rows.
pub(super) fn foot(app: &Aiden) -> bool {
	present(app)
		&& match super::shell::chrome(app) {
			Layout::Dock => false,
			Layout::Rail => super::vtabs::vertical(app),
			Layout::Float | Layout::Tiles | Layout::Studio => true,
		}
}

/// The places at the sidebar's head.
pub(super) const fn places(app: &Aiden) -> NodeId {
	app.studio.places_root
}

/// Whether the sidebar's menu of legal entities is open.
pub(super) fn menu_open(app: &Aiden) -> bool {
	app.studio
		.entity_menu
		.is_some_and(|menu| menu.is_open(&app.ui))
}

/// Whether a page covers the terminals: they are hidden, so no key is theirs.
pub(super) fn page_open(app: &Aiden) -> bool {
	app.studio.surface != StudioSurface::Terminals && present(app)
}

/// Whether something stands over the terminals: a page, or Settings, which is
/// one beside the sidebar.
pub(super) fn covered(app: &Aiden) -> bool {
	page_open(app) || (present(app) && super::prefs::is_open(app))
}

/// Whether the window shows no terminal at all: its place has none to go back
/// to.
pub(super) const fn no_terminals(app: &Aiden) -> bool {
	present(app) && app.studio.persona.is_zero_terminal()
}

/// Whether something floats over the terminals: a paste held back, or the card
/// on an ID.
pub(super) fn floats(app: &Aiden) -> bool {
	app.studio.dlp_alert.is_some() || app.studio.card().is_some()
}

/// Shows the terminals again, where the persona has any: the open page goes,
/// and Settings with it.
pub(super) fn leave_page(app: &mut Aiden) {
	if app.studio.persona.is_zero_terminal() {
		return;
	}
	app.studio.surface = StudioSurface::Terminals;
	if present(app) && super::prefs::is_open(app) {
		super::prefs::close(app);
	}
}

/// The height of the sidebar's head, which the window's traffic lights stand
/// in (window px); `None` for a window without the places.
pub(super) fn titlebar_height(app: &Aiden) -> Option<f64> {
	present(app).then(|| (40.0 * f64::from(super::zoom::factor(app))).max(28.0))
}

/// Sets the `<html>` classes the window's frame follows and draws the places,
/// the ring-fence's bar and the open page.
pub fn sync(app: &mut Aiden) {
	// A tab, split or block the user opens or picks shows; one that ended under
	// a page (its shell exited) leaves the page alone.
	let block = app.session.focus_id();
	let was = std::mem::replace(&mut app.studio.block, block);
	if was != block
		&& was.is_some_and(|id| app.session.pane(id).is_some())
		&& !app.studio.persona.is_zero_terminal()
	{
		app.studio.surface = StudioSurface::Terminals;
		// Settings saves as it closes, which is no part of a presentation.
		if super::prefs::is_open(app) {
			super::defer(&mut app.ui, leave_page);
		}
	}
	let html = app.ui.root();
	let on = present(app);
	let page = page_open(app);
	let had_page = app.ui.has_class(html, "ad-page");
	app.ui.toggle_class(html, "ad-page", page);
	app.ui
		.toggle_class(html, "ad-zero-term", on && app.studio.persona.is_zero_terminal());
	if page && !had_page {
		let in_pane = |f| app.ui.closest(f, ".tn-pane").is_some();
		if app.ui.focused().is_some_and(in_pane) {
			app.ui.blur();
		}
	} else if had_page && !page {
		super::stage::focus_grid(app);
	}

	let surface = app.studio.surface;
	let s = &app.studio;
	for (node, shows) in [
		(s.panel_root, page),
		(s.pane_run_control, surface == StudioSurface::RunControl),
		(s.pane_team, surface == StudioSurface::TeamWorkspace),
		(s.pane_workplane, surface == StudioSurface::WorkplaneDeck),
		(s.pane_workbench, surface == StudioSurface::Workbench),
		(s.pane_desk, surface == StudioSurface::Desk),
		(s.pane_governance, surface == StudioSurface::Governance),
	] {
		if shows {
			app.ui.remove_attr(node, "hidden");
		} else {
			app.ui.set_attr(node, "hidden", "");
		}
	}
	render_floats(app);
	if !on {
		return;
	}
	places::render(app);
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
		"apprenticeship_mode": s.coached(),
		"inst_glimpse": s.card().map(|(card, kept)| json!({
			"kind": card.says.kind.badge(),
			"token": card.says.token,
			"title": card.says.title,
			"entity_tag": card.says.entity_tag,
			"kept": kept,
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
	/// Open a Studio surface (`terminals`, `aidlcx`, `team`, `workplane`,
	/// `workbench`, `desk`, `governance`).
	#[op("studio view {surface}")]
	View(String),
	/// Switch active Role Lens (`business`, `architecture`, `engineering`).
	#[op("studio lens {lens}")]
	Lens(String),
	/// Set active Legal-Entity Ring-Fence (`CA-TOR`, `UK-LDN`, `EU-FRA`,
	/// `US-NYC`, `ZERO-DATA-BLUEPRINT`).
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
	/// Record a 10-second Floor Voice-Wish from Aiden Desk into Workbench
	/// intake.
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
	/// Select one of the 9 `ask` forms (`scope-confirm`, `package-approval`,
	/// `unit-claim`, ...).
	#[op("studio ask {ask_type}")]
	Ask(String),
	/// Build & verify (and optionally export) a Phase 4 Regulatory Flight
	/// Recorder Dossier.
	#[op("studio export-dossier [{out_dir}]")]
	ExportDossier(Option<String>),
	/// Run the live zero-mock `amcp/v1` Ed25519 + replay + ring-fence DLP
	/// self-test.
	#[op("studio amcp-selftest")]
	AmcpSelftest,
	/// Run the live pure-Rust LMD point-process GLM falsification & guardrailed Ontology self-test.
	#[op("studio lmd-ontology")]
	LmdOntology,
	/// Run the live 6-drill bare-Git pure-Rust AIDLCx parity TCK & Pilot Cutover Scorecard.
	#[op("studio rust-parity")]
	RustParity,
	/// Open (`on`) or close (`off`) the lines on Run, Workbench and Desk that
	/// explain how their result came about.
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
			handle_action(app, StudioAction::SelectAsk(found));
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
			let on =
				matches!(mode.trim().to_ascii_lowercase().as_str(), "on" | "true" | "1" | "enable");
			let folds = &mut app.studio.folds;
			folds.retain(|&(_, fold)| fold != Fold::Coach);
			if on {
				folds.extend(COACHED.map(|page| (page, Fold::Coach)));
			}
		},
		StudioOp::InspectToken(raw) => {
			let s = &mut app.studio;
			let says = inst_context::resolve_token(&raw, &s.snapshot, &s.active_entity);
			s.kept = says.map(|says| inst_context::Card { says, on: s.surface, low: false });
			if s.kept.is_none() {
				say(
					app,
					ToastLevel::Warning,
					&format!("Nothing here goes by {raw}"),
					"Only an LEI, an intent or a Jira key has a card.",
				);
			}
		},
	}
	app.render();
	Ok(Settle::After(0.0))
}

/// Helper to build a [`QuotedArtifact`] for a Desk signal or Construction unit.
fn make_signal_pin(signal_id: &str, bucket: &str, headline: &str, entity: &str) -> QuotedArtifact {
	QuotedArtifact {
		kind:       QuotedSourceKind::DeskSignal,
		reference:  format!("aiden-desk/signals/{signal_id}"),
		line_start: None,
		line_end:   None,
		label:      format!("Desk signal, {bucket}"),
		excerpt:    headline.to_owned(),
		entity_tag: entity.to_owned(),
	}
}
