//! The URL elicitation sheet (role `omp.overlay.login`, docked over the
//! composer; ← omp's login dialog): the agent asks the user to open a page
//! (an MCP server's OAuth,
//! a device-code sign-in). Aiden opens or copies the link itself; Continue
//! accepts and the sheet waits for `elicitation/complete`.

use serde_json::Value;
use aiden_acp::acp;
use aiden_sdk::{Key, Node, ui};

use crate::{
	msg::Msg,
	overlay::{Action, Effect, Overlay, Step, msg},
};

/// The URL elicitation sheet.
pub struct Link {
	/// The overlay key (per elicitation id).
	key:      String,
	/// The `elicitation/create` request id.
	request:  Value,
	/// The heading.
	head:     String,
	/// The agent's message, when it said one.
	message:  String,
	/// The page to open.
	url:      String,
	/// Continue was pressed: the sheet waits for the browser.
	answered: bool,
}

impl Link {
	/// For `elicitation/create` request `id` in URL mode.
	pub fn new(agent: &str, id: Value, message: String, url: acp::ElicitationUrlMode) -> Self {
		let message = message.trim().to_owned();
		let head = if message.is_empty() || device_code(&message).is_some() {
			aiden_i18n::tr!("overlays_link.sign_in_to", agent = agent)
		} else {
			message.lines().next().unwrap_or_default().to_owned()
		};
		Self {
			key: Self::key_for(&url.elicitation_id.0),
			request: id,
			head,
			message,
			url: url.url,
			answered: false,
		}
	}

	/// The overlay key of the sheet for `elicitation_id`.
	pub fn key_for(elicitation_id: &str) -> String {
		format!("link-{elicitation_id}")
	}

	/// Continue: accepts, then waits.
	fn proceed(&mut self) -> Step {
		if self.answered {
			return Step::Stay;
		}
		self.answered = true;
		Step::Run(self.answer(acp::ElicitationAction::Accept(acp::ElicitationAcceptAction::new())))
	}

	/// Cancel: declines before Continue, else just closes.
	fn cancel(&self) -> Step {
		if self.answered {
			Step::Close
		} else {
			Step::Finish(self.answer(acp::ElicitationAction::Decline))
		}
	}

	/// The effect answering the request with `action`.
	fn answer(&self, action: acp::ElicitationAction) -> Effect {
		Effect::Elicitation {
			id:       self.request.clone(),
			response: acp::CreateElicitationResponse::new(action),
		}
	}

	/// The message's instructions: a device code split out, else the text
	/// below the heading.
	fn instructions(&self) -> Option<Node<Msg>> {
		if let Some((lead, code)) = device_code(&self.message) {
			return Some(
				ui::col()
					.gap("xs")
					.key("code")
					.role("omp.login.step")
					.child(ui::text(lead.trim_end()).key("lead").wrap("word"))
					.child(
						ui::text(ui::span(code).style(""))
							.key("value")
							.role("omp.login.code")
							.title(aiden_i18n::tr!("overlays_link.copy_code").into_owned())
							.actions(ui::Actions::new().click("copy"))
							.prop("href", code),
					)
					.into(),
			);
		}
		let rest = self.message.split_once('\n')?.1.trim();
		(!rest.is_empty()).then(|| ui::md(rest).key("message").into())
	}
}

/// Splits `message` into the lead-in and a trailing device code (omp's
/// `/^(.*\bcode:?\s+)([A-Za-z0-9][A-Za-z0-9-]{3,})\s*$/s`).
fn device_code(message: &str) -> Option<(&str, &str)> {
	let text = message.trim_end();
	let (i, space) = text.char_indices().rfind(|&(_, c)| c.is_whitespace())?;
	let start = i + space.len_utf8();
	let (lead, code) = text.split_at(start);
	let valid = code.len() >= 4
		&& code.starts_with(|c: char| c.is_ascii_alphanumeric())
		&& code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
	if !valid {
		return None;
	}
	let before = lead.trim_end();
	let before = before.strip_suffix(':').unwrap_or(before);
	let word = before.strip_suffix("code")?;
	let bounded = !word.ends_with(|c: char| c.is_alphanumeric() || c == '_');
	bounded.then_some((lead, code))
}

impl Overlay for Link {
	fn key(&self) -> &str {
		&self.key
	}

	fn docked(&self) -> bool {
		true
	}

