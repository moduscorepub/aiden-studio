//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, css, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

/// One fixed 1280×800 window.
fn options() -> WindowOptions {
	let size = Size::new(1280.0, 800.0);
	WindowOptions {
		title: "app".into(),
		size,
		min_size: size,
		resizable: false,
		..WindowOptions::default()
	}
}

/// Builds the page: the window shows the document this returns.
#[aiden_window::app(name = "app", id = "dev.app", window = options, harness)]
fn boot(_args: &[String], _mode: Mode) -> Result<Document, String> {
	let mut ui = Document::new();
	ui.fonts
		.add_face_data("Geist", GEIST, (100.0, 900.0), false)
		.map_err(|err| err.to_string())?;
	ui.add_style(css! {
		body {
			margin: 0;
		}

		.app {
			box-sizing: border-box;
			width: 1280px;
			height: 800px;
			padding: 32px;
			background: #fff;
			font-family: Geist;
		}

		.hello {
			margin: 0;
			font-size: 14px;
			font-weight: 400;
			color: #171717;
		}
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<p class="hello">"Hello"</p>
		</div>
	);
	Ok(ui)
}
