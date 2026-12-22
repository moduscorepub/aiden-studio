use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use gpui::{
	App, Bounds, Context, FontWeight, HeadlessAppContext, Rgba, Window, WindowBounds,
	WindowOptions, div, prelude::*, px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

const INK: u32 = 0x171717;
const INK_2: u32 = 0x666666;
const INK_3: u32 = 0x8f8f8f;
const LINE: u32 = 0xeaeaea;
const PLATE: u32 = 0xededed;
const WASH: u32 = 0xfafafa;
const BLUE: u32 = 0x0070f3;
const PURPLE: u32 = 0x7928ca;
const AMBER: u32 = 0xf5a623;
const GREEN: u32 = 0x29a383;
const RED: u32 = 0xe5484d;

fn col(hex: u32) -> Rgba {
	rgb(hex)
}

/// A single run of Geist text with a fixed size / line height / weight.
fn label(
	content: &'static str,
	size: f32,
	line_height: f32,
	weight: f32,
	color: u32,
) -> gpui::Div {
	div()
		.flex_none()
		.text_size(px(size))
		.line_height(px(line_height))
		.font_weight(FontWeight(weight))
		.text_color(col(color))
		.child(content)
}

fn dot(color: u32) -> impl IntoElement {
	div()
		.flex_none()
		.size_2()
		.rounded_full()
		.bg(col(color))
}

fn card() -> gpui::Div {
	div()
		.bg(col(0xffffff))
		.border_1()
		.border_color(col(LINE))
		.rounded(px(12.))
}

struct NavItem {
	label: &'static str,
	selected: bool,
}

const NAV: [NavItem; 6] = [
	NavItem { label: "Overview", selected: true },
	NavItem { label: "Deployments", selected: false },
	NavItem { label: "Analytics", selected: false },
	NavItem { label: "Logs", selected: false },
	NavItem { label: "Storage", selected: false },
	NavItem { label: "Settings", selected: false },
];

const PROJECTS: [(&str, u32); 3] = [("web", BLUE), ("api", PURPLE), ("docs", AMBER)];

struct Stat {
	label: &'static str,
	value: &'static str,
	pill: &'static str,
	pill_bg: u32,
	pill_fg: u32,
}

const STATS: [Stat; 4] = [
	Stat { label: "Requests", value: "1.28M", pill: "+12.4%", pill_bg: 0xe9f8ee, pill_fg: 0x1a7f37 },
	Stat { label: "Error rate", value: "0.42%", pill: "-0.08%", pill_bg: 0xe9f8ee, pill_fg: 0x1a7f37 },
	Stat { label: "P95 latency", value: "184 ms", pill: "+6 ms", pill_bg: 0xfdecec, pill_fg: 0xcd2b31 },
	Stat { label: "Bandwidth", value: "3.6 TB", pill: "+4.1%", pill_bg: 0xe9f8ee, pill_fg: 0x1a7f37 },
];

struct Deployment {
	project: &'static str,
	commit: &'static str,
	status: &'static str,
	status_color: u32,
	branch: &'static str,
	age: &'static str,
}

const DEPLOYMENTS: [Deployment; 5] = [
	Deployment { project: "web", commit: "Bump edge runtime to 4.2", status: "Ready", status_color: GREEN, branch: "main", age: "2m ago" },
	Deployment { project: "api", commit: "Add per-key rate limits", status: "Building", status_color: AMBER, branch: "feat/rate-limits", age: "9m ago" },
	Deployment { project: "docs", commit: "Document webhooks v2", status: "Ready", status_color: GREEN, branch: "main", age: "1h ago" },
	Deployment { project: "web", commit: "Fix hydration mismatch on /pricing", status: "Error", status_color: RED, branch: "fix/hydration", age: "3h ago" },
	Deployment { project: "api", commit: "Cache JWKS for 10 minutes", status: "Ready", status_color: GREEN, branch: "main", age: "5h ago" },
];

struct Meter {
	label: &'static str,
	amount: &'static str,
	fill: f32,
	color: u32,
}

const METERS: [Meter; 3] = [
	Meter { label: "Edge requests", amount: "1.28M / 2M", fill: 0.64, color: BLUE },
	Meter { label: "Function duration", amount: "412 / 1,000 GB-h", fill: 0.41, color: PURPLE },
	Meter { label: "Image optimizations", amount: "4,710 / 5,000", fill: 0.94, color: RED },
];

/// The usage card's inner width: 320 card − 2 border − 40 padding.
const METER_TRACK: f32 = 278.;

/// The root view: everything the window shows.
struct Root;

impl Root {
	fn sidebar(&self) -> impl IntoElement {
		div()
			.flex_none()
			.flex()
			.flex_col()
			.w(px(240.))
			.h_full()
			.bg(col(WASH))
			.border_r_1()
			.border_color(col(LINE))
			.p(px(16.))
			// Workspace
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.gap(px(10.))
					.h(px(36.))
					.child(
						div()
							.flex_none()
							.flex()
							.items_center()
							.justify_center()
							.size(px(28.))
							.rounded(px(8.))
							.bg(col(INK))
							.child(label("A", 14., 20., 600., 0xffffff)),
					)
					.child(
						div()
							.flex()
							.flex_col()
							.child(label("Acme Inc", 14., 20., 600., INK))
							.child(label("Pro plan", 12., 16., 400., INK_3)),
					),
			)
			// Navigation
			.child(
				div()
					.flex_none()
					.flex()
					.flex_col()
					.gap(px(2.))
					.mt(px(20.))
					.children(NAV.iter().map(|item| {
						div()
							.flex_none()
							.flex()
							.items_center()
							.h(px(32.))
							.pl(px(10.))
							.rounded(px(6.))
							.when(item.selected, |el| el.bg(col(PLATE)))
							.child(if item.selected {
								label(item.label, 14., 20., 500., INK).into_any_element()
							} else {
								label(item.label, 14., 20., 400., INK_2).into_any_element()
							})
					})),
			)
			// Projects
			.child(
				div()
					.flex_none()
					.flex()
					.flex_col()
					.mt(px(24.))
					.child(div().flex_none().pl(px(10.)).child(label("Projects", 12., 16., 500., INK_3)))
					.child(
						div()
							.flex_none()
							.flex()
							.flex_col()
							.mt(px(8.))
							.children(PROJECTS.iter().map(|(name, color)| {
								div()
									.flex_none()
									.flex()
									.items_center()
									.h(px(32.))
									.pl(px(10.))
									.gap(px(10.))
									.child(dot(*color))
									.child(label(name, 14., 20., 400., INK_2))
							})),
					),
			)
			.child(div().flex_1())
			// Account
			.child(
				div()
					.flex_none()
					.flex()
					.flex_col()
					.border_t_1()
					.border_color(col(LINE))
					.pt(px(16.))
					.child(
						div()
							.flex_none()
							.flex()
							.flex_row()
							.items_center()
							.gap(px(10.))
							.h(px(36.))
							.child(
								div()
									.flex_none()
									.flex()
									.items_center()
									.justify_center()
									.size(px(32.))
									.rounded_full()
									.bg(col(0xebebeb))
									.child(label("MK", 12., 16., 600., INK)),
							)
							.child(
								div()
									.flex()
									.flex_col()
									.child(label("Mira Kowalski", 13., 20., 500., INK).relative().top(px(-1.)))
									.child(label("mira@acme.dev", 12., 16., 400., INK_3)),
							),
					),
			)
	}

	fn header(&self) -> impl IntoElement {
		div()
			.flex_none()
			.flex()
			.flex_row()
			.items_center()
			.justify_between()
			.h(px(56.))
			.child(
				div()
					.flex()
					.flex_col()
					.child(label("Overview", 24., 32., 600., INK).relative().top(px(-1.)))
					.child(div().mt(px(4.)).child(label("Production traffic for the last 7 days", 14., 20., 400., INK_2))),
			)
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.gap(px(12.))
					.child(
						div()
							.flex_none()
							.flex()
							.items_center()
							.w(px(240.))
							.h(px(36.))
							.bg(col(0xffffff))
							.border_1()
							.border_color(col(LINE))
							.rounded(px(8.))
							.pl(px(12.))
							.child(label("Search projects…", 14., 20., 400., INK_3)),
					)
					.child(
						div()
							.flex_none()
							.flex()
							.items_center()
							.h(px(36.))
							.px(px(16.))
							.bg(col(INK))
							.rounded(px(8.))
							.child(label("New Project", 14., 20., 500., 0xffffff)),
					),
			)
	}

	fn stats(&self) -> impl IntoElement {
		div().flex_none().flex().flex_row().gap(px(16.)).h(px(138.)).children(STATS.iter().map(|stat| {
			card()
				.flex_1()
				.flex()
				.flex_col()
				.p(px(20.))
				.child(label(stat.label, 13., 18., 400., INK_2).relative().top(px(-1.)))
				.child(div().mt(px(8.)).child(label(stat.value, 28., 36., 600., INK)))
				.child(
					div().mt(px(12.)).flex().child(
						div()
							.flex_none()
							.flex()
							.items_center()
							.h(px(22.))
							.px(px(8.))
							.rounded(px(11.))
							.bg(col(stat.pill_bg))
							.child(label(stat.pill, 12., 16., 500., stat.pill_fg)),
					),
				)
		}))
	}

	fn deployments_card(&self) -> impl IntoElement {
		card()
			.flex_none()
			.w(px(640.))
			.flex()
			.flex_col()
			.overflow_hidden()
			// Card header
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.justify_between()
					.h(px(64.))
					.px(px(20.))
					.child(label("Recent deployments", 16., 24., 600., INK).relative().top(px(-1.)))
					.child(label("View all", 13., 20., 400., INK_2).relative().top(px(-1.)).left(px(1.))),
			)
			// Column headers
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.h(px(36.))
					.px(px(20.))
					.bg(col(WASH))
					.border_t_1()
					.border_b_1()
					.border_color(col(LINE))
					.child(div().flex_none().w(px(240.)).child(label("Project", 12., 16., 500., INK_3)))
					.child(div().flex_none().w(px(130.)).child(label("Status", 12., 16., 500., INK_3)))
					.child(div().flex_none().w(px(148.)).child(label("Branch", 12., 16., 500., INK_3)))
					.child(div().flex_none().w(px(80.)).flex().justify_end().child(label("Age", 12., 16., 500., INK_3).relative().left(px(1.)))),
			)
			// Rows
			.children(DEPLOYMENTS.iter().enumerate().map(|(index, row)| {
				let last = index + 1 == DEPLOYMENTS.len();
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.h(px(if last { 64. } else { 65. }))
					.px(px(20.))
					.when(!last, |el| el.border_b_1().border_color(col(LINE)))
					.child(
						div()
							.flex_none()
							.flex()
							.flex_col()
							.w(px(240.))
							.child(label(row.project, 14., 20., 500., INK))
							.child(div().mt(px(2.)).child(label(row.commit, 12., 16., 400., INK_3))),
					)
					.child(
						div()
							.flex_none()
							.flex()
							.flex_row()
							.items_center()
							.gap(px(8.))
							.w(px(130.))
							.child(dot(row.status_color))
							.child(label(row.status, 14., 20., 400., INK)),
					)
					.child(div().flex_none().w(px(148.)).child(label(row.branch, 13., 20., 400., INK_2).relative().top(px(-1.))))
					.child(
						div()
							.flex_none()
							.flex()
							.justify_end()
							.w(px(80.))
							.child(label(row.age, 13., 20., 400., INK_3).relative().top(px(-1.)).left(px(1.))),
					)
			}))
	}

	fn usage_card(&self) -> impl IntoElement {
		card()
			.flex_none()
			.w(px(320.))
			.flex()
			.flex_col()
			.p(px(20.))
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_center()
					.justify_between()
					.h(px(24.))
					.child(label("Usage", 16., 24., 600., INK).relative().top(px(-1.)))
					.child(label("Dec 1 – Dec 18", 13., 20., 400., INK_3).relative().top(px(-1.)).left(px(1.))),
			)
			.child(
				div()
					.flex_none()
					.flex()
					.flex_col()
					.gap(px(20.))
					.mt(px(20.))
					.children(METERS.iter().map(|meter| {
						div()
							.flex_none()
							.flex()
							.flex_col()
							.child(
								div()
									.flex_none()
									.flex()
									.flex_row()
									.items_center()
									.justify_between()
									.child(label(meter.label, 13., 20., 400., INK).relative().top(px(-1.)))
									.child(label(meter.amount, 13., 20., 400., INK_2).relative().top(px(-1.)).left(px(1.))),
							)
							.child(
								div()
									.flex_none()
									.mt(px(8.))
									.w_full()
									.h(px(6.))
									.rounded(px(3.))
									.bg(col(PLATE))
									.child(
										div()
											.h_full()
											.w(px(METER_TRACK * meter.fill))
											.rounded(px(3.))
											.bg(col(meter.color)),
									),
							)
					})),
			)
			// Divider
			.child(div().flex_none().mt(px(20.)).w_full().h(px(1.)).bg(col(LINE)))
			// Spend management
			.child(
				div()
					.flex_none()
					.flex()
					.flex_row()
					.items_start()
					.justify_between()
					.mt(px(20.))
					.child(
						div()
							.flex()
							.flex_col()
							.child(label("Spend management", 14., 20., 500., INK))
							.child(div().mt(px(4.)).child(label("Alerts at 80% of limits", 12., 16., 400., INK_3))),
					)
					.child(
						div()
							.flex_none()
							.flex()
							.flex_row()
							.items_center()
							.justify_end()
							.w(px(36.))
							.h(px(20.))
							.pr(px(2.))
							.rounded(px(10.))
							.bg(col(BLUE))
							.child(div().flex_none().size(px(16.)).rounded_full().bg(col(0xffffff))),
					),
			)
	}
}

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		div()
			.flex()
			.flex_row()
			.w_full()
			.h_full()
			.bg(col(0xffffff))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(col(INK))
			.child(self.sidebar())
			.child(
				div()
					.flex_1()
					.h_full()
					.flex()
					.flex_col()
					.gap(px(24.))
					.p(px(32.))
					.min_w(px(0.))
					.child(self.header())
					.child(self.stats())
					.child(
						div()
							.flex_1()
							.flex()
							.flex_row()
							.gap(px(16.))
							.min_h(px(0.))
							.child(self.deployments_card())
							.child(self.usage_card()),
					),
			)
	}
}

