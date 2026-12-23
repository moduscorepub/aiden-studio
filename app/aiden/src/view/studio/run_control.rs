//! Run: what the run asks of the reader is the title, and the answers stand
//! under it. Answering brings the next question; with none left the title says
//! so. Below are one phase's stages, the lines only some readers open and, at
//! the foot, the five phases, each as wide as its stages.

use aiden_aidlcx_view::{
	AskType, CanonicalAidlcxSnapshot, PhaseId, QuestionEntry, QuotedArtifact, QuotedSourceKind,
	StageMarker, StageValidity,
};
use aiden_kit::{Menu, MenuItem};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{
	Studio, StudioAction, dispatch,
	page::{self, Dot, Fold},
	team::is_free,
	workbench::{Dial, preset},
};
use crate::view::Aiden;

/// One answer to what the title asks.
struct Choice {
	label:  String,
	/// What it does, where the title does not already say so.
	effect: String,
	/// The answer the page leads with.
	main:   bool,
	action: StudioAction,
}

/// The title, the line under it and what can be done about it.
struct Head {
	/// Changes with what it is about, so the next question arrives.
	key:     String,
	title:   String,
	say:     String,
	choices: Vec<Choice>,
}

/// An answer no engine command carries yet: it is kept in this window.
fn reply(label: &'static str, effect: &str) -> Choice {
	Choice {
		label:  label.to_owned(),
		effect: effect.to_owned(),
		main:   false,
		action: StudioAction::Reply(label),
	}
}

/// An ask's name in the menu of asks.
const fn ask_name(kind: AskType) -> &'static str {
	match kind {
		AskType::ScopeConfirm => "Scope",
		AskType::IntentPick => "Which work",
		AskType::NewWorkRouting => "New work",
		AskType::ProjectType => "Codebase",
		AskType::PlanApproval => "Stage plan",
		AskType::PackageApproval => "Spec package",
		AskType::UnitClaim => "Unit claim",
		AskType::UnitPaused => "Paused unit",
		AskType::GuardRecovery => "Conflict",
	}
}

/// What the run asks, in plain words.
fn ask(kind: AskType, snap: &CanonicalAidlcxSnapshot) -> Head {
	let (title, say, choices) = match kind {
		AskType::ScopeConfirm => (
			"What kind of work is this?",
			"The scope decides which stages run and which checks have to pass.",
			vec![
				reply("Build something new", "All five phases, with units and a storm test"),
				reply("Fix a defect", "Pins a failing test before any code changes"),
				reply("Explore first", "Ends in a model the business can try"),
			],
		),
		AskType::IntentPick => (
			"Which work is this window for?",
			"It follows one at a time.",
			snap
				.team_workspace
				.intents
				.iter()
				.filter(|c| c.lifecycle_status != "completed")
				.map(|c| Choice {
					label:  c.title.clone(),
					effect: format!("{}, stage {}", c.phase.label(), c.stage),
					main:   false,
					action: StudioAction::SelectIntent(c.intent_id.clone()),
				})
				.collect(),
		),
		AskType::NewWorkRouting => (
			"Where does this request belong?",
			"It can start a record of its own or build on a finished one.",
			vec![
				reply("Start new work", "Opens a fresh record under aidlcx/active"),
				reply("Fork finished work", "Keeps its approved contracts and the link back"),
			],
		),
		AskType::ProjectType => (
			"Is there code already?",
			"Existing repositories have their seams mapped before anything is designed.",
			vec![
				reply("Yes, several repositories", "Maps seams and boundaries first"),
				reply("No, it’s a new service", "Starts from the standard CI and policy files"),
			],
		),
		AskType::PlanApproval => {
			("Approve the stage plan?", "Construction starts once the plan is approved.", vec![
				Choice { main: true, ..reply("Approve", "") },
				reply("Change the stages", ""),
			])
		},
		AskType::PackageApproval => (
			"Approve the spec package?",
			"It covers every locked Inception spec. The author can’t sign it.",
			vec![Choice { main: true, ..reply("Sign", "") }, reply("Ask for changes", "")],
		),
		AskType::UnitClaim => (
			"Which unit will you take?",
			"Claiming one gives you its lease and a worktree in every repository it touches.",
			claims(snap),
		),
		AskType::UnitPaused => (
			"U2 is paused. What next?",
			"Three of its files are uncommitted. Either choice keeps every line.",
			vec![
				reply("Resume it here", "Reattaches its worktree"),
				reply("Hand it over", "Pushes the work in progress and writes HANDOFF.md"),
			],
		),
		AskType::GuardRecovery => (
			"Two versions disagree",
			"Both are kept. The other one sits on a branch of its own, and nothing was overwritten.",
			vec![
				Choice {
					action: StudioAction::SyncTeam,
					..reply("Compare again", "Pulls the team’s latest events first")
				},
				reply("Look at the conflict", "Opens the kept branch as a diff"),
			],
		),
	};
	Head {
		key: format!("ask-{}", kind.as_str()),
		title: title.to_owned(),
		say: say.to_owned(),
		choices,
	}
}

