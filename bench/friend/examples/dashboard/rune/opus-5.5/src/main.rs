//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, TextStyle, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

#[derive(Default)]
struct State;

const INK: u32 = 0x171717;
const INK2: u32 = 0x666666;
const INK3: u32 = 0x8f8f8f;
const LINE: u32 = 0xeaeaea;
const PLATE: u32 = 0xededed;
const WASH: u32 = 0xfafafa;
const WHITE: u32 = 0xffffff;
const BLUE: u32 = 0x0070f3;
const PURPLE: u32 = 0x7928ca;
const AMBER: u32 = 0xf5a623;
const GREEN: u32 = 0x29a383;
const RED: u32 = 0xe5484d;

fn c(hex: u32) -> Color {
	Color::srgb(hex)
}

fn ts(size: f32, lh: f32, weight: f32) -> TextStyle {
	TextStyle::new(size, weight).lh(lh)
}

/// Text whose line box starts at (x, y).
fn t(s: &str, st: TextStyle, color: u32, x: f32, y: f32) -> El {
	text(s).font(st).color(c(color)).absolute(x, y)
}

/// Text whose line box ends at `xr`: a zero-width centered row holding the text and an
/// invisible copy of it, so the visible half ends exactly at the row's center.
fn rt(s: &str, st: TextStyle, color: u32, xr: f32, y: f32) -> El {
	row()
		.size(0.0, st.line_height)
		.absolute(xr, y)
		.center()
		.child(text(s).font(st).color(c(color)))
		.child(text(s).font(st).color(Color::TRANSPARENT))
}

fn bx(x: f32, y: f32, w: f32, h: f32, fill: u32, r: f32) -> El {
	el().absolute(x, y).size(w, h).fill(c(fill)).radius(r)
}

fn card(x: f32, y: f32, w: f32, h: f32, r: f32) -> El {
	bx(x, y, w, h, WHITE, r).border(1.0, c(LINE))
}

