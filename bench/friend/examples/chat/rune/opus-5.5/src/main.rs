//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, TextStyle, col, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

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
const WHITE: u32 = 0xFFFFFF;

const PR: (&str, u32) = ("PR", 0x0B7A75);
const TO: (&str, u32) = ("TO", 0xC2410C);
const LF: (&str, u32) = ("LF", 0x9D174D);
const MK: (&str, u32) = ("MK", 0x1D4ED8);

#[derive(Default)]
struct State;

fn c(hex: u32) -> Color {
	Color::srgb(hex)
}

fn t(s: &str, size: f32, lh: f32, weight: f32, color: u32) -> El {
	text(s).font(TextStyle { line_height: lh, ..TextStyle::new(size, weight) }).color(c(color))
}

fn bx(x: f32, y: f32, w: f32, h: f32, fill: u32) -> El {
	el().absolute(x, y).size(w, h).fill(c(fill))
}

/// Text whose line box top-left is at (x, y).
fn at(x: f32, y: f32, e: El) -> El {
	e.absolute(x, y)
}

fn avatar(p: (&str, u32), d: f32, r: f32, fs: f32, lh: f32) -> El {
	row().size(d, d).radius(r).fill(c(p.1)).items_center().justify_center().child(t(p.0, fs, lh, 700.0, WHITE))
}

fn dot(x: f32, y: f32, ring: u32, inner: u32) -> El {
	// centered on (x, y)
	bx(x - 5.0, y - 5.0, 10.0, 10.0, ring).radius(5.0).items_center().justify_center()
		.child(el().size(6.0, 6.0).radius(3.0).fill(c(inner)))
}

fn badge(n: &str) -> El {
	row().h(18.0).radius(9.0).px(6.0).fill(c(RED)).items_center().child(t(n, 12.0, 16.0, 700.0, WHITE))
}

fn reaction(fill: u32, border: u32, circle: u32, n: &str, ink: u32) -> El {
	row().h(24.0).radius(12.0).border(1.0, c(border)).border_layout().fill(c(fill)).pl(6.0).pr(8.0).gap(4.0).items_center()
		.child(el().size(14.0, 14.0).radius(7.0).fill(c(circle)))
		.child(t(n, 12.0, 16.0, 600.0, ink))
}

