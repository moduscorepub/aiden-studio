//! The slash palette headless, on real layout and through the host's input
//! path: it stops at both ends, keeps the highlighted row inside its list,
//! stays inside the pane (above the caret near the bottom, shifted near the
//! right edge), keeps the wheel from the document, filters, and every entry
//! makes its block with the Markdown it should.

use std::fmt::Write as _;

use aiden_markdown::edit::NodeType;
use aiden_textbuf::ChangeSet;
use aiden_ui::{InputEvent, Key, Modifiers, Pointer, ScrollPhase, gfx::Rect};

use super::{ENTRIES, Open, open_at};
use crate::markdown::tests::{App, app, frame, goto};

/// A clock for frames, past the glass's opening animation each time.
struct Clock(f64);

impl Clock {
	/// One frame later.
	fn tick(&mut self, app: &mut App) {
		self.0 += 500.0;
		frame(app, self.0);
	}
}

/// The open palette.
fn open(app: &mut App) -> &Open {
	app.md()
		.chrome
		.slash
		.open
		.as_ref()
		.expect("the palette is open")
}

/// Whether the palette is open.
fn is_open(app: &mut App) -> bool {
	app.md().chrome.slash.is_open()
}

/// The labels shown, in order.
fn labels(app: &mut App) -> Vec<&'static str> {
	open(app).shown.iter().map(|&k| ENTRIES[k].label).collect()
}

/// The rect of `node` (viewport px).
fn rect(app: &App, node: aiden_ui::NodeId) -> Rect {
	app.ui.rect_now(node).raw()
}

/// The pane the palette stays inside (the scroller less its scrollbars'
/// reach).
fn pane(app: &mut App) -> Rect {
	let root = app.md().root;
	super::place::pane(&app.ui, root)
}

/// Whether `inner` lies inside `outer` (half a pixel of slack).
fn inside(inner: Rect, outer: Rect) -> bool {
	inner.x >= outer.x - 0.5
		&& inner.y >= outer.y - 0.5
		&& inner.right() <= outer.right() + 0.5
		&& inner.bottom() <= outer.bottom() + 0.5
}

/// Presses `key` and lets a frame pass.
fn press(app: &mut App, clock: &mut Clock, key: Key) {
	app.key(key);
	clock.tick(app);
}

/// Types `text` and lets a frame pass.
fn typed(app: &mut App, clock: &mut Clock, text: &str) {
	app.type_text(text);
	clock.tick(app);
}

/// The highlighted row is whole inside the list's visible rect, and the
/// list inside the glass's padding.
fn assert_row_visible(app: &mut App, what: &str) {
	let o = open(app);
	let (row, list, pop) = (o.rows[o.index], o.list, o.pop);
	let (row, list, pop) = (rect(app, row), rect(app, list), rect(app, pop));
	assert!(inside(row, list), "{what}: row {row:?} outside the list {list:?}");
	assert!(
		row.y >= pop.y + 4.0 && row.bottom() <= pop.bottom() - 4.0,
		"{what}: row {row:?} keeps its inset in the glass {pop:?}"
	);
}

/// A document of `n` paragraphs.
fn paragraphs(n: usize) -> String {
	(0..n).fold(String::new(), |mut s, k| {
		let _ = write!(s, "Paragraph {k}.\n\n");
		s
	})
}

#[test]
fn arrows_stop_at_both_ends() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/");
	assert!(is_open(&mut app));
	let last = open(&mut app).shown.len() - 1;
	assert_eq!(last, ENTRIES.len() - 1, "every entry while nothing is typed");
	press(&mut app, &mut clock, Key::Up);
	assert_eq!(open(&mut app).index, 0, "↑ at the first row stays");
	press(&mut app, &mut clock, Key::End);
	assert_eq!(open(&mut app).index, last);
	press(&mut app, &mut clock, Key::Down);
	assert_eq!(open(&mut app).index, last, "↓ at the last row stays");
	press(&mut app, &mut clock, Key::PageDown);
	assert_eq!(open(&mut app).index, last);
	press(&mut app, &mut clock, Key::Home);
	assert_eq!(open(&mut app).index, 0);
	press(&mut app, &mut clock, Key::PageUp);
	assert_eq!(open(&mut app).index, 0);
	press(&mut app, &mut clock, Key::PageDown);
	assert!(open(&mut app).index > 1, "PageDown moves by a page");
	assert_eq!(app.text(), "/", "the keys moved nothing in the document");
}

