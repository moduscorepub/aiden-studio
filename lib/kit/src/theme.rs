//! Themes: the light/dark scheme (`document.documentElement.dataset.theme`)
//! and theme packs, a design system's tokens, skins, fonts, glyphs and
//! swatches as data ([`ThemePack`], installed by [`crate::install`], which
//! records what it installed in the document: [`Installed`]).

use aiden_icons::{AnyIcon, Icon};
use aiden_ui::{
	Atom, Document, Preferences, Sheet,
	text::{Error, Family, FontSystem},
};

use crate::Swatches;

/// The page theme, selected by `:root[data-theme]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Theme {
	/// `data-theme="light"`.
	#[default]
	Light,
	/// `data-theme="dark"`.
	Dark,
}

impl Theme {
	/// The `data-theme` value.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Light => "light",
			Self::Dark => "dark",
		}
	}

	/// The other theme.
	#[must_use]
	pub const fn toggled(self) -> Self {
		match self {
			Self::Light => Self::Dark,
			Self::Dark => Self::Light,
		}
	}

	/// Sets `data-theme` on the root element.
	pub fn apply(self, doc: &mut Document) {
		let root = doc.root();
		doc.set_attr(root, "data-theme", self.name());
	}

	/// Applies the theme of the appearance `system` asks for and returns
	/// `system`: the `Doc::preferences` of a document that follows the
	/// system appearance instead of pinning a theme of its own. The driver
	/// calls it at start and on every change of the system's preferences,
	/// never per frame.
	pub fn follow(doc: &mut Document, system: Preferences) -> Preferences {
		if system.dark { Self::Dark } else { Self::Light }.apply(doc);
		system
	}

	/// The theme currently set on the root (light when unset).
	pub fn current(doc: &Document) -> Self {
		let dark = doc
			.node(doc.root())
			.attr(Atom::new("data-theme"))
			.and_then(|v| v.text())
			.is_some_and(|v| v == "dark");
		if dark { Self::Dark } else { Self::Light }
	}
}

/// An embedded face a theme registers for a CSS family, weight range and style.
#[derive(Clone, Copy, Debug)]
pub struct FontFace {
	/// The CSS family name.
	pub family: &'static str,
	/// The font file (`include_bytes!`).
	pub data:   &'static [u8],
	/// The CSS weight range it serves, e.g. `(100., 900.)` for a variable face.
	pub weight: (f32, f32),
	/// Whether this face serves `font-style: italic`.
	pub italic: bool,
}

/// An embedded font used outside CSS family matching.
#[derive(Clone, Copy, Debug)]
pub struct FallbackFace {
	/// Labels a parse error.
	pub name: &'static str,
	/// The font file (`include_bytes!`).
	pub data: &'static [u8],
}

/// A design system as data: its sheets in cascade order, its fonts, and the
/// glyphs and swatches kit's widgets draw with.
///
/// [`crate::install`] adds the `tokens` of every pack it gets, then kit's
/// base skins ([`crate::sheets::BASE`]), then every pack's `skins`, then
/// kit's widget sheets ([`crate::SHEETS`]): the tokens (the custom
/// properties kit reads, [`crate::tokens`]) come first, a pack's skins carry
/// its deltas over kit's base skins and style markup beyond kit's widgets
/// (shell, command palette, media-query token overrides), and the widgets'
/// own rules come last. An overlay pack (an app family's product tokens and
/// skins) follows the design system it extends; glyphs and swatches come
/// from the first pack.
#[derive(Clone, Copy, Debug)]
pub struct ThemePack {
	/// `@font-face` rules, custom properties and base element rules.
	pub tokens:    &'static [Sheet],
	/// The theme's component skins, after the tokens and kit's base skins.
	pub skins:     &'static [Sheet],
	/// The faces `@font-face` families resolve to.
	pub fonts:     &'static [FontFace],
	/// Cascade fallback faces registered on the web only (empty elsewhere).
	pub fallbacks: &'static [FallbackFace],
	/// The face for emoji presentation on every platform, if supplied.
	pub emoji:     Option<FallbackFace>,
	/// `(CSS family name, theme family)`: generic and system families
	/// resolved to a theme family where the platform has no font for them.
	pub aliases:   &'static [(&'static str, &'static str)],
	/// The glyphs kit's widgets draw ([`Glyphs::DEFAULT`]: aiden-icons').
	pub glyphs:    &'static Glyphs,
	/// The [`crate::ColorPicker`]'s palettes ([`Swatches::DEFAULT`]).
	pub swatches:  &'static Swatches,
}

