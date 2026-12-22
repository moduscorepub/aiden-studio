//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, TextStyle, col, el, row, spacer, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

#[derive(Default)]
struct State;

fn c(h: u32) -> Color {
	Color::srgb(h)
}
const INK: u32 = 0x171717;
const INK2: u32 = 0x666666;
const INK3: u32 = 0x8F8F8F;
const LINE: u32 = 0xEAEAEA;
const PLATE: u32 = 0xEDEDED;
const WASH: u32 = 0xFAFAFA;
const WHITE: u32 = 0xFFFFFF;

fn t(s: &str, size: f32, lh: f32, w: f32, color: u32) -> El {
	text(s).font(TextStyle::new(size, w).lh(lh)).h(lh).color(c(color))
}

fn line() -> El {
	el().h(1.0).fill(c(LINE))
}

fn dot(color: u32) -> El {
	el().size(8.0, 8.0).radius(4.0).fill(c(color))
}

fn nav(label: &str, sel: bool) -> El {
	row().h(32.0).px(10.0).items_center().radius(6.0)
		.fill(if sel { c(PLATE) } else { c(WASH) })
		.child(if sel { t(label, 14.0, 20.0, 500.0, INK) } else { t(label, 14.0, 20.0, 400.0, INK2) })
}

fn project(name: &str, color: u32) -> El {
	row().h(32.0).px(10.0).items_center().gap(10.0).child(dot(color)).child(t(name, 14.0, 20.0, 400.0, INK2))
}

fn sidebar() -> El {
	let mut navc = col().gap(2.0).mt(20.0);
	for (i, n) in ["Overview", "Deployments", "Analytics", "Logs", "Storage", "Settings"].iter().enumerate() {
		navc = navc.child(nav(n, i == 0));
	}
	col().w(239.0).h_full().padding(16.0).fill(c(WASH))
		.child(
			row().h(36.0).items_center().gap(10.0)
				.child(row().size(28.0, 28.0).radius(8.0).fill(c(INK)).center().child(t("A", 14.0, 20.0, 600.0, WHITE)))
				.child(col().child(t("Acme Inc", 14.0, 20.0, 600.0, INK)).child(t("Pro plan", 12.0, 16.0, 400.0, INK3))),
		)
		.child(navc)
		.child(col().mt(24.0).child(el().px(10.0).child(t("Projects", 12.0, 16.0, 500.0, INK3))).child(
			col().mt(8.0).child(project("web", 0x0070F3)).child(project("api", 0x7928CA)).child(project("docs", 0xF5A623)),
		))
		.child(spacer())
		.child(line())
		.child(
			row().h(36.0).mt(16.0).items_center().gap(10.0)
				.child(row().size(32.0, 32.0).radius(16.0).fill(c(0xEBEBEB)).center().child(t("MK", 12.0, 16.0, 600.0, INK)))
				.child(col().child(t("Mira Kowalski", 13.0, 20.0, 500.0, INK)).child(t("mira@acme.dev", 12.0, 16.0, 400.0, INK3))),
		)
}

fn header() -> El {
	row().h(56.0).items_center()
		.child(col().gap(4.0)
			.child(t("Overview", 24.0, 32.0, 600.0, INK))
			.child(t("Production traffic for the last 7 days", 14.0, 20.0, 400.0, INK2)))
		.child(spacer())
		.child(row().w(240.0).h(36.0).px(12.0).items_center().radius(8.0).fill(c(WHITE)).border(1.0, c(LINE)).border_layout()
			.child(t("Search projects…", 14.0, 20.0, 400.0, INK3)))
		.child(row().h(36.0).px(16.0).ml(12.0).items_center().radius(8.0).fill(c(INK))
			.child(t("New Project", 14.0, 20.0, 500.0, WHITE)))
}

fn stat(label: &str, value: &str, pill: &str, good: bool) -> El {
	let (bg, fg) = if good { (0xE9F8EE, 0x1A7F37) } else { (0xFDECEC, 0xCD2B31) };
	col().w(232.0).h(138.0).padding(20.0).radius(12.0).fill(c(WHITE)).border(1.0, c(LINE)).border_layout()
		.child(t(label, 13.0, 18.0, 400.0, INK2))
		.child(el().mt(8.0).child(t(value, 28.0, 36.0, 600.0, INK)))
		.child(row().mt(12.0).h(22.0).px(8.0).items_center().radius(11.0).fill(c(bg)).self_start()
			.child(t(pill, 12.0, 16.0, 500.0, fg)))
}

