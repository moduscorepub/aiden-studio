//! Registered filter and image functions and paint sources: parsing,
//! serialization, interpolation, the panics on duplicate and built-in
//! names, and registration after parsing.
//!
//! The function tables are process-wide and append-only, so each test
//! registers names of its own.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aiden_color::Rgba;
use aiden_css::{
	FilterFn, Image, Keyword, Length, PResult, Parser, Property, Value, grammar, interpolate,
	parse_value, register_filter_fn, register_image_fn, register_paint_name,
};

/// `test-glow([<color>] [<length>])`: always two values, defaulted.
#[allow(clippy::unnecessary_wraps, reason = "registered parsers share a fallible callback type")]
fn glow(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let color = input
		.try_parse(grammar::color_or_current)
		.map_or(Value::Keyword(Keyword::CurrentColor), |c| {
			c.map_or(Value::Keyword(Keyword::CurrentColor), Value::Color)
		});
	let radius = input.try_parse(grammar::length).unwrap_or(Length::ZERO);
	Ok(vec![color, Value::Length(radius)])
}

/// `test-glow`'s identity: the other side's color at radius zero.
#[allow(clippy::unnecessary_wraps, reason = "registered identities share a fallible callback type")]
fn glow_identity(other: &[Value]) -> Option<Vec<Value>> {
	Some(vec![other.first()?.clone(), Value::Length(Length::ZERO)])
}

/// `test-dots(<number>)`.
fn dots(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	Ok(vec![Value::Number(grammar::number(input)?)])
}

fn value(property: Property, css: &str) -> Value {
	parse_value(property, css).unwrap_or_else(|error| panic!("{css}: {error:?}"))
}

