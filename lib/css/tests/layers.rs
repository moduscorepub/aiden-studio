//! Cascade layers (`@layer`) and highlight pseudo-elements as the parser
//! records them.
#![allow(clippy::literal_string_with_formatting_args, reason = "test CSS contains braces")]

use aiden_css::{
	HighlightName, Layer, ParseError, PseudoElement, Stylesheet, parse_selectors, parse_stylesheet,
};

/// Parses `src`, failing on any error.
fn parse(src: &str) -> Stylesheet {
	let (sheet, errors) = parse_stylesheet(src, "t.css");
	assert!(errors.is_empty(), "{errors:?}");
	sheet
}

/// Parses `src`, returning only its errors.
fn errors(src: &str) -> Vec<ParseError> {
	parse_stylesheet(src, "t.css").1
}

/// A named layer row.
fn named(parent: Option<usize>, name: &str) -> Layer {
	Layer { parent, name: Some(name.into()) }
}

#[test]
fn layers_are_declared_in_first_appearance_order_with_dotted_sublayers() {
	let sheet = parse(
		"@layer base, theme;
		 @layer theme.dark { .a { color: red } }
		 @layer base { .b { color: blue } @layer reset { .c { color: green } } }
		 .d { color: black }
		 @layer { .e { color: white } }",
	);
	assert_eq!(sheet.layers.as_slice(), [
		named(None, "base"),
		named(None, "theme"),
		named(Some(1), "dark"),
		named(Some(0), "reset"),
		Layer { parent: None, name: None },
	]);
	let layers: Vec<Option<usize>> = sheet.rules.iter().map(|r| r.layer).collect();
	assert_eq!(layers, [Some(2), Some(0), Some(3), None, Some(4)]);
}

#[test]
fn layers_reach_into_media_and_nested_rules() {
	let sheet =
		parse("@layer ui { @media (max-width: 600px) { .a { color: red; .b { opacity: 0 } } } }");
	assert_eq!(sheet.layers.as_slice(), [named(None, "ui")]);
	assert!(
		sheet
			.rules
			.iter()
			.all(|r| r.layer == Some(0) && r.media.is_some()),
		"{:#?}",
		sheet.rules
	);
	assert_eq!(sheet.rules.len(), 2);
}

#[test]
fn malformed_layer_rules_are_rejected() {
	assert_eq!(errors("@layer a, b { .x { color: red } }").len(), 1, "a block names one layer");
	assert_eq!(errors("@layer;").len(), 1, "a statement names at least one layer");
	assert_eq!(errors("@layer a..b;").len(), 1);
	assert!(errors("@layer a.b, c;").is_empty());
}

#[test]
fn compiled_and_parsed_highlights_find_the_same_ranges() {
	use std::collections::{BTreeSet, HashSet};

	const NAME: HighlightName = HighlightName::from_static("attachment");
	let range = HighlightName::new("attachment");
	assert_eq!(NAME, range);
	assert_eq!(NAME.name(), range.name());
	assert!(HashSet::from([range]).contains(&NAME));
	assert!(BTreeSet::from([NAME]).contains(&range));
	assert_ne!(NAME, HighlightName::new("Attachment"));
}

#[test]
fn spelling_error_and_highlight_pseudo_elements_parse_and_print() {
	let [spelling] = parse_selectors("textarea::spelling-error")
		.expect("parses")
		.try_into()
		.unwrap();
	assert_eq!(spelling.pseudo_element, Some(PseudoElement::SpellingError));
	assert_eq!(spelling.to_string(), "textarea::spelling-error");
	let [highlight] = parse_selectors(".field::highlight(attachment)")
		.expect("parses")
		.try_into()
		.unwrap();
	let name = HighlightName::new("attachment");
	assert_eq!(highlight.pseudo_element, Some(PseudoElement::Highlight(name)));
	assert_eq!(&*name.name(), "attachment");
	assert_eq!(highlight.to_string(), ".field::highlight(attachment)");
	assert_ne!(HighlightName::new("Attachment"), name, "names are case-sensitive");
	assert!(parse_selectors("::highlight()").is_err());
	assert!(parse_selectors("::highlight(a b)").is_err());
}
