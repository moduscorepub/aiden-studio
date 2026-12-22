//! ui-bench's Rune implementation: the six cases of `../SPEC.md`, styled by
//! mirroring `../shared/bench.css` rule for rule in Rune builder calls.

#[allow(dead_code)]
#[path = "../../shared/data.rs"]
mod data;

use std::{
	cell::Cell,
	io::Write as _,
	process::ExitCode,
	rc::Rc,
	time::{Duration, Instant},
};

use rune::{
	Align, App, AppSpec, Color, CpuFirst, Cx, El, Env, FrameOutcome, GrowthSpec, Live, LiveText,
	PresentedOutcome, ScrollSpec, Span, TextStyle, Tx, WindowOptions, col, el, rich, row, text,
};

// ── command line ─────────────────────────────────────────────────────────────

/// Parsed command line (SPEC "Command line").
struct Opts {
	case:        &'static str,
	frames:      u32,
	idle_ms:     u64,
	unthrottled: bool,
	shot:        Option<String>,
}

fn usage(msg: &str) -> ExitCode {
	eprintln!("ui-bench-rune: {msg}");
	eprintln!(
		"usage: ui-bench-rune --case <startup|list|list-idiomatic|text|grid|anim> [--frames N] \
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
	let mut shot = None;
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
			"--shot" => shot = Some(value("--shot")?),
			other => return Err(usage(&format!("unknown argument {other:?}"))),
		}
	}
	let case = case.ok_or_else(|| usage("--case is required"))?;
	let frames = frames.unwrap_or_else(|| data::frames(case).expect("known case"));
	Ok(Opts { case, frames, idle_ms, unthrottled, shot })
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

const BG: u32 = 0x0f1115;
const TEXT: u32 = 0xe6e8eb;
const MUTED: u32 = 0x8b929c;
const LINE: u32 = 0x262a31;
const WHITE: u32 = 0xffffff;

fn hex(v: u32) -> Color {
	Color::srgb(v)
}

fn palette(i: usize) -> Color {
	hex(u32::from_str_radix(&data::PALETTE[i % 8][1..], 16).expect("palette hex"))
}

/// `.app`'s `font-size: 14px; line-height: 20px`, at a weight.
const fn body(weight: f32) -> TextStyle {
	TextStyle::new(14., weight).lh(20.)
}

/// `font-size: 12px; line-height: 16px`, shared by many small-text rules.
const fn small(weight: f32) -> TextStyle {
	TextStyle::new(12., weight).lh(16.)
}

/// `.grid`'s `font-size: 12px; line-height: 18px; font-variant-numeric:
/// tabular-nums`.
const fn grid_font(weight: f32) -> TextStyle {
	TextStyle::new(12., weight).lh(18.).features("'tnum' 1")
}

/// `.app`: the 1280×800 root column.
fn app_root() -> El {
	col().size(1280., 800.).clip_soft(0.).fill(hex(BG))
}

/// `border-bottom: 1px solid c` (or another side), taking layout room as a CSS
/// border does.
fn border(e: El, sides: [f32; 4], c: u32) -> El {
	e.border_sides(sides, hex(c)).border_layout()
}

// ── state ────────────────────────────────────────────────────────────────────

struct Paragraph {
	text:  String,
	spans: Vec<Span>,
}

struct Section {
	heading:    String,
	paragraphs: Vec<Paragraph>,
}

/// One grid cell's live bindings (text, `.up`/`.down` background and colour).
struct Cell16 {
	text:  LiveText,
	fill:  Live<Color>,
	color: Live<Color>,
}

/// The case's content and its per-frame state.
enum Page {
	Startup(data::Startup),
	List(Vec<data::Row>),
	ListIdiomatic(Vec<data::Row>),
	Text { sections: Vec<Section>, width: Live<f32> },
	Grid { state: data::Grid, initial: Vec<String>, cells: Vec<Cell16>, changed: Vec<usize> },
	Anim { labels: Vec<String>, offsets: Vec<Live<[f32; 2]>>, opacities: Vec<Live<f32>> },
}

