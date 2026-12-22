//! Colors per theme: the palette slots a document stores resolved to the
//! light or dark theme, and the chrome the editor draws over the shapes.
//!
//! A [`Swatch`] means the same hue in both themes: ink (slot 0) is near-black
//! in the light theme and near-white in the dark one, paper (slot 15) is the
//! page itself. Slots used as *fills* resolve through their own table: in the
//! dark theme a fill is a dark tint of its hue, so an outline or label drawn in
//! ink stays legible on it (the old engine painted pale fills as near-white
//! slabs under white text). The light theme's fills are its palette,
//! unchanged.
//!
//! Chrome colors (selection accent, page, grid, guides, handles, readout pill)
//! can be overridden from CSS custom properties on the canvas node
//! ([`Overrides`]), with the theme's values as fallbacks.

use std::fmt;

use aiden_color::{Rgb8, Rgba};
use aiden_ui::{
	ComputedStyle, VarColor,
	css::{Binding, Scheme, Value, Variables},
};

use crate::model::{Color, Swatch};

/// The light palette, slots `@0`–`@f` (both old engines' values).
const LIGHT: [u32; 16] = [
	0x0f172a, 0xef4444, 0xf59e0b, 0xeab308, 0x22c55e, 0x10b981, 0x06b6d4, 0x0ea5e9, 0x2563eb,
	0x7c3aed, 0xec4899, 0x6366f1, 0x475569, 0x94a3b8, 0xcbd5e1, 0xffffff,
];

/// The dark palette, slots `@0`–`@f` (both old engines' values).
const DARK: [u32; 16] = [
	0xe8e8ea, 0xf87171, 0xfbbf24, 0xfacc15, 0x4ade80, 0x34d399, 0x22d3ee, 0x38bdf8, 0x60a5fa,
	0xa78bfa, 0xf472b6, 0x818cf8, 0x94a3b8, 0xcbd5e1, 0xd4d4d8, 0x1c1e21,
];

/// The default ink for a slot, before any canvas-specific page override.
fn swatch_ink(s: Swatch, dark: bool) -> Rgb8 {
	let palette = if dark { &DARK } else { &LIGHT };
	Rgb8::from_u32(palette[usize::from(s.index())])
}

/// Canvas ink on a UI element, following its inherited color scheme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InkColor(pub Color);

impl Binding for InkColor {
	fn resolve(&self, vars: &mut dyn Variables) -> Option<Value> {
		Some(Value::Color(match self.0 {
			Color::Swatch(s) => swatch_ink(s, vars.scheme() == Scheme::Dark).into(),
			Color::Rgba(color) => color.into(),
		}))
	}
}

impl fmt::Display for InkColor {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.0 {
			Color::Swatch(s) => {
				write!(f, "light-dark({}, {})", swatch_ink(s, false), swatch_ink(s, true))
			},
			Color::Rgba(color) => color.fmt(f),
		}
	}
}

/// The dark theme's fills: each slot's palette hue (Oklch) at lightness
/// 0.38–0.45 and chroma 0.075 for the colors, the slates keeping their own
/// faint chroma (muted 0.40, light 0.37, pale 0.33), so ink reads on top
/// and every slot stays in its hue family; neighbours that share a family
/// (orange and yellow, green and emerald, cyan and sky) part by lightness.
/// Ink stays ink and paper stays paper.
const DARK_FILLS: [u32; 16] = [
	0xe8e8ea, 0x6a3635, 0x553e05, 0x64541e, 0x2d5b3b, 0x0e4f37, 0x02515d, 0x064963, 0x2a496f,
	0x4a3f6c, 0x65364d, 0x3e4370, 0x424851, 0x3c4045, 0x353538, 0x1c1e21,
];

/// Sticky notes' paper over the light page: each slot's hue as a soft
/// pastel (Tailwind's 200 step of it), paper white. Ink reads on every one.
const LIGHT_NOTES: [u32; 16] = [
	0xe4e4e7, 0xfecaca, 0xfed7aa, 0xfef08a, 0xbbf7d0, 0xa7f3d0, 0xa5f3fc, 0xbae6fd, 0xbfdbfe,
	0xddd6fe, 0xfbcfe8, 0xc7d2fe, 0xcbd5e1, 0xe2e8f0, 0xf1f5f9, 0xffffff,
];