/// Geist at weights 400–700. CoreText does not pick weights from the variable
/// font, so 500, 600 and 700 come as static instances.
fn fonts() -> Vec<Cow<'static, [u8]>> {
	vec![
		Cow::Borrowed(include_bytes!("../fonts/GeistVariable.ttf")),
		Cow::Borrowed(include_bytes!("../fonts/Geist-Medium.ttf")),
		Cow::Borrowed(include_bytes!("../fonts/Geist-SemiBold.ttf")),
		Cow::Borrowed(include_bytes!("../fonts/Geist-Bold.ttf")),
	]
}

fn main() -> Result<(), Box<dyn Error>> {
	let args: Vec<String> = std::env::args().skip(1).collect();
	match args.as_slice() {
		[] => run(),
		[flag, path] if flag == "--shot" => shot(path, 0),
		[flag, path, at, ms] if flag == "--shot" && at == "--at" => shot(path, ms.parse()?),
		_ => Err("usage: app [--shot PATH [--at MS]]".into()),
	}
}

/// Opens the window and runs until it is closed.
fn run() -> Result<(), Box<dyn Error>> {
	gpui_platform::application().run(|cx: &mut App| {
		cx.text_system().add_fonts(fonts()).expect("register Geist");
		let bounds = Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx);
		cx.open_window(
			WindowOptions {
				window_bounds: Some(WindowBounds::Windowed(bounds)),
				is_resizable: false,
				..Default::default()
			},
			|_, cx| cx.new(|_| Root),
		)
		.detach_and_log_err(cx);
		cx.on_window_closed(|cx, _| cx.quit()).detach();
		cx.activate(true);
	});
	Ok(())
}

