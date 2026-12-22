//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.
//! A static team-chat screen: top bar, workspace rail, channel sidebar, and the
//! `#design-system` conversation with its composer.

use rune::{AppSpec, Color, Cx, El, TextStyle, col, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

// Palette (hex, fed through `Color::srgb`).
const WHITE: u32 = 0xFFFFFF;
const NIGHT: u32 = 0x2D1030;
const PLUM: u32 = 0x3D1640;
const PLUM_LINE: u32 = 0x5B2E5E;
const PLUM_FIELD: u32 = 0x4F2A52;
const PLUM_INK: u32 = 0xD5C7D6;
const PLUM_INK3: u32 = 0xA895AA;
const INK: u32 = 0x1D1C1D;
const INK2: u32 = 0x616061;
const INK3: u32 = 0x8D8C8D;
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
const PR: u32 = 0x0B7A75;
const TO: u32 = 0xC2410C;
const LF: u32 = 0x9D174D;
const MK: u32 = 0x1D4ED8;

#[derive(Default)]
struct State;

fn c(hex: u32) -> Color {
	Color::srgb(hex)
}

fn txt(s: &str, size: f32, weight: f32, lh: f32, color: u32) -> El {
	text(s).font(TextStyle::new(size, weight).lh(lh)).color(c(color))
}

/// Rounded tile with initials centered in white bold, and an optional presence dot
/// (`(dot, ring)`) centered on its bottom-right corner.
fn avatar(initials: &str, sz: f32, r: f32, fill: u32, fs: f32, lh: f32, presence: Option<(u32, u32)>) -> El {
	let mut a = el()
		.size(sz, sz)
		.radius(r)
		.fill(c(fill))
		.center()
		.child(txt(initials, fs, 700.0, lh, WHITE));
	if let Some((dot, ring)) = presence {
		a = a.child(
			el()
				.absolute(sz - 5.0, sz - 5.0)
				.size(10.0, 10.0)
				.radius(5.0)
				.fill(c(ring))
				.child(el().absolute(2.0, 2.0).size(6.0, 6.0).radius(3.0).fill(c(dot))),
		);
	}
	a
}

fn badge(label: &str) -> El {
	row()
		.h(18.0)
		.px(6.0)
		.radius(9.0)
		.fill(c(RED))
		.center_y()
		.child(txt(label, 12.0, 700.0, 16.0, WHITE))
}

fn top_bar() -> El {
	el()
		.absolute(0.0, 0.0)
		.size(1280.0, 44.0)
		.fill(c(NIGHT))
		.child(
			row()
				.absolute(360.0, 8.0)
				.size(560.0, 28.0)
				.radius(6.0)
				.fill(c(PLUM_FIELD))
				.center_y()
				.pl(12.0)
				.child(txt("Search Northwind", 13.0, 400.0, 20.0, PLUM_INK)),
		)
		.child(
			avatar("MK", 28.0, 6.0, MK, 11.0, 16.0, Some((GREEN, NIGHT)))
				.absolute(1240.0, 8.0),
		)
}

fn workspace_rail() -> El {
	let tile = |y: f32, fill: u32, label: &str, fs: f32, lh: f32, weight: f32, ink: u32| {
		el()
			.absolute(14.0, y)
			.size(36.0, 36.0)
			.radius(8.0)
			.fill(c(fill))
			.center()
			.child(txt(label, fs, weight, lh, ink))
	};
	el()
		.absolute(0.0, 44.0)
		.size(64.0, 756.0)
		.fill(c(NIGHT))
		.child(tile(12.0, WHITE, "N", 16.0, 20.0, 700.0, PLUM))
		.child(tile(60.0, AMBER, "D", 16.0, 20.0, 700.0, NIGHT))
		.child(tile(108.0, PLUM_FIELD, "+", 20.0, 24.0, 400.0, PLUM_INK))
}

fn channel_row(y: f32, name: &str, selected: bool, unread: bool) -> El {
	let ink = if selected || unread { WHITE } else { PLUM_INK };
	let weight = if unread { 700.0 } else { 400.0 };
	let mut r = row()
		.absolute(8.0, y)
		.size(243.0, 28.0)
		.center_y()
		.pl(12.0);
	if selected {
		r = r.radius(6.0).fill(c(BLUE));
	}
	r.child(el().w(16.0).child(txt("#", 14.0, weight, 20.0, ink)))
		.child(txt(name, 14.0, weight, 20.0, ink))
}

fn dm_row(
	y: f32,
	initials: &str,
	color: u32,
	name: &str,
	away: bool,
	unread: bool,
	badge_label: Option<&str>,
	is_you: bool,
) -> El {
	let ink = if unread { WHITE } else { PLUM_INK };
	let weight = if unread { 700.0 } else { 400.0 };
	let dot = if away { PLUM_INK3 } else { GREEN };
	let mut label = row()
		.center_y()
		.child(txt(name, 14.0, weight, 20.0, ink));
	if is_you {
		label = label.child(txt("you", 13.0, 400.0, 20.0, PLUM_INK3).ml(6.0));
	}
	let group = row()
		.center_y()
		.gap(8.0)
		.child(avatar(initials, 20.0, 4.0, color, 9.0, 12.0, Some((dot, PLUM))))
		.child(label);
	let mut r = row()
		.absolute(8.0, y)
		.size(243.0, 28.0)
		.center_y()
		.pl(12.0)
		.pr(8.0);
	if let Some(b) = badge_label {
		r = r.justify_between().child(group).child(badge(b));
	} else {
		r = r.child(group);
	}
	r
}

fn channel_sidebar() -> El {
	el()
		.absolute(64.0, 44.0)
		.size(260.0, 756.0)
		.fill(c(PLUM))
		.child(el().absolute(259.0, 0.0).w(1.0).h(756.0).fill(c(PLUM_LINE)))
		// Header
		.child(txt("Northwind", 18.0, 700.0, 24.0, WHITE).absolute(16.0, 14.0))
		.child(
			el()
				.absolute(215.0, 12.0)
				.size(28.0, 28.0)
				.radius(6.0)
				.fill(c(WHITE))
				.center()
				.child(txt("+", 18.0, 600.0, 20.0, PLUM)),
		)
		.child(el().absolute(0.0, 51.0).size(259.0, 1.0).fill(c(PLUM_LINE)))
		// Top rows
		.child(
			row()
				.absolute(8.0, 60.0)
				.size(243.0, 28.0)
				.center_y()
				.pl(12.0)
				.child(txt("Threads", 14.0, 400.0, 20.0, PLUM_INK)),
		)
		.child(
			row()
				.absolute(8.0, 88.0)
				.size(243.0, 28.0)
				.center_y()
				.pl(12.0)
				.pr(8.0)
				.justify_between()
				.child(txt("Mentions & reactions", 14.0, 400.0, 20.0, PLUM_INK))
				.child(badge("2")),
		)
		.child(
			row()
				.absolute(8.0, 116.0)
				.size(243.0, 28.0)
				.center_y()
				.pl(12.0)
				.child(txt("Drafts & sent", 14.0, 400.0, 20.0, PLUM_INK)),
		)
		// Channels
		.child(txt("Channels", 13.0, 500.0, 20.0, PLUM_INK3).absolute(20.0, 164.0))
		.child(channel_row(188.0, "general", false, false))
		.child(channel_row(216.0, "design-system", true, false))
		.child(channel_row(244.0, "engineering", false, true))
		.child(channel_row(272.0, "launches", false, false))
		.child(channel_row(300.0, "random", false, false))
		// Direct messages
		.child(txt("Direct messages", 13.0, 500.0, 20.0, PLUM_INK3).absolute(20.0, 348.0))
		.child(dm_row(372.0, "PR", PR, "Priya Raman", false, false, None, false))
		.child(dm_row(400.0, "TO", TO, "Tomás Ortega", true, false, None, false))
		.child(dm_row(428.0, "LF", LF, "Lena Fischer", false, true, Some("1"), false))
		.child(dm_row(456.0, "MK", MK, "Mira Kowalski", false, false, None, true))
}

/// Name line: bold name, then the time sharing its baseline.
fn name_line(y: f32, name: &str, time: &str) -> El {
	row()
		.absolute(64.0, y)
		.w(872.0)
		.items_baseline()
		.gap(8.0)
		.child(txt(name, 15.0, 700.0, 22.0, INK))
		.child(txt(time, 12.0, 400.0, 16.0, INK2))
}

fn member_tile(fill: u32) -> El {
	el()
		.size(24.0, 24.0)
		.radius(6.0)
		.fill(c(fill))
		.border(2.0, c(WHITE))
}

fn reaction(dot: u32, count: &str, yours: bool) -> El {
	row()
		.h(24.0)
		.pl(7.0)
		.pr(9.0)
		.gap(4.0)
		.radius(12.0)
		.center_y()
		.fill(c(if yours { BLUE_WASH } else { WASH }))
		.border(1.0, c(if yours { SKY } else { WASH }))
		.child(el().size(14.0, 14.0).radius(7.0).fill(c(dot)))
		.child(txt(count, 12.0, 600.0, 16.0, if yours { BLUE } else { INK }))
}

fn tab(label: &str, selected: bool) -> El {
	let mut t = el()
		.h(36.0)
		.w_fit()
		.center()
		.child(txt(label, 13.0, if selected { 600.0 } else { 500.0 }, 20.0, if selected { INK } else { INK2 }));
	if selected {
		t = t.child(el().absolute(0.0, 34.0).w_full().h(2.0).fill(c(INK)));
	}
	t
}

fn main_area() -> El {
	el()
		.absolute(324.0, 44.0)
		.size(956.0, 756.0)
		.fill(c(WHITE))
		// Channel header
		.child(txt("# design-system", 18.0, 700.0, 24.0, INK).absolute(20.0, 14.0))
		.child(el().absolute(0.0, 51.0).w_full().h(1.0).fill(c(LINE)))
		.child(
			row()
				.pin(None, Some(10.0), Some(20.0), None)
				.h(32.0)
				.center_y()
				.pl(5.0)
				.pr(11.0)
				.radius(8.0)
				.border(1.0, c(BORDER))
				.child(member_tile(PR))
				.child(member_tile(TO).ml(-6.0))
				.child(member_tile(LF).ml(-6.0))
				.child(txt("24", 13.0, 600.0, 20.0, INK2).ml(6.0)),
		)
		// Tabs
		.child(el().absolute(0.0, 87.0).w_full().h(1.0).fill(c(LINE)))
		.child(
			row()
				.absolute(20.0, 52.0)
				.h(36.0)
				.center_y()
				.gap(24.0)
				.child(tab("Messages", true))
				.child(tab("Files", false))
				.child(tab("Pins", false)),
		)
		// Day divider
		.child(el().absolute(20.0, 116.0).w(916.0).h(1.0).fill(c(LINE)))
		.child(
			row()
				.absolute(20.0, 104.0)
				.w(916.0)
				.h(24.0)
				.center()
				.child(
					row()
						.h(24.0)
						.px(12.0)
						.radius(12.0)
						.center_y()
						.fill(c(WHITE))
						.border(1.0, c(BORDER))
						.child(txt("Today", 12.0, 600.0, 16.0, INK)),
				),
		)
		// Message 1 — Priya Raman
		.child(avatar("PR", 36.0, 8.0, PR, 14.0, 20.0, None).absolute(20.0, 136.0))
		.child(name_line(136.0, "Priya Raman", "10:02 AM"))
		.child(
			txt(
				"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off.",
				15.0,
				400.0,
				22.0,
				INK,
			)
			.absolute(64.0, 158.0)
			.w(872.0)
			.wrap(),
		)
		.child(
			row()
				.absolute(64.0, 208.0)
				.h(24.0)
				.gap(6.0)
				.child(reaction(AMBER, "3", true))
				.child(reaction(GREEN, "2", false)),
		)
		// Message 2 — Tomás Ortega
		.child(avatar("TO", 36.0, 8.0, TO, 14.0, 20.0, None).absolute(20.0, 248.0))
		.child(name_line(248.0, "Tomás Ortega", "10:14 AM"))
		.child(
			row()
				.absolute(64.0, 270.0)
				.w(872.0)
				.h(22.0)
				.items_baseline()
				.child(txt(
					"Ported the button and input specs to the new tokens.",
					15.0,
					400.0,
					22.0,
					INK,
				))
				.child(
					row()
						.h(20.0)
						.px(2.0)
						.radius(4.0)
						.center_y()
						.fill(c(BLUE_WASH))
						.ml(4.0)
						.child(txt("@Priya Raman", 15.0, 500.0, 20.0, BLUE)),
				)
				.child(txt(
					"can you check the focus states before Thursday?",
					15.0,
					400.0,
					22.0,
					INK,
				).ml(4.0)),
		)
		// Thread row
		.child(
			row()
				.absolute(64.0, 296.0)
				.h(28.0)
				.center_y()
				.child(avatar("PR", 20.0, 4.0, PR, 9.0, 12.0, None))
				.child(avatar("LF", 20.0, 4.0, LF, 9.0, 12.0, None).ml(4.0))
				.child(txt("3 replies", 13.0, 700.0, 20.0, BLUE).ml(8.0))
				.child(txt("Last reply 12 minutes ago", 13.0, 400.0, 20.0, INK2).ml(8.0)),
		)
		// New messages divider
		.child(
			row()
				.absolute(20.0, 340.0)
				.w(916.0)
				.h(16.0)
				.center_y()
				.gap(8.0)
				.child(el().grow(1.0).h(1.0).fill(c(RED)))
				.child(txt("New", 12.0, 700.0, 16.0, RED)),
		)
		// Message 4 — Lena Fischer
		.child(avatar("LF", 36.0, 8.0, LF, 14.0, 20.0, None).absolute(20.0, 372.0))
		.child(name_line(372.0, "Lena Fischer", "10:31 AM"))
		.child(txt(
			"Uploaded the component audit for the dashboard:",
			15.0,
			400.0,
			22.0,
			INK,
		).absolute(64.0, 394.0))
		.child(
			row()
				.absolute(64.0, 422.0)
				.size(360.0, 60.0)
				.pl(13.0)
				.pr(12.0)
				.center_y()
				.gap(12.0)
				.radius(8.0)
				.fill(c(WHITE))
				.border(1.0, c(BORDER))
				.child(
					el()
						.size(36.0, 36.0)
						.radius(6.0)
						.fill(c(RED))
						.center()
						.child(txt("PDF", 10.0, 700.0, 12.0, WHITE)),
				)
				.child(
					col()
						.child(txt("dashboard-audit.pdf", 14.0, 600.0, 20.0, INK))
						.child(txt("PDF · 2.4 MB", 12.0, 400.0, 16.0, INK2)),
				),
		)
		// Continuation from Lena
		.child(txt(
			"Biggest gaps are empty states and the table density toggle.",
			15.0,
			400.0,
			22.0,
			INK,
		).absolute(64.0, 486.0))
		// Message 6 — Mira Kowalski
		.child(avatar("MK", 36.0, 8.0, MK, 14.0, 20.0, None).absolute(20.0, 524.0))
		.child(name_line(524.0, "Mira Kowalski", "10:40 AM"))
		.child(txt(
			"Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.",
			15.0,
			400.0,
			22.0,
			INK,
		).absolute(64.0, 546.0))
		// Composer
		.child(
			el()
				.pin(Some(20.0), Some(640.0), None, None)
				.size(916.0, 96.0)
				.radius(8.0)
				.fill(c(WHITE))
				.border(1.0, c(COMPOSER_BORDER))
				.child(txt("Message #design-system", 14.0, 400.0, 20.0, INK3).absolute(12.0, 12.0))
				.child(
					row()
						.absolute(12.0, 60.0)
						.h(28.0)
						.center_y()
						.gap(12.0)
						.child(
							el()
								.size(24.0, 24.0)
								.radius(12.0)
								.fill(c(WASH))
								.center()
								.child(txt("+", 16.0, 500.0, 20.0, INK2)),
						)
						.child(txt("Aa", 13.0, 600.0, 20.0, INK2))
						.child(txt("@", 14.0, 500.0, 20.0, INK2)),
				)
				.child(
					row()
						.h(28.0)
						.px(12.0)
						.radius(6.0)
						.center_y()
						.fill(c(SEND))
						.pin(None, None, Some(8.0), Some(8.0))
						.child(txt("Send", 13.0, 600.0, 20.0, WHITE)),
				),
		)
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	el()
		.w_full()
		.h_full()
		.fill(c(WHITE))
		.child(top_bar())
		.child(workspace_rail())
		.child(channel_sidebar())
		.child(main_area())
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