#[test]
fn registered_functions_parse_serialize_and_interpolate() {
	let glow_id = register_filter_fn("test-glow", glow, Some(glow_identity));
	let dots_id = register_image_fn("test-dots", dots);
	let rings = register_paint_name("test-rings");
	for (name, builtin) in [("test-glow", false), ("blur", true)] {
		let duplicate = catch_unwind(AssertUnwindSafe(|| {
			register_filter_fn(name, glow, None);
		}));
		assert!(duplicate.is_err(), "{name} (built in: {builtin}) registers twice");
	}

	let Value::Filters(filters) = value(Property::Filter, "blur(2px) test-glow(red 4px)") else {
		panic!("a filter list")
	};
	let FilterFn::Registered { id, args } = &filters[1] else {
		panic!("a registered filter: {filters:?}")
	};
	assert_eq!(*id, glow_id);
	assert_eq!(id.name(), "test-glow");
	assert_eq!(&args[..], [
		Value::Color(Rgba::new(1.0, 0.0, 0.0, 1.0)),
		Value::Length(Length::Px(4.0))
	]);
	let text = Value::Filters(filters.clone())
		.css(Property::Filter)
		.to_string();
	assert!(text.starts_with("blur(2px) test-glow(") && text.ends_with(" 4px)"), "{text}");
	assert_eq!(value(Property::Filter, &text), Value::Filters(filters));
	assert!(parse_value(Property::Filter, "test-glow(red 4px 1)").is_err(), "exhaustion checked");
	assert!(parse_value(Property::Filter, "test-unknown(1)").is_err());

	// Same function, same arity: each argument interpolates by kind.
	let a = value(Property::Filter, "test-glow(red 0px)");
	let b = value(Property::Filter, "test-glow(blue 10px)");
	let Some(Value::Filters(mid)) = interpolate(&a, &b, 0.5) else {
		panic!("interpolates")
	};
	let FilterFn::Registered { args, .. } = &mid[0] else {
		panic!()
	};
	assert_eq!(args[1], Value::Length(Length::Px(5.0)));
	assert!(matches!(args[0], Value::Color(c) if c.r() > 0.4 && c.b() > 0.4));
	// currentColor against a color does not interpolate: discrete.
	let current = value(Property::Filter, "test-glow(currentColor 10px)");
	assert_eq!(interpolate(&a, &current, 0.5), None);

	// Missing from one list: ramps from its identity, built-ins too.
	let none = value(Property::Filter, "none");
	let full = value(Property::Filter, "blur(4px) test-glow(red 10px)");
	let Some(Value::Filters(mid)) = interpolate(&none, &full, 0.5) else {
		panic!("none ramps to a registered function with an identity")
	};
	assert_eq!(mid[0], FilterFn::Blur(Length::Px(2.0)));
	let FilterFn::Registered { id, args } = &mid[1] else {
		panic!("{mid:?}")
	};
	assert_eq!(*id, glow_id);
	assert_eq!(&args[..], [
		Value::Color(Rgba::new(1.0, 0.0, 0.0, 1.0)),
		Value::Length(Length::Px(5.0))
	]);
	let Some(Value::Filters(back)) = interpolate(&full, &value(Property::Filter, "blur(0)"), 0.75)
	else {
		panic!("a shorter list ramps out to the identity")
	};
	assert_eq!(back[0], FilterFn::Blur(Length::Px(1.0)));
	assert!(
		matches!(&back[1], FilterFn::Registered { args, .. } if args[1] == Value::Length(Length::Px(2.5)))
	);

	let Value::Images(images) =
		value(Property::BackgroundImage, "test-dots(3), paint(test-rings, 2px, 0.5, red, \"x\")")
	else {
		panic!("images")
	};
	assert_eq!(images[0], Image::Registered { id: dots_id, args: [Value::Number(3.0)].into() });
	let Image::Paint { source, args } = &images[1] else {
		panic!("{images:?}")
	};
	assert_eq!(*source, rings);
	assert_eq!(source.name(), "test-rings");
	assert_eq!(&args[..], [
		Value::Length(Length::Px(2.0)),
		Value::Number(0.5),
		Value::Color(Rgba::new(1.0, 0.0, 0.0, 1.0)),
		Value::Str("x".into()),
	]);
	let images = Value::Images(images);
	let text = images.css(Property::BackgroundImage).to_string();
	assert_eq!(value(Property::BackgroundImage, &text), images, "{text}");
	assert!(parse_value(Property::BackgroundImage, "paint(test-none)").is_err());
	let a = value(Property::BackgroundImage, "paint(test-rings, 0px)");
	let b = value(Property::BackgroundImage, "paint(test-rings, 8px)");
	let Some(Value::Images(mid)) = interpolate(&a, &b, 0.25) else {
		panic!("interpolates")
	};
	assert_eq!(mid[0], Image::Paint {
		source: rings,
		args:   [Value::Length(Length::Px(2.0))].into(),
	});
}

#[test]
fn functions_registered_after_a_parse_resolve_in_later_parses() {
	assert!(parse_value(Property::Filter, "test-late-glow(red)").is_err(), "unknown yet");
	assert!(parse_value(Property::BackgroundImage, "test-late-dots(1)").is_err());
	assert!(parse_value(Property::BackgroundImage, "paint(test-late-rings)").is_err());

	let glow_id = register_filter_fn("test-late-glow", glow, None);
	// No identity: `none` against it switches discretely.
	let none = value(Property::Filter, "none");
	assert_eq!(interpolate(&none, &value(Property::Filter, "test-late-glow(red)"), 0.5), None);
	let dots_id = register_image_fn("test-late-dots", dots);
	let rings = register_paint_name("test-late-rings");
	let Value::Filters(filters) = value(Property::Filter, "test-late-glow(red)") else {
		panic!("a filter list")
	};
	assert!(matches!(&filters[0], FilterFn::Registered { id, .. } if *id == glow_id));
	let Value::Images(images) =
		value(Property::BackgroundImage, "test-late-dots(1), paint(test-late-rings)")
	else {
		panic!("images")
	};
	assert!(matches!(&images[0], Image::Registered { id, .. } if *id == dots_id));
	assert!(matches!(&images[1], Image::Paint { source, .. } if *source == rings));
}
