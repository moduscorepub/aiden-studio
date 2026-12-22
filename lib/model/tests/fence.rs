//! Kit markdown's model fences as [`aiden_model::Models`] registers them:
//! streamed, decided, shown as code, sized by the lazy layout and taking
//! the wheel.

use std::fmt::Write as _;

use aiden_markdown_view::MarkdownView;
use aiden_ui::{Document, InputEvent, Modifiers, NodeId};

/// A document with the design system and model fences, in an 800×600 viewport.
fn app() -> Document {
	let mut doc = Document::new();
	aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
	aiden_kit::add_sheets(&mut doc, aiden_markdown_view::SHEETS);
	<aiden_markdown_view::Markdown as aiden_ui::Plugin>::register();
	<aiden_model::Models as aiden_ui::Plugin>::register();
	<aiden_model::Models as aiden_ui::Plugin>::install(&mut doc);
	doc.set_viewport(800.0, 600.0, 1.0);
	doc
}

/// Elements under `id` (depth first) with `class`.
fn with_class(doc: &Document, id: NodeId, class: &str) -> Vec<NodeId> {
	let mut out = Vec::new();
	if doc.has_class(id, class) {
		out.push(id);
	}
	for &c in doc.children(id) {
		out.extend(with_class(doc, c, class));
	}
	out
}

/// An attribute's text.
fn attr(doc: &Document, id: NodeId, name: &str) -> Option<String> {
	doc.attr(id, name)
		.and_then(|v| v.text())
		.map(|v| v.into_owned())
}

/// [`app`] with a scroller `height` px tall to mount a view in.
fn scrolled_app(height: u32) -> (Document, NodeId) {
	let mut doc = app();
	let errors =
		doc.add_sheet("scroller.css", &format!(".scroller{{height:{height}px;overflow:auto}}"));
	assert!(errors.is_empty(), "{errors:?}");
	let scroller = doc.create(aiden_ui::Tag::Div);
	doc.add_class(scroller, "scroller");
	let body = doc.body();
	doc.append(body, scroller);
	(doc, scroller)
}

/// Whether code line `line` (an inline span in a `span.md-lines` group) is
/// laid out: its group is not skipped, so it holds inline layout.
fn laid_out(doc: &Document, line: NodeId) -> bool {
	doc.parent(line)
		.is_some_and(|group| doc.node(group).layout().inline.is_some())
}