/// Lays out and paints the window at scale 1 with Metal, without showing
/// anything on screen, and saves its frame `at_ms` milliseconds after the
/// first to `path` as a 1280×800 PNG. Time runs on GPUI's test clock in 120 Hz
/// frames, each drawn, so timers and animations advance as they would on
/// screen.
fn shot(path: &str, at_ms: u64) -> Result<(), Box<dyn Error>> {
	let mut cx = HeadlessAppContext::with_platform(
		gpui_platform::current_platform(true).text_system(),
		Arc::new(()),
		gpui_platform::current_headless_renderer,
	);
	cx.update(|cx| cx.text_system().add_fonts(fonts()))?;
	let window = cx.open_window(size(px(WIDTH), px(HEIGHT)), |_, cx| cx.new(|_| Root))?;
	cx.simulate_window_scale_factor_change(window.into(), 1.);
	cx.run_until_parked();
	let frame = Duration::from_secs(1) / 120;
	let end = Duration::from_millis(at_ms);
	let mut now = Duration::ZERO;
	loop {
		cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))?;
		if now >= end {
			break;
		}
		let step = frame.min(end - now);
		cx.advance_clock(step);
		cx.run_until_parked();
		now += step;
	}
	cx.capture_screenshot(window.into())?.save(path)?;
	Ok(())
}
