//! ui-bench's GPUI implementation: the six cases of `../SPEC.md`, styled by
//! mirroring `../shared/bench.css` rule for rule in GPUI builder calls.

#[allow(dead_code)]
#[path = "../../shared/data.rs"]
mod data;

use std::{
	borrow::Cow,
	io::Write as _,
	ops::Range,
	process::ExitCode,
	sync::Arc,
	time::{Duration, Instant},
};

use gpui::{
	App, AppContext as _, Bounds, BoxShadow, Context, Div, FontFeatures, FontStyle, FontWeight,
	HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
	ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, StyledText,
	TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowDecorations,
	WindowOptions, div, hsla, point, prelude::FluentBuilder as _, px, rgb, size, uniform_list,
};

// ── command line ─────────────────────────────────────────────────────────────

/// Parsed command line (SPEC "Command line").
struct Opts {
	case:        &'static str,
	frames:      u32,
	idle_ms:     u64,
	unthrottled: bool,
}

fn usage(msg: &str) -> ExitCode {
	eprintln!("ui-bench-gpui: {msg}");
	eprintln!(
		"usage: ui-bench-gpui --case <startup|list|list-idiomatic|text|grid|anim> [--frames N] \
		 [--idle-ms MS] [--unthrottled] [--shot PATH]"
	);
	ExitCode::from(2)
}

fn parse_args() -> Result<Opts, ExitCode> {
	let mut args = std::env::args().skip(1);
	let mut case = None;
	let mut frames = None;
	let mut idle_ms = 3000;
	let mut unthrottled = false;
	while let Some(arg) = args.next() {
		let mut value = |name: &str| {
			args
				.next()
				.ok_or_else(|| usage(&format!("{name} needs a value")))
		};
		match arg.as_str() {
			"--case" => {
				let v = value("--case")?;
				case = Some(
					*data::CASES
						.iter()
						.find(|&&c| c == v)
						.ok_or_else(|| usage(&format!("unknown case {v:?}")))?,
				);
			},
			"--frames" => {
				frames = Some(
					value("--frames")?
						.parse()
						.map_err(|_| usage("--frames: not a number"))?,
				);
			},
			"--idle-ms" => {
				idle_ms = value("--idle-ms")?
					.parse()
					.map_err(|_| usage("--idle-ms: not a number"))?;
			},
			"--unthrottled" => unthrottled = true,
			"--shot" => {
				value("--shot")?;
				eprintln!(
					"ui-bench-gpui: --shot unsupported: GPUI's only capture path, \
					 Window::render_to_image, exists only with its `test-support` feature and is \
					 implemented only by the test platform, not by the X11 or macOS window"
				);
				return Err(ExitCode::from(3));
			},
			other => return Err(usage(&format!("unknown argument {other:?}"))),
		}
	}
	let case = case.ok_or_else(|| usage("--case is required"))?;
	let frames = frames.unwrap_or_else(|| data::frames(case).expect("known case"));
	Ok(Opts { case, frames, idle_ms, unthrottled })
}

// ── protocol ─────────────────────────────────────────────────────────────────

/// Writes one protocol line to stdout and flushes it.
fn emit(line: &str) {
	let mut out = std::io::stdout().lock();
	let _ = writeln!(out, "{line}");
	let _ = out.flush();
}

/// Milliseconds rounded to microseconds, as JSON.
fn ms(d: Duration) -> String {
	let v = (d.as_secs_f64() * 1e6).round() / 1e3;
	format!("{v}")
}

// ── bench.css, mirrored ──────────────────────────────────────────────────────

fn hex(v: u32) -> Hsla {
	rgb(v).into()
}

fn palette(i: usize) -> Hsla {
	hex(u32::from_str_radix(&data::PALETTE[i % 8][1..], 16).expect("palette hex"))
}

const TEXT: u32 = 0xe6e8eb;
const MUTED: u32 = 0x8b929c;
const LINE: u32 = 0x262a31;
const WHITE: u32 = 0xffffff;

/// `.app`
fn app_div() -> Div {
	div()
		.w(px(1280.))
		.h(px(800.))
		.flex()
		.flex_col()
		.overflow_hidden()
		.bg(hex(0x0f1115))
		.text_color(hex(TEXT))
		.font_family("Geist")
		.text_size(px(14.))
		.line_height(px(20.))
}