/// The units nobody holds, each with what it still waits for.
fn claims(snap: &CanonicalAidlcxSnapshot) -> Vec<Choice> {
	let intent_id = snap.active_intent_id.clone().unwrap_or_default();
	let done = |id: &str| {
		snap
			.unit_dag
			.iter()
			.any(|u| u.unit_id == id && u.status == "completed")
	};
	snap
		.unit_dag
		.iter()
		.filter(|u| is_free(&u.status))
		.map(|u| {
			let waits: Vec<&str> = u
				.depends_on
				.iter()
				.map(String::as_str)
				.filter(|id| !done(id))
				.collect();
			Choice {
				label:  format!("{}, {}", u.unit_id, u.title),
				effect: if waits.is_empty() {
					String::from("Ready now")
				} else {
					format!("Waits for {}", page::list(&waits))
				},
				main:   false,
				action: StudioAction::ClaimUnit {
					intent_id: intent_id.clone(),
					unit_id:   u.unit_id.clone(),
				},
			}
		})
		.collect()
}

/// An open question of the work's own files.
fn question(q: &QuestionEntry) -> Head {
	let say = match q.target_role.as_deref() {
		Some("business") => "The business decides this one.",
		Some("architecture") => "The architects decide this one.",
		Some("engineering") => "Engineering decides this one.",
		_ => "",
	};
	Head {
		key:     format!("question-{}", q.id),
		title:   q.prompt.clone(),
		say:     say.to_owned(),
		choices: q
			.choices
			.iter()
			.map(|choice| Choice {
				label:  page::worded(choice),
				effect: String::new(),
				main:   page::noted(choice).1.eq_ignore_ascii_case("recommended"),
				action: StudioAction::AnswerQuestion {
					question_id: q.id.clone(),
					answer:      choice.clone(),
				},
			})
			.collect(),
	}
}

/// Nothing waits: how the run stands. `kept`: the reader's answer went no
/// further than this window.
fn calm(snap: &CanonicalAidlcxSnapshot, kept: bool) -> Head {
	let (title, say) = if snap.active_intent_id.is_none() {
		(
			"No work here yet",
			String::from("It appears once someone on the team publishes an intent to this workspace."),
		)
	} else if snap.stages.iter().all(|st| past(st.marker)) {
		("This work is done", String::from("Every stage is finished."))
	} else if kept {
		(
			"Nothing needs you",
			String::from(
				"Your answer is kept in this window only, because no engine is connected to record it.",
			),
		)
	} else {
		let stage = snap
			.stages
			.iter()
			.find(|st| st.number == snap.current_stage)
			.map_or("The current stage", |st| st.title.as_str());
		("Nothing needs you", format!("{stage} is running."))
	};
	Head { key: String::from("calm"), title: title.to_owned(), say, choices: Vec::new() }
}

/// The menu of asks, under the open one's name.
fn open_asks(app: &mut Aiden, anchor: NodeId) {
	let current = app.studio.selected_ask;
	AskType::ALL
		.into_iter()
		.fold(Menu::default().label("What the run asks"), |menu, kind| {
			menu.item(
				MenuItem::new(ask_name(kind))
					.radio(kind == current)
					.on_click(move |doc| dispatch(doc, StudioAction::SelectAsk(kind))),
			)
		})
		.open_below(&mut app.ui, anchor);
}

/// Whether the page marks the stage the run waits in: it lays out that
/// stage's phase.
pub(super) fn waits(s: &Studio) -> bool {
	s.run_waits()
		&& s.snapshot.stages.iter().any(|st| {
			st.number == s.snapshot.current_stage && st.phase == s.selected_phase && !past(st.marker)
		})
}

const fn past(marker: StageMarker) -> bool {
	matches!(marker, StageMarker::Completed | StageMarker::Skipped)
}

