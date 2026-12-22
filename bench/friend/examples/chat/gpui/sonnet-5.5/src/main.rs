//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use gpui::{
	App, Bounds, Context, HeadlessAppContext, Window, WindowBounds, WindowOptions, div, prelude::*,
	px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

/// The root view: everything the window shows.
struct Root;

use gpui::{Div, FontWeight, Rgba};

const NIGHT: u32 = 0x2D1030;
const PLUM: u32 = 0x3D1640;
const PLUM_LINE: u32 = 0x5B2E5E;
const PLUM_FIELD: u32 = 0x4F2A52;
const PLUM_INK: u32 = 0xD5C7D6;
const PLUM_INK_3: u32 = 0xA895AA;
const INK: u32 = 0x1D1C1D;
const INK_2: u32 = 0x616061;
const INK_3: u32 = 0x8D8C8D;
const LINE: u32 = 0xE8E8E8;
const BORDER: u32 = 0xDDDDDD;
const WASH: u32 = 0xF4F4F4;
const BLUE: u32 = 0x1264A3;
const BLUE_WASH: u32 = 0xE8F5FA;
const SKY: u32 = 0x1D9BD1;
const RED: u32 = 0xE01E5A;
const GREEN: u32 = 0x2BAC76;
const AMBER: u32 = 0xECB22E;
const SEND: u32 = 0x007A5A;
const WHITE: u32 = 0xFFFFFF;

const PRIYA: u32 = 0x0B7A75;
const TOMAS: u32 = 0xC2410C;
const LENA: u32 = 0x9D174D;
const MIRA: u32 = 0x1D4ED8;

fn w(weight: f32) -> FontWeight {
	FontWeight(weight)
}

fn c(hex: u32) -> Rgba {
	rgb(hex)
}

/// Text with explicit size / line height / weight / color.
fn t(s: impl Into<gpui::SharedString>, size: f32, lh: f32, weight: f32, color: u32) -> Div {
	let nudge = if size == 13. { -1. } else { 0. };
	div()
		.flex_none()
		.relative()
		.top(px(nudge))
		.whitespace_nowrap()
		.text_size(px(size))
		.line_height(px(lh))
		.font_weight(w(weight))
		.text_color(c(color))
		.child(s.into())
}

fn avatar(initials: &'static str, color: u32, s: f32, radius: f32, fs: f32, lh: f32) -> Div {
	div()
		.flex_none()
		.size(px(s))
		.rounded(px(radius))
		.bg(c(color))
		.flex()
		.items_center()
		.justify_center()
		.text_size(px(fs))
		.line_height(px(lh))
		.font_weight(w(700.))
		.text_color(c(WHITE))
		.child(initials)
}

fn with_presence(av: Div, s: f32, online: bool, ring: u32) -> Div {
	div().flex_none().relative().size(px(s)).child(av).child(
		div()
			.absolute()
			.left(px(s - 5.))
			.top(px(s - 5.))
			.size(px(10.))
			.rounded_full()
			.bg(c(ring))
			.flex()
			.items_center()
			.justify_center()
			.child(
				div()
					.size(px(6.))
					.rounded_full()
					.bg(c(if online { GREEN } else { PLUM_INK_3 })),
			),
	)
}

fn rect(x: f32, y: f32, wd: f32, h: f32) -> Div {
	div().absolute().left(px(x)).top(px(y)).w(px(wd)).h(px(h))
}

fn side_row() -> Div {
	div()
		.flex_none()
		.h(px(28.))
		.pl(px(12.))
		.pr(px(8.))
		.flex()
		.items_center()
		.rounded(px(6.))
}

fn badge(n: &'static str) -> Div {
	div()
		.ml_auto()
		.h(px(18.))
		.px(px(6.))
		.rounded(px(9.))
		.bg(c(RED))
		.flex()
		.items_center()
		.child(t(n, 12., 16., 700., WHITE))
}

fn label(s: &'static str) -> Div {
	side_row().child(t(s, 13., 20., 500., PLUM_INK_3))
}

fn plain(s: &'static str) -> Div {
	side_row().child(t(s, 14., 20., 400., PLUM_INK))
}

fn channel(name: &'static str, selected: bool, unread: bool) -> Div {
	let (color, weight) = if selected {
		(WHITE, 400.)
	} else if unread {
		(WHITE, 700.)
	} else {
		(PLUM_INK, 400.)
	};
	let mut row = side_row()
		.child(div().w(px(16.)).flex_none().child(t("#", 14., 20., weight, color)))
		.child(t(name, 14., 20., weight, color));
	if selected {
		row = row.bg(c(BLUE));
	}
	row
}

