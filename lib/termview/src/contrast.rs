//! The gradient selection tint.
//!
//! [`selection_tint`] samples the theme's two wash colors at a height and
//! relights the blend for the background, so selections carry the wash's
//! gradient down the window. (Text relit to a minimum contrast is
//! `Rgb8::with_contrast`.)

use aiden_ui::color::{Oklch, Rgb8};

/// Whether `bg` is dark: text on it contrasts more with white than black.
fn is_dark(bg: Rgb8) -> bool {
	// Where the contrast to black equals the contrast to white.
	bg.relative_luminance() < 0.179
}

/// Hue `from` turned towards `to` by `t` (0–1) along the shorter arc.
fn toward(from: f64, to: f64, t: f64) -> f64 {
	let d = (to - from + 540.0).rem_euclid(360.0) - 180.0;
	d.mul_add(t, from).rem_euclid(360.0)
}

/// The selection color at height `t` (0 top – 1 bottom of the window).
///
/// The blend of the wash colors `a` → `b`, relit for `bg` (a dim, calm
/// tone on dark backgrounds, a pale one on light) so text keeps reading
/// over it.
pub fn selection_tint(a: Rgb8, b: Rgb8, t: f64, bg: Rgb8) -> Rgb8 {
	let (Oklch([_, ca, ha]), Oklch([_, cb, hb])) = (a.to_oklch(), b.to_oklch());
	let t = t.clamp(0.0, 1.0);
	let hue = toward(ha, hb, t);
	// Pastel on paper, deep on black: both well inside sRGB, so the hue
	// survives gamut mapping. On paper the tint is a clear step off the page
	// (macOS's selection reads at a glance), and a grayish wash still gets
	// enough color to read as a selection, not a gray band.
	let (lightness, cap, floor): (f64, f64, f64) = if is_dark(bg) {
		(0.4, 0.1, 0.0)
	} else {
		(0.83, 0.11, 0.045)
	};
	let chroma = (cb - ca).mul_add(t, ca).clamp(floor, cap.max(floor));
	Rgb8::from_oklch(Oklch([lightness, chroma, hue]))
}

#[cfg(test)]
mod tests {
	use super::*;

	const PAPER: Rgb8 = Rgb8::from_u32(0xfbfbfa);

	/// Degrees between two hues.
	fn hue_gap(a: f64, b: f64) -> f64 {
		((a - b + 540.0).rem_euclid(360.0) - 180.0).abs()
	}

	#[test]
	fn selection_tint_follows_the_wash_and_the_background() {
		let (a, b) = (Rgb8::from_u32(0x44cfff), Rgb8::from_u32(0xb35cff));
		let top = selection_tint(a, b, 0.0, PAPER);
		let bottom = selection_tint(a, b, 1.0, PAPER);
		assert!(hue_gap(top.to_oklch().0[2], a.to_oklch().0[2]) < 15.0);
		assert!(hue_gap(bottom.to_oklch().0[2], b.to_oklch().0[2]) < 15.0);
		// Pale on paper, dim on black: dark text reads on one, light on the
		// other.
		assert!(Rgb8::from_u32(0x1f2126).contrast(top) >= 7.0);
		let night = selection_tint(a, b, 0.5, Rgb8::BLACK);
		assert!(Rgb8::from_u32(0xdddddd).contrast(night) >= 4.5);
	}
}