struct Stage {
	number: String,
	title:  String,
	dot:    Dot,
	note:   &'static str,
	now:    bool,
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let card = s.active_card();
	let asks = snap.active_directive.is_some();
	let asking = asks && s.ask_reply.is_none();
	let open: Vec<&QuestionEntry> = snap
		.questions
		.iter()
		.filter(|q| q.answer.is_none())
		.collect();
	let head = if asking {
		ask(s.selected_ask, snap)
	} else if let Some(q) = open.first() {
		question(q)
	} else {
		calm(snap, s.ask_reply.is_some())
	};
	// What waits behind the title.
	let after = match open.len().saturating_sub(usize::from(!asking)) {
		0 => String::new(),
		n => format!("{} after this", page::count(n, "more question", "more questions")),
	};
	let titled = (!asking)
		.then(|| open.first().map(|q| q.id.as_str()))
		.flatten();
	let others: Vec<&QuestionEntry> = snap
		.questions
		.iter()
		.filter(|q| Some(q.id.as_str()) != titled)
		.collect();
	let questions = {
		let left = others.iter().filter(|q| q.answer.is_none()).count();
		let all = page::count(others.len(), "question", "questions");
		if left == 0 {
			format!("{all}, answered")
		} else {
			format!("{all}, {left} open")
		}
	};

	let waits = s.run_waits();
	let mut first: Vec<Stage> = snap
		.stages
		.iter()
		.filter(|st| st.phase == s.selected_phase)
		.map(|st| {
			let failed = st.sensors.iter().any(|c| c.status == "failed");
			let past = past(st.marker);
			let now = st.number == snap.current_stage && !past;
			Stage {
				number: st.number.clone(),
				title: st.title.clone(),
				dot: if failed {
					Dot::Stop
				} else if past {
					Dot::Done
				} else if now && waits {
					Dot::You
				} else if now || st.marker == StageMarker::Revising {
					Dot::Live
				} else {
					Dot::Open
				},
				note: match st.marker {
					_ if failed => "Checks failed",
					StageMarker::Completed if st.validity == StageValidity::Stale => "Out of date",
					StageMarker::Completed => "",
					StageMarker::Skipped => "Skipped",
					StageMarker::Revising => "Revising",
					_ if st.sensors.iter().any(|c| c.status == "unknown") => "Checks unknown",
					_ => "",
				},
				now,
			}
		})
		.collect();
	let second = first.split_off(first.len().div_ceil(2));
	let phases: Vec<(PhaseId, String, bool)> = snap
		.phases
		.iter()
		.map(|&(id, _)| {
			let (done, all) = snap
				.stages
				.iter()
				.filter(|st| st.phase == id)
				.fold((0, 0), |(done, all), st| (done + u32::from(past(st.marker)), all + 1));
			(id, format!("{}%", (done * 100).checked_div(all).unwrap_or(0)), id == s.selected_phase)
		})
		.collect();

	let copy = card.map_or("", |c| c.role_copy.for_lens(s.lens));
	let facts = [
		("Scope", page::sentence(snap.scope.as_str())),
		(
			"Contract",
			card.map_or_else(String::new, |c| {
				let digest = &c.contract_digest_short;
				match snap.validity {
					StageValidity::Current | StageValidity::Untracked => digest.clone(),
					StageValidity::Stale => format!("{digest}, out of date"),
					StageValidity::NeedsRevalidation => format!("{digest}, needs a recheck"),
				}
			}),
		),
		(
			"Source",
			if snap.found_on_disk {
				format!("{}/{}", s.workspace_dir.display(), snap.root_dir)
			} else {
				String::from("Preview, nothing on disk")
			},
		),
	];
	let pins = &snap.pinned_artifacts;
	let pinned = if pins.is_empty() {
		String::from("Nothing pinned for the agent")
	} else {
		format!("{} pinned for the agent", pins.len())
	};
	let sample = QuotedArtifact {
		kind:       QuotedSourceKind::EditorLine,
		reference:  String::from("payments-gateway/src/retry_policy.rs"),
		line_start: Some(42),
		line_end:   Some(68),
		label:      String::from("Jitter backoff ceiling, retry_policy.rs:42-68"),
		excerpt:    String::from("let jitter = rng_jitter(base_ms, 0.60); // cap collision <= 12.0%"),
		entity_tag: s.active_entity.clone(),
	};

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools">
					if asks {
						<button class="btn quiet sm" type="button" aria-haspopup="menu" aria-label="Show another question"
							on:click={|doc, ev| {
								let anchor = ev.current;
								crate::view::defer(doc, move |app| open_asks(app, anchor));
							}}>
							<span>{ask_name(s.selected_ask)}</span><i:chev/>
						</button>
					}
				</div>
				<p class="pg-of">{snap.active_intent_title.as_str()}</p>
				for h in [head], key = h.key.clone() {
					<header class="pg-head">
						<h1 class="pg-h">{h.title}</h1>
						if !h.say.is_empty() { <p class="pg-say">{h.say}</p> }
						if !h.choices.is_empty() {
							<div class="pg-acts">
								for (n, c) in h.choices.into_iter().enumerate(), key = n {
									<button class="btn" class:accent={c.main} class:pg-tile={!c.effect.is_empty()} type="button" on:click={c.action}>
										<span>{c.label}</span>
										if !c.effect.is_empty() { <span class="pg-dim">{c.effect}</span> }
									</button>
								}
								if !after.is_empty() { <span class="pg-aside">{after.as_str()}</span> }
							</div>
						}
					</header>
				}

