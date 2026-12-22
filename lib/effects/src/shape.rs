//! `-aiden-shape: none | shape-union(<smoothness>, round-rect(x y width
//! height / radius [/ exponent]), …)`: an analytic smooth union of rounded
//! rectangles.
//!
//! The union (superellipse exponent 2–8) clips the element's content
//! and backdrop and shapes its `glass()`. Geometry is
//! relative to the border box (length-percentages, `calc()` included).
//! Registered as a layer shape ([`aiden_ui::register_layer_shape`]).
//!
//! A smoothness under 2px ([`gfx::ShapeSet::MIN_BLEND`]), `0px` included,
//! still rounds the crease where two contours cross at an angle: the blend
//! grows from none where they meet tangent (a shape unioned with an equal
//! one is exactly that shape, so a fill at rest stays its box) to 2px where
//! they cross at ~20° or more. Two shapes a pixel apart in height or offset
//! (a liquid fill's ends mid-spring) then join with a fillet instead of a
//! stepped notch, and callers never need a least smoothness of their own.
//! Contours facing each other across a gap or a neck keep the smoothness
//! given, so a hard union never bridges a gap.
//!
//! `-aiden-shape-stroke: none | <length> [inside | outside]?` turns the
//! shape into its outline: the element then shows in the band that wide
//! along the union's contour, necks and fillets included, and nowhere else.
//! `inside` (the default, omitted when serialized) keeps the band just
//! inside the contour; `outside` keeps it just outside, where the element
//! paints past its border box by the band's width (its background's
//! painting area, ink and layer bounds grow to cover the band; gradients
//! position over that grown box). A ring around a liquid body is a second
//! element with the body's shape, a stroke and the ring's color as its
//! background; an outside one is the contact line Apple draws around glass.
//! Two strokes of the same alignment interpolate their widths; across
//! alignments the value flips discretely.
//!
//! ```css
//! .body, .ring, .edge { -aiden-shape: shape-union(12px, round-rect(0 0 60% 100% / 50%),
//!                                                          round-rect(55% 0 45% 100% / 50%)); }
//! .ring { -aiden-shape-stroke: 1.5px; background: var(--accent); }
//! .edge { -aiden-shape-stroke: 1px outside; background: var(--pop-edge); }
//! ```

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_ui::{
	ComputedStyle, LayerShape,
	css::{
		self, Absolutize, Invalidation, Keyword, Length, Native, NativeValue, PResult, Parser,
		Property, PropertyDesc, Syntax, Value, grammar as css_grammar, invalid, lerp_length,
	},
	gfx,
};

use crate::grammar;

/// One analytic rounded rectangle.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundRect {
	/// Local x, y, width and height.
	pub rect:     [Length; 4],
	/// Uniform corner radius.
	pub radius:   Length,
	/// Superellipse exponent, in [2, 8].
	pub exponent: f32,
}

impl RoundRect {
	/// A rectangle with circular corners (the default exponent).
	#[must_use]
	pub fn new(rect: [Length; 4], radius: Length) -> Self {
		Self { rect, radius, exponent: 2.0 }
	}
}

/// Smooth union shared by fill, content clipping and refraction.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeUnion {
	/// Smooth-min blending distance.
	pub smoothness: Length,
	/// Shapes in author order; no small fixed limit.
	pub shapes:     Vec<RoundRect>,
}

impl From<ShapeUnion> for Value {
	fn from(union: ShapeUnion) -> Self {
		Self::Native(NativeValue::new(union))
	}
}

/// A `-aiden-shape-stroke` band: its width and the side of the contour
/// it lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeStroke {
	/// Band width.
	pub width: Length,
	/// The side of the contour the band lies on.
	pub align: gfx::StrokeAlign,
}

/// `<length>`, then `outside` when the band lies outside the contour.
impl Display for ShapeStroke {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(f, "{}", self.width)?;
		if self.align == gfx::StrokeAlign::Outside {
			f.write_str(" outside")?;
		}
		Ok(())
	}
}

