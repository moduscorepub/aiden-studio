//! The old editor's keys, input rules and pointer behaviors, driven through
//! the host's input path (key presses, the text system's commands, pointer
//! events) and checked against the Markdown they leave and where the
//! selection lands (source offsets).

use aiden_code::OpenTarget;
use aiden_ui::{EditCommand, InputEvent, Key, Modifiers, Pointer, PointerButton};

use super::{App, app, frame, goto};

/// A frame 1.5 s after the last (each step its own undo group).
fn next(app: &mut App) {
	let now = app.ui.now + 1500.0;
	frame(app, now);
}

/// Modifiers: ⌘, ⇧, ⌥.
const fn mods(meta: bool, shift: bool, alt: bool) -> Modifiers {
	Modifiers { primary: meta, shift, alt, secondary: false, alt_right: false }
}

/// Presses `key` with `mods`.
fn chord(app: &mut App, key: Key, mods: Modifiers) {
	let physical = Default::default();
	app.send(InputEvent::KeyDown { key, mods, repeat: false, physical });
	app.send(InputEvent::KeyUp { key, mods, physical });
	next(app);
}

/// The text system's command `c` (arrows, deletions, Esc).
fn cmd(app: &mut App, c: EditCommand) {
	app.send(InputEvent::Command(c));
	next(app);
}

/// Types `s` a character at a time (⏎ for `\n`), as a keyboard does.
fn typed(app: &mut App, s: &str) {
	for ch in s.chars() {
		if ch == '\n' {
			app.key(Key::Enter);
		} else {
			app.type_text(&ch.to_string());
		}
		next(app);
	}
}

/// `s` without its final line breaks (whether the writer ends a document
/// it grew with one is not what these tests check).
fn body(s: &str) -> &str {
	s.trim_end_matches('\n')
}

/// Selects source offsets `anchor..head`.
fn select(app: &mut App, anchor: usize, head: usize) {
	app.with(|md, ui, _| md.select(ui, anchor, head));
	next(app);
}

/// The selection as source offsets.
fn sel(app: &mut App) -> (usize, usize) {
	let s = app.md().selection();
	(s.anchor, s.head)
}

/// Clicks `clicks` times at source offset `at` with `mods`.
fn click_at(app: &mut App, at: usize, clicks: u32, mods: Modifiers) {
	let (x, y) = app.with(|md, ui, _| {
		let pos = md.editor.pos_of(at);
		let r = md.editor.coords_at_pos(ui, pos, 1).expect("on screen");
		(r.x + 1.0, r.y + r.h / 2.0)
	});
	let (pointer, button) = (Pointer::MOUSE, PointerButton::Primary);
	app.send(InputEvent::PointerDown { x, y, button, clicks, pointer, mods });
	app.send(InputEvent::PointerUp { x, y, button, pointer, mods });
	next(app);
}

#[test]
fn every_shown_syntax_makes_its_block_and_backspace_gives_it_back() {
	// (typed, the Markdown after typing `y`, the Markdown after ⌫ instead)
	let rules: &[(&str, &str, &str)] = &[
		("# ", "# y", "\\# "),
		("###### ", "###### y", "\\###### "),
		("- ", "- y", "\\- "),
		("* ", "* y", "\\* "),
		("+ ", "+ y", "\\+ "),
		("1. ", "1. y", "1\\. "),
		("1) ", "1) y", "1\\) "),
		("[ ] ", "- [ ] y", "[ \\] "),
		("[x] ", "- [x] y", "[x\\] "),
		("- [ ] ", "- [ ] y", "- [ \\] "),
		("> ", "> y", "\\> "),
		("> [!NOTE] ", "> [!NOTE]\n> y", "> [!NOTE\\] "),
		("> [!TIP] ", "> [!TIP]\n> y", "> [!TIP\\] "),
		("> [!IMPORTANT] ", "> [!IMPORTANT]\n> y", "> [!IMPORTANT\\] "),
		("> [!WARNING] ", "> [!WARNING]\n> y", "> [!WARNING\\] "),
		("> [!CAUTION] ", "> [!CAUTION]\n> y", "> [!CAUTION\\] "),
		("```rust ", "```rust\ny\n```", "\\`\\`\\`rust "),
		("```rust\n", "```rust\ny\n```", "\\`\\`\\`rust\n"),
		("$$\nx\n$$", "$$\nx\n$$\n\ny", "\\$\\$\n\nx\n\n\\$\\$"),
		("---", "---\n\ny", "\\---"),
		("![alt](src)", "![alt](src)y", "![alt\\](src)"),
		("| a | b |\n", "| a | b |\n| --- | --- |\n| y |  |", "| a | b |\n"),
		("**x**", "**x**y", "\\*\\*x\\*\\*"),
		("*x*", "*x*y", "\\*x\\*"),
		("_x_", "*x*y", "\\_x\\_"),
		("~~x~~", "~~x~~y", "\\~\\~x\\~\\~"),
		("`x`", "`x`y", "\\`x\\`"),
		("$$x$$", "$x$y", "\\$\\$x\\$\\$"),
	];
	for &(syntax, made, back) in rules {
		let mut a = app("");
		typed(&mut a, syntax);
		typed(&mut a, "y");
		assert_eq!(body(&a.text()), made, "{syntax:?} then `y`");
		let mut b = app("");
		typed(&mut b, syntax);
		b.key(Key::Backspace);
		next(&mut b);
		assert_eq!(body(&b.text()), body(back), "{syntax:?} then ⌫");
	}
}