/// `font-size: 12px; line-height: 16px`, shared by many small-text rules.
fn small<E: Styled>(e: E) -> E {
	e.text_size(px(12.)).line_height(px(16.))
}

// ── state ────────────────────────────────────────────────────────────────────

struct Setting {
	label: SharedString,
	desc:  SharedString,
	on:    bool,
}

struct Row {
	initials: SharedString,
	title:    SharedString,
	sub:      SharedString,
	badge:    Option<SharedString>,
	time:     SharedString,
	color:    Hsla,
}

struct Paragraph {
	text:       SharedString,
	highlights: Vec<(Range<usize>, HighlightStyle)>,
}

struct Section {
	heading:    SharedString,
	paragraphs: Vec<Paragraph>,
}

struct Card {
	label:   SharedString,
	color:   Hsla,
	x:       f32,
	y:       f32,
	opacity: f32,
}

/// The case's content and its per-frame state.
enum Page {
	Startup { sections: Vec<(SharedString, Vec<Setting>)> },
	List { rows: Vec<Row>, scroll: ScrollHandle },
	ListIdiomatic { rows: Vec<Row>, scroll: UniformListScrollHandle },
	Text { sections: Vec<Section>, width: f32 },
	Grid { state: data::Grid, cells: Vec<SharedString>, changed: Vec<usize> },
	Anim { cards: Vec<Card> },
}

/// Frame-loop bookkeeping (SPEC "Protocol").
struct Clock {
	frames:    u32,
	idle_ms:   u64,
	k:         u32,
	t0:        Instant,
	prev:      Instant,
	intervals: Vec<Duration>,
}

/// The window's root view.
struct Bench {
	case:     &'static str,
	page:     Page,
	checksum: String,
	nodes:    usize,
	rendered: bool,
	clock:    Clock,
}

fn shared(s: impl Into<SharedString>) -> SharedString {
	s.into()
}

impl Bench {
	fn new(opts: &Opts) -> Self {
		let mut texts: Vec<SharedString> = Vec::new();
		let (page, nodes) = match opts.case {
			"startup" => {
				let d = data::startup();
				texts.push(d.title.into());
				texts.extend(d.nav.iter().map(|&s| shared(s)));
				let sections: Vec<_> = d
					.sections
					.into_iter()
					.map(|s| {
						texts.push(s.title.into());
						let settings = s
							.settings
							.into_iter()
							.map(|x| {
								let (label, desc) = (shared(x.label), shared(x.desc));
								texts.extend([label.clone(), desc.clone()]);
								Setting { label, desc, on: x.on }
							})
							.collect::<Vec<_>>();
						(shared(s.title), settings)
					})
					.collect();
				// app, titlebar, body, sidebar, navs, content, per section a title
				// and per setting: setting, setting-text, label, desc, toggle,
				// knob.
				let nodes =
					4 + d.nav.len() + 1 + sections.iter().map(|(_, s)| 1 + 6 * s.len()).sum::<usize>();
				(Page::Startup { sections }, nodes)
			},
			"list" | "list-idiomatic" => {
				let rows: Vec<Row> = data::list()
					.into_iter()
					.map(|r| {
						let row = Row {
							initials: r.initials.into(),
							title:    r.title.into(),
							sub:      r.sub.into(),
							badge:    r.badge.map(SharedString::from),
							time:     r.time.into(),
							color:    palette(r.color),
						};
						texts.extend([row.initials.clone(), row.title.clone(), row.sub.clone()]);
						texts.extend(row.badge.clone());
						texts.push(row.time.clone());
						row
					})
					.collect();
				if opts.case == "list" {
					// app, list, per row: row, avatar, row-main, title, sub, time (+
					// badge).
					let nodes = 2
						+ rows
							.iter()
							.map(|r| 6 + usize::from(r.badge.is_some()))
							.sum::<usize>();
					(Page::List { rows, scroll: ScrollHandle::new() }, nodes)
				} else {
					// app and the uniform_list; rows are built on demand, visible
					// ones only.
					(Page::ListIdiomatic { rows, scroll: UniformListScrollHandle::new() }, 2)
				}
			},
			"text" => {
				let sections: Vec<Section> = data::text()
					.into_iter()
					.map(|s| {
						texts.push(s.heading.clone().into());
						let paragraphs = s
							.paragraphs
							.into_iter()
							.map(|runs| paragraph(runs, &mut texts))
							.collect();
						Section { heading: s.heading.into(), paragraphs }
					})
					.collect();
				// app, doc-scroll, doc, per section a heading and its paragraphs.
				let nodes = 3
					+ sections
						.iter()
						.map(|s| 1 + s.paragraphs.len())
						.sum::<usize>();
				(Page::Text { sections, width: data::text_width(0) as f32 }, nodes)
			},
			"grid" => {
				let state = data::grid();
				texts.extend(data::GRID_HEAD.iter().map(|&s| shared(s)));
				let cells: Vec<SharedString> = state
					.cents
					.iter()
					.map(|&c| shared(data::cents(c)))
					.collect();
				texts.extend(cells.iter().cloned());
				let rows = (data::GRID_ROWS + 1) as usize;
				// app, grid, rows, cells.
				let nodes = 2 + rows + rows * data::GRID_COLS as usize;
				(Page::Grid { state, cells, changed: Vec::new() }, nodes)
			},
			"anim" => {
				let cards: Vec<Card> = (0..data::CARDS)
					.map(|i| {
						let label = shared(data::card_label(i));
						texts.push(label.clone());
						let mut card =
							Card { label, color: palette(i as usize), x: 0., y: 0., opacity: 1. };
						pose(&mut card, i, 0);
						card
					})
					.collect();
				let nodes = 2 + cards.len();
				(Page::Anim { cards }, nodes)
			},
			_ => unreachable!("validated case"),
		};
		let now = Instant::now();
		Self {
			case: opts.case,
			page,
			// Over the strings the view actually shows, in document order, as the
			// harness's `checksum(case)` does over data.js.
			checksum: data::fnv1a(texts.iter().map(SharedString::as_ref)),
			nodes,
			rendered: false,
			clock: Clock {
				frames:    opts.frames,
				idle_ms:   opts.idle_ms,
				k:         0,
				t0:        now,
				prev:      now,
				intervals: Vec::with_capacity(opts.frames as usize),
			},
		}
	}

