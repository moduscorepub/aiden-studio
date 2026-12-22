//! Native 4-Bucket Team Workspace (`aidlcx-team-sync`):
//! Action-first Squad Action Queue, safe default Peek, 1-click Atomic Unit Checkout
//! with expected_epoch fencing, dirty-code confirmation guard on Take Over,
//! conflict branch preservation, and Role-Lensed copy.

use aiden_aidlcx_view::{QueueBucket, RoleLens};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{StudioAction, StudioSurface};
use crate::view::Aiden;

pub(super) fn render(app: &mut Aiden, panel_root: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let tw = &snap.team_workspace;
	let attn = tw.attention;
	let lens = s.lens;
	let selected_id = s.selected_intent_id.clone();
	let pending_takeover = s.pending_takeover.clone();
	let last_checkout = s.last_checkout.clone();
	let banner = s.status_banner.clone();

	let buckets: Vec<(QueueBucket, Vec<_>)> = QueueBucket::ALL
		.into_iter()
		.map(|b| {
			let items = tw
				.intents
				.iter()
				.filter(|c| c.queue_bucket == b)
				.cloned()
				.collect::<Vec<_>>();
			(b, items)
		})
		.collect();

	let doc = &mut app.ui;
	ui!(patch doc, panel_root =>
		<div class="ad-pane" hidden={false}>
			<div class="ad-body">
				<div class="ad-page-hd">
					<div class="ad-title-col">
						<span class="ad-eyebrow">
							<i:users/>
							<span>"AIDLCx Team Workspace · 4-Bucket Squad Action Queue"</span>
						</span>
						<div class="ad-h1">"Portable Multi-Engineer Intents & Atomic Unit Checkout"</div>
						<div class="ad-sub">
							"Zero-port stdio sync over Git event shards. Default click is safe Peek; Claim Unit attaches linked worktrees with monotonic epoch fencing."
						</div>
					</div>
					<div class="ad-hd-actions">
						<div class="ad-seg" role="tablist" aria-label="Team Lens">
							<button class="ad-seg-btn" class:on={lens == RoleLens::Business} type="button"
								on:click={StudioAction::SetLens(RoleLens::Business)}>"Business"</button>
							<button class="ad-seg-btn" class:on={lens == RoleLens::Architecture} type="button"
								on:click={StudioAction::SetLens(RoleLens::Architecture)}>"Architecture"</button>
							<button class="ad-seg-btn" class:on={lens == RoleLens::Engineering} type="button"
								on:click={StudioAction::SetLens(RoleLens::Engineering)}>"Engineering"</button>
						</div>
						<button class="ad-btn primary" type="button" on:click={StudioAction::SyncTeam}>
							<i:refresh/><span>"Sync Team (stdio)"</span>
						</button>
						<button class="ad-btn" type="button" on:click={StudioAction::SetSurface(StudioSurface::WorkplaneDeck)}>
							<i:layers/><span>"Spatial Workplane"</span>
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

				if let Some(target_id) = pending_takeover {
					<div class="ad-notice warn">
						<span>
							{format!(
								"Dirty-Code Guard: '{target_id}' reports uncommitted local edits in another worktree. Proceed only after verifying WIP ref safety."
							)}
						</span>
						<div class="ad-row">
							<button class="ad-btn sm danger" type="button"
								on:click={StudioAction::ConfirmTakeover(target_id)}>
								"Confirm Take Over"
							</button>
							<button class="ad-btn sm" type="button" on:click={StudioAction::DismissBanner}>
								"Keep Safe Peek"
							</button>
						</div>
					</div>
				}

				if let Some(plan) = last_checkout {
					<div class="ad-notice ok">
						<span>
							{format!(
								"Active Atomic Unit Checkout · {} / {} · epoch {} · worktree: {} · repos: [{}] · agent: {}",
								plan.intent_id,
								plan.unit_id,
								plan.new_epoch,
								plan.worktree_path,
								plan.linked_repos.join(", "),
								plan.agent_command
							)}
						</span>
						<button class="ad-btn sm" type="button" on:click={StudioAction::SetSurface(StudioSurface::WorkplaneDeck)}>
							"Inspect Flight Deck"
						</button>
					</div>
				}

				<div class="ad-kpi-strip">
					<div class="ad-kpi">
						<span class="ad-kpi-val">{attn.open_gates.to_string()}</span>
						<span class="ad-kpi-lbl">"Open Formal Gates"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{attn.open_questions.to_string()}</span>
						<span class="ad-kpi-lbl">"Open Questions"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{attn.handoffs_ready.to_string()}</span>
						<span class="ad-kpi-lbl">"Ready for Handoff"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{attn.unclaimed_units.to_string()}</span>
						<span class="ad-kpi-lbl">"Unclaimed Units"</span>
					</div>
					<div class="ad-kpi">
						<span class="ad-kpi-val">{attn.conflicts.to_string()}</span>
						<span class="ad-kpi-lbl">"Conflict Branches"</span>
					</div>
				</div>

				<div class="ad-bucket-grid">
					for (bucket, cards) in buckets, key = bucket.title() {
						<div class="ad-card">
							<div class="ad-card-hd">
								<span class="ad-card-title">
									<i:branch/>
									<span>{bucket.title()}</span>
								</span>
								<span class="ad-chip blue">{format!("{} intent(s)", cards.len())}</span>
							</div>

							if cards.is_empty() {
								<div class="ad-card-muted">
									<span class="ad-sub">"No intents waiting in this bucket."</span>
								</div>
							}

							for card in cards, key = card.intent_id.clone() {
								<div class="ad-intent-card"
									class:selected={selected_id.as_deref() == Some(card.intent_id.as_str())}>
									<div class="ad-row-between">
										<span class="ad-opt-label">{card.title.clone()}</span>
										<div class="ad-row">
											<span class="ad-chip blue">{card.scope.as_str()}</span>
											<span class="ad-chip">{format!("{} {}", card.phase.label(), card.stage)}</span>
											<span class="ad-mono">{format!("ep:{}", card.epoch)}</span>
										</div>
									</div>

									<div class="ad-sub">{card.role_copy.for_lens(lens).to_owned()}</div>

									<div class="ad-row">
										<span class="ad-mono">{format!("sha:{}", card.contract_digest_short)}</span>
										if let Some(owner) = &card.owner {
											<span class="ad-chip">{format!("Owner: {owner}")}</span>
										}
										if card.dirty_code_warning {
											<span class="ad-chip warn">"Dirty Local Edits"</span>
										}
										if card.unresolved_conflict_count > 0 {
											<span class="ad-chip bad">
												{format!("{} intent-conflict/* preserved", card.unresolved_conflict_count)}
											</span>
										}
									</div>

									for u in card.units.clone(), key = format!("{}-{}", card.intent_id, u.unit_id) {
										<div class="ad-unit-mini">
											<div class="ad-row">
												<span class="ad-chip blue">{u.unit_id.clone()}</span>
												<span>{u.title.clone()}</span>
												<span class="ad-mono">{format!("ep:{}", u.epoch)}</span>
											</div>
											<div class="ad-row">
												<span class={match u.status.as_str() {
													"completed" => "ad-chip ok",
													"claimed" => "ad-chip blue",
													_ => "ad-chip gold",
												}}>{u.status.clone()}</span>
												if u.status == "unclaimed" || u.status == "handed_off" {
													<button class="ad-btn sm primary" type="button"
														on:click={StudioAction::ClaimUnit {
															intent_id: card.intent_id.clone(),
															unit_id:   u.unit_id.clone(),
														}}>
														<i:rocket/><span>"Claim Unit"</span>
													</button>
												}
											</div>
										</div>
									}

									<div class="ad-row">
										<button class="ad-btn sm" type="button"
											on:click={StudioAction::SelectIntent(card.intent_id.clone())}>
											<i:eye/><span>"Peek"</span>
										</button>
										if card.lifecycle_status != "completed" {
											<button class="ad-btn sm" type="button"
												on:click={StudioAction::RequestTakeover(card.intent_id.clone())}>
												"Take Over"
											</button>
											<button class="ad-btn sm" type="button"
												on:click={StudioAction::HandoffIntent(card.intent_id.clone())}>
												"Handoff"
											</button>
										} else {
											<button class="ad-btn sm gold" type="button"
												on:click={StudioAction::ForkIntent(card.intent_id.clone())}>
												"Fork Precedent"
											</button>
										}
									</div>
								</div>
							}
						</div>
					}
				</div>
			</div>
		</div>
	);
}