#[test]
fn mark_chords_and_wrapping_characters_format_the_selection() {
	let text = "one two three\n";
	for (key, m, made) in [
		(Key::Char('b'), mods(true, false, false), "one **two** three\n"),
		(Key::Char('i'), mods(true, false, false), "one *two* three\n"),
		(Key::Char('x'), mods(true, true, false), "one ~~two~~ three\n"),
	] {
		let mut a = app(text);
		select(&mut a, 4, 7);
		chord(&mut a, key, m);
		assert_eq!(a.text(), made, "{key:?}");
		chord(&mut a, key, m);
		assert_eq!(a.text(), text, "{key:?} again unwraps");
	}
	for (ch, made) in [
		("`", "one `two` three\n"),
		("*", "one *two* three\n"),
		("_", "one *two* three\n"),
		("~", "one ~~two~~ three\n"),
	] {
		let mut a = app(text);
		select(&mut a, 4, 7);
		typed(&mut a, ch);
		assert_eq!(a.text(), made, "{ch} over a selection");
	}
}

#[test]
fn enter_tab_and_backspace_shape_blocks() {
	let table = "| a | b |\n| - | - |\n| c | d |\n";
	// (text, caret, steps, the Markdown after)
	type Step = fn(&mut App);
	let cases: &[(&str, usize, &[Step], &str)] = &[
		("- one\n", 5, &[|a| typed(a, "\nx")], "- one\n- x\n"),
		("- one\n", 5, &[|a| typed(a, "\n\nx")], "- one\n\nx"),
		("- one\n- two\n", 11, &[|a| a.key(Key::Tab)], "- one\n  - two\n"),
		(
			"- one\n  - two\n",
			13,
			&[|a| chord(a, Key::Tab, mods(false, true, false))],
			"- one\n- two\n",
		),
		(
			"one\n",
			3,
			&[|a| chord(a, Key::Enter, mods(false, true, false)), |a| typed(a, "x")],
			"one\\\nx\n",
		),
		(
			table,
			23,
			&[|a| a.key(Key::Tab), |a| typed(a, "x")],
			"| a | b |\n| --- | --- |\n| c | x |\n",
		),
		(
			table,
			27,
			&[|a| a.key(Key::Tab), |a| typed(a, "x")],
			"| a | b |\n| --- | --- |\n| c | d |\n| x |  |\n",
		),
		(table, 3, &[|a| typed(a, "\nx")], "| a | b |\n| --- | --- |\n| cx | d |\n"),
		("# Head\n", 2, &[|a| a.key(Key::Backspace)], "Head\n"),
		("one\n\n# Head\n", 7, &[|a| a.key(Key::Backspace)], "one\n\nHead\n"),
		("> quo\n", 2, &[|a| a.key(Key::Backspace)], "quo\n"),
		("- one\n", 2, &[|a| a.key(Key::Backspace)], "one\n"),
		("one\n\ntwo\n", 5, &[|a| a.key(Key::Backspace)], "onetwo\n"),
		("one\n\ntwo\n", 0, &[|a| chord(a, Key::Down, mods(false, false, true))], "two\n\none\n"),
		("one\n\ntwo\n", 5, &[|a| chord(a, Key::Up, mods(false, false, true))], "two\n\none\n"),
	];
	for &(text, at, steps, made) in cases {
		let mut a = app(text);
		goto(&mut a, at);
		next(&mut a);
		for step in steps {
			step(&mut a);
			next(&mut a);
		}
		assert_eq!(body(&a.text()), body(made), "{text:?} at {at}");
	}
}

