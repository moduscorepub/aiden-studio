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
const INK_2: u32 = 0x666666;
const INK_3: u32 = 0x8f8f8f;
const LINE: u32 = 0xeaeaea;
const PLATE: u32 = 0xededed;
const WASH: u32 = 0xfafafa;
const WHITE: u32 = 0xffffff;
const BLUE: u32 = 0x0070f3;
const PURPLE: u32 = 0x7928ca;
const AMBER: u32 = 0xf5a623;
const GREEN: u32 = 0x29a383;
const RED: u32 = 0xe5484d;

/// A line of text with the given size / line height, weight and color.
fn text(content: &'static str, size: f32, line_height: f32, weight: f32, color: u32) -> Div {
	div()
		.text_size(px(size))
		.line_height(px(line_height))
		.font_weight(FontWeight(weight))
		.text_color(rgb(color))
		.child(content)
}

/// A filled circle `diameter` wide.
fn dot(diameter: f32, color: u32) -> Div {
	div().size(px(diameter)).flex_none().rounded_full().bg(rgb(color))
}

/// A 1px horizontal divider spanning its parent.
fn divider() -> Div {
	div().h(px(1.)).w_full().flex_none().bg(rgb(LINE))
}

/// White card with a 1px border and 12px corners.
fn card() -> Div {
	div()
		.bg(rgb(WHITE))
		.border_1()
		.border_color(rgb(LINE))
		.rounded(px(12.))
}

fn sidebar() -> Div {
	let nav = ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"];
	let projects = [("web", BLUE), ("api", PURPLE), ("docs", AMBER)];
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
						.size(px(28.))
						.rounded(px(8.))
						.bg(rgb(INK))
						.flex()
						.items_center()
						.justify_center()
						.child(text("A", 14., 20., 600., WHITE)),
				)
				.child(
					div()
						.flex()
						.flex_col()
						.child(text("Acme Inc", 14., 20., 600., INK))
						.child(text("Pro plan", 12., 16., 400., INK_3)),
				),
		)
		.child(
			div()
				.mt(px(20.))
				.flex()
				.flex_col()
				.gap(px(2.))
				.children(nav.into_iter().enumerate().map(|(i, label)| {
					let selected = i == 0;
					let item = div().h(px(32.)).px(px(10.)).rounded(px(6.)).flex().items_center();
					if selected {
						item.bg(rgb(PLATE)).child(text(label, 14., 20., 500., INK))
					} else {
						item.child(text(label, 14., 20., 400., INK_2))
					}
				})),
		)
		.child(
			div()
				.mt(px(24.))
				.pl(px(10.))
				.child(text("Projects", 12., 16., 500., INK_3)),
		)
		.child(div().mt(px(8.)).flex().flex_col().children(projects.into_iter().map(
			|(name, color)| {
				div()
					.h(px(32.))
					.pl(px(10.))
					.flex()
					.items_center()
					.gap(px(10.))
					.child(dot(8., color))
					.child(text(name, 14., 20., 400., INK_2))
			},
		)))
		.child(div().flex_1())
		.child(divider())
		.child(
			div()
				.mt(px(16.))
				.h(px(36.))
				.flex()
				.items_center()
				.gap(px(10.))
				.child(
					div()
						.size(px(32.))
						.flex_none()
						.rounded_full()
						.bg(rgb(0xebebeb))
						.flex()
						.items_center()
						.justify_center()
						.child(text("MK", 12., 16., 600., INK)),
				)
				.child(
					div()
						.flex()
						.flex_col()
						.child(text("Mira Kowalski", 13., 20., 500., INK))
						.child(text("mira@acme.dev", 12., 16., 400., INK_3)),
				),
		)
}

fn header() -> Div {
	div()
		.h(px(56.))
		.flex_none()
		.flex()
		.justify_between()
		.items_center()
		.child(
			div()
				.flex()
				.flex_col()
				.gap(px(4.))
				.child(text("Overview", 24., 32., 600., INK))
				.child(text("Production traffic for the last 7 days", 14., 20., 400., INK_2)),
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
						.bg(rgb(WHITE))
						.border_1()
						.border_color(rgb(LINE))
						.rounded(px(8.))
						.child(text("Search projects…", 14., 20., 400., INK_3)),
				)
				.child(
					div()
						.h(px(36.))
						.px(px(16.))
						.flex()
						.items_center()
						.bg(rgb(INK))
						.rounded(px(8.))
						.child(text("New Project", 14., 20., 500., WHITE)),
				),
		)
}

