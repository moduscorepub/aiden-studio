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

const NAV: [&str; 6] = ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"];

struct Deployment {
	project: &'static str,
	commit: &'static str,
	status: &'static str,
	status_class: &'static str,
	branch: &'static str,
	age: &'static str,
}

const DEPLOYMENTS: [Deployment; 5] = [
	Deployment {
		project: "web",
		commit: "Bump edge runtime to 4.2",
		status: "Ready",
		status_class: "green",
		branch: "main",
		age: "2m ago",
	},
	Deployment {
		project: "api",
		commit: "Add per-key rate limits",
		status: "Building",
		status_class: "amber",
		branch: "feat/rate-limits",
		age: "9m ago",
	},
	Deployment {
		project: "docs",
		commit: "Document webhooks v2",
		status: "Ready",
		status_class: "green",
		branch: "main",
		age: "1h ago",
	},
	Deployment {
		project: "web",
		commit: "Fix hydration mismatch on /pricing",
		status: "Error",
		status_class: "red",
		branch: "fix/hydration",
		age: "3h ago",
	},
	Deployment {
		project: "api",
		commit: "Cache JWKS for 10 minutes",
		status: "Ready",
		status_class: "green",
		branch: "main",
		age: "5h ago",
	},
];

const PROJECTS: [(&str, &str); 3] = [("web", "blue"), ("api", "purple"), ("docs", "amber")];

