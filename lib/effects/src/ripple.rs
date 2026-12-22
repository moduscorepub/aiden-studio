//! `ripple(x y, <amplitude>, <frequency>, <decay>, <speed>)` (`filter`,
//! `backdrop-filter`): a wave from a point of the border box.
//!
//! The wave displaces content radially, its front moving out at `speed` (CSS
//! px/second) and oscillating at `frequency` (radians/second), decaying by
//! `decay` per second. It is driven by `-aiden-time` alone and still under
//! reduced motion.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_math::Vec2;
use aiden_ui::{
	ComputedStyle, FilterCx, FilterFnDesc, FilterFnId,
	css::{Absolutize, Length, Native, NativeValue, PResult, Parser, Value, lerp_length},
	gfx,
};

use crate::{gpu, grammar, props};

/// `ripple()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Ripple {
	/// Wave origin in the reference box.
	pub center:    [Length; 2],
	/// Signed displacement amplitude.
	pub amplitude: Length,
	/// Angular oscillation frequency.
	pub frequency: f32,
	/// Temporal exponential decay.
	pub decay:     f32,
	/// Wavefront speed in CSS pixels/second.
	pub speed:     f32,
}

/// `x y, amplitude, frequency, decay, speed`.
impl Display for Ripple {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y] = &self.center;
		write!(f, "{x} {y}, {}, {}, {}, {}", self.amplitude, self.frequency, self.decay, self.speed)
	}
}

impl Native for Ripple {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self {
			center:    crate::lengths(&self.center, &other.center, t),
			amplitude: lerp_length(&self.amplitude, &other.amplitude, t),
			frequency: crate::lerp(self.frequency, other.frequency, t),
			decay:     crate::lerp(self.decay, other.decay, t),
			speed:     crate::lerp(self.speed, other.speed, t),
		})
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		self.center.iter_mut().for_each(|l| cx.length(l));
		cx.length(&mut self.amplitude);
		self.speed *= cx.zoom();
	}
}

/// `ripple()`.
static ID: LazyLock<FilterFnId> = LazyLock::new(|| {
	aiden_ui::register_filter_fn(FilterFnDesc {
		name: "ripple",
		parse,
		identity: Some(identity),
		to_gfx,
		active: Some(active),
		spatial: true,
		reach: Some(reach),
		escapes: false,
	})
});

/// Registers `ripple()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the center, amplitude, frequency, decay and speed.
fn parse(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let center = grammar::pair(i)?;
	i.expect_comma()?;
	let amplitude = grammar::length(i)?;
	i.expect_comma()?;
	let frequency = grammar::nonnegative(i)?;
	i.expect_comma()?;
	let decay = grammar::nonnegative(i)?;
	i.expect_comma()?;
	let speed = grammar::nonnegative(i)?;
	Ok(vec![Value::Native(NativeValue::new(Ripple { center, amplitude, frequency, decay, speed }))])
}

/// The other side's ripple at zero amplitude.
fn identity(other: &[Value]) -> Option<Vec<Value>> {
	let ripple = ripple(other)?;
	Some(vec![Value::Native(NativeValue::new(Ripple { amplitude: Length::ZERO, ..ripple.clone() }))])
}

/// The ripple `args` hold.
fn ripple(args: &[Value]) -> Option<&Ripple> {
	args.first()?.native()
}

/// Whether a wave is under way: a nonzero amplitude moving at `style`'s
/// positive clock.
fn active(style: &ComputedStyle, args: &[Value]) -> bool {
	ripple(args).is_some_and(|r| {
		!r.amplitude.is_zero() && r.frequency > 0.0 && r.speed > 0.0 && props::seconds(style) > 0.0
	})
}

/// `bounds` grown by the amplitude while the wave runs.
fn reach(style: &ComputedStyle, args: &[Value], size: gfx::Size, bounds: gfx::Rect) -> gfx::Rect {
	let (w, h) = (size.w, size.h);
	let Some(r) = ripple(args) else {
		return bounds;
	};
	if !(props::seconds(style) > 0.0 && r.frequency > 0.0 && r.speed > 0.0) {
		return bounds;
	}
	let margin = r.amplitude.resolve(&style.length_context(w.min(h))).abs();
	if margin > 0.0 {
		bounds.outset(margin)
	} else {
		bounds
	}
}

/// The wave at `-aiden-time`, none under reduced motion.
fn to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let Some(r) = ripple(args) else {
		return;
	};
	let style = cx.style;
	let (w, h) = (cx.size.w, cx.size.h);
	let time = props::seconds(style);
	let amplitude = r.amplitude.resolve(&style.length_context(w.min(h)));
	if time > 0.0 && amplitude != 0.0 && r.speed > 0.0 && r.frequency > 0.0 && !cx.reduced_motion() {
		out.push(gpu::ripple(gpu::Ripple {
			center: Vec2::new(
				r.center[0].resolve(&style.length_context(w)),
				r.center[1].resolve(&style.length_context(h)),
			),
			time,
			amplitude,
			frequency: r.frequency,
			decay: r.decay,
			speed: r.speed,
		}));
	}
}
