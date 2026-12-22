//! Find in rendered Markdown: the find bar ([`aiden_code::find::FindBar`],
//! the code view's, with its keys) searches the text the view draws, not the
//! Markdown. Hidden syntax (`**`, link targets, fences) never matches, a
//! soft line break reads as the space it draws, each block is a line and an
//! atom (image, math, HTML) one object character: the text assistive
//! technologies read ([`a11y::document_text`]), remade when the tree
//! changes.
//!
//! The current match becomes the editor's selection, so its source offsets
//! ([`MarkdownEditor::selection`]) carry over to Source mode (⌘E); the
//! overlay marks the matches on screen ([`marks`]). Rendered Markdown has no
//! replace and no go-to.

use std::ops::Range;

use aiden_code::{
	Document,
	find::{FindAction, FindDirection, FindOption, Mode as FindMode},
	keys::Chord,
};
use aiden_markdown::edit::{Node, Selection as TreeSelection};
use aiden_textbuf::{Rope, Selection};
use aiden_ui::{NodeId, gfx};

use super::{
	MarkdownEditor, MarkdownHandle,
	a11y::{self, Window},
	hooks,
	input::with,
};

/// Handles a [`FindAction`] emitted from rendered Markdown's [`FindBar`].
pub(crate) fn on_action(doc: &mut aiden_ui::Document, root: NodeId, action: &FindAction) -> bool {
	match *action {
		FindAction::Changed => changed(doc, root),
		FindAction::Toggle(option) => toggle(doc, root, option),
		FindAction::Step(direction) => step(doc, root, direction == FindDirection::Previous),
		FindAction::Close => close(doc, root),
		_ => return false,
	}
	true
}

/// How far past the viewport's first and last positions the marks scan
/// (bytes of drawn text): a match on the top or bottom line that starts
/// above or ends below them still shows.
const SLACK: usize = 1_024;

/// The text find searches, made from one document tree.
pub struct Haystack {
	/// The tree it was made from.
	doc:  Node,
	/// The drawn text.
	text: Rope,
	/// Its map to document positions.
	map:  Window,
}

/// The haystack of `doc`: `slot`'s, or made anew when `slot` holds
/// another tree's.
fn haystack<'a>(slot: &'a mut Option<Haystack>, doc: &Node) -> &'a Haystack {
	if !slot.as_ref().is_some_and(|h| h.doc.ptr_eq(doc)) {
		let _span = tracing::trace_span!("md_find_text").entered();
		let (text, map) = a11y::document_text(doc);
		*slot = Some(Haystack { doc: doc.clone(), text: Rope::from(text), map });
	}
	slot.as_ref().expect("made above")
}

impl MarkdownEditor {
	/// The selection's ends in the drawn text.
	fn drawn_selection(&mut self) -> Range<usize> {
		let sel = self.editor.state().selection;
		let hay = haystack(&mut self.haystack, &self.editor.state().doc);
		hay.map.at_of(sel.from())..hay.map.at_of(sel.to())
	}

	/// Opens the find bar (⌘F), the selection's drawn text (under 256
	/// bytes, one line) as the query.
	pub(crate) fn open_find(&mut self, ui: &mut aiden_ui::Document, doc: &Document) {
		let r = self.drawn_selection();
		let hay = haystack(&mut self.haystack, &self.editor.state().doc);
		let seed = (!r.is_empty() && r.len() < 256).then(|| hay.text.text(r.clone()).into_owned());
		self.find.set_within(ui, (!r.is_empty()).then_some(r));
		self.find.show(ui, FindMode::Find, false, seed.as_deref());
		self.find_changed(ui, doc);
	}

	/// ⌘E (Use Selection for Find): the selection's drawn text (or the
	/// word at the caret) becomes the query; the text keeps focus.
	pub(crate) fn use_selection_for_find(&mut self, ui: &mut aiden_ui::Document, doc: &Document) {
		let r = self.drawn_selection();
		let hay = haystack(&mut self.haystack, &self.editor.state().doc);
		let word = aiden_code::select::word_of(&hay.text, Selection::new(r.start, r.end));
		if word.is_empty() {
			return;
		}
		let text = hay.text.text(word.range()).into_owned();
		self.find.set_within(ui, (!r.is_empty()).then_some(r));
		self.find.show(ui, FindMode::Find, false, Some(&text));
		self.focus(ui);
		self.find_changed(ui, doc);
	}

	/// The query or an option changed: a new search, and the first match
	/// at or after the selection becomes current and selected.
	pub(crate) fn find_changed(&mut self, ui: &mut aiden_ui::Document, doc: &Document) {
		let from = self.drawn_selection().start;
		let hay = haystack(&mut self.haystack, &self.editor.state().doc);
		match self.find.search(ui, &hay.text, from, doc.waker().clone()) {
			Some(r) => self.select_match(ui, r),
			None => self.dirty = true,
		}
	}

	/// ⌘G / ⇧⌘G: the next or previous match (wrapping) becomes current and
	/// selected.
	pub(crate) fn find_step(&mut self, ui: &mut aiden_ui::Document, doc: &Document, back: bool) {
		if self.find.is_stale() {
			self.find_changed(ui, doc);
		}
		let r = self.drawn_selection();
		let from = if back {
			r.start
		} else {
			r.end.max(r.start + usize::from(r.is_empty()))
		};
		let hay = haystack(&mut self.haystack, &self.editor.state().doc);
		if let Some(m) = self.find.find_next(&hay.text, from, back) {
			self.select_match(ui, m);
		}
	}

