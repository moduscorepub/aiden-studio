//! CSS `filter: monochrome([<color>] [<knockout>] [<stroke>])`.
//!
//! It draws the content
//! in one ink, as a glyph of a monochrome font: each pixel's coverage is its
//! alpha less `knockout` (0–1, default 1) times its sRGB luminance, so dark
//! parts take the full ink, light parts lose that share of it and
//! antialiased edges keep their weight; a band `stroke` wide (default 0)
//! inside the silhouette's edge keeps the full ink, so a light shape still
//! reads as its outline.
//!
//! A color emoji reads like line art; dark text keeps
//! its exact coverage. The ink defaults to `currentColor`.
//!
//! Aiden registers it at boot (the [`Monochrome`] plugin) as a CSS filter
//! function over two registered filter kinds (`monochrome.wgsl`): one drawing
//! the ink, and one for a stroke with knockout. That kind's first pass takes
//! each row's least alpha within the stroke; the second draws the ink against
//! the column of those (the stroke's square window, separably). Deck faces use
//! it ([`super::deck`], `deck.css`).

use std::sync::{LazyLock, Once};

use smallvec::smallvec;
use aiden_ui::{
	FilterCx, Plugin,
	css::{Keyword, Length, PResult, Parser, Property, Value, grammar, invalid},
	gfx,
};

/// `monochrome()` as a [`Plugin`] of Aiden's (`#[app(plugins = [..])]`):
/// registers the filter function with the CSS engine, before the first
/// stylesheet parses.
pub struct Monochrome;

impl Plugin for Monochrome {
	fn register() {
		static ONCE: Once = Once::new();
		ONCE.call_once(|| {
			kinds();
			aiden_ui::register_filter_fn(aiden_ui::FilterFnDesc {
				name: "monochrome",
				parse,
				identity: None,
				to_gfx,
				active: None,
				spatial: false,
				reach: None,
				escapes: false,
			});
		});
	}
}

/// The filter kinds: one pass without a stroke, two with one.
pub fn kinds() -> [gfx::FilterKind; 2] {
	static KINDS: LazyLock<[gfx::FilterKind; 2]> = LazyLock::new(|| {
		let kind = |label, passes| {
			gfx::register_filter(gfx::FilterDesc {
				label,
				wgsl: include_str!("monochrome.wgsl").into(),
				margin: |_| 0.0,
				passes,
				spatial: None,
			})
		};
		[kind("aiden-monochrome", 1), kind("aiden-monochrome-stroke", 2)]
	});
	*KINDS
}

/// Parses `monochrome()`'s arguments into its ink (a color, or
/// `currentColor`), knockout and stroke, defaults filled in.
fn parse(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	// Absent, the ink is currentColor, as `currentColor` itself is.
	let ink = input
		.try_parse(grammar::color_or_current)
		.ok()
		.flatten()
		.map_or(Value::Keyword(Keyword::CurrentColor), Value::Color);
	let knockout = input
		.try_parse(|i| {
			let n = grammar::number(i)?;
			if n < 0.0 {
				return invalid("number must be nonnegative");
			}
			Ok(n)
		})
		.unwrap_or(1.0);
	if knockout > 1.0 {
		return invalid("monochrome knockout must be in [0, 1]");
	}
	let stroke = if input.is_exhausted() {
		Length::ZERO
	} else {
		grammar::nonnegative_length(input)?
	};
	Ok(vec![ink, Value::Number(knockout), Value::Length(stroke)])
}

/// The monochrome filter in `ink` losing `knockout` of it in light parts,
/// with a `stroke` (logical px) wide edge in full ink.
pub fn filter(ink: aiden_ui::color::Rgba, knockout: f32, stroke: f32) -> gfx::Filter {
	let [plain, stroked] = kinds();
	let ink = ink.clamp().premultiply().0;
	let knockout = knockout.clamp(0.0, 1.0);
	gfx::Filter::Custom {
		// With no knockout there is no missing coverage for a stroke to restore.
		kind:   if stroke > 0.0 && knockout != 0.0 {
			stroked
		} else {
			plain
		},
		params: smallvec![ink, [knockout, stroke, 0.0, 0.0]],
		aux:    None,
		shape:  None,
	}
}

/// The filter `monochrome()` draws for the element `cx` paints.
fn to_gfx(cx: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	let [ink, Value::Number(knockout), Value::Length(stroke)] = args else {
		return;
	};
	let ink = match ink {
		Value::Color(ink) => *ink,
		_ => cx.style.color(Property::Color),
	};
	let stroke = stroke.resolve(&cx.style.length_context(0.0)).max(0.0);
	out.push(filter(ink, *knockout, stroke));
}

#[cfg(test)]
mod tests {
	use aiden_ui::{
		color::Rgba,
		css::{CssList, FilterFn, Property, Value, parse_value},
	};

	use super::{Monochrome, Plugin};

	fn filters(css: &str) -> Result<CssList<FilterFn>, String> {
		Monochrome::register();
		match parse_value(Property::Filter, css) {
			Ok(Value::Filters(list)) => Ok(list),
			other => Err(format!("{other:?}")),
		}
	}

	#[test]
	fn grammar_fills_defaults_and_rejects_out_of_range() {
		for css in ["monochrome()", "monochrome(currentColor)", "monochrome(#3ecf8e .6 1px)"] {
			filters(css).unwrap_or_else(|e| panic!("{css}: {e}"));
		}
		// A knockout alone keeps the ink currentColor.
		let list = filters("monochrome(.5)").expect("parses");
		let [FilterFn::Registered { args, .. }] = &list[..] else {
			panic!("{list:?}")
		};
		assert_eq!(&args[..], [
			Value::Keyword(aiden_ui::css::Keyword::CurrentColor),
			Value::Number(0.5),
			Value::Length(aiden_ui::css::Length::ZERO),
		]);
		let list = filters("monochrome(red .25 2px)").expect("parses");
		let [FilterFn::Registered { args, .. }] = &list[..] else {
			panic!("{list:?}")
		};
		assert_eq!(args[0], Value::Color(Rgba::new(1.0, 0.0, 0.0, 1.0)));
		for css in [
			"monochrome(red -1)",
			"monochrome(red 1.5)",
			"monochrome(red 1 -1px)",
			"monochrome(red 1 1px 0)",
		] {
			assert!(filters(css).is_err(), "{css} parses");
		}
	}

	#[test]
	fn serializes_and_interpolates() {
		let a = Value::Filters(filters("monochrome(red 1 0px)").expect("parses"));
		let text = a.css(Property::Filter).to_string();
		assert!(text.starts_with("monochrome("), "{text}");
		assert_eq!(Value::Filters(filters(&text).expect("parses back")), a);
		let b = Value::Filters(filters("monochrome(blue 0 4px)").expect("parses"));
		let Some(Value::Filters(mid)) = aiden_ui::css::interpolate(&a, &b, 0.5) else {
			panic!("interpolates")
		};
		let [FilterFn::Registered { args, .. }] = &mid[..] else {
			panic!("{mid:?}")
		};
		assert_eq!(args[1], Value::Number(0.5));
		assert_eq!(args[2], Value::Length(aiden_ui::css::Length::Px(2.0)));
		let current = Value::Filters(filters("monochrome()").expect("parses"));
		assert_eq!(aiden_ui::css::interpolate(&a, &current, 0.5), None, "ink kinds differ");
	}
}
