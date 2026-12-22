//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, css, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

/// Sidebar navigation: label and whether it is the selected item.
const NAV: [(&str, bool); 6] = [
	("Overview", true),
	("Deployments", false),
	("Analytics", false),
	("Logs", false),
	("Storage", false),
	("Settings", false),
];

/// Sidebar projects: name and dot color class.
const PROJECTS: [(&str, &str); 3] = [("web", "blue"), ("api", "purple"), ("docs", "amber")];

/// Stat cards: label, value, pill text and whether the pill is red.
const STATS: [(&str, &str, &str, bool); 4] = [
	("Requests", "1.28M", "+12.4%", false),
	("Error rate", "0.42%", "-0.08%", false),
	("P95 latency", "184 ms", "+6 ms", true),
	("Bandwidth", "3.6 TB", "+4.1%", false),
];

/// Deployments: project, commit message, status, status dot class, branch, age.
const DEPLOYS: [(&str, &str, &str, &str, &str, &str); 5] = [
	("web", "Bump edge runtime to 4.2", "Ready", "green", "main", "2m ago"),
	("api", "Add per-key rate limits", "Building", "amber", "feat/rate-limits", "9m ago"),
	("docs", "Document webhooks v2", "Ready", "green", "main", "1h ago"),
	("web", "Fix hydration mismatch on /pricing", "Error", "red", "fix/hydration", "3h ago"),
	("api", "Cache JWKS for 10 minutes", "Ready", "green", "main", "5h ago"),
];

/// Usage meters: label, amount, share of the bar and fill color class.
const METERS: [(&str, &str, f32, &str); 3] = [
	("Edge requests", "1.28M / 2M", 0.64, "blue"),
	("Function duration", "412 / 1,000 GB-h", 0.41, "purple"),
	("Image optimizations", "4,710 / 5,000", 0.94, "red"),
];

