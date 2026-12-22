//! `variable-blur(<sigma>, <image>)` (`filter`, `backdrop-filter`): a Gaussian
//! blur up to `sigma` whose strength at each point is the mask image's
//! coverage.
//!
//! The mask is stretched over the border box. The mask
//! is a real GPU texture, kept for the element while its geometry holds
//! (a gradient along one axis read by its alpha is a strip of coverage
//! worked out here and uploaded; any other mask is rendered):
//! gradients (and registered images such as `color-field()`), or `url()`s
//! (`data:`, `file://`, local paths; SVG or a supported raster codec). A
//! missing or undecodable resource has no coverage. `mask-mode: alpha` /
//! `match-source` reads the mask's alpha; `luminance` its premultiplied sRGB
//! luminance, as SVG masks do. The arguments serialize space-separated
//! (`variable-blur(12px linear-gradient(…))`), which the grammar reads too.

use std::sync::LazyLock;

use aiden_math::Size;
use aiden_ui::{
	ComputedStyle, FilterCx, FilterFnDesc, FilterFnId, Texture,
	css::{
		Image, Keyword, Length, LengthContext, LinearDirection, PResult, Parser, Property, Value,
		grammar as css_grammar, invalid,
	},
	gfx,
};

use crate::{field, grammar, props};

/// `variable-blur()`.
static ID: LazyLock<FilterFnId> = LazyLock::new(|| {
	aiden_ui::register_filter_fn(FilterFnDesc {
		name: "variable-blur",
		parse,
		identity: Some(identity),
		to_gfx,
		active: Some(active),
		spatial: true,
		reach: Some(reach),
		escapes: false,
	})
});

/// Registers `variable-blur()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the sigma and mask: `[Value::Length, Value::Images([mask])]`.
fn parse(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let sigma = grammar::positive_length(i, false)?;
	grammar::comma(i);
	let mask = css_grammar::image(i)?;
	if matches!(mask, Image::None) {
		return invalid(aiden_i18n::tr!("css.blur-mask", function = "variable-blur"));
	}
	Ok(vec![Value::Length(sigma), Value::Images([mask].into())])
}

/// The other side's mask at sigma zero.
fn identity(other: &[Value]) -> Option<Vec<Value>> {
	let (_, mask) = blur(other)?;
	Some(vec![Value::Length(Length::ZERO), Value::Images([mask.clone()].into())])
}

/// The sigma and mask `args` hold.
fn blur(args: &[Value]) -> Option<(&Length, &Image)> {
	match args {
		[Value::Length(sigma), Value::Images(mask)] => Some((sigma, mask.first()?)),
		_ => None,
	}
}

/// Whether the blur's sigma is not zero.
fn active(_: &ComputedStyle, args: &[Value]) -> bool {
	blur(args).is_some_and(|(sigma, _)| !sigma.is_zero())
}

/// `bounds` grown by three sigmas.
fn reach(style: &ComputedStyle, args: &[Value], size: gfx::Size, bounds: gfx::Rect) -> gfx::Rect {
	let (w, h) = (size.w, size.h);
	let Some((sigma, _)) = blur(args) else {
		return bounds;
	};
	let margin = sigma.resolve(&style.length_context(w.min(h))).max(0.0) * 3.0;
	if margin > 0.0 {
		bounds.outset(margin)
	} else {
		bounds
	}
}

/// The blur over its mask's texture.
fn to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let Some((sigma, mask)) = blur(args) else {
		return;
	};
	let (w, h) = (cx.size.w, cx.size.h);
	let sigma = sigma.resolve(&cx.style.length_context(w.min(h))).max(0.0);
	if sigma <= 0.0 {
		return;
	}
	let area = if luminance(cx.style, cx.index) {
		None
	} else {
		blur_area(cx, mask, w, h, cx.bounds)
	};
	if let Some(mask) = variable_mask(cx, mask, w, h) {
		out.push(crate::gpu::variable_blur(mask, sigma, area));
	}
}

