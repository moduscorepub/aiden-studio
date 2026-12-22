//! The fleet's status grammar: five states, one shape and word each.
//!
//! Everything running on the user's behalf (an agent, a background job) is
//! in one of five states, drawn the same wherever it shows (the tray's
//! cards, the Tape's lanes, an agent row and its thread, a mention chip, a
//! receipt) as a shape and a word, color adding meaning: ▲ failed,
//! ○ queued, ● running, ✓ done, ■ stopped.
//!
//! The shape is `i.sf-fg[data-g=<state>]` ([`glyph`], [`shape`]), drawn by
//! `omp-fleet.css` in CSS so it reads the same in any face, in the color of
//! the nearest `[data-status]` that sheet colors (`--fleet-c`, its word's
//! ink `--fleet-ink`), else its own state's. The wire's `status` is
//! [`Status::parse`]; an agent row's (`pending`, `aborted`, …) is
//! [`Status::of_agent`].

use std::borrow::Cow;

use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, Tag};

/// A fleet item's state (`TspTrayStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Status {
	/// Its last run failed.
	Failed,
	/// Waits to start.
	Queued,
	/// Runs.
	#[default]
	Running,
	/// Finished.
	Done,
	/// Killed, cancelled or aborted.
	Stopped,
}

impl Status {
	/// Every state, most urgent first: the order the counts list them in.
	pub const ALL: [Self; 5] =
		[Self::Failed, Self::Queued, Self::Running, Self::Done, Self::Stopped];

	/// The wire's value; anything unknown runs.
	#[must_use]
	pub fn parse(s: &str) -> Self {
		Self::known(s).unwrap_or_default()
	}

	/// The wire's value, `None` for one it does not name.
	#[must_use]
	pub fn known(s: &str) -> Option<Self> {
		Some(match s {
			"failed" => Self::Failed,
			"queued" => Self::Queued,
			"running" => Self::Running,
			"done" => Self::Done,
			"stopped" => Self::Stopped,
			_ => return None,
		})
	}

	/// The state an agent row's `status` reads as; `None` for one at rest
	/// (`idle`, `parked`).
	#[must_use]
	pub fn of_agent(status: &str) -> Option<Self> {
		Some(match status {
			"pending" => Self::Queued,
			"running" => Self::Running,
			"done" => Self::Done,
			"failed" => Self::Failed,
			"aborted" => Self::Stopped,
			_ => return None,
		})
	}

	/// Its wire name, which `data-status` and `data-g` carry.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Failed => "failed",
			Self::Queued => "queued",
			Self::Running => "running",
			Self::Done => "done",
			Self::Stopped => "stopped",
		}
	}

	/// Its word (`failed`).
	#[must_use]
	pub fn word(self) -> Cow<'static, str> {
		match self {
			Self::Failed => tr!("fleet.failed"),
			Self::Queued => tr!("fleet.queued"),
			Self::Running => tr!("fleet.running"),
			Self::Done => tr!("fleet.done"),
			Self::Stopped => tr!("fleet.stopped"),
		}
	}
}

/// Appends the shape of `status` to `parent` (see the module docs).
pub fn glyph(ui: &mut Document, parent: NodeId, status: Status) -> NodeId {
	let g = ui.create(Tag::I);
	ui.add_class(g, "sf-fg");
	ui.set_attr(g, "aria-hidden", "true");
	shape(ui, g, status);
	ui.append(parent, g);
	g
}

/// Gives glyph `g` ([`glyph`]) the shape of `status`.
pub fn shape(ui: &mut Document, g: NodeId, status: Status) {
	ui.set_attr(g, "data-g", status.name());
}