/// Inner width of the usage card, which the meter bars span.
const METER_WIDTH: f32 = 278.0;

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

		* {
			box-sizing: border-box;
		}

		p {
			margin: 0;
		}

		.app {
			display: flex;
			width: 1280px;
			height: 800px;
			background: #fff;
			font-family: Geist;
			color: #171717;
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
		}

		.blue { background: #0070F3; }
		.purple { background: #7928CA; }
		.amber { background: #F5A623; }
		.green { background: #29A383; }
		.red { background: #E5484D; }

		.dot {
			flex: none;
			width: 8px;
			height: 8px;
			border-radius: 4px;
		}

		/* Sidebar */

		.sidebar {
			display: flex;
			flex-direction: column;
			flex: none;
			width: 240px;
			height: 800px;
			padding: 16px;
			background: #FAFAFA;
			border-right: 1px solid #EAEAEA;
		}

		.workspace {
			display: flex;
			align-items: center;
			height: 36px;
		}

		.tile {
			display: flex;
			align-items: center;
			justify-content: center;
			flex: none;
			width: 28px;
			height: 28px;
			border-radius: 8px;
			background: #171717;
			color: #fff;
			font-weight: 600;
		}

		.who {
			margin-left: 10px;
		}

		.who-name {
			font-weight: 600;
		}

		.who-sub {
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
		}

		.nav {
			display: flex;
			flex-direction: column;
			gap: 2px;
			margin-top: 20px;
		}

		.nav-item {
			display: flex;
			align-items: center;
			height: 32px;
			padding-left: 10px;
			border-radius: 6px;
			color: #666666;
		}

		.nav-item.selected {
			background: #EDEDED;
			color: #171717;
			font-weight: 500;
		}

		.projects-label {
			margin-top: 24px;
			padding-left: 10px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			color: #8F8F8F;
		}

		.projects {
			margin-top: 8px;
		}

		.project {
			display: flex;
			align-items: center;
			gap: 10px;
			height: 32px;
			padding-left: 10px;
			color: #666666;
		}

		.account {
			margin-top: auto;
			padding-top: 16px;
			border-top: 1px solid #EAEAEA;
		}

		.account-row {
			display: flex;
			align-items: center;
			height: 36px;
		}

		.avatar {
			display: flex;
			align-items: center;
			justify-content: center;
			flex: none;
			width: 32px;
			height: 32px;
			border-radius: 16px;
			background: #EBEBEB;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
		}

		.account-name {
			font-size: 13px;
			font-weight: 500;
		}

		/* Main */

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

		.subtitle {
			margin-top: 4px;
			color: #666666;
		}

		.actions {
			display: flex;
			gap: 12px;
		}

		.search {
			display: flex;
			align-items: center;
			width: 240px;
			height: 36px;
			padding-left: 12px;
			background: #fff;
			border: 1px solid #EAEAEA;
			border-radius: 8px;
			color: #8F8F8F;
		}

		.button {
			display: flex;
			align-items: center;
			height: 36px;
			padding: 0 16px;
			border-radius: 8px;
			background: #171717;
			color: #fff;
			font-weight: 500;
		}

		.card {
			background: #fff;
			border: 1px solid #EAEAEA;
			border-radius: 12px;
		}

		.stats {
			display: flex;
			gap: 16px;
			height: 138px;
		}

		.stat {
			display: flex;
			flex-direction: column;
			align-items: flex-start;
			width: 232px;
			height: 138px;
			padding: 20px;
		}

		.stat-label {
			font-size: 13px;
			line-height: 18px;
			color: #666666;
		}

		.stat-value {
			margin-top: 8px;
			font-size: 28px;
			line-height: 36px;
			font-weight: 600;
		}

		.pill {
			display: flex;
			align-items: center;
			margin-top: 12px;
			height: 22px;
			padding: 0 8px;
			border-radius: 11px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			background: #E9F8EE;
			color: #1A7F37;
		}

		.pill.down {
			background: #FDECEC;
			color: #CD2B31;
		}

		.bottom {
			display: flex;
			gap: 16px;
			height: 494px;
		}

		/* Recent deployments */

		.deploys {
			width: 640px;
			height: 494px;
		}

		.card-head {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 64px;
			padding: 0 20px;
		}

		.card-title {
			font-size: 16px;
			line-height: 24px;
			font-weight: 600;
		}

		.view-all {
			font-size: 13px;
			color: #666666;
		}

		.cols {
			display: flex;
			align-items: center;
			height: 36px;
			padding: 0 20px;
			background: #FAFAFA;
			border-top: 1px solid #EAEAEA;
			border-bottom: 1px solid #EAEAEA;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			color: #8F8F8F;
		}

		.row {
			display: flex;
			align-items: center;
			height: 64px;
			box-sizing: content-box;
			padding: 0 20px;
		}

		.row + .row {
			border-top: 1px solid #EAEAEA;
		}

		.c-project { width: 240px; }
		.c-status { width: 130px; }
		.c-branch { width: 148px; }

		.c-age {
			width: 80px;
			text-align: right;
		}

		.row .c-branch {
			font-size: 13px;
			color: #666666;
		}

		.row .c-age {
			font-size: 13px;
			color: #8F8F8F;
		}

		.project-name {
			font-weight: 500;
		}

		.commit {
			margin-top: 2px;
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
		}

		.c-status {
			display: flex;
			align-items: center;
			gap: 8px;
		}

		/* Usage */

		.usage {
			width: 320px;
			height: 494px;
			padding: 20px;
		}

		.usage-head {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 24px;
		}

		.usage-range {
			font-size: 13px;
			color: #8F8F8F;
		}

		.meters {
			display: flex;
			flex-direction: column;
			gap: 20px;
			margin-top: 20px;
		}

		.meter-line {
			display: flex;
			justify-content: space-between;
			font-size: 13px;
		}

		.meter-amount {
			color: #666666;
		}

		.track {
			margin-top: 8px;
			height: 6px;
			border-radius: 3px;
			background: #EDEDED;
		}

		.fill {
			height: 6px;
			border-radius: 3px;
		}

		.divider {
			margin-top: 20px;
			height: 1px;
			background: #EAEAEA;
		}

		.spend {
			display: flex;
			align-items: center;
			justify-content: space-between;
			margin-top: 20px;
			height: 20px;
		}

		.spend-title {
			font-weight: 500;
		}

		.switch {
			display: flex;
			justify-content: flex-end;
			align-items: center;
			width: 36px;
			height: 20px;
			padding: 2px;
			border-radius: 10px;
			background: #0070F3;
		}

		.knob {
			width: 16px;
			height: 16px;
			border-radius: 8px;
			background: #fff;
		}

		.spend-sub {
			margin-top: 4px;
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
		}
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="sidebar">
				<div class="workspace">
					<div class="tile">"A"</div>
					<div class="who">
						<p class="who-name">"Acme Inc"</p>
						<p class="who-sub">"Pro plan"</p>
					</div>
				</div>
				<div class="nav">
					for item in NAV.iter(), key = item.0 {
						<div class="nav-item" class:selected={item.1}>{item.0}</div>
					}
				</div>
				<p class="projects-label">"Projects"</p>
				<div class="projects">
					for project in PROJECTS.iter(), key = project.0 {
						<div class="project">
							<div class={format!("dot {}", project.1)}></div>
							<span>{project.0}</span>
						</div>
					}
				</div>
				<div class="account">
					<div class="account-row">
						<div class="avatar">"MK"</div>
						<div class="who">
							<p class="account-name">"Mira Kowalski"</p>
							<p class="who-sub">"mira@acme.dev"</p>
						</div>
					</div>
				</div>
			</div>
			<div class="main">
				<div class="header">
					<div>
						<p class="title">"Overview"</p>
						<p class="subtitle">"Production traffic for the last 7 days"</p>
					</div>
					<div class="actions">
						<div class="search">"Search projects…"</div>
						<div class="button">"New Project"</div>
					</div>
				</div>
				<div class="stats">
					for stat in STATS.iter(), key = stat.0 {
						<div class="card stat">
							<p class="stat-label">{stat.0}</p>
							<p class="stat-value">{stat.1}</p>
							<div class="pill" class:down={stat.3}>{stat.2}</div>
						</div>
					}
				</div>
				<div class="bottom">
					<div class="card deploys">
						<div class="card-head">
							<p class="card-title">"Recent deployments"</p>
							<p class="view-all">"View all"</p>
						</div>
						<div class="cols">
							<div class="c-project">"Project"</div>
							<div class="c-status">"Status"</div>
							<div class="c-branch">"Branch"</div>
							<div class="c-age">"Age"</div>
						</div>
						for (i, d) in DEPLOYS.iter().enumerate(), key = i {
							<div class="row">
								<div class="c-project">
									<p class="project-name">{d.0}</p>
									<p class="commit">{d.1}</p>
								</div>
								<div class="c-status">
									<div class={format!("dot {}", d.3)}></div>
									<span>{d.2}</span>
								</div>
								<div class="c-branch">{d.4}</div>
								<div class="c-age">{d.5}</div>
							</div>
						}
					</div>
					<div class="card usage">
						<div class="usage-head">
							<p class="card-title">"Usage"</p>
							<p class="usage-range">"Dec 1 – Dec 18"</p>
						</div>
						<div class="meters">
							for meter in METERS.iter(), key = meter.0 {
								<div>
									<div class="meter-line">
										<span>{meter.0}</span>
										<span class="meter-amount">{meter.1}</span>
									</div>
									<div class="track">
										<div class={format!("fill {}", meter.3)} style:width={meter.2 * METER_WIDTH}></div>
									</div>
								</div>
							}
						</div>
						<div class="divider"></div>
						<div class="spend">
							<p class="spend-title">"Spend management"</p>
							<div class="switch"><div class="knob"></div></div>
						</div>
						<p class="spend-sub">"Alerts at 80% of limits"</p>
					</div>
				</div>
			</div>
		</div>
	);
	Ok(ui)
}
