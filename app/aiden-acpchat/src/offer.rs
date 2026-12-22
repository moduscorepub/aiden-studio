//! The question a typed agent CLI asks once, before Aiden's chat first takes
//! it over: an alert over the pane offering the chat or the agent's own
//! interface, drawn like Aiden's own alerts (role [`ROLE`]: the agent's icon
//! on an accent tile, the title and copy centered, the chat a full-width
//! button over the plain one). Enter picks the chat, Esc the agent's own
//! interface. The alert leaves nothing behind in the pane; saving the answer
//! is the caller's.

use aiden_acp::catalog::{Agent, AgentIcon};
use aiden_i18n::tr;
use aiden_sdk::{
	Error, Font, Input, Options, Session, SurfaceOptions, View,
	ui::{self, Icon},
};

/// The overlay's role, which Aiden draws as one of its alerts
/// (`omp-panels.css`).
const ROLE: &str = "omp.overlay.alert";

/// What [`offer`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
	/// Open the agent in Aiden's chat.
	Chat,
	/// Run the agent's own interface.
	Own,
	/// Ctrl+C, Ctrl+D or the pane closing: run nothing.
	Dismissed,
	/// The terminal can't show the alert (no TSP here).
	Unsupported,
}

/// Asks in this pane whether `agent` opens in Aiden's chat or in its own
/// interface, and takes the alert away once answered.
pub fn offer(agent: &Agent) -> Offer {
	let mut session = match Session::connect(Options::new()) {
		Ok(Some(session)) => session,
		Ok(None) => return Offer::Unsupported,
		Err(err) => {
			tracing::warn!(%err, "connecting to Aiden failed");
			return Offer::Unsupported;
		},
	};
	let answer = ask(&mut session, agent).unwrap_or_else(|err| {
		if !matches!(err, Error::InputClosed) {
			tracing::warn!(%err, "asking about Aiden's chat failed");
		}
		Offer::Dismissed
	});
	if let Err(err) = session.close() {
		tracing::warn!(%err, "closing the TSP session failed");
	}
	answer
}

/// Shows the alert on a surface of `session` and waits for the answer.
fn ask(session: &mut Session<Offer>, agent: &Agent) -> Result<Offer, Error> {
	let surface = SurfaceOptions::flow()
		.keep(false)
		.closable(true)
		.font(Font::Sans);
	let sf = session.open(surface)?;
	session.render(sf, view(agent))?;
	loop {
		let answer = match session.next(None)? {
			Some(Input::Msg(answer, _)) => Some(answer),
			Some(Input::Key(key)) if key.is("enter") => Some(Offer::Chat),
			Some(Input::Key(key)) if key.is("escape") => Some(Offer::Own),
			Some(Input::Key(key)) if key.is("ctrl+c") || key.is("ctrl+d") => Some(Offer::Dismissed),
			_ => None,
		};
		if let Some(answer) = answer {
			return Ok(answer);
		}
		if !session.is_open(sf) {
			return Ok(Offer::Dismissed);
		}
	}
}

/// The alert for `agent`.
fn view(agent: &Agent) -> View<Offer> {
	let name = agent.name.as_str();
	let icon = match agent.icon {
		AgentIcon::Named(icon) => Icon::from(icon),
		AgentIcon::Svg(_) | AgentIcon::None => Icon::Aiden,
	};
	let alert = ui::overlay()
		.key("offer")
		.role(ROLE)
		.modal(true)
		.icon(icon)
		.head(tr!("offer.title", name = name))
		.child(ui::text(tr!("offer.body", name = name)).key("body"))
		.child(ui::text(ui::span(tr!("offer.help")).style("muted")).key("help"))
		.foot(
			ui::col()
				.key("foot")
				.child(
					ui::button(tr!("offer.open"))
						.key("chat")
						.variant("primary")
						.keys(["enter"])
						.on_click(Offer::Chat),
				)
				.child(
					ui::button(tr!("model.passthrough", name = name))
						.key("own")
						.variant("quiet")
						.keys(["escape"])
						.on_click(Offer::Own),
				),
		);
	View::new().layer([alert])
}
