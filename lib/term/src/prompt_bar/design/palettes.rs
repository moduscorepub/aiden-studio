//! The color tables behind [`Palette`]: every [`Role`] of a prompt segment as
//! colored text, as a block background and as the text on that block, for a
//! dark and a light terminal background.
//!
//! Sources:
//! - Classic, Rainbow, Lean: powerlevel10k's wizard configs
//!   (`config/p10k-{classic,rainbow,lean}.zsh`), xterm-256 indices as there.
//! - Pure: sindresorhus/pure's defaults (p10k `config/p10k-pure.zsh`).
//! - Starship: Starship's default module styles (ANSI names), which the
//!   Spaceship and Robbyrussell looks share.
//! - Agnoster: agnoster-zsh-theme (p10k's agnoster-like rainbow subset).
//! - Catppuccin: Starship's `catppuccin-powerline` preset — Mocha on dark,
//!   Latte on light.
//! - Gruvbox: Starship's `gruvbox-rainbow` preset; light text uses Gruvbox's
//!   faded accents.
//! - Pastel: Starship's `pastel-powerline` preset.
//! - `TokyoNight`: Starship's `tokyo-night` preset; light uses Tokyo Night Day.
//! - Nord: nordtheme.com (Polar Night, Snow Storm, Frost, Aurora).
//! - Dracula: draculatheme.com; light uses Alucard.
//! - Monochrome: the xterm gray ramp only.
//! - Aiden: the terminal's own ANSI colors, so it follows the theme ([`colors`]
//!   gives indices, [`aiden_tinted`] the tinted chips).
//!
//! Where an original pairs text and block below WCAG's 4.5:1 for the main
//! roles (dir, vcs, time, text on block) the color was adjusted; each
//! adjustment carries a `contrast:` comment.

use aiden_color::Rgb8;

use super::{Palette, Role, RoleColors, TermColors};
use crate::cell::Color;

/// An xterm-256 / ANSI palette index.
const fn x(index: u8) -> Color {
	Color::Indexed(index)
}