impl ThemePack {
	/// A pack adding nothing, for overlays to fill in
	/// (`ThemePack { tokens, skins, ..ThemePack::EMPTY }`).
	pub const EMPTY: Self = Self {
		tokens:    &[],
		skins:     &[],
		fonts:     &[],
		fallbacks: &[],
		emoji:     None,
		aliases:   &[],
		glyphs:    &Glyphs::DEFAULT,
		swatches:  &Swatches::DEFAULT,
	};

	/// Registers the pack's fonts, its emoji face, its web fallbacks and its
	/// family aliases.
	///
	/// The system's own families win where they exist.
	///
	/// # Errors
	/// The first font that does not parse.
	pub fn register_fonts(&self, fonts: &mut FontSystem) -> Result<(), Error> {
		let _span = tracing::debug_span!("register_fonts", faces = self.fonts.len()).entered();
		for face in self.fonts {
			fonts
				.add_face_data(face.family, face.data, face.weight, face.italic)
				.inspect_err(
					|e| tracing::warn!(family = face.family, error = %e, "cannot parse a font"),
				)?;
		}
		if let Some(face) = self.emoji {
			fonts.set_emoji_face(face.name, face.data)?;
		}
		#[cfg(wasm)]
		for face in self.fallbacks {
			fonts
				.add_fallback_data(face.name, face.data, 0)
				.inspect_err(|e| tracing::warn!(name = face.name, error = %e, "cannot parse a font"))?;
		}
		for &(family, to) in self.aliases {
			fonts.alias(Family::from_name(family), to);
		}
		Ok(())
	}
}

/// The glyphs kit's widgets draw, one per role: a theme pack's
/// ([`ThemePack::glyphs`]), read at mount through [`Glyphs::of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyphs {
	/// Points down: dropdowns (select, color well), disclosure (tree, nav
	/// group), a stepper's decrease.
	pub chev:    AnyIcon,
	/// Points right: a menu item's submenu.
	pub chev_r:  AnyIcon,
	/// Points up: a stepper's increase.
	pub chev_up: AnyIcon,
	/// A check: checkboxes, checked menu items, a success toast.
	pub check:   AnyIcon,
	/// Closes or clears: a dialog's close button, a field's clear button.
	pub close:   AnyIcon,
	/// A search field's lead.
	pub search:  AnyIcon,
	/// A warning: a dialog's error line, an error toast.
	pub warn:    AnyIcon,
	/// An informational toast.
	pub info:    AnyIcon,
	/// A sorted grid column's direction: points down (`.gr-so.up` turns it).
	pub sort:    AnyIcon,
	/// A tree's filter field.
	pub filter:  AnyIcon,
}

impl Glyphs {
	/// aiden-icons' glyphs.
	pub const DEFAULT: Self = Self {
		chev:    Icon::Chev.to_any(),
		chev_r:  Icon::ChevR.to_any(),
		chev_up: Icon::ChevUp.to_any(),
		check:   Icon::Check.to_any(),
		close:   Icon::X.to_any(),
		search:  Icon::Search.to_any(),
		warn:    Icon::Warn.to_any(),
		info:    Icon::Info.to_any(),
		sort:    Icon::ArrowDown.to_any(),
		filter:  Icon::Funnel.to_any(),
	};

	/// The glyphs of the pack installed in `doc` ([`Installed`]), the
	/// defaults where none was.
	pub fn of(doc: &Document) -> &'static Self {
		doc.ext_ref::<Installed>()
			.map_or(&Self::DEFAULT, |i| i.glyphs)
	}
}

/// What [`crate::install`] put in a document, kept as its
/// [`Document::ext`] value: the sheets it added and the first pack's glyphs
/// and swatches, which kit's widgets read at mount.
#[derive(Clone, Debug)]
pub struct Installed {
	/// The names of the packs' and kit's sheets install added, in cascade
	/// order (not the app's own, which [`crate::install_with`] interleaves).
	pub sheets:   Vec<&'static str>,
	/// The glyphs kit's widgets draw ([`Glyphs::of`]).
	pub glyphs:   &'static Glyphs,
	/// The color picker's palettes ([`Swatches::of`]).
	pub swatches: &'static Swatches,
}

impl Default for Installed {
	fn default() -> Self {
		Self { sheets: Vec::new(), glyphs: &Glyphs::DEFAULT, swatches: &Swatches::DEFAULT }
	}
}

impl Installed {
	/// Records in `doc` the sheets named `sheets` and `packs`' glyphs and
	/// swatches (the first pack's, the defaults for none).
	pub(crate) fn record(
		doc: &mut Document,
		packs: &[&ThemePack],
		sheets: impl IntoIterator<Item = &'static str>,
	) {
		let installed = doc.ext::<Self>();
		installed.sheets.extend(sheets);
		if let Some(first) = packs.first() {
			installed.glyphs = first.glyphs;
			installed.swatches = first.swatches;
		}
	}
}
