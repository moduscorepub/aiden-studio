//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, NodeId, css, css::Property as P, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

const STEPS: [&str; 4] = ["Cloning repository", "Installing dependencies", "Building", "Deploying to edge"];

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
			background: #fff;
			font-family: Geist;
			display: flex;
			align-items: center;
			justify-content: center;
		}

		.card {
			box-sizing: border-box;
			width: 520px;
			height: 272px;
			padding: 32px;
			background: #fff;
			border: 1px solid #eaeaea;
			border-radius: 16px;
		}

		.header {
			height: 28px;
			display: flex;
			align-items: center;
		}

		.mark {
			box-sizing: border-box;
			width: 20px;
			height: 20px;
			margin-right: 12px;
			border-radius: 10px;
			border: 2px solid #eaeaea;
			border-top-color: #171717;
			animation: spin 800ms linear infinite;
		}

		.mark.done {
			animation: none;
			border-color: #29a383;
			background: #29a383;
		}

		.title {
			margin: 0;
			font-size: 18px;
			line-height: 28px;
			font-weight: 600;
			color: #171717;
		}

		.counter {
			margin: 0 0 0 auto;
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			color: #666666;
		}

		.track {
			margin-top: 20px;
			height: 6px;
			border-radius: 3px;
			background: #ededed;
		}

		.fill {
			width: 0px;
			height: 6px;
			border-radius: 3px;
			background: #0070f3;
			animation: fillcolor 300ms linear 2000ms both;
		}

		.rows {
			margin-top: 24px;
		}

		.row {
			box-sizing: border-box;
			height: 32px;
			margin: 0;
			display: flex;
			align-items: center;
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
			color: #171717;
			animation: enter 300ms cubic-bezier(0, 0, 0.58, 1) calc(var(--i) * 150ms) both;
		}

		.dot {
			box-sizing: border-box;
			width: 16px;
			height: 16px;
			margin-right: 12px;
			border-radius: 8px;
			border: 2px solid #d4d4d4;
			background: #fff;
			animation: complete 1ms steps(1, end) calc((var(--i) + 1) * 500ms) both;
		}

		@keyframes spin {
			from { transform: rotate(0deg); }
			to { transform: rotate(360deg); }
		}

		@keyframes fillcolor {
			from { background: #0070f3; }
			to { background: #29a383; }
		}

		@keyframes enter {
			from { opacity: 0; transform: translateY(8px); }
			to { opacity: 1; transform: translateY(0px); }
		}

		@keyframes complete {
			from { border-color: #d4d4d4; background: #fff; }
			to { border-color: #29a383; background: #29a383; }
		}
	});
	let body = ui.body();
	let (mut mark, mut title, mut counter, mut fill) =
		(NodeId::default(), NodeId::default(), NodeId::default(), NodeId::default());
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="card">
				<div class="header">
					<i ref={&mut mark} class="mark"></i>
					<p ref={&mut title} class="title">"Deploying web"</p>
					<p ref={&mut counter} class="counter">"0%"</p>
				</div>
				<div class="track"><div ref={&mut fill} class="fill"></div></div>
				<div class="rows">
					for (i, text) in STEPS.iter().enumerate(), key = *text {
						<p class="row" style:--i={i}><i class="dot"></i>{*text}</p>
					}
				</div>
			</div>
		</div>
	);
	ui.on_refresh(move |doc| {
		let p = (doc.now / 2000.0).min(1.0);
		let done = doc.now >= 2000.0;
		doc.set_text(counter, &format!("{}%", (p * 100.0).round()));
		doc.style(fill).set(P::Width, p * 456.0);
		doc.toggle_class(mark, "done", done);
		doc.set_text(title, if done { "Deployed web" } else { "Deploying web" });
		done && doc.now >= 2300.0
	});
	Ok(ui)
}
