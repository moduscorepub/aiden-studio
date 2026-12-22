//! A GPUI app with one 1280×800 window. `app --shot PATH [--at MS]` renders
//! the same window offscreen and writes it to PATH as a PNG instead of opening
//! it: its first frame, or the frame MS milliseconds later.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use std::time::Instant;

use gpui::{
	App, Bounds, Context, FontWeight, HeadlessAppContext, PathBuilder, Window, WindowBounds,
	WindowOptions, canvas, div, point, prelude::*, px, rgb, size,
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

const STEPS: [&str; 4] = [
	"Cloning repository",
	"Installing dependencies",
	"Building",
	"Deploying to edge",
];

/// The root view: everything the window shows.
struct Root {
	start: Option<Instant>,
}

/// CSS `cubic-bezier(0, 0, 0.58, 1)` at progress `u` in 0..=1.
fn ease_out(u: f32) -> f32 {
	let (mut lo, mut hi) = (0f32, 1f32);
	for _ in 0..32 {
		let s = (lo + hi) / 2.;
		let x = 3. * (1. - s) * s * s * 0.58 + s * s * s;
		if x < u {
			lo = s;
		} else {
			hi = s;
		}
	}
	let s = (lo + hi) / 2.;
	3. * (1. - s) * s * s + s * s * s
}

fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
	let ch = |shift: u32| {
		let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
		((x + (y - x) * t).round() as u32) & 0xff
	};
	(ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// The 20×20 spinner: a line-colored ring with an ink quarter at `rot` degrees.
fn spinner(rot: f32) -> impl IntoElement {
	canvas(
		|_, _, _| (),
		move |bounds, _, window, _| {
			let c = bounds.center();
			let r = 9f32;
			let pt = |deg: f32| {
				let a = deg.to_radians();
				point(c.x + px(r * a.sin()), c.y - px(r * a.cos()))
			};
			let arc = |from: f32, to: f32, color: u32, window: &mut Window| {
				let mut b = PathBuilder::stroke(px(2.));
				b.move_to(pt(from));
				let mid = (from + to) / 2.;
				b.arc_to(point(px(r), px(r)), px(0.), false, true, pt(mid));
				b.arc_to(point(px(r), px(r)), px(0.), false, true, pt(to));
				if let Ok(path) = b.build() {
					window.paint_path(path, rgb(color));
				}
			};
			arc(0., 360., LINE, window);
			arc(rot - 45., rot + 45., INK, window);
		},
	)
	.size(px(20.))
}

impl Render for Root {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let now = cx.background_executor().now();
		let start = *self.start.get_or_insert(now);
		let t = now.saturating_duration_since(start).as_secs_f32() * 1000.;
		if t < 2300. {
			window.request_animation_frame();
		}

		let p = (t / 2000.).min(1.);
		let percent = (p * 100. + 0.5).floor() as u32;
		let done = t >= 2000.;
		let fill_color = if done {
			lerp_color(BLUE, GREEN, ((t - 2000.) / 300.).min(1.))
		} else {
			BLUE
		};

		let mark = if done {
			div().size(px(20.)).rounded_full().bg(rgb(GREEN)).into_any_element()
		} else {
			spinner(360. * t / 800.).into_any_element()
		};

		let header = div()
			.h(px(28.))
			.flex()
			.items_center()
			.justify_between()
			.child(
				div()
					.flex()
					.items_center()
					.gap(px(12.))
					.child(mark)
					.child(
						div()
							.text_size(px(18.))
							.line_height(px(28.))
							.font_weight(FontWeight(600.))
							.text_color(rgb(INK))
							.child(if done { "Deployed web" } else { "Deploying web" }),
					),
			)
			.child(
				div()
					.text_size(px(14.))
					.line_height(px(20.))
					.font_weight(FontWeight(500.))
					.text_color(rgb(INK_2))
					.child(format!("{percent}%")),
			);

		let bar = div()
			.mt(px(20.))
			.h(px(6.))
			.w_full()
			.rounded(px(3.))
			.bg(rgb(PLATE))
			.relative()
			.child(
				div()
					.absolute()
					.top_0()
					.left_0()
					.h(px(6.))
					.w(px(p * 456.))
					.rounded(px(3.))
					.bg(rgb(fill_color)),
			);

		let rows = div().mt(px(24.)).children(STEPS.iter().enumerate().map(|(i, text)| {
			let u = ((t - 150. * i as f32) / 300.).clamp(0., 1.);
			let e = ease_out(u);
			let circle = div().size(px(16.)).rounded_full();
			let circle = if t >= 500. * (i as f32 + 1.) {
				circle.bg(rgb(GREEN))
			} else {
				circle.border_2().border_color(rgb(RING))
			};
			div()
				.h(px(32.))
				.flex()
				.items_center()
				.gap(px(12.))
				.relative()
				.top(px(8. * (1. - e)))
				.opacity(e)
				.child(circle)
				.child(
					div()
						.text_size(px(14.))
						.line_height(px(20.))
						.font_weight(FontWeight(400.))
						.text_color(rgb(INK))
						.child(*text),
				)
		}));

		div()
			.size_full()
			.flex()
			.items_center()
			.justify_center()
			.bg(rgb(0xffffff))
			.font_family("Geist")
			.child(
				div()
					.w(px(520.))
					.h(px(272.))
					.p(px(32.))
					.bg(rgb(0xffffff))
					.border_1()
					.border_color(rgb(LINE))
					.rounded(px(16.))
					.child(header)
					.child(bar)
					.child(rows),
			)
	}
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
			|_, cx| cx.new(|_| Root { start: None }),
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
	let window = cx.open_window(size(px(WIDTH), px(HEIGHT)), |_, cx| cx.new(|_| Root { start: None }))?;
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
