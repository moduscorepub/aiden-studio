//! A chat holds its reading position through splits and divider drags.
//! At the live end, the transcript stays pinned to the dock even in the
//! frame that rewraps it and while another pane has the keys.

use aiden_harness::{Session, Viewport};
use aiden_window::Json;
use aiden::view::Aiden;

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// The bottom of the chat pane's transcript block.
fn transcript_end(session: &mut Session<Aiden>) -> f32 {
	let ui = &session.app().ui;
	let block = ui
		.query_all(".tn-pane.agent .tv-block")
		.expect("block selector")[0];
	ui.rect_now(block).raw().bottom()
}

/// The bottom of the chat pane's latest transcript block and the top of its
/// dock (viewport px).
fn chat_pin(session: &mut Session<Aiden>) -> (f32, f32) {
	let ui = &session.app().ui;
	let blocks = ui
		.query_all(".tn-pane.agent .tv-block")
		.expect("block selector");
	let docks = ui
		.query_all(".tn-pane.agent .tv-dock")
		.expect("dock selector");
	let block = *blocks.last().expect("chat block");
	let dock = docks[0];
	(ui.rect_now(block).raw().bottom(), ui.rect_now(dock).raw().y)
}

/// omp can send the welcome separately from saved turns. The first
/// frame showing the reply must already leave room for the dock.
#[test]
fn resumed_chat_opens_with_its_reply_and_composer_in_place() {
	let dir = tempfile::tempdir().expect("shots");
	let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 700.0, scale: 2.0 };
	session
		.open("chat-resume", dir.path().to_path_buf(), viewport, false, "")
		.expect("aiden boots");
	for line in [
		"ready",
		"freeze-anims",
		r#"surface-play "goldens/fixtures/omp-chat.jsonl" until 1"#,
		"motion-at 40",
	] {
		run(&mut session, line);
	}
	let positions = |session: &mut Session<Aiden>| {
		let ui = &session.app().ui;
		[".sf-main .md", ".sf-editor"].map(|selector| {
			let elements = ui.query_all(selector).expect("chat selector");
			ui.rect_now(*elements.last().expect("chat element"))
				.raw()
				.bottom()
		})
	};
	run(&mut session, r#"surface-play "goldens/fixtures/omp-chat.jsonl" from 1 until 3"#);
	run(&mut session, "motion-at 80");
	let opened = positions(&mut session);
	run(&mut session, "motion-at 700");
	let settled = positions(&mut session);
	assert_eq!(opened, settled, "the reply and draft start at their final positions");
}

#[test]
fn splitting_a_chat_keeps_the_transcript_on_the_moving_dock() {
	let dir = tempfile::tempdir().expect("shots");
	for split in ["split right", "split down"] {
		let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
		let viewport = Viewport { width: 1280.0, height: 800.0, scale: 2.0 };
		session
			.open("chat-split", dir.path().to_path_buf(), viewport, false, "")
			.expect("aiden boots");
		for line in [
			"ready",
			"layout tiles",
			r#"surface-play "goldens/fixtures/omp-scrollback.jsonl" until s:1#138"#,
			"wait 700",
			"freeze-anims",
		] {
			run(&mut session, line);
		}
		let id = session.app().session.focus_id().expect("chat pane");
		let grid = |session: &mut Session<Aiden>| {
			let state = run(session, "state").expect("pane sizes");
			let pane = state["panes"]
				.as_array()
				.unwrap()
				.iter()
				.find(|p| p["id"] == id)
				.expect("chat pane");
			(pane["cols"].as_u64().unwrap(), pane["rows"].as_u64().unwrap())
		};
		let initial = grid(&mut session);
		run(&mut session, split);
		let start = chat_pin(&mut session).1;
		for ms in [16, 40, 60, 90, 130, 180, 250, 320] {
			run(&mut session, &format!("motion-at {ms}"));
			let (end, dock) = chat_pin(&mut session);
			assert!((end - dock).abs() < 0.5, "{split} at {ms}ms: end {end}, dock {dock}");
			if ms == 60 {
				assert!((dock - start).abs() > 0.5, "{split}: the dock is moving");
				assert_eq!(grid(&mut session), initial, "{split}: the program keeps its size");
			}
		}
		run(&mut session, "thaw");
		run(&mut session, "wait 700");
		assert_ne!(grid(&mut session), initial, "{split}: the program resizes on landing");
	}
}

