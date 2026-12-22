//! `color-field(anchor(<color>, x y, radius [, ax ay, fx fy, px py]), …)`: a
//! normalized, compact-support radial color field as an `<image>`.
//!
//! Anchors oscillate by their amplitude at their frequency (radians/second) and
//! phase with `-aiden-time` (x by sine, y by cosine); geometry is relative
//! to the image tile. Compatible anchor lists interpolate componentwise; a
//! changed count switches discretely.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_color::Rgba;
use aiden_math::Vec2;
use aiden_ui::{
	ComputedStyle, ImageFnId,
	css::{
		Absolutize, CssColor, Image, Length, Native, NativeValue, PResult, Parser, Value,
		grammar as css_grammar, invalid, lerp_color, lerp_length,
	},
	gfx,
};

use crate::{gpu, grammar, props};

/// Animated color-field anchor.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
	/// Straight sRGB color.
	pub color:     Rgba,
	/// Local center.
	pub position:  [Length; 2],
	/// Radial influence distance.
	pub radius:    Length,
	/// Horizontal and vertical oscillation amplitude.
	pub amplitude: [Length; 2],
	/// Horizontal and vertical frequency in radians/second.
	pub frequency: Vec2,
	/// Horizontal and vertical phase in radians.
	pub phase:     Vec2,
}

/// `color-field()`'s arguments: its anchors in author order.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorField {
	/// Author-ordered anchors.
	pub anchors: Vec<Anchor>,
}

/// `anchor(color, x y, radius [, ax ay, fx fy, px py])`; the motion tail is
/// omitted when it is all zero.
impl Display for Anchor {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y] = &self.position;
		write!(f, "anchor({}, {x} {y}, {}", CssColor(self.color), self.radius)?;
		let still = self.amplitude == [Length::ZERO, Length::ZERO]
			&& self.frequency == Vec2::ZERO
			&& self.phase == Vec2::ZERO;
		if !still {
			let [ax, ay] = &self.amplitude;
			let (fx, fy) = (self.frequency.x, self.frequency.y);
			let (px, py) = (self.phase.x, self.phase.y);
			write!(f, ", {ax} {ay}, {fx} {fy}, {px} {py}")?;
		}
		f.write_str(")")
	}
}

/// The anchors, comma-separated (what `color-field(…)` holds).
impl Display for ColorField {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		for (i, anchor) in self.anchors.iter().enumerate() {
			if i > 0 {
				f.write_str(", ")?;
			}
			write!(f, "{anchor}")?;
		}
		Ok(())
	}
}

impl Native for ColorField {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.anchors.len() == other.anchors.len()).then(|| Self {
			anchors: self
				.anchors
				.iter()
				.zip(&other.anchors)
				.map(|(a, b)| Anchor {
					color:     lerp_color(a.color, b.color, t),
					position:  crate::lengths(&a.position, &b.position, t),
					radius:    lerp_length(&a.radius, &b.radius, t),
					amplitude: crate::lengths(&a.amplitude, &b.amplitude, t),
					frequency: a.frequency.lerp(b.frequency, t),
					phase:     a.phase.lerp(b.phase, t),
				})
				.collect(),
		})
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		for anchor in &mut self.anchors {
			anchor.position.iter_mut().for_each(|l| cx.length(l));
			cx.length(&mut anchor.radius);
			anchor.amplitude.iter_mut().for_each(|l| cx.length(l));
		}
	}
}

/// `color-field()`.
static ID: LazyLock<ImageFnId> =
	LazyLock::new(|| aiden_ui::register_image_fn("color-field", parse, to_gfx));

/// Registers `color-field()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Whether `image` is a `color-field()`.
pub(crate) fn is_field(image: &Image) -> bool {
	matches!(image, Image::Registered { id, .. } if *id == *ID)
}

/// Parses the anchors.
fn parse(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let anchors = input.parse_comma_separated(|i| {
		i.expect_function_matching("anchor")?;
		i.parse_nested_block(|i| {
			let color = css_grammar::color(i)?;
			i.expect_comma()?;
			let position = grammar::pair(i)?;
			i.expect_comma()?;
			let radius = grammar::positive_length(i, true)?;
			let (amplitude, frequency, phase) = if grammar::comma(i) {
				let amplitude = grammar::pair(i)?;
				i.expect_comma()?;
				let frequency = grammar::numbers(i)?;
				i.expect_comma()?;
				(amplitude, frequency, grammar::numbers(i)?)
			} else {
				([Length::ZERO, Length::ZERO], Vec2::ZERO, Vec2::ZERO)
			};
			Ok(Anchor { color, position, radius, amplitude, frequency, phase })
		})
	})?;
	if anchors.is_empty() {
		return invalid(aiden_i18n::tr!("css.field-anchor", function = "color-field"));
	}
	Ok(vec![Value::Native(NativeValue::new(ColorField { anchors }))])
}

/// The field over a `w` × `h` tile at `style`'s `-aiden-time`.
fn to_gfx(style: &ComputedStyle, args: &[Value], size: gfx::Size) -> Option<gfx::Paint> {
	let (w, h) = (size.w, size.h);
	let field = args.first()?.native::<ColorField>()?;
	let cx = style.length_context(w);
	let cy = style.length_context(h);
	let radius = style.length_context(w.min(h));
	Some(gpu::color_field(&gpu::ColorField {
		anchors: field
			.anchors
			.iter()
			.map(|a| gpu::ColorAnchor {
				position:  Vec2::new(a.position[0].resolve(&cx), a.position[1].resolve(&cy)),
				radius:    a.radius.resolve(&radius),
				color:     a.color,
				amplitude: Vec2::new(a.amplitude[0].resolve(&cx), a.amplitude[1].resolve(&cy)),
				frequency: a.frequency,
				phase:     a.phase,
			})
			.collect::<Vec<_>>()
			.into(),
		time:    props::seconds(style),
	}))
}
