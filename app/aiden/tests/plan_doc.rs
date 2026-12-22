//! omp's plan review edits on a double click, as its "double-click to edit"
//! hint says. The double click made the plan's `doc` editable, but the next
//! frame omp sent gave the keys back to the pane's input, which ended the
//! editing at once: the double click seemed to do nothing but select a word.
//!
//! Headless: the plan review as omp draws it in Aiden
//! (`omp-panel-plan-edit.jsonl`: Contents beside the plan, the dock and the
//! key hints), then three of omp's frames that follow (the Contents cursor
//! moving, the plan's text sent again unchanged).

use serde_json::Value;
use aiden_harness::{Session, Viewport};
use aiden_window::Json;
use aiden::view::Aiden;

use crate::checkout;

/// The recording.
const FIXTURE: &str = "goldens/fixtures/omp-panel-plan-edit.jsonl";
/// The plan's `doc` node.
const DOC: &str = "0.split/body/doc";

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// The events the focused pane's program got (`state`'s
/// `focused.surface_events`) named `name`.
fn events(session: &mut Session<Aiden>, name: &str) -> Vec<Value> {
	let state = run(session, "state").expect("state replies");
	state["focused"]["surface_events"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|e| e["ev"] == name)
		.cloned()
		.collect()
}

/// How many elements `selector` matches.
fn count(session: &mut Session<Aiden>, selector: &str) -> usize {
	let dump = run(session, &format!("dump {selector}")).expect("dump");
	dump["elements"].as_array().map_or(0, Vec::len)
}

#[test]
fn a_double_click_edits_the_plan_through_omps_next_frames() {
	let args = vec![String::from("--dir"), std::env::temp_dir().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width: 1280.0, height: 800.0, scale: 1.0 };
	session
		.open("plan-doc", std::env::temp_dir().join("aiden-plan-doc"), viewport, false, "")
		.expect("aiden boots");
	let path = checkout::crate_dir().join(FIXTURE).display().to_string();
	for line in ["ready", &format!("surface-play {path:?} until 1"), "wait 500"] {
		run(&mut session, line);
	}

	// Into "Track", the first word of the plan's first list item.
	let dump = run(&mut session, "dump .sf-doc-text li").expect("dump");
	let item = &dump["elements"][0]["rect"];
	let (x, y) = (
		item[0].as_f64().expect("left") + 12.0,
		item[1].as_f64().expect("top") + item[3].as_f64().expect("height") / 2.0,
	);
	for line in [&format!("dblclick {x:.0} {y:.0}"), "wait 100"] {
		run(&mut session, line);
	}
	let editing = events(&mut session, "editing");
	assert_eq!(editing.len(), 1, "one editing event: {editing:?}");
	assert_eq!(editing[0]["id"], DOC);
	assert_eq!(editing[0]["on"], true);

	// omp's frames go on arriving while the plan is edited.
	for line in [&format!("surface-play {path:?} from 1 until 4"), "wait 300"] {
		run(&mut session, line);
	}
	assert_eq!(count(&mut session, ".sf-doc.editing"), 1, "still editing after omp's frames");
	let focused = run(&mut session, "state").expect("state replies")["focused_element"].to_string();
	assert!(!focused.contains("tv-input"), "the pane's input took the keys back: {focused}");

	for line in ["type \"QQ\"", "wait 600"] {
		run(&mut session, line);
	}
	let ended: Vec<Value> = events(&mut session, "editing")
		.into_iter()
		.filter(|e| e["on"] == false)
		.collect();
	assert!(ended.is_empty(), "editing ended: {ended:?}");
	let changes = events(&mut session, "change");
	let text = changes
		.last()
		.and_then(|c| c["text"].as_str())
		.unwrap_or_else(|| panic!("the typing reached omp as a change: {changes:?}"));
	assert!(text.contains("QQ"), "{text}");
	assert!(text.starts_with("## Changes\n"), "the whole plan's source: {text}");
}
