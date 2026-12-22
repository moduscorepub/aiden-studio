//! Deploy progress: one 1280×800 window whose `view` builds a Rune element tree from the state.

use std::f32::consts::{FRAC_PI_2, TAU};

use rune::{AppSpec, Color, Cx, El, TextStyle, Tx, col, el, row, spacer, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

const BLUE_RGB: (u8, u8, u8) = (0x00, 0x70, 0xF3);
const GREEN_RGB: (u8, u8, u8) = (0x29, 0xA3, 0x83);

#[derive(Default)]
struct State {
	t_ms: f32,
}

fn ink() -> Color { Color::srgb(0x171717) }
fn ink2() -> Color { Color::srgb(0x666666) }
fn line() -> Color { Color::srgb(0xEAEAEA) }
fn plate() -> Color { Color::srgb(0xEDEDED) }
fn ring() -> Color { Color::srgb(0xD4D4D4) }
fn blue() -> Color { Color::srgb_u8(BLUE_RGB.0, BLUE_RGB.1, BLUE_RGB.2) }
fn green() -> Color { Color::srgb_u8(GREEN_RGB.0, GREEN_RGB.1, GREEN_RGB.2) }

const STEPS: [&str; 4] = [
	"Cloning repository",
	"Installing dependencies",
	"Building",
	"Deploying to edge",
];

/// CSS `ease-out` = `cubic-bezier(0, 0, 0.58, 1)`.
fn ease_out(u: f32) -> f32 {
	if u <= 0.0 { return 0.0; }
	if u >= 1.0 { return 1.0; }
	// x(s) = 3(1-s)s²·0.58 + s³, y(s) = 3(1-s)s² + s³.
	let x = |s: f64| 1.74 * s * s - 0.74 * s * s * s;
	let mut lo = 0.0_f64;
	let mut hi = 1.0_f64;
	for _ in 0..40 {
		let mid = 0.5 * (lo + hi);
		if x(mid) < u as f64 { lo = mid; } else { hi = mid; }
	}
	let s = 0.5 * (lo + hi);
	(3.0 * s * s - 2.0 * s * s * s) as f32
}

/// Blue until 2000 ms, then linear sRGB-channel fade to green over 300 ms.
fn fill_color(t: f32) -> Color {
	if t < 2000.0 {
		blue()
	} else if t >= 2300.0 {
		green()
	} else {
		let f = (t - 2000.0) / 300.0;
		let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * f).round() as u8;
		Color::srgb_u8(
			mix(BLUE_RGB.0, GREEN_RGB.0),
			mix(BLUE_RGB.1, GREEN_RGB.1),
			mix(BLUE_RGB.2, GREEN_RGB.2),
		)
	}
}

fn spinner(t: f32) -> El {
	let rot = TAU * (t / 800.0);
	el()
		.size(20.0, 20.0)
		.radius(10.0)
		.conic_gradient(
			[0.5, 0.5],
			rot - FRAC_PI_2 / 2.0,
			[
				(0.0, ink()),
				(0.25, ink()),
				(0.25, line()),
				(1.0, line()),
			],
		)
		.cutout_circle([10.0, 10.0], 8.0, 8.0)
}

fn step_row(i: usize, t: f32) -> El {
	let start = 150.0 * i as f32;
	let u = ((t - start) / 300.0).clamp(0.0, 1.0);
	let e = ease_out(u);
	let opacity = if t < start { 0.0 } else { e };
	let dy = 8.0 * (1.0 - e);
	let done = t >= 500.0 * (i + 1) as f32;
	let mark = if done {
		el().size(16.0, 16.0).radius(8.0).fill(green())
	} else {
		el().size(16.0, 16.0).radius(8.0).border(2.0, ring())
	};
	row()
		.w_full()
		.h(32.0)
		.items_center()
		.opacity(opacity)
		.transform_matrix([1.0, 0.0, 0.0, 1.0, 0.0, dy])
		.child(mark)
		.child(text(STEPS[i]).font(TextStyle::new(14.0, 400.0).lh(20.0)).color(ink()).ml(12.0))
}

fn view(s: &State, _: &mut Cx<State>) -> El {
	let t = s.t_ms;
	let p = (t / 2000.0).clamp(0.0, 1.0);
	let pct = ((p * 100.0) + 0.5).floor() as i32;
	let title = if t < 2000.0 { "Deploying web" } else { "Deployed web" };

	let status = if t < 2000.0 {
		spinner(t)
	} else {
		el().size(20.0, 20.0).radius(10.0).fill(green())
	};
	let header = row()
		.w_full()
		.h(28.0)
		.items_center()
		.child(status)
		.child(
			text(title)
				.font(TextStyle::new(18.0, 600.0).lh(28.0))
				.color(ink())
				.ml(12.0),
		)
		.child(spacer())
		.child(
			text(format!("{pct}%"))
				.font(TextStyle::new(14.0, 500.0).lh(20.0))
				.color(ink2())
				// Rune's right side bearing leaves the ink 1px inside the box; the reference aligns the ink to 867.
				.mr(-1.0),
		);

	let bar = el()
		.w_full()
		.h(6.0)
		.radius(3.0)
		.fill(plate())
		.mt(20.0)
		.child(
			el()
				.absolute(0.0, 0.0)
				.w(p * 456.0)
				.h(6.0)
				.radius(3.0)
				.fill(fill_color(t)),
		);

	let rows = col()
		.w_full()
		.mt(24.0)
		.child(step_row(0, t))
		.child(step_row(1, t))
		.child(step_row(2, t))
		.child(step_row(3, t));

	// The reference box model puts the 32px padding inside the 1px border (CSS border-box),
	// while Rune's border takes no layout space, hence 33.
	let card = col()
		.size(520.0, 272.0)
		.padding(33.0)
		.radius(16.0)
		.fill(Color::WHITE)
		.border(1.0, line())
		.child(header)
		.child(bar)
		.child(rows);

	col()
		.w_full()
		.h_full()
		.center()
		.fill(Color::WHITE)
		.child(card)
}

fn poll(s: &mut State, t: f64, _: &mut Tx) -> bool {
	s.t_ms = (t * 1000.0) as f32;
	true
}

fn main() {
	rune::run(AppSpec::<State> {
		poll: Some(poll),
		fonts: &[GEIST],
		families: ("Geist", "ui-monospace"),
		min_size: Some((1280.0, 800.0)),
		..AppSpec::new("app", (1280.0, 800.0), State::default, view)
	});
}
