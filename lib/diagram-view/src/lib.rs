//! Drawn content views: mermaid diagrams ([`DiagramView`]) laid out by
//! `aiden-diagram`, and SVG figures ([`figure`]) drawn from the SVG
//! documents of markdown fences. Both prepare their drawings on worker
//! threads; [`install`] registers [`settle_diagrams`] and
//! [`figure::settle_figures`] so offscreen captures wait for them.
//!
//! Text lays out and draws in the page fonts: the faces registered with the
//! document that first shows a diagram or figure ([`adopt_fonts`]), so the
//! host's theme pack decides them, and its private-use fallback (Aiden's Nerd
//! Fonts icons). The diagrams' look is [`SHEET`], which
//! apps add after `aiden_kit::install`.

mod diagram;
pub mod figure;

use std::sync::{Once, OnceLock};

use aiden_diagram::Fonts;
use aiden_ui::{
	Sheet,
	headless::{self, Phase},
	sheet,
	text::{FontRegistrations, FontSystem},
};

pub use self::diagram::*;

/// The palette drawings draw in (`--fig-*` on `:root`, from the kit's
/// tokens) and mermaid diagrams' fallback and waiting states (`.mmd`):
/// added after kit's widget sheets, before the app's.
pub const SHEET: Sheet = sheet!("../styles/mermaid.css");

/// Registers diagram layouts for headless frames and diagram and figure
/// geometry for offscreen captures; later calls do nothing.
pub fn install() {
	static ONCE: Once = Once::new();
	ONCE.call_once(|| {
		headless::register(Phase::Frame, diagram::settle_layouts);
		headless::register(Phase::Updates, diagram::settle_layouts);
		headless::register(Phase::Scene, settle_diagrams);
		headless::register(Phase::Scene, figure::settle_figures);
	});
}

/// The page fonts, from the first document with registered faces.
static PAGE_FONTS: OnceLock<FontRegistrations> = OnceLock::new();

/// Takes the faces registered with `fonts` as the page fonts every diagram
/// and figure of the process lays out and draws text in.
///
/// Does nothing when a document gave them already or `fonts` has none
/// registered. Views call it as they
/// attach (with their document's fonts); hosts that draw without a view
/// ([`diagram_picture`], [`figure::picture`]) call it first. Copies the
/// registration list once.
pub fn adopt_fonts(fonts: &FontSystem) {
	if PAGE_FONTS.get().is_some() {
		return;
	}
	let registrations = fonts.registrations();
	if registrations.faces().next().is_some() {
		PAGE_FONTS.get_or_init(|| registrations);
	}
}

/// Fonts over the page fonts, their private-use fallback included; no faces
/// before [`adopt_fonts`].
pub(crate) fn page_fonts() -> Fonts {
	PAGE_FONTS.get().map_or_else(
		|| Fonts::from_registrations(&FontRegistrations::default()),
		Fonts::from_registrations,
	)
}
