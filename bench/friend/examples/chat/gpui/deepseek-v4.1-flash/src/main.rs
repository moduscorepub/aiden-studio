//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use gpui::{
	App, Bounds, Context, Div, FontWeight, HeadlessAppContext, Window, WindowBounds, WindowOptions,
	div, prelude::*, px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

// Palette.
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
const COMPOSER_BORDER: u32 = 0xBBBABB;

const PRIYA: u32 = 0x0B7A75;
const TOMAS: u32 = 0xC2410C;
const LENA: u32 = 0x9D174D;
const MIRA: u32 = 0x1D4ED8;

fn text(s: impl Into<String>, size: f32, lh: f32, weight: f32, color: u32) -> Div {
	div()
		.text_size(px(size))
		.line_height(px(lh))
		.font_weight(FontWeight(weight))
		.text_color(rgb(color))
		.child(s.into())
}

/// Solid rounded square with centered initials.
fn initials_tile(
	initials: &'static str,
	color: u32,
	side: f32,
	radius: f32,
	size: f32,
	lh: f32,
) -> Div {
	div()
		.size(px(side))
		.flex_none()
		.rounded(px(radius))
		.bg(rgb(color))
		.flex()
		.items_center()
		.justify_center()
		.child(text(initials, size, lh, 700., 0xFFFFFF))
}

/// Presence dot: a ring-colored circle centered on the avatar's bottom-right corner.
fn presence_dot(ring: u32, dot: u32) -> Div {
	div()
		.absolute()
		.left(px(15.))
		.top(px(15.))
		.size(px(10.))
		.rounded_full()
		.bg(rgb(ring))
		.flex()
		.items_center()
		.justify_center()
		.child(div().size(px(6.)).rounded_full().bg(rgb(dot)))
}

/// 20×20 sidebar avatar with presence dot.
fn person_avatar(initials: &'static str, color: u32, dot: u32) -> Div {
	div()
		.relative()
		.flex_none()
		.child(initials_tile(initials, color, 20., 4., 9., 12.))
		.child(presence_dot(PLUM, dot))
}

/// Sidebar navigation row: 243×28, content starting 12px in, badge at the right.
fn nav_row() -> Div {
	div()
		.w(px(243.))
		.h(px(28.))
		.flex_none()
		.flex()
		.items_center()
		.pl(px(12.))
		.pr(px(8.))
}

fn badge(count: &'static str) -> Div {
	div()
		.h(px(18.))
		.px(px(6.))
		.rounded(px(9.))
		.bg(rgb(RED))
		.flex_none()
		.flex()
		.items_center()
		.child(text(count, 12., 16., 700., 0xFFFFFF))
}

fn section_label(label: &'static str) -> Div {
	div()
		.h(px(28.))
		.mt(px(16.))
		.pl(px(20.))
		.pb(px(2.))
		.flex()
		.items_center()
		.child(text(label, 13., 20., 500., PLUM_INK_3))
}

/// One DM button row in the members cluster: 24×24, 2px white border inside.
fn member_tile(color: u32, overlap: bool) -> Div {
	let mut tile = div()
		.size(px(24.))
		.flex_none()
		.rounded(px(6.))
		.bg(rgb(color))
		.border(px(2.))
		.border_color(rgb(0xFFFFFF));
	if overlap {
		tile = tile.ml(px(-6.));
	}
	tile
}

fn reaction(emoji: u32, count: &'static str, mine: bool) -> Div {
	let (fill, border, count_color) = if mine {
		(BLUE_WASH, SKY, BLUE)
	} else {
		(WASH, WASH, INK)
	};
	div()
		.h(px(24.))
		.pl(px(6.))
		.pr(px(8.))
		.rounded(px(12.))
		.bg(rgb(fill))
		.border(px(1.))
		.border_color(rgb(border))
		.flex()
		.items_center()
		.child(div().size(px(14.)).flex_none().rounded_full().bg(rgb(emoji)))
		.child(
			div()
				.ml(px(4.))
				.child(text(count, 12., 16., 600., count_color)),
		)
}

