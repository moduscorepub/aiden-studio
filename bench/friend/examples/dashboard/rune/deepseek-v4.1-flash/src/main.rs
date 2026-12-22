//! Overview dashboard: one static 1280×800 screen built from Rune elements.

use rune::{AppSpec, Color, Cx, El, TextStyle, col, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

#[derive(Default)]
struct State;

fn ink() -> Color { Color::srgb(0x171717) }
fn ink2() -> Color { Color::srgb(0x666666) }
fn ink3() -> Color { Color::srgb(0x8F8F8F) }
fn line() -> Color { Color::srgb(0xEAEAEA) }
fn plate() -> Color { Color::srgb(0xEDEDED) }
fn wash() -> Color { Color::srgb(0xFAFAFA) }
fn white() -> Color { Color::srgb(0xFFFFFF) }
fn blue() -> Color { Color::srgb(0x0070F3) }
fn purple() -> Color { Color::srgb(0x7928CA) }
fn amber() -> Color { Color::srgb(0xF5A623) }
fn green() -> Color { Color::srgb(0x29A383) }
fn red() -> Color { Color::srgb(0xE5484D) }

/// A text element with size/line-height/weight and color.
fn tx(s: &str, size: f32, lh: f32, weight: f32, color: Color) -> El {
	text(s).font(TextStyle::new(size, weight).lh(lh)).color(color)
}

/// 1px horizontal rule filling the parent's inner width.
fn hrule() -> El {
	el().w_full().h(1.0).fill(line())
}

fn sidebar() -> El {
	let mut nav = col().w_full().gap(2.0);
	for (name, selected) in [
		("Overview", true),
		("Deployments", false),
		("Analytics", false),
		("Logs", false),
		("Storage", false),
		("Settings", false),
	] {
		let item = row().w_full().h(32.0).px(10.0).center_y().radius(6.0);
		let item = if selected {
			item.fill(plate()).child(tx(name, 14.0, 20.0, 500.0, ink()))
		} else {
			item.child(tx(name, 14.0, 20.0, 400.0, ink2()))
		};
		nav = nav.child(item);
	}

	let mut projects = col().w_full().mt(24.0);
	projects = projects.child(el().pl(10.0).child(tx("Projects", 12.0, 16.0, 500.0, ink3())));
	let mut list = col().w_full().mt(8.0);
	for (name, color) in [("web", blue()), ("api", purple()), ("docs", amber())] {
		list = list.child(
			row()
				.w_full()
				.h(32.0)
				.pl(10.0)
				.center_y()
				.gap(10.0)
				.child(el().size(8.0, 8.0).radius(4.0).fill(color))
				.child(tx(name, 14.0, 20.0, 400.0, ink2())),
		);
	}
	projects = projects.child(list);

	let content = col()
		.w(239.0)
		.h_full()
		.padding(16.0)
		.fill(wash())
		.child(
			row()
				.w_full()
				.h(36.0)
				.center_y()
				.gap(10.0)
				.child(
					row()
						.size(28.0, 28.0)
						.radius(8.0)
						.fill(ink())
						.center()
						.child(tx("A", 14.0, 20.0, 600.0, white())),
				)
				.child(
					col()
						.child(tx("Acme Inc", 14.0, 20.0, 600.0, ink()))
						.child(tx("Pro plan", 12.0, 16.0, 400.0, ink3())),
				),
		)
		.child(nav.mt(20.0))
		.child(projects)
		.child(el().grow(1.0))
		.child(hrule())
		.child(
			row()
				.w_full()
				.h(36.0)
				.mt(16.0)
				.center_y()
				.gap(10.0)
				.child(
					row()
						.size(32.0, 32.0)
						.radius(16.0)
						.fill(Color::srgb(0xEBEBEB))
						.center()
						.child(tx("MK", 12.0, 16.0, 600.0, ink())),
				)
				.child(
					col()
						.child(tx("Mira Kowalski", 13.0, 20.0, 500.0, ink()))
						.child(tx("mira@acme.dev", 12.0, 16.0, 400.0, ink3())),
				),
		);

	row()
		.w(240.0)
		.h_full()
		.child(content)
		.child(el().w(1.0).h_full().fill(line()))
}

fn header() -> El {
	let left = col()
		.child(tx("Overview", 24.0, 32.0, 600.0, ink()))
		.child(tx("Production traffic for the last 7 days", 14.0, 20.0, 400.0, ink2()).mt(4.0));

	let search = row()
		.size(240.0, 36.0)
		.pl(13.0)
		.pr(12.0)
		.center_y()
		.radius(8.0)
		.fill(white())
		.border(1.0, line())
		.child(tx("Search projects…", 14.0, 20.0, 400.0, ink3()));

	let button = row()
		.h(36.0)
		.px(16.0)
		.center_y()
		.radius(8.0)
		.fill(ink())
		.child(tx("New Project", 14.0, 20.0, 500.0, white()));

	row()
		.w_full()
		.h(56.0)
		.justify_between()
		.center_y()
		.child(left)
		.child(row().center_y().gap(12.0).child(search).child(button))
}

fn stat(label: &str, value: &str, pill: &str, fill: Color, color: Color) -> El {
	col()
		.size(232.0, 138.0)
		.padding(21.0)
		.radius(12.0)
		.fill(white())
		.border(1.0, line())
		.items_start()
		.child(tx(label, 13.0, 18.0, 400.0, ink2()))
		.child(tx(value, 28.0, 36.0, 600.0, ink()).mt(8.0))
		.child(
			row()
				.h(22.0)
				.px(8.0)
				.mt(12.0)
				.radius(11.0)
				.center_y()
				.fill(fill)
				.child(tx(pill, 12.0, 16.0, 500.0, color)),
		)
}

fn stats() -> El {
	let good_fill = Color::srgb(0xE9F8EE);
	let good_text = Color::srgb(0x1A7F37);
	let bad_fill = Color::srgb(0xFDECEC);
	let bad_text = Color::srgb(0xCD2B31);
	row()
		.w_full()
		.h(138.0)
		.gap(16.0)
		.child(stat("Requests", "1.28M", "+12.4%", good_fill, good_text))
		.child(stat("Error rate", "0.42%", "-0.08%", good_fill, good_text))
		.child(stat("P95 latency", "184 ms", "+6 ms", bad_fill, bad_text))
		.child(stat("Bandwidth", "3.6 TB", "+4.1%", good_fill, good_text))
}

const PROJECT_W: f32 = 240.0;
const STATUS_W: f32 = 130.0;
const BRANCH_W: f32 = 148.0;

fn deployments() -> El {
	let head = row()
		.w_full()
		.h(64.0)
		.px(21.0)
		.justify_between()
		.center_y()
		.child(tx("Recent deployments", 16.0, 24.0, 600.0, ink()))
		.child(tx("View all", 13.0, 20.0, 400.0, ink2()));

	let columns = row()
		.w_full()
		.h(34.0)
		.px(20.0)
		.center_y()
		.fill(wash())
		.child(el().w(PROJECT_W).child(tx("Project", 12.0, 16.0, 500.0, ink3())))
		.child(el().w(STATUS_W).child(tx("Status", 12.0, 16.0, 500.0, ink3())))
		.child(el().w(BRANCH_W).child(tx("Branch", 12.0, 16.0, 500.0, ink3())))
		.child(el().grow(1.0).justify_end().child(tx("Age", 12.0, 16.0, 500.0, ink3())));
	let columns = row().w_full().px(1.0).child(columns);

	let rows = [
		("web", "Bump edge runtime to 4.2", "Ready", green(), "main", "2m ago"),
		("api", "Add per-key rate limits", "Building", amber(), "feat/rate-limits", "9m ago"),
		("docs", "Document webhooks v2", "Ready", green(), "main", "1h ago"),
		("web", "Fix hydration mismatch on /pricing", "Error", red(), "fix/hydration", "3h ago"),
		("api", "Cache JWKS for 10 minutes", "Ready", green(), "main", "5h ago"),
	];

	let mut body = col().w_full();
	for (i, (project, commit, status, dot, branch, age)) in rows.into_iter().enumerate() {
		if i > 0 {
			body = body.child(hrule());
		}
		body = body.child(
			row()
				.w_full()
				.h(64.0)
				.px(21.0)
				.center_y()
				.child(
					col()
						.w(PROJECT_W)
						.child(tx(project, 14.0, 20.0, 500.0, ink()))
						.child(tx(commit, 12.0, 16.0, 400.0, ink3()).mt(2.0)),
				)
				.child(
					row()
						.w(STATUS_W)
						.center_y()
						.gap(8.0)
						.child(el().size(8.0, 8.0).radius(4.0).fill(dot))
						.child(tx(status, 14.0, 20.0, 400.0, ink())),
				)
				.child(el().w(BRANCH_W).child(tx(branch, 13.0, 20.0, 400.0, ink2())))
				.child(el().grow(1.0).justify_end().child(tx(age, 13.0, 20.0, 400.0, ink3()))),
		);
	}

	col()
		.size(640.0, 494.0)
		.pt(1.0)
		.radius(12.0)
		.fill(white())
		.border(1.0, line())
		.child(head)
		.child(hrule())
		.child(columns)
		.child(hrule())
		.child(body)
}

fn meter(label: &str, amount: &str, share: f32, color: Color) -> El {
	col()
		.w_full()
		.child(
			row()
				.w_full()
				.justify_between()
				.center_y()
				.child(tx(label, 13.0, 20.0, 400.0, ink()))
				.child(tx(amount, 13.0, 20.0, 400.0, ink2())),
		)
		.child(
			row()
				.w_full()
				.h(6.0)
				.mt(8.0)
				.radius(3.0)
				.fill(plate())
				.child(el().h(6.0).w_frac(share).radius(3.0).fill(color)),
		)
}

fn usage() -> El {
	let meters = col()
		.w_full()
		.mt(20.0)
		.gap(20.0)
		.child(meter("Edge requests", "1.28M / 2M", 0.64, blue()))
		.child(meter("Function duration", "412 / 1,000 GB-h", 0.41, purple()))
		.child(meter("Image optimizations", "4,710 / 5,000", 0.94, red()));

	let knob = el().absolute(18.0, 2.0).size(16.0, 16.0).radius(8.0).fill(white());
	let switch = row().size(36.0, 20.0).radius(10.0).fill(blue()).child(knob);

	let spend = col()
		.w_full()
		.mt(20.0)
		.child(
			row()
				.w_full()
				.h(20.0)
				.justify_between()
				.center_y()
				.child(tx("Spend management", 14.0, 20.0, 500.0, ink()))
				.child(switch),
		)
		.child(tx("Alerts at 80% of limits", 12.0, 16.0, 400.0, ink3()).mt(4.0));

	col()
		.size(320.0, 494.0)
		.padding(21.0)
		.radius(12.0)
		.fill(white())
		.border(1.0, line())
		.child(
			row()
				.w_full()
				.h(24.0)
				.justify_between()
				.center_y()
				.child(tx("Usage", 16.0, 24.0, 600.0, ink()))
				.child(tx("Dec 1 – Dec 18", 13.0, 20.0, 400.0, ink3())),
		)
		.child(meters)
		.child(hrule().mt(20.0))
		.child(spend)
}

fn view(_: &State, _: &mut Cx<State>) -> El {
	let main = col()
		.grow(1.0)
		.h_full()
		.padding(32.0)
		.fill(white())
		.child(header())
		.child(stats().mt(24.0))
		.child(row().w_full().h(494.0).mt(24.0).gap(16.0).child(deployments()).child(usage()));

	row().w_full().h_full().fill(white()).child(sidebar()).child(main)
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
