//! Folding on generated files: fold all, keystrokes and a multi-caret
//! keystroke with every fold present, and scroll frames with the pointer
//! resting over the gutter (every shown row's fold chevron worked out),
//! driven headless on the real view, painted too when there is a GPU: the
//! folds land, the keystrokes land and the folds outlive them.

use std::{cell::RefCell, fmt::Write as _, rc::Rc};

use aiden_code::{
	CodeHandle, CodeView, Document, FileMeta, Kind, Layout, keys::Chord, run_chord,
};
use aiden_textbuf::{Builder, Rope, Selection, Selections, encoding};
use aiden_thread::Wake;
use aiden_ui::{
	Document as UiDocument, InputEvent, Modifiers, Pointer,
	css::{Keyword as K, Property as P},
	gfx,
};

/// Functions in the large file (five lines each).
const FUNCTIONS: usize = 600;
/// Functions in the unmatched-opener file (ten lines each, one `(` that
/// never closes in each).
const OPENERS: usize = 100;
/// Carets of the multi-caret keystroke.
const CARETS: usize = 24;
/// One frame at 120 Hz (ms).
const FRAME_MS: f64 = 1000.0 / 120.0;

/// A host with one code view over one document.
struct App {
	/// The UI document.
	ui:   UiDocument,
	/// The code view handle.
	code: CodeHandle,
	/// The document.
	doc:  Rc<RefCell<Document>>,
}

/// What paints the frames when there is a GPU (without one they are laid
/// out only).
struct Paint {
	/// The GPU.
	gpu:      gfx::Gpu,
	/// Its renderer.
	renderer: gfx::Renderer,
}

/// The text of `lines` lines, each written by `line(i, &mut buf)`, built
/// in 1 MiB pieces.
fn text(lines: usize, mut line: impl FnMut(usize, &mut String)) -> Rope {
	let mut b = Builder::new();
	let mut chunk = String::with_capacity(1 << 20);
	for i in 0..lines {
		line(i, &mut chunk);
		if chunk.len() > (1 << 20) - 256 {
			b.push(&chunk);
			chunk.clear();
		}
	}
	b.push(&chunk);
	b.finish()
}

/// A comment line, then `n` five-line Rust-like functions: header, three
/// body lines, closing brace.
fn functions(n: usize) -> Rope {
	text(1 + 5 * n, |i, out| {
		if i == 0 {
			out.push_str("// Generated functions.\n");
			return;
		}
		let f = (i - 1) / 5;
		let _ = match (i - 1) % 5 {
			0 => writeln!(out, "fn item_{f}(x: u32, s: &str) -> Option<String> {{"),
			1 => writeln!(out, "    let value = compute({f}, \"label {}\") + x; // note", f % 97),
			2 => writeln!(out, "    if value > {} {{ return Some(s.to_owned()); }}", f % 1000),
			3 => writeln!(out, "    None"),
			_ => writeln!(out, "}}"),
		};
	})
}

/// `n` ten-line functions whose second line ends in a `(` that never
/// closes.
fn openers(n: usize) -> Rope {
	text(10 * n, |i, out| {
		let (f, k) = (i / 10, i % 10);
		let _ = match k {
			0 => writeln!(out, "fn item_{f}() {{"),
			1 => writeln!(out, "    let value = open_call("),
			9 => writeln!(out, "}}"),
			_ => writeln!(out, "        argument_{k} + {f},"),
		};
	})
}

/// One frame at `now`: layout, the view's tick, layout again, and the
/// paint when there is a GPU.
fn frame(app: &mut App, paint: &mut Option<Paint>, now: f64) {
	app.ui.update(now);
	app.code.tick(&mut app.ui, now, true);
	app.ui.update(now);
	if let Some(Paint { gpu, renderer }) = paint {
		let _ = app.ui.scene(gpu, renderer);
	}
}

/// Runs `n` frames.
fn frames(app: &mut App, paint: &mut Option<Paint>, now: &mut f64, n: usize) {
	for _ in 0..n {
		*now += FRAME_MS;
		frame(app, paint, *now);
	}
}

/// `text` as a document named `name` in a focused 1440×900 view, its first
/// highlighting pass done.
fn open(name: &str, text: Rope, paint: &mut Option<Paint>, now: &mut f64) -> App {
	let waker: Wake = Wake::Noop;
	let meta = FileMeta::new(name, Kind::Code, text.len() as u64, encoding::Meta::default(), false);
	let doc = Rc::new(RefCell::new(Document::new(text, meta, &waker)));
	let mut ui = UiDocument::new();
	aiden_kit::install(&mut ui, &[&aiden_theme_rbc::GEIST]);
	aiden_kit::add_sheets(&mut ui, &[aiden_highlight::SHEET]);
	<aiden_highlight::Highlight as aiden_ui::Plugin>::register();
	aiden_kit::add_sheets(&mut ui, &[aiden_code::SHEET]);
	ui.set_viewport(1440.0, 900.0, 2.0);
	let body = ui.body();
	ui.style(body)
		.set(P::Display, K::Flex)
		.set(P::Height, 900.0);
	let code = CodeHandle::mount(&mut ui, body, Rc::clone(&doc) as _, Layout::Block);
	let mut app = App { ui, code, doc };
	frames(&mut app, paint, now, 2);
	while app.doc.borrow().highlighter().is_some_and(|h| {
		let (known, lines) = h.progress();
		known < lines
	}) {
		std::thread::sleep(std::time::Duration::from_millis(1));
	}
	app.code.focus(&mut app.ui);
	frames(&mut app, paint, now, 2);
	app
}