fn stats() -> Div {
	const GOOD: (u32, u32) = (0xe9f8ee, 0x1a7f37);
	const BAD: (u32, u32) = (0xfdecec, 0xcd2b31);
	let items = [
		("Requests", "1.28M", "+12.4%", GOOD),
		("Error rate", "0.42%", "-0.08%", GOOD),
		("P95 latency", "184 ms", "+6 ms", BAD),
		("Bandwidth", "3.6 TB", "+4.1%", GOOD),
	];
	div()
		.h(px(138.))
		.flex_none()
		.flex()
		.gap(px(16.))
		.children(items.into_iter().map(|(label, value, delta, (fill, ink))| {
			card()
				.w(px(232.))
				.h(px(138.))
				.p(px(20.))
				.flex()
				.flex_col()
				.items_start()
				.child(text(label, 13., 18., 400., INK_2))
				.child(text(value, 28., 36., 600., INK).mt(px(8.)))
				.child(
					div()
						.mt(px(12.))
						.h(px(22.))
						.px(px(8.))
						.rounded(px(11.))
						.bg(rgb(fill))
						.flex()
						.items_center()
						.child(text(delta, 12., 16., 500., ink)),
				)
		}))
}

/// One table row's four cells laid out in the deployment columns.
fn columns(project: Div, status: Div, branch: Div, age: Div) -> Div {
	div()
		.flex()
		.items_center()
		.px(px(20.))
		.child(project.w(px(240.)).flex_none())
		.child(status.w(px(130.)).flex_none())
		.child(branch.w(px(148.)).flex_none())
		.child(div().w(px(80.)).flex_none().flex().justify_end().child(age))
}

fn deployments() -> Div {
	let rows = [
		("web", "Bump edge runtime to 4.2", "Ready", GREEN, "main", "2m ago"),
		("api", "Add per-key rate limits", "Building", AMBER, "feat/rate-limits", "9m ago"),
		("docs", "Document webhooks v2", "Ready", GREEN, "main", "1h ago"),
		("web", "Fix hydration mismatch on /pricing", "Error", RED, "fix/hydration", "3h ago"),
		("api", "Cache JWKS for 10 minutes", "Ready", GREEN, "main", "5h ago"),
	];
	let head = |label| text(label, 12., 16., 500., INK_3);
	let mut card = card()
		.w(px(640.))
		.h_full()
		.flex_none()
		.flex()
		.flex_col()
		.child(
			div()
				.h(px(64.))
				.px(px(20.))
				.flex()
				.justify_between()
				.items_center()
				.child(text("Recent deployments", 16., 24., 600., INK))
				.child(text("View all", 13., 20., 400., INK_2)),
		)
		.child(
			columns(head("Project"), head("Status"), head("Branch"), head("Age"))
				.h(px(36.))
				.bg(rgb(WASH))
				.border_t_1()
				.border_b_1()
				.border_color(rgb(LINE)),
		);
	for (i, (project, message, status, color, branch, age)) in rows.into_iter().enumerate() {
		if i > 0 {
			card = card.child(divider());
		}
		card = card.child(
			columns(
				div()
					.flex()
					.flex_col()
					.gap(px(2.))
					.child(text(project, 14., 20., 500., INK))
					.child(text(message, 12., 16., 400., INK_3)),
				div()
					.flex()
					.items_center()
					.gap(px(8.))
					.child(dot(8., color))
					.child(text(status, 14., 20., 400., INK)),
				text(branch, 13., 20., 400., INK_2),
				text(age, 13., 20., 400., INK_3),
			)
			.h(px(64.))
			.flex_none(),
		);
	}
	card
}

fn usage() -> Div {
	let meters = [
		("Edge requests", "1.28M / 2M", 0.64, BLUE),
		("Function duration", "412 / 1,000 GB-h", 0.41, PURPLE),
		("Image optimizations", "4,710 / 5,000", 0.94, RED),
	];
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
				.flex()
				.justify_between()
				.items_center()
				.child(text("Usage", 16., 24., 600., INK))
				.child(text("Dec 1 – Dec 18", 13., 20., 400., INK_3)),
		)
		.child(div().mt(px(20.)).flex().flex_col().gap(px(20.)).children(meters.into_iter().map(
			|(label, amount, share, color)| {
				div()
					.flex()
					.flex_col()
					.child(
						div()
							.flex()
							.justify_between()
							.child(text(label, 13., 20., 400., INK))
							.child(text(amount, 13., 20., 400., INK_2)),
					)
					.child(
						div()
							.mt(px(8.))
							.h(px(6.))
							.w_full()
							.rounded(px(3.))
							.bg(rgb(PLATE))
							.child(div().h_full().w(relative(share)).rounded(px(3.)).bg(rgb(color))),
					)
			},
		)))
		.child(divider().mt(px(20.)))
		.child(
			div()
				.mt(px(20.))
				.flex()
				.justify_between()
				.items_center()
				.child(text("Spend management", 14., 20., 500., INK))
				.child(
					div()
						.w(px(36.))
						.h(px(20.))
						.p(px(2.))
						.rounded(px(10.))
						.bg(rgb(BLUE))
						.flex()
						.justify_end()
						.child(dot(16., WHITE)),
				),
		)
		.child(text("Alerts at 80% of limits", 12., 16., 400., INK_3).mt(px(4.)))
}

/// The root view: everything the window shows.
struct Root;

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		div()
			.size_full()
			.flex()
			.bg(rgb(WHITE))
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
