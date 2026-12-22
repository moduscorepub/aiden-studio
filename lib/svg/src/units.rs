//! SVG numeric grammars and conversions between viewport and user coordinates.

use std::{f32::consts::SQRT_2, fmt, ptr};

use aiden_css::{
	FontLengthMetrics, Length, LengthContext, Property, Transform, Unit, Value,
	svg::{angle_degrees, length_dimension, length_token, number_token, scan_list, svg_space},
};
use aiden_math::{Affine2, Mat4, Rect, Size, Vec2, Vec4};

use crate::{
	eval::{self, Style},
	tree::{Align, PreserveAspectRatio},
};

/// The viewport and typography used to resolve lengths in SVG user units.
#[derive(Clone, Copy)]
pub struct UnitsContext<'a> {
	/// The current SVG viewport, expressed in user units.
	pub viewport:       Size,
	/// User units in one inch.
	pub dpi:            f32,
	/// The current font size.
	pub font_size:      f32,
	/// The document root's font size.
	pub root_font_size: f32,
	/// X-height to use when no font metrics are supplied.
	pub x_height:       f32,
	/// The element's style, consulted only when a length needs it.
	pub font_style:     Option<&'a dyn Style>,
	/// The root's style, used for `rlh` and the viewport's writing axes.
	pub root_style:     Option<&'a dyn Style>,
}

impl fmt::Debug for UnitsContext<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("UnitsContext")
			.field("viewport", &self.viewport)
			.field("dpi", &self.dpi)
			.field("font_size", &self.font_size)
			.field("root_font_size", &self.root_font_size)
			.field("x_height", &self.x_height)
			.finish_non_exhaustive()
	}
}

impl PartialEq for UnitsContext<'_> {
	fn eq(&self, other: &Self) -> bool {
		let same = |a: Option<&dyn Style>, b: Option<&dyn Style>| match (a, b) {
			(Some(a), Some(b)) => ptr::eq(a, b),
			(None, None) => true,
			_ => false,
		};
		self.viewport == other.viewport
			&& self.dpi == other.dpi
			&& self.font_size == other.font_size
			&& self.root_font_size == other.root_font_size
			&& self.x_height == other.x_height
			&& same(self.font_style, other.font_style)
			&& same(self.root_style, other.root_style)
	}
}

