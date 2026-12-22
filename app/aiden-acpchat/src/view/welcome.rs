//! The chat's opening card (`omp.welcome`): the agent's logo, name and
//! version, and a tip.

use aiden_acp::catalog::AgentIcon;
use aiden_sdk::ui::{self, Node, Span};

use super::Context;
use crate::msg::Msg;

/// The agent's logo as SVG bytes: the named Aiden icon, else the
/// registry's cached file. Upload it as an `image/svg+xml` blob and pass the
/// id as `Context::logo`.
pub fn logo_svg(icon: &AgentIcon) -> Option<Vec<u8>> {
	match icon {
		AgentIcon::Named(name) => aiden_studio_icons::Icon::ALL
			.iter()
			.find(|i| i.name() == *name)
			.map(|i| i.source().as_bytes().to_vec()),
		AgentIcon::Svg(path) => std::fs::read(path).ok(),
		AgentIcon::None => None,
	}
}

/// The welcome card, keyed `key`.
pub fn node(key: &str, cx: &Context<'_>) -> Node<Msg> {
	let mut mark = ui::col().key("mark").role("omp.welcome.mark").child(
		ui::text(Span::new(cx.name).style("strong"))
			.key("wordmark")
			.role("omp.welcome.wordmark")
			.wrap("none"),
	);
	if !cx.version.is_empty() {
		mark = mark.child(
			ui::text(Span::new(cx.version).style("dim"))
				.key("version")
				.role("omp.welcome.version")
				.wrap("none"),
		);
	}
	let mut lockup = ui::row()
		.key("lockup")
		.role("omp.welcome.lockup")
		.align("center")
		.gap("md");
	if let Some(logo) = cx.logo {
		lockup = lockup.child(
			ui::image()
				.key("logo")
				.role("omp.welcome.logo")
				.blob(logo)
				.alt(cx.name)
				.w(52.0)
				.h(52.0),
		);
	}
	ui::card()
		.key(key)
		.role("omp.welcome")
		.child(lockup.child(mark))
		.child(
			ui::row()
				.key("tip")
				.role("omp.welcome.tip")
				.align("start")
				.gap("sm")
				.child(
					ui::icon("lightbulb")
						.key("icon")
						.role("omp.welcome.tip-icon"),
				)
				.child(
					ui::text(aiden_i18n::tr!("welcome.tip").into_owned())
						.key("text")
						.role("omp.welcome.tip-text")
						.wrap("word"),
				),
		)
		.into()
}
