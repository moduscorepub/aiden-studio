use serde_json::{Value, json};

use super::{
	Follow, Placed, Reference, StepHit, Window, focused, note_value, pinned, scroll, step_hit,
	window,
};

#[test]
fn a_step_is_the_segments_execution_node_and_an_expanding_chip_keeps_its_own() {
	let row = json!({"node": "0:0:3"});
	let hit = |segment: &Value, chip| step_hit(segment, &row, chip).map(StepHit::value);
	let curl = json!({"node": "0:0:31", "text": "curl"});
	assert_eq!(step_hit(&curl, &row, false), Some(StepHit::Select("0:0:31")));
	let arg = json!({"node": "0:0:40", "executionNode": "0:0:31"});
	assert_eq!(hit(&arg, false).as_deref(), Some("select:0:0:31"), "the command runs it");
	let pipe = json!({"text": " | "});
	assert_eq!(hit(&pipe, false).as_deref(), Some("select:0:0:3"), "the row's command");
	assert_eq!(step_hit(&pipe, &json!({}), false), None, "nothing runs it");
	let chip = json!({"node": "0:0:44", "executionNode": "0:0:31", "expanded": "x"});
	assert_eq!(step_hit(&chip, &row, true), Some(StepHit::Expand("0:0:44")));
	assert_eq!(hit(&chip, true).as_deref(), Some("expand:0:0:44"));
	assert_eq!(hit(&chip, false).as_deref(), Some("select:0:0:31"), "only chips expand");
	let tip = json!({"node": "0:0:51", "tip": "exit 1"});
	assert_eq!(hit(&tip, true).as_deref(), Some("select:0:0:51"), "a tip chip is a step");
	let focus = [String::from("0:0:31"), String::from("0:0:32")];
	assert!(focused("0:0:32", &focus));
	assert!(!focused("0:0:3", &focus), "a parent is not its stages");
	assert!(!focused("1:0:31", &focus), "units stay distinct");
}

#[test]
fn native_identity_keeps_unit_and_source_distinct() {
	let reference = Reference::read(&json!({"node": "2:3:12"}));
	assert!(reference.matches(&Reference::read(&json!({"node": "2:3:12"}))));
	assert!(!reference.matches(&Reference::read(&json!({"node": "1:3:12"}))));
	assert!(!reference.matches(&Reference::read(&json!({"node": "2:0:12"}))));
	assert!(Reference::read(&json!({"node": 12})).node.is_none());
}

#[test]
fn source_crosslinks_still_use_overlapping_utf16_ranges() {
	let source = Reference::read(&json!({"range": [4, 12]}));
	assert!(source.matches(&Reference::read(&json!({"node": "2:3:12", "range": [8, 16]}))));
	assert!(!source.matches(&Reference::read(&json!({"range": [12, 16]}))));
}

#[test]
fn note_values_cut_to_sixteen_cells_with_the_ellipsis_inside() {
	assert_eq!(note_value(""), "\"\"");
	assert_eq!(note_value("a\nb"), "a↵b");
	assert_eq!(note_value("0123456789abcdef"), "0123456789abcdef", "exactly 16 stays whole");
	assert_eq!(note_value("0123456789abcdefg"), "0123456789abcde…");
	// Wide characters take two cells: seven fit beside the ellipsis, an
	// eighth would not.
	assert_eq!(note_value("界".repeat(9).as_str()), format!("{}…", "界".repeat(7)));
	assert_eq!(note_value("界".repeat(8).as_str()), "界".repeat(8), "exactly 16 cells");
}

/// Rows one 10 px line each, at `depths`.
fn rows(depths: &[u64]) -> Vec<Placed> {
	(0..depths.len())
		.zip(depths)
		.map(|(i, &depth)| {
			#[expect(clippy::cast_precision_loss, reason = "a small row index")]
			let top = i as f32 * 10.0;
			Placed {
				key: format!("visual/r{i}"),
				top,
				bottom: top + 10.0,
				depth,
				active: false,
				failed: false,
			}
		})
		.collect()
}

#[test]
fn a_window_moves_only_once_its_cursor_nears_an_edge_and_never_past_the_ends() {
	// Six 10 px lines over twenty.
	let at = |prev, row: f32| scroll(prev, Some((row * 10.0, row * 10.0 + 10.0)), 60.0, 200.0, 10.0);
	assert_eq!(at(0.0, 3.0), 0.0, "two lines below row 3 still show");
	assert_eq!(at(0.0, 4.0), 10.0, "row 4 scrolls one line to keep two below it");
	assert_eq!(at(50.0, 8.0), 50.0, "inside the window it holds");
	assert_eq!(at(50.0, 6.0), 40.0, "near the top it scrolls back up, two lines above");
	assert_eq!(at(100.0, 0.0), 0.0);
	assert_eq!(at(0.0, 19.0), 140.0, "the last row ends the window: no blank below");
	assert_eq!(scroll(70.0, None, 60.0, 200.0, 10.0), 70.0, "between commands it holds");
	assert_eq!(scroll(70.0, None, 60.0, 100.0, 10.0), 40.0, "a held window stays on the content");
	assert_eq!(scroll(0.0, Some((200.0, 200.0)), 60.0, 200.0, 10.0), 140.0, "the write head");
	// A row taller than the window shows its first lines.
	assert_eq!(scroll(0.0, Some((50.0, 150.0)), 60.0, 200.0, 10.0), 50.0);
	// A two-line window keeps the cursor's row and one line of context.
	assert_eq!(scroll(0.0, Some((100.0, 110.0)), 20.0, 200.0, 10.0), 100.0);
}

#[test]
fn a_scrolled_window_pins_the_innermost_heads_enclosing_its_first_line() {
	// for → if → for → while → leaf, then a sibling of the outer for.
	let nested = rows(&[0, 1, 2, 3, 4, 4, 4, 0]);
	assert!(pinned(&nested, 0.0, 2).is_empty(), "at the top every head shows");
	assert_eq!(pinned(&nested, 40.0, 2), [2, 3], "two innermost of four enclosing heads");
	assert_eq!(pinned(&nested, 40.0, 9), [0, 1, 2, 3], "outermost first");
	assert_eq!(pinned(&nested, 30.0, 2), [1, 2], "a visible head is not pinned");
	assert!(pinned(&nested, 70.0, 2).is_empty(), "top-level rows have no scope");
	assert!(pinned(&nested, 40.0, 0).is_empty(), "no room, no pins");
	// A sibling scope's head never pins: only rows of lesser depth enclose.
	assert_eq!(pinned(&rows(&[0, 1, 1, 1]), 30.0, 2), [0]);
	// A first row cut at its top is still the first line.
	assert_eq!(pinned(&rows(&[0, 1, 1]), 15.0, 2), [0]);
}

#[test]
fn a_scope_head_reaching_the_top_edge_pins_rather_than_fading() {
	// A loop head (row 3) over six commands, the playhead on its third.
	let mut visual = rows(&[0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 0, 0]);
	visual[6].active = true;
	let at = window(&[Vec::new(), visual], &Window::default(), Follow::Playhead, 60.0, 10.0, 2);
	assert_eq!(at.pins, ["r3"], "the head pins");
	assert_eq!(at.off[1], 40.0, "its body scrolls up under it");
	assert_eq!(at.lead.as_deref(), Some("pin/r3"), "the controls sit on the pin");
	assert!(at.above && at.below);
}
