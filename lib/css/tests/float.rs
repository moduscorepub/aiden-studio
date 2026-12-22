//! `float` and `clear`: the keywords each takes, and what neither takes.

use aiden_css::{Keyword, Property, Value, parse_value};

#[test]
fn float_and_clear_take_their_keywords() {
	for (css, keyword) in
		[("none", Keyword::None), ("left", Keyword::Left), ("right", Keyword::Right)]
	{
		assert_eq!(parse_value(Property::Float, css).ok(), Some(Value::Keyword(keyword)), "{css}");
	}
	for (css, keyword) in [
		("none", Keyword::None),
		("left", Keyword::Left),
		("right", Keyword::Right),
		("both", Keyword::Both),
	] {
		assert_eq!(parse_value(Property::Clear, css).ok(), Some(Value::Keyword(keyword)), "{css}");
	}
	assert!(parse_value(Property::Float, "both").is_err(), "only `clear` takes both");
	assert!(parse_value(Property::Float, "inline-start").is_err(), "no logical values");
	assert!(parse_value(Property::Clear, "center").is_err());
	assert!(parse_value(Property::Float, "10px").is_err());
}

#[test]
fn float_and_clear_are_reset_layout_longhands() {
	for (property, name) in [(Property::Float, "float"), (Property::Clear, "clear")] {
		assert_eq!(property.name(), name);
		assert_eq!(Property::from_name(name), Some(property));
		assert!(!property.inherited(), "{name} is not inherited");
	}
}
