//! Workbench: a business owner's page. Its title is what the retry model does
//! with the settings as they stand. Dragging one moves the title; the solid
//! part of its track is where the model keeps its limit. Under them wait the
//! question only the business can answer and the lines some readers open.

use aiden_aidlcx_view::{
	COLLISION_CAP_PCT, QuestionEntry, RECOVERY_BUDGET_MS, SpecSimulatorParams, SpecSimulatorResult,
};
use aiden_ui::{Document, Event, Key, NodeId, PointerButton, ui};

use super::{
	Studio, StudioAction,
	page::{self, Dot, Fold},
};
use crate::view::Aiden;

/// A setting of the retry model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dial {
	Clients,
	Backoff,
	Jitter,
	Breaker,
}

impl Dial {
	const ALL: [Self; 4] = [Self::Clients, Self::Backoff, Self::Jitter, Self::Breaker];

	const fn label(self) -> &'static str {
		match self {
			Self::Clients => "Clients at once",
			Self::Backoff => "First retry after",
			Self::Jitter => "Jitter",
			Self::Breaker => "Breaker trips at",
		}
	}

	/// `(least, most, step)`.
	const fn range(self) -> (u32, u32, u32) {
		match self {
			Self::Clients => (10, 200, 10),
			Self::Backoff => (50, 2000, 50),
			Self::Jitter => (0, 100, 5),
			Self::Breaker => (5, 50, 5),
		}
	}

	const fn of(self, params: &SpecSimulatorParams) -> u32 {
		match self {
			Self::Clients => params.client_count,
			Self::Backoff => params.backoff_base_ms,
			Self::Jitter => params.jitter_pct,
			Self::Breaker => params.circuit_breaker_pct,
		}
	}

	/// `params` with this setting at `value`, kept in its range.
	pub(super) fn with(self, mut params: SpecSimulatorParams, value: u32) -> SpecSimulatorParams {
		let (least, most, _) = self.range();
		*match self {
			Self::Clients => &mut params.client_count,
			Self::Backoff => &mut params.backoff_base_ms,
			Self::Jitter => &mut params.jitter_pct,
			Self::Breaker => &mut params.circuit_breaker_pct,
		} = value.clamp(least, most);
		params
	}

	/// `params` with this setting `steps` steps along.
	pub(super) fn stepped(self, params: SpecSimulatorParams, steps: i32) -> SpecSimulatorParams {
		let (.., step) = self.range();
		let by = steps.saturating_mul(step.cast_signed());
		self.with(params, self.of(&params).saturating_add_signed(by))
	}

	/// The value `across` the track (0 at its start, 1 at its end), on a step.
	fn at(self, across: f32) -> u32 {
		let (least, most, step) = self.range();
		let steps = ((most - least) / step) as f32;
		least + (across.clamp(0.0, 1.0) * steps).round() as u32 * step
	}

	/// How far along its track `value` lies (%).
	fn across(self, value: u32) -> f64 {
		let (least, most, _) = self.range();
		f64::from(value.saturating_sub(least)) / f64::from(most - least) * 100.0
	}

	/// The first and last value that keep the collision limit, the other
	/// settings as they are. Collisions only rise or only fall along a setting,
	/// so everything between them keeps it too.
	fn kept(self, params: SpecSimulatorParams) -> Option<(u32, u32)> {
		let (least, most, step) = self.range();
		let mut kept = (least..=most)
			.step_by(step as usize)
			.filter(|&v| self.with(params, v).collision_pct() <= COLLISION_CAP_PCT);
		let first = kept.next()?;
		Some((first, kept.last().unwrap_or(first)))
	}

	fn text(self, value: u32) -> String {
		match self {
			Self::Clients => value.to_string(),
			Self::Backoff => format!("{value} ms"),
			Self::Jitter | Self::Breaker => format!("{value}%"),
		}
	}
}

const PRESETS: [(&str, &str); 3] = [("default", "Default"), ("calm", "Calm"), ("storm", "Storm")];

/// A preset of the retry model by name; the default for any other.
pub(super) fn preset(name: &str) -> SpecSimulatorParams {
	match name {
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
	}
}

/// Sets `dial` to the value under the pointer of `ev`.
fn drag(doc: &mut Document, ev: &Event, dial: Dial) {
	let track = doc.rect_now(ev.current).raw();
	let value = dial.at((ev.x - track.x) / track.w.max(1.0));
	doc.emit(ev.current, StudioAction::SetDial(dial, value));
}