/// Message row: 36px avatar at the left, 872px column 8px to its right.
fn message_row(avatar: Div, name: &'static str, time_str: &'static str, body: Div) -> Div {
	div()
		.flex()
		.items_start()
		.child(avatar)
		.child(
			div()
				.ml(px(8.))
				.w(px(872.))
				.flex_none()
				.flex()
				.flex_col()
				.child(
					div()
						.h(px(22.))
						.flex()
						.items_center()
						.child(text(name, 15., 22., 700., INK))
						.child(
							div()
								.ml(px(7.5))
								.pt(px(2.))
								.child(text(time_str, 12., 16., 400., INK_2)),
						),
				)
				.child(body),
		)
}

/// The root view: everything the window shows.
struct Root;

impl Render for Root {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
		let top_bar = div()
			.relative()
			.w_full()
			.h(px(44.))
			.flex_none()
			.bg(rgb(NIGHT))
			.child(
				div()
					.absolute()
					.left(px(360.))
					.top(px(8.))
					.w(px(560.))
					.h(px(28.))
					.bg(rgb(PLUM_FIELD))
					.rounded(px(6.))
					.flex()
					.items_center()
					.pl(px(12.))
					.pb(px(2.))
					.child(text("Search Northwind", 13., 20., 400., PLUM_INK)),
			)
			.child(
				div()
					.absolute()
					.right(px(12.))
					.top(px(8.))
					.child(initials_tile("MK", MIRA, 28., 6., 11., 16.))
					.child(
						div()
							.absolute()
							.left(px(23.))
							.top(px(23.))
							.size(px(10.))
							.rounded_full()
							.bg(rgb(NIGHT))
							.flex()
							.items_center()
							.justify_center()
							.child(div().size(px(6.)).rounded_full().bg(rgb(GREEN))),
					),
			);

		let rail = div()
			.w(px(64.))
			.h_full()
			.flex_none()
			.bg(rgb(NIGHT))
			.flex()
			.flex_col()
			.items_center()
			.pt(px(12.))
			.gap(px(12.))
			.child(
				div()
					.size(px(36.))
					.rounded(px(8.))
					.bg(rgb(0xFFFFFF))
					.flex()
					.items_center()
					.justify_center()
					.child(text("N", 16., 20., 700., PLUM)),
			)
			.child(
				div()
					.size(px(36.))
					.rounded(px(8.))
					.bg(rgb(AMBER))
					.flex()
					.items_center()
					.justify_center()
					.child(text("D", 16., 20., 700., NIGHT)),
			)
			.child(
				div()
					.size(px(36.))
					.rounded(px(8.))
					.bg(rgb(PLUM_FIELD))
					.flex()
					.items_center()
					.justify_center()
					.child(text("+", 20., 24., 400., PLUM_INK)),
			);

		let sidebar_header = div()
			.relative()
			.h(px(52.))
			.flex_none()
			.flex()
			.items_center()
			.justify_between()
			.pl(px(16.))
			.pr(px(16.))
			.child(
				div()
					.absolute()
					.left(px(0.))
					.right(px(0.))
					.bottom(px(0.))
					.h(px(1.))
					.bg(rgb(PLUM_LINE)),
			)
			.child(text("Northwind", 18., 24., 700., 0xFFFFFF))
			.child(
				div()
					.size(px(28.))
					.rounded(px(6.))
					.bg(rgb(0xFFFFFF))
					.flex()
					.items_center()
					.justify_center()
					.child(text("+", 18., 20., 600., PLUM)),
			);