/// A box with its content centered.
fn centered(b: El, s: &str, st: TextStyle, color: u32) -> El {
	b.center().child(text(s).font(st).color(c(color)))
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	let mut root = el().size(1280.0, 800.0).fill(c(WHITE));
	let mut add = |e: El| root = std::mem::replace(&mut root, el()).child(e);

	// Sidebar
	add(bx(0.0, 0.0, 240.0, 800.0, WASH, 0.0));
	add(bx(239.0, 0.0, 1.0, 800.0, LINE, 0.0));
	add(centered(bx(16.0, 20.0, 28.0, 28.0, INK, 8.0), "A", ts(14.0, 20.0, 600.0), WHITE));
	add(t("Acme Inc", ts(14.0, 20.0, 600.0), INK, 54.0, 16.0));
	add(t("Pro plan", ts(12.0, 16.0, 400.0), INK3, 54.0, 36.0));
	for (i, name) in ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"].iter().enumerate() {
		let y = 72.0 + 34.0 * i as f32;
		if i == 0 {
			add(bx(16.0, y, 208.0, 32.0, PLATE, 6.0));
			add(t(name, ts(14.0, 20.0, 500.0), INK, 26.0, y + 6.0));
		} else {
			add(t(name, ts(14.0, 20.0, 400.0), INK2, 26.0, y + 6.0));
		}
	}
	add(t("Projects", ts(12.0, 16.0, 500.0), INK3, 26.0, 298.0));
	for (i, (name, dot)) in [("web", BLUE), ("api", PURPLE), ("docs", AMBER)].iter().enumerate() {
		let y = 322.0 + 32.0 * i as f32;
		add(bx(26.0, y + 12.0, 8.0, 8.0, *dot, 4.0));
		add(t(name, ts(14.0, 20.0, 400.0), INK2, 44.0, y + 6.0));
	}
	add(bx(16.0, 731.0, 208.0, 1.0, LINE, 0.0));
	add(centered(bx(16.0, 750.0, 32.0, 32.0, 0xebebeb, 16.0), "MK", ts(12.0, 16.0, 600.0), INK));
	add(t("Mira Kowalski", ts(13.0, 20.0, 500.0), INK, 58.0, 748.0));
	add(t("mira@acme.dev", ts(12.0, 16.0, 400.0), INK3, 58.0, 768.0));

	// Header
	add(t("Overview", ts(24.0, 32.0, 600.0), INK, 272.0, 32.0));
	add(t("Production traffic for the last 7 days", ts(14.0, 20.0, 400.0), INK2, 272.0, 68.0));
	add(bx(884.0, 42.0, 240.0, 36.0, WHITE, 8.0).border(1.0, c(LINE)));
	add(t("Search projects…", ts(14.0, 20.0, 400.0), INK3, 896.0, 50.0));
	add(centered(bx(1136.0, 42.0, 112.0, 36.0, INK, 8.0), "New Project", ts(14.0, 20.0, 500.0), WHITE));

	// Stats
	let stats = [
		("Requests", "1.28M", "+12.4%", true),
		("Error rate", "0.42%", "-0.08%", true),
		("P95 latency", "184 ms", "+6 ms", false),
		("Bandwidth", "3.6 TB", "+4.1%", true),
	];
	for (i, (label, value, pill, good)) in stats.iter().enumerate() {
		let x = 272.0 + 248.0 * i as f32;
		add(card(x, 112.0, 232.0, 138.0, 12.0));
		add(t(label, ts(13.0, 18.0, 400.0), INK2, x + 21.0, 133.0));
		add(t(value, ts(28.0, 36.0, 600.0), INK, x + 21.0, 159.0));
		let (fill, fg) = if *good { (0xe9f8ee, 0x1a7f37) } else { (0xfdecec, 0xcd2b31) };
		add(row()
			.absolute(x + 21.0, 207.0)
			.py(3.0)
			.px(8.0)
			.center()
			.fill(c(fill))
			.radius(11.0)
			.child(text(*pill).font(ts(12.0, 16.0, 500.0)).color(c(fg))));
	}

	// Recent deployments
	add(card(272.0, 274.0, 640.0, 494.0, 12.0));
	add(t("Recent deployments", ts(16.0, 24.0, 600.0), INK, 293.0, 295.0));
	add(rt("View all", ts(13.0, 20.0, 400.0), INK2, 891.0, 297.0));
	add(bx(273.0, 339.0, 638.0, 36.0, WASH, 0.0));
	add(bx(273.0, 339.0, 638.0, 1.0, LINE, 0.0));
	add(bx(273.0, 374.0, 638.0, 1.0, LINE, 0.0));
	let hs = ts(12.0, 16.0, 500.0);
	add(t("Project", hs, INK3, 293.0, 349.0));
	add(t("Status", hs, INK3, 533.0, 349.0));
	add(t("Branch", hs, INK3, 663.0, 349.0));
	add(rt("Age", hs, INK3, 891.0, 349.0));
	let rows = [
		("web", "Bump edge runtime to 4.2", "Ready", GREEN, "main", "2m ago"),
		("api", "Add per-key rate limits", "Building", AMBER, "feat/rate-limits", "9m ago"),
		("docs", "Document webhooks v2", "Ready", GREEN, "main", "1h ago"),
		("web", "Fix hydration mismatch on /pricing", "Error", RED, "fix/hydration", "3h ago"),
		("api", "Cache JWKS for 10 minutes", "Ready", GREEN, "main", "5h ago"),
	];
	for (i, (proj, msg, status, dot, branch, age)) in rows.iter().enumerate() {
		let y = 375.0 + 65.0 * i as f32;
		add(t(proj, ts(14.0, 20.0, 500.0), INK, 293.0, y + 13.0));
		add(t(msg, ts(12.0, 16.0, 400.0), INK3, 293.0, y + 35.0));
		add(bx(533.0, y + 28.0, 8.0, 8.0, *dot, 4.0));
		add(t(status, ts(14.0, 20.0, 400.0), INK, 549.0, y + 22.0));
		add(t(branch, ts(13.0, 20.0, 400.0), INK2, 663.0, y + 22.0));
		add(rt(age, ts(13.0, 20.0, 400.0), INK3, 891.0, y + 22.0));
		if i < 4 {
			add(bx(273.0, y + 64.0, 638.0, 1.0, LINE, 0.0));
		}
	}

	// Usage
	add(card(928.0, 274.0, 320.0, 494.0, 12.0));
	add(t("Usage", ts(16.0, 24.0, 600.0), INK, 949.0, 295.0));
	add(rt("Dec 1 – Dec 18", ts(13.0, 20.0, 400.0), INK3, 1227.0, 297.0));
	let meters = [
		("Edge requests", "1.28M / 2M", 0.64, BLUE),
		("Function duration", "412 / 1,000 GB-h", 0.41, PURPLE),
		("Image optimizations", "4,710 / 5,000", 0.94, RED),
	];
	for (i, (label, amount, share, fill)) in meters.iter().enumerate() {
		let y = 339.0 + 54.0 * i as f32;
		add(t(label, ts(13.0, 20.0, 400.0), INK, 949.0, y));
		add(rt(amount, ts(13.0, 20.0, 400.0), INK2, 1227.0, y));
		add(bx(949.0, y + 28.0, 278.0, 6.0, PLATE, 3.0));
		add(bx(949.0, y + 28.0, (278.0 * *share as f32).round(), 6.0, *fill, 3.0));
	}
	add(bx(949.0, 501.0, 278.0, 1.0, LINE, 0.0));
	add(t("Spend management", ts(14.0, 20.0, 500.0), INK, 949.0, 522.0));
	add(bx(1191.0, 522.0, 36.0, 20.0, BLUE, 10.0));
	add(bx(1209.0, 524.0, 16.0, 16.0, WHITE, 8.0));
	add(t("Alerts at 80% of limits", ts(12.0, 16.0, 400.0), INK3, 949.0, 546.0));

	root
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