#[test]
fn the_highlighted_row_stays_inside_the_list_after_every_move() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/");
	let list = open(&mut app).list;
	assert!(app.ui.max_scroll(list)[1] > 0.0, "the full list scrolls");
	assert_row_visible(&mut app, "opened");
	let n = open(&mut app).shown.len();
	for k in 1..n {
		press(&mut app, &mut clock, Key::Down);
		assert_row_visible(&mut app, &format!("↓ to {k}"));
	}
	assert!(app.ui.node(list).scroll[1] > 0.0, "the list scrolled to its end");
	for k in (0..n - 1).rev() {
		press(&mut app, &mut clock, Key::Up);
		assert_row_visible(&mut app, &format!("↑ to {k}"));
	}
	assert_eq!(app.ui.node(list).scroll[1], 0.0, "back at the top, its title shows");
	for key in [Key::PageDown, Key::PageDown, Key::End, Key::PageUp, Key::Home] {
		press(&mut app, &mut clock, key);
		assert_row_visible(&mut app, &format!("{key:?}"));
	}
}

#[test]
fn near_the_pane_bottom_it_opens_above_inside_the_pane() {
	let text = paragraphs(60);
	let mut app = app(&text);
	let mut clock = Clock(16.0);
	let pane = pane(&mut app);
	goto(&mut app, text.find("Paragraph 30.").expect("the line") + 13);
	clock.tick(&mut app);
	// The document scrolled to put the caret 60 px above the pane's bottom.
	let root = app.md().root;
	let caret = app.caret().expect("a caret");
	let scroll = app.ui.node(root).scroll[1] + caret.bottom() - (pane.bottom() - 60.0);
	app.ui.set_scroll(root, 0.0, scroll);
	clock.tick(&mut app);
	let caret = app.caret().expect("a caret");
	assert!((caret.bottom() - (pane.bottom() - 60.0)).abs() < 1.0, "near the bottom: {caret:?}");
	typed(&mut app, &mut clock, " /");
	assert!(is_open(&mut app));
	let pop = open(&mut app).pop;
	let r = rect(&app, pop);
	assert!(r.bottom() <= caret.y, "above the caret: {r:?} over {caret:?}");
	assert!(inside(r, pane), "inside the pane: {r:?} in {pane:?}");
	assert!(r.h <= 360.5, "at most 360 px tall: {r:?}");
	assert!(app.ui.node(root).scroll[1] == scroll, "opening scrolled nothing");
}

#[test]
fn near_the_right_edge_it_shifts_inside_the_pane() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	// A narrow pane.
	let root = app.md().root;
	let body = app.ui.body();
	let host = app
		.ui
		.inclusive_ancestors(root)
		.find(|&n| app.ui.parent(n) == Some(body))
		.expect("the host");
	app.ui
		.set_style(host, "position:absolute;left:0;top:0;width:420px;height:800px;display:flex");
	clock.tick(&mut app);
	typed(&mut app, &mut clock, "A line that runs to the right edge");
	let caret = app.caret().expect("a caret");
	let pane = pane(&mut app);
	assert!(caret.x + 248.0 > pane.right(), "the menu would overflow: {caret:?} in {pane:?}");
	typed(&mut app, &mut clock, " /");
	let pop = open(&mut app).pop;
	let r = rect(&app, pop);
	assert!(inside(r, pane), "inside the pane: {r:?} in {pane:?}");
	assert!(r.right() <= pane.right() - 7.5, "keeps its margin: {r:?} in {pane:?}");
	assert!(r.y >= caret.bottom(), "below the caret: {r:?} under {caret:?}");
}

/// Sends a precise wheel step of `dy` at (`x`, `y`).
fn wheel(app: &mut App, x: f32, y: f32, dy: f32) {
	app.send(InputEvent::Wheel {
		x,
		y,
		dx: 0.0,
		dy,
		precise: true,
		phase: ScrollPhase::None,
		momentum: ScrollPhase::None,
		mods: Modifiers::default(),
	});
}