impl Native for ShapeStroke {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.align == other.align)
			.then(|| Self { width: lerp_length(&self.width, &other.width, t), align: self.align })
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		cx.length(&mut self.width);
	}
}

/// `round-rect(x y width height / radius [/ exponent])`; the default
/// exponent 2 is omitted.
impl Display for RoundRect {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y, w, h] = &self.rect;
		write!(f, "round-rect({x} {y} {w} {h} / {}", self.radius)?;
		if self.exponent != 2.0 {
			write!(f, " / {}", self.exponent)?;
		}
		f.write_str(")")
	}
}

/// `shape-union(smoothness, round-rect(…), …)`.
impl Display for ShapeUnion {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(f, "shape-union({}", self.smoothness)?;
		for shape in &self.shapes {
			write!(f, ", {shape}")?;
		}
		f.write_str(")")
	}
}

impl Native for ShapeUnion {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.shapes.len() == other.shapes.len()).then(|| Self {
			smoothness: lerp_length(&self.smoothness, &other.smoothness, t),
			shapes:     self
				.shapes
				.iter()
				.zip(&other.shapes)
				.map(|(a, b)| RoundRect {
					rect:     crate::lengths(&a.rect, &b.rect, t),
					radius:   lerp_length(&a.radius, &b.radius, t),
					exponent: crate::lerp(a.exponent, b.exponent, t),
				})
				.collect(),
		})
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		cx.length(&mut self.smoothness);
		for shape in &mut self.shapes {
			shape.rect.iter_mut().for_each(|l| cx.length(l));
			cx.length(&mut shape.radius);
		}
	}
}

/// `-aiden-shape`.
static PROPERTY: LazyLock<Property> = LazyLock::new(|| {
	css::register_property(PropertyDesc {
		name:         "-aiden-shape",
		syntax:       Syntax::Native { parse, interpolate: None },
		initial:      "none",
		inherited:    false,
		animatable:   true,
		invalidation: Invalidation::Paint,
	})
});

/// `-aiden-shape`: `none` ([`Keyword::None`]) or a [`ShapeUnion`].
pub fn property() -> Property {
	*PROPERTY
}

/// The shape property if registered, without opting the host into it.
#[must_use]
pub fn registered_property() -> Option<Property> {
	LazyLock::get(&PROPERTY).copied()
}

/// `-aiden-shape-stroke`.
static STROKE: LazyLock<Property> = LazyLock::new(|| {
	css::register_property(PropertyDesc {
		name:         "-aiden-shape-stroke",
		syntax:       Syntax::Native { parse: parse_stroke, interpolate: None },
		initial:      "none",
		inherited:    false,
		animatable:   true,
		invalidation: Invalidation::Paint,
	})
});

/// `-aiden-shape-stroke`: `none` ([`Keyword::None`], the shape's
/// interior) or the [`ShapeStroke`] band the shape becomes.
pub fn stroke_property() -> Property {
	*STROKE
}

/// Registers `-aiden-shape`, `-aiden-shape-stroke` and the layer shape
/// they describe.
pub(crate) fn register() {
	LazyLock::force(&PROPERTY);
	LazyLock::force(&STROKE);
	aiden_ui::register_layer_shape(LayerShape {
		has:    |style| union(style).is_some(),
		shape:  |style, size| shape(style, size.w, size.h),
		bounds: |style, size| bounds(style, size.w, size.h),
		same:   |a, b| {
			a.get(property()) == b.get(property())
				&& a.get(stroke_property()) == b.get(stroke_property())
		},
	});
}

/// Parses `none` or a nonnegative length, then `inside` or `outside`.
fn parse_stroke(input: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(input) {
		return Ok(Value::Keyword(Keyword::None));
	}
	let width = grammar::positive_length(input, false)?;
	let align = if input
		.try_parse(|i| i.expect_ident_matching("outside"))
		.is_ok()
	{
		gfx::StrokeAlign::Outside
	} else {
		let _ = input.try_parse(|i| i.expect_ident_matching("inside"));
		gfx::StrokeAlign::Inside
	};
	Ok(Value::Native(NativeValue::new(ShapeStroke { width, align })))
}

