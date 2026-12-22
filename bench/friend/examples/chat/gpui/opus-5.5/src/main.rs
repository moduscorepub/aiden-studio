//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use gpui::{
	App, Bounds, Context, Div, FontWeight, HeadlessAppContext, Window, WindowBounds, WindowOptions, div, prelude::*,
	px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

/// The root view: everything the window shows.
struct Root;

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		div()
			.relative()
			.size_full()
			.bg(rgb(WHITE))
			.font_family("Geist")
			.child(top_bar())
			.child(rail())
			.child(sidebar())
			.child(main_area())
	}
}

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

/// A person: initials and avatar color.
#[derive(Clone, Copy)]
struct Person(&'static str, u32);
const PRIYA: Person = Person("PR", 0x0B7A75);
const TOMAS: Person = Person("TO", 0xC2410C);
const LENA: Person = Person("LF", 0x9D174D);
const MIRA: Person = Person("MK", 0x1D4ED8);

/// Geist's ascent and descent per unit of font size (hhea).
const ASCENT: f32 = 1.005;
const DESCENT: f32 = 0.295;

/// How far to move text of `size` in a line `line` tall so its baseline sits
/// where a browser puts it (whole-pixel ascent and descent, baseline snapped
/// down to a pixel) rather than where GPUI does (fractional metrics).
fn baseline_shift(size: f32, line: f32) -> f32 {
	let gpui = (line - size * (ASCENT + DESCENT)) / 2. + size * ASCENT;
	let (ascent, descent) = ((size * ASCENT).round(), (size * DESCENT).round());
	((line - ascent - descent) / 2. + ascent).floor() - gpui
}

/// Text in Geist at `size`/`line` and `weight`, in `color`.
fn text(s: &'static str, size: f32, line: f32, weight: f32, color: u32) -> Div {
	div()
		.flex_shrink_0()
		.relative()
		.top(px(baseline_shift(size, line)))
		.text_size(px(size))
		.line_height(px(line))
		.font_weight(FontWeight(weight))
		.text_color(rgb(color))
		.child(s)
}

/// A rounded square `side` wide in the person's color with centered initials.
fn avatar(p: Person, side: f32, radius: f32, size: f32, line: f32) -> Div {
	div()
		.flex_shrink_0()
		.relative()
		.size(px(side))
		.rounded(px(radius))
		.bg(rgb(p.1))
		.flex()
		.items_center()
		.justify_center()
		.child(text(p.0, size, line, 700., WHITE))
}

/// A presence dot on an avatar's bottom-right corner, ringed in `ring`.
fn presence(ring: u32, online: bool) -> Div {
	div()
		.absolute()
		.right(px(-5.))
		.bottom(px(-5.))
		.size(px(10.))
		.rounded_full()
		.bg(rgb(ring))
		.flex()
		.items_center()
		.justify_center()
		.child(div().size(px(6.)).rounded_full().bg(rgb(if online { GREEN } else { PLUM_INK_3 })))
}

fn top_bar() -> Div {
	div()
		.absolute()
		.left_0()
		.top_0()
		.w(px(1280.))
		.h(px(44.))
		.bg(rgb(NIGHT))
		.child(
			div()
				.absolute()
				.left(px(360.))
				.top(px(8.))
				.w(px(560.))
				.h(px(28.))
				.rounded(px(6.))
				.bg(rgb(PLUM_FIELD))
				.pl(px(12.))
				.flex()
				.items_center()
				.child(text("Search Northwind", 13., 20., 400., PLUM_INK)),
		)
		.child(
			div()
				.absolute()
				.left(px(1240.))
				.top(px(8.))
				.child(avatar(MIRA, 28., 6., 11., 16.).child(presence(NIGHT, true))),
		)
}

fn rail() -> Div {
	let tile = |top: f32, bg: u32, label: &'static str, size: f32, line: f32, weight: f32, color: u32| {
		div()
			.absolute()
			.left(px(14.))
			.top(px(top))
			.size(px(36.))
			.rounded(px(8.))
			.bg(rgb(bg))
			.flex()
			.items_center()
			.justify_center()
			.child(text(label, size, line, weight, color))
	};
	div()
		.absolute()
		.left_0()
		.top(px(44.))
		.w(px(64.))
		.h(px(756.))
		.bg(rgb(NIGHT))
		.child(tile(12., WHITE, "N", 16., 20., 700., PLUM))
		.child(tile(60., AMBER, "D", 16., 20., 700., NIGHT))
		.child(tile(108., PLUM_FIELD, "+", 20., 24., 400., PLUM_INK))
}