/// The view's content height (px): rows shown, so it drops as lines fold.
fn total(app: &App) -> f64 {
	app.code.view(&app.ui).map_or_default(CodeView::total)
}

/// Runs chord `c` and the frame after it.
fn chord(app: &mut App, paint: &mut Option<Paint>, now: &mut f64, c: Chord) {
	*now += FRAME_MS;
	run_chord(&mut app.ui, app.code, c);
	frame(app, paint, *now);
}

/// Types `text` and runs the frame after it.
fn key(app: &mut App, paint: &mut Option<Paint>, now: &mut f64, text: String) {
	*now += FRAME_MS;
	app.ui.handle_input(InputEvent::Text(text));
	frame(app, paint, *now);
}

/// Goes to the first line and types the alphabet there.
fn type_at_top(app: &mut App, paint: &mut Option<Paint>, now: &mut f64) {
	app.code
		.with(&mut app.ui, |ui, view, doc| view.goto(ui, doc, 1, None));
	frames(app, paint, now, 2);
	for ch in 'a'..='z' {
		key(app, paint, now, ch.to_string());
	}
}

/// Scrolls from the top 37 px a frame, the pointer resting
/// over the gutter (so every shown row's chevron is worked out).
fn gutter_frames(app: &mut App, paint: &mut Option<Paint>, now: &mut f64) {
	app.code
		.with(&mut app.ui, |ui, view, doc| view.scroll_to_edge(ui, doc, false));
	frames(app, paint, now, 2);
	let text = app
		.code
		.view(&app.ui)
		.map(CodeView::text_node)
		.expect("mounted");
	let rect = app.ui.rect(text).raw();
	app.ui.handle_input(InputEvent::PointerMove {
		x:       rect.x + 2.0,
		y:       rect.y + rect.h * 0.5,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
	});
	frames(app, paint, now, 2);
	for _ in 0..16 {
		*now += FRAME_MS;
		app.code
			.with(&mut app.ui, |ui, view, doc| view.scroll_by(ui, doc, 0.0, 37.0));
		frame(app, paint, *now);
	}
}

#[test]
fn fold_all_survives_typing_and_multi_caret_edits() {
	let mut paint = gfx::Gpu::new().ok().map(|gpu| {
		let renderer = gfx::Renderer::new(&gpu);
		Paint { gpu, renderer }
	});
	if paint.is_none() {
		eprintln!("no GPU; frames are laid out, not painted");
	}
	let mut now = 0.0;

	// The large file: keystrokes on its first line with nothing folded,
	// fold all, the same keystrokes with every function folded.
	let mut app = open("bench.rs", functions(FUNCTIONS), &mut paint, &mut now);
	type_at_top(&mut app, &mut paint, &mut now);
	let unfolded = total(&app);
	chord(&mut app, &mut paint, &mut now, Chord::FoldAll);
	let folded = total(&app);
	assert!(folded < unfolded / 2.0, "every function folded: {folded} px of {unfolded} px");
	type_at_top(&mut app, &mut paint, &mut now);
	let typed = app.doc.borrow().text.line(0).into_owned();
	assert!(typed.contains("abcdefghijklmnopqrstuvwxyz"), "the keystrokes landed: {typed}");
	gutter_frames(&mut app, &mut paint, &mut now);

	// Type with carets spaced across the folded function headers.
	let headers = (0..CARETS).map(|k| 1 + 5 * (k * FUNCTIONS / CARETS));
	let carets = {
		let doc = app.doc.borrow();
		Selections::new(
			headers
				.clone()
				.map(|header| Selection::caret(doc.text.line_range(header).end)),
			0,
		)
	};
	app.code
		.with(&mut app.ui, |ui, view, doc| view.set_selections(ui, doc, carets));
	frames(&mut app, &mut paint, &mut now, 2);
	key(&mut app, &mut paint, &mut now, "x".to_owned());
	{
		let doc = app.doc.borrow();
		for line in headers {
			assert!(doc.text.line(line).contains("{x"), "the caret on line {line} typed");
		}
	}
	assert!(total(&app) < unfolded / 2.0, "the folds outlived the edits");
	drop(app);

	// Unmatched openers: fold all, then frames over the gutter with nothing
	// folded, so every opener shown gets its chevron worked out.
	let mut app = open("openers.rs", openers(OPENERS), &mut paint, &mut now);
	let unfolded_openers = total(&app);
	chord(&mut app, &mut paint, &mut now, Chord::FoldAll);
	assert!(total(&app) < unfolded_openers, "the openers' functions folded");
	chord(&mut app, &mut paint, &mut now, Chord::UnfoldAll);
	gutter_frames(&mut app, &mut paint, &mut now);
}
