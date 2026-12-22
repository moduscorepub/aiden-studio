//! Attribute selector value matching.

use aiden_css::{AttrOp, AttrSelector};

/// `[a<op>value]`, with the `i` flag when `insensitive`.
fn attr(op: AttrOp, value: &str, insensitive: bool) -> AttrSelector {
	AttrSelector { name: "a".into(), op, value: value.into(), case_insensitive: insensitive }
}

#[test]
fn operators_match_at_their_boundaries() {
	let cases: &[(AttrOp, &str, &str, bool)] = &[
		(AttrOp::Exists, "", "", true),
		(AttrOp::Equals, "on", "on", true),
		(AttrOp::Equals, "on", "one", false),
		(AttrOp::Includes, "b", "a  b\tc", true),
		(AttrOp::Includes, "b", "ab bc", false),
		(AttrOp::Includes, "", "a  b", false),
		(AttrOp::Includes, "a b", "a b", false),
		(AttrOp::DashMatch, "en", "en", true),
		(AttrOp::DashMatch, "en", "en-US", true),
		(AttrOp::DashMatch, "en", "eng", false),
		(AttrOp::DashMatch, "en", "e", false),
		(AttrOp::Prefix, "ab", "abc", true),
		(AttrOp::Prefix, "ab", "a", false),
		(AttrOp::Prefix, "", "abc", false),
		(AttrOp::Suffix, "bc", "abc", true),
		(AttrOp::Suffix, "bc", "c", false),
		(AttrOp::Suffix, "", "abc", false),
		(AttrOp::Substring, "b", "abc", true),
		(AttrOp::Substring, "bd", "abc", false),
		(AttrOp::Substring, "", "abc", false),
	];
	for &(op, value, actual, expected) in cases {
		assert_eq!(
			attr(op, value, false).matches(Some(actual)),
			expected,
			"{op:?} {value:?} {actual:?}"
		);
	}
	assert!(!attr(AttrOp::Exists, "", false).matches(None), "absent attributes never match");
}

#[test]
fn case_flag_folds_ascii_only() {
	assert!(attr(AttrOp::Equals, "Dark", true).matches(Some("dARK")));
	assert!(!attr(AttrOp::Equals, "Dark", false).matches(Some("dark")));
	assert!(attr(AttrOp::DashMatch, "EN", true).matches(Some("en-gb")));
	assert!(attr(AttrOp::Includes, "B", true).matches(Some("a b")));
	assert!(attr(AttrOp::Suffix, "ÉX", true).matches(Some("aÉx")));
	assert!(!attr(AttrOp::Equals, "É", true).matches(Some("é")), "non-ASCII stays exact");
	assert!(attr(AttrOp::Substring, "Xy", true).matches(Some("axYz")));
}
