//! `perimeter-gradient(<radius>, <phase-turns>, <color-stop>, …)`: color
//! stops measured clockwise around the image tile's rounded rectangle, as an
//! `<image>`.
//!
//! Stop positions are lengths along the perimeter or percentages
//! of it; the phase rotates the stops in turns.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_ui::{
	ComputedStyle, ImageFnId,
	css::{
		Absolutize, ColorStop, Length, Native, NativeValue, PResult, Parser, Value,
		grammar as css_grammar, invalid, lerp_color, lerp_length,
	},
	gfx,
};

use crate::{gpu, grammar};

/// `perimeter-gradient()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct PerimeterGradient {
	/// Uniform corner radius.
	pub radius: Length,
	/// Rotation in turns.
	pub phase:  f32,
	/// Ordered CSS stops.
	pub stops:  Vec<ColorStop>,
}

/// `radius, phase, stops…` (what `perimeter-gradient(…)` holds).
impl Display for PerimeterGradient {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(f, "{}, {}", self.radius, self.phase)?;
		for stop in &self.stops {
			write!(f, ", {stop}")?;
		}
		Ok(())
	}
}

impl Native for PerimeterGradient {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self {
			radius: lerp_length(&self.radius, &other.radius, t),
			phase:  crate::lerp(self.phase, other.phase, t),
			stops:  stops(&self.stops, &other.stops, t)?,
		})
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		cx.length(&mut self.radius);
		self
			.stops
			.iter_mut()
			.filter_map(|s| s.position.as_mut())
			.for_each(|l| cx.length(l));
	}
}

/// Stops interpolated pairwise; `None` when their counts or the presence of
/// their positions differ.
fn stops(a: &[ColorStop], b: &[ColorStop], t: f32) -> Option<Vec<ColorStop>> {
	if a.len() != b.len() {
		return None;
	}
	a.iter()
		.zip(b)
		.map(|(a, b)| {
			Some(ColorStop {
				color:    lerp_color(a.color, b.color, t),
				position: match (&a.position, &b.position) {
					(Some(a), Some(b)) => Some(lerp_length(a, b, t)),
					(None, None) => None,
					_ => return None,
				},
			})
		})
		.collect()
}

/// `perimeter-gradient()`.
static ID: LazyLock<ImageFnId> =
	LazyLock::new(|| aiden_ui::register_image_fn("perimeter-gradient", parse, to_gfx));

/// Registers `perimeter-gradient()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the radius, phase and stops.
fn parse(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let radius = grammar::positive_length(input, false)?;
	input.expect_comma()?;
	let phase = css_grammar::number(input)?;
	input.expect_comma()?;
	let stops = css_grammar::color_stops(input)?;
	if stops
		.iter()
		.filter_map(|stop| stop.position.as_ref())
		.any(|p| !grammar::finite_length(p))
	{
		return invalid(aiden_i18n::tr!("css.perimeter-positions"));
	}
	Ok(vec![Value::Native(NativeValue::new(PerimeterGradient { radius, phase, stops }))])
}

/// The gradient around a `w` × `h` tile.
fn to_gfx(style: &ComputedStyle, args: &[Value], size: gfx::Size) -> Option<gfx::Paint> {
	let (w, h) = (size.w, size.h);
	let perimeter = args.first()?.native::<PerimeterGradient>()?;
	let rect = gfx::Rect::new(0.0, 0.0, w, h);
	let r = perimeter
		.radius
		.resolve(&style.length_context(w.min(h)))
		.max(0.0)
		.min(w.min(h) * 0.5);
	let len = 2.0 * (w + h - 4.0 * r) + std::f32::consts::TAU * r;
	let mut stops = Vec::with_capacity(perimeter.stops.len());
	aiden_ui::paint::gradient_stops(&perimeter.stops, len, style, &mut stops);
	Some(gpu::perimeter(&gpu::Perimeter {
		rect,
		radii: gfx::Radii::all(r),
		stops,
		phase: perimeter.phase,
	}))
}
