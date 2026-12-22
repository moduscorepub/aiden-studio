//! The Plugin segments widget in the bar: what the plugins'
//! `aiden.chrome.status` formatters say about the focused pane.
//!
//! - `chips` (the default): each segment a capsule tinted by its tone, its icon
//!   (else a tone dot) before its text; an error's chip also wears a ring.
//! - `text`: each segment as the plugin gave it, its icon and text in its tone.
//! - `divided`: quiet text segments in a row, hairlines between, only the icons
//!   (or dots) in tone, so a row of facts reads like a status line.
//! - `icons`: each segment's icon (else a dot) alone in its tone on a tinted
//!   square: the narrowest, its texts in the tooltips and the card.
//!
//! In every style a segment with a command is a button running it (`.run`);
//! a click elsewhere shows the card. Every segment wears `.wg-seg` with its
//! `data-plugin` and `data-tone`, which plugins' sheets style. With no
//! segment the widget is blank (hidden).

use super::{
	super::{
		draw::{Act, Glyph, Tree},
		tree::El,
	},
	Cx, Face, StyleDef,
};
use crate::{
	plugins::Segment,
	widgets::{Builtin, Style},
};

/// Its styles, the default first.
pub const STYLES: &[StyleDef] = &[
	StyleDef { word: "chips", label: "widgets.skins_status.chips" },
	Style::Text.def(),
	StyleDef { word: "divided", label: "widgets.skins_status.divided" },
	StyleDef { word: "icons", label: "widgets.skins_status.icons" },
];

/// What it shows in style `style` (a word of [`STYLES`]).
pub fn face(cx: &Cx<'_>, style: &str) -> Face {
	let face = super::generic(cx, Builtin::Status, Style::Text.word());
	let Face::Segments(segments) = &face else {
		return face;
	};
	let els = match style {
		"text" => return face,
		"divided" => divided(segments),
		"icons" => segments.iter().map(square).collect(),
		_ => segments.iter().map(chip).collect(),
	};
	let title = segments
		.iter()
		.map(|s| s.text.as_str())
		.collect::<Vec<_>>()
		.join(" · ");
	Face::Tree(Tree { els, title, ..Tree::default() })
}

/// Segment `s` as a tinted capsule: its mark and text.
fn chip(s: &Segment) -> El {
	tagged(El::span("wg-status-chip"), s)
		.kid(mark(s))
		.kid(El::span("wg-status-text").text(s.text.clone()))
}

/// `segments` as quiet parts with hairlines between.
fn divided(segments: &[Segment]) -> Vec<El> {
	let mut els = Vec::with_capacity(segments.len() * 2);
	for (i, s) in segments.iter().enumerate() {
		if i > 0 {
			els.push(El::span("wg-status-rule").attr("aria-hidden", "true"));
		}
		els.push(
			tagged(El::span("wg-status-part"), s)
				.kid(mark(s))
				.kid(El::span("wg-status-text").text(s.text.clone())),
		);
	}
	els
}

/// Segment `s` as its mark alone on a tinted square, its text the title.
fn square(s: &Segment) -> El {
	tagged(El::span("wg-status-sq"), s)
		.attr("title", s.text.clone())
		.kid(mark(s))
}

/// `el` as segment `s`: `.wg-seg` carrying its plugin and tone
/// (`data-plugin`, `data-tone`) for the sheet and plugins' sheets, and a
/// button running its command (`.run`) when it has one.
fn tagged(el: El, s: &Segment) -> El {
	let mut el = el
		.class_if("wg-seg", true)
		.attr("data-plugin", s.plugin.clone());
	if let Some(tone) = &s.tone {
		el = el.attr("data-tone", tone.clone());
	}
	match &s.command {
		Some(command) => el
			.class_if("run", true)
			.attr("title", command.clone())
			.act(Act::Command(command.clone())),
		None => el,
	}
}

/// Segment `s`'s icon, else a dot in its tone.
fn mark(s: &Segment) -> El {
	match s.icon.as_deref().and_then(aiden_surface::icons::named) {
		Some(icon) => El::icon("wg-status-ico", Glyph::Icon(icon)),
		None => El::span("wg-status-dot").attr("aria-hidden", "true"),
	}
}
