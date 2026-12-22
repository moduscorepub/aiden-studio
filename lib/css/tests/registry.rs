//! Registered properties: registration, parsing, metadata, interpolation,
//! serialization, the panics on duplicate registration, and registration
//! after parsing.
//!
//! The property table is process-wide and append-only, so each test
//! registers names of its own.

use std::panic::{AssertUnwindSafe, catch_unwind};

use aiden_color::Rgba;
use aiden_css::{
	DeclValue, Invalidation, Keyword, Length, PResult, Parser, Property, PropertyDesc, Syntax,
	Value, interpolate_property, parse_stylesheet, parse_value, register_property,
};

/// A desc with the common defaults.
const fn desc(name: &'static str, syntax: Syntax, initial: &'static str) -> PropertyDesc {
	PropertyDesc {
		name,
		syntax,
		initial,
		inherited: false,
		animatable: true,
		invalidation: Invalidation::Paint,
	}
}

/// Parses `wobble(<number>)`.
fn wobble(input: &mut Parser<'_>) -> PResult<Value> {
	input.expect_function_matching("wobble")?;
	let n = input.parse_nested_block(|i| -> PResult<f32> { Ok(i.expect_number()?) })?;
	Ok(Value::Number(n))
}

/// Interpolates wobbles along a square curve.
fn wobble_lerp(a: &Value, b: &Value, t: f32) -> Value {
	match (a, b) {
		(Value::Number(a), Value::Number(b)) => Value::Number(a + (b - a) * t * t),
		_ => b.clone(),
	}
}

/// The typed value of `property` in a one-rule sheet's declarations.
fn declared(css: &str, property: Property) -> Value {
	let (sheet, errors) = parse_stylesheet(css, "registry.css");
	assert!(errors.is_empty(), "{errors:?}");
	let rule = sheet.rules.first().expect("one rule");
	let d = rule
		.declarations
		.iter()
		.find(|d| d.property == property)
		.unwrap_or_else(|| panic!("{property:?} declared"));
	match &d.value {
		DeclValue::Value(v) => v.clone(),
		other => panic!("typed value expected, got {other:?}"),
	}
}

#[test]
fn registered_properties_parse_and_interpolate() {
	let level = register_property(desc("-test-level", Syntax::Number, "1"));
	let tint = register_property(PropertyDesc {
		inherited: true,
		..desc("-test-tint", Syntax::Color, "red")
	});
	let mode = register_property(PropertyDesc {
		animatable: false,
		invalidation: Invalidation::Layout,
		..desc("-test-mode", Syntax::Ident(&["off", "soft", "hard"]), "off")
	});
	let offset = register_property(desc("-test-offset", Syntax::Pair(&Syntax::Length), "0 0"));
	let turn = register_property(desc("-test-turn", Syntax::Angle, "0deg"));
	let delays = register_property(desc("-test-delays", Syntax::List(&Syntax::Time), "0s"));
	let wobbly = register_property(desc(
		"-test-wobble",
		Syntax::Native { parse: wobble, interpolate: Some(wobble_lerp) },
		"wobble(0)",
	));

	// Duplicate names, built-in or registered, panic.
	for name in ["-test-level", "width", "-webkit-transform"] {
		let duplicate = catch_unwind(AssertUnwindSafe(|| {
			register_property(desc(name, Syntax::Number, "0"));
		}));
		assert!(duplicate.is_err(), "`{name}` registers twice");
	}

	// Metadata.
	assert!(level.is_registered() && !Property::Width.is_registered());
	assert_eq!(level.name(), "-test-level");
	assert!(!level.inherited() && tint.inherited());
	assert!(level.animatable() && !mode.animatable());
	assert_eq!(mode.invalidation(), Invalidation::Layout);
	assert_eq!(level.initial(), Some(Value::Number(1.0)));
	assert_eq!(tint.initial(), Some(Value::Color(Rgba::new(1.0, 0.0, 0.0, 1.0))));
	assert_eq!(format!("{level:?}"), "Registered(\"-test-level\")");
	assert_eq!(format!("{:?}", Property::Width), "Width");

	// Registered names resolve.
	assert_eq!(declared(".a{-test-level:2.5}", level), Value::Number(2.5));
	assert_eq!(Property::from_name("-TEST-LEVEL"), Some(level));
	assert!(Property::all_longhands().contains(&wobbly));
	assert_eq!(declared(".a{-test-mode:soft}", mode), Value::Ident("soft"));
	assert_eq!(
		declared(".a{-test-offset:4px 1em}", offset),
		Value::LengthPair([Length::Px(4.0), Length::Em(1.0)])
	);
	assert_eq!(declared(".a{-test-turn:0.25turn}", turn), Value::Number(90.0));
	assert_eq!(declared(".a{-test-tint:currentcolor}", tint), Value::Keyword(Keyword::CurrentColor));
	assert_eq!(declared(".a{-test-wobble:wobble(3)}", wobbly), Value::Number(3.0));
	assert!(parse_value(mode, "medium").is_err(), "identifiers outside the list are invalid");
	assert!(parse_value(offset, "10% 0").is_err(), "`<length>` rejects percentages");
	assert!(parse_value(level, "inherit").is_ok(), "CSS-wide keywords apply");

	// Serialization round-trips.
	for (p, text) in
		[(level, "2.5"), (mode, "hard"), (offset, "4px 1em"), (turn, "45deg"), (delays, "1s, 0.5s")]
	{
		let v = parse_value(p, text).expect("parses");
		let css = v.css(p).to_string();
		assert_eq!(parse_value(p, &css), Ok(v), "{text}");
	}

	// Interpolation: by value kind, or the native syntax's own.
	assert_eq!(
		interpolate_property(level, &Value::Number(0.0), &Value::Number(4.0), 0.5),
		Some(Value::Number(2.0))
	);
	assert_eq!(
		interpolate_property(wobbly, &Value::Number(0.0), &Value::Number(4.0), 0.5),
		Some(Value::Number(1.0))
	);
}

#[test]
fn a_longhand_registered_after_a_parse_resolves_in_later_parses() {
	let css = ".a{-test-late:2}";
	let (sheet, errors) = parse_stylesheet(css, "before.css");
	assert!(!errors.is_empty(), "unknown before it registers");
	assert!(sheet.rules.iter().all(|rule| rule.declarations.is_empty()));
	assert_eq!(Property::from_name("-test-late"), None);

	let late = register_property(desc("-test-late", Syntax::Number, "0"));
	assert_eq!(Property::from_name("-test-late"), Some(late));
	assert!(Property::all_longhands().contains(&late));
	assert_eq!(declared(css, late), Value::Number(2.0));
}
