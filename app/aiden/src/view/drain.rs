//! CSS `filter: drain([<number>])`: content drained to grey, but for a
//! circle in its middle.
//!
//! The content keeps its shapes and only loses its colour, so it reads as
//! before. A circle around the middle shows it as it is: `<number>` (0–1,
//! default 0) is its radius over the half diagonal, so 1 reaches the corners
//! and the filter changes nothing. A hairline in the text color rings the
//! circle. `none` interpolates with a whole reveal, so an animated reveal
//! floods the colour back out from the middle.
//!
//! Aiden registers it at boot (the [`Drain`] plugin) over one filter pass
//! (`drain.wgsl`). A sleeping pane wears it ([`super::asleep`]).

use std::sync::{LazyLock, Once};

use smallvec::smallvec;
use aiden_ui::{
	ComputedStyle, FilterCx, Plugin,
	css::{PResult, Parser, Property, Value, grammar, invalid},
	gfx,
};

/// How strongly the reveal's ring wears the text color.
const RING: f32 = 0.35;

/// `drain()` as a [`Plugin`] of Aiden's (`#[app(plugins = [..])]`):
/// registers the filter function with the CSS engine, before the first
/// stylesheet parses.
pub struct Drain;

impl Plugin for Drain {
	fn register() {
		static ONCE: Once = Once::new();
		ONCE.call_once(|| {
			aiden_ui::register_filter_fn(aiden_ui::FilterFnDesc {
				name: "drain",
				parse,
				identity: Some(identity),
				to_gfx,
				active: Some(active),
				spatial: false,
				reach: None,
				escapes: false,
			});
		});
	}
}

static KIND: LazyLock<gfx::FilterKind> = LazyLock::new(|| {
	gfx::register_filter(gfx::FilterDesc {
		label:   "aiden-drain",
		wgsl:    include_str!("drain.wgsl").into(),
		margin:  |_| 0.0,
		passes:  1,
		spatial: None,
	})
});

/// Registers the filter pass ahead of the first frame (for Windows
/// Direct3D 11's device-opening warm-up).
#[cfg(windows)]
pub(crate) fn kind() -> gfx::FilterKind {
	*KIND
}

/// Parses the reveal, 0 when none is named.
fn parse(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let reveal = if input.is_exhausted() {
		0.0
	} else {
		grammar::number(input)?
	};
	if !(0.0..=1.0).contains(&reveal) {
		return invalid("drain reveal must be in [0, 1]");
	}
	Ok(vec![Value::Number(reveal)])
}

/// A whole reveal: what `none` and shorter filter lists ramp from.
#[expect(clippy::unnecessary_wraps, reason = "matches FilterFnDesc::identity")]
fn identity(_: &[Value]) -> Option<Vec<Value>> {
	Some(vec![Value::Number(1.0)])
}

/// The reveal `args` hold.
const fn reveal(args: &[Value]) -> f32 {
	match args {
		[Value::Number(reveal)] => reveal.clamp(0.0, 1.0),
		_ => 1.0,
	}
}

/// Whether any of the content drains: a whole reveal takes no layer.
fn active(_: &ComputedStyle, args: &[Value]) -> bool {
	reveal(args) < 1.0
}

/// The filter `drain()` draws for the element `cx` paints, its ring in the
/// element's text color.
fn to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let reveal = reveal(args);
	if reveal >= 1.0 {
		return;
	}
	let text = cx.style.color(Property::Color).clamp();
	let ring = text.with_alpha(text.0[3] * RING).premultiply().0;
	out.push(gfx::Filter::Custom {
		kind:   *KIND,
		params: smallvec![[reveal, 0.0, 0.0, 0.0], ring],
		aux:    None,
		shape:  None,
	});
}

#[cfg(test)]
mod tests {
	use aiden_ui::{
		Plugin as _,
		css::{FilterFn, Property, Value, interpolate, parse_value},
	};

	use super::Drain;

	/// The reveal the parsed `drain(…)` in `text` holds.
	fn parsed(text: &str) -> Option<f32> {
		Drain::register();
		let Ok(Value::Filters(list)) = parse_value(Property::Filter, text) else {
			return None;
		};
		match &list[..] {
			[FilterFn::Registered { args, .. }] => match &args[..] {
				[Value::Number(reveal)] => Some(*reveal),
				_ => None,
			},
			_ => None,
		}
	}

	#[test]
	fn the_reveal_defaults_to_none_and_stays_in_range() {
		assert_eq!(parsed("drain()"), Some(0.0));
		assert_eq!(parsed("drain(0.5)"), Some(0.5));
		assert_eq!(parsed("drain(-0.1)"), None, "before the middle");
		assert_eq!(parsed("drain(1.5)"), None, "past the corners");
	}

	#[test]
	fn none_floods_back_by_its_reveal() {
		Drain::register();
		let none = parse_value(Property::Filter, "none").unwrap();
		let drained = parse_value(Property::Filter, "drain(0.2)").unwrap();
		let Some(Value::Filters(mid)) = interpolate(&drained, &none, 0.5) else {
			panic!("drain and none interpolate");
		};
		let [FilterFn::Registered { args, .. }] = &mid[..] else {
			panic!("one drain halfway: {mid:?}");
		};
		assert!((super::reveal(&args[..]) - 0.6).abs() < 1e-6, "halfway to whole");
	}
}
