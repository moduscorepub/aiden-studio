//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use gpui::{
	App, Bounds, Context, Div, FontWeight, HeadlessAppContext, Window, WindowBounds, WindowOptions,
	div, prelude::*, px, relative, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

const INK: u32 = 0x171717;
const INK2: u32 = 0x666666;
const INK3: u32 = 0x8F8F8F;
const LINE: u32 = 0xEAEAEA;
const PLATE: u32 = 0xEDEDED;
const WASH: u32 = 0xFAFAFA;
const BLUE: u32 = 0x0070F3;
const PURPLE: u32 = 0x7928CA;
const AMBER: u32 = 0xF5A623;
const GREEN: u32 = 0x29A383;
const RED: u32 = 0xE5484D;

/// A single line of text with explicit size, line height, weight and color.
fn t(text: &'static str, size: f32, lh: f32, weight: f32, color: u32) -> Div {
	div()
		.flex_none()
		.whitespace_nowrap()
		.text_size(px(size))
		.line_height(px(lh))
		.font_weight(FontWeight(weight))
		.text_color(rgb(color))
		.child(text)
}

fn dot(color: u32) -> Div {
	div().flex_none().size(px(8.)).rounded_full().bg(rgb(color))
}

fn nav_item(label: &'static str, selected: bool) -> Div {
	let item = div()
		.h(px(32.))
		.px(px(10.))
		.flex()
		.items_center()
		.rounded(px(6.));
	if selected {
		item.bg(rgb(PLATE)).child(t(label, 14., 20., 500., INK))
	} else {
		item.child(t(label, 14., 20., 400., INK2))
	}
}

fn project_row(label: &'static str, color: u32) -> Div {
	div()
		.h(px(32.))
		.px(px(10.))
		.flex()
		.items_center()
		.gap(px(10.))
		.child(dot(color))
		.child(t(label, 14., 20., 400., INK2))
}

fn sidebar() -> Div {
	let mut nav = div().mt(px(20.)).flex().flex_col().gap(px(2.));
	for (i, l) in ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"]
		.into_iter()
		.enumerate()
	{
		nav = nav.child(nav_item(l, i == 0));
	}
	div()
		.w(px(240.))
		.h_full()
		.flex_none()
		.flex()
		.flex_col()
		.p(px(16.))
		.bg(rgb(WASH))
		.border_r_1()
		.border_color(rgb(LINE))
		.child(
			div()
				.h(px(36.))
				.flex()
				.items_center()
				.gap(px(10.))
				.child(
					div()
						.flex_none()
						.size(px(28.))
						.rounded(px(8.))
						.bg(rgb(INK))
						.flex()
						.items_center()
						.justify_center()
						.child(t("A", 14., 20., 600., 0xFFFFFF)),
				)
				.child(
					div()
						.flex()
						.flex_col()
						.child(t("Acme Inc", 14., 20., 600., INK))
						.child(t("Pro plan", 12., 16., 400., INK3)),
				),
		)
		.child(nav)
		.child(
			div()
				.mt(px(24.))
				.flex()
				.flex_col()
				.child(div().px(px(10.)).mb(px(8.)).child(t("Projects", 12., 16., 500., INK3)))
				.child(project_row("web", BLUE))
				.child(project_row("api", PURPLE))
				.child(project_row("docs", AMBER)),
		)
		.child(
			div()
				.mt_auto()
				.flex()
				.flex_col()
				.child(div().h(px(1.)).w_full().bg(rgb(LINE)))
				.child(
					div()
						.mt(px(16.))
						.h(px(36.))
						.flex()
						.items_center()
						.gap(px(10.))
						.child(
							div()
								.flex_none()
								.size(px(32.))
								.rounded_full()
								.bg(rgb(0xEBEBEB))
								.flex()
								.items_center()
								.justify_center()
								.child(t("MK", 12., 16., 600., INK)),
						)
						.child(
							div()
								.flex()
								.flex_col()
								.child(t("Mira Kowalski", 13., 20., 500., INK))
								.child(t("mira@acme.dev", 12., 16., 400., INK3)),
						),
				),
		)
}

