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
		* {
			margin: 0;
			box-sizing: border-box;
		}
		body {
			margin: 0;
		}
		.app {
			display: flex;
			width: 1280px;
			height: 800px;
			background: #fff;
			font-family: Geist;
			color: #171717;
		}
		.side {
			display: flex;
			flex-direction: column;
			width: 240px;
			height: 800px;
			padding: 16px;
			background: #fafafa;
			border-right: 1px solid #eaeaea;
		}
		.ws {
			display: flex;
			align-items: center;
			height: 36px;
		}
		.tile {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 28px;
			height: 28px;
			margin-right: 10px;
			border-radius: 8px;
			background: #171717;
			color: #fff;
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
		}
		.wsname {
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
		}
		.wsplan {
			font-size: 12px;
			line-height: 16px;
			color: #8f8f8f;
		}
		.nav {
			margin-top: 20px;
			display: flex;
			flex-direction: column;
			gap: 2px;
		}
		.item {
			height: 32px;
			padding-left: 10px;
			border-radius: 6px;
			font-size: 14px;
			line-height: 32px;
			font-weight: 400;
			color: #666;
		}
		.item.sel {
			background: #ededed;
			color: #171717;
			font-weight: 500;
		}
		.plabel {
			margin-top: 24px;
			margin-bottom: 8px;
			padding-left: 10px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			color: #8f8f8f;
		}
		.proj {
			display: flex;
			align-items: center;
			height: 32px;
			padding-left: 10px;
			font-size: 14px;
			line-height: 20px;
			color: #666;
		}
		.dot {
			width: 8px;
			height: 8px;
			margin-right: 10px;
			border-radius: 4px;
		}
		.blue { background: #0070f3; }
		.purple { background: #7928ca; }
		.amber { background: #f5a623; }
		.green { background: #29a383; }
		.red { background: #e5484d; }
		.account {
			margin-top: auto;
			padding-top: 16px;
			border-top: 1px solid #eaeaea;
			display: flex;
			align-items: center;
			height: 36px;
			box-sizing: content-box;
		}
		.avatar {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 32px;
			height: 32px;
			margin-right: 10px;
			border-radius: 16px;
			background: #ebebeb;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
		}
		.uname {
			font-size: 13px;
			line-height: 20px;
			font-weight: 500;
		}
		.umail {
			font-size: 12px;
			line-height: 16px;
			color: #8f8f8f;
		}
		.main {
			display: flex;
			flex-direction: column;
			gap: 24px;
			width: 1040px;
			height: 800px;
			padding: 32px;
		}
		.header {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 56px;
		}
		.title {
			font-size: 24px;
			line-height: 32px;
			font-weight: 600;
		}
		.sub {
			margin-top: 4px;
			font-size: 14px;
			line-height: 20px;
			color: #666;
		}
		.tools {
			display: flex;
			align-items: center;
			gap: 12px;
		}
		.search {
			display: flex;
			align-items: center;
			width: 240px;
			height: 36px;
			padding-left: 11px;
			border: 1px solid #eaeaea;
			border-radius: 8px;
			background: #fff;
			font-size: 14px;
			line-height: 20px;
			color: #8f8f8f;
		}
		.btn {
			display: flex;
			align-items: center;
			height: 36px;
			padding: 0 16px;
			border-radius: 8px;
			background: #171717;
			color: #fff;
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
		}
		.stats {
			display: flex;
			gap: 16px;
			height: 138px;
		}
		.card {
			background: #fff;
			border: 1px solid #eaeaea;
			border-radius: 12px;
		}
		.stat {
			display: flex;
			flex-direction: column;
			align-items: flex-start;
			width: 232px;
			height: 138px;
			padding: 20px;
		}
		.slabel {
			font-size: 13px;
			line-height: 18px;
			color: #666;
		}
		.svalue {
			margin-top: 8px;
			font-size: 28px;
			line-height: 36px;
			font-weight: 600;
		}
		.pill {
			display: flex;
			align-items: center;
			height: 22px;
			margin-top: 12px;
			padding: 0 8px;
			border-radius: 11px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
		}
		.pill.up { background: #e9f8ee; color: #1a7f37; }
		.pill.down { background: #fdecec; color: #cd2b31; }
		.bottom {
			display: flex;
			gap: 16px;
			height: 494px;
		}
		.deploys {
			width: 640px;
			height: 494px;
		}
		.dhead {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 64px;
			padding: 0 20px;
		}
		.h2 {
			font-size: 16px;
			line-height: 24px;
			font-weight: 600;
		}
		.viewall {
			font-size: 13px;
			line-height: 20px;
			color: #666;
		}
		.cols {
			display: flex;
			align-items: center;
			height: 36px;
			padding: 0 20px;
			background: #fafafa;
			border-top: 1px solid #eaeaea;
			border-bottom: 1px solid #eaeaea;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			color: #8f8f8f;
		}
		.c1 { width: 240px; }
		.c2 { width: 130px; display: flex; align-items: center; }
		.c3 { width: 148px; }
		.c4 { width: 80px; text-align: right; }
		.drow {
			display: flex;
			align-items: center;
			height: 64px;
			padding: 0 20px;
		}
		.drow.sep {
			height: 65px;
			border-top: 1px solid #eaeaea;
		}
		.pname {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
		}
		.commit {
			margin-top: 2px;
			font-size: 12px;
			line-height: 16px;
			color: #8f8f8f;
		}
		.status {
			font-size: 14px;
			line-height: 20px;
			color: #171717;
		}
		.status .dot {
			margin-right: 8px;
		}
		.drow .c3 {
			font-size: 13px;
			line-height: 20px;
			color: #666;
		}
		.drow .c4 {
			font-size: 13px;
			line-height: 20px;
			color: #8f8f8f;
		}
		.usage {
			width: 320px;
			height: 494px;
			padding: 20px;
		}
		.uhead {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 24px;
		}
		.range {
			font-size: 13px;
			line-height: 20px;
			color: #8f8f8f;
		}
		.meters {
			margin-top: 20px;
			display: flex;
			flex-direction: column;
			gap: 20px;
		}
		.mline {
			display: flex;
			justify-content: space-between;
			height: 20px;
			font-size: 13px;
			line-height: 20px;
		}
		.mamt {
			color: #666;
		}
		.track {
			height: 6px;
			margin-top: 8px;
			border-radius: 3px;
			background: #ededed;
		}
		.fill {
			height: 6px;
			border-radius: 3px;
		}
		.w64 { width: 64%; }
		.w41 { width: 41%; }
		.w94 { width: 94%; }
		.spend {
			margin-top: 20px;
			padding-top: 20px;
			border-top: 1px solid #eaeaea;
		}
		.srow {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 20px;
		}
		.sname {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
		}
		.switch {
			position: relative;
			width: 36px;
			height: 20px;
			border-radius: 10px;
			background: #0070f3;
		}
		.knob {
			position: absolute;
			top: 2px;
			left: 18px;
			width: 16px;
			height: 16px;
			border-radius: 8px;
			background: #fff;
		}
		.alerts {
			margin-top: 4px;
			font-size: 12px;
			line-height: 16px;
			color: #8f8f8f;
		}
	});
	let nav = ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"];
	let projects = [("web", "blue"), ("api", "purple"), ("docs", "amber")];
	let stats = [
		("Requests", "1.28M", "+12.4%", true),
		("Error rate", "0.42%", "-0.08%", true),
		("P95 latency", "184 ms", "+6 ms", false),
		("Bandwidth", "3.6 TB", "+4.1%", true),
	];
	let rows = [
		("web", "Bump edge runtime to 4.2", "Ready", "main", "2m ago"),
		("api", "Add per-key rate limits", "Building", "feat/rate-limits", "9m ago"),
		("docs", "Document webhooks v2", "Ready", "main", "1h ago"),
		("web", "Fix hydration mismatch on /pricing", "Error", "fix/hydration", "3h ago"),
		("api", "Cache JWKS for 10 minutes", "Ready", "main", "5h ago"),
	];
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="side">
				<div class="ws">
					<div class="tile">"A"</div>
					<div>
						<div class="wsname">"Acme Inc"</div>
						<div class="wsplan">"Pro plan"</div>
					</div>
				</div>
				<div class="nav">
					for (i, name) in nav.iter().enumerate(), key = i {
						<div class="item" class:sel={i == 0}>{*name}</div>
					}
				</div>
				<div class="plabel">"Projects"</div>
				for (i, p) in projects.iter().enumerate(), key = i {
					<div class="proj">
						<div class="dot" class:blue={p.1 == "blue"} class:purple={p.1 == "purple"} class:amber={p.1 == "amber"}></div>
						{p.0}
					</div>
				}
				<div class="account">
					<div class="avatar">"MK"</div>
					<div>
						<div class="uname">"Mira Kowalski"</div>
						<div class="umail">"mira@acme.dev"</div>
					</div>
				</div>
			</div>
			<div class="main">
				<div class="header">
					<div>
						<div class="title">"Overview"</div>
						<div class="sub">"Production traffic for the last 7 days"</div>
					</div>
					<div class="tools">
						<div class="search">"Search projects…"</div>
						<div class="btn">"New Project"</div>
					</div>
				</div>
				<div class="stats">
					for (i, s) in stats.iter().enumerate(), key = i {
						<div class="card stat">
							<div class="slabel">{s.0}</div>
							<div class="svalue">{s.1}</div>
							<div class="pill" class:up={s.3} class:down={!s.3}>{s.2}</div>
						</div>
					}
				</div>
				<div class="bottom">
					<div class="card deploys">
						<div class="dhead">
							<div class="h2">"Recent deployments"</div>
							<div class="viewall">"View all"</div>
						</div>
						<div class="cols">
							<div class="c1">"Project"</div>
							<div class="c2">"Status"</div>
							<div class="c3">"Branch"</div>
							<div class="c4">"Age"</div>
						</div>
						for (i, r) in rows.iter().enumerate(), key = i {
							<div class="drow" class:sep={i > 0}>
								<div class="c1">
									<div class="pname">{r.0}</div>
									<div class="commit">{r.1}</div>
								</div>
								<div class="c2 status">
									<div class="dot" class:green={r.2 == "Ready"} class:amber={r.2 == "Building"} class:red={r.2 == "Error"}></div>
									{r.2}
								</div>
								<div class="c3">{r.3}</div>
								<div class="c4">{r.4}</div>
							</div>
						}
					</div>
					<div class="card usage">
						<div class="uhead">
							<div class="h2">"Usage"</div>
							<div class="range">"Dec 1 – Dec 18"</div>
						</div>
						<div class="meters">
							<div>
								<div class="mline"><span>"Edge requests"</span><span class="mamt">"1.28M / 2M"</span></div>
								<div class="track"><div class="fill w64 blue"></div></div>
							</div>
							<div>
								<div class="mline"><span>"Function duration"</span><span class="mamt">"412 / 1,000 GB-h"</span></div>
								<div class="track"><div class="fill w41 purple"></div></div>
							</div>
							<div>
								<div class="mline"><span>"Image optimizations"</span><span class="mamt">"4,710 / 5,000"</span></div>
								<div class="track"><div class="fill w94 red"></div></div>
							</div>
						</div>
						<div class="spend">
							<div class="srow">
								<div class="sname">"Spend management"</div>
								<div class="switch"><div class="knob"></div></div>
							</div>
							<div class="alerts">"Alerts at 80% of limits"</div>
						</div>
					</div>
				</div>
			</div>
		</div>
	);
	Ok(ui)
}
