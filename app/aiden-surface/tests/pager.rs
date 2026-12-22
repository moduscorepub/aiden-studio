//! The `pager` kind: local paging, its `change` and `action` events,
//! clamping and inert surfaces.

use serde_json::{Value, json};
use aiden_ui::NodeId;
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A pager node `id` with `props`.
fn pager(id: &str, props: Value) -> Value {
	json!({"id": id, "k": "pager", "p": props})
}

/// Puts `nodes` in `main` of `pane`.
fn show(pane: &mut Pane, nodes: &[Value]) {
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": nodes}]]));
	pane.sync();
}

/// Sets `props` on node `id`.
fn set(pane: &mut Pane, id: &str, props: Value) {
	pane.frame(json!([["set", id, props]]));
	pane.sync();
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

/// The elements under node `id`'s element with class `class`, in order.
fn parts(pane: &Pane, id: &str, class: &str) -> Vec<NodeId> {
	let ui = &pane.app.ui;
	let mut out = Vec::new();
	let mut stack = vec![pane.el(id).expect("drawn")];
	while let Some(n) = stack.pop() {
		if ui.has_class(n, class) {
			out.push(n);
		}
		stack.extend(ui.children(n).iter().rev().copied());
	}
	out
}

/// The one element under `id` with class `class`.
fn part(pane: &Pane, id: &str, class: &str) -> NodeId {
	let found = parts(pane, id, class);
	assert_eq!(found.len(), 1, "one .{class}");
	found[0]
}

/// The text of the one element under `id` with class `class`.
fn text(pane: &Pane, id: &str, class: &str) -> String {
	pane.app.ui.text_content(part(pane, id, class))
}

/// The page pill drawn current (`pages`).
fn current(pane: &Pane, id: &str) -> String {
	let ui = &pane.app.ui;
	let on: Vec<String> = parts(pane, id, "sf-pager-pg")
		.into_iter()
		.filter(|&n| ui.has_class(n, "on"))
		.map(|n| ui.text_content(n))
		.collect();
	assert_eq!(on.len(), 1, "one current page");
	on[0].clone()
}

/// Clicks the element under `id` with class `class` and syncs.
fn click(pane: &mut Pane, id: &str, class: &str) {
	let el = part(pane, id, class);
	pane.click(el);
	pane.sync();
}

/// The change event a click on pager `id` sends.
fn change(id: &str, page: usize) -> Value {
	json!({"ev": "change", "id": id, "value": page, "sf": "s1"})
}

#[test]
fn a_step_pages_at_once_and_the_program_wins_when_it_moves() {
	let mut pane = Pane::new();
	show(&mut pane, &[pager("p", json!({"page": 1, "total": 312, "size": 12}))]);
	assert_eq!(text(&pane, "p", "cur"), "1–12");
	assert_eq!(text(&pane, "p", "of"), "of 312");
	click(&mut pane, "p", "next");
	assert_eq!(events(&mut pane), [change("p", 2)]);
	assert_eq!(text(&pane, "p", "cur"), "13–24", "shown before the program answers");
	// The program has not moved its page yet: the user's page holds.
	set(&mut pane, "p", json!({"label": "rows"}));
	assert_eq!(text(&pane, "p", "cur"), "13–24");
	assert_eq!(text(&pane, "p", "of"), "of 312 rows");
	click(&mut pane, "p", "prev");
	assert_eq!(events(&mut pane), [change("p", 1)]);
	// A page the program sets wins.
	set(&mut pane, "p", json!({"page": 26}));
	assert_eq!(text(&pane, "p", "cur"), "301–312", "the last page holds the rest");
}

#[test]
fn pages_clamp_and_steps_stop_at_the_bounds() {
	let mut pane = Pane::new();
	show(&mut pane, &[pager("p", json!({"variant": "pages", "page": 99, "pages": 26}))]);
	assert_eq!(current(&pane, "p"), "26");
	let ui = &pane.app.ui;
	assert!(ui.has_class(part(&pane, "p", "next"), "off"));
	click(&mut pane, "p", "next");
	assert_eq!(events(&mut pane), [] as [Value; 0], "nothing past the last page");
	assert_eq!(current(&pane, "p"), "26");
	click(&mut pane, "p", "prev");
	assert_eq!(events(&mut pane), [change("p", 25)]);
	assert_eq!(current(&pane, "p"), "25");

	set(&mut pane, "p", json!({"page": 0}));
	assert_eq!(current(&pane, "p"), "1");
	click(&mut pane, "p", "prev");
	assert_eq!(events(&mut pane), [] as [Value; 0], "nothing before the first page");
	// Fewer pages than the page shown: it follows them down.
	set(&mut pane, "p", json!({"page": 5, "pages": 3}));
	assert_eq!(current(&pane, "p"), "3");
	// No count at all: one page, nowhere to go.
	let mut pane = Pane::new();
	show(&mut pane, &[pager("q", json!({"variant": "pages", "page": 4}))]);
	assert_eq!(current(&pane, "q"), "1");
	click(&mut pane, "q", "next");
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}

#[test]
fn a_page_pill_sends_its_page_and_the_window_keeps_its_length() {
	let mut pane = Pane::new();
	show(&mut pane, &[pager("p", json!({"variant": "pages", "page": 3, "total": 312, "size": 12}))]);
	let shown = |pane: &Pane| {
		parts(pane, "p", "sf-pager-pg")
			.into_iter()
			.map(|n| pane.app.ui.text_content(n))
			.collect::<Vec<_>>()
			.join(" ")
	};
	assert_eq!(shown(&pane), "1 2 3 4 5 … 26");
	let last = *parts(&pane, "p", "sf-pager-pg").last().expect("pills");
	pane.click(last);
	pane.sync();
	assert_eq!(events(&mut pane), [change("p", 26)]);
	assert_eq!(shown(&pane), "1 … 22 23 24 25 26");
	assert_eq!(current(&pane, "p"), "26");
	// A gap and the current page send nothing.
	let gap = parts(&pane, "p", "gap")[0];
	pane.click(gap);
	pane.sync();
	let on = parts(&pane, "p", "on")[0];
	pane.click(on);
	pane.sync();
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}

#[test]
fn the_more_row_asks_for_more_until_loading_or_done() {
	let mut pane = Pane::new();
	show(&mut pane, &[pager("m", json!({"variant": "more", "page": 1, "total": 312, "size": 50}))]);
	assert_eq!(text(&pane, "m", "t"), "Show 50 more");
	assert_eq!(text(&pane, "m", "sf-pager-left"), "·262 left");
	click(&mut pane, "m", "sf-pager-more");
	assert_eq!(events(&mut pane), [json!({"ev": "action", "id": "m", "act": "more", "sf": "s1"})]);

	set(&mut pane, "m", json!({"loading": true}));
	click(&mut pane, "m", "sf-pager-more");
	assert_eq!(events(&mut pane), [] as [Value; 0], "loading sends nothing");

	// The last page shows what is left, then the row ends.
	set(&mut pane, "m", json!({"loading": false, "page": 6}));
	assert_eq!(text(&pane, "m", "t"), "Show 12 more");
	set(&mut pane, "m", json!({"page": 7}));
	assert!(parts(&pane, "m", "sf-pager-more").is_empty());
	assert_eq!(text(&pane, "m", "sf-pager-done"), "All 312 shown");
}

#[test]
fn a_closed_or_quiet_surface_draws_but_does_not_page() {
	let mut pane = Pane::new();
	show(&mut pane, &[pager("p", json!({"variant": "pages", "page": 2, "pages": 5}))]);
	pane
		.screen
		.feed(&apc("x", &json!({"id": "s1", "keep": true})));
	pane.sync();
	click(&mut pane, "p", "next");
	assert_eq!(current(&pane, "p"), "2");
	assert_eq!(events(&mut pane), [] as [Value; 0]);

	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				pager("p", json!({"page": 2, "pages": 5})),
				pager("m", json!({"variant": "more", "page": 1, "pages": 5})),
			]}],
		]}),
	));
	pane.sync();
	click(&mut pane, "p", "next");
	assert_eq!(text(&pane, "p", "cur"), "2");
	click(&mut pane, "m", "sf-pager-more");
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