/// A setting's track, the part that keeps the limit solid.
fn track(doc: &mut Document, parent: NodeId, dial: Dial, params: SpecSimulatorParams) -> NodeId {
	let (least, most, _) = dial.range();
	let value = dial.of(&params);
	let (left, width) = dial.kept(params).map_or((0.0, 0.0), |(first, last)| {
		(dial.across(first), dial.across(last) - dial.across(first))
	});
	let (left, width) = (format!("{left:.2}%"), format!("{width:.2}%"));
	let at = format!("{:.2}%", dial.across(value));
	ui!(retain doc, parent =>
		<div class="pg-track" role="slider" tabindex="0" aria-label={dial.label()}
			aria-valuemin={least.to_string()} aria-valuemax={most.to_string()}
			aria-valuenow={value.to_string()} aria-valuetext={dial.text(value)}
			on:pointerdown={move |doc, ev| {
				if ev.button == PointerButton::Primary {
					doc.add_class(ev.current, "held");
					doc.set_pointer_capture(ev.current);
					drag(doc, ev, dial);
				}
			}}
			on:pointermove={move |doc, ev| {
				if doc.has_class(ev.current, "held") {
					drag(doc, ev, dial);
				}
			}}
			on:pointerup={|doc, ev| {
				doc.remove_class(ev.current, "held");
				doc.release_pointer_capture();
			}}
			on:pointercancel={|doc, ev| doc.remove_class(ev.current, "held")}
			on:keydown={move |doc, ev| {
				let action = match ev.key {
					Some(Key::Left | Key::Down) => StudioAction::StepDial(dial, -1),
					Some(Key::Right | Key::Up) => StudioAction::StepDial(dial, 1),
					Some(Key::Home) => StudioAction::SetDial(dial, least),
					Some(Key::End) => StudioAction::SetDial(dial, most),
					_ => return,
				};
				ev.prevent();
				ev.stop();
				doc.emit(ev.current, action);
			}}>
			<span class="pg-kept" style:left={&left} style:width={&width}/>
			<span class="pg-knob" style:left={&at}/>
		</div>
	)
}

/// The title and the line under it: the first limit the model breaks, or that
/// it keeps them all.
fn verdict(sim: &SpecSimulatorResult) -> (String, String) {
	if sim.collision_rate_pct > COLLISION_CAP_PCT {
		(
			format!("{:.1}% of retries collide", sim.collision_rate_pct),
			format!("The limit is {COLLISION_CAP_PCT}%. The solid part of each track keeps it."),
		)
	} else if sim.p99_recovery_ms > RECOVERY_BUDGET_MS {
		(
			format!("Recovery takes {} ms", sim.p99_recovery_ms),
			format!("The limit is {RECOVERY_BUDGET_MS} ms. A shorter first wait brings it down."),
		)
	} else if sim.breaker_healthy {
		(String::from("The retry model holds"), String::from("It keeps every limit."))
	} else {
		(
			String::from("The circuit breaker trips"),
			String::from("Fewer clients, or more jitter, keep it closed."),
		)
	}
}

/// The questions the business decides.
fn questions(s: &Studio) -> impl Iterator<Item = &QuestionEntry> {
	s.snapshot
		.questions
		.iter()
		.filter(|q| q.target_role.as_deref().is_none_or(|r| r == "business"))
}

