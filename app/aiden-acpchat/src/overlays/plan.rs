//! The plan sheet for Cursor's blocking `cursor/create_plan`, docked over
//! the composer: the plan's
//! name, overview, markdown and todos (by phase when it has phases). Enter
//! accepts it; typing a reason and Enter asks for a revision; Esc cancels.
//! The answer is a [`cursor::PlanOutcome`].

use serde_json::Value;
use aiden_acp::ext::cursor;
use aiden_sdk::{
	Key, Node,
	ui::{self, ChecklistItem, ItemStatus, Phase},
};

use crate::{
	composer::{Composer, KeyResult},
	history::History,
	msg::Msg,
	overlay::{Action, Button, Effect, Overlay, Step, actions_row, msg},
};

/// One `cursor/create_plan` request on screen.
pub struct PlanSheet {
	/// The agent's name.
	agent:  String,
	/// The JSON-RPC id to answer.
	id:     Value,
	/// The proposed plan.
	plan:   cursor::CreatePlan,
	/// Why the user wants it revised; empty to accept.
	reason: Composer,
}

impl PlanSheet {
	/// The plan sheet's key.
	pub const KEY: &str = "plan";

	/// The sheet for `agent`'s plan request `id`.
	pub fn new(agent: &str, id: Value, plan: cursor::CreatePlan) -> Self {
		Self { agent: agent.to_owned(), id, plan, reason: Composer::new(History::default()) }
	}

	/// Answers with `outcome` and closes.
	fn answer(&self, outcome: &cursor::PlanOutcome) -> Step {
		Step::Finish(Effect::Respond { id: self.id.clone(), result: outcome.to_result() })
	}

	/// The typed reason, when there is one.
	fn reason(&self) -> Option<String> {
		let reason = self.reason.text.trim();
		(!reason.is_empty()).then(|| reason.to_owned())
	}

	/// Enter: accepts, or asks for a revision when a reason is typed.
	fn submit(&self) -> Step {
		match self.reason() {
			Some(reason) => self.answer(&cursor::PlanOutcome::Rejected(Some(reason))),
			None => self.answer(&cursor::PlanOutcome::Accepted),
		}
	}

	/// The todos as checklist phases: the plan's own (titled 'To do' when
	/// phases follow), then each phase's.
	fn phases(&self) -> Vec<Phase> {
		let mut phases = Vec::new();
		if !self.plan.todos.is_empty() {
			let phased = self.plan.phases.iter().any(|p| !p.todos.is_empty());
			phases.push(Phase {
				id:        "todos".into(),
				title:     phased.then(|| aiden_i18n::tr!("overlays_plan.to_do").into_owned().into()),
				items:     items(&self.plan.todos),
				collapsed: None,
			});
		}
		phases.extend(
			self
				.plan
				.phases
				.iter()
				.enumerate()
				.filter(|(_, p)| !p.todos.is_empty())
				.map(|(i, p)| Phase {
					id:        format!("p{i}"),
					title:     Some(phase_title(i, &p.name).into()),
					items:     items(&p.todos),
					collapsed: None,
				}),
		);
		phases
	}
}

/// The header of phase `index` (from 0): its name, or `Phase N` for an
/// unnamed one.
fn phase_title(index: usize, name: &str) -> String {
	let name = name.trim();
	if name.is_empty() {
		aiden_i18n::tr!("overlays_plan.phase", number = index + 1)
	} else {
		name.to_owned()
	}
}

/// The checklist items of `todos`.
fn items(todos: &[cursor::Todo]) -> Vec<ChecklistItem> {
	todos
		.iter()
		.enumerate()
		.map(|(i, t)| ChecklistItem {
			id:     format!("t{i}"),
			text:   t.content.as_str().into(),
			status: Some(match t.status {
				cursor::TodoStatus::Pending => ItemStatus::Pending,
				cursor::TodoStatus::InProgress => ItemStatus::Active,
				cursor::TodoStatus::Completed => ItemStatus::Done,
				cursor::TodoStatus::Cancelled => ItemStatus::Dropped,
			}),
			note:   None,
		})
		.collect()
}

impl Overlay for PlanSheet {
	fn key(&self) -> &str {
		Self::KEY
	}

	fn docked(&self) -> bool {
		true
	}

	fn focus(&self, id: &str) -> Option<String> {
		Some(format!("{id}.body.reason"))
	}