		let channel_row = |label: &'static str, selected: bool, unread: bool| -> Div {
			let row = nav_row();
			let row = if selected {
				row.bg(rgb(BLUE)).rounded(px(6.))
			} else {
				row
			};
			let color = if selected {
				0xFFFFFF
			} else if unread {
				0xFFFFFF
			} else {
				PLUM_INK
			};
			let weight = if unread { 700. } else { 400. };
			row.child(
				div()
					.w(px(16.))
					.flex_none()
					.child(text("#", 14., 20., weight, color)),
			)
			.child(text(label, 14., 20., weight, color))
		};

		let dm_row =
			|avatar: Div, name: &'static str, unread: bool, trailing: Option<&'static str>, count: Option<&'static str>| -> Div {
				let color = if unread { 0xFFFFFF } else { PLUM_INK };
				let weight = if unread { 700. } else { 400. };
				let mut row = nav_row()
					.child(avatar)
					.child(
						div()
							.ml(px(8.))
							.child(text(name, 14., 20., weight, color)),
					);
				if let Some(t) = trailing {
					row = row.child(
						div()
							.ml(px(6.))
							.child(text(t, 13., 20., 400., PLUM_INK_3)),
					);
				}
				if let Some(c) = count {
					row = row.child(div().flex_1()).child(badge(c));
				}
				row
			};

		let sidebar = div()
			.w(px(260.))
			.h_full()
			.flex_none()
			.bg(rgb(PLUM))
			.border_r(px(1.))
			.border_color(rgb(PLUM_LINE))
			.flex()
			.flex_col()
			.child(sidebar_header)
			.child(
				div()
					.pt(px(8.))
					.pr(px(8.))
					.flex()
					.flex_col()
					.child(
						div()
							.pl(px(8.))
							.child(
								nav_row()
									.child(text("Threads", 14., 20., 400., PLUM_INK)),
							)
							.child(
								nav_row()
									.child(text("Mentions & reactions", 14., 20., 400., PLUM_INK))
									.child(div().flex_1())
									.child(badge("2")),
							)
							.child(
								nav_row()
									.child(text("Drafts & sent", 14., 20., 400., PLUM_INK)),
							),
					)
					.child(section_label("Channels"))
					.child(
						div()
							.pl(px(8.))
							.child(channel_row("general", false, false))
							.child(channel_row("design-system", true, false))
							.child(channel_row("engineering", false, true))
							.child(channel_row("launches", false, false))
							.child(channel_row("random", false, false)),
					)
					.child(section_label("Direct messages"))
					.child(
						div()
							.pl(px(8.))
							.child(dm_row(
								person_avatar("PR", PRIYA, GREEN),
								"Priya Raman",
								false,
								None,
								None,
							))
							.child(dm_row(
								person_avatar("TO", TOMAS, PLUM_INK_3),
								"Tomás Ortega",
								false,
								None,
								None,
							))
							.child(dm_row(
								person_avatar("LF", LENA, GREEN),
								"Lena Fischer",
								true,
								None,
								Some("1"),
							))
							.child(dm_row(
								person_avatar("MK", MIRA, GREEN),
								"Mira Kowalski",
								false,
								Some("you"),
								None,
							)),
					),
			);

		// Channel header.
		let channel_header = div()
			.relative()
			.h(px(52.))
			.flex_none()
			.flex()
			.items_center()
			.justify_between()
			.px(px(20.))
			.child(
				div()
					.absolute()
					.left(px(0.))
					.right(px(0.))
					.bottom(px(0.))
					.h(px(1.))
					.bg(rgb(LINE)),
			)
			.child(text("# design-system", 18., 24., 700., INK))
			.child(
				div()
					.h(px(32.))
					.w(px(98.))
					.pl(px(4.))
					.pr(px(10.))
					.rounded(px(8.))
					.border(px(1.))
					.border_color(rgb(BORDER))
					.flex()
					.items_center()
					.child(member_tile(PRIYA, false))
					.child(member_tile(TOMAS, true))
					.child(member_tile(LENA, true))
					.child(
						div()
							.ml(px(6.))
							.pb(px(2.))
							.child(text("24", 13., 20., 600., INK_2)),
					),
			);

		// Tabs.
		let tab = |label: &'static str, selected: bool| -> Div {
			let base = div()
				.h_full()
				.pb(px(2.))
				.flex()
				.items_center()
				.relative()
				.child(text(
					label,
					13.,
					20.,
					if selected { 600. } else { 500. },
					if selected { INK } else { INK_2 },
				));
			if selected {
				base.child(
					div()
						.absolute()
						.left(px(0.))
						.right(px(1.))
						.bottom(px(0.))
						.h(px(2.))
						.bg(rgb(INK)),
				)
			} else {
				base
			}
		};
		let tabs = div()
			.relative()
			.h(px(36.))
			.flex_none()
			.px(px(20.))
			.flex()
			.items_center()
			.gap(px(24.))
			.child(
				div()
					.absolute()
					.left(px(0.))
					.right(px(0.))
					.bottom(px(0.))
					.h(px(1.))
					.bg(rgb(LINE)),
			)
			.child(tab("Messages", true))
			.child(tab("Files", false))
			.child(tab("Pins", false));

		// Day divider.
		let day_divider = div()
			.mt(px(16.))
			.h(px(24.))
			.w_full()
			.relative()
			.flex_none()
			.flex()
			.items_center()
			.justify_center()
			.child(
				div()
					.absolute()
					.left(px(0.))
					.right(px(0.))
					.top(px(11.5))
					.h(px(1.))
					.bg(rgb(LINE)),
			)
			.child(
				div()
					.relative()
					.h(px(24.))
					.w(px(60.))
					.rounded(px(12.))
					.bg(rgb(0xFFFFFF))
					.border(px(1.))
					.border_color(rgb(BORDER))
					.flex()
					.items_center()
					.justify_center()
					.child(text("Today", 12., 16., 600., INK)),
			);

		// Message 1: Priya.
		let priya_body = div()
			.flex()
			.flex_col()
			.child(text(
				"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off.",
				15.,
				22.,
				400.,
				INK,
			))
			.child(
				div()
					.mt(px(6.))
					.flex()
					.gap(px(6.))
					.child(reaction(AMBER, "3", true))
					.child(reaction(GREEN, "2", false)),
			);
		let msg_priya = message_row(
			initials_tile("PR", PRIYA, 36., 8., 14., 20.),
			"Priya Raman",
			"10:02 AM",
			priya_body,
		);

		// Message 2: Tomás.
		let tomas_body = div()
			.flex()
			.flex_col()
			.child(
				div()
					.flex()
					.items_center()
					.child(text(
						"Ported the button and input specs to the new tokens.",
						15.,
						22.,
						400.,
						INK,
					))
					.child(
						div()
							.ml(px(4.))
							.mr(px(4.))
							.h(px(20.))
							.pl(px(2.))
							.pr(px(1.5))
							.rounded(px(4.))
							.bg(rgb(BLUE_WASH))
							.flex()
							.items_center()
							.child(text("@Priya Raman", 15., 20., 500., BLUE)),
					)
					.child(text(
						"can you check the focus states before Thursday?",
						15.,
						22.,
						400.,
						INK,
					)),
			)
			.child(
				div()
					.mt(px(4.))
					.h(px(28.))
					.flex()
					.items_center()
					.child(initials_tile("PR", PRIYA, 20., 4., 9., 12.))
					.child(
						div()
							.ml(px(4.))
							.child(initials_tile("LF", LENA, 20., 4., 9., 12.)),
					)
					.child(
						div()
							.ml(px(8.))
							.pb(px(2.))
							.child(text("3 replies", 13., 20., 700., BLUE)),
					)
					.child(
						div()
							.ml(px(8.))
							.pb(px(2.))
							.child(text("Last reply 12 minutes ago", 13., 20., 400., INK_2)),
					),
			);
		let msg_tomas = message_row(
			initials_tile("TO", TOMAS, 36., 8., 14., 20.),
			"Tomás Ortega",
			"10:14 AM",
			tomas_body,
		);

		// New messages divider.
		let new_divider = div()
			.mt(px(16.))
			.h(px(16.))
			.w_full()
			.flex_none()
			.flex()
			.items_center()
			.child(div().flex_1().h(px(1.)).mt(px(1.)).bg(rgb(RED)))
			.child(
				div()
					.ml(px(8.))
					.child(text("New", 12., 16., 700., RED)),
			);

		// Message 3: Lena with file card.
		let file_card = div()
			.mt(px(6.))
			.w(px(360.))
			.h(px(60.))
			.flex_none()
			.rounded(px(8.))
			.bg(rgb(0xFFFFFF))
			.border(px(1.))
			.border_color(rgb(BORDER))
			.pl(px(12.))
			.pr(px(12.))
			.flex()
			.items_center()
			.child(
				div()
					.size(px(36.))
					.flex_none()
					.rounded(px(6.))
					.bg(rgb(RED))
					.flex()
					.items_center()
					.justify_center()
					.child(text("PDF", 10., 12., 700., 0xFFFFFF)),
			)
			.child(
				div()
					.ml(px(12.))
					.flex()
					.flex_col()
					.child(text("dashboard-audit.pdf", 14., 20., 600., INK))
					.child(text("PDF · 2.4 MB", 12., 16., 400., INK_2)),
			);
		let lena_body = div()
			.flex()
			.flex_col()
			.child(text(
				"Uploaded the component audit for the dashboard:",
				15.,
				22.,
				400.,
				INK,
			))
			.child(file_card)
			.child(
				div()
					.mt(px(4.))
					.child(text(
						"Biggest gaps are empty states and the table density toggle.",
						15.,
						22.,
						400.,
						INK,
					)),
			);
		let msg_lena = message_row(
			initials_tile("LF", LENA, 36., 8., 14., 20.),
			"Lena Fischer",
			"10:31 AM",
			lena_body,
		);

		// Message 4: Mira.
		let mira_body = div().child(text(
			"Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.",
			15.,
			22.,
			400.,
			INK,
		));
		let msg_mira = message_row(
			initials_tile("MK", MIRA, 36., 8., 14., 20.),
			"Mira Kowalski",
			"10:40 AM",
			mira_body,
		);

		// Composer.
		let composer = div()
			.absolute()
			.left(px(20.))
			.right(px(20.))
			.bottom(px(20.))
			.h(px(96.))
			.rounded(px(8.))
			.bg(rgb(0xFFFFFF))
			.border(px(1.))
			.border_color(rgb(COMPOSER_BORDER))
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
					.justify_between()
					.child(
						div()
							.flex()
							.items_center()
							.gap(px(12.))
							.child(
								div()
									.size(px(24.))
									.pb(px(2.))
									.rounded_full()
									.bg(rgb(WASH))
									.flex()
									.items_center()
									.justify_center()
									.child(text("+", 16., 20., 500., INK_2)),
							)
							.child(div().pb(px(2.)).child(text("Aa", 13., 20., 600., INK_2)))
							.child(text("@", 14., 20., 500., INK_2)),
					)
					.child(
						div()
							.h(px(28.))
							.w(px(56.))
							.pl(px(2.))
							.pb(px(2.))
							.rounded(px(6.))
							.bg(rgb(SEND))
							.flex()
							.items_center()
							.justify_center()
							.child(text("Send", 13., 20., 600., 0xFFFFFF)),
					),
			);

		let main_area = div()
			.relative()
			.flex_1()
			.h_full()
			.min_w(px(0.))
			.bg(rgb(0xFFFFFF))
			.flex()
			.flex_col()
			.child(channel_header)
			.child(tabs)
			.child(
				div()
					.px(px(20.))
					.flex()
					.flex_col()
					.child(day_divider)
					.child(div().mt(px(8.)).child(msg_priya))
					.child(div().mt(px(16.)).child(msg_tomas))
					.child(new_divider)
					.child(div().mt(px(16.)).child(msg_lena))
					.child(div().mt(px(16.)).child(msg_mira)),
			)
			.child(composer);

		div()
			.size_full()
			.overflow_hidden()
			.bg(rgb(0xFFFFFF))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(rgb(INK))
			.flex()
			.flex_col()
			.child(top_bar)
			.child(
				div()
					.flex_1()
					.min_h(px(0.))
					.flex()
					.child(rail)
					.child(sidebar)
					.child(main_area),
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
