//! Text fields as a host's text system edits them: which fields take
//! handwriting and show under the pencil, glyph stops against the caret the
//! field paints, and the selection and focus requests.

use super::super::handle;
use crate::{Document, InputEvent, NodeId, Tag, gfx};

struct App {
	ui: Document,
}

/// An app styled by `css` after unpadded, borderless block fields.
fn app(css: &str) -> App {
	let mut app = App { ui: Document::new() };
	let sheet =
		format!("html,body{{margin:0}}input,textarea{{display:block;padding:0;border:0}}{css}");
	let errors = app.ui.add_sheet("t.css", &sheet);
	assert!(errors.is_empty(), "{errors:?}");
	app
}

fn field(app: &mut App, tag: Tag) -> NodeId {
	let body = app.ui.body();
	let node = app.ui.create(tag);
	app.ui.append(body, node);
	node
}

/// Sends `event` hit tested against the laid-out document.
fn send(app: &mut App, event: InputEvent) -> bool {
	handle(&mut app.ui, event, &crate::paint::hits)
}

fn select(anchor: usize, focus: usize) -> InputEvent {
	InputEvent::Select { anchor, focus }
}

/// `(anchor, caret)` of field `node`.
fn selection(app: &App, node: NodeId) -> (usize, usize) {
	let input = app.ui.node(node).input.field();
	(input.anchor, input.caret)
}

#[test]
fn stops_sit_where_the_field_paints_its_caret() {
	// Each 4-letter word fits the 50px content box alone, two do not.
	let mut app = app("textarea{width:50px;height:100px}");
	let area = field(&mut app, Tag::Textarea);
	app.ui.set_input_value(area, "aaaa bbbb\ncc");
	app.ui.focus(area);
	app.ui.update(0.0);
	let lines = app.ui.field_lines(area);
	let ranges: Vec<_> = lines
		.iter()
		.map(|line| (line.stops[0].0, line.stops[line.stops.len() - 1].0))
		.collect();
	assert_eq!(
		ranges,
		[(0, 5), (5, 9), (10, 12)],
		"a wrap ends where the next line starts, a break before it"
	);
	for at in [0, 3, 5, 7, 9, 10, 12] {
		send(&mut app, select(at, at));
		let caret = app.ui.input.caret.expect("caret published");
		let (x, y) = (caret.x, caret.y);
		let line = lines
			.iter()
			.rev()
			.find(|line| line.stops[0].0 <= at)
			.unwrap();
		let &(_, stop) = line.stops.iter().find(|stop| stop.0 == at).unwrap();
		assert!((stop - x).abs() < 0.01 && (line.rect.y - y).abs() < 0.01, "byte {at}");
	}

	let mut app = self::app("input { width: 40px }");
	let input = field(&mut app, Tag::Input);
	app.ui.set_input_value(input, "abcdefghijkl");
	app.ui.focus(input);
	app.ui.update(0.0);
	assert!(app.ui.node(input).input.scroll_x > 0.0, "the input scrolled to its caret");
	let x = app.ui.input.caret.expect("caret published").x;
	let lines = app.ui.field_lines(input);
	let end = lines[0].stops[lines[0].stops.len() - 1];
	assert!(end.0 == 12 && (end.1 - x).abs() < 0.01, "where the scrolled text shows");
}

#[test]
fn nothing_is_measured_without_laid_out_text() {
	let mut app = app("");
	let input = field(&mut app, Tag::Input);
	app.ui.focus(input);
	app.ui.update(0.0);
	assert!(app.ui.field_lines(input).is_empty(), "the placeholder is not the value");
	send(&mut app, InputEvent::Text("ab".into()));
	send(&mut app, InputEvent::Preedit { text: "か".into(), cursor: None });
	app.ui.update(16.0);
	assert!(app.ui.field_lines(input).is_empty(), "the composition moves every glyph");
}

