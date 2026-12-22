//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{
	borrow::Cow,
	error::Error,
	f32::consts::PI,
	sync::Arc,
	time::{Duration, Instant},
};

use gpui::{
	App, Bounds, Context, FontWeight, HeadlessAppContext, PathBuilder, Pixels, Point, Rgba, Window,
	WindowBounds, WindowOptions, canvas, div, point, prelude::*, px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

const INK: u32 = 0x171717;
const INK_2: u32 = 0x666666;
const LINE: u32 = 0xeaeaea;
const PLATE: u32 = 0xededed;
const RING: u32 = 0xd4d4d4;
const BLUE: u32 = 0x0070f3;
const GREEN: u32 = 0x29a383;
const WHITE: u32 = 0xffffff;

/// How long the deployment runs, in milliseconds.
const DURATION: f32 = 2000.;
/// How long the fill takes to turn from blue to green after the deployment.
const FADE: f32 = 300.;
/// The fill's width at 100%.
const FILL_WIDTH: f32 = 456.;
const STEPS: [&str; 4] = [
	"Cloning repository",
	"Installing dependencies",
	"Building",
	"Deploying to edge",
];

/// The root view: everything the window shows.
#[derive(Default)]
struct Root {
	/// When the first frame was rendered.
	start: Option<Instant>,
}

impl Render for Root {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let now = cx.background_executor().now();
		let start = *self.start.get_or_insert(now);
		let t = now.duration_since(start).as_secs_f32() * 1000.;
		if t < DURATION + FADE {
			window.request_animation_frame();
		}
		let done = t >= DURATION;
		let p = (t / DURATION).min(1.);

		let fill_color = mix(rgb(BLUE), rgb(GREEN), ((t - DURATION) / FADE).clamp(0., 1.));
		let mark = if done {
			div().size(px(20.)).rounded_full().bg(rgb(GREEN)).into_any_element()
		} else {
			spinner(360. * t / 800.).into_any_element()
		};

		let header = div()
			.h(px(28.))
			.flex()
			.items_center()
			.child(mark)
			.child(
				div()
					.ml(px(12.))
					.text_size(px(18.))
					.line_height(px(28.))
					.font_weight(FontWeight(600.))
					.child(if done { "Deployed web" } else { "Deploying web" }),
			)
			.child(
				div()
					.flex_1()
					.text_right()
					.text_size(px(14.))
					.line_height(px(20.))
					.font_weight(FontWeight(500.))
					.text_color(rgb(INK_2))
					.child(format!("{}%", (p * 100.).round())),
			);

		let bar = div()
			.mt(px(20.))
			.h(px(6.))
			.w_full()
			.rounded(px(3.))
			.bg(rgb(PLATE))
			.child(
				div()
					.h_full()
					.w(px(p * FILL_WIDTH))
					.rounded(px(3.))
					.bg(fill_color),
			);

		let rows = div().mt(px(24.)).children(STEPS.iter().enumerate().map(|(i, text)| {
			let i = i as f32;
			let k = ease_out(((t - 150. * i) / 300.).clamp(0., 1.));
			let circle = div().size(px(16.)).rounded_full();
			let circle = if t >= 500. * (i + 1.) {
				circle.bg(rgb(GREEN))
			} else {
				circle.border(px(2.)).border_color(rgb(RING))
			};
			div()
				.h(px(32.))
				.relative()
				.top(px(8. * (1. - k)))
				.opacity(k)
				.flex()
				.items_center()
				.child(circle)
				.child(div().ml(px(12.)).line_height(px(20.)).child(*text))
		}));

		div()
			.size_full()
			.flex()
			.items_center()
			.justify_center()
			.bg(rgb(WHITE))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(rgb(INK))
			.child(
				div()
					.w(px(520.))
					.h(px(272.))
					.p(px(32.))
					.border_1()
					.border_color(rgb(LINE))
					.rounded(px(16.))
					.bg(rgb(WHITE))
					.child(header)
					.child(bar)
					.child(rows),
			)
	}
}

/// The 20×20 spinner: a line-colored ring whose ink quarter is centered
/// `degrees` clockwise from 12 o'clock.
fn spinner(degrees: f32) -> impl IntoElement {
	canvas(
		|_, _, _| {},
		move |bounds: Bounds<Pixels>, _, window, _| {
			let center = bounds.center();
			let radius = 9.;
			let at = |angle: f32| -> Point<Pixels> {
				point(
					center.x + px(radius * angle.sin()),
					center.y - px(radius * angle.cos()),
				)
			};
			let arc = |from: f32, to: f32| {
				let mut path = PathBuilder::stroke(px(2.));
				path.move_to(at(from));
				path.arc_to(point(px(radius), px(radius)), px(0.), to - from > PI, true, at(to));
				path.build()
			};
			let a = degrees.to_radians();
			let quarter = PI / 4.;
			if let Ok(path) = arc(a + quarter, a + 2. * PI - quarter) {
				window.paint_path(path, rgb(LINE));
			}
			if let Ok(path) = arc(a - quarter, a + quarter) {
				window.paint_path(path, rgb(INK));
			}
		},
	)
	.size(px(20.))
}

/// `a` to `b` by `k`, each sRGB channel interpolated.
fn mix(a: Rgba, b: Rgba, k: f32) -> Rgba {
	let l = |x: f32, y: f32| x + (y - x) * k;
	Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: 1. }
}

/// CSS `ease-out`, `cubic-bezier(0, 0, 0.58, 1)`, at progress `x`.
fn ease_out(x: f32) -> f32 {
	let (x1, y1, x2, y2) = (0., 0., 0.58, 1.);
	let bezier = |s: f32, p1: f32, p2: f32| {
		3. * (1. - s) * (1. - s) * s * p1 + 3. * (1. - s) * s * s * p2 + s * s * s
	};
	// The curve's x grows with s, so bisect for the s that gives x.
	let (mut lo, mut hi) = (0f32, 1f32);
	for _ in 0..30 {
		let mid = (lo + hi) / 2.;
		if bezier(mid, x1, x2) < x {
			lo = mid;
		} else {
			hi = mid;
		}
	}
	bezier((lo + hi) / 2., y1, y2)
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
			|_, cx| cx.new(|_| Root::default()),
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
	let window =
		cx.open_window(size(px(WIDTH), px(HEIGHT)), |_, cx| cx.new(|_| Root::default()))?;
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
