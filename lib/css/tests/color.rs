//! `oklab()`, `oklch()`, `color-mix()` and relative color parsing against
//! reference values.
//!
//! References were computed with Bun + culori 4.0.2: culori parses each color
//! and does every color-space conversion (its Oklab uses Ottosson's
//! linear-sRGB matrices, independent of the XYZ-based CSS Color 4 matrices in
//! `src/color.rs`). The `color-mix()` steps are written out by hand in the
//! reference script from the spec formulas, because culori premultiplies hue
//! and has no percentage normalization: CSS Color 5 §2 percentage
//! normalization and alpha multiplier, CSS Color 4 §12 missing-component fill
//! (achromatic colors such as `transparent` convert to Oklch with a missing
//! hue), `shorter`/`longer` hue fixup and premultiplied interpolation of the
//! non-hue channels. Final values are clipped to `0..=1` sRGB.

use aiden_color::Rgba;
use aiden_css::{Property, Value, parse_value};

/// Parses `src` as a `color` value.
fn color(src: &str) -> Rgba {
	match parse_value(Property::Color, src) {
		Ok(Value::Color(c)) => c,
		other => panic!("{src}: expected a color, got {other:?}"),
	}
}

/// Asserts `src` parses to `[r, g, b, a]` within 1/255 per channel.
#[track_caller]
fn check(src: &str, expected: Rgba) {
	let c = color(src);
	let got = c.0;
	let close = got
		.iter()
		.zip(expected.0)
		.all(|(g, e)| (g - e).abs() <= 1.0 / 255.0);
	assert!(close, "{src}: got {got:?}, expected {:?}", expected.0);
}

#[test]
fn legacy_rgb_requires_the_same_unit_for_all_color_channels() {
	for invalid in ["rgba(0, 50%, 0, 0.5)", "rgba(0%, 127, 0%, 0.5)"] {
		assert!(parse_value(Property::Color, invalid).is_err(), "{invalid}");
	}
	check("rgba(0, 127, 0, 50%)", Rgba([0.0, 127.0 / 255.0, 0.0, 0.5]));
	check("rgba(0%, 50%, 0%, 0.5)", Rgba([0.0, 0.5, 0.0, 0.5]));
	check("rgb(0 50% 0 / 50%)", Rgba([0.0, 0.5, 0.0, 0.5]));
}

#[test]
fn oklch_reel_palette() {
	check("oklch(0.77 0.115 210)", Rgba([0.2673, 0.7838, 0.8649, 1.0]));
	check("oklch(0.76 0.12 150)", Rgba([0.4621, 0.7786, 0.5333, 1.0]));
	check("oklch(0.72 0.14 28)", Rgba([0.9389, 0.4994, 0.4478, 1.0]));
}

#[test]
fn oklch_units_and_none() {
	// Percentages (100% = 1 for L, 0.4 for C) and angle units are equivalent
	// to the plain numbers.
	check("oklch(77% 28.75% 0.5833turn)", Rgba([0.2673, 0.7838, 0.8649, 1.0]));
	check("oklch(0.72 0.14 0.48869rad / 50%)", Rgba([0.9389, 0.4994, 0.4478, 0.5]));
	// A missing chroma renders as zero: an achromatic gray.
	check("oklch(0.6 none 40)", Rgba([0.5021, 0.5021, 0.5021, 1.0]));
	// A missing alpha renders as zero.
	assert!(color("oklch(0.6 0.1 40 / none)").a().abs() < f32::EPSILON);
}

#[test]
fn oklab_percentages_and_alpha() {
	check("oklab(0.5 0.1 -0.04 / 0.5)", Rgba([0.5404, 0.2856, 0.4714, 0.5]));
	check("oklab(50% 25% -10% / 50%)", Rgba([0.5404, 0.2856, 0.4714, 0.5]));
	// L clamps to 0..=1.
	check("oklab(1.5 0 0)", Rgba([1.0, 1.0, 1.0, 1.0]));
}

