//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, NodeId, css, css::Property as P, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

/// The deployment steps, top to bottom.
const STEPS: [&str; 4] = ["Cloning repository", "Installing dependencies", "Building", "Deploying to edge"];

/// How long the deployment runs, in ms.
const DURATION: f64 = 2000.0;

/// The fill's width at 100%.
const BAR_WIDTH: f64 = 456.0;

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
			display: flex;
			align-items: center;
			justify-content: center;
			width: 1280px;
			height: 800px;
			background: #ffffff;
			font-family: Geist;
		}

		.card {
			box-sizing: border-box;
			width: 520px;
			height: 272px;
			padding: 32px;
			background: #ffffff;
			border: 1px solid #eaeaea;
			border-radius: 16px;
		}

		.header {
			display: flex;
			align-items: center;
			height: 28px;
		}

		.mark {
			box-sizing: border-box;
			flex: none;
			width: 20px;
			height: 20px;
			border: 2px solid #eaeaea;
			border-top-color: #171717;
			border-radius: 50%;
			animation: spin 800ms linear infinite;
		}

		.mark.done {
			border: none;
			background: #29a383;
			animation: none;
		}

		@keyframes spin {
			from { transform: rotate(0deg); }
			to { transform: rotate(360deg); }
		}

		.title {
			margin-left: 12px;
			font-size: 18px;
			line-height: 28px;
			font-weight: 600;
			color: #171717;
		}

		.counter {
			margin-left: auto;
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			color: #666666;
		}

		.track {
			height: 6px;
			margin-top: 20px;
			margin-bottom: 24px;
			background: #ededed;
			border-radius: 3px;
		}

		.fill {
			width: 0px;
			height: 6px;
			border-radius: 3px;
			background: #0070f3;
			animation: finish 300ms linear 2000ms both;
		}

		@keyframes finish {
			from { background: #0070f3; }
			to { background: #29a383; }
		}

		.row {
			display: flex;
			align-items: center;
			height: 32px;
			animation: enter 300ms ease-out both;
			animation-delay: calc(var(--i) * 150ms);
		}

		@keyframes enter {
			from { opacity: 0; transform: translateY(8px); }
			to { opacity: 1; transform: translateY(0px); }
		}

		.dot {
			box-sizing: border-box;
			flex: none;
			width: 16px;
			height: 16px;
			border: 2px solid #d4d4d4;
			border-radius: 50%;
		}

		.dot.done {
			border: none;
			background: #29a383;
		}

		.step {
			margin-left: 12px;
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
			color: #171717;
		}
	});
	let body = ui.body();
	let mut mark = NodeId::default();
	let mut title = NodeId::default();
	let mut counter = NodeId::default();
	let mut fill = NodeId::default();
	let mut dots = [NodeId::default(); STEPS.len()];
	let [dot0, dot1, dot2, dot3] = &mut dots;
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="card">
				<div class="header">
					<div ref={&mut mark} class="mark"></div>
					<span ref={&mut title} class="title">"Deploying web"</span>
					<span ref={&mut counter} class="counter">"0%"</span>
				</div>
				<div class="track">
					<div ref={&mut fill} class="fill"></div>
				</div>
				<div class="row" style:--i={0}>
					<div ref={dot0} class="dot"></div>
					<span class="step">{STEPS[0]}</span>
				</div>
				<div class="row" style:--i={1}>
					<div ref={dot1} class="dot"></div>
					<span class="step">{STEPS[1]}</span>
				</div>
				<div class="row" style:--i={2}>
					<div ref={dot2} class="dot"></div>
					<span class="step">{STEPS[2]}</span>
				</div>
				<div class="row" style:--i={3}>
					<div ref={dot3} class="dot"></div>
					<span class="step">{STEPS[3]}</span>
				</div>
			</div>
		</div>
	);
	ui.on_refresh(move |doc| {
		let t = doc.now;
		let p = (t / DURATION).min(1.0);
		// p × 100 = t / 20 until done; dividing directly keeps halves exact.
		doc.set_text(counter, &format!("{}%", (t.min(DURATION) / 20.0).round()));
		doc.style(fill).set(P::Width, p * BAR_WIDTH);
		for (i, &dot) in dots.iter().enumerate() {
			doc.toggle_class(dot, "done", t >= 500.0 * (i + 1) as f64);
		}
		let done = t >= DURATION;
		doc.toggle_class(mark, "done", done);
		doc.set_text(title, if done { "Deployed web" } else { "Deploying web" });
		done
	});
	Ok(ui)
}
