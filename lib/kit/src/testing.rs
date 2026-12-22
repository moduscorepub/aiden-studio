//! Geist Glass for kit's own unit tests. `aiden-theme-rbc` builds on
//! the library copy of kit, so its pack has another `ThemePack` type than
//! the test build's; this mirrors its sheets and faces.

use aiden_ui::{Sheet, sheet};

use crate::{FallbackFace, FontFace, Glyphs, Swatches, ThemePack};

/// The theme's sheets, in its cascade order.
const TOKENS: &[Sheet] =
	&[sheet!("../../theme-rbc/styles/fonts.css"), sheet!("../../theme-rbc/styles/theme.css")];

/// The theme's skins, after the tokens.
const SKINS: &[Sheet] = &[
	sheet!("../../theme-rbc/styles/shell.css"),
	sheet!("../../theme-rbc/styles/sidebar.css"),
	sheet!("../../theme-rbc/styles/doc.css"),
	sheet!("../../theme-rbc/styles/palette.css"),
	sheet!("../../theme-rbc/styles/motion.css"),
];

/// The theme's faces.
const FACES: &[FontFace] = &[
	FontFace {
		family: "Geist",
		data:   include_bytes!("../../theme-rbc/fonts/GeistVariable.ttf"),
		weight: (100.0, 900.0),
		italic: false,
	},
	FontFace {
		family: "Geist",
		data:   include_bytes!("../../theme-rbc/fonts/GeistItalicVariable.ttf"),
		weight: (100.0, 900.0),
		italic: true,
	},
	FontFace {
		family: "Ioskeley Mono Term",
		data:   include_bytes!("../../theme-rbc/fonts/IoskeleyMonoTerm-Regular.ttf"),
		weight: (400.0, 400.0),
		italic: false,
	},
	FontFace {
		family: "Ioskeley Mono Term",
		data:   include_bytes!("../../theme-rbc/fonts/IoskeleyMonoTerm-Medium.ttf"),
		weight: (500.0, 600.0),
		italic: false,
	},
	FontFace {
		family: "Excalifont",
		data:   include_bytes!("../../theme-rbc/fonts/Excalifont-Regular.ttf"),
		weight: (400.0, 400.0),
		italic: false,
	},
];

/// No web fallbacks in tests.
const FALLBACKS: &[FallbackFace] = &[];

/// Geist Glass, as `aiden_theme_rbc::GEIST` packs it.
pub const GEIST: ThemePack = ThemePack {
	tokens:    TOKENS,
	skins:     SKINS,
	fonts:     FACES,
	fallbacks: FALLBACKS,
	emoji:     Some(FallbackFace {
		name: "Twemoji Mozilla",
		data: include_bytes!("../../theme-rbc/fonts/web/Twemoji.ttf"),
	}),
	aliases:   &[
		("system-ui", "Geist"),
		("sans-serif", "Geist"),
		("ui-monospace", "Ioskeley Mono Term"),
		("monospace", "Ioskeley Mono Term"),
		("cursive", "Excalifont"),
	],
	glyphs:    &Glyphs::DEFAULT,
	swatches:  &Swatches::DEFAULT,
};