#[test]
fn color_mix_oklch_reel_cases() {
	check(
		"color-mix(in oklch, oklch(0.77 0.115 210) 72%, rgba(232,237,244,.58))",
		Rgba([0.4538, 0.8010, 0.9235, 0.8824]),
	);
	// `transparent` has a powerless hue, so the mix keeps the color and only
	// scales alpha.
	check(
		"color-mix(in oklch, oklch(0.76 0.12 150) 7%, transparent)",
		Rgba([0.4621, 0.7786, 0.5333, 0.07]),
	);
	check(
		"color-mix(in oklch, oklch(0.72 0.14 28) 36%, transparent)",
		Rgba([0.9389, 0.4994, 0.4478, 0.36]),
	);
}

#[test]
fn color_mix_srgb_and_oklab() {
	// Premultiplied: the half-transparent blue pulls less than its 70%.
	check("color-mix(in srgb, red 30%, rgb(0 0 255 / .5))", Rgba([0.4615, 0.0, 0.5385, 0.65]));
	// One omitted percentage is 100% minus the other; order within an operand
	// is free.
	check("color-mix(in oklab, #3366cc, 25% white)", Rgba([0.3934, 0.5549, 0.8607, 1.0]));
	check("color-mix(in srgb-linear, red, blue)", Rgba([0.7354, 0.0, 0.7354, 1.0]));
}

#[test]
fn color_mix_percentage_normalization() {
	// Sum below 100% becomes an alpha multiplier.
	check("color-mix(in srgb, red 20%, blue 20%)", Rgba([0.5, 0.0, 0.5, 0.4]));
	// Sum above 100% scales down.
	check("color-mix(in srgb, red 80%, blue 60%)", Rgba([0.5714, 0.0, 0.4286, 1.0]));
	assert!(parse_value(Property::Color, "color-mix(in srgb, red 0%, blue 0%)").is_err());
	assert!(parse_value(Property::Color, "color-mix(in srgb, red 120%, blue)").is_err());
}

#[test]
fn color_mix_missing_components_and_hue() {
	// The missing chroma takes the other color's; hues mix the shorter way.
	check(
		"color-mix(in oklch, oklch(0.6 none 40), oklch(0.8 0.1 200))",
		Rgba([0.5894, 0.6578, 0.3703, 1.0]),
	);
	check(
		"color-mix(in oklch longer hue, oklch(0.7 0.1 20), oklch(0.7 0.1 80))",
		Rgba([0.3309, 0.6663, 0.8181, 1.0]),
	);
}

#[test]
fn color_mix_nested_and_in_other_values() {
	check(
		"color-mix(in oklab, color-mix(in srgb, red, blue), green)",
		Rgba([0.3825, 0.3452, 0.3465, 1.0]),
	);
	let Ok(Value::Shadows(shadows)) = parse_value(
		Property::BoxShadow,
		"0 1px 2px color-mix(in oklch, oklch(0.72 0.14 28) 36%, transparent)",
	) else {
		panic!("shadow with color-mix should parse");
	};
	let alpha = shadows[0].color.expect("concrete shadow color").a();
	assert!((alpha - 0.36).abs() < 1e-4, "shadow alpha {alpha}");
}