/// A 24-bit color from `0xRRGGBB`.
const fn h(rgb: u32) -> Color {
	Color::Rgb(Rgb8::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

/// A role's colors: `text` on the terminal background, `block` background and
/// `on_block` text.
const fn e(text: Color, block: Color, on_block: Color) -> RoleColors {
	RoleColors { text, block, on_block }
}

/// One palette variant: a [`RoleColors`] per [`Role`].
struct Table {
	os:            RoleColors,
	context:       RoleColors,
	context_root:  RoleColors,
	dir:           RoleColors,
	dir_anchor:    RoleColors,
	vcs_clean:     RoleColors,
	vcs_dirty:     RoleColors,
	vcs_conflict:  RoleColors,
	status_err:    RoleColors,
	duration:      RoleColors,
	jobs:          RoleColors,
	lang:          RoleColors,
	cloud:         RoleColors,
	env:           RoleColors,
	system:        RoleColors,
	time:          RoleColors,
	char_ok:       RoleColors,
	char_err:      RoleColors,
	frame:         RoleColors,
	separator:     RoleColors,
	text_on_block: RoleColors,
	muted:         RoleColors,
}

impl Table {
	const fn get(&self, role: Role) -> RoleColors {
		match role {
			Role::Os => self.os,
			Role::Context => self.context,
			Role::ContextRoot => self.context_root,
			Role::Dir => self.dir,
			Role::DirAnchor => self.dir_anchor,
			Role::VcsClean => self.vcs_clean,
			Role::VcsDirty => self.vcs_dirty,
			Role::VcsConflict => self.vcs_conflict,
			Role::StatusErr => self.status_err,
			Role::Duration => self.duration,
			Role::Jobs => self.jobs,
			Role::Lang => self.lang,
			Role::Cloud => self.cloud,
			Role::Env => self.env,
			Role::System => self.system,
			Role::Time => self.time,
			Role::CharOk => self.char_ok,
			Role::CharErr => self.char_err,
			Role::Frame => self.frame,
			Role::Separator => self.separator,
			Role::TextOnBlock => self.text_on_block,
			Role::Muted => self.muted,
		}
	}
}

/// The colors `palette` gives `role` on a dark (`dark`) or light background.
#[must_use]
pub const fn colors(palette: Palette, role: Role, dark: bool) -> RoleColors {
	let table = match (palette, dark) {
		(Palette::Aiden, _) => &AIDEN,
		(Palette::Classic, true) => &CLASSIC_DARK,
		(Palette::Classic, false) => &CLASSIC_LIGHT,
		(Palette::Rainbow, _) => &RAINBOW,
		(Palette::Lean, true) => &LEAN_DARK,
		(Palette::Lean, false) => &LEAN_LIGHT,
		(Palette::Pure, _) => &PURE,
		(Palette::Starship, _) => &STARSHIP,
		(Palette::Agnoster, _) => &AGNOSTER,
		(Palette::Catppuccin, true) => &CATPPUCCIN_MOCHA,
		(Palette::Catppuccin, false) => &CATPPUCCIN_LATTE,
		(Palette::Gruvbox, true) => &GRUVBOX_DARK,
		(Palette::Gruvbox, false) => &GRUVBOX_LIGHT,
		(Palette::Pastel, _) => &PASTEL,
		(Palette::TokyoNight, true) => &TOKYO_NIGHT,
		(Palette::TokyoNight, false) => &TOKYO_NIGHT_DAY,
		(Palette::Nord, true) => &NORD_DARK,
		(Palette::Nord, false) => &NORD_LIGHT,
		(Palette::Dracula, true) => &DRACULA,
		(Palette::Dracula, false) => &ALUCARD,
		(Palette::Monochrome, true) => &MONO_DARK,
		(Palette::Monochrome, false) => &MONO_LIGHT,
	};
	table.get(role)
}

/// Aiden's chips from the screen's resolved colors, so they follow any theme.
///
/// The block is the role's tone mixed 14% into the background, the text is
/// the tone (pulled toward the foreground until it reads at 4.5:1 on the
/// chip).
#[must_use]
pub fn aiden_tinted(role: Role, term: &TermColors) -> RoleColors {
	let fg = term.fg();
	let bg = term.bg();
	let dim = mix(fg, bg, 0.6);
	let tone = match role {
		Role::Os | Role::Context | Role::Dir | Role::DirAnchor | Role::TextOnBlock | Role::System => {
			fg
		},
		Role::VcsClean | Role::CharOk => term.ansi(2),
		Role::VcsDirty => term.ansi(3),
		Role::VcsConflict | Role::StatusErr | Role::CharErr | Role::ContextRoot => term.ansi(1),
		Role::Cloud => term.ansi(4),
		Role::Lang | Role::Jobs => term.ansi(6),
		Role::Env => term.ansi(5),
		Role::Time | Role::Duration | Role::Muted | Role::Frame | Role::Separator => dim,
	};
	let block = mix(tone, bg, 0.14);
	let mut on = tone;
	for step in 1..=10 {
		if on.contrast(block) >= 4.5 {
			break;
		}
		on = mix(fg, tone, f64::from(step) / 10.0);
	}
	RoleColors { text: Color::Rgb(tone), block: Color::Rgb(block), on_block: Color::Rgb(on) }
}

/// `a` mixed into `b` by `amount` (0 = `b`, 1 = `a`), per gamma-encoded
/// channel.
fn mix(a: Rgb8, b: Rgb8, amount: f64) -> Rgb8 {
	let [ar, ag, ab] = a.0;
	let [br, bg, bb] = b.0;
	let one = |a: u8, b: u8| (f64::from(a) * amount + f64::from(b) * (1.0 - amount)).round() as u8;
	Rgb8::new(one(ar, br), one(ag, bg), one(ab, bb))
}

/// Aiden without the screen's colors: ANSI indices, so it still follows the
/// theme; [`aiden_tinted`] gives the tinted chips.
const AIDEN: Table = Table {
	os:            e(x(7), x(8), x(15)),
	context:       e(x(7), x(8), x(15)),
	context_root:  e(x(1), x(1), x(15)),
	dir:           e(x(7), x(8), x(15)),
	dir_anchor:    e(x(15), x(8), x(15)),
	vcs_clean:     e(x(2), x(2), x(0)),
	vcs_dirty:     e(x(3), x(3), x(0)),
	vcs_conflict:  e(x(1), x(1), x(15)),
	status_err:    e(x(1), x(1), x(15)),
	duration:      e(x(8), x(8), x(15)),
	jobs:          e(x(6), x(6), x(0)),
	lang:          e(x(6), x(6), x(0)),
	cloud:         e(x(4), x(4), x(15)),
	env:           e(x(5), x(5), x(0)),
	system:        e(x(7), x(8), x(15)),
	time:          e(x(8), x(7), x(0)),
	char_ok:       e(x(2), x(2), x(0)),
	char_err:      e(x(1), x(1), x(15)),
	frame:         e(x(8), x(8), x(15)),
	separator:     e(x(8), x(8), x(15)),
	text_on_block: e(x(7), x(8), x(15)),
	muted:         e(x(8), x(7), x(0)),
};

/// p10k classic: colored text on a dark gray (238) bar.
const CLASSIC_DARK: Table = Table {
	os:            e(x(255), x(236), x(255)),
	context:       e(x(180), x(236), x(180)),
	context_root:  e(x(178), x(236), x(178)),
	// contrast: classic's dir 31 on 238 reads at 2.3:1; 39 (its anchor) on 236.
	dir:           e(x(39), x(236), x(39)),
	dir_anchor:    e(x(81), x(236), x(81)),
	vcs_clean:     e(x(76), x(236), x(76)),
	vcs_dirty:     e(x(178), x(236), x(178)),
	vcs_conflict:  e(x(196), x(236), x(196)),
	status_err:    e(x(160), x(236), x(203)),
	duration:      e(x(248), x(236), x(248)),
	jobs:          e(x(37), x(236), x(37)),
	lang:          e(x(37), x(236), x(37)),
	cloud:         e(x(208), x(236), x(208)),
	env:           e(x(37), x(236), x(37)),
	system:        e(x(74), x(236), x(74)),
	// contrast: classic's time 66 reads at 3:1; 109 is its lighter sibling.
	time:          e(x(109), x(236), x(109)),
	char_ok:       e(x(76), x(236), x(76)),
	char_err:      e(x(196), x(236), x(196)),
	frame:         e(x(242), x(236), x(246)),
	separator:     e(x(246), x(236), x(246)),
	text_on_block: e(x(250), x(236), x(250)),
	muted:         e(x(244), x(236), x(246)),
};

/// p10k classic on a light background: darker tones on a light gray bar.
const CLASSIC_LIGHT: Table = Table {
	os:            e(x(236), x(254), x(236)),
	context:       e(x(94), x(254), x(94)),
	context_root:  e(x(130), x(254), x(130)),
	dir:           e(x(24), x(254), x(24)),
	dir_anchor:    e(x(25), x(254), x(25)),
	vcs_clean:     e(x(22), x(254), x(22)),
	vcs_dirty:     e(x(94), x(254), x(94)),
	vcs_conflict:  e(x(160), x(254), x(160)),
	status_err:    e(x(124), x(254), x(124)),
	duration:      e(x(240), x(254), x(240)),
	jobs:          e(x(30), x(254), x(30)),
	lang:          e(x(30), x(254), x(30)),
	cloud:         e(x(130), x(254), x(130)),
	env:           e(x(30), x(254), x(30)),
	system:        e(x(31), x(254), x(31)),
	time:          e(x(23), x(254), x(23)),
	char_ok:       e(x(28), x(254), x(28)),
	char_err:      e(x(160), x(254), x(160)),
	frame:         e(x(248), x(254), x(244)),
	separator:     e(x(246), x(254), x(244)),
	text_on_block: e(x(236), x(254), x(236)),
	muted:         e(x(244), x(254), x(242)),
};

/// p10k rainbow: ANSI backgrounds, so dark and light follow the theme alike.
const RAINBOW: Table = Table {
	os:            e(x(7), x(7), x(232)),
	context:       e(x(3), x(0), x(3)),
	context_root:  e(x(1), x(0), x(1)),
	// contrast: rainbow's dir text 254 on ANSI blue reads below 4.5:1; white.
	dir:           e(x(4), x(4), x(15)),
	dir_anchor:    e(x(4), x(4), x(15)),
	vcs_clean:     e(x(2), x(2), x(0)),
	vcs_dirty:     e(x(3), x(3), x(0)),
	vcs_conflict:  e(x(1), x(3), x(1)),
	status_err:    e(x(1), x(1), x(3)),
	duration:      e(x(3), x(3), x(0)),
	jobs:          e(x(6), x(0), x(6)),
	lang:          e(x(2), x(2), x(0)),
	cloud:         e(x(4), x(4), x(7)),
	env:           e(x(4), x(4), x(0)),
	system:        e(x(3), x(0), x(3)),
	time:          e(x(8), x(7), x(0)),
	char_ok:       e(x(76), x(0), x(76)),
	char_err:      e(x(196), x(0), x(196)),
	frame:         e(x(242), x(0), x(242)),
	separator:     e(x(242), x(0), x(242)),
	text_on_block: e(x(7), x(0), x(7)),
	muted:         e(x(8), x(8), x(0)),
};

/// p10k lean: colored text; blocks are the tone with black or white text.
const LEAN_DARK: Table = Table {
	os:            e(x(255), x(255), x(16)),
	context:       e(x(180), x(180), x(16)),
	context_root:  e(x(178), x(178), x(16)),
	dir:           e(x(31), x(31), x(16)),
	dir_anchor:    e(x(39), x(39), x(16)),
	vcs_clean:     e(x(76), x(76), x(16)),
	vcs_dirty:     e(x(178), x(178), x(16)),
	vcs_conflict:  e(x(196), x(196), x(16)),
	status_err:    e(x(160), x(160), x(231)),
	duration:      e(x(101), x(101), x(16)),
	jobs:          e(x(70), x(70), x(16)),
	lang:          e(x(37), x(37), x(16)),
	cloud:         e(x(32), x(32), x(231)),
	env:           e(x(37), x(37), x(16)),
	system:        e(x(178), x(178), x(16)),
	time:          e(x(66), x(66), x(16)),
	char_ok:       e(x(76), x(76), x(16)),
	char_err:      e(x(196), x(196), x(16)),
	frame:         e(x(242), x(242), x(231)),
	separator:     e(x(242), x(242), x(231)),
	text_on_block: e(x(250), x(238), x(255)),
	muted:         e(x(242), x(242), x(231)),
};

/// p10k lean's tones darkened for a light background.
const LEAN_LIGHT: Table = Table {
	os:            e(x(236), x(236), x(231)),
	context:       e(x(94), x(94), x(231)),
	context_root:  e(x(130), x(130), x(231)),
	dir:           e(x(24), x(24), x(231)),
	dir_anchor:    e(x(25), x(25), x(231)),
	vcs_clean:     e(x(28), x(28), x(231)),
	vcs_dirty:     e(x(130), x(130), x(231)),
	vcs_conflict:  e(x(160), x(160), x(231)),
	status_err:    e(x(160), x(160), x(231)),
	duration:      e(x(94), x(94), x(231)),
	jobs:          e(x(28), x(28), x(231)),
	lang:          e(x(30), x(30), x(231)),
	cloud:         e(x(25), x(25), x(231)),
	env:           e(x(30), x(30), x(231)),
	system:        e(x(94), x(94), x(231)),
	time:          e(x(23), x(23), x(231)),
	char_ok:       e(x(28), x(28), x(231)),
	char_err:      e(x(160), x(160), x(231)),
	frame:         e(x(248), x(248), x(16)),
	separator:     e(x(248), x(248), x(16)),
	text_on_block: e(x(236), x(253), x(236)),
	muted:         e(x(244), x(244), x(16)),
};

/// Pure: blue path, gray git and time, magenta prompt character (ANSI).
const PURE: Table = Table {
	os:            e(x(242), x(242), x(231)),
	context:       e(x(242), x(242), x(231)),
	context_root:  e(x(7), x(7), x(16)),
	dir:           e(x(4), x(4), x(231)),
	dir_anchor:    e(x(4), x(4), x(231)),
	vcs_clean:     e(x(242), x(242), x(231)),
	vcs_dirty:     e(x(218), x(218), x(16)),
	vcs_conflict:  e(x(1), x(1), x(231)),
	status_err:    e(x(1), x(1), x(231)),
	duration:      e(x(3), x(3), x(16)),
	jobs:          e(x(6), x(6), x(16)),
	lang:          e(x(242), x(242), x(231)),
	cloud:         e(x(242), x(242), x(231)),
	env:           e(x(242), x(242), x(231)),
	system:        e(x(242), x(242), x(231)),
	time:          e(x(242), x(242), x(231)),
	char_ok:       e(x(5), x(5), x(231)),
	char_err:      e(x(1), x(1), x(231)),
	frame:         e(x(242), x(242), x(231)),
	separator:     e(x(242), x(242), x(231)),
	text_on_block: e(x(242), x(238), x(255)),
	muted:         e(x(242), x(242), x(231)),
};

/// Starship's default module styles (bold ANSI), shared by Spaceship and
/// Robbyrussell.
const STARSHIP: Table = Table {
	os:            e(x(7), x(7), x(16)),
	context:       e(x(3), x(3), x(16)),
	context_root:  e(x(1), x(1), x(231)),
	dir:           e(x(6), x(6), x(16)),
	dir_anchor:    e(x(6), x(6), x(16)),
	vcs_clean:     e(x(5), x(5), x(16)),
	vcs_dirty:     e(x(1), x(1), x(231)),
	vcs_conflict:  e(x(1), x(1), x(231)),
	status_err:    e(x(1), x(1), x(231)),
	duration:      e(x(3), x(3), x(16)),
	jobs:          e(x(4), x(4), x(231)),
	lang:          e(x(2), x(2), x(16)),
	cloud:         e(x(3), x(3), x(16)),
	env:           e(x(3), x(3), x(16)),
	system:        e(x(5), x(5), x(16)),
	time:          e(x(3), x(3), x(16)),
	char_ok:       e(x(2), x(2), x(16)),
	char_err:      e(x(1), x(1), x(231)),
	frame:         e(x(8), x(8), x(231)),
	separator:     e(x(8), x(8), x(231)),
	text_on_block: e(x(7), x(8), x(231)),
	muted:         e(x(8), x(8), x(231)),
};

/// agnoster: black context, blue path, green/yellow git (ANSI).
const AGNOSTER: Table = Table {
	os:            e(x(8), x(0), x(7)),
	context:       e(x(8), x(0), x(7)),
	context_root:  e(x(3), x(0), x(3)),
	// contrast: agnoster's black dir text on ANSI blue reads at 4.3:1; white.
	dir:           e(x(4), x(4), x(15)),
	dir_anchor:    e(x(4), x(4), x(15)),
	vcs_clean:     e(x(2), x(2), x(0)),
	vcs_dirty:     e(x(3), x(3), x(0)),
	vcs_conflict:  e(x(1), x(3), x(1)),
	status_err:    e(x(1), x(0), x(1)),
	duration:      e(x(3), x(0), x(3)),
	jobs:          e(x(6), x(0), x(6)),
	lang:          e(x(4), x(4), x(15)),
	cloud:         e(x(4), x(4), x(15)),
	env:           e(x(4), x(4), x(15)),
	system:        e(x(6), x(0), x(6)),
	time:          e(x(8), x(7), x(0)),
	char_ok:       e(x(4), x(0), x(4)),
	char_err:      e(x(1), x(0), x(1)),
	frame:         e(x(8), x(0), x(8)),
	separator:     e(x(8), x(0), x(8)),
	text_on_block: e(x(7), x(0), x(7)),
	muted:         e(x(8), x(0), x(8)),
};

/// Catppuccin Mocha (the `catppuccin-powerline` preset: crust on accents).
const CATPPUCCIN_MOCHA: Table = Table {
	os:            e(h(0xf38ba8), h(0xf38ba8), h(0x11111b)),
	context:       e(h(0xf38ba8), h(0xf38ba8), h(0x11111b)),
	context_root:  e(h(0xeba0ac), h(0xeba0ac), h(0x11111b)),
	dir:           e(h(0xfab387), h(0xfab387), h(0x11111b)),
	dir_anchor:    e(h(0xfab387), h(0xfab387), h(0x11111b)),
	vcs_clean:     e(h(0xf9e2af), h(0xf9e2af), h(0x11111b)),
	vcs_dirty:     e(h(0xeba0ac), h(0xeba0ac), h(0x11111b)),
	vcs_conflict:  e(h(0xf38ba8), h(0xf38ba8), h(0x11111b)),
	status_err:    e(h(0xf38ba8), h(0xf38ba8), h(0x11111b)),
	duration:      e(h(0xcba6f7), h(0xcba6f7), h(0x11111b)),
	jobs:          e(h(0x89dceb), h(0x89dceb), h(0x11111b)),
	lang:          e(h(0xa6e3a1), h(0xa6e3a1), h(0x11111b)),
	cloud:         e(h(0x74c7ec), h(0x74c7ec), h(0x11111b)),
	env:           e(h(0x74c7ec), h(0x74c7ec), h(0x11111b)),
	system:        e(h(0x94e2d5), h(0x94e2d5), h(0x11111b)),
	time:          e(h(0xb4befe), h(0xb4befe), h(0x11111b)),
	char_ok:       e(h(0xa6e3a1), h(0xa6e3a1), h(0x11111b)),
	char_err:      e(h(0xf38ba8), h(0xf38ba8), h(0x11111b)),
	frame:         e(h(0x6c7086), h(0x313244), h(0x9399b2)),
	separator:     e(h(0x6c7086), h(0x313244), h(0x9399b2)),
	text_on_block: e(h(0xcdd6f4), h(0x313244), h(0xcdd6f4)),
	muted:         e(h(0x7f849c), h(0x313244), h(0x9399b2)),
};

/// Catppuccin Latte. contrast: the preset's Latte crust text on Latte accents
/// reads near 2:1, so blocks take Mocha's crust (dark) or Latte's base.
const CATPPUCCIN_LATTE: Table = Table {
	os:            e(h(0xd20f39), h(0xd20f39), h(0xeff1f5)),
	context:       e(h(0xd20f39), h(0xd20f39), h(0xeff1f5)),
	context_root:  e(h(0xe64553), h(0xe64553), h(0x11111b)),
	dir:           e(h(0xfe640b), h(0xfe640b), h(0x11111b)),
	dir_anchor:    e(h(0xfe640b), h(0xfe640b), h(0x11111b)),
	vcs_clean:     e(h(0xdf8e1d), h(0xdf8e1d), h(0x11111b)),
	vcs_dirty:     e(h(0xe64553), h(0xe64553), h(0x11111b)),
	vcs_conflict:  e(h(0xd20f39), h(0xd20f39), h(0xeff1f5)),
	status_err:    e(h(0xd20f39), h(0xd20f39), h(0xeff1f5)),
	duration:      e(h(0x8839ef), h(0x8839ef), h(0xeff1f5)),
	jobs:          e(h(0x04a5e5), h(0x04a5e5), h(0x11111b)),
	lang:          e(h(0x40a02b), h(0x40a02b), h(0x11111b)),
	cloud:         e(h(0x209fb5), h(0x209fb5), h(0x11111b)),
	env:           e(h(0x209fb5), h(0x209fb5), h(0x11111b)),
	system:        e(h(0x179299), h(0x179299), h(0x11111b)),
	time:          e(h(0x7287fd), h(0x7287fd), h(0x11111b)),
	char_ok:       e(h(0x40a02b), h(0x40a02b), h(0x11111b)),
	char_err:      e(h(0xd20f39), h(0xd20f39), h(0xeff1f5)),
	frame:         e(h(0x9ca0b0), h(0xccd0da), h(0x5c5f77)),
	separator:     e(h(0x9ca0b0), h(0xccd0da), h(0x5c5f77)),
	text_on_block: e(h(0x4c4f69), h(0xccd0da), h(0x4c4f69)),
	muted:         e(h(0x8c8fa1), h(0xccd0da), h(0x5c5f77)),
};

/// Gruvbox dark (`gruvbox-rainbow`). contrast: the preset's fg0 text on the
/// neutral accents reads near 2:1; accents carry `bg0_h` text instead.
const GRUVBOX_DARK: Table = Table {
	os:            e(h(0xfe8019), h(0xfe8019), h(0x1d2021)),
	context:       e(h(0xfe8019), h(0xfe8019), h(0x1d2021)),
	context_root:  e(h(0xfb4934), h(0xfb4934), h(0x1d2021)),
	dir:           e(h(0xfabd2f), h(0xd79921), h(0x1d2021)),
	dir_anchor:    e(h(0xfabd2f), h(0xd79921), h(0x1d2021)),
	vcs_clean:     e(h(0x8ec07c), h(0x689d6a), h(0x1d2021)),
	vcs_dirty:     e(h(0xfe8019), h(0xfe8019), h(0x1d2021)),
	vcs_conflict:  e(h(0xfb4934), h(0xcc241d), h(0xfbf1c7)),
	status_err:    e(h(0xfb4934), h(0xcc241d), h(0xfbf1c7)),
	duration:      e(h(0xd3869b), h(0xd3869b), h(0x1d2021)),
	jobs:          e(h(0x83a598), h(0x83a598), h(0x1d2021)),
	lang:          e(h(0x83a598), h(0x83a598), h(0x1d2021)),
	cloud:         e(h(0x83a598), h(0x665c54), h(0xfbf1c7)),
	env:           e(h(0x83a598), h(0x665c54), h(0xfbf1c7)),
	system:        e(h(0xd3869b), h(0xd3869b), h(0x1d2021)),
	time:          e(h(0xebdbb2), h(0x3c3836), h(0xfbf1c7)),
	char_ok:       e(h(0xb8bb26), h(0xb8bb26), h(0x1d2021)),
	char_err:      e(h(0xfb4934), h(0xcc241d), h(0xfbf1c7)),
	frame:         e(h(0x665c54), h(0x3c3836), h(0xa89984)),
	separator:     e(h(0x665c54), h(0x3c3836), h(0xa89984)),
	text_on_block: e(h(0xebdbb2), h(0x504945), h(0xfbf1c7)),
	muted:         e(h(0x928374), h(0x3c3836), h(0xa89984)),
};

/// Gruvbox light: faded accents as text; the same chips as dark.
const GRUVBOX_LIGHT: Table = Table {
	os:            e(h(0xaf3a03), h(0xfe8019), h(0x1d2021)),
	context:       e(h(0xaf3a03), h(0xfe8019), h(0x1d2021)),
	context_root:  e(h(0x9d0006), h(0xfb4934), h(0x1d2021)),
	dir:           e(h(0xb57614), h(0xd79921), h(0x1d2021)),
	dir_anchor:    e(h(0xb57614), h(0xd79921), h(0x1d2021)),
	vcs_clean:     e(h(0x427b58), h(0x689d6a), h(0x1d2021)),
	vcs_dirty:     e(h(0xaf3a03), h(0xfe8019), h(0x1d2021)),
	vcs_conflict:  e(h(0x9d0006), h(0xcc241d), h(0xfbf1c7)),
	status_err:    e(h(0x9d0006), h(0xcc241d), h(0xfbf1c7)),
	duration:      e(h(0x8f3f71), h(0xd3869b), h(0x1d2021)),
	jobs:          e(h(0x076678), h(0x83a598), h(0x1d2021)),
	lang:          e(h(0x076678), h(0x83a598), h(0x1d2021)),
	cloud:         e(h(0x076678), h(0xd5c4a1), h(0x282828)),
	env:           e(h(0x076678), h(0xd5c4a1), h(0x282828)),
	system:        e(h(0x8f3f71), h(0xd3869b), h(0x1d2021)),
	time:          e(h(0x504945), h(0xebdbb2), h(0x3c3836)),
	char_ok:       e(h(0x79740e), h(0xb8bb26), h(0x1d2021)),
	char_err:      e(h(0x9d0006), h(0xcc241d), h(0xfbf1c7)),
	frame:         e(h(0xbdae93), h(0xebdbb2), h(0x7c6f64)),
	separator:     e(h(0xbdae93), h(0xebdbb2), h(0x7c6f64)),
	text_on_block: e(h(0x3c3836), h(0xd5c4a1), h(0x282828)),
	muted:         e(h(0x7c6f64), h(0xebdbb2), h(0x665c54)),
};

/// `pastel-powerline`: mid-tone blocks, readable on either background; the
/// preset's default-foreground text becomes black or white per block.
const PASTEL: Table = Table {
	os:            e(h(0x9a348e), h(0x9a348e), h(0xffffff)),
	context:       e(h(0x9a348e), h(0x9a348e), h(0xffffff)),
	context_root:  e(h(0xc0392b), h(0xc0392b), h(0xffffff)),
	dir:           e(h(0xda627d), h(0xda627d), h(0x1c1c1c)),
	dir_anchor:    e(h(0xda627d), h(0xda627d), h(0x1c1c1c)),
	vcs_clean:     e(h(0xfca17d), h(0xfca17d), h(0x1c1c1c)),
	vcs_dirty:     e(h(0xf4845f), h(0xf4845f), h(0x1c1c1c)),
	vcs_conflict:  e(h(0xc0392b), h(0xc0392b), h(0xffffff)),
	status_err:    e(h(0xc0392b), h(0xc0392b), h(0xffffff)),
	duration:      e(h(0x86bbd8), h(0x86bbd8), h(0x1c1c1c)),
	jobs:          e(h(0x06969a), h(0x06969a), h(0x1c1c1c)),
	lang:          e(h(0x86bbd8), h(0x86bbd8), h(0x1c1c1c)),
	cloud:         e(h(0x06969a), h(0x06969a), h(0x1c1c1c)),
	env:           e(h(0x06969a), h(0x06969a), h(0x1c1c1c)),
	system:        e(h(0x9a348e), h(0x9a348e), h(0xffffff)),
	time:          e(h(0x33658a), h(0x33658a), h(0xffffff)),
	char_ok:       e(h(0x06969a), h(0x06969a), h(0x1c1c1c)),
	char_err:      e(h(0xda627d), h(0xda627d), h(0x1c1c1c)),
	frame:         e(h(0x33658a), h(0x33658a), h(0xffffff)),
	separator:     e(h(0x33658a), h(0x33658a), h(0xffffff)),
	text_on_block: e(h(0x33658a), h(0x33658a), h(0xffffff)),
	muted:         e(h(0x7a7a8c), h(0x5a5a6c), h(0xffffff)),
};

/// `tokyo-night`. contrast: the preset's light dir text on #769ff0 (1.9:1)
/// and blue git text on #394260 (4:1) became dark navy and #c0caf5.
const TOKYO_NIGHT: Table = Table {
	os:            e(h(0xa3aed2), h(0xa3aed2), h(0x090c0c)),
	context:       e(h(0xa3aed2), h(0xa3aed2), h(0x090c0c)),
	context_root:  e(h(0xf7768e), h(0xf7768e), h(0x1a1b26)),
	dir:           e(h(0x769ff0), h(0x769ff0), h(0x1d2230)),
	dir_anchor:    e(h(0x769ff0), h(0x769ff0), h(0x1d2230)),
	vcs_clean:     e(h(0x769ff0), h(0x394260), h(0xc0caf5)),
	vcs_dirty:     e(h(0xe0af68), h(0x394260), h(0xe0af68)),
	vcs_conflict:  e(h(0xf7768e), h(0x394260), h(0xf7768e)),
	status_err:    e(h(0xf7768e), h(0x212736), h(0xf7768e)),
	duration:      e(h(0xa0a9cb), h(0x212736), h(0xa0a9cb)),
	jobs:          e(h(0x769ff0), h(0x212736), h(0x769ff0)),
	lang:          e(h(0x769ff0), h(0x212736), h(0x769ff0)),
	cloud:         e(h(0x769ff0), h(0x212736), h(0x769ff0)),
	env:           e(h(0x769ff0), h(0x212736), h(0x769ff0)),
	system:        e(h(0x769ff0), h(0x212736), h(0x769ff0)),
	time:          e(h(0xa0a9cb), h(0x1d2230), h(0xa0a9cb)),
	char_ok:       e(h(0x9ece6a), h(0x212736), h(0x9ece6a)),
	char_err:      e(h(0xf7768e), h(0x212736), h(0xf7768e)),
	frame:         e(h(0x3b4261), h(0x1d2230), h(0x737aa2)),
	separator:     e(h(0x3b4261), h(0x1d2230), h(0x737aa2)),
	text_on_block: e(h(0xc0caf5), h(0x212736), h(0xc0caf5)),
	muted:         e(h(0x565f89), h(0x1d2230), h(0x737aa2)),
};

/// Tokyo Night Day for light backgrounds.
const TOKYO_NIGHT_DAY: Table = Table {
	os:            e(h(0x6172b0), h(0xa8aecb), h(0x1f2335)),
	context:       e(h(0x6172b0), h(0xa8aecb), h(0x1f2335)),
	context_root:  e(h(0xf52a65), h(0xf52a65), h(0xffffff)),
	dir:           e(h(0x2e7de9), h(0x3760bf), h(0xffffff)),
	dir_anchor:    e(h(0x2e7de9), h(0x3760bf), h(0xffffff)),
	vcs_clean:     e(h(0x3760bf), h(0xc4c8da), h(0x1f2335)),
	vcs_dirty:     e(h(0x8c6c3e), h(0xc4c8da), h(0x1f2335)),
	vcs_conflict:  e(h(0xf52a65), h(0xc4c8da), h(0x1f2335)),
	status_err:    e(h(0xf52a65), h(0xf52a65), h(0xffffff)),
	duration:      e(h(0x6172b0), h(0xd0d5e3), h(0x1f2335)),
	jobs:          e(h(0x3760bf), h(0xd0d5e3), h(0x1f2335)),
	lang:          e(h(0x3760bf), h(0xc4c8da), h(0x1f2335)),
	cloud:         e(h(0x3760bf), h(0xc4c8da), h(0x1f2335)),
	env:           e(h(0x3760bf), h(0xc4c8da), h(0x1f2335)),
	system:        e(h(0x3760bf), h(0xc4c8da), h(0x1f2335)),
	time:          e(h(0x6172b0), h(0xd0d5e3), h(0x1f2335)),
	char_ok:       e(h(0x587539), h(0xd0d5e3), h(0x587539)),
	char_err:      e(h(0xf52a65), h(0xd0d5e3), h(0xf52a65)),
	frame:         e(h(0xa8aecb), h(0xd0d5e3), h(0x6172b0)),
	separator:     e(h(0xa8aecb), h(0xd0d5e3), h(0x6172b0)),
	text_on_block: e(h(0x3760bf), h(0xd0d5e3), h(0x1f2335)),
	muted:         e(h(0x8990b3), h(0xd0d5e3), h(0x6172b0)),
};

/// Nord on Polar Night: Frost and Aurora blocks with Polar Night text.
const NORD_DARK: Table = Table {
	os:            e(h(0xd8dee9), h(0x434c5e), h(0xeceff4)),
	context:       e(h(0xd8dee9), h(0x434c5e), h(0xeceff4)),
	context_root:  e(h(0xbf616a), h(0xbf616a), h(0x2e3440)),
	dir:           e(h(0x88c0d0), h(0x88c0d0), h(0x2e3440)),
	dir_anchor:    e(h(0x8fbcbb), h(0x88c0d0), h(0x2e3440)),
	vcs_clean:     e(h(0xa3be8c), h(0xa3be8c), h(0x2e3440)),
	vcs_dirty:     e(h(0xebcb8b), h(0xebcb8b), h(0x2e3440)),
	vcs_conflict:  e(h(0xbf616a), h(0xbf616a), h(0x2e3440)),
	status_err:    e(h(0xbf616a), h(0xbf616a), h(0x2e3440)),
	duration:      e(h(0xb48ead), h(0xb48ead), h(0x2e3440)),
	jobs:          e(h(0x81a1c1), h(0x81a1c1), h(0x2e3440)),
	lang:          e(h(0x8fbcbb), h(0x8fbcbb), h(0x2e3440)),
	cloud:         e(h(0x81a1c1), h(0x81a1c1), h(0x2e3440)),
	env:           e(h(0x81a1c1), h(0x81a1c1), h(0x2e3440)),
	system:        e(h(0xd08770), h(0xd08770), h(0x2e3440)),
	time:          e(h(0xd8dee9), h(0x4c566a), h(0xeceff4)),
	char_ok:       e(h(0xa3be8c), h(0xa3be8c), h(0x2e3440)),
	char_err:      e(h(0xbf616a), h(0xbf616a), h(0x2e3440)),
	frame:         e(h(0x4c566a), h(0x3b4252), h(0xd8dee9)),
	separator:     e(h(0x4c566a), h(0x3b4252), h(0xd8dee9)),
	text_on_block: e(h(0xe5e9f0), h(0x434c5e), h(0xeceff4)),
	muted:         e(h(0x616e88), h(0x3b4252), h(0xd8dee9)),
};

/// Nord on Snow Storm: Snow Storm blocks for the neutral roles, Frost and
/// Aurora accents (darkened for text on a light background, not part of
/// Nord's palette) for the rest.
const NORD_LIGHT: Table = Table {
	os:            e(h(0x4c566a), h(0xd8dee9), h(0x2e3440)),
	context:       e(h(0x4c566a), h(0xd8dee9), h(0x2e3440)),
	context_root:  e(h(0xa5404a), h(0xbf616a), h(0x2e3440)),
	dir:           e(h(0x5e81ac), h(0x88c0d0), h(0x2e3440)),
	dir_anchor:    e(h(0x4a6a94), h(0x88c0d0), h(0x2e3440)),
	vcs_clean:     e(h(0x5f7f45), h(0xa3be8c), h(0x2e3440)),
	vcs_dirty:     e(h(0x9a7a2c), h(0xebcb8b), h(0x2e3440)),
	vcs_conflict:  e(h(0xa5404a), h(0xbf616a), h(0x2e3440)),
	status_err:    e(h(0xa5404a), h(0xbf616a), h(0x2e3440)),
	duration:      e(h(0x8a6683), h(0xb48ead), h(0x2e3440)),
	jobs:          e(h(0x5e81ac), h(0x81a1c1), h(0x2e3440)),
	lang:          e(h(0x4f8a89), h(0x8fbcbb), h(0x2e3440)),
	cloud:         e(h(0x5e81ac), h(0x81a1c1), h(0x2e3440)),
	env:           e(h(0x5e81ac), h(0x81a1c1), h(0x2e3440)),
	system:        e(h(0xa8624c), h(0xd08770), h(0x2e3440)),
	time:          e(h(0x4c566a), h(0xe5e9f0), h(0x3b4252)),
	char_ok:       e(h(0x5f7f45), h(0xa3be8c), h(0x2e3440)),
	char_err:      e(h(0xa5404a), h(0xbf616a), h(0x2e3440)),
	frame:         e(h(0xd8dee9), h(0xe5e9f0), h(0x4c566a)),
	separator:     e(h(0xd8dee9), h(0xe5e9f0), h(0x4c566a)),
	text_on_block: e(h(0x3b4252), h(0xd8dee9), h(0x2e3440)),
	muted:         e(h(0x7b88a1), h(0xe5e9f0), h(0x4c566a)),
};

/// Dracula: accent blocks with background-colored text.
const DRACULA: Table = Table {
	os:            e(h(0xf8f8f2), h(0x44475a), h(0xf8f8f2)),
	context:       e(h(0xf8f8f2), h(0x44475a), h(0xf8f8f2)),
	context_root:  e(h(0xff5555), h(0xff5555), h(0x282a36)),
	dir:           e(h(0xbd93f9), h(0xbd93f9), h(0x282a36)),
	dir_anchor:    e(h(0xbd93f9), h(0xbd93f9), h(0x282a36)),
	vcs_clean:     e(h(0x50fa7b), h(0x50fa7b), h(0x282a36)),
	vcs_dirty:     e(h(0xffb86c), h(0xffb86c), h(0x282a36)),
	vcs_conflict:  e(h(0xff5555), h(0xff5555), h(0x282a36)),
	status_err:    e(h(0xff5555), h(0xff5555), h(0x282a36)),
	duration:      e(h(0xf1fa8c), h(0xf1fa8c), h(0x282a36)),
	jobs:          e(h(0x8be9fd), h(0x8be9fd), h(0x282a36)),
	lang:          e(h(0x8be9fd), h(0x8be9fd), h(0x282a36)),
	cloud:         e(h(0x8be9fd), h(0x8be9fd), h(0x282a36)),
	env:           e(h(0xff79c6), h(0xff79c6), h(0x282a36)),
	system:        e(h(0xff79c6), h(0xff79c6), h(0x282a36)),
	time:          e(h(0x6272a4), h(0x44475a), h(0xf8f8f2)),
	char_ok:       e(h(0x50fa7b), h(0x50fa7b), h(0x282a36)),
	char_err:      e(h(0xff5555), h(0xff5555), h(0x282a36)),
	frame:         e(h(0x6272a4), h(0x44475a), h(0xf8f8f2)),
	separator:     e(h(0x6272a4), h(0x44475a), h(0xf8f8f2)),
	text_on_block: e(h(0xf8f8f2), h(0x44475a), h(0xf8f8f2)),
	muted:         e(h(0x6272a4), h(0x44475a), h(0xbfbfbf)),
};

/// Alucard (Dracula's light theme): dark accents with background text.
const ALUCARD: Table = Table {
	os:            e(h(0x1f1f1f), h(0xcfcfde), h(0x1f1f1f)),
	context:       e(h(0x1f1f1f), h(0xcfcfde), h(0x1f1f1f)),
	context_root:  e(h(0xcb3a2a), h(0xcb3a2a), h(0xfffbeb)),
	dir:           e(h(0x644ac9), h(0x644ac9), h(0xfffbeb)),
	dir_anchor:    e(h(0x644ac9), h(0x644ac9), h(0xfffbeb)),
	vcs_clean:     e(h(0x14710a), h(0x14710a), h(0xfffbeb)),
	vcs_dirty:     e(h(0x846e15), h(0x846e15), h(0xfffbeb)),
	vcs_conflict:  e(h(0xcb3a2a), h(0xcb3a2a), h(0xfffbeb)),
	status_err:    e(h(0xcb3a2a), h(0xcb3a2a), h(0xfffbeb)),
	duration:      e(h(0xa34d14), h(0xa34d14), h(0xfffbeb)),
	jobs:          e(h(0x036a96), h(0x036a96), h(0xfffbeb)),
	lang:          e(h(0x036a96), h(0x036a96), h(0xfffbeb)),
	cloud:         e(h(0x036a96), h(0x036a96), h(0xfffbeb)),
	env:           e(h(0xa3144d), h(0xa3144d), h(0xfffbeb)),
	system:        e(h(0xa3144d), h(0xa3144d), h(0xfffbeb)),
	time:          e(h(0x6c664b), h(0xcfcfde), h(0x1f1f1f)),
	char_ok:       e(h(0x14710a), h(0x14710a), h(0xfffbeb)),
	char_err:      e(h(0xcb3a2a), h(0xcb3a2a), h(0xfffbeb)),
	frame:         e(h(0x6c664b), h(0xcfcfde), h(0x1f1f1f)),
	separator:     e(h(0x6c664b), h(0xcfcfde), h(0x1f1f1f)),
	text_on_block: e(h(0x1f1f1f), h(0xcfcfde), h(0x1f1f1f)),
	muted:         e(h(0x6c664b), h(0xcfcfde), h(0x4a4636)),
};

/// Grays on a dark background; emphasis by lightness alone.
const MONO_DARK: Table = Table {
	os:            e(x(250), x(238), x(255)),
	context:       e(x(250), x(238), x(255)),
	context_root:  e(x(255), x(250), x(232)),
	dir:           e(x(255), x(240), x(255)),
	dir_anchor:    e(x(255), x(240), x(255)),
	vcs_clean:     e(x(252), x(238), x(252)),
	vcs_dirty:     e(x(255), x(244), x(232)),
	vcs_conflict:  e(x(255), x(252), x(232)),
	status_err:    e(x(255), x(252), x(232)),
	duration:      e(x(248), x(238), x(250)),
	jobs:          e(x(248), x(238), x(250)),
	lang:          e(x(250), x(237), x(250)),
	cloud:         e(x(250), x(237), x(250)),
	env:           e(x(250), x(237), x(250)),
	system:        e(x(250), x(237), x(250)),
	time:          e(x(246), x(236), x(250)),
	char_ok:       e(x(250), x(238), x(250)),
	char_err:      e(x(255), x(252), x(232)),
	frame:         e(x(240), x(236), x(245)),
	separator:     e(x(240), x(236), x(245)),
	text_on_block: e(x(252), x(238), x(252)),
	muted:         e(x(242), x(236), x(245)),
};

/// Grays on a light background.
const MONO_LIGHT: Table = Table {
	os:            e(x(238), x(253), x(236)),
	context:       e(x(238), x(253), x(236)),
	context_root:  e(x(232), x(236), x(255)),
	dir:           e(x(232), x(250), x(232)),
	dir_anchor:    e(x(232), x(250), x(232)),
	vcs_clean:     e(x(236), x(252), x(234)),
	vcs_dirty:     e(x(232), x(241), x(255)),
	vcs_conflict:  e(x(232), x(236), x(255)),
	status_err:    e(x(232), x(236), x(255)),
	duration:      e(x(240), x(253), x(238)),
	jobs:          e(x(240), x(253), x(238)),
	lang:          e(x(238), x(252), x(236)),
	cloud:         e(x(238), x(252), x(236)),
	env:           e(x(238), x(252), x(236)),
	system:        e(x(238), x(252), x(236)),
	time:          e(x(242), x(254), x(238)),
	char_ok:       e(x(236), x(252), x(236)),
	char_err:      e(x(232), x(236), x(255)),
	frame:         e(x(248), x(254), x(244)),
	separator:     e(x(248), x(254), x(244)),
	text_on_block: e(x(236), x(252), x(234)),
	muted:         e(x(246), x(254), x(242)),
};

#[cfg(test)]
mod tests {
	use super::*;
	use crate::colors::{Palette as Screen, Theme};

	/// kitty's default colors on black, or the same table on white.
	fn screen_for(dark: bool) -> Screen {
		let mut theme = Theme::default();
		if !dark {
			theme.background = Rgb8::new(0xff, 0xff, 0xff);
			theme.foreground = Rgb8::new(0x1c, 0x1c, 0x1c);
		}
		Screen::new(theme)
	}

	/// What the screen hands the renderer: its resolved colors.
	fn term(screen: &Screen) -> TermColors {
		TermColors {
			fg:   screen.default_fg().0,
			bg:   screen.default_bg().0,
			ansi: std::array::from_fn(|index| screen.palette(index as u8).0),
		}
	}

	fn rgb(screen: &Screen, color: Color) -> Rgb8 {
		match color {
			Color::Default => screen.default_fg(),
			Color::Indexed(index) => screen.palette(index),
			Color::Rgb(rgb) => rgb,
		}
	}

	#[test]
	fn palettes_cover_every_role_in_both_variants() {
		for &palette in Palette::ALL {
			for dark in [true, false] {
				for &role in Role::ALL {
					let c = colors(palette, role, dark);
					assert!(
						c.text != Color::Default
							&& c.block != Color::Default
							&& c.on_block != Color::Default,
						"{palette:?} {role:?} dark={dark}: {c:?}"
					);
				}
			}
		}
	}

	#[test]
	fn palettes_main_roles_read_on_their_blocks() {
		let main = [Role::Dir, Role::VcsClean, Role::VcsDirty, Role::Time, Role::TextOnBlock];
		let mut failures = Vec::new();
		for &palette in Palette::ALL {
			for dark in [true, false] {
				let screen = screen_for(dark);
				for role in main {
					let c = colors(palette, role, dark);
					let ratio = rgb(&screen, c.on_block).contrast(rgb(&screen, c.block));
					if ratio < 4.5 {
						failures.push(format!("{palette:?} {role:?} dark={dark}: {ratio:.2}"));
					}
				}
			}
		}
		assert!(failures.is_empty(), "below 4.5:1:\n{}", failures.join("\n"));
	}

	#[test]
	fn palettes_aiden_follows_the_theme() {
		let mut screen = screen_for(true);
		let before = aiden_tinted(Role::VcsClean, &term(&screen));
		let mut theme = *screen.theme();
		theme.palette[2] = Rgb8::new(0x00, 0x80, 0x40);
		theme.background = Rgb8::new(0xfa, 0xfa, 0xf0);
		theme.foreground = Rgb8::new(0x20, 0x20, 0x20);
		screen.set_theme(theme);
		let after = aiden_tinted(Role::VcsClean, &term(&screen));
		assert_ne!(before, after);
		assert_eq!(after.text, Color::Rgb(Rgb8::new(0x00, 0x80, 0x40)));
		assert_eq!(after.block, Color::Rgb(mix(Rgb8::new(0x00, 0x80, 0x40), theme.background, 0.14)));
		for dark in [true, false] {
			let screen = screen_for(dark);
			for &role in Role::ALL {
				let c = aiden_tinted(role, &term(&screen));
				let (Color::Rgb(on), Color::Rgb(block)) = (c.on_block, c.block) else {
					unreachable!()
				};
				if matches!(
					role,
					Role::Dir | Role::VcsClean | Role::VcsDirty | Role::Time | Role::TextOnBlock
				) {
					assert!(on.contrast(block) >= 4.5, "aiden {role:?} dark={dark}");
				}
			}
		}
		// The static table is ANSI indices: the theme resolves them.
		assert_eq!(colors(Palette::Aiden, Role::VcsClean, true).text, Color::Indexed(2));
	}
}
