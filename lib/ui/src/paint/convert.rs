//! Conversions from computed CSS values to [`gfx`] primitives: colors, corner
//! radii, shadows, filters, blend modes and overflow/visibility predicates.
//!
//! `corner-shape: round | squircle | continuous | superellipse(<number>)`
//! (not inherited, initial `round`, discrete; one shape for all four
//! corners) sets the curve of every rounded corner of a box ([`radii`]): its
//! background, border, box shadows, outline, overflow clip, backdrop-filter
//! clip and hit testing all follow it. `superellipse(K)` draws the CSS
//! Borders 4 superellipse of exponent `2^K` within each corner's radii (K
//! below 1 draws `round`; the renderer caps the exponent at 8, K = 3);
//! `squircle` is `superellipse(2)`. `continuous` is Apple's continuous
//! corner for the given radius: the same 45° point as a circular corner, its
//! curvature spread along ≈1.53 r of each edge ([`gfx::Radii::continuous`]),
//! easing back to `round` as the radius nears half the box, so a capsule
//! stays a capsule. Borders, outlines and spread shadows offset such a
//! corner keeping its 45° point the offset away ([`gfx::Radii::inset`]).
//!
//! `clip-path: inset(… round …)` corners take the element's `corner-shape`
//! too ([`corner_shape`]).
//!
//! ```css
//! *, *::before, *::after { corner-shape: continuous; }
//! .badge { border-radius: 6px; corner-shape: superellipse(2.5); }
//! ```
//!
//! `-aiden-rim: none | <image>` with `-aiden-rim-width: hairline |
//! <length>` (neither inherited; initial `none` and `hairline`, exactly one
//! device pixel at the raster scale) paints the image in the band just
//! inside the border edge, as wide as the rim width, above everything the
//! element paints: its background, border and content, its in-flow
//! children and the positioned descendants it orders over its content, as
//! its overlay scrollbar does ([`super::order`]). The band follows
//! `border-radius` and `corner-shape` (its inner edge is the border edge
//! inset like a border's, [`gfx::Radii::inset`]); the image is laid out
//! against the border box, so a vertical gradient lights the top edge,
//! fades down the sides and catches the bottom. It paints with the element's
//! opacity, transform and clips, never takes a hit, and paints nothing for
//! `visibility: hidden`. Gradients and registered image functions paint;
//! `url()` images do not. It is the edge light of floating glass:
//!
//! ```css
//! .popover {
//!   -aiden-rim: linear-gradient(180deg, white, rgb(255 255 255 / 30%) 140px,
//!                                  rgb(255 255 255 / 55%));
//! }
//! ```

use aiden_color::{Rgb8, Rgba, filter as matrix};
use aiden_math::Vec2;

use crate::{
	ComputedStyle,
	css::{self, Keyword, Property, Value},
	gfx, style, text,
};

/// The glyph coverage mask for text styled by `style` and filled with
/// `paint`. The fill's luminance picks the font-smoothing pre-blend like
/// Skia's `ComputeLuminanceColor`: a solid color's channels, or the plain
/// average of a gradient's stops (`SkGradientBaseShader::asLuminanceColor`).
pub fn glyph_mask(style: &ComputedStyle, paint: &gfx::Paint) -> text::GlyphMask {
	let color = match paint {
		gfx::Paint::Solid(c) => *c,
		gfx::Paint::Mesh(g) => average_colors(g.vertices.iter().map(|v| v.color)),
		gfx::Paint::Gradient(g) => average_colors(g.stops().iter().map(|s| s.color)),
		// A registered paint's colors are its shader's: dark text's mask.
		gfx::Paint::Custom { .. } => Rgba::BLACK,
	};
	text::GlyphMask::new(style::font_smoothing(style), color.to_rgba8().rgb())
}

fn average_colors(colors: impl Iterator<Item = Rgba>) -> Rgba {
	let (sum, n) = colors.fold(([0.0; 3], 0u32), |(sum, n), c| {
		([sum[0] + c.r(), sum[1] + c.g(), sum[2] + c.b()], n + 1)
	});
	let n = n.max(1) as f32;
	Rgba::new(sum[0] / n, sum[1] / n, sum[2] / n, 1.0)
}

