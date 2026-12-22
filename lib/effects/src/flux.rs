//! `flux(<heat>, <color>, <color>)`: a gradient from the first color to the
//! second with energy flowing through it, as an `<image>`; the picker's
//! thinking slider fills with it.
//!
//! `heat` (0–1) sets how much moves: at 0 the plain gradient, still; then
//! noise drifting toward the second color, brighter and faster as it rises,
//! filaments along its ridges from the middle up, and near 1 flames and
//! twinkling sparks between the two colors. A bright front marks the tile's
//! right edge. It moves with `-aiden-time` and repeats every 60 seconds, so
//! a 60s linear loop of that clock never jumps. Heats interpolate; colors
//! interpolate in sRGB.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_color::Rgba;
use aiden_math::Size;
use aiden_ui::{
	ComputedStyle, ImageFnId,
	css::{
		Absolutize, CssColor, Native, NativeValue, PResult, Parser, Value, grammar as css_grammar,
		invalid, lerp_color,
	},
	gfx,
};

use crate::{gpu, props};

/// `flux()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Flux {
	/// How much moves, 0–1.
	pub heat: f32,
	/// The gradient's start (straight sRGB).
	pub from: Rgba,
	/// Its end, where the flow heads.
	pub to:   Rgba,
}

/// `heat, from, to` (what `flux(…)` holds).
impl Display for Flux {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(f, "{}, {}, {}", self.heat, CssColor(self.from), CssColor(self.to))
	}
}

impl Native for Flux {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self {
			heat: crate::lerp(self.heat, other.heat, t),
			from: lerp_color(self.from, other.from, t),
			to:   lerp_color(self.to, other.to, t),
		})
	}

	fn absolutize(&mut self, _cx: &mut dyn Absolutize) {}
}

/// `flux()`.
static ID: LazyLock<ImageFnId> =
	LazyLock::new(|| aiden_ui::register_image_fn("flux", parse, to_gfx));

/// Registers `flux()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the heat and the two colors.
fn parse(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let heat = css_grammar::number(input)?;
	if !(0.0..=1.0).contains(&heat) {
		return invalid(aiden_i18n::tr!("css.flux-heat", function = "flux"));
	}
	input.expect_comma()?;
	let from = css_grammar::color(input)?;
	input.expect_comma()?;
	let to = css_grammar::color(input)?;
	Ok(vec![Value::Native(NativeValue::new(Flux { heat, from, to }))])
}

/// The flux over a `w` × `h` tile at `style`'s `-aiden-time`.
fn to_gfx(style: &ComputedStyle, args: &[Value], size: gfx::Size) -> Option<gfx::Paint> {
	let (w, h) = (size.w, size.h);
	let flux = args.first()?.native::<Flux>()?;
	Some(gpu::flux(&gpu::FluxPaint {
		size: Size::new(w, h),
		heat: flux.heat,
		from: flux.from,
		to:   flux.to,
		time: props::seconds(style),
	}))
}
