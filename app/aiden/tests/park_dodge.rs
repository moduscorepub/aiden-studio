//! The parked pile and a glance picture in picture turn see-through over
//! the caret in omp's composer, which omp draws natively while it hides the
//! terminal cursor, as they do over a shell's cursor.

use serde_json::json;
use aiden_harness::{Session, Viewport};
use aiden_window::Json;
use aiden::view::{Aiden, park};

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// A fresh window `name` at 1280×800 px (device scale 1) showing an omp chat
/// with turns, so its composer docks at the pane's foot, its other pane
/// parked.
fn omp(name: &str) -> Session<Aiden> {
	let args = vec![String::from("--dir"), std::env::temp_dir().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width: 1280.0, height: 800.0, scale: 1.0 };
	session
		.open(name, std::env::temp_dir().join(format!("aiden-{name}")), viewport, false, "")
		.expect("aiden boots");
	for line in [
		"ready",
		"split right",
		"park",
		"surface-play \"goldens/fixtures/omp-chat.jsonl\" until 3",
		"wait 600",
	] {
		run(&mut session, line);
	}
	session
}

#[test]
fn the_pile_fades_over_omps_caret() {
	let mut session = omp("park-dodge-omp");
	let dodging = |session: &mut Session<Aiden>| park::state(session.app())["pile"]["dodge"].clone();
	// Grown and slid left until its card covers the composer's caret.
	run(&mut session, "park size 200");
	run(&mut session, "park at 22");
	assert_eq!(dodging(&mut session), json!(true));
	run(&mut session, "park at 90");
	assert_eq!(dodging(&mut session), json!(false), "clear of the caret it is solid");
}

#[test]
fn a_glance_pip_fades_while_typing_over_omps_caret() {
	let mut session = omp("pip-dodge-omp");
	// A wide picture in picture over the composer's start, the omp pane
	// focused again so it glances.
	for line in [
		"pip new bl \"example.com\"",
		"wait 700",
		"pip resize 700 260",
		"wait 500",
		"click 900 300",
		"wait 500",
	] {
		run(&mut session, line);
	}
	let dodged = |session: &mut Session<Aiden>| {
		run(session, "tree .pip-dodge").expect("a tree")["count"].clone()
	};
	assert_eq!(dodged(&mut session), json!(0), "solid until typing");
	run(&mut session, "type \"x\"");
	assert_eq!(dodged(&mut session), json!(1));
}
