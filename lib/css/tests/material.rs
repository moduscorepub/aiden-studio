//! Material interpolation: `filter` and `backdrop-filter` lists pair up by
//! position, the shorter padded with the identity of the longer one's
//! functions, and background colors blend with their alpha, so glass can
//! arrive by ramping its material at `opacity: 1`.

use aiden_color::Rgba;
use aiden_css::{CssList, FilterFn, Length, Property, Value, interpolate_property, parse_value};

fn value(property: Property, css: &str) -> Value {
	parse_value(property, css).unwrap_or_else(|error| panic!("{css}: {error:?}"))
}

/// The backdrop filter list `from` → `to` at `t`.
fn backdrop(from: &str, to: &str, t: f32) -> Option<CssList<FilterFn>> {
	let (a, b) = (value(Property::BackdropFilter, from), value(Property::BackdropFilter, to));
	match interpolate_property(Property::BackdropFilter, &a, &b, t)? {
		Value::Filters(list) => Some(list),
		other => panic!("not a filter list: {other:?}"),
	}
}

fn close(a: f32, b: f32) -> bool {
	(a - b).abs() < 1e-4
}

#[test]
fn matching_lists_interpolate_pairwise() {
	let mid = backdrop(
		"blur(10px) saturate(100%) brightness(1)",
		"blur(30px) saturate(180%) brightness(.8)",
		0.5,
	)
	.expect("same kinds interpolate");
	let [FilterFn::Blur(blur), FilterFn::Saturate(saturate), FilterFn::Brightness(brightness)] =
		&mid[..]
	else {
		panic!("{mid:?}")
	};
	assert_eq!(*blur, Length::Px(20.0));
	assert!(close(*saturate, 1.4), "{saturate}");
	assert!(close(*brightness, 0.9), "{brightness}");
}

#[test]
fn none_ramps_from_the_identity_of_every_function() {
	let list = "blur(30px) saturate(160%) brightness(.85) contrast(1.2) grayscale(1) sepia(1) \
	            invert(1) opacity(.5) hue-rotate(90deg)";
	let mid = backdrop("none", list, 0.5).expect("none pads with identities");
	assert_eq!(mid.len(), 9);
	assert_eq!(mid[0], FilterFn::Blur(Length::Px(15.0)));
	let amounts: Vec<f32> = mid[1..]
		.iter()
		.map(|f| match f {
			FilterFn::Saturate(x)
			| FilterFn::Brightness(x)
			| FilterFn::Contrast(x)
			| FilterFn::Grayscale(x)
			| FilterFn::Sepia(x)
			| FilterFn::Invert(x)
			| FilterFn::Opacity(x)
			| FilterFn::HueRotate(x) => *x,
			other => panic!("{other:?}"),
		})
		.collect();
	for (got, want) in amounts
		.iter()
		.zip([1.3, 0.925, 1.1, 0.5, 0.5, 0.5, 0.75, 45.0])
	{
		assert!(close(*got, want), "{amounts:?}");
	}

	// And back out: the end that lacks them takes their identity.
	let out = backdrop(list, "none", 1.0).expect("ramps out");
	assert_eq!(out[0], FilterFn::Blur(Length::Px(0.0)));
	assert_eq!(out[1], FilterFn::Saturate(1.0));
}

#[test]
fn a_shorter_list_is_padded_with_identities() {
	// The glass arrival: `blur(0)` → the `--pop-filter` recipe.
	let mid = backdrop("blur(0)", "blur(30px) saturate(180%)", 0.25).expect("prefix matches");
	assert!(
		matches!(&mid[..], [FilterFn::Blur(Length::Px(b)), FilterFn::Saturate(s)]
			if close(*b, 7.5) && close(*s, 1.2)),
		"{mid:?}"
	);
	let mid = backdrop("blur(30px) saturate(180%)", "blur(10px)", 0.5).expect("prefix matches");
	assert!(
		matches!(&mid[..], [FilterFn::Blur(Length::Px(b)), FilterFn::Saturate(s)]
			if close(*b, 20.0) && close(*s, 1.4)),
		"{mid:?}"
	);
}

