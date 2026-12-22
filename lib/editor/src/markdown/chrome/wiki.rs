//! The wikilink palette: `[[` typed in prose lists the Markdown notes the
//! host found around the document, best match first for what follows the
//! brackets (kit's `fuzzy` over each note's name, then its path), and once
//! a name is typed that no note has, a row linking a new note by it (the
//! host offers to create it when the link is opened).
//!
//! Only hosts whose [`EditorPolicy::wiki_links`] is on get it. Each time
//! the palette opens, the host is asked for the notes
//! ([`EditorAction::WikiNotes`](crate::host::EditorAction::WikiNotes)) and
//! answers, as often as it learns more, with
//! [`MarkdownEditor::set_wiki_notes`](super::super::MarkdownEditor::set_wiki_notes):
//! paths relative to the document's folder, `/`-separated. Until the first
//! answer the palette says it is looking.
//!
//! The editor owns the trigger as for the slash palette (`super::slash`):
//! the palette follows it, closes when the brackets are closed (`]` in the
//! query), and steers with ↑ ↓ `PageUp` `PageDown` `Home` `End`; ⏎ or Tab
//! replace `[[query` (and a `]]` right after it) with `[[name]]`, the
//! caret after it. A note's name is its file name without the extension,
//! or its path without it when another note has that name too.
//!
//! It is the slash palette's glass and list (`div.pop.mde-slash.mde-wiki`),
//! placed by [`slash::fit`].

use std::{ops::Range, rc::Rc};

use aiden_icons::Icon;
use aiden_kit::{Completion, CompletionHover, CompletionPointer, ListboxReveal, ListboxRow};
use aiden_markdown::edit::{EditorEvent, TriggerRange, commands::Cx, state::Selection};
use aiden_math::Vec2;
use aiden_textbuf::fuzzy::fuzzy;
use aiden_ui::{
	Document, Event, EventKind, Key, KeyPress, NodeId, PointerButton, Tag,
	gfx::Rect,
	top_layer::{InputTrap, LayerTier},
};

use super::{
	super::{
		MarkdownEditor, hooks,
		input::{report, with},
	},
	place, slash,
};
use crate::host::EditorPolicy;

/// The most notes listed at once.
const MAX_ROWS: usize = 50;

/// The wikilink palette's state ([`super::Chrome::wiki`]).
#[derive(Default)]
pub(in crate::markdown) struct Wiki {
	/// The notes the host found (paths relative to the document's folder);
	/// `None` until it first answers.
	notes: Option<Rc<[String]>>,
	/// The palette opened since the host was last asked for the notes.
	ask:   bool,
	/// The open palette.
	open:  Option<Open>,
}

/// An open palette.
struct Open {
	/// The `[[query` range a choice replaces.
	range:   TriggerRange,
	/// What was typed after the `[[`.
	query:   String,
	/// `div.pop.mde-slash.mde-wiki`, the glass.
	pop:     NodeId,
	/// The list inside, the scroller.
	list:    NodeId,
	/// The rows shown, best first.
	shown:   Vec<Choice>,
	/// Their elements.
	rows:    Vec<NodeId>,
	/// The highlighted row.
	index:   usize,
	/// Where the pointer last moved over the palette (viewport px).
	pointer: Option<Vec2>,
	/// The caret and pane rects it was last placed for.
	placed:  Option<(Rect, Rect)>,
}

/// What a row links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
	/// Note `i` of [`Wiki::notes`].
	Note(usize),
	/// A new note named as typed.
	New,
}

impl Wiki {
	/// Whether the host should be asked for the notes (once per opening).
	pub(in crate::markdown) const fn take_ask(&mut self) -> bool {
		std::mem::replace(&mut self.ask, false)
	}
}

/// A wiki trigger event opens, re-filters or closes the palette.
pub(super) fn event(ed: &mut MarkdownEditor, ui: &mut Document, ev: &EditorEvent) -> bool {
	match ev {
		EditorEvent::Trigger { id, range, query } if id == "wiki" => {
			let Some(live) = range.resolve(&ed.editor) else {
				return true;
			};
			let on = ui
				.context::<EditorPolicy>(ed.root)
				.is_some_and(|p| p.wiki_links);
			if !on || query.contains(']') || slash::in_code(ed, live.start) {
				close(ed, ui);
			} else {
				show(ed, ui, *range, query);
			}
			true
		},
		EditorEvent::TriggerExit { id } if id == "wiki" => {
			close(ed, ui);
			true
		},
		_ => false,
	}
}