fn person(
	initials: &'static str,
	color: u32,
	name: &'static str,
	online: bool,
	unread: bool,
) -> Div {
	let (tc, tw) = if unread { (WHITE, 700.) } else { (PLUM_INK, 400.) };
	side_row()
		.child(with_presence(
			avatar(initials, color, 20., 4., 9., 12.),
			20.,
			online,
			PLUM,
		))
		.child(div().w(px(8.)).flex_none())
		.child(t(name, 14., 20., tw, tc))
}

fn name_line(name: &'static str, time: &'static str) -> Div {
	div()
		.h(px(22.))
		.flex()
		.items_baseline()
		.child(t(name, 15., 22., 700., INK))
		.child(div().w(px(8.)).flex_none())
		.child(t(time, 12., 16., 400., INK_2).relative().top(px(-2.)))
}

fn body(s: &'static str) -> Div {
	div()
		.w(px(872.))
		.text_size(px(15.))
		.line_height(px(22.))
		.text_color(c(INK))
		.child(s)
}

fn reaction(dot: u32, count: &'static str, mine: bool) -> Div {
	let (bg, bd, tc) = if mine {
		(BLUE_WASH, SKY, BLUE)
	} else {
		(WASH, WASH, INK)
	};
	div()
		.flex_none()
		.h(px(24.))
		.pl(px(6.))
		.pr(px(8.))
		.rounded(px(12.))
		.border_1()
		.border_color(c(bd))
		.bg(c(bg))
		.flex()
		.items_center()
		.child(div().size(px(14.)).flex_none().rounded_full().bg(c(dot)))
		.child(div().w(px(4.)).flex_none())
		.child(t(count, 12., 16., 600., tc))
}