#[test]
fn lists_that_differ_in_kind_are_discrete() {
	assert_eq!(backdrop("saturate(2) blur(4px)", "blur(4px) saturate(2)", 0.5), None);
	assert_eq!(backdrop("blur(4px)", "url(#f) blur(4px)", 0.5), None);
	assert_eq!(backdrop("none", "url(#f)", 0.5), None);
}

#[test]
fn background_alpha_ramps_in_premultiplied_srgb() {
	let (a, b) = (
		value(Property::BackgroundColor, "transparent"),
		value(Property::BackgroundColor, "rgb(245 245 246 / 86%)"),
	);
	let Some(Value::Color(mid)) = interpolate_property(Property::BackgroundColor, &a, &b, 0.5)
	else {
		panic!("colors interpolate")
	};
	assert!(close(mid.a(), 0.43), "{mid:?}");
	// Premultiplied: transparent black does not darken the face on the way.
	assert!(close(mid.r(), 245.0 / 255.0) && close(mid.b(), 246.0 / 255.0), "{mid:?}");
}

#[test]
fn glass_parses_and_round_trips() {
	for css in [
		"glass()",
		"glass(clear)",
		"glass(0.3 40%, red)",
		"glass(frosted 50%, rgb(0 0 0 / 20%))",
		"blur(2px) glass(frosted)",
	] {
		let parsed = value(Property::BackdropFilter, css);
		let out = parsed.to_string();
		assert_eq!(value(Property::BackdropFilter, &out), parsed, "{css} -> {out}");
	}
	assert_eq!(
		value(Property::BackdropFilter, "glass()"),
		value(Property::BackdropFilter, "glass(regular 100%)"),
		"regular and fully formed are the defaults"
	);
	assert_eq!(value(Property::BackdropFilter, "glass()").to_string(), "glass(regular)");
	assert_eq!(
		value(Property::BackdropFilter, "glass(0 40%, red)").to_string(),
		"glass(clear 40%, #ff0000)"
	);
	let Value::Filters(list) = value(Property::BackdropFilter, "glass(0.3 40%, red)") else {
		panic!("a filter list")
	};
	let [FilterFn::Glass(glass)] = &list[..] else {
		panic!("{list:?}")
	};
	assert!(close(glass.frost, 0.3) && close(glass.formed, 0.4), "{glass:?}");
	assert_eq!(glass.tint, Some(Rgba::new(1.0, 0.0, 0.0, 1.0)));
	for css in ["glass(1.5)", "glass(-0.1)", "glass(milky)", "glass(regular 50%, red, blue)"] {
		assert!(parse_value(Property::BackdropFilter, css).is_err(), "accepted {css}");
	}
}

#[test]
fn glass_forms_from_none_and_blends_frost() {
	// `none` ramps the formation from 0%, keeping frost and tint.
	let mid = backdrop("none", "glass(0.3 50%, red)", 0.5).expect("ramps from none");
	let [FilterFn::Glass(glass)] = &mid[..] else {
		panic!("{mid:?}")
	};
	assert!(close(glass.formed, 0.25), "glass forms, not fades: {glass:?}");
	assert!(close(glass.frost, 0.3) && glass.tint.is_some(), "{glass:?}");
	let out = backdrop("glass()", "none", 1.0).expect("ramps out");
	assert!(matches!(&out[..], [FilterFn::Glass(g)] if g.formed == 0.0), "{out:?}");

	let mid = backdrop("glass(0.25 50%)", "glass(0.75)", 0.5).expect("glass interpolates");
	let [FilterFn::Glass(glass)] = &mid[..] else {
		panic!("{mid:?}")
	};
	assert!(close(glass.frost, 0.5) && close(glass.formed, 0.75) && glass.tint.is_none());
	assert_eq!(backdrop("glass(0.75)", "glass(0.75, red)", 0.5), None, "a tint against none");
}
