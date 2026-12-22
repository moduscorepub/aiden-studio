//! The web views' words in a headless session: `webview` plays a page's
//! reports to the element with the web view, and `stats` lists the slots.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use serde_json::json;
use aiden_harness::{Harness, Session, Viewport, scenario::NoWorld};
use aiden_ui::{Document, EventKind, Tag};
use aiden_webview::{WebDocument as _, WebEvent, WebViews};
use aiden_window::{App, Doc, Extensions, Mode};

/// A document with a web view on `.page` in `.frame`, logging the reports
/// `.frame` hears.
struct Page {
	/// The UI.
	ui:  Document,
	/// Reports as `.frame` hears them.
	log: Rc<RefCell<Vec<WebEvent>>>,
}

impl Doc for Page {
	fn ui(&mut self) -> &mut Document {
		&mut self.ui
	}
}

impl Harness for Page {
	type World = NoWorld<Self>;
}

impl App for Page {
	const ID: &'static str = "com.example.page";
	const NAME: &'static str = "page";

	fn window() -> aiden_window::WindowOptions {
		aiden_window::WindowOptions::default()
	}

	fn boot(_: &[String], _: Mode) -> Result<Self, String> {
		let mut ui = Document::new();
		#[expect(clippy::literal_string_with_formatting_args, reason = "test CSS contains braces")]
		ui.add_sheet("page.css", "body{margin:0}.page{height:80px}");
		let body = ui.body();
		let mut div = |parent, class: &str| {
			let node = ui.create(Tag::Div);
			ui.append(parent, node);
			ui.add_class(node, class);
			node
		};
		let frame = div(body, "frame");
		let (page, _plain) = (div(frame, "page"), div(frame, "plain"));
		ui.embed_web(page, "https://example.com/");
		let log: Rc<RefCell<Vec<WebEvent>>> = Rc::default();
		let sink = Rc::clone(&log);
		ui.on(frame, EventKind::Native, move |_, event| {
			sink.borrow_mut().extend(WebEvent::of(event).cloned());
		});
		Ok(Self { ui, log })
	}

	fn extensions<D: Doc>() -> Extensions<D> {
		Extensions::default().with(WebViews::default())
	}
}

#[test]
fn webview_command_reports_to_the_element_with_the_web_view() {
	let mut session = Session::<Page>::new(Vec::new()).expect("a GPU");
	let viewport = Viewport { width: 400.0, height: 300.0, scale: 1.0 };
	session
		.open("webview", PathBuf::new(), viewport, false, "")
		.expect("boots");
	let mut run = |line: &str| session.control(line).0;

	assert_eq!(
		run("webview .plain title x"),
		Err("no element matching `.plain` has a web view".to_owned())
	);
	run("webview \".frame div\" title \"Example Domain\"").expect("the page's title");
	run("webview .page loading 1").expect("loaded");
	assert_eq!(
		run("webcall .page {\"op\":\"pdf\"}"),
		Err("a headless session shows no pages".to_owned())
	);
	let views = run("stats").expect("stats").expect("json")["webviews"].clone();
	assert_eq!(
		views,
		json!([{
			"element": "div.frame>div.page",
			"url": "https://example.com/",
			"title": "Example Domain",
			"hidden": false,
			"focused": false,
			"box": [0.0, 0.0, 400.0, 80.0],
			"order": 0,
			"radius": [0.0, 0.0, 0.0, 0.0],
			"clip": null,
			"alpha": 1.0,
			"interactive": true,
			"wheel": true,
			"scrollbars": true,
			"transform": null,
			"zoom": 1.0,
			"pageZoom": 1.0,
			"tilted": false,
			"holes": [],
			"occluders": [],
			"frozen": false,
			"standIn": false,
			"covered": false,
			"inScene": false,
		}])
	);
	drop(run);
	assert_eq!(&*session.app().log.borrow(), &[
		WebEvent::Title("Example Domain".to_owned()),
		WebEvent::Progress(1.0),
	]);
}