	fn node(&self, _id: &str) -> Node<Msg> {
		let key = Self::KEY;
		let head = if let Some(name) = self.plan.name.as_deref().filter(|n| !n.trim().is_empty()) {
			aiden_i18n::tr!(
				"overlays_plan.proposes_named_plan",
				agent = self.agent.as_str(),
				name = name,
			)
		} else {
			aiden_i18n::tr!("overlays_plan.proposes_a_plan", agent = self.agent.as_str())
		};
		let mut body = ui::col()
			.gap("md")
			.key("body")
			.child(ui::md(head).key("question").role("omp.ask.question"));
		if let Some(overview) = self
			.plan
			.overview
			.as_deref()
			.filter(|o| !o.trim().is_empty())
		{
			body = body.child(
				ui::text(ui::span(overview).style("muted"))
					.key("overview")
					.wrap("word"),
			);
		}
		if !self.plan.plan.trim().is_empty() {
			body = body.child(ui::md(self.plan.plan.as_str()).key("plan"));
		}
		let phases = self.phases();
		if !phases.is_empty() {
			body = body.child(ui::checklist().key("todos").mode("full").phases(phases));
		}
		body = body.child(
			ui::input()
				.key("reason")
				.role("omp.ask.input")
				.text(self.reason.text.as_str())
				.cursor(self.reason.cursor)
				.placeholder(
					aiden_i18n::tr!("overlays_plan.type_what_to_change_to_ask_for_a_revision")
						.into_owned(),
				)
				.on_edit(move |e| msg(key, Action::Edit(e.clone())))
				.on_undo(msg(key, Action::Undo)),
		);
		let revise = aiden_i18n::tr!("overlays_plan.revise");
		let accept = aiden_i18n::tr!("overlays_plan.accept");
		let accept_hint = aiden_i18n::tr!("overlays_plan.enter_type_to_revise");
		let revising = self.reason().is_some();
		ui::col()
			.key(key)
			.role("omp.overlay.ask")
			.child(body)
			.child(actions_row(key, &[
				Button {
					act:     "cancel",
					label:   &aiden_i18n::tr!("overlays_plan.cancel"),
					keys:    &["escape"],
					hint:    "escape",
					primary: false,
				},
				if revising {
					Button {
						act:     "revise",
						label:   &revise,
						keys:    &["enter"],
						hint:    "enter",
						primary: true,
					}
				} else {
					Button {
						act:     "accept",
						label:   &accept,
						keys:    &["enter"],
						hint:    &accept_hint,
						primary: true,
					}
				},
			]))
			.into()
	}

	fn key_press(&mut self, key: &Key) -> Step {
		if key.is("escape") {
			return self.answer(&cursor::PlanOutcome::Cancelled);
		}
		match self.reason.key(key) {
			KeyResult::Submit => self.submit(),
			KeyResult::Handled | KeyResult::Ignored => Step::Stay,
		}
	}

	fn action(&mut self, action: Action) -> Step {
		match action {
			Action::Act(act) => match act.as_str() {
				"accept" => self.answer(&cursor::PlanOutcome::Accepted),
				"revise" => self.answer(&cursor::PlanOutcome::Rejected(self.reason())),
				"cancel" => self.answer(&cursor::PlanOutcome::Cancelled),
				_ => Step::Stay,
			},
			Action::Edit(edit) => {
				self.reason.edit(&edit);
				Step::Stay
			},
			Action::Undo => {
				self.reason.undo();
				Step::Stay
			},
			Action::Select(_) | Action::Activate(_) | Action::Level(_) | Action::Focus(_) => {
				Step::Stay
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	/// A plan with one top-level todo and one phase.
	fn sheet() -> PlanSheet {
		PlanSheet::new("Cursor", json!(9), cursor::CreatePlan {
			tool_call_id: "tc1".into(),
			name:         Some("Migrate".into()),
			overview:     Some("Move to Postgres".into()),
			plan:         "# Steps\n1. Dump\n2. Load".into(),
			todos:        vec![cursor::Todo {
				id:      "a".into(),
				content: "Dump the db".into(),
				status:  cursor::TodoStatus::Pending,
			}],
			phases:       vec![cursor::Phase {
				name:  "Cutover".into(),
				todos: vec![cursor::Todo {
					id:      "b".into(),
					content: "Flip the switch".into(),
					status:  cursor::TodoStatus::InProgress,
				}],
			}],
		})
	}

	/// The result a finished step answers with.
	fn respond(step: Step) -> Value {
		match step {
			Step::Finish(Effect::Respond { id, result }) => {
				assert_eq!(id, json!(9));
				result
			},
			_ => panic!("the sheet answers the request"),
		}
	}

	#[test]
	fn unnamed_phases_are_numbered() {
		let mut sheet = sheet();
		sheet
			.plan
			.phases
			.push(cursor::Phase { name: " ".into(), ..sheet.plan.phases[0].clone() });
		let titles: Vec<_> = sheet.phases().into_iter().map(|p| p.title).collect();
		assert_eq!(titles, [Some("To do".into()), Some("Cutover".into()), Some("Phase 2".into())]);
	}

	#[test]
	fn enter_accepts() {
		assert_eq!(
			respond(sheet().key_press(&Key::named("enter"))),
			cursor::PlanOutcome::Accepted.to_result()
		);
	}

	#[test]
	fn a_typed_reason_and_enter_ask_for_a_revision() {
		let mut sheet = sheet();
		for c in ["n", "o"] {
			let key = Key { name: c.into(), text: Some(c.into()), ..Key::default() };
			assert!(matches!(sheet.key_press(&key), Step::Stay));
		}
		assert_eq!(
			respond(sheet.key_press(&Key::named("enter"))),
			cursor::PlanOutcome::Rejected(Some("no".into())).to_result()
		);
	}

	#[test]
	fn escape_cancels() {
		assert_eq!(
			respond(sheet().key_press(&Key::named("escape"))),
			cursor::PlanOutcome::Cancelled.to_result()
		);
	}

	#[test]
	fn renders_the_plan_and_its_todos_by_phase() {
		let sheet = sheet();
		let phases = sheet.phases();
		assert_eq!(phases.len(), 2);
		assert_eq!(phases[1].title, Some("Cutover".into()));
		assert_eq!(phases[1].items[0].status, Some(ItemStatus::Active));
		let node = format!("{:?}", sheet.node("dock.composer.dialog.plan"));
		assert!(node.contains("# Steps") && node.contains("Move to Postgres"));
	}
}