/// The host's notes (paths relative to the document's folder); an open
/// palette lists them at once.
pub(in crate::markdown) fn set_notes(
	ed: &mut MarkdownEditor,
	ui: &mut Document,
	notes: Rc<[String]>,
) {
	ed.chrome.wiki.notes = Some(notes);
	let Wiki { notes, open, .. } = &mut ed.chrome.wiki;
	if let Some(open) = open {
		fill(ui, open, notes.as_deref());
	}
}

/// A key press while the palette is open: the moves, ⏎ and Tab. Esc is
/// the editor's (it dismisses the trigger, which closes the palette).
/// Whether it took the key.
pub(super) fn key(ed: &mut MarkdownEditor, ui: &mut Document, press: &KeyPress) -> bool {
	let Some(open) = &ed.chrome.wiki.open else {
		return false;
	};
	let m = press.mods;
	if m.shift || m.secondary || m.alt || m.primary {
		return false;
	}
	let (n, index) = (open.shown.len(), open.index);
	let step = page(ui, open);
	let to = match press.key {
		Key::Up => index.saturating_sub(1),
		Key::Down => index + 1,
		Key::PageUp => index.saturating_sub(step),
		Key::PageDown => index + step,
		Key::Home => 0,
		Key::End => n.saturating_sub(1),
		// Nothing listed: the key is the editor's.
		Key::Enter | Key::Tab => return n > 0 && choose(ed, ui),
		_ => return false,
	};
	if n > 0
		&& let Some(open) = ed.chrome.wiki.open.as_mut()
	{
		highlight(ui, open, to.min(n - 1), true);
	}
	true
}

/// How many rows `PageUp` and `PageDown` move: the rows that fit in the list
/// less one (at least one).
fn page(ui: &Document, open: &Open) -> usize {
	let Some(&row) = open.rows.first() else {
		return 1;
	};
	let row_h = ui.box_size(row).h;
	if row_h <= 0.0 {
		return 1;
	}
	((ui.box_size(open.list).h / row_h).floor() as usize)
		.saturating_sub(1)
		.max(1)
}

/// Opens the palette for `range` and `query`, or re-filters the open one.
fn show(ed: &mut MarkdownEditor, ui: &mut Document, range: TriggerRange, query: &str) {
	let Wiki { notes, ask, open } = &mut ed.chrome.wiki;
	if let Some(open) = open {
		open.range = range;
		if open.query != query {
			query.clone_into(&mut open.query);
			fill(ui, open, notes.as_deref());
		}
		return;
	}
	let _span = tracing::debug_span!("md_wiki_open", query).entered();
	let pop = ui.create(Tag::Div);
	ui.add_class(pop, "pop");
	ui.add_class(pop, "mde-slash");
	ui.add_class(pop, "mde-wiki");
	ui.append(ed.col, pop);
	let root = ed.root;
	ui.on_event(pop, EventKind::PointerDown, move |ui, ev| pointer_down(ui, root, ev));
	ui.on_event(pop, EventKind::PointerMove, move |ui, ev| pointer_move(ui, root, ev));
	ui.on_event(pop, EventKind::Wheel, move |ui, ev| wheel(ui, root, ev));
	let mut new = Open {
		range,
		query: query.to_owned(),
		pop,
		list: pop,
		shown: Vec::new(),
		rows: Vec::new(),
		index: 0,
		pointer: None,
		placed: None,
	};
	fill(ui, &mut new, notes.as_deref());
	*open = Some(new);
	*ask = true;
	light_dismiss(ui, root, pop);
}