impl UnitsContext<'_> {
	/// The cacheable scalar bases, without borrowed styles.
	pub(crate) const fn without_styles(self) -> UnitsContext<'static> {
		UnitsContext {
			viewport:       self.viewport,
			dpi:            self.dpi,
			font_size:      self.font_size,
			root_font_size: self.root_font_size,
			x_height:       self.x_height,
			font_style:     None,
			root_style:     None,
		}
	}

	/// Removes the current source while retaining the document root's style.
	pub(crate) const fn without_font_style(mut self) -> Self {
		self.font_style = None;
		self
	}

	/// Resolves a length against a supplied percentage reference without
	/// acquiring a font for ordinary units.
	pub fn resolve_length(&self, length: &Length, percent_base: f32) -> f32 {
		self.resolve_length_in(length, percent_base, None)
	}

	pub(crate) fn resolve_length_in(
		&self,
		length: &Length,
		percent_base: f32,
		viewport_vertical: Option<bool>,
	) -> f32 {
		if let Some(px) = length.as_px() {
			return px;
		}
		let cx = self.length_context(length, percent_base, viewport_vertical);
		length.resolve_with(&cx, || self.font_metrics(), || self.root_metrics())
	}

	pub(crate) fn absolutize(&self, length: &mut Length) {
		if matches!(length, Length::Px(_) | Length::Percent(_)) {
			return;
		}
		let cx = self.length_context(length, 0.0, None);
		length.absolutize_with(&cx, || self.font_metrics(), || self.root_metrics());
	}

	/// `lh` in `line-height` refers to the inherited line height; `rlh` on
	/// the root has the same exception.
	pub(crate) fn resolve_line_height(&self, length: &Length, inherited: &Self) -> f32 {
		let mut cx = self.length_context(length, self.font_size, None);
		if length.any_unit(|u| u == Unit::Lh) {
			cx.line_height = Some(inherited.resolve_length(&Length::Lh(1.0), 0.0));
		}
		if length.any_unit(|u| u == Unit::Rlh)
			&& self
				.root_style
				.zip(self.font_style)
				.is_some_and(|(root, current)| ptr::eq(root, current))
		{
			cx.root_line_height = Some(inherited.resolve_length(&Length::Lh(1.0), 0.0));
		}
		length.resolve_with(&cx, || self.font_metrics(), || self.root_metrics())
	}

	fn length_context(
		&self,
		length: &Length,
		percent_base: f32,
		viewport_vertical: Option<bool>,
	) -> LengthContext {
		if length.any_unit(|u| matches!(u, Unit::Rem | Unit::Rlh | Unit::Vi | Unit::Vb))
			&& let Some(style) = self.root_style.or(self.font_style)
		{
			style.note_root_length();
		}
		LengthContext {
			em: self.font_size,
			rem: self.root_font_size,
			percent_base,
			viewport_width: self.viewport.w,
			viewport_height: self.viewport.h,
			viewport_vertical: viewport_vertical.unwrap_or_else(|| {
				length.any_unit(|u| matches!(u, Unit::Vi | Unit::Vb)) && self.viewport_is_vertical()
			}),
			line_height: length
				.any_unit(|u| u == Unit::Lh)
				.then(|| self.font_style.and_then(eval::line_height))
				.flatten(),
			root_line_height: length
				.any_unit(|u| u == Unit::Rlh)
				.then(|| self.root_style.and_then(eval::line_height))
				.flatten(),
		}
	}

	fn font_metrics(&self) -> FontLengthMetrics {
		self.font_style.map_or_else(
			|| FontLengthMetrics {
				x_height: (self.font_size != 0.0).then_some(self.x_height / self.font_size),
				..FontLengthMetrics::default()
			},
			Style::font_length_metrics,
		)
	}

	fn root_metrics(&self) -> FontLengthMetrics {
		self
			.root_style
			.map_or_else(FontLengthMetrics::default, Style::font_length_metrics)
	}

	fn viewport_is_vertical(&self) -> bool {
		self
			.root_style
			.or(self.font_style)
			.is_some_and(|style| eval::writing_mode(style) != eval::WritingMode::HorizontalTb)
	}

	/// The viewport diagonal normalized so a square's diagonal equals its width.
	pub fn diag(&self) -> f32 {
		self.viewport.w.hypot(self.viewport.h) / SQRT_2
	}

	/// Reference length used to resolve a percentage on the given axis.
	pub(crate) fn percent_base(&self, axis: Axis) -> f32 {
		match axis {
			Axis::X => self.viewport.w,
			Axis::Y => self.viewport.h,
			Axis::Other => self.diag(),
		}
	}
}

/// The reference dimension for percentage lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
	/// The viewport width.
	X,
	/// The viewport height.
	Y,
	/// The normalized viewport diagonal.
	Other,
}

/// Resolves an SVG length into current user units.
pub fn parse_length(s: &str, axis: Axis, ctx: &UnitsContext) -> Option<f32> {
	parse_length_with_base(s, ctx, || ctx.percent_base(axis), false)
}

/// Resolves bare numbers and percentages against the supplied bounding-box
/// dimension in object-bounding-box coordinates, or resolves an ordinary
/// user-space length.
pub fn parse_length_or_pct_bbox(
	s: &str,
	bbox_len: f32,
	axis: Axis,
	ctx: &UnitsContext,
	object_bbox: bool,
) -> Option<f32> {
	parse_length_with_base(
		s,
		ctx,
		|| {
			if object_bbox {
				bbox_len
			} else {
				ctx.percent_base(axis)
			}
		},
		object_bbox,
	)
}

fn parse_length_with_base(
	s: &str,
	ctx: &UnitsContext,
	base: impl FnOnce() -> f32,
	object_bbox: bool,
) -> Option<f32> {
	let s = trim_number(s);
	let length = if let Some((n, end)) = number_token(s) {
		let unit = &s[end..];
		if unit.is_empty() {
			return if object_bbox {
				finite(n * base())
			} else {
				Some(n)
			};
		}
		length_dimension(n, unit, ctx.dpi)?
	} else {
		let (length, end) = length_token(s, ctx.dpi)?;
		if end != s.len() {
			return None;
		}
		length
	};
	resolve(&length, ctx, base)
}