/// Sticky notes' paper over the dark page: each hue deep and muted, a step
/// lighter and more colorful than the dark fills so a note stands off the
/// page, the ink (near-white there) reading on every one; paper a lift
/// over the page.
const DARK_NOTES: [u32; 16] = [
	0x3f3f46, 0x7a3030, 0x763f16, 0x665712, 0x22603a, 0x0f5a45, 0x0d5866, 0x104f73, 0x27467f,
	0x4c3b82, 0x762e57, 0x363f80, 0x3e4756, 0x4a5261, 0x52575f, 0x2a2d32,
];

/// How far a pattern fill's ground ([`Theme::faint`]) is from the page to
/// the fill color.
const FAINT: f32 = 0.2;

/// Grid ink over the light page.
const LIGHT_GRID: u32 = 0xcfd3dd;
/// Grid ink over the dark page.
const DARK_GRID: u32 = 0x303640;
/// Snap guides in both themes.
const GUIDE: u32 = 0x06b6d4;
/// The readout pill's fill over the light page (`#111827` at 86%).
const PILL: u32 = 0x111827;
/// The readout pill's fill over the dark page, a step lighter than it.
const DARK_PILL: u32 = 0x3b414b;

/// The colors the editor draws its chrome in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
	/// Selection box, handles' rims, hover outline, marquee, lasso.
	pub accent:    Rgba,
	/// The page under the shapes (also palette slot 15).
	pub page:      Rgba,
	/// Paper dots and lines.
	pub grid:      Rgba,
	/// Snap guides.
	pub guide:     Rgba,
	/// The halo under snap guides.
	pub halo:      Rgba,
	/// Handles' fill.
	pub handle:    Rgba,
	/// The readout pill's fill.
	pub pill:      Rgba,
	/// The readout pill's text.
	pub pill_text: Rgba,
}

/// Palette and chrome colors of one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
	/// Whether this is the dark theme.
	pub dark:   bool,
	/// Slot colors for strokes, ink and text.
	palette:    [Rgba; 16],
	/// Slot colors for fills.
	fills:      [Rgba; 16],
	/// Slot colors for sticky notes' paper.
	notes:      [Rgba; 16],
	/// Chrome.
	pub chrome: Chrome,
}

impl Theme {
	/// The light (`dark == false`) or dark theme with its default chrome.
	#[must_use]
	pub fn new(dark: bool) -> Self {
		let table = |hex: &[u32; 16]| hex.map(rgb);
		let palette = Swatch::ALL.map(|s| Rgba::from(swatch_ink(s, dark)));
		let fills = if dark { table(&DARK_FILLS) } else { palette };
		let notes = table(if dark { &DARK_NOTES } else { &LIGHT_NOTES });
		let page = palette[usize::from(Swatch::PAPER.index())];
		let chrome = Chrome {
			accent: palette[usize::from(Swatch::BLUE.index())],
			page,
			grid: rgb(if dark { DARK_GRID } else { LIGHT_GRID }),
			guide: rgb(GUIDE),
			halo: if dark {
				page.with_alpha(0.9)
			} else {
				Rgba::WHITE.with_alpha(0.92)
			},
			handle: page,
			pill: if dark {
				rgb(DARK_PILL).with_alpha(0.95)
			} else {
				rgb(PILL).with_alpha(0.86)
			},
			pill_text: Rgba::WHITE,
		};
		Self { dark, palette, fills, notes, chrome }
	}

	/// A sticky note's paper in `color`: a slot's soft pastel in the light
	/// theme, a deep muted tint in the dark one; a fixed color as it is.
	#[must_use]
	pub fn note(&self, color: Color) -> Rgba {
		match color {
			Color::Swatch(s) => self.notes[usize::from(s.index())],
			Color::Rgba(c) => c.into(),
		}
	}

	/// A color as strokes, ink and text paint it.
	#[must_use]
	pub fn ink(&self, color: Color) -> Rgba {
		match color {
			Color::Swatch(s) => self.slot(&self.palette, s),
			Color::Rgba(c) => c.into(),
		}
	}

	/// A color as a shape's fill paints it: in the dark theme a dark tint of
	/// the slot's hue.
	#[must_use]
	pub fn fill(&self, color: Color) -> Rgba {
		match color {
			Color::Swatch(s) => self.slot(&self.fills, s),
			Color::Rgba(c) => c.into(),
		}
	}

