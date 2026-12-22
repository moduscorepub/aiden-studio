//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, TextStyle, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

#[derive(Default)]
struct State;

fn c(h: u32) -> Color {
	Color::srgb(h)
}

fn bx(x: f32, y: f32, w: f32, h: f32, fill: u32) -> El {
	el().size(w, h).absolute(x, y).fill(c(fill))
}

/// Text in a line box of height `h` starting at x.
fn t(x: f32, y: f32, h: f32, s: &str, size: f32, wt: f32, col: u32) -> El {
	row().size(700.0, h).absolute(x, y).center_y().child(text(s).font(TextStyle::new(size, wt)).color(c(col)))
}

/// Text centered in a box.
fn ct(x: f32, y: f32, w: f32, h: f32, s: &str, size: f32, wt: f32, col: u32) -> El {
	row().size(w, h).absolute(x, y).center().child(text(s).font(TextStyle::new(size, wt)).color(c(col)))
}

fn avatar(x: f32, y: f32, s: f32, r: f32, fill: u32, ini: &str, fs: f32) -> El {
	bx(x, y, s, s, fill).radius(r).center().child(text(ini).font(TextStyle::new(fs, 700.0)).color(c(0xffffff)))
}

fn dot(root: El, cx: f32, cy: f32, ring: u32, online: bool) -> El {
	root.child(bx(cx - 5.0, cy - 5.0, 10.0, 10.0, ring).radius(5.0))
		.child(bx(cx - 3.0, cy - 3.0, 6.0, 6.0, if online { 0x2BAC76 } else { 0xA895AA }).radius(3.0))
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	let ink = 0x1D1C1D;
	let ink2 = 0x616061;
	let blue = 0x1264A3;
	let pi = 0xD5C7D6;
	let mut r = el().size(1280.0, 800.0).fill(c(0xffffff));

	// top bar + rail + sidebar
	r = r.child(bx(0.0, 0.0, 1280.0, 44.0, 0x2D1030));
	r = r.child(bx(0.0, 44.0, 64.0, 756.0, 0x2D1030));
	r = r.child(bx(64.0, 44.0, 260.0, 756.0, 0x3D1640));
	r = r.child(bx(323.0, 44.0, 1.0, 756.0, 0x5B2E5E));
	r = r.child(bx(64.0, 95.0, 259.0, 1.0, 0x5B2E5E));
	r = r.child(bx(360.0, 8.0, 560.0, 28.0, 0x4F2A52).radius(6.0));
	r = r.child(t(372.0, 8.0, 28.0, "Search Northwind", 13.0, 400.0, pi));
	r = r.child(avatar(1240.0, 8.0, 28.0, 6.0, 0x1D4ED8, "MK", 11.0));
	r = dot(r, 1268.0, 36.0, 0x2D1030, true);

	r = r.child(ct(14.0, 56.0, 36.0, 36.0, "N", 16.0, 700.0, 0x3D1640).fill(c(0xffffff)).radius(8.0));
	r = r.child(ct(14.0, 104.0, 36.0, 36.0, "D", 16.0, 700.0, 0x2D1030).fill(c(0xECB22E)).radius(8.0));
	r = r.child(ct(14.0, 152.0, 36.0, 36.0, "+", 20.0, 400.0, pi).fill(c(0x4F2A52)).radius(8.0));

	r = r.child(t(80.0, 44.0, 52.0, "Northwind", 18.0, 700.0, 0xffffff));
	r = r.child(ct(279.0, 56.0, 28.0, 28.0, "+", 18.0, 600.0, 0x3D1640).fill(c(0xffffff)).radius(6.0));

	r = r.child(t(84.0, 104.0, 28.0, "Threads", 14.0, 400.0, pi));
	r = r.child(t(84.0, 132.0, 28.0, "Mentions & reactions", 14.0, 400.0, pi));
	r = r.child(ct(287.0, 137.0, 20.0, 18.0, "2", 12.0, 700.0, 0xffffff).fill(c(0xE01E5A)).radius(9.0));
	r = r.child(t(84.0, 160.0, 28.0, "Drafts & sent", 14.0, 400.0, pi));
	r = r.child(t(84.0, 204.0, 28.0, "Channels", 13.0, 500.0, 0xA895AA));
	r = r.child(bx(72.0, 260.0, 243.0, 28.0, blue).radius(6.0));
	let chans = ["general", "design-system", "engineering", "launches", "random"];
	for (i, n) in chans.iter().enumerate() {
		let y = 232.0 + 28.0 * i as f32;
		let (wt, col) = match i {
			1 => (400.0, 0xffffff),
			2 => (700.0, 0xffffff),
			_ => (400.0, pi),
		};
		r = r.child(t(84.0, y, 28.0, "#", 14.0, wt, col));
		r = r.child(t(100.0, y, 28.0, n, 14.0, wt, col));
	}
	r = r.child(t(84.0, 388.0, 28.0, "Direct messages", 13.0, 500.0, 0xA895AA));
	let people = [
		("Priya Raman", "PR", 0x0B7A75, true),
		("Tomás Ortega", "TO", 0xC2410C, false),
		("Lena Fischer", "LF", 0x9D174D, true),
		("Mira Kowalski", "MK", 0x1D4ED8, true),
	];
	for (i, (n, ini, col, on)) in people.iter().enumerate() {
		let y = 416.0 + 28.0 * i as f32;
		r = r.child(avatar(84.0, y + 4.0, 20.0, 4.0, *col, ini, 9.0));
		r = dot(r, 104.0, y + 24.0, 0x3D1640, *on);
		if i == 2 {
			r = r.child(t(112.0, y, 28.0, n, 14.0, 700.0, 0xffffff));
		} else {
			r = r.child(t(112.0, y, 28.0, n, 14.0, 400.0, pi));
		}
	}
	r = r.child(t(206.0, 500.0, 28.0, "you", 13.0, 400.0, 0xA895AA));
	r = r.child(ct(289.0, 477.0, 18.0, 18.0, "1", 12.0, 700.0, 0xffffff).fill(c(0xE01E5A)).radius(9.0));

	// channel header
	r = r.child(t(344.0, 44.0, 52.0, "# design-system", 18.0, 700.0, ink));
	r = r.child(bx(324.0, 95.0, 956.0, 1.0, 0xE8E8E8));
	r = r.child(bx(1164.0, 54.0, 96.0, 32.0, 0xffffff).radius(8.0).border(1.0, c(0xDDDDDD)));
	for (i, col) in [0x0B7A75u32, 0xC2410C, 0x9D174D].iter().enumerate() {
		let x = 1168.0 + 18.0 * i as f32;
		r = r.child(bx(x, 58.0, 24.0, 24.0, 0xffffff).radius(6.0));
		r = r.child(bx(x + 2.0, 60.0, 20.0, 20.0, *col).radius(4.0));
	}
	r = r.child(t(1233.0, 54.0, 32.0, "24", 13.0, 600.0, ink2));

	// tabs
	r = r.child(bx(324.0, 131.0, 936.0, 1.0, 0xE8E8E8));
	r = r.child(t(344.0, 96.0, 36.0, "Messages", 13.0, 600.0, ink));
	r = r.child(bx(344.0, 130.0, 63.0, 2.0, ink));
	r = r.child(t(432.0, 96.0, 36.0, "Files", 13.0, 500.0, ink2));
	r = r.child(t(484.0, 96.0, 36.0, "Pins", 13.0, 500.0, ink2));

	// day divider
	r = r.child(bx(344.0, 159.0, 916.0, 1.0, 0xE8E8E8));
	r = r.child(ct(772.0, 148.0, 60.0, 24.0, "Today", 12.0, 600.0, ink).fill(c(0xffffff)).radius(12.0).border(1.0, c(0xDDDDDD)));

	// message 1
	r = r.child(avatar(344.0, 180.0, 36.0, 8.0, 0x0B7A75, "PR", 14.0));
	r = r.child(t(388.0, 180.0, 22.0, "Priya Raman", 15.0, 700.0, ink));
	r = r.child(t(487.0, 183.0, 16.0, "10:02 AM", 12.0, 400.0, ink2));
	r = r.child(t(388.0, 202.0, 22.0, "Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the", 15.0, 400.0, ink));
	r = r.child(t(388.0, 224.0, 22.0, "Figma variables sync on each merge to main. Shout if anything looks off.", 15.0, 400.0, ink));
	r = r.child(bx(388.0, 252.0, 42.0, 24.0, 0xE8F5FA).radius(12.0).border(1.0, c(0x1D9BD1)));
	r = r.child(bx(395.0, 258.0, 14.0, 14.0, 0xECB22E).radius(7.0));
	r = r.child(t(413.0, 252.0, 24.0, "3", 12.0, 600.0, blue));
	r = r.child(bx(436.0, 252.0, 41.0, 24.0, 0xF4F4F4).radius(12.0).border(1.0, c(0xF4F4F4)));
	r = r.child(bx(443.0, 258.0, 14.0, 14.0, 0x2BAC76).radius(7.0));
	r = r.child(t(461.0, 252.0, 24.0, "2", 12.0, 600.0, ink));

	// message 2
	r = r.child(avatar(344.0, 292.0, 36.0, 8.0, 0xC2410C, "TO", 14.0));
	r = r.child(t(388.0, 292.0, 22.0, "Tomás Ortega", 15.0, 700.0, ink));
	r = r.child(t(498.0, 295.0, 16.0, "10:14 AM", 12.0, 400.0, ink2));
	r = r.child(t(388.0, 314.0, 22.0, "Ported the button and input specs to the new tokens.", 15.0, 400.0, ink));
	r = r.child(bx(754.0, 315.0, 106.0, 20.0, 0xE8F5FA).radius(4.0));
	r = r.child(t(756.0, 314.0, 22.0, "@Priya Raman", 15.0, 500.0, blue));
	r = r.child(t(864.0, 314.0, 22.0, "can you check the focus states before Thursday?", 15.0, 400.0, ink));
	r = r.child(avatar(388.0, 344.0, 20.0, 4.0, 0x0B7A75, "PR", 9.0));
	r = r.child(avatar(412.0, 344.0, 20.0, 4.0, 0x9D174D, "LF", 9.0));
	r = r.child(t(440.0, 340.0, 28.0, "3 replies", 13.0, 700.0, blue));
	r = r.child(t(503.0, 340.0, 28.0, "Last reply 12 minutes ago", 13.0, 400.0, ink2));

	// new divider
	r = r.child(bx(344.0, 392.0, 882.0, 1.0, 0xE01E5A));
	r = r.child(t(1234.0, 384.0, 16.0, "New", 12.0, 700.0, 0xE01E5A));

	// message 4
	r = r.child(avatar(344.0, 416.0, 36.0, 8.0, 0x9D174D, "LF", 14.0));
	r = r.child(t(388.0, 416.0, 22.0, "Lena Fischer", 15.0, 700.0, ink));
	r = r.child(t(489.0, 419.0, 16.0, "10:31 AM", 12.0, 400.0, ink2));
	r = r.child(t(388.0, 438.0, 22.0, "Uploaded the component audit for the dashboard:", 15.0, 400.0, ink));
	r = r.child(bx(388.0, 466.0, 360.0, 60.0, 0xffffff).radius(8.0).border(1.0, c(0xDDDDDD)));
	r = r.child(ct(401.0, 478.0, 36.0, 36.0, "PDF", 10.0, 700.0, 0xffffff).fill(c(0xE01E5A)).radius(6.0));
	r = r.child(t(449.0, 476.0, 20.0, "dashboard-audit.pdf", 14.0, 600.0, ink));
	r = r.child(t(449.0, 496.0, 16.0, "PDF · 2.4 MB", 12.0, 400.0, ink2));
	r = r.child(t(388.0, 530.0, 22.0, "Biggest gaps are empty states and the table density toggle.", 15.0, 400.0, ink));

	// message 6
	r = r.child(avatar(344.0, 568.0, 36.0, 8.0, 0x1D4ED8, "MK", 14.0));
	r = r.child(t(388.0, 568.0, 22.0, "Mira Kowalski", 15.0, 700.0, ink));
	r = r.child(t(497.0, 571.0, 16.0, "10:40 AM", 12.0, 400.0, ink2));
	r = r.child(t(388.0, 590.0, 22.0, "Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.", 15.0, 400.0, ink));

	// composer
	r = r.child(bx(344.0, 684.0, 916.0, 96.0, 0xffffff).radius(8.0).border(1.0, c(0xBBBABB)));
	r = r.child(t(357.0, 685.0, 42.0, "Message #design-system", 14.0, 400.0, 0x8D8C8D).size(700.0, 42.0).absolute(357.0, 685.0));
	r = r.child(ct(356.0, 746.0, 24.0, 24.0, "+", 16.0, 500.0, ink2).fill(c(0xF4F4F4)).radius(12.0));
	r = r.child(t(392.0, 744.0, 28.0, "Aa", 13.0, 600.0, ink2));
	r = r.child(t(420.0, 744.0, 28.0, "@", 14.0, 500.0, ink2));
	r = r.child(ct(1196.0, 744.0, 56.0, 28.0, "Send", 13.0, 600.0, 0xffffff).fill(c(0x007A5A)).radius(6.0));
	r
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
