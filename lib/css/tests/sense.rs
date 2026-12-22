//! Backdrop sensing's grammar: `-aiden-backdrop-sense` and the
//! `:-aiden-backdrop-dark` / `-light` / `-busy` pseudo-classes.

use aiden_css::{DeclValue, Property, Value, parse_selectors, parse_stylesheet};

#[test]
fn sense_pseudo_classes_round_trip() {
	for src in [
		".pop:-aiden-backdrop-busy",
		".bar:-aiden-backdrop-dark > .ink",
		".bar:-aiden-backdrop-light .ink",
		":is(.pop, .card):not(:-aiden-backdrop-dark):-aiden-backdrop-busy",
		":is(.pop, .card):-aiden-backdrop-light:-aiden-backdrop-busy",
	] {
		let selectors = parse_selectors(src).unwrap();
		assert_eq!(selectors[0].to_string(), src);
	}
	let upper = parse_selectors(".pop:-AIDEN-Backdrop-Busy").unwrap();
	assert_eq!(upper[0].to_string(), ".pop:-aiden-backdrop-busy");
	assert!(parse_selectors(".pop:-aiden-backdrop-loud").is_err());
}

#[test]
fn sense_takes_none_or_auto() {
	let (sheet, errors) = parse_stylesheet(".a { -aiden-backdrop-sense: auto }", "t.css");
	assert!(errors.is_empty(), "{errors:?}");
	let d = &sheet.rules[0].declarations[0];
	assert_eq!(d.property, Property::AidenBackdropSense);
	assert!(matches!(&d.value, DeclValue::Value(v @ Value::Keyword(_)) if v.to_string() == "auto"));
	let (_, errors) = parse_stylesheet(".a { -aiden-backdrop-sense: on }", "t.css");
	assert!(!errors.is_empty());
}
