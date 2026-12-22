//! Child transcripts on the host's agent tray. A card opens
//! the full conversation directly; the ACP session stays on the parent.

use serde_json::Value;
use aiden_sdk::ui::{self, Actions, Node};

use super::dock::Action;
use crate::{
	model::ToolStatus,
	msg::Msg,
	transcript::{Observed, Transcript},
};

/// The host owns selection and folds the finished tray down to dots.
pub(super) fn node(transcript: &Transcript, now: u64) -> Node<Msg> {
	let mut agents: Vec<_> = transcript.observed().collect();
	agents.sort_by_key(|a| match a.tool.status {
		ToolStatus::Error => 0,
		ToolStatus::Running | ToolStatus::Pending => 1,
		ToolStatus::Done => 2,
		ToolStatus::Cancelled => 3,
	});
	let quiet = agents
		.iter()
		.all(|a| matches!(a.tool.status, ToolStatus::Done | ToolStatus::Cancelled));
	ui::col()
		.key("tray")
		.role("omp.tray")
		.prop("quiet", quiet)
		.prop("hub", true)
		.prop("readonly", true)
		.on_action("agents.open", Msg::Dock(Action::Agents))
		.on_action_with("tray.open", |a| {
			let name = a.value.as_ref().and_then(Value::as_str).unwrap_or_default();
			Msg::Dock(Action::Focus(name.to_owned()))
		})
		.children(agents.into_iter().map(|a| card(a, now)))
		.into()
}

fn card(agent: Observed<'_>, now: u64) -> Node<Msg> {
	let tool = agent.tool;
	let (status, tone) = match tool.status {
		ToolStatus::Running => ("running", "accent"),
		ToolStatus::Pending => ("queued", "muted"),
		ToolStatus::Done => ("done", "success"),
		ToolStatus::Error => ("failed", "error"),
		ToolStatus::Cancelled => ("stopped", "warning"),
	};
	let age = tool
		.took
		.unwrap_or_else(|| now.saturating_sub(tool.started));
	let mut time = ui::elapsed()
		.key("time")
		.role("omp.tray.time")
		.format("short")
		.age(i64::try_from(age).unwrap_or(i64::MAX));
	if let Some(took) = tool.took {
		time = time.stopped(took);
	}
	let mut head = ui::row()
		.key("head")
		.role("omp.tray.head")
		.align("center")
		.gap("xs")
		.child(
			ui::text(agent.name)
				.key("name")
				.role("omp.tray.name")
				.grow(1.0)
				.wrap("none")
				.truncate("end"),
		)
		.child(time);
	let tools = agent.tools();
	if tools > 0 {
		head = head.child(
			ui::row()
				.key("tools")
				.role("omp.tray.tools")
				.align("center")
				.child(ui::text(format!("/{tools}")).key("n").wrap("none"))
				.child(ui::icon("gear").key("icon").tone("muted")),
		);
	}
	let activity = agent.activity().trim().lines().next().unwrap_or_default();
	let activity = &activity[..activity.floor_char_boundary(240)];
	let doing = match tool.note {
		Some("disconnected") => aiden_i18n::tr!("transcript.disconnected"),
		Some("needs input") => aiden_i18n::tr!("transcript.needs_input"),
		_ => activity.into(),
	};
	let mut card = ui::col()
		.key(tool.id.as_str())
		.role("omp.tray.card")
		.prop("item", "agent")
		.prop("ref", agent.name)
		.prop("status", status)
		.prop("look", false)
		.tone(tone)
		.aria(format!("{}, {status}, {doing}", agent.name))
		.child(head)
		.child(
			ui::text(doing.into_owned())
				.key("doing")
				.role("omp.tray.doing")
				.wrap("none")
				.truncate("end"),
		);
	if let Some(model) = tool
		.raw_input
		.as_ref()
		.and_then(|i| i.get("Model").or_else(|| i.get("model")))
		.and_then(Value::as_str)
	{
		card = card.child(
			ui::row().key("meta").role("omp.tray.meta").child(
				ui::text(model)
					.key("model")
					.role("omp.tray.model")
					.wrap("none")
					.truncate("end"),
			),
		);
	}
	card.into()
}

/// The read-only caption replaces the draft and send controls. The tray's
/// MAIN bar dispatches the same exit as the header and Escape.
pub(super) fn header(agent: Observed<'_>) -> Node<Msg> {
	ui::row()
		.key("focus")
		.role("omp.composer.focus")
		.gap("xs")
		.align("center")
		.child(ui::icon("eye").key("eye"))
		.child(
			ui::row()
				.key("task")
				.align("center")
				.gap("xs")
				.on_click(Msg::Dock(Action::Task(agent.tool.id.clone())))
				.child(
					ui::text(aiden_i18n::tr!("view_tools_agents.task").into_owned())
						.key("label")
						.wrap("none"),
				)
				.child(ui::icon("chevron-right").key("arrow").tone("muted")),
		)
		.child(
			ui::text(agent.name)
				.key("agent")
				.role("omp.composer.agent")
				.wrap("none")
				.truncate("end"),
		)
		.child(
			ui::text(aiden_i18n::tr!("view_dock.read_only").into_owned())
				.key("mode")
				.wrap("none"),
		)
		.child(
			ui::row()
				.key("exit")
				.role("omp.composer.exit")
				.gap("xs")
				.align("center")
				.actions(Actions::new().click("focus:Main"))
				.on_click(Msg::Dock(Action::Back))
				.child(ui::kbd(["escape"]).key("key"))
				.child(ui::text(aiden_i18n::tr!("overlays_auth.back").into_owned()).key("back")),
		)
		.into()
}
