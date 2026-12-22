//! An app whose boot function returns its `Document`.
//!
//! `#[app]` makes the `Page` holding it, and a per-refresh callback reading
//! the document clock drives its text over virtual time, with no app struct
//! or `Doc::tick`.
#![cfg(native)]

use std::path::PathBuf;

use aiden_harness::{Session, Viewport};
use aiden_ui::{Document, NodeId, ui};
use aiden_window::{Doc, Mode, WindowOptions};

/// The test window.
fn options() -> WindowOptions {
	WindowOptions::default()
}

/// A counter of tenths of a second, up to 30.
#[aiden_window::app(name = "page", id = "com.example.page", window = options, harness)]
pub fn boot(_args: &[String], _mode: Mode) -> Result<Document, String> {
	let mut ui = Document::new();
	let mut count = NodeId::default();
	let body = ui.body();
	ui!(retain &mut ui, body => <p ref={&mut count} class="count">"0"</p>);
	ui.on_refresh(move |doc| {
		let tenths = (doc.now / 100.0).floor().min(30.0);
		doc.set_text(count, &tenths.to_string());
		tenths >= 30.0
	});
	Ok(ui)
}

/// The counter's text.
fn count(session: &mut Session<Page>) -> String {
	let doc = session.app().ui();
	let count = doc.query_all(".count").expect("selector")[0];
	doc.text_content(count)
}

#[test]
fn a_document_boot_runs_headless_and_a_refresh_callback_follows_the_clock() {
	let mut session = Session::<Page>::new(Vec::new()).expect("a GPU");
	let viewport = Viewport { width: 200.0, height: 100.0, scale: 1.0 };
	session
		.open("page", PathBuf::new(), viewport, false, "")
		.expect("boots");
	// The session lets the page settle 1050 ms after boot.
	assert_eq!(count(&mut session), "10");
	let mut wait = |ms: u32| {
		let line = format!("wait {ms}");
		session.control(&line).0.expect(&line);
		count(&mut session)
	};
	assert_eq!(wait(500), "15");
	assert_eq!(wait(5000), "30");
}