#[test]
fn arrows_move_over_visible_text_and_words_lines_and_ends() {
	let f = false;
	let cases: &[(&str, usize, EditCommand, (usize, usize))] = &[
		// Hidden syntax is never a stop.
		("a **bold** b\n", 1, EditCommand::MoveRight { extend: f }, (2, 2)),
		("a **bold** b\n", 2, EditCommand::MoveRight { extend: f }, (5, 5)),
		("a **bold** b\n", 4, EditCommand::MoveLeft { extend: f }, (1, 1)),
		// → onto an image atom selects it.
		("a ![alt](src) b\n", 2, EditCommand::MoveRight { extend: f }, (2, 13)),
		("one two three\n", 0, EditCommand::MoveWordRight { extend: f }, (3, 3)),
		("one two three\n", 13, EditCommand::MoveWordLeft { extend: f }, (8, 8)),
		("one two three\n", 7, EditCommand::MoveLineStart { extend: f }, (0, 0)),
		("one two three\n", 3, EditCommand::MoveLineEnd { extend: f }, (13, 13)),
		("one two three\n", 3, EditCommand::MoveLineEnd { extend: true }, (3, 13)),
		("one\n\ntwo\n", 7, EditCommand::MoveDocStart { extend: f }, (0, 0)),
		("one\n\ntwo\n", 0, EditCommand::MoveDocEnd { extend: f }, (8, 8)),
		("one\n\ntwo\n", 1, EditCommand::MoveDown { extend: f }, (6, 6)),
		("one\n\ntwo\n", 6, EditCommand::MoveUp { extend: f }, (1, 1)),
		("one\n\ntwo\n", 2, EditCommand::SelectAll, (0, 8)),
	];
	for &(text, at, c, want) in cases {
		let mut a = app(text);
		goto(&mut a, at);
		cmd(&mut a, c);
		assert_eq!(sel(&mut a), want, "{c:?} at {at} in {text:?}");
	}
	let deletions: &[(usize, EditCommand, &str)] = &[
		(0, EditCommand::DeleteForward, "ne two three\n"),
		(7, EditCommand::DeleteWordBackward, "one  three\n"),
		(4, EditCommand::DeleteToLineEnd, "one \n"),
	];
	for &(at, c, made) in deletions {
		let mut a = app("one two three\n");
		goto(&mut a, at);
		cmd(&mut a, c);
		assert_eq!(a.text(), made, "{c:?} at {at}");
	}
}

#[test]
fn clicks_place_select_extend_and_focus() {
	let none = Modifiers::default();
	let mut a = app("one two three\n\nnext\n");
	click_at(&mut a, 5, 2, none);
	assert_eq!(sel(&mut a), (4, 7), "a double click selects the word");
	click_at(&mut a, 1, 1, none);
	click_at(&mut a, 10, 1, mods(false, true, false));
	assert_eq!(sel(&mut a), (1, 10), "⇧-click extends");
	let root = a.md().editor.root();
	a.ui.blur();
	click_at(&mut a, 2, 1, none);
	assert_eq!(a.ui.focused(), Some(root), "a click focuses the editor");
	assert_eq!(sel(&mut a), (2, 2));
}

#[test]
fn links_open_on_command_click_or_any_click_while_read_only() {
	let text = "see [docs](other.md) and [web](https://x.dev) and [h](#head)\n\n# Head\n";
	let mut a = app(text);
	let at = |s: &str| text.find(s).expect("a link") + 1;
	click_at(&mut a, at("docs"), 1, Modifiers::default());
	assert!(a.opened().is_empty(), "a plain click edits");
	for s in ["docs", "web", "[h]"] {
		click_at(&mut a, at(s), 1, mods(true, false, false));
	}
	assert_eq!(a.opened(), [
		OpenTarget::Path {
			path:     "other.md".into(),
			line:     None,
			col:      None,
			fragment: None,
		},
		OpenTarget::Url("https://x.dev".into()),
		OpenTarget::Anchor("head".into()),
	]);
	// `#head` scrolls to the heading and puts the caret there.
	assert!(a.with(|md, ui, doc| md.goto_anchor(ui, doc, "head")));
	assert_eq!(sel(&mut a).1, text.find("Head").expect("the heading"));
	let mut ro = app("see [docs](other.md)\n");
	ro.with(|md, ui, _| md.set_editable(ui, false));
	click_at(&mut ro, 6, 1, Modifiers::default());
	assert_eq!(ro.opened().len(), 1, "read-only: any click opens");
}

#[test]
fn a_task_box_toggles_with_a_one_byte_edit() {
	let mut a = app("- [ ] open\n- [x] done\n");
	let root = a.md().editor.root();
	let mut boxes = Vec::new();
	let mut stack = vec![root];
	while let Some(n) = stack.pop() {
		if a.ui.has_class(n, "cb") {
			boxes.push(n);
		}
		stack.extend(a.ui.children(n).iter().rev().copied());
	}
	assert_eq!(boxes.len(), 2);
	let edited = a.edited();
	let r = a.ui.rect_now(boxes[0]).raw();
	a.click(r.x + r.w / 2.0, r.y + r.h / 2.0);
	next(&mut a);
	assert_eq!(a.text(), "- [x] open\n- [x] done\n");
	assert_eq!(a.edited(), edited + 1, "one edit");
}

#[test]
fn untouched_syntax_keeps_its_bytes_through_edits_elsewhere() {
	let text = "Title\n=====\n\nA &amp; B \\* c, <b>raw</b>\n\nedit\n";
	let mut a = app(text);
	goto(&mut a, 2);
	next(&mut a);
	assert_eq!(a.md().summary(), "Heading 1 · Ln 1, Col 3", "a setext heading");
	goto(&mut a, text.len() - 1);
	typed(&mut a, "x");
	assert_eq!(a.text(), text.replace("edit\n", "editx\n"));
}