fn header() -> Div {
	div()
		.h(px(56.))
		.flex_none()
		.flex()
		.items_center()
		.justify_between()
		.child(
			div()
				.flex()
				.flex_col()
				.gap(px(4.))
				.child(t("Overview", 24., 32., 600., INK))
				.child(t("Production traffic for the last 7 days", 14., 20., 400., INK2)),
		)
		.child(
			div()
				.flex()
				.items_center()
				.gap(px(12.))
				.child(
					div()
						.w(px(240.))
						.h(px(36.))
						.px(px(12.))
						.flex()
						.items_center()
						.rounded(px(8.))
						.bg(rgb(0xFFFFFF))
						.border_1()
						.border_color(rgb(LINE))
						.child(t("Search projects…", 14., 20., 400., INK3)),
				)
				.child(
					div()
						.h(px(36.))
						.px(px(16.))
						.flex()
						.items_center()
						.rounded(px(8.))
						.bg(rgb(INK))
						.child(t("New Project", 14., 20., 500., 0xFFFFFF)),
				),
		)
}

fn card() -> Div {
	div()
		.bg(rgb(0xFFFFFF))
		.border_1()
		.border_color(rgb(LINE))
		.rounded(px(12.))
}

fn stat(label: &'static str, value: &'static str, pill: &'static str, good: bool) -> Div {
	let (bg, fg) = if good { (0xE9F8EE, 0x1A7F37) } else { (0xFDECEC, 0xCD2B31) };
	card()
		.w(px(232.))
		.h(px(138.))
		.flex_none()
		.p(px(20.))
		.flex()
		.flex_col()
		.child(t(label, 13., 18., 400., INK2))
		.child(div().mt(px(8.)).child(t(value, 28., 36., 600., INK)))
		.child(
			div().mt(px(12.)).flex().child(
				div()
					.h(px(22.))
					.px(px(8.))
					.rounded(px(11.))
					.bg(rgb(bg))
					.flex()
					.items_center()
					.child(t(pill, 12., 16., 500., fg)),
			),
		)
}

fn stats() -> Div {
	div()
		.h(px(138.))
		.flex_none()
		.flex()
		.gap(px(16.))
		.child(stat("Requests", "1.28M", "+12.4%", true))
		.child(stat("Error rate", "0.42%", "-0.08%", true))
		.child(stat("P95 latency", "184 ms", "+6 ms", false))
		.child(stat("Bandwidth", "3.6 TB", "+4.1%", true))
}

fn deploy_row(
	first: bool,
	name: &'static str,
	msg: &'static str,
	status: &'static str,
	color: u32,
	branch: &'static str,
	age: &'static str,
) -> Div {
	let r = div()
		.h(px(64.))
		.flex_none()
		.px(px(20.))
		.flex()
		.items_center()
		.child(
			div()
				.w(px(240.))
				.flex_none()
				.flex()
				.flex_col()
				.gap(px(2.))
				.child(t(name, 14., 20., 500., INK))
				.child(t(msg, 12., 16., 400., INK3)),
		)
		.child(
			div()
				.w(px(130.))
				.flex_none()
				.flex()
				.items_center()
				.gap(px(8.))
				.child(dot(color))
				.child(t(status, 14., 20., 400., INK)),
		)
		.child(div().w(px(148.)).flex_none().child(t(branch, 13., 20., 400., INK2)))
		.child(
			div()
				.w(px(80.))
				.flex_none()
				.flex()
				.justify_end()
				.child(t(age, 13., 20., 400., INK3)),
		);
	if first {
		r
	} else {
		div().flex_none().child(div().h(px(1.)).bg(rgb(LINE))).child(r)
	}
}

