//! The app: one 1280×800 window whose `view` builds a Rune element tree from the state.
//!
//! A deploy-progress card (see `design/DESIGN.md`): every animated value is a pure function of
//! the frame clock, which `poll` stores in the state and `view` renders without springs.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
use std::time::Duration;

use rune::{AppSpec, Color, Cx, El, LineCap, Path, Shape, TextStyle, Tx, col, el, row, text};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

const INK: u32 = 0x171717;
const INK_2: u32 = 0x666666;
const LINE: u32 = 0xEAEAEA;
const PLATE: u32 = 0xEDEDED;
const RING: u32 = 0xD4D4D4;
const BLUE: u32 = 0x0070F3;
const GREEN: u32 = 0x29A383;
const WHITE: u32 = 0xFFFFFF;

/// When the deployment finishes, and how long the bar then takes to turn green (ms).
const DONE_MS: f64 = 2000.0;
const FADE_MS: f64 = 300.0;
/// Spinner period, row entrance stagger and duration, and row completion interval (ms).
const TURN_MS: f64 = 800.0;
const ROW_STAGGER_MS: f64 = 150.0;
const ROW_ENTER_MS: f64 = 300.0;
const ROW_DONE_MS: f64 = 500.0;
/// The fill's full length. The design measures it as the card's inner width, but its track spans
/// the true inner width (520 − 2 × (1 + 32) = 454), so a full fill overhangs the track by 2.
const FILL_W: f32 = 456.0;

const STEPS: [&str; 4] = ["Cloning repository", "Installing dependencies", "Building", "Deploying to edge"];

#[derive(Default)]
struct State {
	/// Milliseconds since the first frame.
	ms: f64,
}

fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
	let ms = t * 1000.0;
	// The spinner turns until the deployment is done; the bar fades until DONE + FADE.
	if ms < DONE_MS + FADE_MS {
		tx.wake_after(Duration::ZERO);
	}
	if ms == s.ms {
		return false;
	}
	s.ms = ms;
	tx.instant();
	true
}

/// CSS `cubic-bezier(0, 0, 0.58, 1)` (`ease-out`) at progress `x` in 0..1.
fn ease_out(x: f64) -> f64 {
	const X1: f64 = 0.0;
	const X2: f64 = 0.58;
	let bez = |u: f64, p1: f64, p2: f64| {
		let v = 1.0 - u;
		3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u
	};
	// The curve's x is monotonic in u: bisect for the u whose x is `x`, then read its y.
	let (mut lo, mut hi) = (0.0, 1.0);
	for _ in 0..40 {
		let mid = (lo + hi) / 2.0;
		if bez(mid, X1, X2) < x { lo = mid } else { hi = mid }
	}
	bez((lo + hi) / 2.0, 0.0, 1.0)
}

/// Each sRGB channel of `a` moved `k` of the way to `b`.
fn mix_srgb(a: u32, b: u32, k: f64) -> Color {
	let ch = |c: u32, shift: u32| f64::from((c >> shift) & 0xFF);
	let lerp = |shift| (ch(a, shift) + (ch(b, shift) - ch(a, shift)) * k).round() as u8;
	Color::srgb_u8(lerp(16), lerp(8), lerp(0))
}

fn spinner(ms: f64) -> El {
	let angle = (TAU as f64 * ms / TURN_MS) as f32;
	let ring = Path::arc([10.0, 10.0], 9.0, 0.0, TAU);
	let top = Path::arc([10.0, 10.0], 9.0, -FRAC_PI_2 - FRAC_PI_4, -FRAC_PI_2 + FRAC_PI_4);
	el().size(20.0, 20.0)
		.shape(
			Shape::new()
				.stroke_path(&ring, 2.0, LineCap::Butt, Color::srgb(LINE))
				.stroke_path(&top, 2.0, LineCap::Butt, Color::srgb(INK)),
		)
		.rotate(angle)
}

fn dot(d: f32, c: u32) -> El {
	el().size(d, d).radius(d / 2.0).fill(Color::srgb(c))
}

fn step_row(i: usize, label: &str, ms: f64) -> El {
	let start = ROW_STAGGER_MS * i as f64;
	let k = ease_out(((ms - start) / ROW_ENTER_MS).clamp(0.0, 1.0)) as f32;
	let mark = if ms >= ROW_DONE_MS * (i + 1) as f64 {
		dot(16.0, GREEN)
	} else {
		el().size(16.0, 16.0).radius(8.0).border(2.0, Color::srgb(RING))
	};
	row()
		.h(32.0)
		.items_center()
		.gap(12.0)
		.opacity(k)
		.offset(0.0, 8.0 * (1.0 - k))
		.child(mark)
		.child(text(label).font(TextStyle::new(14.0, 400.0).lh(20.0)).color(Color::srgb(INK)))
}

fn view(s: &State, _: &mut Cx<State>) -> El {
	let ms = s.ms;
	let done = ms >= DONE_MS;
	let p = (ms / DONE_MS).min(1.0);
	let fill_color = mix_srgb(BLUE, GREEN, ((ms - DONE_MS) / FADE_MS).clamp(0.0, 1.0));

	let header = row()
		.h(28.0)
		.items_center()
		.child(if done { dot(20.0, GREEN) } else { spinner(ms) })
		.child(
			text(if done { "Deployed web" } else { "Deploying web" })
				.font(TextStyle::new(18.0, 600.0).lh(28.0))
				.color(Color::srgb(INK))
				.ml(12.0),
		)
		.child(el().grow(1.0))
		.child(
			text(format!("{}%", (p * 100.0).round() as u32))
				.font(TextStyle::new(14.0, 500.0).lh(20.0))
				.color(Color::srgb(INK_2)),
		);

	let bar = el()
		.w_full()
		.h(6.0)
		.radius(3.0)
		.fill(Color::srgb(PLATE))
		.child(el().absolute(0.0, 0.0).size(p as f32 * FILL_W, 6.0).radius(3.0).fill(fill_color));

	let card = col()
		.size(520.0, 272.0)
		// Rune's border takes no layout space: 1 for it plus the design's 32 of padding.
		.padding(33.0)
		.radius(16.0)
		.fill(Color::srgb(WHITE))
		.border(1.0, Color::srgb(LINE))
		.child(header)
		.child(bar.mt(20.0))
		.child(
			col().mt(24.0).children(STEPS.iter().enumerate().map(|(i, label)| step_row(i, label, ms))),
		);

	col().w_full().h_full().center().fill(Color::srgb(WHITE)).instant_changes().child(card)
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
