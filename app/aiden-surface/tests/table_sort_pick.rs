//! A `table`'s sortable heads and picked rows (`multi`): the events they
//! send, the header's tri-state box, the selection bar, and the program's
//! props winning over local picks and sorts only when they change.

use serde_json::{Value, json};
use aiden_math::Vec2;
use aiden_ui::{Modifiers, NodeId};
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A table of four services, `b` disabled; `name` and `age` sort. `extra`
/// props are merged in.
fn services(extra: &Value) -> Value {
	let mut p = json!({
		"cols": [
			{"id": "name", "head": "Service", "grow": 1, "sortable": true},
			{"id": "status", "head": "Status"},
			{"id": "age", "head": "Updated", "align": "end", "sortable": true},
		],
		"rows": [
			{"id": "a", "cells": {"name": "api", "status": "up", "age": "2m"}},
			{"id": "b", "cells": {"name": "billing", "status": "down", "age": "14m"}, "disabled": true},
			{"id": "c", "cells": {"name": "web", "status": "up", "age": "1h"}},
			{"id": "d", "cells": {"name": "worker", "status": "paused", "age": "3h"}},
		],
	});
	if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
		p.extend(extra.clone());
	}
	p
}

/// A pane showing table `t` with `props` in surface `s1`.
fn shown(props: Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "t", "k": "table", "p": props},
	]}]]));
	pane.sync();
	pane
}

/// Gives table `t` new props and syncs.
fn set(pane: &mut Pane, props: Value) {
	pane.frame(json!([["set", "t", props]]));
	pane.sync();
}

/// The events sent since the last call.
fn events(pane: &mut Pane) -> Vec<Value> {
	pane
		.view
		.take()
		.into_iter()
		.filter_map(|out| match out {
			Output::Event(ev) => Some(ev),
			_ => None,
		})
		.collect()
}

/// The attached element matching `selector`.
fn one(pane: &Pane, selector: &str) -> NodeId {
	let ui = &pane.app.ui;
	ui.query_all(selector)
		.expect("selector")
		.into_iter()
		.find(|&n| ui.is_attached(n))
		.unwrap_or_else(|| panic!("no {selector}"))
}

/// Row `id`.
fn row(pane: &Pane, id: &str) -> NodeId {
	one(pane, &format!(".sf-tbl-row[data-key=\"{id}\"]"))
}

/// Row `id`'s first data cell (after any checkbox).
fn cell(pane: &Pane, id: &str) -> NodeId {
	let ui = &pane.app.ui;
	ui.children(row(pane, id))
		.iter()
		.copied()
		.find(|&c| !ui.has_class(c, "c-check"))
		.expect("a data cell")
}

/// Column `col`'s head.
fn head(pane: &Pane, col: &str) -> NodeId {
	one(pane, &format!(".sf-tbl-h[data-col=\"{col}\"]"))
}

/// Attribute `name` of `el`.
fn attr(pane: &Pane, el: NodeId, name: &str) -> Option<String> {
	pane
		.app
		.ui
		.attr(el, name)
		.and_then(|v| v.text())
		.map(|v| v.into_owned())
}

/// `aria-checked` of the checkbox in `el`.
fn checked(pane: &Pane, el: NodeId) -> String {
	let ui = &pane.app.ui;
	let b = ui
		.query_all(".cbx")
		.expect("selector")
		.into_iter()
		.find(|&n| ui.inclusive_ancestors(n).any(|a| a == el))
		.expect("a checkbox");
	attr(pane, b, "aria-checked").unwrap_or_default()
}

/// Which of rows a–d are drawn picked.
fn picked(pane: &Pane) -> Vec<&'static str> {
	["a", "b", "c", "d"]
		.into_iter()
		.filter(|id| pane.app.ui.has_class(row(pane, id), "picked"))
		.collect()
}

/// The single event sent since the last call, as `(ev, act, value)`.
fn only(pane: &mut Pane) -> (Value, Value, Value) {
	let events = events(pane);
	assert_eq!(events.len(), 1, "{events:?}");
	let ev = &events[0];
	assert_eq!(ev["id"], "t", "{ev:?}");
	(ev["ev"].clone(), ev["act"].clone(), ev["value"].clone())
}