/// Input outside the editor (`root`) and palette `pop` closes the palette
/// and dismisses the trigger; a press in the document moves the caret,
/// which the editor answers.
fn light_dismiss(ui: &mut Document, root: NodeId, pop: NodeId) {
	ui.show_top_layer(pop, LayerTier::Popover, InputTrap::None);
	ui.set_layer_light_dismiss(pop, Some(root));
	ui.on_event(pop, EventKind::Dismiss, move |ui, ev| {
		if ev.target != pop {
			return;
		}
		ev.prevent();
		let mut out = Vec::new();
		let _ = with(ui, root, |ed, ui, doc| {
			if ed.chrome.wiki.open.is_none() {
				return;
			}
			close(ed, ui);
			let hooks = hooks(ui, root);
			let esc = KeyPress::new(Key::Escape, aiden_ui::Modifiers::default());
			ed.editor.key_down(ui, &esc, &mut ed.kit.views(&hooks));
			ed.drain(ui, doc, &mut out);
		});
		report(ui, root, out);
	});
}

/// A note's name: its file name without the extension.
fn stem(path: &str) -> &str {
	let name = path.rsplit('/').next().unwrap_or(path);
	name
		.rsplit_once('.')
		.map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}

/// `path` without its file name's extension.
fn without_ext(path: &str) -> &str {
	&path[..path.len() - (path.rsplit('/').next().unwrap_or(path).len() - stem(path).len())]
}

