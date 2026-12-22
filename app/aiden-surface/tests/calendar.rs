//! `calendar` and `date`: picks, ranges, `min`/`max`, local state against
//! the program's props, the date popover and inert surfaces.

use serde_json::{Value, json};
use aiden_ui::NodeId;
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A pane showing node `node` alone in `main`.
fn pane_with(node: &Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [node]}]]));
	pane.sync();
	pane
}

/// The events queued since the last take.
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

/// The first element under `id`'s whose attribute `name` is `value`.
fn find(pane: &Pane, id: &str, name: &str, value: &str) -> NodeId {
	let ui = &pane.app.ui;
	let mut stack = vec![pane.el(id).expect("drawn")];
	while let Some(n) = stack.pop() {
		if ui
			.attr(n, name)
			.and_then(|v| v.text())
			.is_some_and(|v| v == value)
		{
			return n;
		}
		stack.extend(ui.children(n).iter().rev());
	}
	panic!("no [{name}={value}] in {id}");
}

/// Day `day` of node `id`.
fn day(pane: &Pane, id: &str, day: &str) -> NodeId {
	find(pane, id, "data-day", day)
}

/// The days of `id` drawn with class `class`.
fn days_with(pane: &Pane, id: &str, class: &str) -> Vec<String> {
	let ui = &pane.app.ui;
	let mut out = Vec::new();
	let mut stack = vec![pane.el(id).expect("drawn")];
	while let Some(n) = stack.pop() {
		if ui.has_class(n, class)
			&& let Some(d) = ui.attr(n, "data-day").and_then(|v| v.text())
		{
			out.push(d.into_owned());
		}
		stack.extend(ui.children(n).iter().rev());
	}
	out.sort();
	out
}

fn cal(props: Value) -> Value {
	json!({"id": "c", "k": "calendar", "p": props})
}

#[test]
fn a_range_takes_two_picks_in_either_order_and_sends_them_sorted() {
	let mut pane =
		pane_with(&cal(json!({"range": true, "month": "2026-10", "today": "2026-10-30"})));
	pane.click(day(&pane, "c", "2026-10-16"));
	assert_eq!(events(&mut pane), [] as [Value; 0], "the first end only shows");
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-16"]);
	pane.click(day(&pane, "c", "2026-10-12"));
	assert_eq!(events(&mut pane), [json!({
		"ev": "change", "id": "c", "value": ["2026-10-12", "2026-10-16"], "sf": "s1",
	})]);
	assert_eq!(days_with(&pane, "c", "from"), ["2026-10-12"]);
	assert_eq!(days_with(&pane, "c", "to"), ["2026-10-16"]);
	assert_eq!(days_with(&pane, "c", "in"), ["2026-10-13", "2026-10-14", "2026-10-15"]);
	// A third pick starts a new range.
	pane.click(day(&pane, "c", "2026-10-20"));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-20"]);
	assert!(days_with(&pane, "c", "in").is_empty());
	pane.click(day(&pane, "c", "2026-10-20"));
	assert_eq!(events(&mut pane), [json!({
		"ev": "change", "id": "c", "value": ["2026-10-20", "2026-10-20"], "sf": "s1",
	})]);
}

#[test]
fn days_outside_min_and_max_refuse_picks_and_months_past_them() {
	let mut pane = pane_with(&cal(json!({
		"month": "2026-10", "today": "2026-10-30", "min": "2026-10-05", "max": "2026-10-20",
	})));
	for d in ["2026-10-04", "2026-10-21"] {
		pane.click(day(&pane, "c", d));
		assert_eq!(events(&mut pane), [] as [Value; 0], "{d} is refused");
		assert!(days_with(&pane, "c", "sel").is_empty());
	}
	assert_eq!(days_with(&pane, "c", "off").len(), 4 + 11);
	pane.click(day(&pane, "c", "2026-10-05"));
	assert_eq!(events(&mut pane), [json!({
		"ev": "change", "id": "c", "value": "2026-10-05", "sf": "s1",
	})]);
	// Neither neighbour month holds an allowed day.
	pane.click(find(&pane, "c", "data-nav", "1"));
	pane.click(find(&pane, "c", "data-nav", "-1"));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
	day(&pane, "c", "2026-10-31");
}

