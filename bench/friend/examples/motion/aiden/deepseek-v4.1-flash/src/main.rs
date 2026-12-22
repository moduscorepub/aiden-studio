//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, NodeId, css, css::Property as P, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

const ROWS: [&str; 4] = [
	"Cloning repository",
	"Installing dependencies",
	"Building",
	"Deploying to edge",
];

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
			display: flex;
			align-items: center;
			justify-content: center;
			background: #fff;
			font-family: Geist;
		}

		.card {
			box-sizing: border-box;
			width: 520px;
			height: 272px;
			padding: 32px;
			border: 1px solid #EAEAEA;
			border-radius: 16px;
			background: #fff;
		}

		.header {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 28px;
		}

		.head-left {
			display: flex;
			align-items: center;
			gap: 12px;
		}

		.mark {
			width: 20px;
			height: 20px;
			flex: none;
		}

		.spinner {
			display: block;
			width: 20px;
			height: 20px;
			animation: spin 800ms linear infinite;
		}

		.done-dot {
			display: none;
			width: 20px;
			height: 20px;
			border-radius: 50%;
			background: #29A383;
		}

		.card.done .spinner {
			display: none;
		}

		.card.done .done-dot {
			display: block;
		}

		.title {
			font-size: 18px;
			line-height: 28px;
			font-weight: 600;
			color: #171717;
		}

		.counter {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			color: #666666;
			text-align: right;
		}

		.track {
			margin-top: 20px;
			width: 454px;
			height: 6px;
			border-radius: 3px;
			background: #EDEDED;
		}

		.fill {
			width: 0;
			height: 6px;
			border-radius: 3px;
			background: #0070F3;
			animation: fill-color 300ms linear 2000ms forwards;
		}

		.rows {
			margin-top: 24px;
		}

		.row {
			display: flex;
			align-items: center;
			height: 32px;
			animation-name: row-in;
			animation-duration: 300ms;
			animation-timing-function: cubic-bezier(0, 0, 0.58, 1);
			animation-delay: calc(var(--i) * 150ms);
			animation-fill-mode: both;
		}

		.dot {
			box-sizing: border-box;
			width: 16px;
			height: 16px;
			flex: none;
			margin-right: 12px;
			border: 2px solid #D4D4D4;
			border-radius: 50%;
			background: transparent;
		}

		.dot.done {
			border-color: transparent;
			background: #29A383;
		}

		.step {
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
			color: #171717;
		}

		@keyframes spin {
			from { transform: rotate(0deg); }
			to { transform: rotate(360deg); }
		}

		@keyframes fill-color {
			from { background-color: #0070F3; }
			to { background-color: #29A383; }
		}

		@keyframes row-in {
			from {
				opacity: 0;
				transform: translateY(8px);
			}
			to {
				opacity: 1;
				transform: translateY(0px);
			}
		}
	});
	let body = ui.body();
	let mut card = NodeId::default();
	let mut title = NodeId::default();
	let mut counter = NodeId::default();
	let mut bar = NodeId::default();
	let mut dots = [NodeId::default(); 4];
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="card" ref={&mut card}>
				<div class="header">
					<div class="head-left">
						<svg class="spinner" viewBox="0 0 20 20" width="20" height="20">
							<circle cx="10" cy="10" r="9" fill="none" stroke="#EAEAEA" stroke-width="2"/>
							<path d="M 3.636 3.636 A 9 9 0 0 1 16.364 3.636" fill="none" stroke="#171717" stroke-width="2"/>
						</svg>
						<i class="done-dot"></i>
						<span class="title" ref={&mut title}>"Deploying web"</span>
					</div>
					<span class="counter" ref={&mut counter}>"0%"</span>
				</div>
				<div class="track">
					<div class="fill" ref={&mut bar}></div>
				</div>
				<div class="rows">
					for (i, row) in ROWS.iter().enumerate(), key = i {
						<div class="row" style:--i={i}>
							<i class="dot" ref={&mut dots[i]}></i>
							<span class="step">{*row}</span>
						</div>
					}
				</div>
			</div>
		</div>
	);
	ui.on_refresh(move |doc| {
		let now = doc.now;
		let p = (now / 2000.0).min(1.0);
		doc.set_text(counter, &format!("{}%", (p * 100.0).round() as i64));
		doc.style(bar).set(P::Width, p * 456.0);
		for (i, dot) in dots.iter().enumerate() {
			doc.toggle_class(*dot, "done", now >= 500.0 * (i + 1) as f64);
		}
		if now >= 2000.0 {
			doc.set_text(title, "Deployed web");
			doc.toggle_class(card, "done", true);
			doc.set_text(counter, "100%");
			doc.style(bar).set(P::Width, 456.0);
			return true;
		}
		false
	});
	Ok(ui)
}