/// A sidebar row: 28 tall, content from 12px in.
fn row() -> Div {
	div()
		.flex_shrink_0()
		.h(px(28.))
		.pl(px(12.))
		.pr(px(8.))
		.rounded(px(6.))
		.flex()
		.items_center()
}

fn badge(count: &'static str) -> Div {
	div()
		.ml_auto()
		.h(px(18.))
		.px(px(6.))
		.rounded(px(9.))
		.bg(rgb(RED))
		.flex()
		.items_center()
		.child(text(count, 12., 16., 700., WHITE))
}

fn section(label: &'static str) -> Div {
	row().mt(px(16.)).child(text(label, 13., 20., 500., PLUM_INK_3))
}

fn channel(name: &'static str, selected: bool, unread: bool) -> Div {
	let (color, weight) = if selected || unread { (WHITE, if unread { 700. } else { 400. }) } else { (PLUM_INK, 400.) };
	let r = row()
		.child(div().w(px(16.)).child(text("#", 14., 20., weight, color)))
		.child(text(name, 14., 20., weight, color));
	if selected { r.bg(rgb(BLUE)) } else { r }
}

fn person_row(p: Person, name: &'static str, online: bool, unread: bool) -> Div {
	let (color, weight) = if unread { (WHITE, 700.) } else { (PLUM_INK, 400.) };
	row()
		.child(avatar(p, 20., 4., 9., 12.).child(presence(PLUM, online)))
		.child(text(name, 14., 20., weight, color).ml(px(8.)))
}

fn sidebar() -> Div {
	div()
		.absolute()
		.left(px(64.))
		.top(px(44.))
		.w(px(260.))
		.h(px(756.))
		.bg(rgb(PLUM))
		.border_r_1()
		.border_color(rgb(PLUM_LINE))
		.flex()
		.flex_col()
		.child(
			div()
				.flex_shrink_0()
				.relative()
				.h(px(52.))
				.child(bottom_line(PLUM_LINE))
				.pl(px(16.))
				.pr(px(16.))
				.flex()
				.items_center()
				.child(text("Northwind", 18., 24., 700., WHITE))
				.child(
					div()
						.ml_auto()
						.size(px(28.))
						.rounded(px(6.))
						.bg(rgb(WHITE))
						.flex()
						.items_center()
						.justify_center()
						.child(text("+", 18., 20., 600., PLUM)),
				),
		)
		.child(
			div()
				.flex()
				.flex_col()
				.pt(px(8.))
				.px(px(8.))
				.child(row().child(text("Threads", 14., 20., 400., PLUM_INK)))
				.child(row().child(text("Mentions & reactions", 14., 20., 400., PLUM_INK)).child(badge("2")))
				.child(row().child(text("Drafts & sent", 14., 20., 400., PLUM_INK)))
				.child(section("Channels"))
				.child(channel("general", false, false))
				.child(channel("design-system", true, false))
				.child(channel("engineering", false, true))
				.child(channel("launches", false, false))
				.child(channel("random", false, false))
				.child(section("Direct messages"))
				.child(person_row(PRIYA, "Priya Raman", true, false))
				.child(person_row(TOMAS, "Tomás Ortega", false, false))
				.child(person_row(LENA, "Lena Fischer", true, true).child(badge("1")))
				.child(
					person_row(MIRA, "Mira Kowalski", true, false)
						.child(text("you", 13., 20., 400., PLUM_INK_3).ml(px(6.))),
				),
		)
}

