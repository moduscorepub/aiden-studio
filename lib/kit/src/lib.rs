//! Aiden widgets: reusable components built on `aiden-ui`, styled by a
//! theme's tokens.
//!
//! [`install`] prepares a [`Ui`] with themes ([`ThemePack`]: a design
//! system, then overlays): their fonts, their token sheets, kit's base
//! skins, their skin sheets and the widget sheets in cascade order, and the
//! light theme on `:root`. A theme defines the custom properties kit's
//! sheets read ([`tokens`]) and may swap the glyphs and swatches kit's
//! widgets draw ([`Glyphs`], [`Swatches`]). Apps add their own sheets after
//! it with [`add_sheets`]; the cascade orders sheets as they are added.
//!
//! [`browser::BrowserView`] embeds web pages: a toolbar over an element the
//! window's native web view fills (`aiden-window` drives the view; apps
//! receive its [`browser::BrowserAction`]s for their policy).

extern crate self as aiden_kit;

pub mod caret;
pub mod cell;
pub mod chrome;
pub mod components;
pub mod drag;
pub mod focus;
pub mod gesture;
#[allow(dead_code, reason = "the catalog macro also generates explicit-locale helpers")]
mod i18n;
pub mod motion;
pub mod rail;
pub mod scroll;
pub mod scrollbar;
pub mod sheets;
#[cfg(test)]
mod testing;
mod theme;
mod tokens;

pub use components::*;
pub use sheets::{SHEETS, add_sheets};
use aiden_ui::{Document, Plugin, Sheet};
pub use theme::{FallbackFace, FontFace, Glyphs, Installed, Theme, ThemePack};
pub use tokens::{CONTRACT, Token, ValueSyntax, missing_tokens, tokens};

/// Kit's CSS longhands as a [`Plugin`]: the [`rail`]'s colors.
///
/// [`add_sheets`] registers them before loading sheets; tests parsing a sheet
/// that sets them on their own call `<Kit as Plugin>::register()` first.
pub struct Kit;

impl Plugin for Kit {
	fn register() {
		rail::register();
	}
}

/// Registers the fonts of `packs`, adds every pack's tokens, kit's base
/// skins ([`sheets::BASE`]), every pack's skins, then the widget sheets
/// ([`SHEETS`]), records them ([`Installed`]) and applies the light theme.
///
/// Packs apply in order: a design system, then overlays extending it (an
/// app family's product tokens and skins); see [`ThemePack`].
///
/// # Panics
/// If a compiled-in font does not parse (see [`ThemePack::register_fonts`]).
pub fn install(doc: &mut Document, packs: &[&ThemePack]) {
	let cascade: Vec<Sheet> = pack_sheets(packs).copied().collect();
	install_with(doc, packs, &cascade);
}

/// [`install`] with `sheets` as the whole cascade.
///
/// For a page whose own sheets sit between the theme's and the widgets':
/// `sheets` holds the packs' ([`ThemePack::tokens`], [`ThemePack::skins`]) and
/// kit's ([`sheets::BASE`], [`SHEETS`]) too.
///
/// # Panics
/// If a compiled-in font does not parse (see [`ThemePack::register_fonts`]).
pub fn install_with(doc: &mut Document, packs: &[&ThemePack], sheets: &[Sheet]) {
	let _span = tracing::debug_span!("install_kit", packs = packs.len()).entered();
	for pack in packs {
		if let Err(err) = pack.register_fonts(&mut doc.fonts) {
			panic!("aiden-kit: cannot load the theme's fonts: {err}");
		}
	}
	add_sheets(doc, sheets);
	let ours = sheets
		.iter()
		.map(|sheet| sheet.name)
		.filter(|&name| pack_sheets(packs).any(|sheet| sheet.name == name));
	Installed::record(doc, packs, ours);
	Theme::Light.apply(doc);
}

/// The sheets of `packs` and kit's in [`install`]'s cascade order: every
/// pack's tokens, kit's base skins, every pack's skins, the widget sheets.
fn pack_sheets(packs: &[&ThemePack]) -> impl Iterator<Item = &'static Sheet> {
	packs
		.iter()
		.flat_map(|pack| pack.tokens)
		.chain([&sheets::BASE])
		.chain(packs.iter().flat_map(|pack| pack.skins))
		.chain(SHEETS)
}

/// Makes the page translucent over a window's vibrancy (`html.glass`).
///
/// For windows opened with `WindowOptions::material`; apps set their own
/// `--bg-3` under it. Offscreen captures skip it: nothing is behind them.
pub fn set_glass(doc: &mut Document) {
	let root = doc.root();
	doc.add_class(root, "glass");
}
