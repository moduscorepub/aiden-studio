//! What `#[settings]` makes of a struct: its `Default`, and the docs and
//! sides its `Schema` answers by path.
#![feature(default_field_values)]

use aiden_settings::{Schema, Side, settings};

#[settings]
#[derive(Debug, PartialEq)]
struct Mixed {
	/// The host's.
	#[side(host)]
	host:   bool = true,
	/// The window's.
	viewer: u8,
}

#[settings]
#[derive(Debug, PartialEq)]
struct Shared {
	/// Each machine's.
	#[side(host | viewer)]
	both: String = "ab".repeat(2),
}

#[settings]
#[derive(Debug, PartialEq)]
struct Outer {
	/// The size.
	///
	/// In px.
	size:   u16 = 14,
	/// A section whose settings differ.
	#[section]
	mixed:  Mixed,
	/// A section whose settings agree.
	#[section]
	shared: Shared,
	/// Compiled out, with all it generates.
	#[cfg(any())]
	gone:   Missing = Missing::new(),
}

#[test]
fn defaults_take_each_fields_expression_or_its_types_default() {
	assert_eq!(Outer::default(), Outer {
		size:   14,
		mixed:  Mixed { host: true, viewer: 0 },
		shared: Shared { both: String::from("abab") },
	});
}

#[test]
fn docs_answer_fields_and_keys_inside_sections() {
	assert_eq!(Outer::doc(&["size"]), Some("The size.\n\nIn px."));
	assert_eq!(Outer::doc(&["mixed"]), Some("A section whose settings differ."));
	assert_eq!(Outer::doc(&["mixed", "host"]), Some("The host's."));
	assert_eq!(Outer::doc(&["mixed", "nope"]), None);
	assert_eq!(Outer::doc(&["gone"]), None);
}

#[test]
fn sides_descend_into_sections_and_sections_answer_a_shared_side() {
	assert_eq!(Outer::side(&["mixed", "host"]), Some(Side::HOST));
	assert_eq!(Outer::side(&["mixed", "viewer"]), Some(Side::VIEWER));
	assert_eq!(Outer::side(&["mixed"]), None, "its settings differ");
	assert_eq!(Outer::side(&["shared"]), Some(Side::BOTH));
	assert_eq!(Outer::side(&["size", "key", "inside"]), Some(Side::VIEWER));
	assert_eq!(Outer::side(&["shared", "nope"]), None);
	assert_eq!(Outer::side(&["gone"]), None);
	assert_eq!(Outer::side(&[]), None);
}