/// Border radii of a `w`×`h` border box.
///
/// Percentages resolve against the box size (horizontal against the width,
/// vertical against the height), the result is clamped so adjacent corners
/// never overlap, then shaped by `corner-shape`.
///
/// See the module docs for `corner-shape`.
pub fn radii(style: &ComputedStyle, w: f32, h: f32) -> gfx::Radii {
	let cw = style.length_context(w);
	let ch = style.length_context(h);
	let corner = |p: Property| match style.get(p) {
		Value::Radius(rx, ry) => gfx::Vec2::new(rx.resolve(&cw), ry.resolve(&ch)),
		Value::Length(l) => gfx::Vec2::new(l.resolve(&cw), l.resolve(&ch)),
		_ => gfx::Vec2::ZERO,
	};
	let radii = gfx::Radii {
		tl:       corner(Property::BorderTopLeftRadius),
		tr:       corner(Property::BorderTopRightRadius),
		br:       corner(Property::BorderBottomRightRadius),
		bl:       corner(Property::BorderBottomLeftRadius),
		exponent: 2.0,
	};
	if radii.is_zero() {
		return gfx::Radii::ZERO;
	}
	let radii = radii.clamped(&gfx::Rect::new(0.0, 0.0, w, h));
	corner_shape(style, radii, gfx::Size::new(w, h))
}

/// `radii`, CSS-clamped to a box of `size`, shaped by `style`'s
/// `corner-shape` (see the module docs).
pub fn corner_shape(style: &ComputedStyle, radii: gfx::Radii, size: gfx::Size) -> gfx::Radii {
	match style.get(Property::CornerShape) {
		Value::Keyword(Keyword::Continuous) => radii.continuous(size),
		Value::Keyword(Keyword::Squircle) => radii.with_exponent(4.0),
		Value::Number(k) if *k > 1.0 => radii.with_exponent(k.exp2()),
		_ => radii.with_exponent(2.0),
	}
}

/// The `-aiden-rim` image of `style`, unless `none` (see the module docs).
pub fn rim_image(style: &ComputedStyle) -> Option<&css::Image> {
	match style.get(Property::AidenRim) {
		Value::Images(list) => list.first().filter(|i| **i != css::Image::None),
		_ => None,
	}
}

/// The `-aiden-rim-width` of `style` in CSS px at `scale` texels per CSS
/// px: `hairline` is one texel.
pub fn rim_width(style: &ComputedStyle, scale: f32) -> f32 {
	match style.get(Property::AidenRimWidth) {
		Value::Length(l) => l.resolve(&style.length_context(0.0)).max(0.0),
		_ => 1.0 / scale.max(f32::MIN_POSITIVE),
	}
}

/// A `box-shadow` entry in px (`currentcolor` resolved against `style`).
pub fn shadow(style: &ComputedStyle, s: &css::Shadow) -> gfx::Shadow {
	let cx = style.length_context(0.0);
	gfx::Shadow {
		offset: Vec2::new(s.x.resolve(&cx), s.y.resolve(&cx)),
		blur:   s.blur.resolve(&cx).max(0.0),
		spread: s.spread.resolve(&cx),
		color:  s.color.unwrap_or_else(|| style.color(Property::Color)),
		inset:  s.inset,
	}
}

/// The `box-shadow` list of `style` (front to back).
pub fn shadows(style: &ComputedStyle) -> &[css::Shadow] {
	match style.get(Property::BoxShadow) {
		Value::Shadows(list) => list,
		_ => &[],
	}
}

/// How far outside the border box outer shadows can paint.
pub fn shadow_extent(style: &ComputedStyle, w: f32, h: f32) -> gfx::Rect {
	let mut r = gfx::Rect::new(0.0, 0.0, w, h);
	for s in shadows(style) {
		if s.inset {
			continue;
		}
		let s = shadow(style, s);
		if s.color.a() <= 0.0 {
			continue;
		}
		let grow = s.blur * 1.5 + s.spread;
		r = r.union(
			&gfx::Rect::new(0.0, 0.0, w, h)
				.translate(s.offset[0], s.offset[1])
				.outset(grow),
		);
	}
	r
}

/// The filter functions of `p` (`filter` / `backdrop-filter`).
pub fn filter_list(style: &ComputedStyle, p: Property) -> &[css::FilterFn] {
	match style.get(p) {
		Value::Filters(list) => list,
		_ => &[],
	}
}

