//! CSS `filter: retro([<length>] [<integer>] [<number>])` and
//! `filter: crt([<number>] [<number>] [<number>])`: an 8-bit screen and the
//! CRT tube it shows on.
//!
//! `retro()` cuts the content into a grid of square pixels `<length>` wide
//! (default 2px; 0 keeps the device pixels), each taking the color at its
//! center. Every channel is quantized to `<integer>` levels (2–256, default 4)
//! through a 4×4 ordered dither over the grid. The last rows of each grid
//! pixel (a third of it, at least one) dim by `<number>` (0–1, default .3), as
//! a CRT's scanlines do. Without a grid, every other device row dims.
//!
//! `crt()` puts the content on a curved tube. Its curvature (0–1, default .5)
//! bulges the picture, rounds the screen's corners (black glass past them),
//! darkens the rim and lets the red and blue beams converge a little off
//! toward the edges; its mask (0–1, default .5) splits each device column
//! triad into red, green and blue as an aperture grille does; its glow (0–1,
//! default .4) bleeds light around bright parts.
//!
//! Aiden registers both at boot (the [`Retro`] plugin) as CSS filter functions
//! over one registered filter pass each (`retro.wgsl`, `crt.wgsl`), for
//! program stylesheets that want a retro look over their own drawing: an omp
//! recap's cards, a game. `filter: retro() crt()` runs them in that order.

use std::sync::{LazyLock, Once};

use smallvec::smallvec;
use aiden_ui::{
	FilterCx, Plugin,
	css::{Length, PResult, Parser, Value, grammar, invalid},
	gfx,
};

/// The grid pixel when `retro()` names none.
const PIXEL: Length = Length::Px(2.0);
/// Levels per channel when `retro()` names none.
const LEVELS: i32 = 4;
/// Scanline strength when `retro()` names none.
const SCANLINES: f32 = 0.3;
/// `crt()`'s curvature, mask and glow when it names none.
const TUBE: [f32; 3] = [0.5, 0.5, 0.4];

/// `retro()` and `crt()` as a [`Plugin`] of Aiden's (`#[app(plugins =
/// [..])]`): registers the filter functions with the CSS engine, before the
/// first stylesheet parses.
pub struct Retro;

impl Plugin for Retro {
	fn register() {
		static ONCE: Once = Once::new();
		ONCE.call_once(|| {
			for (name, parse, to_gfx) in
				[("retro", parse_retro as Parse, retro_to_gfx as ToGfx), ("crt", parse_crt, crt_to_gfx)]
			{
				aiden_ui::register_filter_fn(aiden_ui::FilterFnDesc {
					name,
					parse,
					identity: None,
					to_gfx,
					active: None,
					spatial: false,
					reach: None,
					escapes: false,
				});
			}
		});
	}
}