	/// Applies frame `k`'s state (SPEC "Rules for equivalence" 2).
	fn apply(&mut self, k: u32) {
		match &mut self.page {
			Page::Startup { .. } => {},
			Page::List { scroll, .. } => {
				scroll.set_offset(point(px(0.), -px(data::list_scroll(k) as f32)))
			},
			Page::ListIdiomatic { scroll, .. } => {
				scroll
					.0
					.borrow()
					.base_handle
					.set_offset(point(px(0.), -px(data::list_scroll(k) as f32)));
			},
			Page::Text { width, .. } => *width = data::text_width(k) as f32,
			Page::Grid { state, cells, changed } => {
				state.step(k, changed);
				for &i in changed.iter() {
					cells[i] = data::cents(state.cents[i]).into();
				}
			},
			Page::Anim { cards } => {
				for (i, card) in cards.iter_mut().enumerate() {
					pose(card, i as u32, k);
				}
			},
		}
	}

	/// Runs right after the frame showing the content was presented.
	fn presented(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let content = window.viewport_size();
		emit(&format!(
			r#"{{"ev":"first_frame","scale":{},"width":{},"height":{}}}"#,
			window.scale_factor(),
			f32::from(content.width),
			f32::from(content.height)
		));
		if self.case == "startup" {
			let idle = Duration::from_millis(self.clock.idle_ms);
			cx.spawn(async move |_, cx| {
				let t0 = Instant::now();
				cx.background_executor().timer(idle).await;
				emit(&format!(
					r#"{{"ev":"done","frames":0,"wall_ms":{},"intervals_ms":[]}}"#,
					ms(t0.elapsed())
				));
			})
			.detach();
		} else {
			cx.on_next_frame(window, Self::tick);
		}
	}