/// Where the app is in the protocol (SPEC "Protocol").
#[derive(Clone, Copy, PartialEq)]
enum Phase {
	/// Before the first frame's poll.
	Launch,
	/// Waiting for the first frame to be presented.
	Presenting,
	/// Animated cases: applying frames.
	Running,
	/// `startup`: idling until `done`.
	Idle(Instant),
	/// After `done`.
	Done,
	/// `--shot`: frame 0 applied once, nothing else.
	Shot,
}

/// Frame-loop bookkeeping (SPEC "Protocol").
struct Clock {
	frames:      u32,
	idle_ms:     u64,
	k:           u32,
	t0:          Instant,
	prev:        Instant,
	intervals:   Vec<Duration>,
	/// `--unthrottled`: the next frame is requested by the frame hook (see
	/// `main`), not by `poll`.
	unthrottled: bool,
	/// Shared with the frame hook.
	frame_hook:  Rc<FrameHook>,
	/// Polls that found the last state not yet on screen.
	held:        u32,
}

/// What `poll` and the `on_frame_encoded` hook share.
#[derive(Default)]
struct FrameHook {
	/// A case is running: `--unthrottled` wakes `poll` after every frame.
	running: Cell<bool>,
	/// The last applied state changed what the window shows and no frame has
	/// come since.
	pending: Cell<bool>,
	/// `--unthrottled`: `AppHandle::wake`, which runs `poll` at once.
	wake:    std::cell::OnceCell<Box<dyn Fn()>>,
}

/// The window's state.
struct Bench {
	case:     &'static str,
	page:     Page,
	checksum: String,
	nodes:    usize,
	phase:    Phase,
	clock:    Clock,
	/// Set by the first `view`: `ready` printed.
	ready:    Cell<bool>,
	/// The live window's scale and content size as the last commit laid it out.
	window:   Cell<(f32, f32, f32)>,
}

