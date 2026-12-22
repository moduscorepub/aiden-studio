//! Frame pipeline benchmark: times aiden-ui's per-frame work (restyle,
//! layout, paint and the scene build) on synthetic documents built through
//! the public API only, so the same binary measures the toolkit before and
//! after a refactor.
//!
//! ```text
//! cargo run --release -p aiden-ui --example pipeline_bench
//! cargo run --release -p aiden-ui --example pipeline_bench -- --filter layout --iters 200 --warmup 20
//! ```
//!
//! Scenarios (each builds its document, runs a first update untimed, then
//! `--warmup` untimed and `--iters` timed frames):
//!
//! - `restyle`: about 10k nodes of nested lists under a ~50-rule sheet of
//!   descendant, child and attribute selectors; a frame toggles a class on the
//!   root.
//! - `restyle_leaf`: the `restyle` tree; a frame toggles a class on one leaf
//!   (the incremental restyle path).
//! - `layout`: a 5k-row flex column of short text rows; a frame changes the
//!   viewport width.
//! - `text`: 2k paragraphs of mixed Latin, CJK and emoji; a frame changes the
//!   container width.
//! - `text_page`: ui-bench's `text` page (`bench/perf/SPEC.md`, its data, sheet
//!   and fonts); a frame sets the `.doc` width of the bench's frame `k`.
//!   `text_page_scene` adds the scene build.
//! - `paint`: 200 custom-painted rows (rects and a glyph run each) in a scroll
//!   container; a frame toggles a class on the container that changes only the
//!   rows' background color, then builds the scene, so every row restyles and
//!   those in view paint again (rows are [`aiden_ui::Painted`] content,
//!   culled outside the scroller).
//! - `scene`: the `paint` document; a frame marks every row for repaint
//!   ([`Document::mark_paint`]) and builds the scene (painters run, no
//!   restyle).
//! - `scene_scroll`: the `paint` document; a frame scrolls one step and builds
//!   the scene (the retained-recording fast path: painters do not run).
//!
//! The three painting scenarios need a headless GPU for the scene build and
//! print a skip line without one; `paint` and `scene` fail when the painters
//! did not run on the last timed frame.
//!
//! Every frame runs [`Document::update`]. Flags: `--filter NAME` runs the
//! scenarios whose name contains `NAME`, `--iters N` and `--warmup N` set the
//! frame counts. Output is one JSON object per scenario per line:
//! `{"name","iters","median_ms","p90_ms","min_ms"}`.

use std::{cell::Cell, fmt::Write as _, hint::black_box, rc::Rc, time::Instant};

use aiden_ui::{Document, NodeId, PaintCx, Painted, Tag, color::Rgba, css::Property, gfx};

/// Timed frames per scenario unless `--iters` says otherwise.
const ITERS: usize = 50;
/// Untimed frames before timing unless `--warmup` says otherwise.
const WARMUP: usize = 5;
/// Document time a frame advances, ms (120 Hz).
const FRAME_MS: f64 = 1000.0 / 120.0;
/// Viewport and container widths the width-driven scenarios cycle through.
const WIDTHS: [f32; 4] = [1200.0, 980.0, 760.0, 1090.0];

/// Command-line options.
struct Args {
	/// Only scenarios whose name contains this run.
	filter: Option<String>,
	/// Timed frames per scenario.
	iters:  usize,
	/// Untimed frames before timing.
	warmup: usize,
}

impl Args {
	/// Parses the process arguments, exiting with a usage line on a bad one.
	fn parse() -> Self {
		let mut args = Self { filter: None, iters: ITERS, warmup: WARMUP };
		let mut it = std::env::args().skip(1);
		while let Some(arg) = it.next() {
			match arg.as_str() {
				"--filter" => {
					let name = it.next().unwrap_or_else(|| usage("--filter needs a name"));
					args.filter = Some(name);
				},
				"--iters" => args.iters = count(it.next(), "--iters").max(1),
				"--warmup" => args.warmup = count(it.next(), "--warmup"),
				other => usage(&format!("unknown argument `{other}`")),
			}
		}
		args
	}

	/// Whether the scenario `name` runs.
	fn wants(&self, name: &str) -> bool {
		self.filter.as_deref().is_none_or(|f| name.contains(f))
	}
}