/// CSS color filters operate on straight sRGB channels, preserving alpha
/// except for `opacity()`. Each matrix is a separate clamped filter pass:
/// multiplying adjacent matrices would lose CSS's intermediate clipping.
pub(super) fn color_filter(f: &css::FilterFn) -> Option<gfx::Filter> {
	use css::FilterFn as F;
	let rows = match *f {
		F::Brightness(v) => matrix::brightness(v.max(0.0)),
		F::Contrast(v) => matrix::contrast(v.max(0.0)),
		F::Opacity(v) => matrix::opacity(v.clamp(0.0, 1.0)),
		F::Invert(v) => matrix::invert(v.clamp(0.0, 1.0)),
		F::Sepia(v) => matrix::sepia(v.clamp(0.0, 1.0)),
		F::Saturate(v) => matrix::saturate(v.max(0.0)),
		F::Grayscale(v) => matrix::grayscale(v.clamp(0.0, 1.0)),
		F::HueRotate(v) => {
			let degrees = v % 360.0;
			if degrees == 0.0 {
				return None;
			}
			matrix::hue_rotate(degrees)
		},
		F::Blur(_) | F::DropShadow(_) | F::Registered { .. } | F::Url(_) | F::Glass(_) => {
			return None;
		},
	};
	(rows != matrix::IDENTITY).then_some(gfx::Filter::ColorMatrix(rows))
}

/// Converts one built-in CSS filter. Registered functions need the node,
/// its size and the renderer and convert in [`super::filters::filters`];
/// `url(#id)` resolves SVG filters in [`super::svg`].
pub fn filter(style: &ComputedStyle, f: &css::FilterFn) -> Option<gfx::Filter> {
	let cx = style.length_context(0.0);
	match f {
		css::FilterFn::Blur(r) => {
			let r = r.resolve(&cx);
			(r > 0.0).then_some(gfx::Filter::Blur(r))
		},
		css::FilterFn::DropShadow(s) => {
			let s = shadow(style, s);
			(s.color.a() > 0.0).then_some(gfx::Filter::DropShadow {
				offset: s.offset,
				sigma:  s.blur,
				color:  s.color,
			})
		},
		_ => color_filter(f),
	}
}

/// Whether a filter list has any non-identity step (so it needs a layer).
pub fn has_filters(style: &ComputedStyle, p: Property) -> bool {
	let cx = style.length_context(0.0);
	filter_list(style, p).iter().any(|f| match f {
		css::FilterFn::Blur(r) => r.resolve(&cx) > 0.0,
		css::FilterFn::DropShadow(_) | css::FilterFn::Url(_) => true,
		css::FilterFn::Registered { id, args } => {
			super::functions::filter(*id).is_none_or(|paint| paint.active(style, args))
		},
		css::FilterFn::Brightness(v) | css::FilterFn::Contrast(v) | css::FilterFn::Saturate(v) => {
			v.max(0.0) != 1.0
		},
		css::FilterFn::Opacity(v) => v.clamp(0.0, 1.0) != 1.0,
		css::FilterFn::Grayscale(v) | css::FilterFn::Invert(v) | css::FilterFn::Sepia(v) => {
			v.clamp(0.0, 1.0) != 0.0
		},
		css::FilterFn::HueRotate(v) => v % 360.0 != 0.0,
		css::FilterFn::Glass(glass) => glass.formed > 0.0,
	})
}

/// `glass()` behind an element in its appearance (`color-scheme`), frosted
/// under Increase Contrast (`increased_contrast`).
pub fn glass(style: &ComputedStyle, glass: &css::Glass, increased_contrast: bool) -> gfx::Filter {
	gfx::Filter::Glass(gfx::Glass {
		frost:  if increased_contrast { 1.0 } else { glass.frost },
		dark:   style.scheme() == css::Scheme::Dark,
		tint:   glass.tint,
		amount: glass.formed,
	})
}

/// `mix-blend-mode` (unsupported modes composite normally).
pub fn blend(style: &ComputedStyle) -> gfx::BlendMode {
	match style.keyword(Property::MixBlendMode) {
		Some(Keyword::Multiply) => gfx::BlendMode::Multiply,
		Some(Keyword::Screen) => gfx::BlendMode::Screen,
		Some(Keyword::Overlay) => gfx::BlendMode::Overlay,
		Some(Keyword::Darken) => gfx::BlendMode::Darken,
		Some(Keyword::Lighten) => gfx::BlendMode::Lighten,
		Some(Keyword::ColorDodge) => gfx::BlendMode::ColorDodge,
		Some(Keyword::ColorBurn) => gfx::BlendMode::ColorBurn,
		Some(Keyword::HardLight) => gfx::BlendMode::HardLight,
		Some(Keyword::SoftLight) => gfx::BlendMode::SoftLight,
		Some(Keyword::Difference) => gfx::BlendMode::Difference,
		Some(Keyword::Exclusion) => gfx::BlendMode::Exclusion,
		Some(Keyword::Hue) => gfx::BlendMode::Hue,
		Some(Keyword::Saturation) => gfx::BlendMode::Saturation,
		Some(Keyword::Color) => gfx::BlendMode::Color,
		Some(Keyword::Luminosity) => gfx::BlendMode::Luminosity,
		Some(Keyword::PlusLighter) => gfx::BlendMode::Plus,
		_ => gfx::BlendMode::Normal,
	}
}