fn resolve(length: &Length, ctx: &UnitsContext, base: impl FnOnce() -> f32) -> Option<f32> {
	if let Length::Px(px) = *length {
		return finite(px);
	}
	let base = if length.any_unit(|u| u == Unit::Percent) {
		base()
	} else {
		0.0
	};
	finite(ctx.resolve_length(length, base))
}

/// Parses a single finite SVG number.
pub fn parse_number(s: &str) -> Option<f32> {
	let (n, unit) = dimension(s)?;
	unit.is_empty().then_some(n)
}

/// Parses the valid prefix of an SVG comma- or whitespace-separated number
/// list.
pub fn parse_number_list(s: &str) -> Vec<f32> {
	let mut out = Vec::new();
	let _ = scan_list(s, number_token, |n| {
		out.push(n);
		Some(())
	});
	out
}

/// Parses and resolves the valid prefix of an SVG length list.
pub fn parse_length_list(s: &str, axis: Axis, ctx: &UnitsContext) -> Vec<f32> {
	let mut out = Vec::new();
	let _ = scan_list(
		s,
		|s| length_token(s, ctx.dpi),
		|length| {
			out.push(resolve(&length, ctx, || ctx.percent_base(axis))?);
			Some(())
		},
	);
	out
}

/// Parses a number or percentage and clamps it to the legal opacity range.
pub fn parse_opacity(s: &str) -> Option<f32> {
	let (n, unit) = dimension(s)?;
	Some(
		match unit {
			"" => n,
			"%" => n / 100.0,
			_ => return None,
		}
		.clamp(0.0, 1.0),
	)
}

/// Parses an SVG angle, expressed in degrees when no unit is specified.
pub fn parse_angle_deg(s: &str) -> Option<f32> {
	let (n, unit) = dimension(s)?;
	angle_degrees(n, unit)
}

fn finite(n: f32) -> Option<f32> {
	n.is_finite().then_some(n)
}

fn dimension(s: &str) -> Option<(f32, &str)> {
	let s = trim_number(s);
	let (value, end) = number_token(s)?;
	Some((value, &s[end..]))
}

fn trim_number(s: &str) -> &str {
	let s = s.trim_ascii();
	let bytes = s.as_bytes();
	let may_be_space = |b: &u8| !b.is_ascii() || *b == b'\x0b';
	if bytes.first().is_some_and(may_be_space) || bytes.last().is_some_and(may_be_space) {
		// Preserve the original Unicode whitespace accepted at the edges.
		s.trim()
	} else {
		s
	}
}

fn numbers<const N: usize>(s: &str) -> Option<([f32; N], usize)> {
	let mut out = [0.0; N];
	let mut len = 0;
	scan_list(s, number_token, |n| {
		*out.get_mut(len)? = n;
		len += 1;
		Some(())
	})?;
	Some((out, len))
}

/// Composes SVG attribute transforms in written order, stopping at the first
/// error.
pub fn parse_transform(s: &str) -> Affine2 {
	parse_transform_attribute(s).unwrap_or(Affine2::IDENTITY)
}

/// The valid prefix of an SVG transform list, if it starts with a transform.
pub(crate) fn parse_transform_attribute(mut s: &str) -> Option<Affine2> {
	let mut out = Affine2::IDENTITY;
	let mut any = false;
	s = s.trim_start_matches(svg_space);
	while let Some(open) = s.find('(') {
		let name = s[..open].trim_end_matches(svg_space);
		let Some((args, rest)) = s[open + 1..].split_once(')') else {
			break;
		};
		let Some(next) = transform(name, args) else {
			break;
		};
		let combined = out * next;
		if !combined.is_finite() {
			break;
		}
		any = true;
		out = combined;
		s = rest.trim_start_matches(svg_space);
		if let Some(rest) = s.strip_prefix(',') {
			s = rest.trim_start_matches(svg_space);
		}
	}
	any.then_some(out)
}