fn channel_header() -> Div {
	// The white ring is a white tile behind the colored one, so no color
	// bleeds past the ring's antialiased outer edge.
	let tile = |p: Person| {
		div()
			.flex_shrink_0()
			.size(px(24.))
			.p(px(2.))
			.rounded(px(6.))
			.bg(rgb(WHITE))
			.child(div().size_full().rounded(px(4.)).bg(rgb(p.1)))
	};
	div()
		.flex_shrink_0()
		.relative()
		.h(px(52.))
		.px(px(20.))
		.child(bottom_line(LINE))
		.flex()
		.items_center()
		.child(text("# design-system", 18., 24., 700., INK))
		.child(
			div()
				.ml_auto()
				.h(px(32.))
				.pl(px(4.))
				.pr(px(10.))
				.border_1()
				.border_color(rgb(BORDER))
				.rounded(px(8.))
				.flex()
				.items_center()
				.child(tile(PRIYA))
				.child(tile(TOMAS).ml(px(-6.)))
				.child(tile(LENA).ml(px(-6.)))
				.child(text("24", 13., 20., 600., INK_2).ml(px(6.))),
		)
}

/// A 1px line along a header's bottom edge, drawn over its 52px height so
/// the header's content centers in all of it.
fn bottom_line(color: u32) -> Div {
	div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(rgb(color))
}

fn tabs() -> Div {
	let tab = |label: &'static str, selected: bool| {
		let t = div()
			.relative()
			.h_full()
			.flex()
			.items_center()
			.child(text(label, 13., 20., if selected { 600. } else { 500. }, if selected { INK } else { INK_2 }));
		if selected {
			t.child(div().absolute().left_0().right_0().bottom_0().h(px(2.)).bg(rgb(INK)))
		} else {
			t
		}
	};
	div()
		.flex_shrink_0()
		.relative()
		.h(px(36.))
		.child(bottom_line(LINE))
		.child(
			div()
				.size_full()
				.px(px(20.))
				.flex()
				.gap(px(24.))
				.child(tab("Messages", true))
				.child(tab("Files", false))
				.child(tab("Pins", false)),
		)
}

fn day_divider() -> Div {
	div()
		.flex_shrink_0()
		.relative()
		.h(px(24.))
		.flex()
		.justify_center()
		.child(div().absolute().left_0().right_0().top(px(11.)).h(px(1.)).bg(rgb(LINE)))
		.child(
			div()
				.h(px(24.))
				.px(px(12.))
				.rounded(px(12.))
				.border_1()
				.border_color(rgb(BORDER))
				.bg(rgb(WHITE))
				.flex()
				.items_center()
				.child(text("Today", 12., 16., 600., INK)),
		)
}

/// A message: avatar, then a column with the name line and `body`.
fn message(p: Person, name: &'static str, time: &'static str, body: Div) -> Div {
	div()
		.flex_shrink_0()
		.flex()
		.gap(px(8.))
		.child(avatar(p, 36., 8., 14., 20.))
		.child(
			div()
				.w(px(872.))
				.flex()
				.flex_col()
				.child(
					div()
						.h(px(22.))
						.flex()
						.gap(px(8.))
						.child(text(name, 15., 22., 700., INK))
						// 4px down puts its baseline on the name's.
						.child(text(time, 12., 16., 400., INK_2).mt(px(4.))),
				)
				.child(body),
		)
}

fn body(s: &'static str) -> Div {
	div().text_size(px(15.)).line_height(px(22.)).text_color(rgb(INK)).child(s)
}

fn reaction(bg: u32, border: u32, dot: u32, count: &'static str, color: u32) -> Div {
	div()
		.h(px(24.))
		.pl(px(6.))
		.pr(px(8.))
		.rounded(px(12.))
		.border_1()
		.border_color(rgb(border))
		.bg(rgb(bg))
		.flex()
		.items_center()
		.gap(px(4.))
		.child(div().size(px(14.)).rounded_full().bg(rgb(dot)))
		.child(text(count, 12., 16., 600., color))
}