fn message(out: &mut Vec<El>, y: f32, p: (&str, u32), name: &str, time: &str) {
	out.push(avatar(p, 36.0, 8.0, 14.0, 20.0).absolute(344.0, y));
	out.push(row().absolute(388.0, y).h(22.0).gap(8.0).items_baseline()
		.child(t(name, 15.0, 22.0, 700.0, INK))
		.child(t(time, 12.0, 16.0, 400.0, INK2)));
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	let mut k: Vec<El> = Vec::new();
	// Top bar
	k.push(bx(0.0, 0.0, 1280.0, 44.0, NIGHT));
	k.push(bx(360.0, 8.0, 560.0, 28.0, PLUM_FIELD).radius(6.0).pl(12.0).items_center()
		.child(t("Search Northwind", 13.0, 20.0, 400.0, PLUM_INK)));
	k.push(avatar(MK, 28.0, 6.0, 11.0, 16.0).absolute(1240.0, 8.0));
	k.push(dot(1268.0, 36.0, NIGHT, GREEN));
	// Rail
	k.push(bx(0.0, 44.0, 64.0, 756.0, NIGHT));
	for (i, (bg, s, fs, lh, w, ink)) in [
		(WHITE, "N", 16.0, 20.0, 700.0, PLUM),
		(AMBER, "D", 16.0, 20.0, 700.0, NIGHT),
		(PLUM_FIELD, "+", 20.0, 24.0, 400.0, PLUM_INK),
	].into_iter().enumerate() {
		k.push(bx(14.0, 56.0 + 48.0 * i as f32, 36.0, 36.0, bg).radius(8.0).items_center().justify_center()
			.child(t(s, fs, lh, w, ink)));
	}
	// Sidebar
	k.push(bx(64.0, 44.0, 260.0, 756.0, PLUM));
	k.push(bx(323.0, 44.0, 1.0, 756.0, PLUM_LINE));
	k.push(bx(64.0, 95.0, 259.0, 1.0, PLUM_LINE));
	k.push(at(80.0, 58.0, t("Northwind", 18.0, 24.0, 700.0, WHITE)));
	k.push(bx(279.0, 56.0, 28.0, 28.0, WHITE).radius(6.0).items_center().justify_center()
		.child(t("+", 18.0, 20.0, 600.0, PLUM)));
	let srow = |y: f32| row().absolute(72.0, y).size(243.0, 28.0).pl(12.0).pr(8.0).items_center();
	let rt = |s: &str| t(s, 14.0, 20.0, 400.0, PLUM_INK);
	k.push(srow(104.0).child(rt("Threads")));
	k.push(srow(132.0).justify_between().child(rt("Mentions & reactions")).child(badge("2")));
	k.push(srow(160.0).child(rt("Drafts & sent")));
	k.push(srow(204.0).child(t("Channels", 13.0, 20.0, 500.0, PLUM_INK3)));
	for (i, name) in ["general", "design-system", "engineering", "launches", "random"].into_iter().enumerate() {
		let (fill, ink, w) = match i {
			1 => (Some(BLUE), WHITE, 400.0),
			2 => (None, WHITE, 700.0),
			_ => (None, PLUM_INK, 400.0),
		};
		let mut r = srow(232.0 + 28.0 * i as f32)
			.child(t("#", 14.0, 20.0, w, ink).w(16.0))
			.child(t(name, 14.0, 20.0, w, ink));
		if let Some(f) = fill {
			r = r.fill(c(f)).radius(6.0);
		}
		k.push(r);
	}
	k.push(srow(388.0).child(t("Direct messages", 13.0, 20.0, 500.0, PLUM_INK3)));
	for (i, (p, name, online, unread)) in [
		(PR, "Priya Raman", true, false),
		(TO, "Tomás Ortega", false, false),
		(LF, "Lena Fischer", true, true),
		(MK, "Mira Kowalski", true, false),
	].into_iter().enumerate() {
		let y = 416.0 + 28.0 * i as f32;
		let mut r = srow(y).child(avatar(p, 20.0, 4.0, 9.0, 12.0).mr(8.0)).child(if unread {
			t(name, 14.0, 20.0, 700.0, WHITE)
		} else {
			rt(name)
		});
		if i == 3 {
			r = r.child(t("you", 13.0, 20.0, 400.0, PLUM_INK3).ml(6.0));
		}
		if unread {
			r = r.child(el().grow(1.0)).child(badge("1"));
		}
		k.push(r);
		k.push(dot(104.0, y + 24.0, PLUM, if online { GREEN } else { PLUM_INK3 }));
	}
	// Main
	k.push(bx(324.0, 44.0, 956.0, 756.0, WHITE));
	k.push(bx(324.0, 95.0, 956.0, 1.0, LINE));
	k.push(at(344.0, 58.0, t("# design-system", 18.0, 24.0, 700.0, INK)));
	let mut tiles = el().size(60.0, 24.0);
	for (i, p) in [PR, TO, LF].into_iter().enumerate() {
		tiles = tiles.child(el().absolute(18.0 * i as f32, 0.0).size(24.0, 24.0).radius(6.0).fill(c(p.1)).border(2.0, c(WHITE)));
	}
	k.push(row().absolute(1162.0, 54.0).size(98.0, 32.0).border(1.0, c(BORDER)).radius(8.0).pl(4.0).pr(10.0).gap(6.0).items_center()
		.child(tiles).child(t("24", 13.0, 20.0, 600.0, INK2)));
	k.push(bx(324.0, 131.0, 956.0, 1.0, LINE));
	k.push(row().absolute(344.0, 96.0).h(36.0).gap(24.0).items_center()
		.child(t("Messages", 13.0, 20.0, 600.0, INK))
		.child(t("Files", 13.0, 20.0, 500.0, INK2))
		.child(t("Pins", 13.0, 20.0, 500.0, INK2)));
	k.push(bx(344.0, 130.0, 63.0, 2.0, INK));
	// Day divider
	k.push(bx(344.0, 160.0, 916.0, 1.0, LINE));
	k.push(row().absolute(0.0, 148.0).w(1280.0).pl(324.0).h(24.0).justify_center()
		.child(row().h(24.0).radius(12.0).px(12.0).border(1.0, c(BORDER)).fill(c(WHITE)).items_center()
			.child(t("Today", 12.0, 16.0, 600.0, INK))));
	// 1
	message(&mut k, 180.0, PR, "Priya Raman", "10:02 AM");
	k.push(at(388.0, 202.0, t("Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off.", 15.0, 22.0, 400.0, INK).w(872.0).wrap()));
	k.push(row().absolute(388.0, 252.0).gap(6.0)
		.child(reaction(BLUE_WASH, SKY, AMBER, "3", BLUE))
		.child(reaction(WASH, WASH, GREEN, "2", INK)));
	// 2
	message(&mut k, 292.0, TO, "Tomás Ortega", "10:14 AM");
	k.push(row().absolute(388.0, 314.0).h(22.0).items_center()
		.child(t("Ported the button and input specs to the new tokens. ", 15.0, 22.0, 400.0, INK))
		.child(row().h(20.0).px(2.0).radius(4.0).fill(c(BLUE_WASH)).items_center().child(t("@Priya Raman", 15.0, 20.0, 500.0, BLUE)))
		.child(t(" can you check the focus states before Thursday?", 15.0, 22.0, 400.0, INK)));
	k.push(row().absolute(388.0, 340.0).h(28.0).items_center()
		.child(avatar(PR, 20.0, 4.0, 9.0, 12.0).mr(4.0))
		.child(avatar(LF, 20.0, 4.0, 9.0, 12.0).mr(8.0))
		.child(t("3 replies", 13.0, 20.0, 700.0, BLUE).mr(8.0))
		.child(t("Last reply 12 minutes ago", 13.0, 20.0, 400.0, INK2)));
	// New divider
	k.push(row().absolute(344.0, 384.0).size(916.0, 16.0).items_center().gap(8.0)
		.child(el().grow(1.0).h(1.0).fill(c(RED)))
		.child(t("New", 12.0, 16.0, 700.0, RED)));
	// 3
	message(&mut k, 416.0, LF, "Lena Fischer", "10:31 AM");
	k.push(at(388.0, 438.0, t("Uploaded the component audit for the dashboard:", 15.0, 22.0, 400.0, INK)));
	k.push(row().absolute(388.0, 466.0).size(360.0, 60.0).fill(c(WHITE)).border(1.0, c(BORDER)).radius(8.0).px(12.0).gap(12.0).items_center()
		.child(row().size(36.0, 36.0).radius(6.0).fill(c(RED)).items_center().justify_center().child(t("PDF", 10.0, 12.0, 700.0, WHITE)))
		.child(col().child(t("dashboard-audit.pdf", 14.0, 20.0, 600.0, INK)).child(t("PDF · 2.4 MB", 12.0, 16.0, 400.0, INK2))));
	k.push(at(388.0, 530.0, t("Biggest gaps are empty states and the table density toggle.", 15.0, 22.0, 400.0, INK)));
	// 4
	message(&mut k, 568.0, MK, "Mira Kowalski", "10:40 AM");
	k.push(at(388.0, 590.0, t("Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.", 15.0, 22.0, 400.0, INK)));
	// Composer
	k.push(bx(344.0, 684.0, 916.0, 96.0, WHITE).border(1.0, c(0xBBBABB)).radius(8.0));
	k.push(at(356.0, 696.0, t("Message #design-system", 14.0, 20.0, 400.0, INK3)));
	k.push(row().absolute(356.0, 744.0).h(28.0).gap(12.0).items_center()
		.child(row().size(24.0, 24.0).radius(12.0).fill(c(WASH)).items_center().justify_center().child(t("+", 16.0, 20.0, 500.0, INK2)))
		.child(t("Aa", 13.0, 20.0, 600.0, INK2))
		.child(t("@", 14.0, 20.0, 500.0, INK2)));
	k.push(row().absolute(1196.0, 744.0).h(28.0).radius(6.0).px(12.0).fill(c(SEND)).items_center()
		.child(t("Send", 13.0, 20.0, 600.0, WHITE)));

	el().size(1280.0, 800.0).fill(c(WHITE)).children(k)
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