fn deploy(name: &str, msg: &str, st: &str, sc: u32, br: &str, age: &str) -> El {
	row().h(64.0).px(20.0).items_center()
		.child(col().w(240.0).gap(2.0).child(t(name, 14.0, 20.0, 500.0, INK)).child(t(msg, 12.0, 16.0, 400.0, INK3)))
		.child(row().w(130.0).items_center().gap(8.0).child(dot(sc)).child(t(st, 14.0, 20.0, 400.0, INK)))
		.child(el().w(148.0).child(t(br, 13.0, 20.0, 400.0, INK2)))
		.child(spacer())
		.child(t(age, 13.0, 20.0, 400.0, INK3))
}

fn deployments() -> El {
	let rows = [
		("web", "Bump edge runtime to 4.2", "Ready", 0x29A383, "main", "2m ago"),
		("api", "Add per-key rate limits", "Building", 0xF5A623, "feat/rate-limits", "9m ago"),
		("docs", "Document webhooks v2", "Ready", 0x29A383, "main", "1h ago"),
		("web", "Fix hydration mismatch on /pricing", "Error", 0xE5484D, "fix/hydration", "3h ago"),
		("api", "Cache JWKS for 10 minutes", "Ready", 0x29A383, "main", "5h ago"),
	];
	let mut body = col();
	for (i, r) in rows.iter().enumerate() {
		if i > 0 {
			body = body.child(line());
		}
		body = body.child(deploy(r.0, r.1, r.2, r.3, r.4, r.5));
	}
	col().w(640.0).h_full().radius(12.0).fill(c(WHITE)).border(1.0, c(LINE)).border_layout().clip_rounded(12.0)
		.child(row().h(64.0).px(20.0).items_center()
			.child(t("Recent deployments", 16.0, 24.0, 600.0, INK))
			.child(spacer())
			.child(t("View all", 13.0, 20.0, 400.0, INK2)))
		.child(col().h(36.0).fill(c(WASH)).child(line())
			.child(row().grow(1.0).px(20.0).items_center()
				.child(el().w(240.0).child(t("Project", 12.0, 16.0, 500.0, INK3)))
				.child(el().w(130.0).child(t("Status", 12.0, 16.0, 500.0, INK3)))
				.child(el().w(148.0).child(t("Branch", 12.0, 16.0, 500.0, INK3)))
				.child(spacer())
				.child(t("Age", 12.0, 16.0, 500.0, INK3)))
			.child(line()))
		.child(body)
}

fn meter(label: &str, amt: &str, pct: f32, color: u32) -> El {
	col()
		.child(row().h(20.0).items_center().child(t(label, 13.0, 20.0, 400.0, INK)).child(spacer()).child(t(amt, 13.0, 20.0, 400.0, INK2)))
		.child(el().mt(8.0).h(6.0).radius(3.0).fill(c(PLATE))
			.child(el().w(278.0 * pct).h(6.0).radius(3.0).fill(c(color))))
}

fn usage() -> El {
	let sw = el().size(36.0, 20.0).radius(10.0).fill(c(0x0070F3))
		.child(el().size(16.0, 16.0).radius(8.0).fill(c(WHITE)).absolute(18.0, 2.0));
	col().w(320.0).h_full().padding(20.0).radius(12.0).fill(c(WHITE)).border(1.0, c(LINE)).border_layout()
		.child(row().h(24.0).items_center().child(t("Usage", 16.0, 24.0, 600.0, INK)).child(spacer()).child(t("Dec 1 – Dec 18", 13.0, 20.0, 400.0, INK3)))
		.child(col().mt(20.0).gap(20.0)
			.child(meter("Edge requests", "1.28M / 2M", 0.64, 0x0070F3))
			.child(meter("Function duration", "412 / 1,000 GB-h", 0.41, 0x7928CA))
			.child(meter("Image optimizations", "4,710 / 5,000", 0.94, 0xE5484D)))
		.child(line().mt(20.0))
		.child(col().mt(20.0)
			.child(row().h(20.0).items_center().child(t("Spend management", 14.0, 20.0, 500.0, INK)).child(spacer()).child(sw))
			.child(el().mt(4.0).child(t("Alerts at 80% of limits", 12.0, 16.0, 400.0, INK3))))
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	let main = col().grow(1.0).h_full().padding(32.0).gap(24.0)
		.child(header())
		.child(row().gap(16.0)
			.child(stat("Requests", "1.28M", "+12.4%", true))
			.child(stat("Error rate", "0.42%", "-0.08%", true))
			.child(stat("P95 latency", "184 ms", "+6 ms", false))
			.child(stat("Bandwidth", "3.6 TB", "+4.1%", true)))
		.child(row().gap(16.0).grow(1.0).child(deployments()).child(usage()));
	row().w_full().h_full().fill(c(WHITE))
		.child(sidebar())
		.child(el().w(1.0).h_full().fill(c(LINE)))
		.child(main)
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