fn messages() -> Div {
	let priya = div()
		.child(body(
			"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off.",
		))
		.child(
			div()
				.mt(px(6.))
				.flex()
				.gap(px(6.))
				.child(reaction(BLUE_WASH, SKY, AMBER, "3", BLUE))
				.child(reaction(WASH, WASH, GREEN, "2", INK)),
		);
	let tomas = div()
		.child(
			div()
				.flex()
				.items_center()
				.h(px(22.))
				.child(body("Ported the button and input specs to the new tokens.\u{00a0}"))
				.child(
					div()
						.h(px(20.))
						.px(px(2.))
						.rounded(px(4.))
						.bg(rgb(BLUE_WASH))
						.flex()
						.items_center()
						.child(text("@Priya Raman", 15., 22., 500., BLUE)),
				)
				.child(body("\u{00a0}can you check the focus states before Thursday?")),
		)
		.child(
			div()
				.mt(px(4.))
				.h(px(28.))
				.flex()
				.items_center()
				.child(avatar(PRIYA, 20., 4., 9., 12.))
				.child(avatar(LENA, 20., 4., 9., 12.).ml(px(4.)))
				.child(text("3 replies", 13., 20., 700., BLUE).ml(px(8.)))
				.child(text("Last reply 12 minutes ago", 13., 20., 400., INK_2).ml(px(8.))),
		);
	let new_divider = div()
		.flex_shrink_0()
		.h(px(16.))
		.flex()
		.child(div().flex_1().mt(px(8.)).h(px(1.)).bg(rgb(RED)).mr(px(8.)))
		.child(text("New", 12., 16., 700., RED));
	let lena = div()
		.child(body("Uploaded the component audit for the dashboard:"))
		.child(
			div()
				.mt(px(6.))
				.w(px(360.))
				.h(px(60.))
				.px(px(12.))
				.bg(rgb(WHITE))
				.border_1()
				.border_color(rgb(BORDER))
				.rounded(px(8.))
				.flex()
				.items_center()
				.gap(px(12.))
				.child(
					div()
						.size(px(36.))
						.rounded(px(6.))
						.bg(rgb(RED))
						.flex()
						.items_center()
						.justify_center()
						.child(text("PDF", 10., 12., 700., WHITE)),
				)
				.child(
					div()
						.flex()
						.flex_col()
						.child(text("dashboard-audit.pdf", 14., 20., 600., INK))
						.child(text("PDF · 2.4 MB", 12., 16., 400., INK_2)),
				),
		)
		.child(body("Biggest gaps are empty states and the table density toggle.").mt(px(4.)));
	div()
		.flex()
		.flex_col()
		.px(px(20.))
		.pt(px(16.))
		.child(day_divider())
		.child(message(PRIYA, "Priya Raman", "10:02 AM", priya).mt(px(8.)))
		.child(message(TOMAS, "Tomás Ortega", "10:14 AM", tomas).mt(px(16.)))
		.child(new_divider.mt(px(16.)))
		.child(message(LENA, "Lena Fischer", "10:31 AM", lena).mt(px(16.)))
		.child(
			message(
				MIRA,
				"Mira Kowalski",
				"10:40 AM",
				body("Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here."),
			)
			.mt(px(16.)),
		)
}

fn composer() -> Div {
	div()
		.absolute()
		.left(px(20.))
		.top(px(640.))
		.w(px(916.))
		.h(px(96.))
		.bg(rgb(WHITE))
		.border_1()
		.border_color(rgb(0xBBBABB))
		.rounded(px(8.))
		.child(
			div()
				.absolute()
				.left(px(11.))
				.top(px(11.))
				.child(text("Message #design-system", 14., 20., 400., INK_3)),
		)
		.child(
			div()
				.absolute()
				.left(px(11.))
				.right(px(7.))
				.bottom(px(7.))
				.h(px(28.))
				.flex()
				.items_center()
				.gap(px(12.))
				.child(
					div()
						.size(px(24.))
						.rounded_full()
						.bg(rgb(WASH))
						.flex()
						.items_center()
						.justify_center()
						.child(text("+", 16., 20., 500., INK_2)),
				)
				.child(text("Aa", 13., 20., 600., INK_2))
				.child(text("@", 14., 20., 500., INK_2))
				.child(
					div()
						.ml_auto()
						.h(px(28.))
						.px(px(12.))
						.rounded(px(6.))
						.bg(rgb(SEND))
						.flex()
						.items_center()
						.child(text("Send", 13., 20., 600., WHITE)),
				),
		)
}

fn main_area() -> Div {
	div()
		.absolute()
		.left(px(324.))
		.top(px(44.))
		.w(px(956.))
		.h(px(756.))
		.bg(rgb(WHITE))
		.flex()
		.flex_col()
		.child(channel_header())
		.child(tabs())
		.child(messages())
		.child(composer())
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