/// Whether mask layer `index` of `style` reads luminance.
fn luminance(style: &ComputedStyle, index: usize) -> bool {
	match style.get(Property::MaskMode) {
		Value::Keywords(list) if !list.is_empty() => list[index % list.len()] == Keyword::Luminance,
		Value::Keyword(k) => *k == Keyword::Luminance,
		_ => false,
	}
}

/// Where a variable blur's mask `image` over a `w` × `h` border box can be
/// above zero, across `bounds` (local px): for a linear gradient down or up
/// the box, the rows from the last transparent stop before the first one
/// with any alpha to the first transparent stop after the last such one.
/// `None` (anywhere) for any other mask.
fn blur_area(
	cx: &FilterCx<'_>,
	image: &Image,
	w: f32,
	h: f32,
	bounds: gfx::Rect,
) -> Option<gfx::Rect> {
	if linear_axis(image) != Some(1) {
		return None;
	}
	let gfx::Paint::Gradient(g) = cx.image_paint(image, gfx::Size::new(w, h))? else {
		return None;
	};
	let gfx::GradientGeometry::Linear { start, end } = g.geometry() else {
		return None;
	};
	let dy = end.y - start.y;
	if g.spread() != gfx::Spread::Pad || dy == 0.0 {
		return None;
	}
	let stops = g.stops();
	let lit = |s: &gfx::Stop| s.color.0[3] > 0.0;
	let Some(first) = stops.iter().position(lit) else {
		return Some(gfx::Rect::from_origin_size(bounds.origin(), gfx::Size::new(bounds.w, 0.0)));
	};
	let last = stops.iter().rposition(lit).unwrap_or(first);
	// Gradient offsets as y; unbounded past the stops that end the dark.
	let y = |t: Option<f32>, past: f32| t.map_or(past, |t| t.mul_add(dy, start.y));
	let before = first.checked_sub(1).map(|i| stops[i].offset);
	let after = stops.get(last + 1).map(|s| s.offset);
	let (from, to) = if dy > 0.0 {
		(y(before, f32::NEG_INFINITY), y(after, f32::INFINITY))
	} else {
		(y(after, f32::NEG_INFINITY), y(before, f32::INFINITY))
	};
	let top = from.max(bounds.y);
	let bottom = to.min(bounds.bottom()).max(top);
	Some(gfx::Rect::new(bounds.x, top, bounds.w, bottom - top))
}

/// The axis (0: x, 1: y) a linear gradient varies along when it is the
/// same all across the other (`to bottom`, `90deg`, …).
fn linear_axis(image: &Image) -> Option<usize> {
	let Image::Linear(gradient) = image else {
		return None;
	};
	let LinearDirection::Angle(deg) = gradient.direction else {
		return None;
	};
	let turn = deg.rem_euclid(180.0);
	if turn == 0.0 {
		Some(1)
	} else if turn == 90.0 {
		Some(0)
	} else {
		None
	}
}

/// What a mask texture was rendered for.
#[derive(PartialEq)]
struct MaskKey {
	/// The mask image.
	image:     Image,
	/// The border box's horizontal and vertical length contexts.
	context:   [LengthContext; 2],
	/// What the texture holds of the filter's input bounds: all of them, or
	/// for a strip ([`ramp`]) their extent along its axis alone.
	bounds:    gfx::Rect,
	/// Texels per px.
	scale:     f32,
	/// The clock a `color-field()` mask moves with.
	time:      f32,
	/// Whether it reads luminance.
	luminance: bool,
}

