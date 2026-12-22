//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.

use rune::{AppSpec, Color, Cx, El, LineCap, Shape, TextStyle, Tx, canvas, col, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

const INK: u32 = 0x171717;
const INK_2: u32 = 0x666666;
const LINE: u32 = 0xEAEAEA;
const PLATE: u32 = 0xEDEDED;
const RING: u32 = 0xD4D4D4;
const BLUE: u32 = 0x0070F3;
const GREEN: u32 = 0x29A383;

const STEPS: [&str; 4] = ["Cloning repository", "Installing dependencies", "Building", "Deploying to edge"];
const DURATION: f64 = 2000.0;
const BAR_W: f64 = 456.0;

#[derive(Default)]
struct State {
	/// Milliseconds since the first frame.
	t: f64,
}

fn c(hex: u32) -> Color {
	Color::srgb(hex)
}

/// Linear blend of each sRGB channel of two hex colors.
fn mix(a: u32, b: u32, k: f64) -> u32 {
	let ch = |shift: u32| {
		let (x, y) = (((a >> shift) & 0xff) as f64, ((b >> shift) & 0xff) as f64);
		(x + (y - x) * k).round() as u32
	};
	(ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// CSS `cubic-bezier(0, 0, 0.58, 1)` evaluated at time fraction `x`.
fn ease_out(x: f64) -> f64 {
	let x = x.clamp(0.0, 1.0);
	let (mut lo, mut hi) = (0.0f64, 1.0f64);
	for _ in 0..40 {
		let u = (lo + hi) / 2.0;
		let bx = 3.0 * (1.0 - u) * u * u * 0.58 + u * u * u;
		if bx < x { lo = u } else { hi = u }
	}
	let u = (lo + hi) / 2.0;
	3.0 * (1.0 - u) * u * u + u * u * u
}

fn spinner(t: f64) -> El {
	let r = 9.0f32;
	let pt = |deg: f32| {
		let a = deg.to_radians();
		[10.0 + r * a.sin(), 10.0 - r * a.cos()]
	};
	let arc = |from: f32, to: f32| {
		let (a, b) = (pt(from), pt(to));
		format!("M {} {} A {r} {r} 0 {} 1 {} {}", a[0], a[1], (to - from > 180.0) as u8, b[0], b[1])
	};
	let shape = Shape::new()
		.stroke_svg(&arc(45.0, 315.0), 2.0, LineCap::Butt, c(LINE))
		.stroke_svg(&arc(-45.0, 45.0), 2.0, LineCap::Butt, c(INK));
	canvas(shape).size(20.0, 20.0).rotate((360.0 * t / 800.0).to_radians() as f32)
}

fn step_row(i: usize, t: f64) -> El {
	let start = 150.0 * i as f64;
	let k = ease_out((t - start) / 300.0);
	let done = t >= 500.0 * (i as f64 + 1.0);
	let mark = if done {
		el().size(16.0, 16.0).radius(8.0).fill(c(GREEN))
	} else {
		el().size(16.0, 16.0).radius(8.0).border(2.0, c(RING))
	};
	row()
		.w_full()
		.h(32.0)
		.items_center()
		.gap(12.0)
		.opacity(k as f32)
		.transform_matrix([1.0, 0.0, 0.0, 1.0, 0.0, (8.0 * (1.0 - k)) as f32])
		.child(mark)
		.child(text(STEPS[i]).font(TextStyle { line_height: 20.0, ..TextStyle::new(14.0, 400.0) }).color(c(INK)))
}

fn view(s: &State, _: &mut Cx<State>) -> El {
	let t = s.t;
	let done = t >= DURATION;
	let p = (t / DURATION).min(1.0);
	let pct = (p * 100.0 + 0.5).floor() as u32;
	let fill = if done { mix(BLUE, GREEN, ((t - DURATION) / 300.0).min(1.0)) } else { BLUE };

	let mark = if done { el().size(20.0, 20.0).radius(10.0).fill(c(GREEN)) } else { spinner(t) };
	let header = row()
		.w_full()
		.h(28.0)
		.items_center()
		.justify_between()
		.child(
			row()
				.items_center()
				.gap(12.0)
				.child(mark)
				.child(text(if done { "Deployed web" } else { "Deploying web" }).font(TextStyle { line_height: 28.0, ..TextStyle::new(18.0, 600.0) }).color(c(INK))),
		)
		.child(text(format!("{pct}%")).font(TextStyle { line_height: 20.0, ..TextStyle::new(14.0, 500.0) }).color(c(INK_2)));

	let bar = row()
		.w_full()
		.h(6.0)
		.mt(20.0)
		.radius(3.0)
		.fill(c(PLATE))
		.child(el().w((p * BAR_W) as f32).h(6.0).radius(3.0).fill(c(fill)));

	let mut steps = col().w_full().mt(24.0);
	for i in 0..STEPS.len() {
		steps = steps.child(step_row(i, t));
	}

	let card = col()
		.w(520.0)
		.h(272.0)
		.padding(32.0)
		.radius(16.0)
		.fill(c(0xFFFFFF))
		.border(1.0, c(LINE))
		.border_layout()
		.child(header)
		.child(bar)
		.child(steps);

	col().w_full().h_full().center().fill(c(0xFFFFFF)).child(card)
}

fn poll(s: &mut State, t: f64, _: &mut Tx) -> bool {
	s.t = t * 1000.0;
	true
}

fn main() {
	rune::run(AppSpec::<State> {
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		poll: Some(poll),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