/// The folder a note is in (`""` beside the document).
fn folder(path: &str) -> &str {
	path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What a link to note `i` is written with: its name, or its path without
/// the extension when another note has that name.
fn link_of(notes: &[String], i: usize) -> String {
	let name = stem(&notes[i]);
	let shared = notes
		.iter()
		.enumerate()
		.any(|(k, other)| k != i && stem(other).eq_ignore_ascii_case(name));
	if shared { without_ext(&notes[i]) } else { name }.to_owned()
}

/// The rows for `query`: every note (in the host's order, nearest first)
/// while it is blank, else the matching ones best first, then a new note
/// named `query` when no note is.
fn matching(notes: &[String], query: &str) -> Vec<Choice> {
	let q = query.trim();
	if q.is_empty() {
		return (0..notes.len().min(MAX_ROWS)).map(Choice::Note).collect();
	}
	let mut ranked: Vec<(f64, usize)> = notes
		.iter()
		.enumerate()
		.filter_map(|(i, path)| {
			let on_name = fuzzy(q, stem(path)).map_or(0.0, |m| m.score * 2.0);
			let on_path = fuzzy(q, path).map_or(0.0, |m| m.score);
			let score = on_name.max(on_path);
			(score > 0.0).then_some((score, i))
		})
		.collect();
	ranked.sort_by(|a, b| {
		b.0.total_cmp(&a.0)
			.then_with(|| notes[a.1].len().cmp(&notes[b.1].len()))
	});
	let mut out: Vec<Choice> = ranked
		.into_iter()
		.take(MAX_ROWS)
		.map(|(_, i)| Choice::Note(i))
		.collect();
	let named = notes
		.iter()
		.any(|p| stem(p).eq_ignore_ascii_case(q) || without_ext(p).eq_ignore_ascii_case(q));
	if !named {
		out.push(Choice::New);
	}
	out
}

/// Fills the palette with the rows for its query, resetting the highlight;
/// `notes` is `None` until the host answers.
fn fill(ui: &mut Document, open: &mut Open, notes: Option<&[String]>) {
	if let Some(completion) = ui.take_state::<Completion>(open.pop) {
		completion.remove(ui);
	}
	open.shown = notes.map_or_else(Vec::new, |notes| matching(notes, &open.query));
	open.placed = None;
	open.index = 0;
	open.pointer = None;
	let rows: Vec<ListboxRow> = open
		.shown
		.iter()
		.enumerate()
		.map(|(k, &choice)| match (choice, notes) {
			(Choice::Note(i), Some(notes)) => ListboxRow {
				icon: Some(Icon::File.any()),
				label: stem(&notes[i]).to_owned(),
				detail: folder(&notes[i]).to_owned(),
				key: Some(k as u64),
				..ListboxRow::default()
			},
			_ => ListboxRow {
				icon: Some(Icon::Plus.any()),
				label: open.query.trim().to_owned(),
				detail: aiden_i18n::tr!("markdown_wiki.new_note").into_owned(),
				key: Some(k as u64),
				..ListboxRow::default()
			},
		})
		.collect();
	let label = aiden_i18n::tr!("markdown_wiki.link_note");
	let completion = Completion::mount_in(
		ui,
		open.pop,
		"mde-slash-completion",
		&label,
		&rows,
		MAX_ROWS + 1,
		// The palette's own pointer handlers highlight and choose.
		CompletionPointer::Host,
		CompletionHover::Ignore,
	);
	let list = completion.status_slot();
	ui.add_class(list, "mde-slash-list");
	open.list = list;
	open.rows.clear();
	for (k, data) in rows.into_iter().enumerate() {
		let row = completion
			.row(ui, k)
			.expect("completion mounted every row")
			.root;
		ui.add_class(row, "mi");
		ui.set_attr(row, "aria-label", data.label);
		open.rows.push(row);
	}
	if open.shown.is_empty() {
		let none = ui.create(Tag::Div);
		ui.add_class(none, "mde-slash-none");
		ui.set_attr(none, "role", "presentation");
		let text = if notes.is_some() {
			aiden_i18n::tr!("markdown_wiki.no_notes")
		} else {
			aiden_i18n::tr!("markdown_wiki.finding")
		};
		ui.append_text(none, &text);
		ui.append(list, none);
	}
	ui.set_state(open.pop, completion);
	highlight(ui, open, 0, false);
}

/// Highlights row `index`; `reveal`: scrolls the list as little as it
/// takes to show it whole.
fn highlight(ui: &mut Document, open: &mut Open, index: usize, reveal: bool) {
	open.index = index;
	if let Some(completion) = ui.state::<Completion>(open.pop).copied() {
		completion.select(ui, index, ListboxReveal::None);
	}
	for (k, &row) in open.rows.iter().enumerate() {
		ui.toggle_class(row, "on", k == index);
	}
	if !reveal {
		return;
	}
	if index == 0 {
		ui.set_scroll(open.list, 0.0, 0.0);
	} else if let Some(&row) = open.rows.get(index) {
		slash::scroll_to_show(ui, open.list, row);
	}
}

/// After layout, follow the `[[` and fit the list inside the pane.
pub(in crate::markdown) fn follow(ed: &mut MarkdownEditor, ui: &mut Document) {
	let Some(open) = &ed.chrome.wiki.open else {
		return;
	};
	let Some(range) = open.range.resolve(&ed.editor) else {
		return;
	};
	let Some(anchor) = ed.editor.coords_at_pos(ui, range.start, 1) else {
		return;
	};
	let pane = place::pane(ui, ed.root);
	if open.placed == Some((anchor, pane)) {
		return;
	}
	let (pop, list) = (open.pop, open.list);
	slash::fit(ed, ui, anchor, pane, pop, list);
	if let Some(open) = &mut ed.chrome.wiki.open {
		open.placed = Some((anchor, pane));
		if let Some(&row) = open.rows.get(open.index)
			&& open.index > 0
		{
			ui.after_layout(row, move |ui| slash::scroll_to_show(ui, list, row));
		}
	}
}

/// Closes the palette.
fn close(ed: &mut MarkdownEditor, ui: &mut Document) {
	if let Some(open) = ed.chrome.wiki.open.take() {
		ui.hide_top_layer(open.pop);
		if let Some(completion) = ui.take_state::<Completion>(open.pop) {
			completion.remove(ui);
		}
		ui.remove(open.pop);
	}
}

/// Links the highlighted row: one run replaces the `[[query` range (and a
/// `]]` right after it) with the link. Whether it ran.
fn choose(ed: &mut MarkdownEditor, ui: &mut Document) -> bool {
	let Wiki { notes, open, .. } = &ed.chrome.wiki;
	let Some(open) = open else {
		return false;
	};
	let link = match (open.shown.get(open.index), notes) {
		(Some(Choice::Note(i)), Some(notes)) => link_of(notes, *i),
		(Some(Choice::New), _) => open.query.trim().to_owned(),
		_ => return false,
	};
	let Some(range) = open.range.resolve(&ed.editor) else {
		close(ed, ui);
		return false;
	};
	let _span = tracing::debug_span!("md_wiki_choose", link = %link).entered();
	close(ed, ui);
	let hooks = hooks(ui, ed.root);
	ed.editor
		.run(ui, insert(range, format!("[[{link}]]")), &mut ed.kit.views(&hooks))
		.is_some()
}

/// Replaces `range` (and a `]]` right after it) with `text`, the caret
/// after it.
fn insert(range: Range<usize>, text: String) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let size = doc.content().size();
		let closed = range.end + 2 <= size
			&& doc.text_between(range.end, range.end + 2, Some("\n"), None) == "]]";
		let end = if closed { range.end + 2 } else { range.end };
		let caret = range.start + text.len();
		cx.apply(|tr| {
			tr.insert_text(&text, Some((range.start, end)));
			tr.set_selection(Selection::cursor_at(caret))
				.scroll_into_view();
			Ok(())
		})
	}
}

