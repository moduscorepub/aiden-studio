//! Workplane: how many units are done is the title. The units stand in columns,
//! each right of everything it waits for, with wires between them; under each
//! are the four agents that watch it and what the reader can do with it.

use std::fmt::Write as _;

use aiden_aidlcx_view::{QuotedArtifact, QuotedSourceKind, UnitDagNode};
use aiden_ui::{NodeId, ui};

use super::{
	StudioAction,
	page::{self, Dot},
	team::{is_free, unit_dot, unit_note},
};
use crate::view::Aiden;

/// The height one unit takes in its column, which the wires are drawn to
/// (`.pg-unit`).
const PITCH: f32 = 236.0;
/// The middle of a unit's title line, from the unit's top.
const MID: f32 = 10.0;
/// The room between two columns, which the wires cross (`.pg-wires`).
const GAP: f32 = 64.0;

/// The units in columns, every one right of all it waits for.
fn columns(nodes: &[UnitDagNode]) -> Vec<Vec<usize>> {
	let at = |id: &String| nodes.iter().position(|n| n.unit_id == *id);
	// A unit's depth is the longest chain of units before it. A pass settles at
	// least one more unit, so as many passes as units do (and a cycle ends).
	let mut depth = vec![0usize; nodes.len()];
	for _ in 0..nodes.len() {
		for (i, node) in nodes.iter().enumerate() {
			let after = node
				.depends_on
				.iter()
				.filter_map(at)
				.map(|d| depth[d] + 1)
				.max();
			depth[i] = after.unwrap_or(0).min(nodes.len());
		}
	}
	let mut cols: Vec<Vec<usize>> = Vec::new();
	for (i, &d) in depth.iter().enumerate() {
		if cols.len() <= d {
			cols.resize(d + 1, Vec::new());
		}
		cols[d].push(i);
	}
	cols.retain(|col| !col.is_empty());
	cols
}

/// The strokes from one column's units to those in the next waiting for them.
fn wires(nodes: &[UnitDagNode], from: &[usize], to: &[usize]) -> String {
	let y = |row: usize| (row as f32).mul_add(PITCH, MID);
	let bend = GAP / 2.0;
	let mut path = String::new();
	for (row, &i) in to.iter().enumerate() {
		for (up, &d) in from.iter().enumerate() {
			if nodes[i].depends_on.contains(&nodes[d].unit_id) {
				let (y0, y1) = (y(up), y(row));
				let _ = write!(path, "M0 {y0}C{bend} {y0} {bend} {y1} {GAP} {y1}");
			}
		}
	}
	path
}

/// An agent by what it does.
fn agent_name(role: &str) -> &str {
	match role {
		"Coding Harness" => "Harness",
		"Cross-Model Reviewer" => "Reviewer",
		"Continuous Advisor" => "Advisor",
		"project-checks" => "Checks",
		other => other,
	}
}

fn agent_word(state: &str) -> String {
	match state {
		"standby" => String::from("Standing by"),
		"dirty" => String::from("Uncommitted files"),
		other => page::sentence(other),
	}
}

struct Unit {
	id:     String,
	title:  String,
	dot:    Dot,
	note:   String,
	/// `(who, what it is doing, whether that is happening now)`.
	agents: Vec<(String, String, bool)>,
	/// A unit in the next column waits for it.
	wired:  bool,
	free:   bool,
	pin:    QuotedArtifact,
}

struct Lane {
	/// What joins it to the column before it.
	wires: String,
	units: Vec<Unit>,
}