	/// The frame callback: applies frames 0…N-1, one per call, and reports
	/// `done` in the call after.
	fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let now = Instant::now();
		let clock = &mut self.clock;
		if clock.k == 0 {
			clock.t0 = now;
			emit(r#"{"ev":"start"}"#);
		} else {
			clock.intervals.push(now - clock.prev);
		}
		clock.prev = now;
		if clock.k == clock.frames {
			let intervals: Vec<String> = clock.intervals.iter().map(|&d| ms(d)).collect();
			let fin = match &self.page {
				Page::Grid { state, .. } => {
					format!(r#","final":"{}""#, data::fnv1a(state.cents.iter().map(|&c| data::cents(c))))
				},
				_ => String::new(),
			};
			emit(&format!(
				r#"{{"ev":"done","frames":{},"wall_ms":{},"intervals_ms":[{}]{fin}}}"#,
				clock.frames,
				ms(now - clock.t0),
				intervals.join(",")
			));
			return;
		}
		let k = clock.k;
		clock.k += 1;
		cx.on_next_frame(window, Self::tick);
		self.apply(k);
		cx.notify();
	}
}

/// One paragraph as a single text with highlight ranges for its bold, italic
/// and code runs.
fn paragraph(runs: Vec<data::Run>, texts: &mut Vec<SharedString>) -> Paragraph {
	let mut text = String::new();
	let mut highlights = Vec::new();
	for run in runs {
		let start = text.len();
		text.push_str(&run.text);
		let style = match run.style {
			data::Style::Plain => None,
			// `.bold`
			data::Style::Bold => {
				Some(HighlightStyle { font_weight: Some(FontWeight(700.)), ..Default::default() })
			},
			// `.italic`
			data::Style::Italic => {
				Some(HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() })
			},
			// `.code`
			data::Style::Code => Some(HighlightStyle {
				background_color: Some(hex(0x1f232a)),
				color: Some(hex(0xf0b47a)),
				..Default::default()
			}),
		};
		if let Some(style) = style {
			highlights.push((start..text.len(), style));
		}
		texts.push(run.text.into());
	}
	Paragraph { text: text.into(), highlights }
}

fn pose(card: &mut Card, i: u32, k: u32) {
	let p = data::anim_pose(i, k);
	card.x = p.x as f32;
	card.y = p.y as f32;
	card.opacity = p.opacity as f32;
}

// ── markup ───────────────────────────────────────────────────────────────────

fn startup(sections: &[(SharedString, Vec<Setting>)]) -> Div {
	let titlebar = div()
		.h(px(40.))
		.flex_none()
		.flex()
		.items_center()
		.px(px(16.))
		.border_b_1()
		.border_color(hex(LINE))
		.font_weight(FontWeight(600.))
		.child("Settings");
	let sidebar = div()
		.w(px(220.))
		.flex_none()
		.flex()
		.flex_col()
		.gap(px(2.))
		.p(px(8.))
		.border_r_1()
		.border_color(hex(LINE))
		.children(data::NAV.iter().enumerate().map(|(i, &label)| {
			div()
				.h(px(32.))
				.flex_none()
				.flex()
				.items_center()
				.px(px(12.))
				.rounded(px(8.))
				.text_color(hex(0xb4bac3))
				.when(i == 0, |d| d.bg(hex(0x1f232a)).text_color(hex(TEXT)))
				.child(label)
		}));
	let mut content = div()
		.flex_1()
		.min_w(px(0.))
		.flex()
		.flex_col()
		.gap(px(12.))
		.p(px(24.))
		.overflow_hidden();
	for (title, settings) in sections {
		content = content
			.child(
				div()
					.flex_none()
					.text_size(px(16.))
					.line_height(px(24.))
					.font_weight(FontWeight(600.))
					.child(title.clone()),
			)
			.children(settings.iter().map(|s| {
				div()
					.flex_none()
					.flex()
					.items_center()
					.justify_between()
					.gap(px(16.))
					.py(px(12.))
					.px(px(16.))
					.rounded(px(10.))
					.bg(hex(0x161a20))
					.child(
						div()
							.min_w(px(0.))
							.flex()
							.flex_col()
							.child(div().child(s.label.clone()))
							.child(small(div().text_color(hex(MUTED))).child(s.desc.clone())),
					)
					.child(
						div()
							.w(px(36.))
							.h(px(20.))
							.flex_none()
							.flex()
							.p(px(2.))
							.rounded(px(10.))
							.bg(hex(0x2d333b))
							.when(s.on, |d| d.justify_end().bg(hex(0x3b82f6)))
							.child(div().w(px(16.)).h(px(16.)).rounded(px(8.)).bg(hex(WHITE))),
					)
			}));
	}
	app_div().child(titlebar).child(
		div()
			.flex_1()
			.min_h(px(0.))
			.flex()
			.child(sidebar)
			.child(content),
	)
}