/// The row under `target`, if any.
fn row_of(ui: &Document, open: &Open, target: NodeId) -> Option<usize> {
	let row = ui.closest(target, ".mi")?;
	open.rows.iter().position(|&r| r == row)
}

/// A press on the palette: a row is chosen; the press never reaches the
/// document (the caret and focus stay).
fn pointer_down(ui: &mut Document, root: NodeId, ev: &mut Event) {
	ev.prevent();
	ev.stop();
	if ev.button != PointerButton::Primary {
		return;
	}
	let target = ev.target;
	let mut out = Vec::new();
	let _ = with(ui, root, |ed, ui, doc| {
		let Some(open) = ed.chrome.wiki.open.as_mut() else {
			return;
		};
		let Some(k) = row_of(ui, open, target) else {
			return;
		};
		highlight(ui, open, k, false);
		if choose(ed, ui) {
			ed.drain(ui, doc, &mut out);
			ed.dirty = true;
		}
	});
	report(ui, root, out);
}

/// The pointer moved over the palette: the row under it is highlighted,
/// only when the pointer itself moved (not when rows slid under it).
fn pointer_move(ui: &mut Document, root: NodeId, ev: &mut Event) {
	ev.stop();
	let (at, target) = (Vec2::new(ev.x, ev.y), ev.target);
	let _ = with(ui, root, |ed, ui, _| {
		let Some(open) = ed.chrome.wiki.open.as_mut() else {
			return;
		};
		if open.pointer == Some(at) {
			return;
		}
		open.pointer = Some(at);
		if let Some(k) = row_of(ui, open, target)
			&& k != open.index
		{
			highlight(ui, open, k, false);
		}
	});
}

/// A wheel over the palette scrolls its list or nothing: never the
/// document.
fn wheel(ui: &mut Document, root: NodeId, ev: &mut Event) {
	let target = ev.target;
	let scrolls = with(ui, root, |ed, ui, _| {
		ed.chrome.wiki.open.as_ref().is_some_and(|open| {
			ui.max_scroll(open.list)[1] > 0.0 && ui.closest(target, ".mde-slash-list").is_some()
		})
	});
	if scrolls != Some(true) {
		ev.prevent();
	}
	ev.stop();
}

#[cfg(test)]
mod tests {
	use super::{Choice, link_of, matching, stem, without_ext};

	fn notes(paths: &[&str]) -> Vec<String> {
		paths.iter().map(|&p| p.to_owned()).collect()
	}

	#[test]
	fn a_link_names_the_note_and_its_path_only_when_the_name_is_shared() {
		let n = notes(&["ideas.md", "docs/plan.md", "old/Ideas.markdown", "../README.md"]);
		assert_eq!(link_of(&n, 1), "plan");
		assert_eq!(link_of(&n, 0), "ideas");
		assert_eq!(link_of(&n, 2), "old/Ideas");
		assert_eq!(link_of(&n, 3), "README");
		assert_eq!((stem(".notes.md"), without_ext("a.b/c")), (".notes", "a.b/c"));
	}

	#[test]
	fn a_typed_name_no_note_has_offers_a_new_note_last() {
		let n = notes(&["ideas.md", "docs/plan.md"]);
		assert_eq!(matching(&n, ""), [Choice::Note(0), Choice::Note(1)]);
		assert_eq!(matching(&n, "plan"), [Choice::Note(1)]);
		assert_eq!(matching(&n, "Plans").last(), Some(&Choice::New));
		assert_eq!(matching(&n, "docs/plan"), [Choice::Note(1)]);
	}
}