	/// Closes the find bar (its marks fade); focus returns to the text.
	pub(crate) fn close_find(&mut self, ui: &mut aiden_ui::Document) {
		self.find.hide(ui);
		self.focus(ui);
		self.dirty = true;
	}

	/// Selects match `r` (drawn text offsets), scrolled into view, and
	/// moves the bar off it.
	fn select_match(&mut self, ui: &mut aiden_ui::Document, r: Range<usize>) {
		let Some(hay) = &self.haystack else {
			return;
		};
		let (Some(a), Some(h)) = (hay.map.pos_at(r.start), hay.map.pos_at(r.end)) else {
			return;
		};
		let state = self.editor.state();
		let mut tr = state.tr();
		tr.set_selection(TreeSelection::between(&state.doc, a, h, None));
		tr.scroll_into_view();
		let hooks = hooks(ui, self.root);
		self.editor.dispatch(ui, tr, &mut self.kit.views(&hooks));
		self.settle(ui);
		self.dirty = true;
		self.epoch = ui.now;
	}
}

/// The find marks on screen into `out` (column px, `col` the column's
/// viewport rect), each with whether it is the current match; none while
/// the bar shows no marks.
pub(super) fn marks(
	ed: &mut MarkdownEditor,
	ui: &mut aiden_ui::Document,
	col: gfx::Rect,
	out: &mut Vec<(gfx::Rect, bool)>,
) {
	out.clear();
	if !ed.find.marks_shown() {
		return;
	}
	let view = ui.rect_now(ed.root).raw();
	let column = ui.rect_now(ed.editor.root()).raw();
	let size = ed.editor.state().doc.content().size();
	let x = column.x + 1.0;
	let first = ed
		.editor
		.view()
		.pos_at_coords(ui, x, view.y.max(column.y) + 1.0)
		.map_or_default(|p| p.pos);
	let last = ed
		.editor
		.view()
		.pos_at_coords(ui, x, (view.y + view.h).min(column.y + column.h) - 1.0)
		.map_or(size, |p| p.pos)
		.max(first);
	let hay = haystack(&mut ed.haystack, &ed.editor.state().doc);
	let lo = hay.map.at_of(first).saturating_sub(SLACK);
	let hi = (hay.map.at_of(last) + SLACK).min(hay.text.len());
	ed.find.scan(&hay.text, lo..hi);
	let current = ed.find.current();
	let mut at = None;
	let mut rects = Vec::new();
	for m in ed.find.visible() {
		let (Some(a), Some(b)) = (hay.map.pos_at(m.start), hay.map.pos_at(m.end)) else {
			continue;
		};
		rects.clear();
		ed.editor.view().selection_rects(ui, a, b, &mut rects);
		let is_current = current.as_ref() == Some(m);
		if is_current {
			at = rects.iter().copied().reduce(|all, r| all.union(&r));
		}
		out.extend(rects.iter().map(|r| (*r - col.origin(), is_current)));
	}
	ed.find.avoid(ui, at);
}

/// Runs code chord `chord` in `root`'s rendered Markdown when it is
/// one of find's (⌘F, ⌘G / ⇧⌘G, Use Selection for Find); whether it ran
/// (false: another chord, or the editor is not mounted or hidden).
pub fn find_chord(ui: &mut aiden_ui::Document, root: NodeId, chord: Chord) -> bool {
	if !matches!(chord, Chord::Find(_) | Chord::FindStep(_) | Chord::UseSelection) {
		return false;
	}
	if ui.has_class(root, "ed-off") || MarkdownHandle::from_root(root).view(ui).is_none() {
		return false;
	}
	let _ = with(ui, root, |ed, ui, doc| match chord {
		Chord::FindStep(back) => ed.find_step(ui, doc, back),
		Chord::UseSelection => ed.use_selection_for_find(ui, doc),
		_ => ed.open_find(ui, doc),
	});
	if matches!(chord, Chord::FindStep(_)) {
		ui.emit(root, crate::host::EditorAction::SelectionChanged);
	}
	true
}

/// The find bar's query or an option changed.
pub fn changed(ui: &mut aiden_ui::Document, root: NodeId) {
	let _ = with(ui, root, |ed, ui, doc| ed.find_changed(ui, doc));
}

/// Toggles an option and searches again using the captured selection.
pub fn toggle(ui: &mut aiden_ui::Document, root: NodeId, option: FindOption) {
	let _ = with(ui, root, |ed, ui, doc| {
		ed.find.flip(ui, option);
		ed.find_changed(ui, doc);
	});
}

/// Steps to the next (`back`: previous) match.
pub fn step(ui: &mut aiden_ui::Document, root: NodeId, back: bool) {
	let _ = with(ui, root, |ed, ui, doc| ed.find_step(ui, doc, back));
	ui.emit(root, crate::host::EditorAction::SelectionChanged);
}

/// Closes the find bar.
pub fn close(ui: &mut aiden_ui::Document, root: NodeId) {
	let _ = with(ui, root, |ed, ui, _| ed.close_find(ui));
}

/// Use Selection for Find from the context menu.
pub(crate) fn use_selection(ui: &mut aiden_ui::Document, root: NodeId) {
	let _ = with(ui, root, |ed, ui, doc| ed.use_selection_for_find(ui, doc));
}