#[test]
fn model_fences_draw_as_they_stream_and_show_an_empty_finish_as_code() {
	let mut doc = app();
	let body = doc.body();
	let stage = |doc: &Document, root: NodeId| {
		let [fig] = with_class(doc, root, "m3d")[..] else {
			panic!("one model figure")
		};
		assert_eq!(doc.node(fig).tag(), Some(aiden_ui::Tag::Figure));
		let [body] = with_class(doc, fig, "m3d-body")[..] else {
			panic!("one model body")
		};
		assert_eq!(attr(doc, body, "role").as_deref(), Some("img"));
		let [stage] = with_class(doc, body, "m3d-stage")[..] else {
			panic!("one stage")
		};
		stage
	};
	let head =
		|doc: &Document, root: NodeId| doc.text_content(with_class(doc, root, "mfig-head")[0]);
	let facts =
		|doc: &Document, root: NodeId| doc.text_content(with_class(doc, root, "m3d-facts")[0]);
	// Worker results show once the app's callbacks run, as a capture does.
	let settle = |doc: &mut Document| {
		while aiden_model::settle_models() {
			doc.update(0.0);
			doc.run_callbacks();
		}
		doc.update(0.0);
	};

	let open = "Look:\n\n```obj\nv 0 0 0\nv 1 0";
	let view = MarkdownView::default().source(open).streaming(true);
	let mut handle = view.mount(&mut doc, body);
	settle(&mut doc);
	let size = doc.box_size(stage(&doc, handle.root));
	let figure = doc.box_size(with_class(&doc, handle.root, "m3d")[0]);
	assert!(
		size.w == figure.w && size.h == 320.0,
		"the figure's width, a fixed height: {size:?} in {figure:?}"
	);
	assert_eq!(head(&doc, handle.root), "obj", "nothing has arrived");
	let [reset] = with_class(&doc, handle.root, "m3d-reset")[..] else {
		panic!("a reset button")
	};
	assert_eq!(attr(&doc, reset, "aria-label").as_deref(), Some("Reset view"));

	// Two whole faces arrived; the third is still being written.
	let partial = format!("{open} 0\nv 0 1 0\nv 1 1 0\nf 1 2 3\nf 2 4 3\nf 1 2");
	handle.set_source(&mut doc, &partial);
	settle(&mut doc);
	assert_eq!(doc.box_size(stage(&doc, handle.root)), size, "the box holds still");
	assert_eq!(facts(&doc, handle.root), "2 triangles");

	handle.set_streaming(false);
	handle.set_source(&mut doc, &format!("{partial} 4\n```"));
	doc.update(0.0);
	assert_eq!(doc.box_size(stage(&doc, handle.root)), size, "finished, same box");
	assert_eq!(facts(&doc, handle.root), "3 triangles", "decided when it finished");

	// A point cloud counts its points; the language shows lowercased.
	let cloud = "~~~PLY\nply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float \
	             y\nproperty float z\nend_header\n0 0 0\n1 0 0\n0 1 0\n~~~";
	handle.set_source(&mut doc, cloud);
	doc.update(0.0);
	stage(&doc, handle.root);
	assert_eq!(head(&doc, handle.root), "ply3 points");

	// A finished fence without geometry shows as its code.
	handle.set_source(&mut doc, "```obj\nv 0 0 0\n```");
	doc.update(0.0);
	assert!(with_class(&doc, handle.root, "m3d").is_empty());
	let [code] = with_class(&doc, handle.root, "code")[..] else {
		panic!("the empty model is one code block")
	};
	assert_eq!(
		doc.text_content(with_class(&doc, code, "code-head")[0])
			.trim_end_matches("Copy"),
		"obj"
	);

	// A mapped render (an editor) shows the code it edits.
	let src = "```obj\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n```";
	let (parsed, map) = aiden_markdown::parse_mapped(
		src,
		&aiden_markdown::Options::default(),
		&aiden_markdown::Definitions::default(),
	);
	let root = doc.create(aiden_ui::Tag::Div);
	doc.add_class(root, "md");
	doc.append(body, root);
	let (mut runs, mut blocks, mut highlights) = (Vec::new(), Vec::new(), Vec::new());
	let hooks = aiden_markdown_view::Hooks::default();
	let sink = aiden_markdown_view::Sink { src, map: &map, runs: &mut runs, blocks: &mut blocks };
	aiden_markdown_view::Builder::new(&mut doc, &hooks, &mut highlights)
		.sink(sink)
		.build(root, &parsed);
	assert!(with_class(&doc, root, "m3d").is_empty());
	assert_eq!(with_class(&doc, root, "code").len(), 1, "the fence is its code block");
}

/// Without [`aiden_model::Models`] installed, a view shows model fences as
/// their code.
#[test]
fn model_fences_of_apps_without_the_renderer_are_code() {
	let mut doc = Document::new();
	aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
	aiden_kit::add_sheets(&mut doc, aiden_markdown_view::SHEETS);
	<aiden_markdown_view::Markdown as aiden_ui::Plugin>::register();
	doc.set_viewport(800.0, 600.0, 1.0);
	let body = doc.body();
	let src = "```obj\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n```";
	let _handle = MarkdownView::default().source(src).mount(&mut doc, body);
	doc.update(0.0);
	assert!(doc.query_all(".m3d").expect("selector").is_empty());
	assert_eq!(doc.query_all(".code").expect("selector").len(), 1);
}

/// A finished model fence that holds no model is a code block to the lazy
/// layout too: scrolled deep into it, it keeps its lines' height and lays the
/// lines there out, never collapsing to a stage-sized box (which threw a
/// viewport inside it back up).
#[test]
fn a_model_fence_shown_as_code_keeps_its_lines_deep_in_a_window() {
	// No `end_header`: the PLY never parses.
	let rows = (0..600).fold(String::new(), |mut s, i| {
		writeln!(s, "{i}.5 0 0").unwrap();
		s
	});
	let source = format!(
		"```ply\nply\nformat ascii 1.0\nelement vertex 600\nproperty float x\nproperty float \
		 y\nproperty float z\n\n{rows}```"
	);
	let (mut doc, scroller) = scrolled_app(600);
	let handle = MarkdownView::default()
		.source(source)
		.mount(&mut doc, scroller);
	doc.update(0.0);
	for top in [0.0, 3000.0, 6000.0] {
		doc.set_scroll(scroller, 0.0, top);
		doc.update(0.0);
		let height = doc.box_size(handle.root).h;
		assert!(height > 600.0 * 20.0, "as tall as its lines at {top}: {height}");
	}
	assert!(with_class(&doc, handle.root, "m3d").is_empty());
	let line = handle
		.source_row(handle.source().find("285.5 0 0").expect("line"))
		.expect("the line's row")
		.1;
	assert!(laid_out(&doc, line), "the lines in view are laid out");
}