/// `style`'s stroke band, if it has one.
fn stroke(style: &ComputedStyle) -> Option<&ShapeStroke> {
	style.get(stroke_property()).native()
}

/// Parses `none` or `shape-union(…)`.
fn parse(input: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(input) {
		return Ok(Value::Keyword(Keyword::None));
	}
	input.expect_function_matching("shape-union")?;
	let union = input.parse_nested_block(|i| {
		let smoothness = grammar::positive_length(i, false)?;
		i.expect_comma()?;
		let shapes = i.parse_comma_separated(|i| {
			i.expect_function_matching("round-rect")?;
			i.parse_nested_block(|i| {
				let rect = grammar::rect(i)?;
				i.expect_delim('/')?;
				let radius = grammar::positive_length(i, false)?;
				let exponent = if i.try_parse(|i| i.expect_delim('/')).is_ok() {
					css_grammar::number(i)?
				} else {
					2.0
				};
				if !(2.0..=8.0).contains(&exponent) {
					return invalid(aiden_i18n::tr!(
						"css.round-rect-exponent",
						function = "round-rect",
					));
				}
				Ok(RoundRect { rect, radius, exponent })
			})
		})?;
		if shapes.is_empty() {
			return invalid(aiden_i18n::tr!("css.union-shape", function = "shape-union"));
		}
		Ok(ShapeUnion { smoothness, shapes })
	})?;
	Ok(union.into())
}

/// `style`'s shape union, if it has one.
pub fn union(style: &ComputedStyle) -> Option<&ShapeUnion> {
	style.get(property()).native()
}

/// `lengths` (x, y, width, height) resolved in a `w` × `h` box, the size
/// nonnegative.
pub(crate) fn rect(style: &ComputedStyle, lengths: &[Length; 4], w: f32, h: f32) -> gfx::Rect {
	let x = style.length_context(w);
	let y = style.length_context(h);
	gfx::Rect::new(
		lengths[0].resolve(&x),
		lengths[1].resolve(&y),
		lengths[2].resolve(&x).max(0.0),
		lengths[3].resolve(&y).max(0.0),
	)
}

/// `style`'s shape over a `w` × `h` border box.
fn shape(style: &ComputedStyle, w: f32, h: f32) -> Option<gfx::ShapeSet> {
	let union = union(style)?;
	let cx = style.length_context(w.min(h));
	let shapes: Vec<_> = union
		.shapes
		.iter()
		.map(|s| {
			let rect = rect(style, &s.rect, w, h);
			gfx::Shape {
				rect,
				radii: gfx::Radii::all(s.radius.resolve(&cx)).clamped(&rect),
				exponent: s.exponent,
			}
		})
		.collect();
	let set = gfx::ShapeSet::new(shapes, union.smoothness.resolve(&cx));
	Some(match stroke(style) {
		Some(s) => set.stroked(s.width.resolve(&cx), s.align),
		None => set,
	})
}

/// Shape extent including smooth-union bulge and an outside band, without
/// allocating geometry.
fn bounds(style: &ComputedStyle, w: f32, h: f32) -> Option<gfx::Rect> {
	let union = union(style)?;
	let mut bounds: Option<gfx::Rect> = None;
	let mut count = 0usize;
	for s in &union.shapes {
		let r = rect(style, &s.rect, w, h);
		if !r.is_empty() && [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) {
			bounds = Some(bounds.map_or(r, |b| b.union(&r)));
			count += 1;
		}
	}
	let cx = style.length_context(w.min(h));
	let smoothness = union.smoothness.resolve(&cx).max(gfx::ShapeSet::MIN_BLEND);
	let outset = stroke(style)
		.filter(|s| s.align == gfx::StrokeAlign::Outside)
		.map_or(0.0, |s| s.width.resolve(&cx))
		.max(0.0);
	bounds.map(|b| b.outset(count.saturating_sub(1) as f32 * smoothness * 0.25 + outset))
}