impl Bench {
	fn new(opts: &Opts) -> Self {
		let mut texts: Vec<String> = Vec::new();
		let (page, nodes) = match opts.case {
			"startup" => {
				let d = data::startup();
				texts.push(d.title.to_owned());
				texts.extend(d.nav.iter().map(|&s| s.to_owned()));
				for s in &d.sections {
					texts.push(s.title.to_owned());
					for x in &s.settings {
						texts.extend([x.label.clone(), x.desc.clone()]);
					}
				}
				// app, titlebar + its text, body, sidebar, per nav a row and its
				// text, content, per section a title and per setting: setting,
				// setting-text, label, desc, toggle, knob.
				let nodes = 5
					+ 2 * d.nav.len()
					+ 1
					+ d.sections
						.iter()
						.map(|s| 1 + 6 * s.settings.len())
						.sum::<usize>();
				(Page::Startup(d), nodes)
			},
			"list" | "list-idiomatic" => {
				let rows = data::list();
				for r in &rows {
					texts.extend([r.initials.clone(), r.title.clone(), r.sub.clone()]);
					texts.extend(r.badge.map(str::to_owned));
					texts.push(r.time.clone());
				}
				if opts.case == "list" {
					// app, list, per row: row, avatar + its text, row-main, title,
					// sub, time (+ badge and its text).
					let nodes = 2
						+ rows
							.iter()
							.map(|r| 7 + 2 * usize::from(r.badge.is_some()))
							.sum::<usize>();
					(Page::List(rows), nodes)
				} else {
					// app, the scroll viewport and the virtual rows column; rows are
					// built on demand, mounted ones only.
					(Page::ListIdiomatic(rows), 3)
				}
			},
			"text" => {
				let sections: Vec<Section> = data::text()
					.into_iter()
					.map(|s| {
						texts.push(s.heading.clone());
						let paragraphs = s
							.paragraphs
							.into_iter()
							.map(|runs| paragraph(runs, &mut texts))
							.collect();
						Section { heading: s.heading, paragraphs }
					})
					.collect();
				// app, doc-scroll, doc, per section a heading and its paragraphs.
				let nodes = 3
					+ sections
						.iter()
						.map(|s| 1 + s.paragraphs.len())
						.sum::<usize>();
				let width = Live::new(data::text_width(0) as f32);
				(Page::Text { sections, width }, nodes)
			},
			"grid" => {
				let state = data::grid();
				texts.extend(data::GRID_HEAD.iter().map(|&s| s.to_owned()));
				let initial: Vec<String> = state.cents.iter().map(|&c| data::cents(c)).collect();
				texts.extend(initial.iter().cloned());
				let cells = initial
					.iter()
					.map(|t| Cell16 {
						text:  LiveText::new(t.as_str()),
						fill:  Live::new(Color::TRANSPARENT),
						color: Live::new(hex(TEXT)),
					})
					.collect();
				let rows = (data::GRID_ROWS + 1) as usize;
				// app, grid, rows, cells.
				let nodes = 2 + rows + rows * data::GRID_COLS as usize;
				(Page::Grid { state, initial, cells, changed: Vec::new() }, nodes)
			},
			"anim" => {
				let labels: Vec<String> = (0..data::CARDS).map(data::card_label).collect();
				texts.extend(labels.iter().cloned());
				let poses: Vec<data::Pose> = (0..data::CARDS).map(|i| data::anim_pose(i, 0)).collect();
				let offsets = poses
					.iter()
					.map(|p| Live::new([p.x as f32, p.y as f32]))
					.collect();
				let opacities = poses.iter().map(|p| Live::new(p.opacity as f32)).collect();
				// app, stage, per card the card and its label.
				let nodes = 2 + 2 * labels.len();
				(Page::Anim { labels, offsets, opacities }, nodes)
			},
			_ => unreachable!("validated case"),
		};
		let now = Instant::now();
		Self {
			case: opts.case,
			page,
			// Over the strings the view shows, in document order, as the harness's
			// `checksum(case)` does over data.js.
			checksum: data::fnv1a(&texts),
			nodes,
			phase: if opts.shot.is_some() {
				Phase::Shot
			} else {
				Phase::Launch
			},
			clock: Clock {
				frames:      opts.frames,
				idle_ms:     opts.idle_ms,
				k:           0,
				t0:          now,
				prev:        now,
				intervals:   Vec::with_capacity(opts.frames as usize),
				unthrottled: opts.unthrottled,
				frame_hook:  Rc::default(),
				held:        0,
			},
			ready: Cell::new(false),
			window: Cell::new((0., 0., 0.)),
		}
	}

	/// Applies frame `k`'s state (SPEC "Rules for equivalence" 2) and says
	/// whether it changed what the window shows. Every case changes only what
	/// Rune can update without running `view` again: a scroll offset or `Live`
	/// bindings.
	fn apply(&mut self, k: u32, tx: &mut Tx) -> bool {
		tx.live_only();
		match &mut self.page {
			Page::Startup(_) => false,
			Page::List(_) | Page::ListIdiomatic(_) => {
				tx.scroll_to_y("list", data::list_scroll(k) as f32);
				true
			},
			Page::Text { width, .. } => {
				// Near the turns `textWidth` repeats a width: nothing to draw then.
				let w = data::text_width(k) as f32;
				let changed = width.get() != w;
				width.set(w);
				changed
			},
			Page::Grid { state, cells, changed, .. } => {
				state.step(k, changed);
				for &i in changed.iter() {
					let cell = &cells[i];
					cell.text.set(data::cents(state.cents[i]));
					let (fill, color) = dir_colors(state.dirs[i]);
					cell.fill.set(fill);
					cell.color.set(color);
				}
				true
			},
			Page::Anim { offsets, opacities, .. } => {
				for (i, (offset, opacity)) in offsets.iter().zip(opacities.iter()).enumerate() {
					let p = data::anim_pose(i as u32, k);
					offset.set([p.x as f32, p.y as f32]);
					opacity.set(p.opacity as f32);
				}
				true
			},
		}
	}