/// `opacity` as a number in `0..=1`.
pub fn opacity(style: &ComputedStyle) -> f32 {
	style
		.number(Property::Opacity)
		.unwrap_or(1.0)
		.clamp(0.0, 1.0)
}

/// Whether an overflow keyword clips content.
const fn clips(k: Option<Keyword>) -> bool {
	matches!(k, Some(Keyword::Hidden | Keyword::Auto | Keyword::Scroll | Keyword::Clip))
}

/// Whether an overflow keyword makes a scroll container.
const fn scrolls(k: Option<Keyword>) -> bool {
	matches!(k, Some(Keyword::Auto | Keyword::Scroll))
}

/// Overflow clipping per axis `[x, y]`: `overflow` or `contain: paint`.
pub fn overflow_clip(style: &ComputedStyle) -> [bool; 2] {
	let paint = style.contains(Keyword::Paint);
	[
		paint || clips(style.keyword(Property::OverflowX)),
		paint || clips(style.keyword(Property::OverflowY)),
	]
}

/// Scrollable axes `[x, y]`.
pub fn overflow_scroll(style: &ComputedStyle) -> [bool; 2] {
	[scrolls(style.keyword(Property::OverflowX)), scrolls(style.keyword(Property::OverflowY))]
}

/// The axes `[x, y]` `resize` lets the user resize a scroll container
/// (`overflow` `hidden`, `auto` or `scroll` along either axis) along by its
/// resizer, `block` and `inline` mapped through `writing-mode`; neither for
/// other boxes.
pub fn resize_axes(style: &ComputedStyle) -> [bool; 2] {
	let vertical = || style::text_writing_mode(style).is_vertical();
	let axes = match style.keyword(Property::Resize) {
		Some(Keyword::Both) => [true, true],
		Some(Keyword::Horizontal) => [true, false],
		Some(Keyword::Vertical) => [false, true],
		Some(Keyword::Inline) => {
			let v = vertical();
			[!v, v]
		},
		Some(Keyword::Block) => {
			let v = vertical();
			[v, !v]
		},
		_ => return [false; 2],
	};
	let container = [Property::OverflowX, Property::OverflowY]
		.into_iter()
		.any(|p| matches!(style.keyword(p), Some(Keyword::Hidden | Keyword::Auto | Keyword::Scroll)));
	if container { axes } else { [false; 2] }
}

/// `visibility: hidden | collapse`.
pub fn hidden(style: &ComputedStyle) -> bool {
	matches!(style.keyword(Property::Visibility), Some(Keyword::Hidden | Keyword::Collapse))
}

/// `pointer-events: none | -aiden-wheel`: presses, moves and hover pass
/// through.
pub fn no_pointer(style: &ComputedStyle) -> bool {
	matches!(style.keyword(Property::PointerEvents), Some(Keyword::None | Keyword::AidenWheel))
}

/// `pointer-events: -aiden-wheel`: of the pointer's input, only the wheel
/// stops here (a passive card's content still scrolls).
pub fn wheel_only(style: &ComputedStyle) -> bool {
	style.is(Property::PointerEvents, Keyword::AidenWheel)
}

/// `display: none`.
pub fn display_none(style: &ComputedStyle) -> bool {
	style.is(Property::Display, Keyword::None)
}

/// Whether `will-change` names any of `names`.
pub fn will_change(style: &ComputedStyle, names: &[&str]) -> bool {
	match style.get(Property::WillChange) {
		Value::Idents(list) => list.iter().any(|i| names.contains(&i.as_str())),
		_ => false,
	}
}

/// `accent-color` at `alpha`, the color of default selection highlights
/// (`auto`: kit's blue).
pub fn accent(style: &ComputedStyle, alpha: f32) -> Rgba {
	let color = if style.is(Property::AccentColor, Keyword::Auto) {
		Rgba::from(Rgb8([61, 111, 255]))
	} else {
		style.color(Property::AccentColor)
	};
	color.with_alpha(alpha)
}

