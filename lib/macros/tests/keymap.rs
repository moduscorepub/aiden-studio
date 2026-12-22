//! What `#[keymap]` makes of an enum: its actions in declaration order,
//! their default bindings, names and labels, nested enums under a prefix.

use aiden_macros::keymap;

#[keymap(
	/// How loud it is.
	volume: u8 = 1,
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inner {
	/// Refresh.
	#[key(text = "Refresh", keys = ["f5", "cmd+r"])]
	Refresh,
	/// Filter.
	#[key(text = "Filter", volume = 3)]
	Filter,
}

#[keymap(volume: u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outer {
	/// Save.
	#[key(text = "Save", keys = ["cmd+s"], volume = 2)]
	Save,
	/// Moves lines up (`false`) or down.
	#[key(of = false, id = "move_up", text = "Up", keys = ["alt+up", "cmd+s"], volume = 4)]
	#[key(of = true, id = "move_down", text = "Down", volume = 5)]
	MoveLines(bool),
	/// The inner actions.
	#[key(nested = "inner")]
	Inner(Inner),
	/// Named after the variant.
	#[key(text = "Read only", volume = 0)]
	ReadOnly,
}

#[test]
fn properties_take_each_actions_value_else_the_default_and_nested_ones_ask_their_enum() {
	assert_eq!(Outer::ALL.map(Outer::volume), [2, 4, 5, 1, 3, 0]);
	assert_eq!(Outer::MoveLines(true).english_label(), "Down");
}

#[test]
fn all_lists_actions_in_declaration_order_with_nested_ones_in_place() {
	assert_eq!(Outer::ALL, [
		Outer::Save,
		Outer::MoveLines(false),
		Outer::MoveLines(true),
		Outer::Inner(Inner::Refresh),
		Outer::Inner(Inner::Filter),
		Outer::ReadOnly,
	]);
}

#[test]
fn defaults_keep_each_actions_order_and_the_first_declared_ahead() {
	assert_eq!(Outer::DEFAULTS, &[
		("cmd+s", Outer::Save),
		("alt+up", Outer::MoveLines(false)),
		("cmd+s", Outer::MoveLines(false)),
		("f5", Outer::Inner(Inner::Refresh)),
		("cmd+r", Outer::Inner(Inner::Refresh)),
	]);
	assert_eq!(Outer::Inner(Inner::Refresh).keys(), ["f5", "cmd+r"]);
	assert!(Outer::ReadOnly.keys().is_empty());
}

#[test]
fn ids_name_payloads_and_nested_actions_and_parse_back() {
	for action in Outer::ALL {
		assert_eq!(Outer::from_id(&action.id()), Some(action), "{}", action.id());
	}
	assert_eq!(Outer::MoveLines(true).id(), "move_down");
	assert_eq!(Outer::Inner(Inner::Filter).id(), "inner.filter");
	assert_eq!(Outer::ReadOnly.id(), "read_only");
	assert_eq!(Outer::from_id("filter"), None);
	assert_eq!(Outer::from_id("inner.nope"), None);
	assert_eq!(Outer::Inner(Inner::Filter).label(), "Filter");
}