/// The number following a count flag.
fn count(value: Option<String>, flag: &str) -> usize {
	value
		.and_then(|v| v.parse().ok())
		.unwrap_or_else(|| usage(&format!("{flag} needs a number")))
}

/// Prints `problem` and the usage line, then exits.
fn usage(problem: &str) -> ! {
	eprintln!("pipeline_bench: {problem}");
	eprintln!("usage: pipeline_bench [--filter NAME] [--iters N] [--warmup N]");
	std::process::exit(2);
}

/// Runs `frame` for the warmup and timed frames (numbered from 1, frame 0
/// being the setup's first update) and prints the scenario's JSON line.
fn measure(name: &str, args: &Args, mut frame: impl FnMut(usize)) {
	for k in 1..=args.warmup {
		frame(k);
	}
	let mut times = Vec::with_capacity(args.iters);
	for k in args.warmup + 1..=args.warmup + args.iters {
		let start = Instant::now();
		frame(k);
		times.push(start.elapsed().as_secs_f64() * 1000.0);
	}
	times.sort_by(f64::total_cmp);
	let n = times.len();
	let median = if n % 2 == 0 {
		f64::midpoint(times[n / 2 - 1], times[n / 2])
	} else {
		times[n / 2]
	};
	let p90 = times[(n * 9).div_ceil(10) - 1];
	let min = times[0];
	print!("{{\"name\":\"{name}\",\"iters\":{n},");
	println!("\"median_ms\":{median:.4},\"p90_ms\":{p90:.4},\"min_ms\":{min:.4}}}");
}

/// Document time of frame `k`, ms.
fn now(k: usize) -> f64 {
	k as f64 * FRAME_MS
}

/// A document with the repo's fonts, `css` loaded and a 1200×900 viewport at
/// scale 2.
fn document(css: &str) -> Document {
	let mut doc = Document::new();
	let fonts = aiden_checkout::crate_dir!().join("../text/tests/fixtures");
	for (family, file, weight) in [
		("Geist", "GeistVariable.ttf", (100.0, 900.0)),
		("Ioskeley Mono Term", "IoskeleyMonoTerm-Regular.ttf", (400.0, 400.0)),
		("Ioskeley Mono Term", "IoskeleyMonoTerm-Medium.ttf", (500.0, 600.0)),
	] {
		let path = fonts.join(file);
		if let Err(e) = doc.fonts.add_face(family, &path, weight, false) {
			panic!("loading {}: {e}", path.display());
		}
	}
	let errors = doc.add_sheet("bench.css", css);
	assert!(errors.is_empty(), "bench sheet: {errors:?}");
	doc.set_viewport(WIDTHS[0], 900.0, 2.0);
	doc
}

/// An element of `tag` with `class`, appended to `parent`.
fn element(doc: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let node = doc.create(tag);
	doc.add_class(node, class);
	doc.append(parent, node);
	node
}

/// Groups of nested lists in `restyle`.
const GROUPS: usize = 40;
/// Items per group list.
const ITEMS: usize = 20;
/// Leaves per item sublist.
const LEAVES: usize = 4;
/// Group tone classes (`g0`…).
const TONES: usize = 10;
/// Item kind classes (`k0`…).
const KINDS: usize = 5;

