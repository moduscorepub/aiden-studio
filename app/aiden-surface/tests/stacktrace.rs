//! The `stacktrace` kind: frame selection and opening, Copy, and inert
//! surfaces.

use serde_json::{Value, json};
use aiden_math::Vec2;
use aiden_ui::{Modifiers, NodeId};
use aiden_surface::Output;

use crate::support::{Pane, apc};

/// A trace: two app frames around two library frames.
fn trace(extra: Value) -> Value {
	let mut p = json!({
		"error": {"type": "TypeError", "message": "Cannot read properties of undefined"},
		"frames": [
			{"fn": "resolveUser", "file": "src/auth/session.ts", "line": 42, "col": 13,
				"code": {"start": 41, "lines": ["if (!s) return null;", "return users.get(s.user.id);"]}},
			{"fn": "Layer.handle", "file": "node_modules/express/layer.js", "line": 95, "col": 5, "app": false},
			{"fn": "next", "file": "node_modules/express/route.js", "line": 149, "app": false},
			{"fn": "main", "file": "src/index.ts", "line": 8},
		],
	});
	if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
		p.extend(extra.clone());
	}
	p
}

const TEXT: &str = "TypeError: Cannot read properties of undefined
    at resolveUser (src/auth/session.ts:42:13)
    at Layer.handle (node_modules/express/layer.js:95:5)
    at next (node_modules/express/route.js:149)
    at main (src/index.ts:8)";

fn pane_with(props: Value) -> Pane {
	let mut pane = Pane::new();
	pane.frame(json!([["add", "main", "s1", null, {"id": "main", "k": "col", "c": [
		{"id": "t", "k": "stacktrace", "p": props},
	]}]]));
	pane.sync();
	pane
}

/// Frame row `i`.
fn row(pane: &Pane, i: usize) -> NodeId {
	pane
		.app
		.ui
		.query_all(&format!("[data-id='t'] [data-frame='{i}']"))
		.expect("selector")
		.into_iter()
		.next()
		.expect("frame row drawn")
}

fn events(pane: &mut Pane) -> Vec<Value> {
	pane.sync();
	pane
		.view
		.take()
		.into_iter()
		.filter_map(|o| match o {
			Output::Event(v) => Some(v),
			_ => None,
		})
		.collect()
}

fn dblclick(pane: &mut Pane, el: NodeId) {
	let r = pane.app.ui.rect(el).raw();
	let at = (r.x + 4.0, r.center().y);
	pane.press(Vec2::from(at), 1);
	pane.release(Vec2::from(at));
	pane.press(Vec2::from(at), 2);
	pane.release(Vec2::from(at));
}

#[test]
fn a_click_selects_a_frame_at_once_and_sends_select() {
	let mut pane = pane_with(trace(json!({"variant": "mono"})));
	assert!(pane.app.ui.has_class(row(&pane, 0), "sel"), "the first app frame by default");
	let main = row(&pane, 3);
	pane.click(main);
	assert!(pane.app.ui.has_class(main, "sel"));
	assert!(!pane.app.ui.has_class(row(&pane, 0), "sel"));
	assert_eq!(events(&mut pane), [json!({"ev": "select", "id": "t", "item": 3, "sf": "s1"})]);
}

#[test]
fn the_programs_selected_wins_once_it_changes() {
	let mut pane = pane_with(trace(json!({"variant": "split", "selected": 0})));
	pane.click(row(&pane, 3));
	events(&mut pane);
	// Unchanged `selected` keeps the local pick.
	pane.frame(json!([["set", "t", {"lang": "typescript"}]]));
	pane.sync();
	assert!(pane.app.ui.has_class(row(&pane, 3), "sel"));
	pane.frame(json!([["set", "t", {"selected": 1}]]));
	pane.sync();
	assert!(pane.app.ui.has_class(row(&pane, 1), "sel"));
	assert!(!pane.app.ui.has_class(row(&pane, 3), "sel"));
}

#[test]
fn a_double_click_activates_and_opens_the_file_at_its_line() {
	let mut pane = pane_with(trace(json!({"variant": "split"})));
	let r = row(&pane, 0);
	dblclick(&mut pane, r);
	pane.sync();
	let out = pane.view.take();
	assert!(
		out.contains(&Output::Event(json!({"ev": "activate", "id": "t", "item": 0, "sf": "s1"}))),
		"{out:?}"
	);
	assert!(
		out.contains(&Output::Open {
			target: "src/auth/session.ts#L42C13".into(),
			mods:   Modifiers::default(),
		}),
		"{out:?}"
	);
}

#[test]
fn library_frames_fold_and_open_locally() {
	let mut pane = pane_with(trace(json!({})));
	let head = pane
		.app
		.ui
		.query_all("[data-id='t'] .sf-st-fold-head")
		.expect("selector");
	assert_eq!(head.len(), 1, "one run of library frames");
	assert_eq!(pane.app.ui.text_content(head[0]), "2 library frames");
	let fold = pane.app.ui.parent(head[0]).expect("fold");
	assert!(!pane.app.ui.has_class(fold, "open"));
	pane.click(head[0]);
	assert!(pane.app.ui.has_class(fold, "open"));
	assert_eq!(events(&mut pane), [] as [Value; 0], "a fold is view state");
}

#[test]
fn copy_puts_the_whole_trace_on_the_clipboard() {
	let mut pane = pane_with(trace(json!({"variant": "mono"})));
	let copy = pane
		.app
		.ui
		.query_all("[data-id='t'] .sf-st-copy")
		.expect("selector")[0];
	pane.click(copy);
	pane.sync();
	assert_eq!(pane.view.take(), [Output::Copy { text: TEXT.into(), node: Some("t".into()) }]);

	// The `copy` action (here a click on the head) yields the same text.
	let mut pane = pane_with(trace(json!({"actions": {"click": "copy"}})));
	let head = pane
		.app
		.ui
		.query_all("[data-id='t'] .sf-st-head")
		.expect("selector")[0];
	pane.click(head);
	pane.sync();
	let out = pane.view.take();
	assert!(out.contains(&Output::Copy { text: TEXT.into(), node: Some("t".into()) }), "{out:?}");
}

#[test]
fn a_surface_that_does_not_listen_selects_nothing() {
	let mut pane = Pane::new();
	pane
		.screen
		.feed(&apc("o", &json!({"id": "q", "mode": "inline", "listen": false})));
	pane.screen.feed(&apc(
		"f",
		&json!({"sf": "q", "s": 1, "ops": [
			["add", "main", "q", null, {"id": "main", "k": "col", "c": [
				{"id": "t", "k": "stacktrace", "p": trace(json!({"variant": "mono"}))},
			]}],
		]}),
	));
	pane.sync();
	let main = row(&pane, 3);
	pane.click(main);
	dblclick(&mut pane, main);
	assert!(!pane.app.ui.has_class(main, "sel"));
	assert_eq!(events(&mut pane), [] as [Value; 0]);
}