#[test]
fn relative_rgb_keeps_or_rewrites_channels() {
	// The token-tint idiom: the origin's channels with a new alpha.
	check("rgb(from #3d6fff r g b / 10%)", Rgba([61.0 / 255.0, 111.0 / 255.0, 1.0, 0.1]));
	check(
		"rgba(from rgb(61 111 255 / .5) r g b / alpha)",
		Rgba([61.0 / 255.0, 111.0 / 255.0, 1.0, 0.5]),
	);
	// Keywords are 0..255 numbers that math and percentages mix with.
	check(
		"rgb(from #3d6fff calc(r / 2) 50% b / calc(alpha - .25))",
		Rgba([30.5 / 255.0, 0.5, 1.0, 0.75]),
	);
	check("rgb(from #3d6fff b g r)", Rgba([1.0, 111.0 / 255.0, 61.0 / 255.0, 1.0]));
	// `none` is a missing channel (zero when displayed); the origin's alpha
	// comes along when none is written.
	check("rgb(from rgb(10 20 30 / .4) none g b)", Rgba([0.0, 20.0 / 255.0, 30.0 / 255.0, 0.4]));
	check("rgb(from #3d6fff r g b / none)", Rgba([61.0 / 255.0, 111.0 / 255.0, 1.0, 0.0]));
	// Channels clamp to the display range.
	check("rgb(from #3d6fff calc(r * 9) g b)", Rgba([1.0, 111.0 / 255.0, 1.0, 1.0]));
}

#[test]
fn relative_colors_in_polar_and_lab_spaces() {
	// hsl: `h` in degrees, `s`/`l` as 0..100 numbers.
	check("hsl(from red h s l)", Rgba([1.0, 0.0, 0.0, 1.0]));
	check("hsl(from red calc(h + 120) s l)", Rgba([0.0, 1.0, 0.0, 1.0]));
	check("hsl(from red h s calc(l / 2))", Rgba([0.5, 0.0, 0.0, 1.0]));
	check("hsl(from red 0 100% 25%)", Rgba([0.5, 0.0, 0.0, 1.0]));
	// oklch / oklab: `l` in 0..1; identity round-trips.
	check("oklch(from oklch(0.77 0.115 210) l c h)", Rgba([0.2673, 0.7838, 0.8649, 1.0]));
	check("oklch(from oklch(0.77 0.115 210) l c h / 50%)", Rgba([0.2673, 0.7838, 0.8649, 0.5]));
	check("oklab(from oklab(0.5 0.1 -0.1) l a b)", color("oklab(0.5 0.1 -0.1)"));
	// A darker variant: the lightness keyword scaled.
	check("oklch(from oklch(0.77 0.115 210) calc(l * 0.5) c h)", color("oklch(0.385 0.115 210)"));
	// Angles read as such in the hue slot.
	check("oklch(from oklch(0.77 0.115 210) l c 0.5turn)", color("oklch(0.77 0.115 180)"));
}

#[test]
fn relative_colors_sit_in_other_values() {
	let Ok(Value::Shadows(shadows)) =
		parse_value(Property::BoxShadow, "inset 0 0 0 1px rgb(from #3d6fff r g b / 22%)")
	else {
		panic!("shadow with a relative color should parse");
	};
	let alpha = shadows[0].color.expect("concrete shadow color").a();
	assert!((alpha - 0.22).abs() < 1e-4, "shadow alpha {alpha}");
	check(
		"color-mix(in srgb, rgb(from #3d6fff r g b / 50%), transparent)",
		Rgba([61.0 / 255.0, 111.0 / 255.0, 1.0, 0.25]),
	);
}

#[test]
fn relative_color_rejections() {
	for src in [
		"rgb(from currentcolor r g b / 50%)",
		"rgb(from #3d6fff r g x)",
		"rgb(from #3d6fff r, g, b)",
		"rgb(from #3d6fff r g b / calc(alpha / 0))",
		"oklch(from #3d6fff l c)",
		"rgb(from)",
	] {
		assert!(parse_value(Property::Color, src).is_err(), "{src} should be rejected");
	}
}

#[test]
fn color_mix_rejections() {
	for src in [
		"color-mix(in srgb, currentcolor, red)",
		"color-mix(in display-p3, red, blue)",
		"color-mix(in srgb longer hue, red, blue)",
		"color-mix(srgb, red, blue)",
		"color-mix(in srgb, red)",
	] {
		assert!(parse_value(Property::Color, src).is_err(), "{src} should be rejected");
	}
}