/// A live SVG `transform` attribute as a presentation hint, suitable for
/// cascading with CSS without accepting CSS-only transform functions.
pub fn transform_hint(s: &str) -> Option<Value> {
	if let Some(transform) = parse_transform_attribute(s) {
		return Some(Transform::matrix(affine_matrix(transform)).into());
	}
	let value = aiden_css::svg::parse_presentation(Property::Transform, s);
	match &value {
		Some(Value::Wide(_)) => value,
		Some(Value::Transforms(list)) if list.is_empty() => value,
		_ => None,
	}
}

pub(crate) const fn affine_matrix(transform: Affine2) -> Mat4 {
	Mat4::from_cols(
		transform.matrix2.x_axis.extend(0.0).extend(0.0),
		transform.matrix2.y_axis.extend(0.0).extend(0.0),
		Vec4::Z,
		transform.translation.extend(0.0).extend(1.0),
	)
}

fn transform(name: &str, args: &str) -> Option<Affine2> {
	let ([a, b, c, d, e, f], count) = numbers::<6>(args)?;
	Some(match (name, count) {
		("matrix", 6) => Affine2::from_cols_array(&[a, b, c, d, e, f]),
		("translate", 1 | 2) => Affine2::from_translation(Vec2::new(a, b)),
		("scale", 1) => Affine2::from_scale(Vec2::splat(a)),
		("scale", 2) => Affine2::from_scale(Vec2::new(a, b)),
		("rotate", 1) => Affine2::from_angle(a.to_radians()),
		("rotate", 3) => around(Affine2::from_angle(a.to_radians()), Vec2::new(b, c)),
		("skewX", 1) => Affine2::from_cols_array(&[1.0, 0.0, a.to_radians().tan(), 1.0, 0.0, 0.0]),
		("skewY", 1) => Affine2::from_cols_array(&[1.0, a.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
		_ => return None,
	})
}

/// Applies the local transform relative to a different origin.
pub(crate) fn around(mut transform: Affine2, origin: Vec2) -> Affine2 {
	transform.translation += origin - transform.matrix2 * origin;
	transform
}

/// Parses a view box with four numbers and nonnegative dimensions.
pub fn parse_view_box(s: &str) -> Option<Rect> {
	let ([x, y, w, h], 4) = numbers::<4>(s)? else {
		return None;
	};
	(w >= 0.0 && h >= 0.0).then(|| Rect::new(x, y, w, h))
}

/// Parses `preserveAspectRatio`, using `xMidYMid meet` for an invalid value.
pub fn parse_preserve_aspect_ratio(s: &str) -> PreserveAspectRatio {
	let mut tokens = s.split_ascii_whitespace();
	let mut name = tokens.next();
	let defer = name == Some("defer");
	if defer {
		name = tokens.next();
	}
	let align = match name {
		Some("none") => Align::None,
		Some("xMinYMin") => Align::XMinYMin,
		Some("xMidYMin") => Align::XMidYMin,
		Some("xMaxYMin") => Align::XMaxYMin,
		Some("xMinYMid") => Align::XMinYMid,
		Some("xMidYMid") => Align::XMidYMid,
		Some("xMaxYMid") => Align::XMaxYMid,
		Some("xMinYMax") => Align::XMinYMax,
		Some("xMidYMax") => Align::XMidYMax,
		Some("xMaxYMax") => Align::XMaxYMax,
		_ => return PreserveAspectRatio::default(),
	};
	let slice = match tokens.next() {
		None | Some("meet") => false,
		Some("slice") => align != Align::None,
		_ => return PreserveAspectRatio::default(),
	};
	if tokens.next().is_some() {
		return PreserveAspectRatio::default();
	}
	PreserveAspectRatio { defer, align, slice }
}

/// How an intrinsic size fits into a target area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
	/// Match both target axes independently.
	Fill,
	/// Preserve the aspect ratio without overflowing the target.
	Contain,
	/// Preserve the aspect ratio while covering the whole target.
	Cover,
	/// Keep the intrinsic size.
	None,
	/// Fit within the target without enlarging the intrinsic size.
	ScaleDown,
}

/// The per-axis scale for fitting a positive intrinsic size into `target`.
pub fn fit_scale(source: Size, target: Size, fit: Fit) -> Vec2 {
	let ratio = || Vec2::new(target.w / source.w, target.h / source.h);
	match fit {
		Fit::Fill => ratio(),
		Fit::Contain => Vec2::splat(ratio().min_element()),
		Fit::Cover => Vec2::splat(ratio().max_element()),
		Fit::ScaleDown => Vec2::splat(ratio().min_element().min(1.0)),
		Fit::None => Vec2::ONE,
	}
}

/// The space left by the fitted size, negative on any overflowing axis.
pub fn fit_space(target: Size, fitted: Size) -> Vec2 {
	Vec2::new(target.w - fitted.w, target.h - fitted.h)
}

/// Maps a source view box into a viewport at the origin. An empty source or
/// destination has no drawable area and maps to the origin.
pub fn view_box_to_transform(view_box: Rect, aspect: PreserveAspectRatio, target: Size) -> Affine2 {
	if view_box.w <= 0.0 || view_box.h <= 0.0 || target.w <= 0.0 || target.h <= 0.0 {
		return Affine2::ZERO;
	}
	let fit = if aspect.align == Align::None {
		Fit::Fill
	} else if aspect.slice {
		Fit::Cover
	} else {
		Fit::Contain
	};
	let scale = fit_scale(view_box.size(), target, fit);
	let offset = if aspect.align == Align::None {
		Vec2::ZERO
	} else {
		let x = match aspect.align {
			Align::XMidYMin | Align::XMidYMid | Align::XMidYMax => 0.5,
			Align::XMaxYMin | Align::XMaxYMid | Align::XMaxYMax => 1.0,
			_ => 0.0,
		};
		let y = match aspect.align {
			Align::XMinYMid | Align::XMidYMid | Align::XMaxYMid => 0.5,
			Align::XMinYMax | Align::XMidYMax | Align::XMaxYMax => 1.0,
			_ => 0.0,
		};
		fit_space(target, Size::new(view_box.w * scale.x, view_box.h * scale.y)) * Vec2::new(x, y)
	};
	let mut out = Affine2::from_scale(scale);
	out.translation = offset - Vec2::new(view_box.x, view_box.y) * scale;
	if out.is_finite() { out } else { Affine2::ZERO }
}

/// Extracts an in-document fragment from `url(#id)` or a quoted equivalent.
pub fn parse_url_id(s: &str) -> Option<&str> {
	let s = s.trim();
	if !s.get(..4)?.eq_ignore_ascii_case("url(") {
		return None;
	}
	let inner = s[4..].strip_suffix(')')?.trim();
	if let Some(quote @ ('\'' | '"')) = inner.chars().next() {
		let id = inner[1..].strip_suffix(quote)?;
		return (!id.contains(quote)).then(|| parse_href_id(id)).flatten();
	}
	if inner.contains(['\'', '"', '(', ')']) {
		return None;
	}
	parse_href_id(inner)
}

/// Extracts a nonempty in-document fragment from an SVG `href`.
pub fn parse_href_id(s: &str) -> Option<&str> {
	let id = s.trim().strip_prefix('#')?;
	(!id.is_empty() && !id.bytes().any(|b| b.is_ascii_whitespace())).then_some(id)
}

#[cfg(test)]
mod tests {
	use super::*;

	const CTX: UnitsContext<'static> = UnitsContext {
		viewport:       Size::new(200.0, 100.0),
		dpi:            120.0,
		font_size:      16.0,
		root_font_size: 10.0,
		x_height:       7.0,
		font_style:     None,
		root_style:     None,
	};

	#[test]
	fn lengths_use_the_actual_unit_and_reference_dimension() {
		for (text, axis, expected) in [
			("-1.5e+1px", Axis::Other, -15.0),
			("2.54cm", Axis::Other, 120.0),
			("2em", Axis::X, 32.0),
			("2ex", Axis::X, 14.0),
			("2ch", Axis::Y, 16.0),
			("2cap", Axis::Y, 25.6),
			("2ic", Axis::Y, 32.0),
			("2lh", Axis::X, 38.4),
			("2rem", Axis::X, 20.0),
			("2rlh", Axis::X, 24.0),
			("50%", Axis::X, 100.0),
			("50%", Axis::Y, 50.0),
			("50%", Axis::Other, 50.0 * 2.5_f32.sqrt()),
			("5vw", Axis::Y, 10.0),
			("5vh", Axis::X, 5.0),
			("5vi", Axis::Y, 10.0),
			("5vb", Axis::X, 5.0),
		] {
			assert!((parse_length(text, axis, &CTX).unwrap() - expected).abs() < 0.001, "{text}");
		}
		assert_eq!(parse_length_or_pct_bbox(".5", 80.0, Axis::X, &CTX, true), Some(40.0));
		assert_eq!(parse_length_or_pct_bbox("50%", 80.0, Axis::X, &CTX, false), Some(100.0));
		assert_eq!(parse_length_list("1em, -2e0ex 5%", Axis::X, &CTX), [16.0, -14.0, 10.0]);
		assert_eq!(parse_number_list("1,-2e-2 +3.5 .4"), [1.0, -0.02, 3.5, 0.4]);
		assert_eq!(parse_number("1e309"), None);
		assert_eq!(parse_opacity("140%"), Some(1.0));
	}

	#[test]
	fn math_lengths_keep_svg_dpi_and_percentage_references() {
		assert_eq!(parse_length("calc(1in + min(1rem, 2ex))", Axis::X, &CTX), Some(130.0));
		assert_eq!(
			parse_length_or_pct_bbox("clamp(0px, calc(50% + 1in), 200px)", 80.0, Axis::Y, &CTX, true),
			Some(160.0)
		);
		assert_eq!(parse_length_list("calc(1in + 1rem), min(20px, 10%)", Axis::Y, &CTX), [
			130.0, 10.0
		]);
	}

	#[test]
	fn angles_accept_unitless_degrees_and_case_insensitive_units() {
		for text in ["90", "90deg", ".25TURN", "100Grad", "1.57079632679RAD"] {
			let angle = parse_angle_deg(text).unwrap();
			assert!((angle - 90.0).abs() < 0.0001, "{text}: {angle}");
		}
		for text in ["90px", "90 deg", "1e37turn"] {
			assert_eq!(parse_angle_deg(text), None, "{text}");
		}
	}

	#[test]
	fn single_numbers_do_not_consume_list_separators() {
		assert_eq!(parse_number("\u{2003} +1.e2 \t"), Some(100.0));
		assert_eq!(parse_number("1,"), None);
		assert_eq!(parse_length("1,px", Axis::X, &CTX), None);
		assert_eq!(parse_length("1 px", Axis::X, &CTX), None);
		assert_eq!(parse_number_list("1,\x0c2"), [1.0]);
	}

	#[test]
	fn transform_keeps_the_prefix_and_rotates_about_the_given_center() {
		let t = parse_transform("translate(10 20) scale(2) rotate(90, 1, 2) broken(0) scale(99)");
		let p = t.transform_point2(Vec2::new(2.0, 2.0));
		assert!((p - Vec2::new(12.0, 26.0)).length() < 0.0001);
		let t = parse_transform("skewX(45), skewY(45)");
		assert!((t.transform_point2(Vec2::new(1.0, 0.0)) - Vec2::new(2.0, 1.0)).length() < 0.0001);
	}

	#[test]
	fn view_box_alignment_handles_translation_letterboxing_and_crop() {
		let view_box = parse_view_box("10 20 100 50").unwrap();
		assert!(parse_view_box("10 20 -100 50").is_none());
		assert!(parse_view_box("10 20 100 50,").is_none());
		let target = Size::new(100.0, 100.0);
		for (aspect, expected) in [
			("xMidYMax meet", Vec2::new(0.0, 50.0)),
			("xMaxYMid slice", Vec2::new(-100.0, 0.0)),
			("none", Vec2::ZERO),
		] {
			let t = view_box_to_transform(view_box, parse_preserve_aspect_ratio(aspect), target);
			assert_eq!(t.transform_point2(Vec2::new(10.0, 20.0)), expected);
		}
		assert_eq!(
			view_box_to_transform(view_box, PreserveAspectRatio::default(), Size::ZERO),
			Affine2::ZERO
		);
	}

	#[test]
	fn local_references_reject_empty_and_external_urls() {
		assert_eq!(parse_url_id(" URL(  '#paint'  ) "), Some("paint"));
		assert_eq!(parse_url_id("url(#)"), None);
		assert_eq!(parse_url_id("url(other.svg#paint)"), None);
		assert_eq!(parse_href_id(" #shape "), Some("shape"));
	}
}