#[test]
fn the_wheel_over_the_palette_never_scrolls_the_document() {
	let text = paragraphs(80);
	let mut app = app(&text);
	let mut clock = Clock(16.0);
	let root = app.md().root;
	assert!(app.ui.max_scroll(root)[1] > 0.0, "the document scrolls");
	goto(&mut app, text.find("Paragraph 3.").expect("a line") + 12);
	typed(&mut app, &mut clock, " /");
	let (pop, list) = (open(&mut app).pop, open(&mut app).list);
	let doc_scroll = app.ui.node(root).scroll[1];
	let l = rect(&app, list);
	// The list scrolls, then overscrolls: the document stays.
	for _ in 0..12 {
		wheel(&mut app, l.x + l.w / 2.0, l.y + l.h / 2.0, 80.0);
		clock.tick(&mut app);
	}
	assert!(app.ui.node(list).scroll[1] > 0.0, "the list scrolled");
	assert_eq!(app.ui.node(root).scroll[1], doc_scroll, "the document did not");
	assert_eq!(open(&mut app).index, 0, "the wheel moved no highlight");
	// The glass's padding, and a short list with nothing to scroll.
	let p = rect(&app, pop);
	wheel(&mut app, p.x + 2.0, p.y + p.h / 2.0, 80.0);
	clock.tick(&mut app);
	assert_eq!(app.ui.node(root).scroll[1], doc_scroll);
	typed(&mut app, &mut clock, "quo");
	assert_eq!(labels(&mut app)[0], "Quote");
	// Filtering mounts the matching rows in a new list.
	let list = open(&mut app).list;
	let l = rect(&app, list);
	wheel(&mut app, l.x + l.w / 2.0, l.y + l.h / 2.0, 80.0);
	clock.tick(&mut app);
	assert_eq!(app.ui.node(root).scroll[1], doc_scroll, "a short list keeps the wheel too");
}

#[test]
fn the_highlight_follows_the_pointer_only_when_it_moves() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/");
	let (list, row) = (open(&mut app).list, open(&mut app).rows[3]);
	let r = rect(&app, row);
	let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
	let (pointer, mods) = (Pointer::MOUSE, Modifiers::default());
	app.send(InputEvent::PointerMove { x, y, pointer, mods });
	clock.tick(&mut app);
	assert_eq!(open(&mut app).index, 3, "the moving pointer highlights its row");
	// Rows slide under the resting pointer.
	wheel(&mut app, x, y, 60.0);
	clock.tick(&mut app);
	assert!(app.ui.node(list).scroll[1] > 0.0);
	app.send(InputEvent::PointerMove { x, y, pointer, mods });
	clock.tick(&mut app);
	assert_eq!(open(&mut app).index, 3, "a resting pointer takes no highlight");
	app.send(InputEvent::PointerMove { x, y: y + 1.0, pointer, mods });
	clock.tick(&mut app);
	assert_ne!(open(&mut app).index, 3, "moving again does");
}

#[test]
fn typing_filters_and_a_miss_lets_the_keys_through() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/head");
	assert_eq!(&labels(&mut app)[..3], ["Heading 1", "Heading 2", "Heading 3"]);
	let mut app = self::app("");
	typed(&mut app, &mut clock, "/h2");
	assert_eq!(labels(&mut app)[0], "Heading 2", "/h2");
	// Search words match too.
	let mut app2 = self::app("");
	typed(&mut app2, &mut clock, "/checkbox");
	assert_eq!(labels(&mut app2), ["To-do list"]);
	typed(&mut app2, &mut clock, "zz");
	assert!(open(&mut app2).shown.is_empty(), "no match");
	press(&mut app2, &mut clock, Key::Enter);
	assert!(!is_open(&mut app2), "⏎ with no match is the editor's");
	assert_eq!(app2.md().editor.state().doc.child_count(), 2, "it split the block");
	assert!(app2.text().starts_with("/checkboxzz\n"), "{:?}", app2.text());
	// Esc dismisses; the text stays.
	press(&mut app, &mut clock, Key::Escape);
	assert!(!is_open(&mut app));
	assert_eq!(app.text(), "/h2");
}

#[test]
fn an_outside_change_moves_or_closes_it() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "Zero.");
	press(&mut app, &mut clock, Key::Enter);
	typed(&mut app, &mut clock, "/h");
	// Another window inserts above: the palette follows its `/h`.
	let len = app.doc.borrow().text.len();
	app.doc
		.borrow_mut()
		.apply_remote(&ChangeSet::insert(len, 0, "Top.\n\n"));
	clock.tick(&mut app);
	let ed = app.md();
	let range = ed
		.chrome
		.slash
		.open
		.as_ref()
		.expect("the palette stays open")
		.range
		.resolve(&ed.editor)
		.expect("the trigger follows the current document generation");
	let doc = &ed.editor.state().doc;
	assert_eq!(doc.text_between(range.start, range.end, None, None), "/h");
	// The file reloads empty: the palette closes (it placed itself at a
	// position past the new end and panicked).
	let len = app.doc.borrow().text.len();
	app.doc
		.borrow_mut()
		.apply_remote(&ChangeSet::delete(len, 0..len));
	clock.tick(&mut app);
	assert!(!is_open(&mut app));
}

/// Chooses entry `label` from a fresh palette in an empty document: the
/// app after.
fn choose(label: &str) -> App {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/");
	let k = labels(&mut app)
		.iter()
		.position(|&l| l == label)
		.expect("the entry");
	for _ in 0..k {
		press(&mut app, &mut clock, Key::Down);
	}
	press(&mut app, &mut clock, Key::Enter);
	assert!(!is_open(&mut app), "{label}: the palette closed");
	app
}

