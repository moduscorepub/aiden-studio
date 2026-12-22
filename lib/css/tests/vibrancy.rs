//! Vibrant ink's grammar: `-aiden-vibrancy`.

use aiden_css::{DeclValue, Property, Value, parse_stylesheet};

#[test]
fn vibrancy_takes_none_or_a_level() {
	for level in ["none", "primary", "secondary", "tertiary"] {
		let css = format!(".a {{ -aiden-vibrancy: {level} }}");
		let (sheet, errors) = parse_stylesheet(&css, "t.css");
		assert!(errors.is_empty(), "{level}: {errors:?}");
		let d = &sheet.rules[0].declarations[0];
		assert_eq!(d.property, Property::AidenVibrancy);
		assert!(
			matches!(&d.value, DeclValue::Value(v @ Value::Keyword(_)) if v.to_string() == level),
			"{level}: {:?}",
			d.value
		);
	}
	let (sheet, errors) = parse_stylesheet(".a { -aiden-vibrancy: PRIMARY }", "t.css");
	assert!(errors.is_empty(), "{errors:?}");
	assert_eq!(sheet.rules[0].declarations[0].value.to_string(), "primary");
	for bad in ["auto", "primary secondary", "1"] {
		let (_, errors) = parse_stylesheet(&format!(".a {{ -aiden-vibrancy: {bad} }}"), "t.css");
		assert!(!errors.is_empty(), "{bad} parses");
	}
}

#[test]
fn vibrancy_is_inherited_and_starts_none() {
	assert!(Property::AidenVibrancy.inherited());
	let initial = Property::AidenVibrancy.initial().map(|v| v.to_string());
	assert_eq!(initial.as_deref(), Some("none"));
}