fn deployments() -> Div {
	let col = |w: f32, text: &'static str, right: bool| {
		let d = div().w(px(w)).flex_none().flex();
		let d = if right { d.justify_end() } else { d };
		d.child(t(text, 12., 16., 500., INK3))
	};
	card()
		.w(px(640.))
		.h_full()
		.flex_none()
		.flex()
		.flex_col()
		.overflow_hidden()
		.child(
			div()
				.h(px(64.))
				.flex_none()
				.px(px(20.))
				.flex()
				.items_center()
				.justify_between()
				.child(t("Recent deployments", 16., 24., 600., INK))
				.child(t("View all", 13., 20., 400., INK2)),
		)
		.child(
			div()
				.h(px(36.))
				.flex_none()
				.px(px(20.))
				.flex()
				.items_center()
				.bg(rgb(WASH))
				.border_t_1()
				.border_b_1()
				.border_color(rgb(LINE))
				.child(col(240., "Project", false))
				.child(col(130., "Status", false))
				.child(col(148., "Branch", false))
				.child(col(80., "Age", true)),
		)
		.child(deploy_row(true, "web", "Bump edge runtime to 4.2", "Ready", GREEN, "main", "2m ago"))
		.child(deploy_row(false, "api", "Add per-key rate limits", "Building", AMBER, "feat/rate-limits", "9m ago"))
		.child(deploy_row(false, "docs", "Document webhooks v2", "Ready", GREEN, "main", "1h ago"))
		.child(deploy_row(false, "web", "Fix hydration mismatch on /pricing", "Error", RED, "fix/hydration", "3h ago"))
		.child(deploy_row(false, "api", "Cache JWKS for 10 minutes", "Ready", GREEN, "main", "5h ago"))
}

fn meter(label: &'static str, amount: &'static str, share: f32, color: u32) -> Div {
	div()
		.flex_none()
		.flex()
		.flex_col()
		.child(
			div()
				.flex()
				.justify_between()
				.child(t(label, 13., 20., 400., INK))
				.child(t(amount, 13., 20., 400., INK2)),
		)
		.child(
			div()
				.mt(px(8.))
				.h(px(6.))
				.w_full()
				.rounded(px(3.))
				.bg(rgb(PLATE))
				.child(
					div()
						.h_full()
						.w(relative(share))
						.rounded(px(3.))
						.bg(rgb(color)),
				),
		)
}

fn usage() -> Div {
	card()
		.w(px(320.))
		.h_full()
		.flex_none()
		.p(px(20.))
		.flex()
		.flex_col()
		.child(
			div()
				.h(px(24.))
				.flex_none()
				.flex()
				.items_center()
				.justify_between()
				.child(t("Usage", 16., 24., 600., INK))
				.child(t("Dec 1 – Dec 18", 13., 20., 400., INK3)),
		)
		.child(
			div()
				.mt(px(20.))
				.flex()
				.flex_col()
				.gap(px(20.))
				.child(meter("Edge requests", "1.28M / 2M", 0.64, BLUE))
				.child(meter("Function duration", "412 / 1,000 GB-h", 0.41, PURPLE))
				.child(meter("Image optimizations", "4,710 / 5,000", 0.94, RED)),
		)
		.child(div().mt(px(20.)).h(px(1.)).flex_none().w_full().bg(rgb(LINE)))
		.child(
			div()
				.mt(px(20.))
				.flex_none()
				.flex()
				.items_center()
				.justify_between()
				.child(t("Spend management", 14., 20., 500., INK))
				.child(
					div()
						.flex_none()
						.w(px(36.))
						.h(px(20.))
						.rounded(px(10.))
						.bg(rgb(BLUE))
						.flex()
						.items_center()
						.justify_end()
						.pr(px(2.))
						.child(div().size(px(16.)).rounded_full().bg(rgb(0xFFFFFF))),
				),
		)
		.child(div().mt(px(4.)).child(t("Alerts at 80% of limits", 12., 16., 400., INK3)))
}

/// The root view: everything the window shows.
struct Root;

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		div()
			.size_full()
			.flex()
			.bg(rgb(0xffffff))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(rgb(INK))
			.child(sidebar())
			.child(
				div()
					.flex_1()
					.h_full()
					.p(px(32.))
					.flex()
					.flex_col()
					.gap(px(24.))
					.child(header())
					.child(stats())
					.child(
						div()
							.flex_1()
							.min_h(px(0.))
							.flex()
							.gap(px(16.))
							.child(deployments())
							.child(usage()),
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
