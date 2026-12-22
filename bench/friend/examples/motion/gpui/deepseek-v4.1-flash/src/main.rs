//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{
	borrow::Cow,
	error::Error,
	sync::Arc,
	time::{Duration, Instant},
};

use gpui::{
	App, Bounds, Context, FontWeight, HeadlessAppContext, Window,
	WindowBounds, WindowOptions, canvas, div, point, prelude::*, px, rgb, size,
};

/// The window's size in logical pixels.
const WIDTH: f32 = 1280.;
const HEIGHT: f32 = 800.;

const INK: u32 = 0x171717;
const INK_2: u32 = 0x666666;
const LINE: u32 = 0xEAEAEA;
const PLATE: u32 = 0xEDEDED;
const RING: u32 = 0xD4D4D4;
const BLUE: u32 = 0x0070F3;
const GREEN: u32 = 0x29A383;
const WHITE: u32 = 0xFFFFFF;

const STEPS: [&str; 4] = [
	"Cloning repository",
	"Installing dependencies",
	"Building",
	"Deploying to edge",
];

/// The root view: everything the window shows.
struct Root {
	started_at: Option<Instant>,
}

impl Root {
	fn new() -> Self {
		Self { started_at: None }
	}
}

impl Render for Root {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let now = cx.background_executor().now();
		let started_at = *self.started_at.get_or_insert(now);
		let elapsed = now - started_at;
		let t = elapsed.as_secs_f64() * 1000.;

		if t < 2600. {
			window.request_animation_frame();
		}

		div()
			.size_full()
			.flex()
			.items_center()
			.justify_center()
			.bg(rgb(WHITE))
			.font_family("Geist")
			.text_size(px(14.))
			.text_color(rgb(INK))
			.child(card(t))
	}
}

fn lerp_channel(a: u8, b: u8, f: f32) -> u8 {
	(a as f32 + (b as f32 - a as f32) * f).round() as u8
}

fn fill_color(t: f64) -> u32 {
	let (r0, g0, b0) = ((BLUE >> 16) as u8, (BLUE >> 8) as u8, BLUE as u8);
	let (r1, g1, b1) = ((GREEN >> 16) as u8, (GREEN >> 8) as u8, GREEN as u8);
	if t <= 2000. {
		return BLUE;
	}
	let f = ((t - 2000.) / 300.).min(1.) as f32;
	let r = lerp_channel(r0, r1, f);
	let g = lerp_channel(g0, g1, f);
	let b = lerp_channel(b0, b1, f);
	((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// CSS `cubic-bezier(0, 0, 0.58, 1)` evaluated at `x`.
fn ease_out(x: f64) -> f64 {
	let x = x.clamp(0., 1.);
	if x <= 0. {
		return 0.;
	}
	if x >= 1. {
		return 1.;
	}
	let sample_x = |s: f64| 1.74 * (1. - s) * s * s + s * s * s;
	let sample_dx = |s: f64| 3.48 * s - 2.22 * s * s;
	let mut s = x;
	for _ in 0..12 {
		let dx = sample_x(s) - x;
		let slope = sample_dx(s);
		if slope.abs() < 1e-9 {
			break;
		}
		s = (s - dx / slope).clamp(0., 1.);
	}
	3. * s * s - 2. * s * s * s
}

fn status_mark(t: f64) -> gpui::AnyElement {
	if t < 2000. {
		let rotation = (360. * t / 800.) as f32;
		canvas(
			|_, _, _| {},
			move |bounds, _, window, _| {
				let center = bounds.center();
				let r = 9.;
				let pt = |deg: f32| {
					let a = deg.to_radians();
					point(
						center.x + px(r * a.cos()),
						center.y + px(r * a.sin()),
					)
				};

				let mut ring = gpui::PathBuilder::stroke(px(2.));
				ring.move_to(pt(0.));
				ring.arc_to(point(px(r), px(r)), px(0.), false, true, pt(180.));
				ring.arc_to(point(px(r), px(r)), px(0.), false, true, pt(360.));
				if let Ok(path) = ring.build() {
					window.paint_path(path, rgb(LINE));
				}

				let mut arc = gpui::PathBuilder::stroke(px(2.));
				let start = -135. + rotation;
				arc.move_to(pt(start));
				arc.arc_to(point(px(r), px(r)), px(0.), false, true, pt(start + 90.));
				if let Ok(path) = arc.build() {
					window.paint_path(path, rgb(INK));
				}
			},
		)
		.size(px(20.))
		.into_any_element()
	} else {
		div()
			.size(px(20.))
			.rounded_full()
			.bg(rgb(GREEN))
			.into_any_element()
	}
}

fn card(t: f64) -> gpui::AnyElement {
	let p = (t / 2000.).min(1.);
	let pct = ((p * 100. + 0.5 + 1e-6).floor() as u32).min(100);
	let title = if t < 2000. {
		"Deploying web"
	} else {
		"Deployed web"
	};
	let fill = fill_color(t);

	let rows = (0..4).map(|i| {
		let start = 150. * i as f64;
		let u = ((t - start) / 300.).clamp(0., 1.);
		let eased = ease_out(u);
		let opacity = eased as f32;
		let dy = 8. * (1. - eased);
		let done = t >= 500. * (i + 1) as f64;

		let mark = if done {
			div()
				.size(px(16.))
				.rounded_full()
				.bg(rgb(GREEN))
				.into_any_element()
		} else {
			div()
				.size(px(16.))
				.rounded_full()
				.border_2()
				.border_color(rgb(RING))
				.into_any_element()
		};

		div()
			.h(px(32.))
			.w_full()
			.relative()
			.top(px(dy as f32))
			.opacity(opacity)
			.flex()
			.items_center()
			.child(mark)
			.child(
				div()
					.ml(px(12.))
					.text_size(px(14.))
					.line_height(px(20.))
					.font_weight(FontWeight(400.))
					.text_color(rgb(INK))
					.child(STEPS[i]),
			)
			.into_any_element()
	});

	div()
		.w(px(520.))
		.h(px(272.))
		.bg(rgb(WHITE))
		.border_1()
		.border_color(rgb(LINE))
		.rounded(px(16.))
		.p(px(32.))
		.flex()
		.flex_col()
		.child(
			div()
				.h(px(28.))
				.w_full()
				.flex()
				.items_center()
				.justify_between()
				.child(
					div()
						.flex()
						.items_center()
						.child(status_mark(t))
						.child(
							div()
								.ml(px(12.))
								.text_size(px(18.))
								.line_height(px(28.))
								.font_weight(FontWeight(600.))
								.text_color(rgb(INK))
								.child(title),
						),
				)
				.child(
					div()
						.w(px(64.))
						.text_right()
						.text_size(px(14.))
						.line_height(px(20.))
						.font_weight(FontWeight(500.))
						.text_color(rgb(INK_2))
						.child(format!("{pct}%")),
				),
		)
		.child(
			div()
				.mt(px(20.))
				.w_full()
				.h(px(6.))
				.rounded(px(3.))
				.bg(rgb(PLATE))
				.relative()
				.child(
					div()
						.absolute()
						.left(px(0.))
						.top(px(0.))
						.h_full()
						.w(px((p * 456.) as f32))
						.rounded(px(3.))
						.bg(rgb(fill)),
				),
		)
		.child(
			div()
				.mt(px(24.))
				.w_full()
				.flex()
				.flex_col()
				.children(rows),
		)
		.into_any_element()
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
			|_, cx| cx.new(|_| Root::new()),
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
	let window = cx.open_window(size(px(WIDTH), px(HEIGHT)), |_, cx| cx.new(|_| Root::new()))?;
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