	/// The faint tint a pattern fill hatches over: `fill` (a resolved fill
	/// color) [`FAINT`] of the way from the page to it, opaque.
	#[must_use]
	pub fn faint(&self, fill: Rgba) -> Rgba {
		let (page, fill) = (self.chrome.page.0, fill.0);
		Rgba([0, 1, 2, 3].map(|i| page[i] + (fill[i] - page[i]) * FAINT))
	}

	/// Slot `s` of `table`; paper is the page, whatever overrides it.
	fn slot(&self, table: &[Rgba; 16], s: Swatch) -> Rgba {
		if s == Swatch::PAPER {
			self.chrome.page
		} else {
			table[usize::from(s.index())]
		}
	}
}

/// The color a sticky note in `note` writes its label in, whatever the
/// label's own color.
///
/// Ink on a slot's paper (dark on the light theme's pastels, light on the
/// dark theme's tints), near-black or near-white on a fixed color by its
/// lightness.
#[must_use]
pub fn note_ink(note: Color) -> Color {
	match note {
		Color::Swatch(_) => Color::Swatch(Swatch::INK),
		// Where both inks contrast alike.
		Color::Rgba(c) if luminance(c.into()) > 0.179 => {
			Color::Rgba(aiden_color::Rgba8([0x0f, 0x17, 0x2a, 0xff]))
		},
		Color::Rgba(_) => Color::Rgba(aiden_color::Rgba8([0xf4, 0xf4, 0xf5, 0xff])),
	}
}

/// Relative luminance (WCAG) of an opaque sRGB color.
fn luminance(c: Rgba) -> f32 {
	let lin = |v: f32| {
		if v <= 0.040_45 {
			v / 12.92
		} else {
			((v + 0.055) / 1.055).powf(2.4)
		}
	};
	0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// The opaque color of a `0xRRGGBB` literal.
fn rgb(hex: u32) -> Rgba {
	Rgb8::from_u32(hex).into()
}

/// CSS custom properties on the canvas node that override the chrome.
///
/// They are `--canvas-accent`, `--canvas-page`, `--canvas-grid`,
/// `--canvas-guide`, `--canvas-halo`, `--canvas-handle`, `--canvas-pill`
/// and `--canvas-pill-text`. Unset or unparsable properties keep the
/// theme's color.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
	vars: [VarColor; 8],
}

/// The properties [`Overrides`] reads, in [`Overrides::vars`] order.
const VARS: [&str; 8] = [
	"--canvas-accent",
	"--canvas-page",
	"--canvas-grid",
	"--canvas-guide",
	"--canvas-halo",
	"--canvas-handle",
	"--canvas-pill",
	"--canvas-pill-text",
];

impl Overrides {
	/// Brings the properties up to date with `style`; true when any changed.
	pub fn sync(&mut self, style: &ComputedStyle) -> bool {
		let mut changed = false;
		for (var, name) in self.vars.iter_mut().zip(VARS) {
			changed |= var.sync(style, name);
		}
		changed
	}

