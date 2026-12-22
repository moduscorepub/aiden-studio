//! [`Devtools`] in headless sessions: the `devtools` word opens and closes
//! them as the companion document `devtools`, the element picker takes the
//! clicks it picks with, and an app whose keymap binds the toggle
//! (`Devtools::new().shortcut(false)`) opens and closes them itself.
#![cfg(native)]

use std::{
	cell::Cell,
	path::{Path, PathBuf},
	rc::Rc,
};

use aiden_devtools::Devtools;
use aiden_harness::{Harness, Session, Viewport, scenario::NoWorld};
use aiden_platform::WindowOptions;
use aiden_ui::{Document, EventKind, Key, NodeId, Tag};
use aiden_window::{App, Doc, Extensions, Mode};

/// A button counting its clicks, with the devtools registered as an app
/// whose own keymap binds F12 to their toggle.
struct Lab {
	/// The UI.
	ui:      Document,
	/// Clicks the button heard.
	clicks:  Rc<Cell<u32>>,
	/// F12 presses the app's keymap heard.
	toggles: Rc<Cell<u32>>,
	/// The button.
	go:      NodeId,
}

impl Doc for Lab {
	fn ui(&mut self) -> &mut Document {
		&mut self.ui
	}
}

impl Harness for Lab {
	type World = NoWorld<Self>;
}

impl App for Lab {
	const ID: &'static str = "com.example.lab";
	const NAME: &'static str = "lab";

	fn window() -> WindowOptions {
		WindowOptions::default()
	}

	fn boot(_: &[String], _: Mode) -> Result<Self, String> {
		let mut ui = Document::new();
		ui.add_sheet("lab.css", ".go{position:absolute;left:10px;top:10px;width:100px;height:40px}");
		let body = ui.body();
		let go = ui.create(Tag::Div);
		ui.add_class(go, "go");
		ui.append(body, go);
		let clicks = Rc::new(Cell::new(0));
		let toggles = Rc::new(Cell::new(0));
		let clicks_cb = Rc::clone(&clicks);
		ui.on(go, EventKind::Click, move |_, _| clicks_cb.set(clicks_cb.get() + 1));
		let toggles_cb = Rc::clone(&toggles);
		ui.on(body, EventKind::KeyDown, move |doc, event| {
			if event.key == Some(Key::F(12)) {
				toggles_cb.set(toggles_cb.get() + 1);
				aiden_devtools::toggle(doc);
			}
		});
		Ok(Self { ui, clicks, toggles, go })
	}

	fn extensions<D: Doc>() -> Extensions<D> {
		Extensions::default().with(Devtools::new().shortcut(false))
	}
}

/// A session of [`Lab`] writing shots to `out`.
fn lab(out: &Path) -> Session<Lab> {
	let mut session = Session::<Lab>::new(Vec::new()).expect("a GPU");
	let viewport = Viewport { width: 400.0, height: 300.0, scale: 1.0 };
	session
		.open("lab", out.to_owned(), viewport, false, "")
		.expect("boots");
	session
}

/// Runs control line `line`, which must succeed: its reply.
fn run(session: &mut Session<Lab>, line: &str) -> Option<serde_json::Value> {
	session.control(line).0.expect(line)
}

/// Whether the companion document `devtools` is open.
fn open(session: &mut Session<Lab>) -> bool {
	let open = session.control("target devtools").0.is_ok();
	if open {
		run(session, "target main");
	}
	open
}

/// Presses the devtools' picker button.
const PICK: &str = "click \"[aria-label='Select an element to inspect']\"";

/// Elements of the devtools' overlay in the main document.
fn overlay(session: &mut Session<Lab>) -> usize {
	session
		.app()
		.ui
		.query_all("[data-devtools]")
		.expect("selector")
		.len()
}

#[test]
fn devtools_open_as_a_document_and_close_leaving_the_app_as_it_was() {
	let out = tempfile::tempdir().expect("a temp dir");
	let mut session = lab(out.path());

	run(&mut session, "devtools");
	run(&mut session, "target devtools");
	let shot = run(&mut session, "shot devtools").expect("shot json");
	let png = PathBuf::from(shot["png"].as_str().expect("png path"));
	assert!(png.is_file(), "the devtools document renders");
	// Picking highlights the element under the pointer in the app.
	run(&mut session, PICK);
	run(&mut session, "target main");
	run(&mut session, "hover .go");
	run(&mut session, "wait 50");
	assert!(overlay(&mut session) > 0, "the hovered element is highlighted");

	run(&mut session, "devtools close");
	assert_eq!(overlay(&mut session), 0, "the overlay left with the devtools");
	assert!(session.control("target devtools").0.is_err());
	assert_eq!(
		session.control("devtools later").0,
		Err("devtools: expected open|close, got \"later\"".to_owned())
	);
}

#[test]
fn a_click_while_picking_selects_the_element_instead_of_reaching_the_app() {
	let out = tempfile::tempdir().expect("a temp dir");
	let mut session = lab(out.path());

	run(&mut session, "devtools");
	run(&mut session, "target devtools");
	run(&mut session, PICK);
	run(&mut session, "target main");
	run(&mut session, "click .go");
	assert_eq!(session.app().clicks.get(), 0, "the app never saw the picking click");
	run(&mut session, "click .go");
	assert_eq!(session.app().clicks.get(), 1, "picking ended with the pick");

	// The Elements panel shows the picked element as the selected row.
	run(&mut session, "wait 50");
	run(&mut session, "target devtools");
	let row = run(&mut session, "tree .dt-el-tree [aria-selected=true]").expect("tree json");
	assert_eq!(row["count"], 1, "one selected row: {row}");
	let text = row["nodes"][0]["text"].as_str().unwrap_or_default();
	assert!(text.contains("class=\"go\""), "the picked element is selected: {text}");
	let go = session.app().go;
	assert!(session.app().ui.contains(go), "picking left the element in place");
}

#[test]
fn escape_in_devtools_cancels_the_pick_and_restores_app_clicks() {
	let out = tempfile::tempdir().expect("a temp dir");
	let mut session = lab(out.path());

	run(&mut session, "devtools");
	run(&mut session, "target devtools");
	run(&mut session, PICK);
	run(&mut session, "wait 50");
	run(&mut session, "key Escape");
	run(&mut session, "target main");
	run(&mut session, "click .go");
	assert_eq!(session.app().clicks.get(), 1, "the canceled picker left the click to the app");
}

#[test]
fn an_apps_own_devtools_binding_opens_and_closes_them() {
	let out = tempfile::tempdir().expect("a temp dir");
	let mut session = lab(out.path());

	run(&mut session, "key F12");
	run(&mut session, "wait 20");
	assert_eq!(session.app().toggles.get(), 1, "F12 reached the app's keymap");
	assert!(open(&mut session), "the app's binding opened the devtools");
	run(&mut session, "key F12");
	run(&mut session, "wait 20");
	assert_eq!(session.app().toggles.get(), 2);
	assert!(!open(&mut session), "and closed them");
	assert_eq!(overlay(&mut session), 0);
}