type Parse = fn(&mut Parser<'_>) -> PResult<Vec<Value>>;
type ToGfx = fn(&mut FilterCx<'_>, &[Value], &mut Vec<gfx::Filter>);

/// A filter pass of this module's, registered on first use.
fn kind(label: &'static str, wgsl: &'static str) -> gfx::FilterKind {
	gfx::register_filter(gfx::FilterDesc {
		label,
		wgsl: wgsl.into(),
		margin: |_| 0.0,
		passes: 1,
		spatial: None,
	})
}

static RETRO: LazyLock<gfx::FilterKind> =
	LazyLock::new(|| kind("aiden-retro", include_str!("retro.wgsl")));
static CRT: LazyLock<gfx::FilterKind> =
	LazyLock::new(|| kind("aiden-crt", include_str!("crt.wgsl")));

/// Registers both filter passes ahead of the first frame (for Windows
/// Direct3D 11's device-opening warm-up).
#[cfg(windows)]
pub(crate) fn kinds() -> [gfx::FilterKind; 2] {
	[*RETRO, *CRT]
}

/// The next argument, a number in [0, 1] (`what` names it in the error), or
/// `default` when no argument is left.
fn fraction(input: &mut Parser<'_>, default: f32, what: &'static str) -> PResult<f32> {
	if input.is_exhausted() {
		return Ok(default);
	}
	let n = grammar::number(input)?;
	if !(0.0..=1.0).contains(&n) {
		return invalid(what);
	}
	Ok(n)
}

/// Parses `retro()`'s arguments into its pixel size, levels and scanline
/// strength, defaults filled in. Each is optional only when none after it is
/// given.
fn parse_retro(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let pixel = input
		.try_parse(grammar::nonnegative_length)
		.unwrap_or(PIXEL);
	let levels = if input.is_exhausted() {
		LEVELS
	} else {
		grammar::integer(input)?
	};
	if !(2..=256).contains(&levels) {
		return invalid("retro levels must be in [2, 256]");
	}
	let scanlines = fraction(input, SCANLINES, "retro scanlines must be in [0, 1]")?;
	Ok(vec![Value::Length(pixel), Value::Number(levels as f32), Value::Number(scanlines)])
}

/// Parses `crt()`'s arguments into its curvature, mask and glow, defaults
/// filled in. Each is optional only when none after it is given.
fn parse_crt(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let [curvature, mask, glow] = TUBE;
	Ok(vec![
		Value::Number(fraction(input, curvature, "crt curvature must be in [0, 1]")?),
		Value::Number(fraction(input, mask, "crt mask must be in [0, 1]")?),
		Value::Number(fraction(input, glow, "crt glow must be in [0, 1]")?),
	])
}

/// The retro filter: a grid of `pixel` (logical px) square pixels, `levels`
/// per channel, scanlines dimming by `scanlines`.
pub fn retro(pixel: f32, levels: f32, scanlines: f32) -> gfx::Filter {
	custom(*RETRO, [pixel.max(0.0), levels.clamp(2.0, 256.0), scanlines.clamp(0.0, 1.0), 0.0])
}

/// The CRT filter: `curvature`, `mask` and `glow`, each 0–1.
pub fn crt(curvature: f32, mask: f32, glow: f32) -> gfx::Filter {
	custom(*CRT, [curvature.clamp(0.0, 1.0), mask.clamp(0.0, 1.0), glow.clamp(0.0, 1.0), 0.0])
}

fn custom(kind: gfx::FilterKind, params: [f32; 4]) -> gfx::Filter {
	gfx::Filter::Custom { kind, params: smallvec![params], aux: None, shape: None }
}

/// The filter `retro()` draws for the element `cx` paints.
fn retro_to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let [Value::Length(pixel), Value::Number(levels), Value::Number(scanlines)] = args else {
		return;
	};
	let pixel = pixel.resolve(&cx.style.length_context(0.0));
	out.push(retro(pixel, *levels, *scanlines));
}

/// The filter `crt()` draws.
fn crt_to_gfx(_: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	if let [Value::Number(curvature), Value::Number(mask), Value::Number(glow)] = args {
		out.push(crt(*curvature, *mask, *glow));
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::css::{CssList, FilterFn, Length, Property, Value, parse_value};

	use super::{Plugin, Retro};

	fn filters(css: &str) -> Result<CssList<FilterFn>, String> {
		Retro::register();
		match parse_value(Property::Filter, css) {
			Ok(Value::Filters(list)) => Ok(list),
			other => Err(format!("{other:?}")),
		}
	}

	fn args(css: &str) -> Vec<Value> {
		let list = filters(css).unwrap_or_else(|e| panic!("{css}: {e}"));
		let [FilterFn::Registered { args, .. }] = &list[..] else {
			panic!("{list:?}")
		};
		args.to_vec()
	}

	#[test]
	fn grammar_fills_trailing_defaults_and_rejects_out_of_range() {
		assert_eq!(args("retro()"), [
			Value::Length(Length::Px(2.0)),
			Value::Number(4.0),
			Value::Number(0.3)
		]);
		// Levels alone keep the default grid.
		assert_eq!(args("retro(8)"), [
			Value::Length(Length::Px(2.0)),
			Value::Number(8.0),
			Value::Number(0.3)
		]);
		assert_eq!(args("retro(0 2 0)"), [
			Value::Length(Length::ZERO),
			Value::Number(2.0),
			Value::Number(0.0)
		]);
		assert_eq!(args("crt()"), [Value::Number(0.5), Value::Number(0.5), Value::Number(0.4)]);
		assert_eq!(args("crt(1 0)"), [Value::Number(1.0), Value::Number(0.0), Value::Number(0.4)]);
		for css in [
			"retro(-1px)",
			"retro(2px 1)",
			"retro(2px 257)",
			"retro(2px 4.5)",
			"retro(2px 4 1.5)",
			"retro(2px 4 -0.1)",
			"retro(2px 4 .3 1)",
			"crt(1.5)",
			"crt(.5 -1)",
			"crt(.5 .5 .5 .5)",
			"crt(2px)",
		] {
			assert!(filters(css).is_err(), "{css} parses");
		}
	}

	#[test]
	fn serializes_and_interpolates() {
		let a = Value::Filters(filters("retro(2px 4 0) crt(0 0 0)").expect("parses"));
		let text = a.css(Property::Filter).to_string();
		assert!(text.starts_with("retro("), "{text}");
		assert_eq!(Value::Filters(filters(&text).expect("parses back")), a);
		let b = Value::Filters(filters("retro(6px 8 .5) crt(1 .5 .2)").expect("parses"));
		let Some(Value::Filters(mid)) = aiden_ui::css::interpolate(&a, &b, 0.5) else {
			panic!("interpolates")
		};
		let [FilterFn::Registered { args: retro, .. }, FilterFn::Registered { args: crt, .. }] =
			&mid[..]
		else {
			panic!("{mid:?}")
		};
		assert_eq!(&retro[..], [
			Value::Length(Length::Px(4.0)),
			Value::Number(6.0),
			Value::Number(0.25)
		]);
		assert_eq!(&crt[..], [Value::Number(0.5), Value::Number(0.25), Value::Number(0.1)]);
	}
}