	/// `base` with the properties that are set applied.
	#[must_use]
	pub fn apply(&self, base: Theme) -> Theme {
		let mut theme = base;
		let c = &mut theme.chrome;
		let slots = [
			&mut c.accent,
			&mut c.page,
			&mut c.grid,
			&mut c.guide,
			&mut c.halo,
			&mut c.handle,
			&mut c.pill,
			&mut c.pill_text,
		];
		for (slot, var) in slots.into_iter().zip(&self.vars) {
			if let Some(color) = var.color() {
				*slot = color;
			}
		}
		theme
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// WCAG contrast ratio of two opaque colors.
	fn contrast(a: Rgba, b: Rgba) -> f32 {
		let (la, lb) = (luminance(a), luminance(b));
		(la.max(lb) + 0.05) / (la.min(lb) + 0.05)
	}

	#[test]
	fn dark_fills_stay_dark_under_ink() {
		let theme = Theme::new(true);
		let ink = theme.ink(Color::Swatch(Swatch::INK));
		for s in Swatch::ALL {
			if s == Swatch::INK {
				continue;
			}
			let fill = theme.fill(Color::Swatch(s));
			assert!(luminance(fill) < 0.12, "{s:?} fill {fill:?} is not dark");
			assert!(contrast(ink, fill) >= 4.5, "ink on {s:?} fill reads poorly");
		}
		// The pale slots that turned into white slabs.
		for s in [Swatch::LIGHT, Swatch::PALE] {
			assert_ne!(theme.fill(Color::Swatch(s)), theme.ink(Color::Swatch(s)));
		}
	}

	/// Oklch `[l, c, h°]` of an opaque color.
	fn oklch(c: Rgba) -> [f64; 3] {
		use aiden_color::{ColorSpace, Oklch};
		c.srgb().to::<Oklch>().0
	}

	#[test]
	fn dark_fills_keep_their_hue_family_and_stay_distinct() {
		let theme = Theme::new(true);
		let slots: Vec<Swatch> = Swatch::ALL
			.into_iter()
			.filter(|&s| s != Swatch::INK && s != Swatch::PAPER)
			.collect();
		for &s in &slots {
			let [_, pc, ph] = oklch(theme.ink(Color::Swatch(s)));
			let [_, fc, fh] = oklch(theme.fill(Color::Swatch(s)));
			let turn = (fh - ph + 540.0).rem_euclid(360.0) - 180.0;
			if pc > 0.05 {
				assert!(fc >= 0.05, "{s:?} fill lost its color (chroma {fc:.3})");
				assert!(turn.abs() <= 6.0, "{s:?} fill hue {fh:.0}° strays from {ph:.0}°");
			} else {
				assert!(fc < 0.03, "slate {s:?} fill is tinted (chroma {fc:.3})");
				if pc > 0.015 {
					assert!(turn.abs() <= 10.0, "slate {s:?} fill hue {fh:.0}° strays from {ph:.0}°");
				}
			}
		}
		let lab = |s: Swatch| {
			let [l, c, h] = oklch(theme.fill(Color::Swatch(s)));
			let h = h.to_radians();
			[l, c * h.cos(), c * h.sin()]
		};
		for (i, &a) in slots.iter().enumerate() {
			for &b in &slots[i + 1..] {
				let (p, q) = (lab(a), lab(b));
				let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
				assert!(d >= 0.02, "{a:?} and {b:?} fills are too alike (ΔE {d:.3})");
			}
		}
	}

	#[test]
	fn note_labels_read_on_every_note_in_both_themes() {
		for theme in [Theme::new(false), Theme::new(true)] {
			for s in Swatch::ALL {
				let note = Color::Swatch(s);
				let (ink, paper) = (theme.ink(note_ink(note)), theme.note(note));
				assert!(contrast(ink, paper) >= 4.5, "{s:?} note, dark {}", theme.dark);
			}
		}
		for hex in [0xffe58a, 0x1e3a8a, 0x808080, 0xf87171, 0x065f46] {
			let note = Color::Rgba(Rgba::from_u32(hex).to_rgba8());
			let theme = Theme::new(false);
			let (ink, paper) = (theme.ink(note_ink(note)), theme.note(note));
			assert!(contrast(ink, paper) >= 4.5, "fixed note {hex:06x}");
		}
	}

	#[test]
	fn light_fills_are_the_palette_and_paper_follows_the_page() {
		let light = Theme::new(false);
		for s in Swatch::ALL {
			assert_eq!(light.fill(Color::Swatch(s)), light.ink(Color::Swatch(s)));
		}
		let mut moved = light;
		moved.chrome.page = Rgba::from_u32(0x123456);
		assert_eq!(moved.ink(Color::Swatch(Swatch::PAPER)), Rgba::from_u32(0x123456));
		assert_eq!(moved.fill(Color::Swatch(Swatch::PAPER)), Rgba::from_u32(0x123456));
	}

	#[test]
	fn ink_and_paper_swap_with_the_theme() {
		let (light, dark) = (Theme::new(false), Theme::new(true));
		let ink = Color::Swatch(Swatch::INK);
		assert!(luminance(light.ink(ink)) < 0.05 && luminance(dark.ink(ink)) > 0.7);
		assert!(luminance(light.chrome.page) > 0.9 && luminance(dark.chrome.page) < 0.05);
		let fixed = Color::Rgba(aiden_color::Rgba8([10, 20, 30, 255]));
		assert_eq!(light.ink(fixed), dark.fill(fixed));
	}
}
