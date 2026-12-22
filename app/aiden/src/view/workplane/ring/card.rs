//! A subagent's card on its sheet's ring: a sheet in small, worn like the
//! sheets on the plane ([`super::super::chrome`]'s classes): its kind and
//! task on top, what it was asked, what it runs now and its latest tool
//! events in the body, its activity and tool count at the foot, and the fog,
//! glint and scan lines its place on the ring and its run play on.

use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, RetainedComponent, Tag, ui};

use super::discover::Found;

/// A subagent's card handle on its sheet's ring (`section.wp-card`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Card {
	/// `section.wp-card`, a child of the stage beside the panes.
	pub root: NodeId,
}

/// Retained component driving a subagent ring card's DOM.
struct RingCard;

impl RetainedComponent for RingCard {
	type Action = std::convert::Infallible;
	type Props<'a> = Option<Found>;
	type State = Option<Found>;

	fn mount(doc: &mut Document, parent: NodeId, props: Option<Found>) -> (NodeId, Option<Found>) {
		let root = doc.create(Tag::Section);
		doc.append(parent, root);
		(root, props)
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut Option<Found>, props: Option<Found>) {
		*state = props;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut Option<Found>) {
		let live = state.as_ref().is_some_and(Found::live);
		let failed = state.as_ref().is_some_and(|f| f.status == "failed");
		ui!(patch doc, root =>
			<section class="wp-card" class:live={live} class:failed={failed} aria-hidden="true" memo={state.clone()}>
				<div class="wp-scan t"/>
				<div class="wp-head">
					<i class="dot"/>
					<span class="kind">{tr!("stage.workplane_ring.subagent")}</span>
					<span class="title">
						{state.as_ref().map(|f| if f.task.is_empty() { f.name.as_str() } else { f.task.as_str() })}
					</span>
					<span class="grow"/>
					<span class="time">{state.as_ref().and_then(|f| f.ms).map(secs)}</span>
				</div>
				<div class="wp-body">
					<div class="wp-ask">
						{state.as_ref().map(|f| f.assignment.as_deref().unwrap_or(f.task.as_str()))}
					</div>
					<div class="wp-now">
						if let Some(found) = state.as_ref()
							&& let Some((tool, intent)) = found.tool.as_ref().filter(|_| live)
						{
							<span class="tool">{tool.as_str()}</span>
							<span class="intent">{intent.as_str()}</span>
						}
					</div>
					<div class="wp-evs">
						if let Some(found) = state.as_ref() {
							for (i, (ev_state, tool, target)) in found.events.iter().enumerate(), key = i {
								<div class={format!("wp-ev {ev_state}")}>
									<i class="mark"/>
									<span class="tool">{tool.as_str()}</span>
									<span class="target">{target.as_str()}</span>
								</div>
							}
						}
					</div>
				</div>
				<div class="wp-foot">
					<i class="spin"/>
					<span class="act">{state.as_ref().map(activity)}</span>
					<span class="n">
						{state.as_ref().and_then(|f| f.tools).map(|count| tr!("stage.workplane_ring.tools", count = count))}
					</span>
				</div>
				<div class="wp-fog"/>
				<div class="wp-glint"/>
				<div class="wp-scan b"/>
			</section>
		);
	}
}

impl Card {
	/// Builds a card in `stage`, for now out of sight until its ring places
	/// it.
	pub fn mount(ui: &mut Document, stage: NodeId) -> Self {
		Self { root: ui.mount_component::<RingCard>(stage, None) }
	}

	/// Shows what `found` says of its subagent.
	pub fn fill(&self, ui: &mut Document, found: &Found) {
		ui.patch_component::<RingCard>(self.root, Some(found.clone()));
	}
}

/// What a card's foot says its subagent does: the tool it runs and what
/// for, or how its run ended and how long it took.
fn activity(found: &Found) -> String {
	let took = found.ms.map_or_default(secs);
	match found.status.as_str() {
		"running" => found.tool.as_ref().map_or_else(
			|| tr!("stage.workplane_ring.working").into_owned(),
			|(tool, intent)| {
				if intent.is_empty() {
					tool.clone()
				} else {
					intent.clone()
				}
			},
		),
		"pending" => tr!("stage.workplane_ring.starting").into_owned(),
		"done" => tr!("stage.workplane_ring.done", time = took),
		"failed" => tr!("stage.workplane_ring.failed", time = took),
		_ => tr!("stage.workplane_ring.stopped").into_owned(),
	}
}

/// `ms` as seconds with a tenth (`4.1s`).
fn secs(ms: f64) -> String {
	tr!("stage.workplane_ring.seconds", value = format!("{:.1}", ms.max(0.0) / 1000.0))
}