/// Whether one of them is open: the page marks it.
pub(super) fn waits(s: &Studio) -> bool {
	questions(s).any(|q| q.answer.is_none())
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let desk = &s.desk;
	let snap = &s.snapshot;
	let sim = desk.simulator.evaluate();
	let params = sim.params;
	let (title, say) = verdict(&sim);
	let passed = |id: &str| {
		sim.probes
			.iter()
			.find(|p| p.id == id)
			.is_none_or(|p| p.passed)
	};
	let dot = |ok: bool| if ok { Dot::Done } else { Dot::Stop };
	let readings = [
		(
			"Retries that collide",
			format!("{:.1}%, limit {COLLISION_CAP_PCT}%", sim.collision_rate_pct),
			dot(passed("TC-001")),
		),
		(
			"Slowest 1% recover in",
			format!("{} ms, limit {RECOVERY_BUDGET_MS} ms", sim.p99_recovery_ms),
			dot(passed("TC-002")),
		),
		(
			"Circuit breaker",
			String::from(if sim.breaker_healthy {
				"Closed"
			} else {
				"Tripped"
			}),
			dot(passed("TS-1")),
		),
		("Gateway at its peak", format!("{}%", sim.peak_saturation_pct), Dot::Done),
	];
	let locked = snap
		.pinned_artifacts
		.iter()
		.any(|p| p.reference.ends_with(&sim.spec_lock_sha));
	let open = questions(s).find(|q| q.answer.is_none());
	let answered: Vec<&QuestionEntry> = questions(s).filter(|q| q.answer.is_some()).collect();
	let answers = format!("{}, answered", page::count(answered.len(), "question", "questions"));
	let floor =
		format!("{} from the floor", page::count(desk.intake_queue.len(), "request", "requests"));
	let river = &desk.data_river;
	let blocked: Vec<_> = river
		.iter()
		.filter(|n| n.health == "amber_blocker")
		.collect();
	let path = if blocked.is_empty() {
		String::from("The data path flows end to end")
	} else {
		format!("The data path stops at {} of {} steps", blocked.len(), river.len())
	};
	let terms = page::count(desk.glossary.len(), "agreed term", "agreed terms");
	let purpose = s
		.active_card()
		.map_or("", |c| c.role_copy.business.as_str());

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools" role="group" aria-label="Start from">
					for (id, name) in PRESETS, key = id {
						<button class="btn quiet sm" class:on={params == preset(id)} type="button" aria-pressed={page::flag(params == preset(id))}
							on:click={StudioAction::SimPreset(id)}>{name}</button>
					}
				</div>
				<p class="pg-of">{snap.active_intent_title.as_str()}</p>
				<header class="pg-head">
					<h1 class="pg-h">{title}</h1>
					<p class="pg-say">{say}</p>
					<div class="pg-acts">
						<button class="btn" type="button" disabled={locked} on:click={StudioAction::LockSpecParams}>{if locked { "Locked" } else { "Lock this model" }}</button>
						if locked { <span class="pg-aside">"The agent gets it with your next instruction on Run."</span> }
					</div>
				</header>

				<div class="pg-cols pg-wide">
					<section aria-label="Settings">
						for dial in Dial::ALL, key = dial.label() {
							<div class="pg-set">
								<span>{dial.label()}</span>
								<span class="pg-val">{dial.text(dial.of(&params))}</span>
								{|doc, parent| track(doc, parent, dial, params)}
							</div>
						}
					</section>
					<section class="pg-units" aria-label="Results" role="list">
						for (name, value, dot) in readings, key = name {
							<div class="pg-row" role="listitem">
								<span class={dot.class()} role="img" aria-label={if dot == Dot::Stop { "Over its limit" } else { "Within its limit" }}/>
								<span class="pg-t">{name}</span>
								<span class="pg-note">{value}</span>
							</div>
						}
					</section>
				</div>

				if let Some(q) = open {
					<section class="pg-call">
						<div class="pg-row now">
							<span class={Dot::You.class()} role="img" aria-label={Dot::You.label()}/>
							<span class="pg-t">{q.prompt.as_str()}</span>
						</div>
						{|doc, parent| page::choices(doc, parent, q)}
					</section>
				}

				<div class="pg-folds">
					if !answered.is_empty() {
						<div>{|doc, parent| page::fold(doc, parent, Fold::Questions, s.opened(Fold::Questions), &answers)}</div>
						if s.opened(Fold::Questions) {
							{|doc, parent| page::questions(doc, parent, &answered, s.open_question.as_deref())}
						}
					}
					if !desk.intake_queue.is_empty() {
						<div>{|doc, parent| page::fold(doc, parent, Fold::Floor, s.opened(Fold::Floor), &floor)}</div>
						if s.opened(Fold::Floor) {
							<div class="pg-body">
								for wish in &desk.intake_queue, key = wish.id.clone() {
									<div class="pg-item">
										<p class="pg-copy">{page::whole(&wish.transcript)}</p>
										<p class="pg-under">{page::join(&[
											&wish.signal_ref,
											page::place(&wish.entity),
											if wish.zero_data { "no client data" } else { "" },
										])}</p>
									</div>
								}
							</div>
						}
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Path, s.opened(Fold::Path), &path)}</div>
					if s.opened(Fold::Path) {
						<div class="pg-body">
							for node in river, key = node.code.clone() {
								<div class="pg-row">
									<span class={dot(node.health != "amber_blocker").class()} role="img" aria-label={if node.health == "amber_blocker" { "Blocked" } else { "Flowing" }}/>
									<span class="pg-t">{node.label.as_str()}</span>
									<span class="pg-beside">{page::place(&node.entity)}</span>
								</div>
							}
							for node in blocked, key = node.code.clone() {
								<div class="pg-item">
									<p class="pg-copy">{format!("Client data can’t enter {}. A blueprint carries the rules without it.", page::place(&node.entity))}</p>
									<button class="btn sm" type="button" on:click={StudioAction::CloneZeroDataBlueprint(node.entity.clone())}>"Clone the blueprint"</button>
								</div>
							}
						</div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Terms, s.opened(Fold::Terms), &terms)}</div>
					if s.opened(Fold::Terms) {
						<div class="pg-body">
							for g in &desk.glossary, key = g.term.clone() {
								<div class="pg-item">
									<p class="pg-h2">{g.term.as_str()}</p>
									<p class="pg-copy">{g.definition.as_str()}</p>
									<p class="pg-under">{g.owner.as_str()}</p>
								</div>
							}
						</div>
					}
					<div>{|doc, parent| page::fold(doc, parent, Fold::Coach, s.opened(Fold::Coach), "How to break this model and fix it")}</div>
					if s.opened(Fold::Coach) {
						{|doc, parent| page::steps(doc, parent, &lesson())}
					}
					if !purpose.is_empty() {
						<div>{|doc, parent| page::fold(doc, parent, Fold::About, s.opened(Fold::About), "What this work is for")}</div>
						if s.opened(Fold::About) {
							<div class="pg-body"><p class="pg-copy">{purpose}</p></div>
						}
					}
				</div>
			</div>
		</div>
	);
}