#[test]
fn sortable_heads_sort_both_ways_and_leave_the_rows_to_the_program() {
	let mut pane = shown(services(&json!({"sort": {"col": "name", "dir": "asc"}})));
	let name = head(&pane, "name");
	assert!(pane.app.ui.has_class(name, "sorted") && pane.app.ui.has_class(name, "asc"));
	assert_eq!(attr(&pane, name, "aria-sort").as_deref(), Some("ascending"));
	assert_eq!(attr(&pane, head(&pane, "age"), "aria-sort").as_deref(), Some("none"));
	assert_eq!(attr(&pane, head(&pane, "status"), "aria-sort"), None, "not sortable");

	// The sorted column's head turns it the other way, at once.
	pane.click(name);
	assert_eq!(
		only(&mut pane),
		(json!("action"), json!("sort"), json!({"col": "name", "dir": "desc"}))
	);
	assert!(!pane.app.ui.has_class(name, "asc"), "the arrow turned down");
	assert_eq!(attr(&pane, name, "aria-sort").as_deref(), Some("descending"));
	pane.click(name);
	assert_eq!(only(&mut pane).2, json!({"col": "name", "dir": "asc"}));

	// Another sortable column sorts ascending first; a plain head sends nothing.
	let age = head(&pane, "age");
	pane.click(age);
	assert_eq!(only(&mut pane).2, json!({"col": "age", "dir": "asc"}));
	assert!(pane.app.ui.has_class(age, "sorted") && !pane.app.ui.has_class(name, "sorted"));
	pane.click(head(&pane, "status"));
	assert!(events(&mut pane).is_empty());

	// Aiden never reorders: the rows stay in the program's order.
	pane.sync();
	let keys: Vec<String> = ["a", "b", "c", "d"]
		.iter()
		.map(|id| attr(&pane, row(&pane, id), "aria-rowindex").unwrap_or_default())
		.collect();
	assert_eq!(keys, ["2", "3", "4", "5"]);
}

#[test]
fn a_changed_sort_prop_wins_over_the_local_sort() {
	let mut pane = shown(services(&json!({"sort": {"col": "name", "dir": "asc"}})));
	pane.click(head(&pane, "age"));
	events(&mut pane);
	// A frame that leaves `sort` as it was keeps the user's sort drawn.
	set(&mut pane, services(&json!({"sort": {"col": "name", "dir": "asc"}, "empty": "none"})));
	assert!(pane.app.ui.has_class(head(&pane, "age"), "sorted"));
	// A new `sort` wins.
	set(&mut pane, services(&json!({"sort": {"col": "name", "dir": "desc"}})));
	let name = head(&pane, "name");
	assert!(pane.app.ui.has_class(name, "sorted") && !pane.app.ui.has_class(name, "asc"));
	assert!(!pane.app.ui.has_class(head(&pane, "age"), "sorted"));
}

#[test]
fn row_clicks_pick_several_and_a_shift_click_picks_the_enabled_range() {
	let mut pane = shown(services(&json!({"multi": true})));
	pane.click(cell(&pane, "a"));
	assert_eq!(only(&mut pane), (json!("change"), Value::Null, json!(["a"])));
	assert_eq!(picked(&pane), ["a"]);
	assert_eq!(checked(&pane, row(&pane, "a")), "true");
	assert_eq!(attr(&pane, row(&pane, "a"), "aria-selected").as_deref(), Some("true"));

	// From the last clicked row, skipping the disabled one.
	pane.click_with(cell(&pane, "d"), Modifiers { shift: true, ..Modifiers::default() });
	assert_eq!(only(&mut pane).2, json!(["a", "c", "d"]));
	assert_eq!(picked(&pane), ["a", "c", "d"]);

	// A second click unpicks; a disabled row takes none.
	pane.click(cell(&pane, "c"));
	assert_eq!(only(&mut pane).2, json!(["a", "d"]));
	pane.click(cell(&pane, "b"));
	assert!(events(&mut pane).is_empty());
	assert_eq!(picked(&pane), ["a", "d"]);
}

#[test]
fn the_header_box_is_tri_state_and_picks_every_enabled_row_or_none() {
	let mut pane = shown(services(&json!({"multi": true})));
	let all = one(&pane, ".sf-tbl-h.c-check");
	assert_eq!(checked(&pane, all), "false");
	pane.click(cell(&pane, "a"));
	events(&mut pane);
	assert_eq!(checked(&pane, all), "mixed");

	pane.click(all);
	assert_eq!(only(&mut pane).2, json!(["a", "c", "d"]));
	assert_eq!(checked(&pane, all), "true", "every enabled row");
	assert_eq!(checked(&pane, row(&pane, "b")), "false", "the disabled one stays out");

	pane.click(all);
	assert_eq!(only(&mut pane).2, json!([]));
	assert_eq!(checked(&pane, all), "false");
	assert!(picked(&pane).is_empty());

	// A pick the rows do not hold (another page) leaves the box mixed.
	set(&mut pane, services(&json!({"multi": true, "picked": ["a", "c", "d", "z"]})));
	assert_eq!(checked(&pane, all), "true");
	set(&mut pane, services(&json!({"multi": true, "picked": ["z"]})));
	assert_eq!(checked(&pane, all), "mixed");
}