	/// The frame callback: applies frames 0…N-1, one per frame, and reports
	/// `done` in the frame after.
	fn tick(&mut self, tx: &mut Tx) {
		let clock = &mut self.clock;
		let hook = Rc::clone(&clock.frame_hook);
		if hook.pending.get() {
			// `poll` ran again before a frame showed the last state (an
			// `AppHandle` wake polls outside a frame, then the frame it asks
			// for polls too): keep it until a frame shows it, so none is
			// skipped.
			clock.held += 1;
			if !clock.unthrottled {
				tx.wake_after(Duration::ZERO);
			}
			return;
		}
		let now = Instant::now();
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
			hook.running.set(false);
			eprintln!(
				"ui-bench-rune: {} states applied, each shown by a frame before the next; {} polls \
				 held a state not yet shown",
				clock.frames, clock.held
			);
			self.phase = Phase::Done;
			return;
		}
		let k = clock.k;
		clock.k += 1;
		let unthrottled = clock.unthrottled;
		let changed = self.apply(k, tx);
		hook.pending.set(changed);
		if !unthrottled {
			// The next frame, at the display's refresh.
			tx.wake_after(Duration::ZERO);
		} else if !changed {
			// No frame will come to wake `poll` again: wake it now.
			hook.wake.get().expect("set in main")();
		}
	}
}

/// `.cell`, `.cell.up`, `.cell.down`: background and text colour.
fn dir_colors(dir: i8) -> (Color, Color) {
	match dir {
		1 => (hex(0x12261a), hex(0x3fb950)),
		-1 => (hex(0x2a1517), hex(0xf85149)),
		_ => (Color::TRANSPARENT, hex(TEXT)),
	}
}

/// One paragraph as a single rich text with spans for its bold, italic and
/// code runs.
fn paragraph(runs: Vec<data::Run>, texts: &mut Vec<String>) -> Paragraph {
	let mut text = String::new();
	let mut spans = Vec::new();
	for run in runs {
		let start = text.len();
		text.push_str(&run.text);
		let span = Span::new(start, text.len());
		let span = match run.style {
			data::Style::Plain => None,
			// `.bold`
			data::Style::Bold => Some(Span { weight: Some(700.), ..span }),
			// `.italic`
			data::Style::Italic => Some(span.italic()),
			// `.code`
			data::Style::Code => {
				Some(Span { color: Some(hex(0xf0b47a)), bg: Some(hex(0x1f232a)), bg_pad: 0., ..span })
			},
		};
		spans.extend(span);
		texts.push(run.text);
	}
	Paragraph { text, spans }
}

// ── frame loop ───────────────────────────────────────────────────────────────

/// Runs at the start of every frame, before the frame's commit, layout and
/// paint: Rune's per-frame hook.
fn poll(s: &mut Bench, _clock: f64, tx: &mut Tx) -> bool {
	match s.phase {
		Phase::Launch => {
			// The first frame: report once it has been presented.
			s.phase = Phase::Presenting;
			tx.after_presented(presented);
		},
		Phase::Running => s.tick(tx),
		Phase::Idle(until) => {
			let now = Instant::now();
			if now >= until {
				emit(&format!(
					r#"{{"ev":"done","frames":0,"wall_ms":{},"intervals_ms":[]}}"#,
					ms(Duration::from_millis(s.clock.idle_ms) + (now - until))
				));
				s.phase = Phase::Done;
			} else {
				tx.wake_after(until - now);
			}
		},
		Phase::Shot => {
			// Frame 0's state, once.
			s.phase = Phase::Done;
			s.apply(0, tx);
		},
		Phase::Presenting | Phase::Done => {},
	}
	false
}