/// `.row` and its children.
fn row(r: &Row) -> Div {
	div()
		.h(px(56.))
		.flex_none()
		.flex()
		.items_center()
		.gap(px(12.))
		.px(px(16.))
		.border_b_1()
		.border_color(hex(0x1c2027))
		.child(
			small(div())
				.w(px(32.))
				.h(px(32.))
				.flex_none()
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(16.))
				.text_color(hex(WHITE))
				.font_weight(FontWeight(600.))
				.bg(r.color)
				.child(r.initials.clone()),
		)
		.child(
			div()
				.flex_1()
				.min_w(px(0.))
				.flex()
				.flex_col()
				.child(
					div()
						.truncate()
						.font_weight(FontWeight(600.))
						.child(r.title.clone()),
				)
				.child(small(div().truncate().text_color(hex(MUTED))).child(r.sub.clone())),
		)
		.when_some(r.badge.clone(), |d, badge| {
			d.child(
				small(div())
					.flex_none()
					.py(px(1.))
					.px(px(8.))
					.rounded(px(9.))
					.bg(hex(0x23304a))
					.text_color(hex(0x9ab8ff))
					.child(badge),
			)
		})
		.child(
			small(div())
				.w(px(48.))
				.flex_none()
				.text_right()
				.text_color(hex(MUTED))
				.child(r.time.clone()),
		)
}

fn text(sections: &[Section], width: f32) -> Div {
	let mut doc = div().w(px(width)).py(px(24.)).px(px(32.));
	for s in sections {
		doc = doc
			.child(
				div()
					.mt(px(16.))
					.mb(px(8.))
					.text_size(px(20.))
					.line_height(px(28.))
					.font_weight(FontWeight(600.))
					.child(s.heading.clone()),
			)
			.children(s.paragraphs.iter().map(|p| {
				div()
					.mb(px(12.))
					.child(StyledText::new(p.text.clone()).with_highlights(p.highlights.iter().cloned()))
			}));
	}
	// `.doc-scroll` and `.doc` are display: block, like their CSS (margins
	// collapse).
	app_div().child(div().flex_1().min_h(px(0.)).overflow_hidden().child(doc))
}

fn grid(cells: &[SharedString], dirs: &[i8]) -> Div {
	let cell = || div().w(px(78.)).flex_none().px(px(8.)).text_right();
	let grid_row = || div().h(px(18.)).flex_none().flex();
	let head = grid_row()
		.text_color(hex(MUTED))
		.font_weight(FontWeight(600.))
		.children(data::GRID_HEAD.iter().map(|&h| cell().child(h)));
	let cols = data::GRID_COLS as usize;
	let rows = cells
		.chunks(cols)
		.zip(dirs.chunks(cols))
		.map(|(cells, dirs)| {
			grid_row().children(cells.iter().zip(dirs).map(|(text, &dir)| {
				cell()
					.when(dir > 0, |d| d.bg(hex(0x12261a)).text_color(hex(0x3fb950)))
					.when(dir < 0, |d| d.bg(hex(0x2a1517)).text_color(hex(0xf85149)))
					.child(text.clone())
			}))
		});
	app_div().child(
		div()
			.flex_1()
			.min_h(px(0.))
			.flex()
			.flex_col()
			.py(px(8.))
			.px(px(16.))
			.overflow_hidden()
			.text_size(px(12.))
			.line_height(px(18.))
			.font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
			.child(head)
			.children(rows),
	)
}

fn anim(cards: &[Card]) -> Div {
	let shadow = BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.35)).blur_radius(px(8.));
	app_div().child(
		div()
			.flex_1()
			.relative()
			.overflow_hidden()
			.children(cards.iter().map(|c| {
				small(div())
					.absolute()
					.left(px(c.x))
					.top(px(c.y))
					.w(px(72.))
					.h(px(44.))
					.flex()
					.items_center()
					.justify_center()
					.rounded(px(10.))
					.shadow(vec![shadow.clone()])
					.text_color(hex(WHITE))
					.font_weight(FontWeight(600.))
					.bg(c.color)
					.opacity(c.opacity)
					.child(c.label.clone())
			})),
	)
}