#[test]
fn the_bar_variant_picks_without_checkboxes() {
	let mut pane = shown(services(&json!({"multi": true, "variant": "bar"})));
	assert!(pane.app.ui.query_all(".cbx").expect("selector").is_empty(), "no checkbox column");
	pane.click(cell(&pane, "c"));
	assert_eq!(only(&mut pane).2, json!(["c"]));
	assert_eq!(picked(&pane), ["c"]);
}

#[test]
fn the_selection_bar_counts_acts_on_the_picks_and_clears_them() {
	let mut pane = shown(services(&json!({
		"multi": true,
		"picked": ["a", "c"],
		"bar": [
			{"act": "restart", "text": "Restart", "icon": "refresh"},
			{"act": "delete", "text": "Delete", "variant": "danger"},
			{"act": "busy", "text": "Busy", "disabled": true},
		],
	})));
	let bar = one(&pane, ".sf-tbl-bar");
	assert!(!pane.app.ui.has_class(bar, "sf-hidden"));
	assert_eq!(pane.app.ui.text_content(one(&pane, ".sf-tbl-count")), "2 selected");

	pane.click(one(&pane, ".sf-tbl-acts [data-act=\"restart\"]"));
	assert_eq!(only(&mut pane), (json!("action"), json!("restart"), json!(["a", "c"])));
	pane.click(one(&pane, ".sf-tbl-acts [data-act=\"busy\"]"));
	assert!(events(&mut pane).is_empty(), "a disabled button sends nothing");

	pane.click(one(&pane, ".sf-tbl-clear"));
	assert_eq!(only(&mut pane), (json!("change"), Value::Null, json!([])));
	assert!(picked(&pane).is_empty());
	assert!(pane.app.ui.has_class(bar, "sf-hidden"), "no picks, no bar");
}

#[test]
fn a_changed_picked_prop_wins_over_local_picks() {
	let mut pane = shown(services(&json!({"multi": true, "picked": ["a"]})));
	pane.click(cell(&pane, "c"));
	assert_eq!(only(&mut pane).2, json!(["a", "c"]));
	// A frame that leaves `picked` as it was keeps the user's picks drawn.
	set(&mut pane, services(&json!({"multi": true, "picked": ["a"], "empty": "none"})));
	assert_eq!(picked(&pane), ["a", "c"]);
	// A new `picked` wins.
	set(&mut pane, services(&json!({"multi": true, "picked": ["d"]})));
	assert_eq!(picked(&pane), ["d"]);
	assert!(events(&mut pane).is_empty(), "the program's picks are not echoed");
}

#[test]
fn a_selectable_multi_table_still_selects_and_activates() {
	let mut pane = shown(services(&json!({"multi": true, "selectable": true})));
	let at = cell(&pane, "c");
	let r = pane.app.ui.rect(at).raw();
	let point = (r.x + 4.0, r.center().y);
	pane.press(Vec2::from(point), 1);
	pane.release(Vec2::from(point));
	pane.press(Vec2::from(point), 2);
	pane.release(Vec2::from(point));
	pane.sync();
	let events = events(&mut pane);
	let kinds: Vec<&str> = events.iter().filter_map(|e| e["ev"].as_str()).collect();
	assert_eq!(kinds.iter().filter(|k| **k == "change").count(), 1, "{events:?}");
	assert_eq!(events[0]["value"], json!(["c"]));
	for ev in ["select", "activate"] {
		assert!(events.iter().any(|e| e["ev"] == ev && e["item"] == "c"), "{ev}: {events:?}");
	}
	assert_eq!(picked(&pane), ["c"], "the double click's second press keeps the pick");
}

#[test]
fn a_surface_that_does_not_listen_picks_and_sorts_nothing() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				{"id": "t", "k": "table", "p": services(&json!({"multi": true, "picked": ["a"]}))},
			]}],
		]}),
	));
	pane.sync();
	pane.click(cell(&pane, "c"));
	pane.click(one(&pane, ".sf-tbl-h.c-check"));
	pane.click(head(&pane, "name"));
	pane.click(one(&pane, ".sf-tbl-clear"));
	pane.sync();
	assert!(events(&mut pane).is_empty());
	assert_eq!(picked(&pane), ["a"]);
	assert!(!pane.app.ui.has_class(head(&pane, "name"), "sorted"));
}
