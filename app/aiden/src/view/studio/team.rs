//! Team: how many units are free is the title. Under it the work this window
//! follows, with its units and what can be done with it, beside the rest of
//! the squad's. Pressing another brings it here: a look claims nothing.

use std::path::Path;

use aiden_aidlcx_view::{TeamIntentCard, TeamUnitSummary};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{
	StudioAction,
	page::{self, Dot, Fold},
};
use crate::view::Aiden;

/// Free to claim: nobody holds it, or its owner handed it over.
pub(super) fn is_free(status: &str) -> bool {
	matches!(status, "unclaimed" | "handed_off")
}

/// How a unit stands.
pub(super) fn unit_dot(status: &str) -> Dot {
	match status {
		"completed" => Dot::Done,
		"blocked" => Dot::Stop,
		status if is_free(status) => Dot::Open,
		_ => Dot::Live,
	}
}

/// Who holds a unit and what is left in it; nothing for a free one.
pub(super) fn unit_note(u: &TeamUnitSummary) -> String {
	if is_free(&u.status) {
		return String::new();
	}
	let state = match u.status.as_str() {
		"completed" => "Done",
		"in_review" => "In review",
		"blocked" => "Blocked",
		_ => "",
	};
	let left = if u.dirty_local_changes {
		format!("{} uncommitted", page::count(u.dirty_file_count, "file", "files"))
	} else {
		String::new()
	};
	page::join(&[state, u.owner.as_deref().map_or("", page::person), &left])
}

/// How an intent stands, and whether that is a conflict.
pub(super) fn standing(card: &TeamIntentCard) -> (String, bool) {
	let owner = card.owner.as_deref().map_or("nobody", page::person);
	let conflicts = card.unresolved_conflict_count;
	if conflicts > 0 {
		return (format!("{}, {owner}", page::count(conflicts, "conflict", "conflicts")), true);
	}
	let text = match card.lifecycle_status.as_str() {
		"completed" | "archived" => format!("Done, {owner}"),
		"handed_off" => format!("Ready to pick up from {owner}"),
		_ if card.gates.iter().any(|g| g.status == "open") => {
			format!("Needs a second signature, {owner}")
		},
		_ => format!("In {}, {owner}", card.phase.label()),
	};
	(text, false)
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let intents = &s.snapshot.team_workspace.intents;
	let free = s.snapshot.team_workspace.attention.unclaimed_units;
	let title = if intents.is_empty() {
		String::from("No work here yet")
	} else if free == 0 {
		String::from("Every unit is taken")
	} else {
		format!("{} free", page::count(free, "unit is", "units are"))
	};
	let mine = intents
		.iter()
		.find(|c| Some(&c.intent_id) == s.selected_intent_id.as_ref())
		.or_else(|| intents.first());
	let others: Vec<&TeamIntentCard> = intents
		.iter()
		.filter(|c| mine.is_some_and(|m| m.intent_id != c.intent_id))
		.collect();
	let taking = mine.is_some_and(|c| s.pending_takeover.as_ref() == Some(&c.intent_id));

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools">
					<button class="btn quiet sm" type="button" on:click={StudioAction::SyncTeam}><i:refresh/><span>"Sync"</span></button>
				</div>
				<header class="pg-head">
					<h1 class="pg-h">{title}</h1>
					if intents.is_empty() {
						<p class="pg-say">"It appears once someone on the team publishes an intent to this workspace."</p>
					}
				</header>
				if let Some(card) = mine {
					<div class="pg-cols pg-wide">
						<section>
							<p class="pg-h2">{card.title.as_str()}</p>
							<p class="pg-dim" class:stop={standing(card).1}>{standing(card).0}</p>
							<div class="pg-units" role="list">
								for u in &card.units, key = u.unit_id.clone() {
									<div class="pg-item" role="listitem">
										<div class="pg-row" class:past={u.status == "completed"}>
											<span class={unit_dot(&u.status).class()} role="img" aria-label={unit_dot(&u.status).label()}/>
											<span class="pg-t">{u.title.as_str()}</span>
											if is_free(&u.status) {
												<button class="btn sm" type="button" on:click={StudioAction::ClaimUnit {
													intent_id: card.intent_id.clone(),
													unit_id:   u.unit_id.clone(),
												}}>"Claim"</button>
											} else {
												<span class="pg-note">{unit_note(u)}</span>
											}
										</div>
										if let Some(plan) = s.last_checkout.as_ref().filter(|p| p.intent_id == card.intent_id && p.unit_id == u.unit_id) {
											<p class="pg-under">{format!(
												"Planned in {} for the {}, with {}. Nothing is checked out yet.",
												Path::new(&plan.worktree_path)
													.strip_prefix(&s.workspace_dir)
													.unwrap_or_else(|_| Path::new(&plan.worktree_path))
													.display(),
												plan.agent_command,
												plan.linked_repos.join(", ")
											)}</p>
										}
									</div>
								}
							</div>
							if card.units.is_empty() && card.lifecycle_status != "completed" {
								<p class="pg-copy">"It has no units yet. They appear once its plan reaches Construction."</p>
							}
							if taking {
								<p class="pg-copy">"It has uncommitted edits in someone else’s worktree. Taking over leaves them there."</p>
							}
							<div class="pg-acts">
								if card.lifecycle_status == "completed" {
									<button class="btn" type="button" on:click={StudioAction::ForkIntent(card.intent_id.clone())}>"Fork it"</button>
								} else if taking {
									<button class="btn pg-stop" type="button" on:click={StudioAction::ConfirmTakeover(card.intent_id.clone())}>"Take over anyway"</button>
									<button class="btn" type="button" on:click={StudioAction::CancelTakeover}>"Leave it"</button>
								} else {
									<button class="btn" type="button" on:click={StudioAction::RequestTakeover(card.intent_id.clone())}>"Take over"</button>
									if card.lifecycle_status != "handed_off" {
										<button class="btn" type="button" on:click={StudioAction::HandoffIntent(card.intent_id.clone())}>"Hand off"</button>
									}
								}
							</div>
						</section>
						<aside aria-label="Other work">
							for c in others, key = c.intent_id.clone() {
								<button class="pg-other" type="button" on:click={StudioAction::SelectIntent(c.intent_id.clone())}>
									<span class="pg-h2">{c.title.as_str()}</span>
									<span class="pg-dim" class:stop={standing(c).1}>{standing(c).0}</span>
								</button>
							}
						</aside>
					</div>
					<div class="pg-folds">
						<div>{|doc, parent| page::fold(doc, parent, Fold::About, s.opened(Fold::About), "About this work")}</div>
						if s.opened(Fold::About) {
							{|doc, parent| page::about(doc, parent, s.lens, card.role_copy.for_lens(s.lens), &[
								("Scope", page::sentence(card.scope.as_str())),
								("Contract", card.contract_digest_short.clone()),
								("Epoch", card.epoch.to_string()),
								("Repositories", card.repos.join(", ")),
							])}
						}
					</div>
				}
			</div>
		</div>
	);
}