#[test]
fn a_background_chat_keeps_its_end_pinned_in_the_frame_a_divider_drag_rewraps_it() {
	let dir = tempfile::tempdir().expect("shots");
	let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 700.0, scale: 1.0 };
	session
		.open("pane-resize", dir.path().to_path_buf(), viewport, false, "")
		.expect("aiden boots");
	// The chat plays in the left pane of a split; the shell beside it takes
	// the keys, so the chat, neither focused nor hovered, goes to the
	// background rate. Split first and focus by clicks: world commands that
	// wait for every pane's prompt never see one from the chat.
	for line in [
		"ready",
		"layout tiles",
		"split right",
		"click 250 350",
		r#"surface-play "goldens/fixtures/omp-chat.jsonl""#,
		"wait 700",
		"click 750 350",
		"wait 1000",
	] {
		run(&mut session, line);
	}
	let pinned = transcript_end(&mut session);
	let divider = {
		let ui = &session.app().ui;
		let el = ui.query_all(".tn-div.row").expect("divider selector")[0];
		ui.rect_now(el).raw()
	};
	let (x, y) = (divider.center().x, divider.center().y);
	run(&mut session, &format!("down {x} {y}"));
	// Far enough that the transcript's paragraphs rewrap.
	run(&mut session, &format!("move {} {y}", x - 60.0));
	let moved = transcript_end(&mut session);
	run(&mut session, "wait 200");
	let settled = transcript_end(&mut session);
	run(&mut session, &format!("up {} {y}", x - 60.0));
	assert!((settled - pinned).abs() < 0.5, "the end stays pinned: {pinned} then {settled}");
	assert!(
		(moved - settled).abs() < 0.5,
		"the resizing frame shows the end where it settles: {moved}, then {settled}"
	);
}

#[test]
fn a_background_chat_stays_pinned_when_inner_content_reflows_without_resizing_the_pane() {
	let dir = tempfile::tempdir().expect("shots");
	let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 700.0, scale: 2.0 };
	session
		.open("pane-inner-reflow", dir.path().to_path_buf(), viewport, false, "")
		.expect("aiden boots");
	for line in [
		"ready",
		"layout tiles",
		"split right",
		"click 250 350",
		r#"surface-play "goldens/fixtures/omp-scrollback.jsonl" until 30"#,
		"wait 400",
		r#"surface-play "goldens/fixtures/omp-scrollback.jsonl" from 30 paced 10"#,
		"click 750 350",
		// Past SETTLE_MS so the unfocused chat pane enters the 30 Hz background
		// rate.
		"wait 600",
	] {
		run(&mut session, line);
	}
	for frame in 0..35 {
		let (block_bottom, dock_top) = chat_pin(&mut session);
		assert!(
			(block_bottom - dock_top).abs() < 0.5,
			"frame {frame}: background chat unpinned during inner reflow: block bottom \
			 {block_bottom}, dock top {dock_top}"
		);
		run(&mut session, "wait 8");
	}
}

#[test]
fn returning_to_a_stale_tab_with_an_unfocused_chat_keeps_it_pinned_from_the_first_frame() {
	let dir = tempfile::tempdir().expect("shots");
	let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 700.0, scale: 2.0 };
	session
		.open("pane-stale-tab", dir.path().to_path_buf(), viewport, false, "")
		.expect("aiden boots");
	for line in [
		"ready",
		"layout tiles",
		"split right",
		"click 250 350",
		r#"surface-play "goldens/fixtures/omp-scrollback.jsonl" until 30"#,
		"wait 400",
		r#"surface-play "goldens/fixtures/omp-scrollback.jsonl" from 30 paced 8"#,
		"click 750 350",
		"wait 200",
		"tab new",
		"ready",
		// Let updates accumulate while Tab 1 is hidden.
		"wait 1200",
		"key Meta+1",
	] {
		run(&mut session, line);
	}
	for step in [0, 8, 8, 8, 9, 17, 50, 100] {
		if step > 0 {
			run(&mut session, &format!("wait {step}"));
		}
		let (block_bottom, dock_top) = chat_pin(&mut session);
		assert!(
			(block_bottom - dock_top).abs() < 0.5,
			"stale tab return (+{step}ms): unfocused chat unpinned: block bottom {block_bottom}, \
			 dock top {dock_top}"
		);
	}
}

#[test]
fn a_continuous_divider_drag_keeps_a_background_chat_pinned_on_every_step() {
	let dir = tempfile::tempdir().expect("shots");
	let mut session = Session::<Aiden>::new(Vec::new()).expect("a GPU and a boot");
	let viewport = Viewport { width: 1000.0, height: 700.0, scale: 2.0 };
	session
		.open("pane-continuous-drag", dir.path().to_path_buf(), viewport, false, "")
		.expect("aiden boots");
	for line in [
		"ready",
		"layout tiles",
		"split right",
		"click 250 350",
		r#"surface-play "goldens/fixtures/omp-chat.jsonl""#,
		"wait 700",
		"click 750 350",
		"wait 600",
	] {
		run(&mut session, line);
	}
	let pinned = transcript_end(&mut session);
	let divider = {
		let ui = &session.app().ui;
		let el = ui.query_all(".tn-div.row").expect("divider selector")[0];
		ui.rect_now(el).raw()
	};
	let (x, y) = (divider.center().x, divider.center().y);
	run(&mut session, &format!("down {x} {y}"));
	for step in 1_u16..=12 {
		let nx = x - f32::from(step) * 8.0;
		run(&mut session, &format!("move {nx} {y}"));
		run(&mut session, "wait 8");
		let moved = transcript_end(&mut session);
		assert!(
			(moved - pinned).abs() < 0.5,
			"drag step {step}: background chat unpinned: {moved} vs {pinned}"
		);
	}
	run(&mut session, &format!("up {} {y}", x - 96.0));
}