#[cfg(test)]
mod filter_tests {
	use super::*;

	fn parsed(text: &str) -> Value {
		let mut errors = Vec::new();
		let decls = css::parse_inline(&format!("filter:{text}"), Some(&mut errors));
		assert!(errors.is_empty(), "{errors:?}");
		let css::DeclValue::Value(value) = &decls[0].value else {
			panic!("expected filter value");
		};
		value.clone()
	}

	// Evaluate the actual converted matrices on straight sRGB samples. The
	// renderer additionally premultiplies their results for compositing.
	fn apply(value: &Value, mut rgba: Rgba) -> Rgba {
		let Value::Filters(list) = value else {
			panic!("expected filters")
		};
		for filter in list.iter().filter_map(color_filter) {
			let gfx::Filter::ColorMatrix(rows) = filter else {
				panic!("expected color matrix")
			};
			let sample = rgba.0;
			let out = rows.map(|row| {
				(row[4] + row[..4].iter().zip(sample).map(|(a, b)| a * b).sum::<f32>()).clamp(0.0, 1.0)
			});
			rgba = Rgba(out);
		}
		rgba
	}

	fn near(actual: Rgba, expected: Rgba) {
		for (a, b) in actual.0.into_iter().zip(expected.0) {
			assert!((a - b).abs() < 0.0001, "{actual:?} != {expected:?}");
		}
	}

	#[test]
	fn css_color_filters_change_straight_rgb_without_losing_alpha() {
		let sample = Rgba::new(0.2, 0.4, 0.8, 0.25);
		near(apply(&parsed("contrast(2)"), sample), Rgba::new(0.0, 0.3, 1.0, 0.25));
		near(apply(&parsed("invert(75%)"), sample), Rgba::new(0.65, 0.55, 0.35, 0.25));
		near(apply(&parsed("sepia(1)"), sample), Rgba::new(0.5374, 0.4786, 0.3728, 0.25));
		near(
			apply(&parsed("hue-rotate(90deg)"), Rgba::new(1.0, 0.0, 0.0, 0.5)),
			Rgba::new(0.0, 0.356, 0.0, 0.5),
		);
		near(
			apply(&parsed("grayscale(200%) opacity(40%)"), sample),
			Rgba::new(0.38636, 0.38636, 0.38636, 0.1),
		);
	}

	#[test]
	fn grayscale_and_desaturation_use_their_own_luminance_weights() {
		let red = Rgba::new(1.0, 0.0, 0.0, 0.5);
		near(apply(&parsed("grayscale(1)"), red), Rgba::new(0.2126, 0.2126, 0.2126, 0.5));
		near(apply(&parsed("saturate(0)"), red), Rgba::new(0.213, 0.213, 0.213, 0.5));
	}

	#[test]
	fn ordered_filters_keep_intermediate_clipping_and_srgb_values() {
		let sample = Rgba::new(0.2, 0.4, 0.8, 0.25);
		near(
			apply(&parsed("brightness(2) contrast(0.5)"), sample),
			Rgba::new(0.45, 0.65, 0.75, 0.25),
		);
		near(apply(&parsed("contrast(0.5) brightness(2)"), sample), Rgba::new(0.7, 0.9, 1.0, 0.25));
		near(
			apply(&parsed("invert(2) sepia(0) opacity(200%)"), sample),
			Rgba::new(0.8, 0.6, 0.2, 0.25),
		);
	}

	#[test]
	fn interpolated_filter_lists_convert_to_intermediate_colors() {
		let value = css::interpolate(&parsed("none"), &parsed("contrast(0) invert(1)"), 0.5)
			.expect("identity-padded interpolation");
		near(apply(&value, Rgba::new(0.1, 0.7, 0.2, 0.4)), Rgba::new(0.5, 0.5, 0.5, 0.4));
		let value = css::interpolate(&parsed("hue-rotate(0deg)"), &parsed("hue-rotate(360deg)"), 0.5)
			.expect("angles interpolate without shortest-path wrapping");
		near(apply(&value, Rgba::new(1.0, 0.0, 0.0, 0.4)), Rgba::new(0.0, 0.426, 0.426, 0.4));
		assert!(css::interpolate(&parsed("invert(1)"), &parsed("sepia(1)"), 0.5).is_none());
	}
}