#[test]
fn only_editable_visible_fields_take_handwriting() {
	let mut app = app("");
	let plain = field(&mut app, Tag::Input);
	let area = field(&mut app, Tag::Textarea);
	let password = field(&mut app, Tag::Input);
	app.ui.set_attr(password, "type", "password");
	let readonly = field(&mut app, Tag::Input);
	app.ui.set_attr(readonly, "readonly", "");
	let disabled = field(&mut app, Tag::Input);
	app.ui.set_attr(disabled, "disabled", "");
	let hidden = field(&mut app, Tag::Textarea);
	app.ui.set_style(hidden, "pointer-events:none");
	let div = field(&mut app, Tag::Div);
	app.ui.update(0.0);
	let takes: Vec<bool> = [plain, area, password, readonly, disabled, hidden, div]
		.map(|node| app.ui.takes_handwriting(node))
		.to_vec();
	assert_eq!(takes, [true, true, false, false, false, false, false]);
}

#[test]
fn the_pencil_finds_only_fields_showing_under_it() {
	let mut app = app(
		"input{width:100px;height:20px}.cover{position:absolute;left:0;top:20px;width:100px;height:\
		 20px}",
	);
	let top = field(&mut app, Tag::Input);
	let covered = field(&mut app, Tag::Input);
	let bottom = field(&mut app, Tag::Input);
	let cover = field(&mut app, Tag::Div);
	app.ui.add_class(cover, "cover");
	app.ui.update(0.0);
	let found = |app: &App, rect: gfx::Rect| app.ui.handwriting_fields(rect);
	let all = found(&app, gfx::Rect::new(0.0, 0.0, 100.0, 60.0));
	assert!(all.iter().all(|&(node, _)| node != covered), "a cover hides the field under it");
	assert!(all.contains(&(top, gfx::Rect::new(0.0, 0.0, 100.0, 20.0))));
	assert!(all.iter().any(|&(node, _)| node == bottom));
	assert_eq!(found(&app, gfx::Rect::new(10.0, 45.0, 10.0, 10.0)).len(), 1, "the bottom field");
	assert!(found(&app, gfx::Rect::new(200.0, 0.0, 10.0, 10.0)).is_empty());
}

#[test]
fn the_text_system_selects_the_range_it_types_over() {
	let mut app = app("");
	let input = field(&mut app, Tag::Input);
	assert!(!send(&mut app, select(0, 0)), "no field focused");
	app.ui.set_input_value(input, "hé wörld");
	app.ui.focus(input);
	app.ui.update(0.0);
	assert!(send(&mut app, select(4, 1)));
	assert_eq!(selection(&app, input), (4, 1), "the direction holds");
	send(&mut app, InputEvent::Text(String::new()));
	assert_eq!(app.ui.input_value(input), "hwörld", "scratched out");
	send(&mut app, select(3, 99));
	assert_eq!(selection(&app, input), (2, 7), "clamped to character boundaries");
}

#[test]
fn writing_in_a_field_focuses_it_with_the_caret_at_the_pencil() {
	let mut app = app("input{width:100px;height:20px}");
	let first = field(&mut app, Tag::Input);
	let second = field(&mut app, Tag::Input);
	let readonly = field(&mut app, Tag::Input);
	app.ui.set_attr(readonly, "readonly", "");
	app.ui.set_input_value(second, "hello");
	app.ui.focus(first);
	app.ui.update(0.0);
	let stops = app.ui.field_lines(second).remove(0).stops;
	let (x, y) = (stops[2].1 + 1.0, 30.0);
	assert!(send(&mut app, InputEvent::FocusField { node: second, x, y }));
	assert_eq!(app.ui.focused(), Some(second));
	assert_eq!(selection(&app, second), (2, 2), "the caret where writing began");
	assert!(app.ui.input.caret.is_some(), "text input on for the text that follows");
	send(&mut app, InputEvent::FocusField { node: second, x: 0.0, y });
	assert_eq!(selection(&app, second), (2, 2), "a focused field keeps its caret");
	assert!(!send(&mut app, InputEvent::FocusField { node: readonly, x: 0.0, y: 50.0 }));
	assert_eq!(app.ui.focused(), Some(second));
}