impl Render for Bench {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let root = match &self.page {
			Page::Startup { sections } => startup(sections),
			Page::List { rows, scroll } => app_div().child(
				div()
					.id("list")
					.flex_1()
					.min_h(px(0.))
					.overflow_y_scroll()
					.track_scroll(scroll)
					.children(rows.iter().map(row)),
			),
			Page::ListIdiomatic { rows, scroll } => app_div().child(
				uniform_list(
					"list",
					rows.len(),
					cx.processor(|this, range: Range<usize>, _, _| match &this.page {
						Page::ListIdiomatic { rows, .. } => rows[range].iter().map(row).collect(),
						_ => Vec::new(),
					}),
				)
				.flex_1()
				.min_h(px(0.))
				.track_scroll(scroll),
			),
			Page::Text { sections, width } => text(sections, *width),
			Page::Grid { state, cells, .. } => grid(cells, &state.dirs),
			Page::Anim { cards } => anim(cards),
		};
		if !self.rendered {
			self.rendered = true;
			emit(&format!(
				r#"{{"ev":"ready","case":"{}","checksum":"{}","nodes":{}}}"#,
				self.case, self.checksum, self.nodes
			));
			// The window's first draw happens inside `open_window` and is
			// presented by the first frame request, which runs next-frame
			// callbacks first, then presents. A task spawned from that callback
			// runs once the request (and so the present) has returned.
			cx.on_next_frame(window, |_, window, cx| {
				cx.spawn_in(window, async move |this, cx| {
					let _ = this.update_in(cx, |this, window, cx| this.presented(window, cx));
				})
				.detach();
			});
		}
		root
	}
}

// ── fonts and window ─────────────────────────────────────────────────────────

/// Geist as the spec names it, plus static instances of its 600 and 700 weights
/// (see README).
fn fonts() -> Vec<Cow<'static, [u8]>> {
	vec![
		Cow::Borrowed(include_bytes!("../../../../lib/theme-rbc/fonts/GeistVariable.ttf")),
		Cow::Borrowed(include_bytes!("../../../../lib/theme-rbc/fonts/GeistItalicVariable.ttf")),
		Cow::Borrowed(include_bytes!("../fonts/Geist-SemiBold.ttf")),
		Cow::Borrowed(include_bytes!("../fonts/Geist-Bold.ttf")),
	]
}

fn main() -> ExitCode {
	let opts = match parse_args() {
		Ok(opts) => opts,
		Err(code) => return code,
	};
	// SAFETY: no other thread exists yet; GPUI's X11 client reads this while it
	// initializes.
	#[cfg(target_os = "linux")]
	unsafe {
		std::env::set_var("GPUI_X11_SCALE_FACTOR", "1");
	};
	// SAFETY: no other thread exists yet. The patched GPUI crates read this
	// when they first pace or present a frame (README "Unthrottled frames").
	if opts.unthrottled {
		unsafe { std::env::set_var("GPUI_UNTHROTTLED", "1") };
	}
	gpui_platform::application().run(move |cx: &mut App| {
		cx.text_system().add_fonts(fonts()).expect("register Geist");
		// A process launched from a terminal is not the active app on macOS:
		// bring it (and so its window) to the front, so it is never occluded.
		#[cfg(target_os = "macos")]
		cx.activate(true);
		let (w, h) = data::WINDOW;
		let options = WindowOptions {
			window_bounds: Some(WindowBounds::Windowed(Bounds {
				origin: point(px(0.), px(0.)),
				size:   size(px(w as f32), px(h as f32)),
			})),
			titlebar: Some(TitlebarOptions {
				title: Some(format!("ui-bench gpui {}", opts.case).into()),
				..Default::default()
			}),
			is_resizable: false,
			window_decorations: Some(WindowDecorations::Server),
			// Xvfb runs no window manager, so the window never receives focus and
			// GPUI would otherwise cap it at its inactive-window rate (30 fps). On
			// macOS the app activates itself; this only rules the cap out.
			inactive_frame_interval: None,
			..Default::default()
		};
		let window = cx.open_window(options, move |_, cx| cx.new(move |_| Bench::new(&opts)));
		cx.foreground_executor()
			.spawn(async move {
				if let Err(err) = window.await {
					eprintln!("ui-bench-gpui: cannot open the window: {err:#}");
					std::process::exit(1);
				}
			})
			.detach();
	});
	ExitCode::SUCCESS
}
