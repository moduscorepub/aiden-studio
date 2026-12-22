//! Mission Control shows each tab's blocks: picking one switches to its tab
//! and focuses it, even a block the tab's zoom hides.

use aiden_harness::{Session, Viewport};
use aiden_window::Json;
use aiden::view::Aiden;

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

#[test]
fn picking_a_block_opens_its_tab_focused_on_it() {
	let args = vec![String::from("--dir"), std::env::temp_dir().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width: 1200.0, height: 800.0, scale: 1.0 };
	session
		.open(
			"mission-blocks",
			std::env::temp_dir().join("aiden-mission-blocks"),
			viewport,
			false,
			"",
		)
		.expect("aiden boots");
	// Tab "split": two blocks, the right one focused and zoomed.
	for line in
		["ready", "rename \"one\"", "tab new", "rename \"split\"", "split right", "zoom", "tab 1"]
	{
		run(&mut session, line);
	}
	let (left, right) = {
		let s = &session.app().session;
		let tab = s
			.tabs
			.iter()
			.find(|t| t.name.as_deref() == Some("split"))
			.expect("the tab");
		assert!(tab.zoomed, "set up zoomed");
		let leaves = tab.root.leaves();
		assert_eq!(tab.focus, leaves[1], "set up on the right block");
		(leaves[0], leaves[1])
	};

	run(&mut session, "peek mission");
	let state = run(&mut session, "state").expect("state replies");
	let blocks = state["peek"]["blocks"].as_array().expect("blocks");
	let split = blocks.iter().filter(|b| b["tab"] == "split").count();
	assert_eq!(split, 2, "the zoomed tab shows both its blocks: {blocks:?}");

	run(&mut session, "click \".tp-tab[aria-label=split] .tp-blk:first-child\"");
	// The stage zooms into the opened block (420 ms): let it land.
	run(&mut session, "wait 500");
	let s = &session.app().session;
	let tab = s.tab().expect("an active tab");
	assert_eq!(tab.name.as_deref(), Some("split"), "its tab opens");
	assert_eq!(tab.focus, left, "the picked block has the focus, not {right}");
	assert!(!tab.zoomed, "the zoom gave way to the picked block");
}