/// The texture of mask `image` over a `w` × `h` border box across the
/// filter's bounds, kept while its key holds.
fn variable_mask(cx: &mut FilterCx<'_>, image: &Image, w: f32, h: f32) -> Option<gfx::ImageId> {
	let bounds = cx.bounds;
	if w <= 0.0
		|| h <= 0.0
		|| bounds.is_empty()
		|| ![w, h, bounds.x, bounds.y, bounds.w, bounds.h]
			.iter()
			.all(|v| v.is_finite())
	{
		return None;
	}
	let style = cx.style;
	let context = [style.length_context(w), style.length_context(h)];
	let scale = cx.scale.max(0.01).min(2048.0 / bounds.w.max(bounds.h));
	let time = if field::is_field(image) {
		props::seconds(style)
	} else {
		0.0
	};
	let luminance = luminance(style, cx.index);
	// A gradient along one axis, read by its alpha, is the same all across
	// the other: a strip of coverage one texel across holds it, which the
	// filter stretches over its bounds, so a new one (the box resized, the
	// gradient restyled) costs no render pass.
	let strip = linear_axis(image)
		.filter(|_| !luminance && matches!(image, Image::Linear(g) if !g.repeating));
	let held = match strip {
		Some(0) => gfx::Rect::new(bounds.x, 0.0, bounds.w, 0.0),
		Some(_) => gfx::Rect::new(0.0, bounds.y, 0.0, bounds.h),
		None => bounds,
	};
	let key = MaskKey { image: image.clone(), context, bounds: held, scale, time, luminance };
	if let Some(axis) = strip {
		return cx.pixels(key, |cx| {
			let gfx::Paint::Gradient(gradient) = cx.image_paint(image, gfx::Size::new(w, h))? else {
				return None;
			};
			ramp(&gradient, axis, Size::new(w, h), bounds, scale)
		});
	}
	cx.texture(key, |cx| {
		// A linear gradient along one axis is the same all across the other:
		// a strip one texel across holds it, and the filter stretches the
		// mask over its bounds anyway.
		let axis = linear_axis(image);
		let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		if luminance {
			let mut layer =
				gfx::Layer::new(gfx::Rect::from_origin_size(gfx::Vec2::ZERO, bounds.size()));
			layer.filters.push(gfx::Filter::LuminanceToAlpha);
			scene.push_layer(layer);
		}
		if let Image::Url(url) = image {
			let rect = gfx::Rect::from_origin_size(-bounds.origin(), gfx::Size::new(w, h));
			if !cx.draw_url(url, &mut scene, rect, gfx::Sampling::Linear) {
				tracing::warn!(
					url = url.as_str(),
					"cannot load CSS variable-blur mask; supported URLs are data:, file:// and local \
					 paths"
				);
				return None;
			}
		} else {
			let paint = cx.image_paint(image, gfx::Size::new(w, h))?;
			// The strip along the varying axis lies at the texture's edge.
			let rect = match axis {
				Some(0) => gfx::Rect::new(-bounds.x, 0.0, w, bounds.h),
				Some(_) => gfx::Rect::new(0.0, -bounds.y, bounds.w, h),
				None => gfx::Rect::from_origin_size(-bounds.origin(), gfx::Size::new(w, h)),
			};
			scene.fill(rect, gfx::Radii::ZERO, &paint);
		}
		if luminance {
			scene.pop_layer();
		}
		let texels = |len: f32| (len * scale).ceil().max(1.0) as u32;
		let width = if axis == Some(1) { 1 } else { texels(bounds.w) };
		let height = if axis == Some(0) { 1 } else { texels(bounds.h) };
		Some(Texture { scene, size: [width, height], scale })
	})
}

/// The coverage of `gradient` (filling a box of `size` at the origin and
/// varying along `axis` alone, [`linear_axis`]) across `bounds`, as an A8
/// strip one texel wide across the other axis at `scale` texels per px:
/// each texel the gradient's alpha at its middle, less what of the texel
/// lies outside the box, as filling the box into such a strip renders it.
fn ramp(
	gradient: &gfx::Gradient,
	axis: usize,
	size: Size,
	bounds: gfx::Rect,
	scale: f32,
) -> Option<gfx::ImageData> {
	let gfx::GradientGeometry::Linear { start, end } = gradient.geometry() else {
		return None;
	};
	let (from, extent) = if axis == 0 {
		(bounds.x, bounds.w)
	} else {
		(bounds.y, bounds.h)
	};
	let texels = (extent * scale).ceil().max(1.0) as u32;
	let start = start[axis];
	let span = end[axis] - start;
	let bytes = (0..texels)
		.map(|i| {
			let lo = from + i as f32 / scale;
			let hi = lo + 1.0 / scale;
			let edge = if axis == 0 { size.w } else { size.h };
			let inside = ((hi.min(edge) - lo.max(0.0)) * scale).clamp(0.0, 1.0);
			let offset = if span == 0.0 {
				0.0
			} else {
				(f32::midpoint(lo, hi) - start) / span
			};
			(alpha_at(gradient.stops(), offset) * inside * 255.0).round() as u8
		})
		.collect();
	let (width, height) = if axis == 0 { (texels, 1) } else { (1, texels) };
	Some(gfx::ImageData { width, height, format: gfx::ImageFormat::A8, bytes })
}