/// The `restyle` sheet: base rules plus generated descendant, child and
/// attribute selectors keyed on the root's `alt` class.
fn restyle_css() -> String {
	let mut css = String::from(
		"*{box-sizing:border-box}
body{margin:0;font:400 13px/18px Geist,sans-serif;color:#1b1c20;background:#fff}
.root{display:block;padding:8px}
.group{display:block;margin:4px 0;border:1px solid #dddde2;border-radius:6px}
.group > .list{list-style:none;margin:0;padding:0 0 0 12px}
.list > .item{display:block;padding:1px 4px}
.item .label{font-weight:500}
.item > .sub{list-style:none;margin:0;padding:0 0 0 16px}
.sub > .leaf{display:block;color:#55575f}
.root.alt .group{border-color:#3b6cff}
.root.alt .list > .item{background:#f6f7fb}
.root.alt .leaf{color:#2448c4}
.root.alt .sub > .leaf + .leaf{border-top:0 solid #eee}
.root .group:first-child .label{text-decoration:underline}
.sub > .leaf.hot{color:#c0392b}
",
	);
	for i in 0..TONES {
		let shade = 0x20 + i * 0x10;
		let _ = writeln!(css, ".root.alt .g{i} .label{{color:#{shade:02x}3060}}");
		let _ = writeln!(css, ".root.alt .g{i} > .list > .item{{background:#f{i}f{i}f{i}}}");
		let _ = writeln!(css, ".root .g{i} .sub .leaf{{opacity:.{}}}", 9 - i % 3);
	}
	for j in 0..KINDS {
		let _ = writeln!(css, ".root.alt .k{j} > .sub > .leaf{{color:#{j}0{j}0{j}0}}");
		let _ = writeln!(css, ".k{j} > .label{{outline-color:#{j}{j}{j}}}");
	}
	for (tone, color) in [("warm", "#a3401c"), ("cool", "#1c5aa3"), ("calm", "#2f8a4e")] {
		let _ = writeln!(css, ".root.alt [data-tone=\"{tone}\"] .label{{color:{color}}}");
	}
	css
}

/// The `restyle` document of ~10k list nodes, first update done. Returns it
/// with its root and a leaf in the middle of the tree.
fn list_tree() -> (Document, NodeId, NodeId) {
	let mut doc = document(&restyle_css());
	let body = doc.body();
	let root = element(&mut doc, body, Tag::Div, "root");
	let mut middle = root;
	for g in 0..GROUPS {
		let group = element(&mut doc, root, Tag::Section, "group");
		doc.add_class(group, &format!("g{}", g % TONES));
		doc.set_attr(group, "data-tone", ["warm", "cool", "calm"][g % 3]);
		let list = element(&mut doc, group, Tag::Ul, "list");
		for i in 0..ITEMS {
			let item = element(&mut doc, list, Tag::Li, "item");
			doc.add_class(item, &format!("k{}", i % KINDS));
			let label = element(&mut doc, item, Tag::Span, "label");
			doc.append_text(label, &format!("Item {g}.{i}"));
			let sub = element(&mut doc, item, Tag::Ul, "sub");
			for l in 0..LEAVES {
				let leaf = element(&mut doc, sub, Tag::Li, "leaf");
				doc.append_text(leaf, &format!("leaf {l}"));
				if (g, i, l) == (GROUPS / 2, ITEMS / 2, LEAVES / 2) {
					middle = leaf;
				}
			}
		}
	}
	doc.update(now(0));
	(doc, root, middle)
}

/// Times class toggles on the root of ~10k list nodes.
fn restyle(args: &Args) {
	let (mut doc, root, _) = list_tree();
	measure("restyle", args, |k| {
		doc.toggle_class(root, "alt", k % 2 == 1);
		black_box(doc.update(now(k)));
	});
}

/// Times class toggles on one leaf among ~10k list nodes.
fn restyle_leaf(args: &Args) {
	let (mut doc, _, leaf) = list_tree();
	measure("restyle_leaf", args, |k| {
		doc.toggle_class(leaf, "hot", k % 2 == 1);
		black_box(doc.update(now(k)));
	});
}

/// Rows in `layout`.
const LAYOUT_ROWS: usize = 5000;

/// Times relayouts of a 5k-row flex column at changing viewport widths.
fn layout(args: &Args) {
	let mut doc = document(
		"*{box-sizing:border-box}
body{margin:0;font:400 13px/18px Geist,sans-serif;color:#1b1c20}
.col{display:flex;flex-direction:column;padding:8px}
.lrow{display:flex;gap:8px;align-items:center;padding:2px 8px}
.lrow > .name{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.lrow > .meta{flex:none;width:18%;text-align:right;color:#55575f}
",
	);
	let body = doc.body();
	let col = element(&mut doc, body, Tag::Div, "col");
	for i in 0..LAYOUT_ROWS {
		let row = element(&mut doc, col, Tag::Div, "lrow");
		let name = element(&mut doc, row, Tag::Span, "name");
		doc.append_text(name, &format!("src/module_{i}/file_{}.rs", i % 37));
		let meta = element(&mut doc, row, Tag::Span, "meta");
		doc.append_text(meta, &format!("{} KB", i % 97 + 1));
	}
	doc.update(now(0));
	measure("layout", args, |k| {
		doc.set_viewport(WIDTHS[k % WIDTHS.len()], 900.0, 2.0);
		black_box(doc.update(now(k)));
	});
}

/// Custom-painted rows in `paint`, `scene` and `scene_scroll`.
const PAINT_ROWS: usize = 200;
/// Painted row height, CSS px.
const PAINT_ROW_H: f32 = 24.0;
/// Glyphs in each row's run.
const RUN_GLYPHS: usize = 32;
/// Scroll step per frame, CSS px.
const STEP: f32 = 37.0;
/// Frames in one pass down the scroller (the offsets repeat after it).
const PASS: usize = 100;

/// The painting scenarios' document and what their frames touch.
struct PaintedRows {
	/// The document, first scene built.
	doc:      Document,
	/// The 400px scroll container holding the rows.
	scroller: NodeId,
	/// The custom-painted rows.
	rows:     Vec<NodeId>,
	/// Painter runs since it was last reset.
	painted:  Rc<Cell<u64>>,
}

impl PaintedRows {
	/// A 400px scroller of rows whose painters record a row of rects and a
	/// glyph run, updated and its scene built once.
	///
	/// The glyph keys are synthetic: the scene build only records them, and
	/// rasterizing happens at render time, which no scenario does.
	fn new(gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) -> Self {
		let mut doc = document(
			"body{margin:0;font:400 13px/18px 'Ioskeley Mono \
			 Term',monospace;color:#1b1c20;background:#fff}
.scroller{height:400px;overflow:auto}
.prow{height:24px;background:#fff}
.scroller.alt .prow{background:#f4f6fb}
",
		);
		let body = doc.body();
		let scroller = element(&mut doc, body, Tag::Div, "scroller");
		let painted = Rc::new(Cell::new(0u64));
		let mut rows = Vec::with_capacity(PAINT_ROWS);
		for i in 0..PAINT_ROWS {
			let row = element(&mut doc, scroller, Tag::Div, "prow");
			doc.set_painted(row, PaintedRow {
				seed:    (i * RUN_GLYPHS) as u64,
				glyphs:  Vec::with_capacity(RUN_GLYPHS),
				painted: Rc::clone(&painted),
			});
			rows.push(row);
		}
		doc.update(now(0));
		doc.scene(gpu, renderer);
		Self { doc, scroller, rows, painted }
	}

	/// Panics unless a painter ran since [`Self::painted`] was last reset.
	fn assert_painted(&self, name: &str) {
		let runs = self.painted.get();
		assert!(
			runs > 0,
			"{name}: no painter ran on the last timed frame; the bench measures nothing"
		);
	}
}

/// A row's content: a background bar, four marks and a glyph run, built in
/// its `glyphs` buffer, counting its paints in the bench's `painted`.
struct PaintedRow {
	/// The first glyph key of its run.
	seed:    u64,
	/// The run, rebuilt each paint.
	glyphs:  Vec<gfx::GlyphInstance>,
	/// Paints of every row since the bench last reset it.
	painted: Rc<Cell<u64>>,
}

impl Painted for PaintedRow {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		self.painted.set(self.painted.get() + 1);
		let c = cx.content.raw();
		let bar = gfx::Paint::Solid(Rgba::new(0.85, 0.87, 0.92, 1.0));
		let mark = gfx::Paint::Solid(Rgba::new(0.23, 0.42, 1.0, 1.0));
		cx.scene.fill(
			gfx::Rect::new(c.x, c.y + 1.0, c.w, PAINT_ROW_H - 2.0),
			gfx::Radii::all(4.0),
			&bar,
		);
		for m in 0..4 {
			let x = c.x + 8.0 + m as f32 * 14.0;
			cx.scene
				.fill(gfx::Rect::new(x, c.y + 7.0, 10.0, 10.0), gfx::Radii::ZERO, &mark);
		}
		self.glyphs.clear();
		let baseline = c.y + 17.0;
		for g in 0..RUN_GLYPHS {
			self.glyphs.push(gfx::GlyphInstance {
				key: gfx::GlyphKey(self.seed + g as u64),
				x:   c.x + 72.0 + g as f32 * 7.5,
				y:   baseline,
			});
		}
		cx.scene
			.glyphs(&self.glyphs, &gfx::Paint::Solid(Rgba::new(0.1, 0.11, 0.13, 1.0)));
	}
}

/// Prints the skip line of GPU scenario `name`.
fn skip(name: &str) {
	println!("{{\"name\":\"{name}\",\"skipped\":\"no headless GPU\"}}");
}

/// Times a paint-only restyle of 200 custom-painted rows (a class on their
/// container changes their background color) and the scene build that
/// re-runs their painters.
fn paint(args: &Args, gpu: Option<&gfx::Gpu>) {
	let Some(gpu) = gpu else { return skip("paint") };
	let mut renderer = gfx::Renderer::new(gpu);
	let mut p = PaintedRows::new(gpu, &mut renderer);
	measure("paint", args, |k| {
		p.painted.set(0);
		p.doc.toggle_class(p.scroller, "alt", k % 2 == 1);
		black_box(p.doc.update(now(k)));
		black_box(p.doc.scene(gpu, &mut renderer));
	});
	p.assert_painted("paint");
}

/// Paragraphs in `text`.
const PARAGRAPHS: usize = 2000;
/// Mixed-script sentences the paragraphs cycle through.
const SENTENCES: [&str; 4] = [
	"The quick brown fox 跳过了懒狗 and keeps running 🦊🐶 past the naïve café.",
	"日本語のテキストと English words mixed together, with emoji 😀🎉 in between.",
	"Résumé of the meeting: 회의 요약 — action items ✅ due Friday, budget 📈 approved.",
	"Lorem ipsum dolor sit amet, 中文字符混排测试 consectetur 👩‍💻 adipiscing elit sed do.",
];

/// Times rewraps of 2k mixed-script paragraphs at changing widths.
fn text(args: &Args) {
	let mut doc = document(
		"*{box-sizing:border-box}
body{margin:0;font:400 14px/1.5 Geist,sans-serif;color:#1b1c20}
.text{padding:8px}
.text p{margin:0 0 6px}
",
	);
	let body = doc.body();
	let container = element(&mut doc, body, Tag::Div, "text");
	let widths: Vec<String> = WIDTHS.iter().map(|w| format!("width:{w}px")).collect();
	doc.set_style(container, &widths[0]);
	for i in 0..PARAGRAPHS {
		let p = element(&mut doc, container, Tag::P, "para");
		let a = SENTENCES[i % SENTENCES.len()];
		let b = SENTENCES[(i + 1) % SENTENCES.len()];
		doc.append_text(p, &format!("{i}. {a} {b}"));
	}
	doc.update(now(0));
	measure("text", args, |k| {
		doc.set_style(container, &widths[k % widths.len()]);
		black_box(doc.update(now(k)));
	});
}

/// ui-bench's shared page data (`bench/perf/shared/data.rs`).
#[allow(dead_code, reason = "the data contract serves every app; this bench reads part of it")]
#[allow(
	clippy::decimal_bitwise_operands,
	reason = "mulberry32's constants are written as in data.js, which the port mirrors"
)]
#[path = "../../../bench/perf/shared/data.rs"]
mod data;

/// The ui-bench `text` page (`bench/perf/SPEC.md`) under its own sheet
/// and fonts at 1280×800, scale 2, first update done. Returns it with the
/// `.doc` whose width the frames change.
fn text_page() -> (Document, NodeId) {
	let mut doc = Document::new();
	let fonts = aiden_checkout::crate_dir!().join("../theme-rbc/fonts");
	for (file, italic) in [("GeistVariable.ttf", false), ("GeistItalicVariable.ttf", true)] {
		let path = fonts.join(file);
		if let Err(e) = doc.fonts.add_face("Geist", &path, (100.0, 900.0), italic) {
			panic!("loading {}: {e}", path.display());
		}
	}
	let sheet = aiden_checkout::crate_dir!().join("../../bench/perf/shared/bench.css");
	let sheet = std::fs::read_to_string(&sheet)
		.unwrap_or_else(|e| panic!("reading {}: {e}", sheet.display()));
	let errors = doc.add_sheet("bench.css", &sheet);
	assert!(errors.is_empty(), "bench sheet: {errors:?}");
	doc.set_viewport(1280.0, 800.0, 2.0);
	let body = doc.body();
	let app = element(&mut doc, body, Tag::Div, "app");
	let scroll = element(&mut doc, app, Tag::Div, "doc-scroll");
	let page = element(&mut doc, scroll, Tag::Div, "doc");
	doc.style(page)
		.set(Property::Width, data::text_width(0) as f32);
	for section in data::text() {
		let heading = element(&mut doc, page, Tag::Div, "doc-h");
		doc.append_text(heading, &section.heading);
		for paragraph in &section.paragraphs {
			let p = element(&mut doc, page, Tag::Div, "doc-p");
			for run in paragraph {
				let class = match run.style {
					data::Style::Plain => {
						doc.append_text(p, &run.text);
						continue;
					},
					data::Style::Bold => "bold",
					data::Style::Italic => "italic",
					data::Style::Code => "code",
				};
				let span = element(&mut doc, p, Tag::Span, class);
				doc.append_text(span, &run.text);
			}
		}
	}
	doc.update(now(0));
	(doc, page)
}

/// Times the ui-bench `text` frame without rendering: the `.doc` takes frame
/// `k`'s width and every paragraph re-breaks.
fn text_page_update(args: &Args) {
	let (mut doc, page) = text_page();
	measure("text_page", args, |k| {
		doc.style(page)
			.set(Property::Width, data::text_width(k as u32) as f32);
		black_box(doc.update(now(k)));
	});
}

/// Times `text_page` plus the scene build (paint, plan, encode).
fn text_page_scene(args: &Args, gpu: Option<&gfx::Gpu>) {
	let Some(gpu) = gpu else {
		return skip("text_page_scene");
	};
	let mut renderer = gfx::Renderer::new(gpu);
	let (mut doc, page) = text_page();
	black_box(doc.scene(gpu, &mut renderer));
	measure("text_page_scene", args, |k| {
		doc.style(page)
			.set(Property::Width, data::text_width(k as u32) as f32);
		black_box(doc.update(now(k)));
		black_box(doc.scene(gpu, &mut renderer));
	});
}

/// Times display-list rebuilds of 200 custom-painted rows, each marked for
/// repaint with [`Document::mark_paint`] (painters run, nothing restyles).
fn scene(args: &Args, gpu: Option<&gfx::Gpu>) {
	let Some(gpu) = gpu else { return skip("scene") };
	let mut renderer = gfx::Renderer::new(gpu);
	let mut p = PaintedRows::new(gpu, &mut renderer);
	measure("scene", args, |k| {
		p.painted.set(0);
		for &row in &p.rows {
			p.doc.mark_paint(row);
		}
		black_box(p.doc.update(now(k)));
		black_box(p.doc.scene(gpu, &mut renderer));
	});
	p.assert_painted("scene");
}

/// Times scroll steps through 200 custom-painted rows plus the scene build:
/// the retained-recording fast path, where painters do not run.
fn scene_scroll(args: &Args, gpu: Option<&gfx::Gpu>) {
	let Some(gpu) = gpu else {
		return skip("scene_scroll");
	};
	let mut renderer = gfx::Renderer::new(gpu);
	let mut p = PaintedRows::new(gpu, &mut renderer);
	measure("scene_scroll", args, |k| {
		p.doc.set_scroll(p.scroller, 0.0, (k % PASS) as f32 * STEP);
		black_box(p.doc.update(now(k)));
		black_box(p.doc.scene(gpu, &mut renderer));
	});
}

/// A scenario: runs and prints its line, given the headless GPU when one is
/// available.
type Scenario = fn(&Args, Option<&gfx::Gpu>);

fn main() {
	let args = Args::parse();
	let scenarios: [(&str, bool, Scenario); 9] = [
		("restyle", false, |args, _| restyle(args)),
		("restyle_leaf", false, |args, _| restyle_leaf(args)),
		("layout", false, |args, _| layout(args)),
		("text", false, |args, _| text(args)),
		("text_page", false, |args, _| text_page_update(args)),
		("text_page_scene", true, text_page_scene),
		("paint", true, paint),
		("scene", true, scene),
		("scene_scroll", true, scene_scroll),
	];
	let gpu = scenarios
		.iter()
		.any(|&(name, gpu, _)| gpu && args.wants(name))
		.then(|| gfx::Gpu::new().ok())
		.flatten();
	for (name, _, run) in scenarios {
		if args.wants(name) {
			run(&args, gpu.as_ref());
		}
	}
}