#[test]
fn a_pick_stays_until_the_program_changes_value() {
	let mut pane = pane_with(&cal(json!({"value": "2026-10-12", "today": "2026-10-30"})));
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-12"]);
	pane.click(day(&pane, "c", "2026-10-14"));
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-14"]);
	events(&mut pane);
	// Other props changing, or the same value again, leave the pick alone.
	pane.frame(json!([["set", "c", {"value": "2026-10-12", "note": "3 runs"}]]));
	pane.sync();
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-14"]);
	// A new value wins.
	pane.frame(json!([["set", "c", {"value": "2026-10-20"}]]));
	pane.sync();
	assert_eq!(days_with(&pane, "c", "sel"), ["2026-10-20"]);
}

#[test]
fn month_steps_are_local_until_the_program_sets_month() {
	let mut pane = pane_with(&cal(json!({"month": "2026-10", "today": "2026-10-30"})));
	pane.click(find(&pane, "c", "data-nav", "1"));
	assert_eq!(events(&mut pane), [json!({
		"ev": "action", "id": "c", "act": "month", "value": "2026-11", "sf": "s1",
	})]);
	day(&pane, "c", "2026-11-30");
	pane.frame(json!([["set", "c", {"note": "x"}]]));
	pane.sync();
	day(&pane, "c", "2026-11-30");
	pane.frame(json!([["set", "c", {"month": "2027-02"}]]));
	pane.sync();
	day(&pane, "c", "2027-02-28");
}

#[test]
fn a_preset_is_chosen_at_once_and_selected() {
	let mut pane = pane_with(&cal(json!({
		"variant": "week", "range": true, "today": "2026-10-30",
		"value": ["2026-10-24", "2026-10-30"], "preset": "7d",
		"presets": [{"id": "today", "label": "Today"}, {"id": "7d", "label": "Last 7 days"}],
	})));
	assert_eq!(days_with(&pane, "c", "from"), ["2026-10-24"]);
	let today = find(&pane, "c", "data-preset", "today");
	pane.click(today);
	assert!(pane.app.ui.has_class(today, "on"));
	assert!(
		!pane
			.app
			.ui
			.has_class(find(&pane, "c", "data-preset", "7d"), "on")
	);
	assert_eq!(events(&mut pane), [json!({"ev": "select", "id": "c", "item": "today", "sf": "s1"})]);
}

#[test]
fn a_date_field_opens_picks_and_closes() {
	let mut pane = pane_with(
		&json!({"id": "d", "k": "date", "p": {"value": "2026-10-30", "today": "2026-10-30"}}),
	);
	let root = pane.el("d").expect("drawn");
	assert_eq!(pane.app.ui.text_content(find(&pane, "d", "data-box", "1")), "Oct 30, 2026");
	assert!(!pane.app.ui.has_class(root, "open"));
	pane.click(find(&pane, "d", "data-box", "1"));
	assert!(pane.app.ui.has_class(root, "open"));
	assert_eq!(events(&mut pane), [
		json!({"ev": "toggle", "id": "d", "collapsed": false, "sf": "s1"})
	]);
	pane.sync();
	pane.click(day(&pane, "d", "2026-10-12"));
	assert!(!pane.app.ui.has_class(root, "open"));
	assert_eq!(events(&mut pane), [
		json!({"ev": "change", "id": "d", "value": "2026-10-12", "sf": "s1"}),
		json!({"ev": "toggle", "id": "d", "collapsed": true, "sf": "s1"}),
	]);
	assert_eq!(pane.app.ui.text_content(find(&pane, "d", "data-box", "1")), "Oct 12, 2026");
	// The program opens it.
	pane.frame(json!([["set", "d", {"open": true}]]));
	pane.sync();
	assert!(pane.app.ui.has_class(root, "open"));
}

#[test]
fn a_quiet_surface_draws_but_picks_nothing() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				{"id": "c", "k": "calendar", "p": {"month": "2026-10", "today": "2026-10-30"}},
				{"id": "d", "k": "date", "p": {"today": "2026-10-30"}},
			]}],
		]}),
	));
	pane.sync();
	pane.click(day(&pane, "c", "2026-10-12"));
	assert!(days_with(&pane, "c", "sel").is_empty());
	pane.click(find(&pane, "d", "data-box", "1"));
	assert!(!pane.app.ui.has_class(pane.el("d").expect("drawn"), "open"));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