	fn node(&self, _id: &str) -> Node<Msg> {
		let url = self.url.as_str();
		let button = |key: &str, act: &str, title: &str, label: &str| {
			ui::row()
				.align("center")
				.gap("xs")
				.key(key)
				.role("omp.btn")
				.actions(ui::Actions::new().click(act))
				.title(title)
				.href(url)
				.child(ui::text(label).key("label"))
		};
		let link = ui::col()
			.gap("sm")
			.key("link")
			.role("omp.login.step")
			.child(
				ui::row()
					.align("center")
					.gap("sm")
					.key("links")
					.role("omp.actions")
					.child(button(
						"openLink",
						"open",
						url,
						&aiden_i18n::tr!("overlays_link.open_sign_in_page"),
					))
					.child(button(
						"copyLink",
						"copy",
						&aiden_i18n::tr!("overlays_link.copy_the_sign_in_link"),
						&aiden_i18n::tr!("overlays_link.copy_link"),
					)),
			)
			.child(
				ui::text(ui::span(url).style("dim").href(url))
					.key("url")
					.role("omp.login.url")
					.truncate("middle")
					.lines(1_u32)
					.title(url),
			);
		let mut steps = ui::col()
			.gap("md")
			.key("steps")
			.role("omp.login.steps")
			.children(self.instructions())
			.child(link);
		if self.answered {
			steps = steps.child(
				ui::row()
					.align("center")
					.gap("sm")
					.key("waiting")
					.role("omp.login.waiting")
					.child(
						ui::spinner()
							.key("spinner")
							.label(aiden_i18n::tr!("overlays_link.waiting_for_the_browser").into_owned())
							.tone("muted"),
					),
			);
		}
		let btn = |act: &str, label: &str, key: &str| {
			ui::row()
				.align("center")
				.gap("xs")
				.key(act)
				.role("omp.btn")
				.title(format!("{label}  {key}"))
				.on_click(msg(&self.key, Action::Act(act.to_owned())))
				.child(ui::text(label).key("label"))
				.child(ui::kbd([key]).key("keys"))
		};
		let mut actions = ui::row()
			.align("center")
			.gap("sm")
			.key("actions")
			.role("omp.actions")
			.child(ui::spacer().grow(1.0).key("fill"))
			.child(btn("cancel", &aiden_i18n::tr!("overlays_link.cancel"), "escape"));
		if !self.answered {
			actions = actions.child(
				btn("continue", &aiden_i18n::tr!("overlays_link.continue"), "enter").tone("accent"),
			);
		}
		ui::col()
			.key(self.key.as_str())
			.role("omp.overlay.login")
			.child(
				ui::text(self.head.as_str())
					.key("head")
					.role("omp.sheet.head")
					.wrap("word"),
			)
			.child(steps)
			.child(actions)
			.into()
	}

	fn key_press(&mut self, key: &Key) -> Step {
		if key.is("enter") {
			self.proceed()
		} else if key.is("escape") {
			self.cancel()
		} else {
			Step::Stay
		}
	}

	fn action(&mut self, action: Action) -> Step {
		match action {
			Action::Act(act) if act == "continue" => self.proceed(),
			Action::Act(act) if act == "cancel" => self.cancel(),
			_ => Step::Stay,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A sheet for a Codex device-code sign-in.
	fn sheet() -> Link {
		let url = acp::ElicitationUrlMode::new(
			acp::ElicitationSessionScope::new("s1"),
			"e1",
			"https://auth.openai.com/codex/device",
		);
		Link::new(
			"Codex",
			Value::from(3),
			"Sign in to ChatGPT and enter this code: ABCD-1234".into(),
			url,
		)
	}

	/// The elicitation action a step answers with.
	fn answered(step: &Step) -> Option<&acp::ElicitationAction> {
		match step {
			Step::Run(Effect::Elicitation { response, .. })
			| Step::Finish(Effect::Elicitation { response, .. }) => Some(&response.action),
			_ => None,
		}
	}

	#[test]
	fn device_code_splits_a_trailing_code_only() {
		assert_eq!(
			device_code("Sign in to ChatGPT and enter this code: ABCD-1234 \n"),
			Some(("Sign in to ChatGPT and enter this code: ", "ABCD-1234"))
		);
		assert_eq!(device_code("Enter code 3F9C7Q"), Some(("Enter code ", "3F9C7Q")));
		assert_eq!(device_code("Authorize the GitHub MCP server"), None);
		assert_eq!(device_code("Enter the passcode: ABCD-1234"), None);
		assert_eq!(device_code("Enter code: AB1"), None);
		assert_eq!(device_code("Enter code: -ABCD"), None);
		assert_eq!(device_code("Enter code:\u{a0}3F9C7Q"), Some(("Enter code:\u{a0}", "3F9C7Q")));
		assert_eq!(device_code("Enter code\u{3000}3F9C7Q"), Some(("Enter code\u{3000}", "3F9C7Q")));
	}

	#[test]
	fn cancel_declines_before_continue_and_closes_after() {
		let mut link = sheet();
		let step = link.key_press(&Key::named("escape"));
		assert!(matches!(step, Step::Finish(_)));
		assert_eq!(answered(&step), Some(&acp::ElicitationAction::Decline));

		let mut link = sheet();
		let step = link.key_press(&Key::named("enter"));
		assert!(matches!(step, Step::Run(_)));
		assert!(matches!(answered(&step), Some(acp::ElicitationAction::Accept(_))));
		assert!(matches!(link.key_press(&Key::named("enter")), Step::Stay));
		assert!(matches!(link.key_press(&Key::named("escape")), Step::Close));
	}
}