/// The alpha of a gradient's `stops` (in ascending offset order) at
/// `offset`: between two stops their alphas mixed, past the ends the end
/// stop's, at stops sharing an offset the last one's.
fn alpha_at(stops: &[gfx::Stop], offset: f32) -> f32 {
	let Some(after) = stops.iter().position(|stop| stop.offset > offset) else {
		return stops.last().map_or(0.0, |stop| stop.color.a());
	};
	let Some(before) = after.checked_sub(1) else {
		return stops[after].color.a();
	};
	let (a, b) = (stops[before], stops[after]);
	let along = (offset - a.offset) / (b.offset - a.offset);
	(b.color.a() - a.color.a()).mul_add(along, a.color.a())
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba;
	use aiden_math::Vec2;

	use super::*;

	/// A gradient down a box 100 px tall: clear to a quarter, opaque from
	/// three quarters.
	fn fade(up: bool) -> gfx::Gradient {
		let stop = |offset, alpha| gfx::Stop { offset, color: Rgba::new(0.0, 0.0, 0.0, alpha) };
		let (start, end) = (Vec2::new(50.0, 0.0), Vec2::new(50.0, 100.0));
		let (start, end) = if up { (end, start) } else { (start, end) };
		gfx::Gradient::new(gfx::GradientGeometry::Linear { start, end }, [
			stop(0.25, 0.0),
			stop(0.75, 1.0),
		])
	}

	/// The strip holds the gradient's alpha at each texel's middle along the
	/// axis, held past the end stops, and nothing where the bounds leave the
	/// box.
	#[test]
	fn ramp_samples_the_gradient_over_the_box_alone() {
		let bounds = gfx::Rect::new(-30.0, -10.0, 260.0, 120.0);
		let strip = ramp(&fade(false), 1, Size::new(200.0, 100.0), bounds, 1.0).unwrap();
		assert_eq!((strip.width, strip.height, strip.format), (1, 120, gfx::ImageFormat::A8));
		// Rows 0..10 lie above the box, 110.. below it.
		assert!(strip.bytes[..10].iter().all(|&coverage| coverage == 0));
		assert!(strip.bytes[110..].iter().all(|&coverage| coverage == 0));
		// Box y = row - 10: clear to 25, half at 50, opaque from 75.
		assert_eq!(strip.bytes[10 + 20], 0);
		assert_eq!(strip.bytes[10 + 49], 125);
		assert_eq!(strip.bytes[10 + 50], 130);
		assert_eq!(strip.bytes[10 + 80], 255);
		assert_eq!(strip.bytes[10 + 99], 255);
	}

	/// A gradient running up the box reads the same stops from its far end,
	/// and stops sharing an offset switch there at once.
	#[test]
	fn ramp_follows_the_gradient_line_and_hard_stops() {
		let strip =
			ramp(&fade(true), 1, Size::new(200.0, 100.0), gfx::Rect::new(0.0, 0.0, 200.0, 100.0), 1.0)
				.unwrap();
		assert_eq!((strip.bytes[10], strip.bytes[90]), (255, 0));
		let stop = |offset, alpha| gfx::Stop { offset, color: Rgba::new(0.0, 0.0, 0.0, alpha) };
		let hard = [stop(0.0, 0.0), stop(0.5, 0.0), stop(0.5, 1.0), stop(1.0, 1.0)];
		assert_eq!(alpha_at(&hard, 0.499), 0.0);
		assert_eq!(alpha_at(&hard, 0.5), 1.0);
	}
}