				<div class="pg-cols pg-stages">
					for (n, stages) in [first, second].into_iter().enumerate(), key = n {
						<div role="list">
							for st in stages, key = st.number {
								<div class="pg-row" class:past={st.dot == Dot::Done} class:now={st.now} role="listitem">
									<span class={st.dot.class()} role="img" aria-label={st.dot.label()}/>
									<span class="pg-t">{st.title}</span>
									if !st.note.is_empty() { <span class="pg-beside" class:stop={st.dot == Dot::Stop}>{st.note}</span> }
								</div>
							}
						</div>
					}
				</div>

				<div class="pg-folds">
					if !others.is_empty() {
						<div>{|doc, parent| page::fold(doc, parent, Fold::Questions, s.opened(Fold::Questions), &questions)}</div>
						if s.opened(Fold::Questions) {
							{|doc, parent| page::questions(doc, parent, &others, s.open_question.as_deref())}
						}
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Pins, s.opened(Fold::Pins), &pinned)}</div>
					if s.opened(Fold::Pins) {
						<div class="pg-body">
							for (n, pin) in pins.iter().enumerate(), key = format!("{n}-{}", pin.reference) {
								<div class="pg-item">
									<div class="pg-row">
										<span class="pg-t">{pin.label.as_str()}</span>
										// An instruction carries the newest pin.
										if n == 0 {
											<button class="btn sm" type="button" on:click={StudioAction::DispatchClick4}>"Send to the agent"</button>
										}
									</div>
									<p class="pg-under">{pin.excerpt.as_str()}</p>
									if n == 0 {
										if let Some(prompt) = &s.last_click4_prompt { <p class="pg-sent">{prompt.as_str()}</p> }
									}
								</div>
							}
							<button class="btn sm" type="button" on:click={StudioAction::PinArtifact(sample)}>"Pin retry_policy.rs, lines 42 to 68"</button>
						</div>
					}
					if snap.active_intent_id.as_deref() == Some(RETRY_WORK) {
						<div>{|doc, parent| page::fold(doc, parent, Fold::Coach, s.opened(Fold::Coach), "Why the first plan was rejected")}</div>
						if s.opened(Fold::Coach) {
							{|doc, parent| page::steps(doc, parent, &rejected_plan())}
						}
					}
					if !copy.is_empty() {
						<div>{|doc, parent| page::fold(doc, parent, Fold::About, s.opened(Fold::About), "About this work")}</div>
						if s.opened(Fold::About) {
							{|doc, parent| page::about(doc, parent, s.lens, copy, &facts)}
						}
					}
				</div>

				<nav class="pg-phases" aria-label="Phases">
					for (id, share, on) in phases, key = id.as_str() {
						<button class="pg-phase" class:on={on} type="button" aria-pressed={page::flag(on)}
							on:click={StudioAction::SelectPhase(id)}>
							<span class="pg-bar"><span style:width={&share}/></span>
							<span>{id.label()}</span>
						</button>
					}
				</nav>
			</div>
		</div>
	);
}

/// The work whose retry plan another model turned down.
const RETRY_WORK: &str = "261222-payments-retry";

/// How that plan fared, in the retry model's own numbers.
fn rejected_plan() -> [(&'static str, String); 3] {
	let fixed = Dial::Jitter.with(preset("default"), 0);
	let spread = preset("calm");
	let (before, after) = (fixed.evaluate(), spread.evaluate());
	[
		(
			"The agent’s plan",
			format!(
				"Retry every failed call after {} ms. That is fastest for one client.",
				fixed.backoff_base_ms
			),
		),
		(
			"Another model’s objection",
			format!(
				"With {} clients at once the retries land together: {:.0}% collide and the circuit \
				 breaker trips.",
				fixed.client_count, before.collision_rate_pct
			),
		),
		(
			"What holds up",
			format!(
				"Spread the retries out. With {}% jitter and a first wait of {} ms, {:.1}% collide \
				 and the slowest 1% recover in {} ms.",
				spread.jitter_pct,
				spread.backoff_base_ms,
				after.collision_rate_pct,
				after.p99_recovery_ms
			),
		),
	]
}