fn member_tile(color: u32, x: f32) -> Div {
	rect(x, 0., 24., 24.)
		.rounded(px(6.))
		.bg(c(color))
		.border_2()
		.border_color(c(WHITE))
}

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		let top_bar = rect(0., 0., 1280., 44.)
			.bg(c(NIGHT))
			.child(
				rect(360., 8., 560., 28.)
					.rounded(px(6.))
					.bg(c(PLUM_FIELD))
					.pl(px(12.))
					.flex()
					.items_center()
					.child(t("Search Northwind", 13., 20., 400., PLUM_INK)),
			)
			.child(
				div().absolute().left(px(1240.)).top(px(8.)).child(with_presence(
					avatar("MK", MIRA, 28., 6., 11., 16.),
					28.,
					true,
					NIGHT,
				)),
			);

		let tile = |y: f32, bg: u32, s: &'static str, fs: f32, lh: f32, wt: f32, fg: u32| {
			rect(14., y, 36., 36.)
				.rounded(px(8.))
				.bg(c(bg))
				.flex()
				.items_center()
				.justify_center()
				.child(t(s, fs, lh, wt, fg))
		};
		let rail = rect(0., 44., 64., 756.)
			.bg(c(NIGHT))
			.child(tile(12., WHITE, "N", 16., 20., 700., PLUM))
			.child(tile(60., AMBER, "D", 16., 20., 700., NIGHT))
			.child(tile(108., PLUM_FIELD, "+", 20., 24., 400., PLUM_INK));

		let sidebar = rect(64., 44., 260., 756.)
			.bg(c(PLUM))
			.child(rect(259., 0., 1., 756.).bg(c(PLUM_LINE)))
			.child(
				rect(0., 0., 260., 52.)
					.child(rect(0., 51., 260., 1.).bg(c(PLUM_LINE)))
					.child(
						rect(16., 0., 200., 51.)
							.flex()
							.items_center()
							.child(t("Northwind", 18., 24., 700., WHITE)),
					)
					.child(
						rect(215., 12., 28., 28.)
							.rounded(px(6.))
							.bg(c(WHITE))
							.flex()
							.items_center()
							.justify_center()
							.child(t("+", 18., 20., 600., PLUM)),
					),
			)
			.child(
				rect(8., 60., 243., 600.)
					.flex()
					.flex_col()
					.child(plain("Threads"))
					.child(side_row().child(t("Mentions & reactions", 14., 20., 400., PLUM_INK)).child(badge("2")))
					.child(plain("Drafts & sent"))
					.child(div().h(px(16.)).flex_none())
					.child(label("Channels"))
					.child(channel("general", false, false))
					.child(channel("design-system", true, false))
					.child(channel("engineering", false, true))
					.child(channel("launches", false, false))
					.child(channel("random", false, false))
					.child(div().h(px(16.)).flex_none())
					.child(label("Direct messages"))
					.child(person("PR", PRIYA, "Priya Raman", true, false))
					.child(person("TO", TOMAS, "Tomás Ortega", false, false))
					.child(
						person("LF", LENA, "Lena Fischer", true, true).child(badge("1")),
					)
					.child(
						person("MK", MIRA, "Mira Kowalski", true, false)
							.child(div().w(px(6.)).flex_none())
							.child(t("you", 13., 20., 400., PLUM_INK_3)),
					),
			);

		// Main area, coordinates relative to (324, 44).
		let header = rect(0., 0., 956., 52.)
			.child(rect(0., 51., 956., 1.).bg(c(LINE)))
			.child(
				rect(20., 0., 400., 51.)
					.flex()
					.items_center()
					.child(t("# design-system", 18., 24., 700., INK)),
			)
			.child(
				div()
					.absolute()
					.right(px(20.))
					.top(px(10.))
					.h(px(32.))
					.pl(px(4.))
					.pr(px(10.))
					.rounded(px(8.))
					.border_1()
					.border_color(c(BORDER))
					.flex()
					.items_center()
					.child(
						div()
							.relative()
							.flex_none()
							.w(px(60.))
							.h(px(24.))
							.child(member_tile(PRIYA, 0.))
							.child(member_tile(TOMAS, 18.))
							.child(member_tile(LENA, 36.)),
					)
					.child(div().w(px(6.)).flex_none())
					.child(t("24", 13., 20., 600., INK_2)),
			);

		let tab = |s: &'static str, selected: bool| {
			let d = div()
				.relative()
				.h(px(36.))
				.flex()
				.items_center()
				.child(if selected {
					t(s, 13., 20., 600., INK)
				} else {
					t(s, 13., 20., 500., INK_2)
				});
			if selected {
				d.child(
					div()
						.absolute()
						.left_0()
						.right_0()
						.bottom_0()
						.h(px(2.))
						.bg(c(INK)),
				)
			} else {
				d
			}
		};
		let tabs = rect(0., 52., 956., 36.)
			.child(rect(0., 35., 956., 1.).bg(c(LINE)))
			.child(
				div()
					.absolute()
					.left(px(20.))
					.top_0()
					.h(px(36.))
					.flex()
					.gap(px(24.))
					.child(tab("Messages", true))
					.child(tab("Files", false))
					.child(tab("Pins", false)),
			);

		let day = div()
			.relative()
			.flex_none()
			.h(px(24.))
			.flex()
			.items_center()
			.justify_center()
			.child(rect(0., 12., 916., 1.).bg(c(LINE)))
			.child(
				div()
					.h(px(24.))
					.px(px(12.))
					.rounded(px(12.))
					.border_1()
					.border_color(c(BORDER))
					.bg(c(WHITE))
					.flex()
					.items_center()
					.child(t("Today", 12., 16., 600., INK)),
			);

		let gap = |h: f32| div().h(px(h)).flex_none();

		let msg1 = div()
			.flex()
			.flex_none()
			.child(avatar("PR", PRIYA, 36., 8., 14., 20.))
			.child(gap(0.).w(px(8.)))
			.child(
				div()
					.flex_col()
					.flex()
					.child(name_line("Priya Raman", "10:02 AM"))
					.child(body("Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off."))
					.child(gap(6.))
					.child(
						div()
							.flex()
							.gap(px(6.))
							.child(reaction(AMBER, "3", true))
							.child(reaction(GREEN, "2", false)),
					),
			);

		let msg2 = div()
			.flex()
			.flex_none()
			.child(avatar("TO", TOMAS, 36., 8., 14., 20.))
			.child(gap(0.).w(px(8.)))
			.child(
				div()
					.flex_col()
					.flex()
					.child(name_line("Tomás Ortega", "10:14 AM"))
					.child(
						div()
							.flex()
							.items_baseline()
							.text_size(px(15.))
							.line_height(px(22.))
							.text_color(c(INK))
							.child(t("Ported the button and input specs to the new tokens. ", 15., 22., 400., INK))
							.child(
								div()
									.flex_none()
									.relative()
									.top(px(-1.))
									.px(px(2.))
									.rounded(px(4.))
									.bg(c(BLUE_WASH))
									.child(t("@Priya Raman", 15., 20., 500., BLUE)),
							)
							.child(t(" can you check the focus states before Thursday?", 15., 22., 400., INK)),
					)
					.child(gap(4.))
					.child(
						div()
							.h(px(28.))
							.flex()
							.items_center()
							.child(avatar("PR", PRIYA, 20., 4., 9., 12.))
							.child(gap(0.).w(px(4.)))
							.child(avatar("LF", LENA, 20., 4., 9., 12.))
							.child(gap(0.).w(px(8.)))
							.child(t("3 replies", 13., 20., 700., BLUE))
							.child(gap(0.).w(px(8.)))
							.child(t("Last reply 12 minutes ago", 13., 20., 400., INK_2)),
					),
			);

		let new_div = div()
			.flex_none()
			.h(px(16.))
			.flex()
			.items_center()
			.child(div().flex_1().h(px(1.)).bg(c(RED)))
			.child(gap(0.).w(px(8.)))
			.child(t("New", 12., 16., 700., RED));

		let file = div()
			.flex_none()
			.w(px(360.))
			.h(px(60.))
			.px(px(12.))
			.rounded(px(8.))
			.border_1()
			.border_color(c(BORDER))
			.bg(c(WHITE))
			.flex()
			.items_center()
			.child(
				div()
					.flex_none()
					.size(px(36.))
					.rounded(px(6.))
					.bg(c(RED))
					.flex()
					.items_center()
					.justify_center()
					.child(t("PDF", 10., 12., 700., WHITE)),
			)
			.child(gap(0.).w(px(12.)))
			.child(
				div()
					.flex()
					.flex_col()
					.child(t("dashboard-audit.pdf", 14., 20., 600., INK))
					.child(t("PDF · 2.4 MB", 12., 16., 400., INK_2)),
			);

		let msg3 = div()
			.flex()
			.flex_none()
			.child(avatar("LF", LENA, 36., 8., 14., 20.))
			.child(gap(0.).w(px(8.)))
			.child(
				div()
					.flex_col()
					.flex()
					.child(name_line("Lena Fischer", "10:31 AM"))
					.child(body("Uploaded the component audit for the dashboard:"))
					.child(gap(6.))
					.child(file)
					.child(gap(4.))
					.child(body("Biggest gaps are empty states and the table density toggle.")),
			);

		let msg4 = div()
			.flex()
			.flex_none()
			.child(avatar("MK", MIRA, 36., 8., 14., 20.))
			.child(gap(0.).w(px(8.)))
			.child(
				div()
					.flex_col()
					.flex()
					.child(name_line("Mira Kowalski", "10:40 AM"))
					.child(body("Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.")),
			);

		let messages = rect(20., 104., 916., 560.)
			.flex()
			.flex_col()
			.child(day)
			.child(gap(8.))
			.child(msg1)
			.child(gap(16.))
			.child(msg2)
			.child(gap(16.))
			.child(new_div)
			.child(gap(16.))
			.child(msg3)
			.child(gap(16.))
			.child(msg4);

		let composer = rect(20., 640., 916., 96.)
			.child(rect(12., 12., 600., 20.).child(t("Message #design-system", 14., 20., 400., INK_3)))
			.child(
				rect(12., 60., 300., 28.)
					.flex()
					.items_center()
					.gap(px(12.))
					.child(
						div()
							.size(px(24.))
							.flex_none()
							.rounded_full()
							.bg(c(WASH))
							.flex()
							.items_center()
							.justify_center()
							.child(t("+", 16., 20., 500., INK_2)),
					)
					.child(t("Aa", 13., 20., 600., INK_2))
					.child(t("@", 14., 20., 500., INK_2)),
			)
			.child(
				div()
					.absolute()
					.right(px(8.))
					.top(px(60.))
					.h(px(28.))
					.px(px(12.))
					.rounded(px(6.))
					.bg(c(SEND))
					.flex()
					.items_center()
					.child(t("Send", 13., 20., 600., WHITE)),
			)
			.child(
				rect(0., 0., 916., 96.)
					.rounded(px(8.))
					.border_1()
					.border_color(c(0xBBBABB)),
			);

		let main = rect(324., 44., 956., 756.)
			.bg(c(WHITE))
			.child(header)
			.child(tabs)
			.child(messages)
			.child(composer);

		div()
			.relative()
			.size_full()
			.bg(c(WHITE))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(c(INK))
			.child(main)
			.child(sidebar)
			.child(rail)
			.child(top_bar)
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