/// The first top-level block's type.
fn first_block(app: &mut App) -> NodeType {
	app.md().editor.state().doc.child(0).kind()
}

#[test]
fn every_entry_makes_its_block() {
	let cases: [(&str, NodeType, &str); 13] = [
		("Text", NodeType::Paragraph, "hi"),
		("Heading 1", NodeType::Heading, "# hi"),
		("Heading 2", NodeType::Heading, "## hi"),
		("Heading 3", NodeType::Heading, "### hi"),
		("Bulleted list", NodeType::BulletList, "- hi"),
		("Numbered list", NodeType::OrderedList, "1. hi"),
		("To-do list", NodeType::BulletList, "- [ ] hi"),
		("Quote", NodeType::Blockquote, "> hi"),
		("Code", NodeType::CodeBlock, "```\nhi\n```"),
		("Note", NodeType::Callout, "> [!NOTE]\n> hi"),
		("Tip", NodeType::Callout, "> [!TIP]\n> hi"),
		("Warning", NodeType::Callout, "> [!WARNING]\n> hi"),
		("Caution", NodeType::Callout, "> [!CAUTION]\n> hi"),
	];
	for (label, kind, markdown) in cases {
		let mut app = choose(label);
		assert_eq!(first_block(&mut app), kind, "{label}");
		let mut clock = Clock(10_000.0);
		typed(&mut app, &mut clock, "hi");
		assert_eq!(app.text().trim_end(), markdown, "{label}");
	}
	let mut app = choose("Important");
	let mut clock = Clock(10_000.0);
	typed(&mut app, &mut clock, "hi");
	assert_eq!(app.text().trim_end(), "> [!IMPORTANT]\n> hi");
}

#[test]
fn atoms_tables_dividers_and_images() {
	let mut app = choose("Table");
	assert_eq!(first_block(&mut app), NodeType::Table);
	let table = app.md().editor.state().doc.child(0).clone();
	assert_eq!(table.child_count(), 2, "a header row and a body row");
	assert_eq!(table.child(0).child_count(), 2, "two columns");
	let text = app.text();
	assert!(text.lines().nth(1).is_some_and(|l| l.contains("---")), "a GFM table: {text:?}");

	let mut app = choose("Mermaid diagram");
	assert_eq!(first_block(&mut app), NodeType::CodeBlock);
	assert!(
		app.text()
			.starts_with("```mermaid\ngraph TD\n  A --> B\n```"),
		"{:?}",
		app.text()
	);

	let mut app = choose("Divider");
	assert_eq!(first_block(&mut app), NodeType::HorizontalRule);
	assert!(app.text().starts_with("---"), "{:?}", app.text());

	let app = choose("Image");
	assert_eq!(app.picks(), 1, "the host's picker was asked");
	assert!(app.text().starts_with("![]("), "no picker: an image to type: {:?}", app.text());
	assert!(!app.text().contains('/'), "the query went: {:?}", app.text());
}

#[test]
fn a_math_block_goes_in_empty() {
	let mut app = choose("Math block");
	assert_eq!(first_block(&mut app), NodeType::MathBlock);
	assert!(app.text().starts_with("$$\n$$"), "{:?}", app.text());
}

#[test]
fn a_click_on_a_row_chooses_it() {
	let mut app = app("");
	let mut clock = Clock(16.0);
	typed(&mut app, &mut clock, "/");
	let row = open(&mut app).rows[2];
	let r = rect(&app, row);
	app.click(r.x + r.w / 2.0, r.y + r.h / 2.0);
	clock.tick(&mut app);
	assert!(!is_open(&mut app));
	assert_eq!(first_block(&mut app), NodeType::Heading);
	typed(&mut app, &mut clock, "x");
	assert_eq!(app.text().trim_end(), "## x");
}

#[test]
fn the_handle_plus_opens_it_in_an_empty_block() {
	let mut app = app("Para\n\n\n\n");
	let mut clock = Clock(16.0);
	let mut out = Vec::new();
	app.with(|md, ui, doc| {
		// The empty paragraph after "Para".
		let pos = md.editor.state().doc.child(0).node_size() + 1;
		assert!(open_at(md, ui, pos));
		md.drain(ui, doc, &mut out);
	});
	clock.tick(&mut app);
	assert!(is_open(&mut app));
	typed(&mut app, &mut clock, "quote");
	press(&mut app, &mut clock, Key::Enter);
	typed(&mut app, &mut clock, "q");
	assert!(app.text().starts_with("Para\n\n> q\n"), "{:?}", app.text());
}