pub(super) fn render(app: &mut Aiden, pane: NodeId) {
	let s = &app.studio;
	let snap = &s.snapshot;
	let nodes = &snap.unit_dag;
	let intent_id = snap.active_intent_id.clone().unwrap_or_default();
	let done = |id: &str| {
		nodes
			.iter()
			.any(|n| n.unit_id == id && n.status == "completed")
	};
	let waits = |node: &UnitDagNode| -> Vec<String> {
		node
			.depends_on
			.iter()
			.filter(|id| !done(id))
			.cloned()
			.collect()
	};
	let finished = nodes.iter().filter(|n| n.status == "completed").count();
	let title = match (nodes.len(), finished) {
		(0, _) => String::from("No units yet"),
		(all, done) if all == done => String::from("Every unit is done"),
		(all, 1) => format!("1 of {all} units is done"),
		(all, done) => format!("{done} of {all} units are done"),
	};
	let next: Vec<&str> = nodes
		.iter()
		.filter(|n| is_free(&n.status) && waits(n).is_empty())
		.map(|n| n.unit_id.as_str())
		.collect();
	let mut say = Vec::new();
	if nodes.is_empty() {
		say.push(String::from("They appear once the plan reaches Construction."));
	} else if !next.is_empty() {
		say.push(format!(
			"{} {} next.",
			page::list(&next),
			if next.len() == 1 { "is" } else { "are" }
		));
	}
	// Every unit waits on the same gate, so the page says it once.
	if nodes.iter().any(|n| n.blocked_gate.is_some()) {
		say.push(String::from("The spec still needs a second signature."));
	}
	let say = say.join(" ");

	let cols = columns(nodes);
	let tallest = cols.iter().map(Vec::len).max().unwrap_or(0) as f32 * PITCH;
	let card = s.active_card();
	let lanes: Vec<Lane> = cols
		.iter()
		.enumerate()
		.map(|(n, col)| Lane {
			wires: if n == 0 {
				String::new()
			} else {
				wires(nodes, &cols[n - 1], col)
			},
			units: col
				.iter()
				.map(|&i| {
					let node = &nodes[i];
					let free = is_free(&node.status);
					let held = card.and_then(|c| c.units.iter().find(|u| u.unit_id == node.unit_id));
					let left = waits(node);
					let left: Vec<&str> = left.iter().map(String::as_str).collect();
					Unit {
						id: node.unit_id.clone(),
						title: page::whole(&node.title),
						dot: unit_dot(&node.status),
						note: if !free {
							held.map_or_else(
								|| page::join(&[node.owner.as_deref().map_or("", page::person)]),
								unit_note,
							)
						} else if left.is_empty() {
							String::from("Free")
						} else {
							format!("Free, after {}", page::list(&left))
						},
						agents: node
							.ring_agents
							.iter()
							.map(|(role, state)| {
								(
									agent_name(role).to_owned(),
									agent_word(state),
									matches!(state.as_str(), "working" | "dirty"),
								)
							})
							.collect(),
						wired: cols.get(n + 1).is_some_and(|after| {
							after
								.iter()
								.any(|&a| nodes[a].depends_on.contains(&node.unit_id))
						}),
						free,
						pin: QuotedArtifact {
							kind:       QuotedSourceKind::UnitNode,
							reference:  format!(
								"aidlcx/active/{intent_id}/construction/units/{}",
								node.unit_id
							),
							line_start: None,
							line_end:   None,
							label:      format!("{}, {}", node.unit_id, node.title),
							excerpt:    node.wing_summary.clone(),
							entity_tag: s.active_entity.clone(),
						},
					}
				})
				.collect(),
		})
		.collect();

	let doc = &mut app.ui;
	ui!(patch doc, pane =>
		<div class="pg">
			<div class="pg-in">
				<div class="pg-tools">
					<button class="btn quiet sm" type="button" on:click={StudioAction::OpenRealWorkplane}>"Open the canvas"</button>
				</div>
				<p class="pg-of">{snap.active_intent_title.as_str()}</p>
				<header class="pg-head">
					<h1 class="pg-h">{title}</h1>
					if !say.is_empty() { <p class="pg-say">{say}</p> }
				</header>
				<div class="pg-graph">
					for (n, lane) in lanes.into_iter().enumerate(), key = n {
						<div class="pg-lane">
							if n > 0 {
								<svg class="pg-wires" viewBox={format!("0 0 {GAP} {tallest}")} width={GAP} height={tallest} aria-hidden="true"><path d={lane.wires}/></svg>
							}
							<div class="pg-stack">
								for u in lane.units, key = u.id.clone() {
									<div class="pg-unit">
										<div class="pg-unit-h">
											<span class="pg-mark"><span class={u.dot.class()} role="img" aria-label={u.dot.label()}/></span>
											<span class="pg-t"><span class="pg-no">{u.id.as_str()}</span>{u.title}</span>
											if u.wired { <span class="pg-wire" aria-hidden="true"/> }
										</div>
										<p class="pg-dim">{u.note}</p>
										<dl class="pg-agents">
											for (who, doing, now) in u.agents, key = who.clone() {
												<div class:now={now}><dt>{who}</dt><dd>{doing}</dd></div>
											}
										</dl>
										<div class="pg-acts">
											if u.free {
												<button class="btn sm" type="button" on:click={StudioAction::ClaimUnit {
													intent_id: intent_id.clone(),
													unit_id:   u.id.clone(),
												}}>"Claim"</button>
											}
											<button class="btn quiet sm" type="button" on:click={StudioAction::PinArtifact(u.pin)}>"Pin to Run"</button>
										</div>
									</div>
								}
							</div>
						</div>
					}
				</div>
			</div>
		</div>
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn unit(id: &str, after: &[&str]) -> UnitDagNode {
		UnitDagNode {
			unit_id:      id.to_owned(),
			title:        String::new(),
			status:       String::from("unclaimed"),
			owner:        None,
			depends_on:   after.iter().map(|&d| d.to_owned()).collect(),
			ring_agents:  Vec::new(),
			wing_summary: String::new(),
			blocked_gate: None,
		}
	}

	#[test]
	fn a_unit_stands_right_of_everything_it_waits_for() {
		// Listed out of order, with a unit the projection never saw.
		let nodes = [
			unit("U4", &["U2", "U3"]),
			unit("U2", &["U1"]),
			unit("U1", &["gone"]),
			unit("U3", &["U1"]),
		];
		let cols = columns(&nodes);
		let ids: Vec<Vec<&str>> = cols
			.iter()
			.map(|col| col.iter().map(|&i| nodes[i].unit_id.as_str()).collect())
			.collect();
		assert_eq!(ids, [vec!["U1"], vec!["U2", "U3"], vec!["U4"]]);
		// Two units wait for U1, and U4 waits for both of them.
		for pair in cols.windows(2) {
			assert_eq!(wires(&nodes, &pair[0], &pair[1]).matches('M').count(), 2);
		}
	}

	#[test]
	fn units_waiting_for_each_other_are_all_still_shown() {
		let cols = columns(&[unit("U1", &["U2"]), unit("U2", &["U1"])]);
		assert_eq!(cols.iter().map(Vec::len).sum::<usize>(), 2);
	}
}