#[test]
fn a_streamed_vrml_fence_is_a_model_figure() {
	let mut doc = app();
	let body = doc.body();
	let open = "```wrl\n#VRML V2.0 utf8\nShape { geometry IndexedFaceSet {\n coord Coordinate { \
	            point [ 0 0 0, 1 0 0, 1 1 0, 0 1 0 ] }\n coordIndex [ 0 1 2 -1 0 2";
	let view = MarkdownView::default().source(open).streaming(true);
	let mut handle = view.mount(&mut doc, body);
	while aiden_model::settle_models() {
		doc.update(0.0);
		doc.run_callbacks();
	}
	doc.update(0.0);
	let [fig] = with_class(&doc, handle.root, "m3d")[..] else {
		panic!("the streamed wrl fence is a model figure")
	};
	assert_eq!(with_class(&doc, fig, "m3d-stage").len(), 1);
	let head = doc.text_content(with_class(&doc, fig, "mfig-head")[0]);
	assert_eq!(head, "wrl1 triangle", "the closed face arrived, the open one not yet");

	handle.set_streaming(false);
	handle.set_source(&mut doc, &format!("{open} 3 -1 ]\n}} }}\n```"));
	doc.update(0.0);
	let facts = doc.text_content(with_class(&doc, handle.root, "m3d-facts")[0]);
	assert_eq!(facts, "2 triangles");
}

#[test]
fn a_zoom_over_an_inline_model_never_scrolls_the_page() {
	use aiden_ui::ScrollPhase::{Began, Changed, Ended, None as Idle};

	let (mut doc, scroller) = scrolled_app(300);
	let filler = "Words.\n\n".repeat(12);
	let src = format!("{filler}```obj\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n```\n\n{filler}");
	let handle = MarkdownView::default()
		.source(&src)
		.mount(&mut doc, scroller);
	doc.update(0.0);
	let [stage] = with_class(&doc, handle.root, "m3d-stage")[..] else {
		panic!("one stage")
	};
	doc.set_scroll(scroller, 0.0, 400.0);
	doc.update(0.0);
	let r = doc.rect(stage).raw();
	let (x, y) = (r.x + r.w / 2.0, r.y.max(0.0) + 20.0);
	assert!(y < 300.0, "the stage shows in the scroller at {r:?}");
	let top = doc.node(scroller).scroll[1];
	let ctrl = Modifiers { secondary: true, ..Modifiers::default() };
	let mut t = 0.0;
	let mut wheel = |doc: &mut Document, dy: f32, precise: bool, phase, momentum, mods| {
		t += 16.0;
		doc.handle_input(InputEvent::Wheel { x, y, dx: 0.0, dy, precise, phase, momentum, mods });
		doc.update(t);
		doc.node(scroller).scroll[1]
	};

	// A mouse wheel tick with Ctrl zooms the model only.
	assert_eq!(wheel(&mut doc, 100.0, false, Idle, Idle, ctrl), top);
	// A trackpad zoom keeps its whole gesture, including the momentum that
	// coasts on after Ctrl is let go.
	for (dy, phase, momentum, mods) in [
		(4.0, Began, Idle, ctrl),
		(12.0, Changed, Idle, ctrl),
		(0.0, Ended, Idle, ctrl),
		(18.0, Idle, Began, Modifiers::default()),
		(9.0, Idle, Changed, Modifiers::default()),
		(0.0, Idle, Ended, Modifiers::default()),
	] {
		assert_eq!(wheel(&mut doc, dy, true, phase, momentum, mods), top, "{phase:?} {momentum:?}");
	}
	// Without Ctrl the wheel scrolls the page past the model.
	assert!(wheel(&mut doc, 100.0, false, Idle, Idle, Modifiers::default()) > top);
}