/// After the first frame was presented (X11: the event-loop turn after
/// `queue.present`).
fn presented(s: &mut Bench, outcome: PresentedOutcome, tx: &mut Tx) {
	if matches!(outcome, PresentedOutcome::Discarded) {
		tx.after_presented(presented);
		tx.wake_after(Duration::ZERO);
		return;
	}
	let (scale, w, h) = s.window.get();
	emit(&format!(r#"{{"ev":"first_frame","scale":{scale},"width":{w},"height":{h}}}"#));
	if s.case == "startup" {
		let idle = Duration::from_millis(s.clock.idle_ms);
		s.phase = Phase::Idle(Instant::now() + idle);
		tx.wake_after(idle);
	} else {
		s.phase = Phase::Running;
		s.clock.frame_hook.running.set(true);
		tx.wake_after(Duration::ZERO);
	}
}

// ── markup ───────────────────────────────────────────────────────────────────

fn startup(d: &data::Startup) -> El {
	let titlebar = border(row(), [0., 0., 1., 0.], LINE)
		.h(40.)
		.items_center()
		.px(16.)
		.child(text(d.title).font(body(600.)).color(hex(TEXT)));
	let sidebar = border(col(), [0., 1., 0., 0.], LINE)
		.w(220.)
		.gap(2.)
		.padding(8.)
		.children(d.nav.iter().enumerate().map(|(i, &label)| {
			let active = i == 0;
			let nav = row().h(32.).items_center().px(12.).radius(8.).child(
				text(label)
					.font(body(400.))
					.color(hex(if active { TEXT } else { 0xb4bac3 })),
			);
			if active { nav.fill(hex(0x1f232a)) } else { nav }
		}));
	let mut content = col().grow(1.).min_w(0.).gap(12.).padding(24.).clip_soft(0.);
	for s in &d.sections {
		content = content
			.child(
				text(s.title)
					.font(TextStyle::new(16., 600.).lh(24.))
					.color(hex(TEXT)),
			)
			.children(s.settings.iter().map(|x| {
				let toggle = row()
					.size(36., 20.)
					.padding(2.)
					.radius(10.)
					.fill(hex(if x.on { 0x3b82f6 } else { 0x2d333b }))
					.child(el().size(16., 16.).radius(8.).fill(hex(WHITE)));
				row()
					.items_center()
					.justify_between()
					.gap(16.)
					.py(12.)
					.px(16.)
					.radius(10.)
					.fill(hex(0x161a20))
					.child(
						col()
							.shrink()
							.min_w(0.)
							.child(text(x.label.as_str()).font(body(400.)).color(hex(TEXT)))
							.child(text(x.desc.as_str()).font(small(400.)).color(hex(MUTED))),
					)
					.child(if x.on { toggle.justify_end() } else { toggle })
			}));
	}
	app_root()
		.child(titlebar)
		.child(row().grow(1.).min_h(0.).child(sidebar).child(content))
}

/// `.row` and its children.
fn list_row(r: &data::Row) -> El {
	let mut e = border(row(), [0., 0., 1., 0.], 0x1c2027)
		.h(56.)
		.items_center()
		.gap(12.)
		.px(16.)
		.child(
			row()
				.size(32., 32.)
				.items_center()
				.justify_center()
				.radius(16.)
				.fill(palette(r.color))
				.child(
					text(r.initials.as_str())
						.font(small(600.))
						.color(hex(WHITE)),
				),
		)
		.child(
			col()
				.grow(1.)
				.min_w(0.)
				.child(
					text(r.title.as_str())
						.font(body(600.))
						.color(hex(TEXT))
						.truncate(),
				)
				.child(
					text(r.sub.as_str())
						.font(small(400.))
						.color(hex(MUTED))
						.truncate(),
				),
		);
	if let Some(badge) = r.badge {
		e = e.child(
			row()
				.py(1.)
				.px(8.)
				.radius(9.)
				.fill(hex(0x23304a))
				.child(text(badge).font(small(400.)).color(hex(0x9ab8ff))),
		);
	}
	e.child(
		text(r.time.as_str())
			.w(48.)
			.align(Align::End)
			.font(small(400.))
			.color(hex(MUTED)),
	)
}

/// `.list`: the vertical scroll viewport every frame scrolls.
fn list_viewport() -> El {
	col()
		.key("list")
		.grow(1.)
		.min_h(0.)
		.scroll(ScrollSpec { stick_bottom: false })
}

/// Row `i`'s key (`list-idiomatic`), written without allocating.
fn row_key(i: usize, emit: &mut dyn FnMut(&str)) {
	let mut buf = [0u8; 20];
	let mut at = buf.len();
	let mut n = i;
	loop {
		at -= 1;
		buf[at] = b'0' + (n % 10) as u8;
		n /= 10;
		if n == 0 {
			break;
		}
	}
	emit(std::str::from_utf8(&buf[at..]).expect("ascii digits"));
}

fn list_idiomatic(rows: usize) -> El {
	app_root().child(
		list_viewport().child(
			col()
				.key("rows")
				.growth(GrowthSpec::default())
				.virtual_rows_key_with(
					rows,
					data::ROW_HEIGHT as f32,
					|_: &Bench, i, emit| row_key(i, emit),
					|s: &Bench, i| match &s.page {
						Page::ListIdiomatic(rows) => list_row(&rows[i]),
						_ => el(),
					},
				)
				// Rows never change, so their keys never do either.
				.virtual_rows_version(0u8),
		),
	)
}

fn doc(sections: &[Section], width: &Live<f32>) -> El {
	let mut doc = col()
		.w(data::text_width(0) as f32)
		.live_width(width)
		.py(24.)
		.px(32.);
	for (i, s) in sections.iter().enumerate() {
		// `.doc-h { margin: 16px 0 8px }` after a `.doc-p { margin-bottom: 12px
		// }`: CSS collapses the two to 16 px; a flex column adds margins, so
		// later headings take the 4 px that remain.
		doc = doc
			.child(
				text(s.heading.as_str())
					.wrap()
					.font(TextStyle::new(20., 600.).lh(28.))
					.color(hex(TEXT))
					.mt(if i == 0 { 16. } else { 4. })
					.mb(8.),
			)
			.children(s.paragraphs.iter().map(|p| {
				rich(p.text.as_str(), p.spans.clone())
					.font(body(400.))
					.color(hex(TEXT))
					.mb(12.)
			}));
	}
	app_root().child(col().grow(1.).min_h(0.).clip_soft(0.).child(doc))
}

fn grid(initial: &[String], cells: &[Cell16]) -> El {
	let cell = |t: &str| text(t).w(78.).px(8.).align(Align::End);
	let grid_row = || row().h(18.);
	let head = grid_row().children(
		data::GRID_HEAD
			.iter()
			.map(|&h| cell(h).font(grid_font(600.)).color(hex(MUTED))),
	);
	let cols = data::GRID_COLS as usize;
	let rows = initial
		.chunks(cols)
		.zip(cells.chunks(cols))
		.map(|(texts, cells)| {
			grid_row().children(texts.iter().zip(cells).map(|(t, c)| {
				cell(t)
					.font(grid_font(400.))
					.live_text(&c.text)
					.live_fill(&c.fill)
					.live_text_color(&c.color)
			}))
		});
	app_root().child(
		col()
			.grow(1.)
			.min_h(0.)
			.py(8.)
			.px(16.)
			.clip_soft(0.)
			.child(head)
			.children(rows),
	)
}

fn anim(labels: &[String], offsets: &[Live<[f32; 2]>], opacities: &[Live<f32>]) -> El {
	let shadow = Color::srgba(0x00000059);
	app_root().child(
		el().grow(1.).clip_soft(0.).children(
			labels
				.iter()
				.zip(offsets.iter().zip(opacities))
				.enumerate()
				.map(|(i, (label, (offset, opacity)))| {
					row()
						.absolute(0., 0.)
						.size(data::CARD_W as f32, data::CARD_H as f32)
						.items_center()
						.justify_center()
						.radius(10.)
						.shadow(2., 8., shadow)
						.fill(palette(i))
						.live_offset(offset)
						.live_opacity(opacity)
						.child(text(label.as_str()).font(small(600.)).color(hex(WHITE)))
				}),
		),
	)
}

fn view(s: &Bench, cx: &mut Cx<Bench>) -> El {
	let (w, h) = cx.window_size();
	s.window.set((cx.env().scale, w, h));
	let root = match &s.page {
		Page::Startup(d) => startup(d),
		Page::List(rows) => app_root().child(list_viewport().children(rows.iter().map(list_row))),
		Page::ListIdiomatic(rows) => list_idiomatic(rows.len()),
		Page::Text { sections, width } => doc(sections, width),
		Page::Grid { initial, cells, .. } => grid(initial, cells),
		Page::Anim { labels, offsets, opacities } => anim(labels, offsets, opacities),
	};
	if !s.ready.replace(true) {
		emit(&format!(
			r#"{{"ev":"ready","case":"{}","checksum":"{}","nodes":{}}}"#,
			s.case, s.checksum, s.nodes
		));
	}
	root
}

// ── fonts and window ─────────────────────────────────────────────────────────

/// Geist as the spec names it.
static FONTS: [&[u8]; 2] = [
	include_bytes!("../../../../lib/theme-rbc/fonts/GeistVariable.ttf"),
	include_bytes!("../../../../lib/theme-rbc/fonts/GeistItalicVariable.ttf"),
];

fn main() -> ExitCode {
	let opts = match parse_args() {
		Ok(opts) => opts,
		Err(code) => return code,
	};
	// SAFETY: no other thread exists yet; Rune's X11 backend reads this when it
	// opens the display.
	#[cfg(target_os = "linux")]
	unsafe {
		std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
	};
	// SAFETY: no other thread exists yet. The patched Rune of `unthrottle.sh`
	// reads this when it configures the surface and before it makes a display
	// link (README "Unthrottled frames").
	#[cfg(target_os = "macos")]
	if opts.unthrottled {
		unsafe { std::env::set_var("RUNE_UNTHROTTLED", "1") };
	}
	let spec = AppSpec {
		fonts: &FONTS,
		families: ("Geist", "ui-monospace"),
		poll: Some(poll),
		..AppSpec::without_init(format!("ui-bench rune {}", opts.case), (1280., 800.), view)
	};
	let state = Bench::new(&opts);
	if let Some(path) = &opts.shot {
		return shot(App::new(spec).with_state(state), path);
	}
	let mut window = WindowOptions::default();
	window.position = Some((0, 0));
	window.resizable = false;
	let hook = Rc::clone(&state.clock.frame_hook);
	let unthrottled = opts.unthrottled;
	let app = App::new(spec)
		.with_state(state)
		.window_options(window)
		// Every frame on the GPU, the first one included (README "How it runs").
		.cpu_first(CpuFirst::Off)
		// Rune's own flags stay off: the harness passes only the SPEC's.
		.args(Vec::new())
		.vsync(!opts.unthrottled);
	// After each frame was encoded, submitted and presented. `--unthrottled`
	// asks for the next frame right there: `AppHandle::wake` runs `poll` at
	// once, where `Tx::wake_after(ZERO)` would wait for the next refresh
	// (README "Unthrottled frames").
	if unthrottled {
		let handle = app.handle();
		let _ = hook.wake.set(Box::new(move || handle.wake()));
	}
	app.on_frame_encoded(move |frame| {
		// `Unchanged`: a frame whose pixels were already on screen.
		if matches!(frame.outcome(), FrameOutcome::Drawn | FrameOutcome::Unchanged) {
			hook.pending.set(false);
		}
		if unthrottled && hook.running.get() {
			hook.wake.get().expect("set above")();
		}
	})
	.run();
	ExitCode::SUCCESS
}

/// `--shot`: frame 0 rendered offscreen by Rune's renderer at 1280×800,
/// scale 1, written as a PNG.
fn shot(app: App<Bench>, path: &str) -> ExitCode {
	use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
	let (w, h) = data::WINDOW;
	let mut rt = app.headless_runtime((w as f32, h as f32), Env::new(true, 1.));
	// The first frame applies frame 0's state; the second draws what it asked
	// for (a scroll offset, live values).
	rt.frame(0.);
	rt.frame(0.);
	let Gpu { adapter, device, queue, .. } = Gpu::headless();
	eprintln!("ui-bench-rune: --shot on {:?}", adapter.get_info());
	let mut renderer = Renderer::new(&device, OFFSCREEN_FORMAT);
	let target = Offscreen::new(&device, w, h);
	renderer.render_runtime_to_offscreen(&device, &queue, &target, &mut rt);
	let px = target.read(&device);
	if let Err(err) = write_png(std::path::Path::new(path), w, h, &px) {
		eprintln!("ui-bench-rune: cannot write {path}: {err}");
		return ExitCode::from(1);
	}
	ExitCode::SUCCESS
}