/// A way through the model that breaks its limits and comes back inside them,
/// in its own numbers.
fn lesson() -> [(&'static str, String); 3] {
	let (storm, calm) = (preset("storm"), preset("calm"));
	let spread = Dial::Jitter.with(storm, calm.jitter_pct);
	[
		(
			"Press Storm",
			format!(
				"{} clients retry at once, {} ms after a failure and with no jitter. {:.0}% collide \
				 and the circuit breaker trips.",
				storm.client_count,
				storm.backoff_base_ms,
				storm.collision_pct()
			),
		),
		(
			"Raise Jitter",
			format!(
				"At {}% the retries spread out, yet {:.0}% still collide. The limit is \
				 {COLLISION_CAP_PCT}%.",
				spread.jitter_pct,
				spread.collision_pct()
			),
		),
		(
			"Press Calm",
			format!(
				"With {} clients and a first wait of {} ms, {:.1}% collide and every limit holds.",
				calm.client_count,
				calm.backoff_base_ms,
				calm.collision_pct()
			),
		),
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_dial_lands_on_its_steps_and_stays_in_its_range() {
		assert_eq!(Dial::Backoff.at(-1.0), 50);
		assert_eq!(Dial::Backoff.at(2.0), 2000);
		assert_eq!(Dial::Clients.at(0.5), 110);
		assert_eq!(Dial::Jitter.at(0.52), 50);

		let calm = preset("calm");
		assert_eq!(Dial::Jitter.stepped(calm, 1).jitter_pct, 90);
		assert_eq!(Dial::Jitter.stepped(calm, 99).jitter_pct, 100);
		assert_eq!(Dial::Clients.stepped(calm, -99).client_count, 10);
		// The others keep their values.
		assert_eq!(Dial::Clients.stepped(calm, 1).backoff_base_ms, calm.backoff_base_ms);
	}

	#[test]
	fn the_solid_part_of_a_track_is_exactly_what_keeps_the_limit() {
		for name in ["default", "calm", "storm"] {
			let params = preset(name);
			for dial in Dial::ALL {
				let (least, most, step) = dial.range();
				for v in (least..=most).step_by(step as usize) {
					let keeps = dial.with(params, v).collision_pct() <= COLLISION_CAP_PCT;
					let solid = dial.kept(params).is_some_and(|(a, b)| (a..=b).contains(&v));
					assert_eq!(keeps, solid, "{name}: {} at {v}", dial.label());
				}
			}
		}
	}

	#[test]
	fn the_title_names_the_first_limit_broken() {
		assert_eq!(verdict(&preset("calm").evaluate()).0, "The retry model holds");
		assert_eq!(verdict(&preset("default").evaluate()).0, "14.2% of retries collide");
		let slow = Dial::Backoff.with(preset("calm"), 1000).evaluate();
		assert!(verdict(&slow).0.starts_with("Recovery takes "));
	}

	#[test]
	fn the_explanations_claim_only_what_the_model_does() {
		let (storm, calm) = (preset("storm"), preset("calm"));
		assert!(!storm.evaluate().breaker_healthy);
		let spread = Dial::Jitter.with(storm, calm.jitter_pct);
		assert!(spread.collision_pct() > COLLISION_CAP_PCT);
		assert!(calm.evaluate().probes.iter().all(|p| p.passed));
		// Run's: the first plan retried without jitter.
		let fixed = Dial::Jitter.with(preset("default"), 0);
		assert!(!fixed.evaluate().breaker_healthy);
	}
}