/// Builds the page: the window shows the document this returns.
#[aiden_window::app(name = "app", id = "dev.app", window = options, harness)]
fn boot(_args: &[String], _mode: Mode) -> Result<Document, String> {
	let mut ui = Document::new();
	ui.fonts
		.add_face_data("Geist", GEIST, (100.0, 900.0), false)
		.map_err(|err| err.to_string())?;
	ui.add_style(css! {
		* {
			box-sizing: border-box;
		}

		body {
			margin: 0;
		}

		p, h1 {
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

		/* Sidebar */
		.sidebar {
			display: flex;
			flex-direction: column;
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

		.logo {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 28px;
			height: 28px;
			border-radius: 8px;
			background: #171717;
			color: #fff;
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
			flex-shrink: 0;
		}

		.workspace-text {
			margin-left: 10px;
			display: flex;
			flex-direction: column;
		}

		.workspace-name {
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
			color: #171717;
		}

		.workspace-plan {
			font-size: 12px;
			line-height: 16px;
			font-weight: 400;
			color: #8F8F8F;
		}

		.nav {
			margin-top: 20px;
			display: flex;
			flex-direction: column;
			gap: 2px;
		}

		.nav-item {
			height: 32px;
			padding-left: 10px;
			border-radius: 6px;
			display: flex;
			align-items: center;
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
			color: #666666;
		}

		.nav-item.selected {
			background: #EDEDED;
			color: #171717;
			font-weight: 500;
		}

		.projects {
			margin-top: 24px;
		}

		.section-label {
			height: 16px;
			padding-left: 10px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
			color: #8F8F8F;
		}

		.project-list {
			margin-top: 8px;
			display: flex;
			flex-direction: column;
		}

		.project-row {
			display: flex;
			align-items: center;
			height: 32px;
			padding-left: 10px;
			font-size: 14px;
			line-height: 20px;
			color: #666666;
		}

		.dot {
			display: block;
			width: 8px;
			height: 8px;
			border-radius: 50%;
			flex-shrink: 0;
		}

		.project-row .dot {
			margin-right: 10px;
		}

		.blue { background: #0070F3; }
		.purple { background: #7928CA; }
		.amber { background: #F5A623; }
		.green { background: #29A383; }
		.red { background: #E5484D; }

		.account {
			margin-top: auto;
			border-top: 1px solid #EAEAEA;
			padding-top: 16px;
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
			width: 32px;
			height: 32px;
			border-radius: 50%;
			background: #EBEBEB;
			color: #171717;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
			flex-shrink: 0;
		}

		.account-text {
			margin-left: 10px;
			display: flex;
			flex-direction: column;
		}

		.account-name {
			font-size: 13px;
			line-height: 20px;
			font-weight: 500;
			color: #171717;
		}

		.account-email {
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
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
			flex-shrink: 0;
		}

		.title {
			font-size: 24px;
			line-height: 32px;
			font-weight: 600;
			color: #171717;
		}

		.subtitle {
			margin-top: 4px;
			font-size: 14px;
			line-height: 20px;
			color: #666666;
		}

		.header-right {
			display: flex;
			align-items: center;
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
			font-size: 14px;
			line-height: 20px;
			color: #8F8F8F;
		}

		.new-project {
			display: flex;
			align-items: center;
			height: 36px;
			padding: 0 16px;
			background: #171717;
			border-radius: 8px;
			color: #fff;
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			white-space: nowrap;
		}

		.stats {
			display: flex;
			gap: 16px;
			height: 138px;
			flex-shrink: 0;
		}

		.stat-card {
			display: flex;
			flex-direction: column;
			align-items: flex-start;
			width: 232px;
			height: 138px;
			padding: 20px;
			background: #fff;
			border: 1px solid #EAEAEA;
			border-radius: 12px;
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
			color: #171717;
		}

		.pill {
			margin-top: 12px;
			display: flex;
			align-items: center;
			height: 22px;
			padding: 0 8px;
			border-radius: 11px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 500;
		}

		.pill.green { background: #E9F8EE; color: #1A7F37; }
		.pill.red { background: #FDECEC; color: #CD2B31; }

		.bottom {
			display: flex;
			gap: 16px;
			height: 494px;
		}

		.card {
			background: #fff;
			border: 1px solid #EAEAEA;
			border-radius: 12px;
		}

		.deployments {
			width: 640px;
			height: 494px;
			display: flex;
			flex-direction: column;
		}

		.card-header {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 64px;
			padding: 0 20px;
			flex-shrink: 0;
		}

		.card-title {
			font-size: 16px;
			line-height: 24px;
			font-weight: 600;
			color: #171717;
		}

		.view-all {
			font-size: 13px;
			line-height: 20px;
			color: #666666;
		}

		.table-head {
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
			flex-shrink: 0;
		}

		.table-row {
			display: flex;
			align-items: center;
			height: 65px;
			padding: 0 20px;
			border-bottom: 1px solid #EAEAEA;
			flex-shrink: 0;
		}

		.table-row:last-child {
			height: 64px;
			border-bottom: none;
		}

		.col-project { width: 240px; }
		.col-status { width: 130px; }
		.col-branch { width: 148px; }
		.col-age { width: 80px; text-align: right; }

		.cell-project {
			display: flex;
			flex-direction: column;
			gap: 2px;
		}

		.project-name {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			color: #171717;
		}

		.commit {
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
		}

		.cell-status {
			display: flex;
			align-items: center;
		}

		.cell-status .dot {
			margin-right: 8px;
		}

		.status-text {
			font-size: 14px;
			line-height: 20px;
			color: #171717;
		}

		.cell-branch {
			font-size: 13px;
			line-height: 20px;
			color: #666666;
		}

		.cell-age {
			font-size: 13px;
			line-height: 20px;
			color: #8F8F8F;
		}

		.usage {
			width: 320px;
			height: 494px;
			padding: 20px;
			display: flex;
			flex-direction: column;
		}

		.usage-header {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 24px;
			flex-shrink: 0;
		}

		.usage-range {
			font-size: 13px;
			line-height: 20px;
			color: #8F8F8F;
		}

		.meters {
			margin-top: 20px;
			display: flex;
			flex-direction: column;
			gap: 20px;
		}

		.meter-label-row {
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 20px;
			font-size: 13px;
			line-height: 20px;
		}

		.meter-name { color: #171717; }
		.meter-amount { color: #666666; }

		.meter-track {
			margin-top: 8px;
			height: 6px;
			border-radius: 3px;
			background: #EDEDED;
		}

		.meter-fill {
			height: 6px;
			border-radius: 3px;
		}

		.fill-blue { width: 64%; background: #0070F3; }
		.fill-purple { width: 41%; background: #7928CA; }
		.fill-red { width: 94%; background: #E5484D; }

		.usage-divider {
			margin-top: 20px;
			height: 1px;
			background: #EAEAEA;
		}

		.spend-row {
			margin-top: 20px;
			display: flex;
			align-items: center;
			justify-content: space-between;
			height: 20px;
		}

		.spend-title {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
			color: #171717;
		}

		.switch {
			position: relative;
			width: 36px;
			height: 20px;
			border-radius: 10px;
			background: #0070F3;
			flex-shrink: 0;
		}

		.switch-knob {
			position: absolute;
			top: 2px;
			right: 2px;
			width: 16px;
			height: 16px;
			border-radius: 50%;
			background: #fff;
		}

		.spend-note {
			margin-top: 4px;
			font-size: 12px;
			line-height: 16px;
			color: #8F8F8F;
		}
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<aside class="sidebar">
				<div class="workspace">
					<div class="logo">"A"</div>
					<div class="workspace-text">
						<p class="workspace-name">"Acme Inc"</p>
						<p class="workspace-plan">"Pro plan"</p>
					</div>
				</div>
				<nav class="nav">
					for (i, item) in NAV.iter().enumerate(), key = i {
						<div class:selected={i == 0} class="nav-item">{*item}</div>
					}
				</nav>
				<div class="projects">
					<p class="section-label">"Projects"</p>
					<div class="project-list">
						for (i, (name, color)) in PROJECTS.iter().enumerate(), key = i {
							<div class="project-row">
								<span
									class="dot"
									class:blue={*color == "blue"}
									class:purple={*color == "purple"}
									class:amber={*color == "amber"}
								></span>
								{*name}
							</div>
						}
					</div>
				</div>
				<div class="account">
					<div class="account-row">
						<div class="avatar">"MK"</div>
						<div class="account-text">
							<p class="account-name">"Mira Kowalski"</p>
							<p class="account-email">"mira@acme.dev"</p>
						</div>
					</div>
				</div>
			</aside>
			<main class="main">
				<header class="header">
					<div>
						<h1 class="title">"Overview"</h1>
						<p class="subtitle">"Production traffic for the last 7 days"</p>
					</div>
					<div class="header-right">
						<div class="search">"Search projects…"</div>
						<div class="new-project">"New Project"</div>
					</div>
				</header>
				<div class="stats">
					<div class="stat-card">
						<p class="stat-label">"Requests"</p>
						<p class="stat-value">"1.28M"</p>
						<div class="pill green">"+12.4%"</div>
					</div>
					<div class="stat-card">
						<p class="stat-label">"Error rate"</p>
						<p class="stat-value">"0.42%"</p>
						<div class="pill green">"-0.08%"</div>
					</div>
					<div class="stat-card">
						<p class="stat-label">"P95 latency"</p>
						<p class="stat-value">"184 ms"</p>
						<div class="pill red">"+6 ms"</div>
					</div>
					<div class="stat-card">
						<p class="stat-label">"Bandwidth"</p>
						<p class="stat-value">"3.6 TB"</p>
						<div class="pill green">"+4.1%"</div>
					</div>
				</div>
				<div class="bottom">
					<section class="card deployments">
						<div class="card-header">
							<p class="card-title">"Recent deployments"</p>
							<p class="view-all">"View all"</p>
						</div>
						<div class="table-head">
							<div class="col-project">"Project"</div>
							<div class="col-status">"Status"</div>
							<div class="col-branch">"Branch"</div>
							<div class="col-age">"Age"</div>
						</div>
						for row in DEPLOYMENTS.iter(), key = row.project.to_string() + row.age {
							<div class="table-row">
								<div class="col-project cell-project">
									<p class="project-name">{row.project}</p>
									<p class="commit">{row.commit}</p>
								</div>
								<div class="col-status cell-status">
									<span
										class="dot"
										class:green={row.status_class == "green"}
										class:amber={row.status_class == "amber"}
										class:red={row.status_class == "red"}
									></span>
									<p class="status-text">{row.status}</p>
								</div>
								<div class="col-branch cell-branch">{row.branch}</div>
								<div class="col-age cell-age">{row.age}</div>
							</div>
						}
					</section>
					<section class="card usage">
						<div class="usage-header">
							<p class="card-title">"Usage"</p>
							<p class="usage-range">"Dec 1 – Dec 18"</p>
						</div>
						<div class="meters">
							<div class="meter">
								<div class="meter-label-row">
									<p class="meter-name">"Edge requests"</p>
									<p class="meter-amount">"1.28M / 2M"</p>
								</div>
								<div class="meter-track"><div class="meter-fill fill-blue"></div></div>
							</div>
							<div class="meter">
								<div class="meter-label-row">
									<p class="meter-name">"Function duration"</p>
									<p class="meter-amount">"412 / 1,000 GB-h"</p>
								</div>
								<div class="meter-track"><div class="meter-fill fill-purple"></div></div>
							</div>
							<div class="meter">
								<div class="meter-label-row">
									<p class="meter-name">"Image optimizations"</p>
									<p class="meter-amount">"4,710 / 5,000"</p>
								</div>
								<div class="meter-track"><div class="meter-fill fill-red"></div></div>
							</div>
						</div>
						<div class="usage-divider"></div>
						<div class="spend-row">
							<p class="spend-title">"Spend management"</p>
							<div class="switch"><div class="switch-knob"></div></div>
						</div>
						<p class="spend-note">"Alerts at 80% of limits"</p>
					</section>
				</div>
			</main>
		</div>
	);
	Ok(ui)
}
