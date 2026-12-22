//! Spell checking of text fields, the way Chromium (and so Electron) shows
//! it: misspelled words of editable text get a red dotted underline, and a
//! context menu offers replacements.
//!
//! The document does not check anything itself. A driver installs a
//! [`SpellChecker`] ([`Document::set_spell_checker`]), drains the
//! [`SpellRequest`]s edits and focus changes queue
//! ([`Document::take_spell_requests`]), checks them wherever it likes (a
//! worker thread, or synchronously with [`Document::check_spelling_now`])
//! and hands the misspelled ranges back ([`Document::apply_spelling`]).
//! Every request carries the field's text generation, which every value
//! change bumps; results for an older generation are dropped, so a slow
//! check never marks text that has changed since.
//!
//! Which fields are checked follows the HTML `spellcheck` attribute
//! ([`Document::spellchecks`]): `<textarea>` and text `<input>`s are checked
//! by default (Chromium's default for editable text), `spellcheck="false"`
//! (or `spellcheck={false}`) on the field or an ancestor turns it off,
//! `spellcheck="true"` turns it back on for a subtree, and `password`,
//! `email`, `url` and `number` inputs as well as `readonly` and `disabled`
//! fields are never checked. A field is first checked when it gains focus;
//! from then on every value change re-checks it.
//!
//! Between checks the known ranges follow edits: an edit before a
//! misspelling shifts it, an edit inside (or touching) it drops it. Like
//! Chromium, the word being typed is not marked while the caret is still in
//! it; the mark appears once the caret leaves the word.
//!
//! Paint draws the marks as a row of dots under the word, below the
//! baseline and without affecting layout, in the `text-decoration-color`
//! of the field's `::spelling-error` (default red).

use std::{ops::Range, sync::Arc};

use smallvec::SmallVec;
use aiden_color::Rgba;

use super::field;
use crate::{Atom, AttrValue, Document, NodeId, Tag};

/// The spelling marks' color unless `::spelling-error` sets
/// `text-decoration-color`.
pub(crate) const MARK_COLOR: Rgba = Rgba::new(1.0, 0.231, 0.188, 1.0);

/// Input types whose values are not prose (never spell-checked).
const UNCHECKED_TYPES: [&str; 4] = ["password", "email", "url", "number"];

/// A spelling service the driver provides (the platform's, or a
/// deterministic one headless).
///
/// Blocking and thread-safe, so drivers may call it from worker threads.
/// Ranges are UTF-8 byte ranges into the text passed, on character
/// boundaries.
pub trait SpellChecker: Send + Sync {
	/// The misspelled words of `text`.
	fn check(&self, text: &str) -> Vec<Range<usize>>;
	/// Replacement suggestions for the misspelled word at `word` in `text`,
	/// best first.
	fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String>;
	/// Adds `word` to the user's dictionary.
	fn learn(&self, word: &str);
	/// Stops reporting `word` as misspelled (for the session).
	fn ignore(&self, word: &str);
}

/// A field whose text needs checking, drained with
/// [`Document::take_spell_requests`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellRequest {
	/// The text field.
	pub field:      NodeId,
	/// Its value.
	pub text:       String,
	/// The value's generation; pass it back to [`Document::apply_spelling`].
	pub generation: u64,
}

/// A misspelled word shown in a text field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Misspelling {
	/// Byte range of the word in the field's value.
	pub range: Range<usize>,
	/// The word.
	pub word:  String,
}

/// Spelling state of a text field that has been checked.
#[derive(Clone, Debug, Default)]
pub(super) struct FieldSpelling {
	/// Misspelled byte ranges of the value, ascending and disjoint.
	ranges: Vec<Range<usize>>,
	/// The word the caret was in after the last typing (or deleting) edit:
	/// not marked until the caret leaves it.
	typing: Option<Range<usize>>,
}

/// Document-wide spelling state.
#[derive(Default)]
pub(super) struct SpellState {
	/// The installed checker (`None`: spell checking is off).
	checker: Option<Arc<dyn SpellChecker>>,
	/// Fields awaiting a check, oldest first, without duplicates.
	queued:  Vec<NodeId>,
}

/// Whether `c` belongs to a word (apostrophes join contractions).
fn is_word_char(c: char) -> bool {
	c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}')
}

/// The run of word characters around `at` in `value` (`None` between
/// non-word characters).
fn word_around(value: &str, at: usize) -> Option<Range<usize>> {
	let start = value[..at]
		.char_indices()
		.rev()
		.take_while(|&(_, c)| is_word_char(c))
		.last()
		.map_or(at, |(i, _)| i);
	let end = value[at..]
		.char_indices()
		.find(|&(_, c)| !is_word_char(c))
		.map_or(value.len(), |(i, _)| at + i);
	(start < end).then_some(start..end)
}

/// Whether field `node` is checked now: a checker is installed and the
/// field's `spellcheck` state is on.
fn active(doc: &Document, node: NodeId) -> bool {
	doc.input.spelling.checker.is_some() && doc.spellchecks(node)
}

/// Queues a check of field `node` (when it is checked at all), marking it
/// as checked.
fn request(doc: &mut Document, node: NodeId) {
	if !active(doc, node) {
		return;
	}
	doc.node_mut(node)
		.input
		.field_mut()
		.spelling
		.get_or_insert_default();
	let queued = &mut doc.input.spelling.queued;
	if !queued.contains(&node) {
		queued.push(node);
	}
}

/// Bytes `from..to` of field `node`'s value were replaced by `text`
/// (`typing`: by typing or deleting at the caret, which is after the edit):
/// known misspellings before the edit stay, ones after it shift, ones the
/// edit touches go, and the field is queued for a check.
pub(super) fn edited(
	doc: &mut Document,
	node: NodeId,
	from: usize,
	to: usize,
	text: &str,
	typing: bool,
) {
	let input = doc.node_mut(node).input.field_mut();
	if let Some(state) = input.spelling.as_deref_mut() {
		let removed = to - from;
		let inserted = text.len();
		// An insertion right after (before) a word leaves it alone when it
		// starts (ends) with a separator.
		let apart_after = removed == 0 && text.chars().next().is_some_and(|c| !is_word_char(c));
		let apart_before = removed == 0 && text.chars().next_back().is_some_and(|c| !is_word_char(c));
		state.ranges.retain_mut(|r| {
			if r.end < from || (r.end == from && apart_after) {
				true
			} else if r.start > to || (r.start == to && apart_before) {
				r.start = r.start - removed + inserted;
				r.end = r.end - removed + inserted;
				true
			} else {
				false
			}
		});
		state.typing = typing
			.then(|| word_around(&input.value, from + inserted))
			.flatten();
	}
	request(doc, node);
}

/// Field `node`'s value was replaced wholesale (undo, redo, a script's
/// `value`): its misspellings go, and it is re-checked if it was checked
/// before or has focus.
pub(super) fn replaced(doc: &mut Document, node: NodeId) {
	let focused = doc.input.focused == Some(node);
	let input = doc.node_mut(node).input.field_mut();
	let checked = match input.spelling.as_deref_mut() {
		Some(state) => {
			state.ranges.clear();
			state.typing = None;
			true
		},
		None => false,
	};
	if checked || focused {
		request(doc, node);
	}
}

/// The caret of field `node` is about to move to `caret` (`anchor`) without
/// a value change: typing ends once it leaves the word it was in.
pub(super) fn caret_moving(doc: &mut Document, node: NodeId, caret: usize, anchor: usize) {
	let Some(state) = doc.node(node).input.field().spelling.as_deref() else {
		return;
	};
	let Some(word) = &state.typing else {
		return;
	};
	if caret == anchor && word.start <= caret && caret <= word.end {
		return;
	}
	let marks = !state.ranges.is_empty();
	if let Some(state) = doc.node_mut(node).input.field_mut().spelling.as_deref_mut() {
		state.typing = None;
	}
	if marks {
		doc.mark_paint(node);
	}
}

/// Field `node` gained focus: it is (re-)checked.
pub(super) fn focused(doc: &mut Document, node: NodeId) {
	request(doc, node);
}

/// Field `node` lost focus: the word being typed is done.
pub(super) fn blurred(doc: &mut Document, node: NodeId) {
	if let Some(state) = doc.node_mut(node).input.field_mut().spelling.as_deref_mut() {
		state.typing = None;
	}
}

/// The misspelled ranges of field `node` to show now, ascending (value byte
/// offsets): none while spell checking is off for it, and not the word
/// under the caret while it is being typed or composed.
pub(crate) fn shown(doc: &Document, node: NodeId) -> Vec<Range<usize>> {
	let input = doc.node(node).input.field();
	// Without marks there is nothing to show, checked or not.
	let Some(state) = input.spelling.as_deref().filter(|s| !s.ranges.is_empty()) else {
		return Vec::new();
	};
	if !active(doc, node) {
		return Vec::new();
	}
	let focused = doc.input.focused == Some(node);
	let typing = state.typing.as_ref().filter(|_| focused);
	let composing = focused && input.preedit.is_some();
	let caret = input.caret;
	state
		.ranges
		.iter()
		.filter(|r| {
			let typed = typing.is_some_and(|t| r.start <= t.end && t.start <= r.end);
			let composed = composing && r.start <= caret && caret <= r.end;
			!typed && !composed
		})
		.cloned()
		.collect()
}

/// A `spellcheck` state from an attribute value (`None`: invalid, the
/// parent's applies).
fn spellcheck_state(value: &AttrValue) -> Option<bool> {
	match value {
		AttrValue::Bool(on) => Some(*on),
		AttrValue::Str(s) if s.is_empty() || s.eq_ignore_ascii_case("true") => Some(true),
		AttrValue::Str(s) if s.eq_ignore_ascii_case("false") => Some(false),
		AttrValue::Str(_) | AttrValue::Num(_) => None,
	}
}

impl Document {
	/// Whether text field `field` is spell-checked by its markup (HTML
	/// `spellcheck`): `<textarea>` and text `<input>`s are unless the nearest
	/// `spellcheck` attribute on it or an ancestor says `false`;
	/// `password`, `email`, `url` and `number` inputs, fields marked secret
	/// ([`Self::set_secret`]) and `readonly` or `disabled` fields never are.
	/// `false` for anything else.
	pub fn spellchecks(&self, field: NodeId) -> bool {
		if !self.contains(field) {
			return false;
		}
		let n = self.node(field);
		if n.input.secret {
			return false;
		}
		match n.tag() {
			Some(Tag::Textarea) => {},
			Some(Tag::Input) => {
				let kind = self.attr(field, "type").and_then(AttrValue::text);
				if kind.is_some_and(|t| UNCHECKED_TYPES.iter().any(|u| t.eq_ignore_ascii_case(u))) {
					return false;
				}
			},
			_ => return false,
		}
		if self.attr(field, "readonly").is_some() || self.attr(field, "disabled").is_some() {
			return false;
		}
		let spellcheck = Atom::new("spellcheck");
		let mut at = Some(field);
		while let Some(node) = at {
			if let Some(on) = self.explicit_spellcheck(node, spellcheck) {
				return on;
			}
			at = self.node(node).parent;
		}
		true
	}

	fn explicit_spellcheck(&self, node: NodeId, spellcheck: Atom) -> Option<bool> {
		// Read the raw value: `spellcheck={false}` is stored as
		// `Bool(false)`, which attribute lookups treat as absent.
		self
			.node(node)
			.attrs
			.iter()
			.find(|(name, _)| *name == spellcheck)
			.and_then(|(_, value)| spellcheck_state(value))
	}

	/// An inherited `spellcheck` changed. A nearer valid value shields its
	/// whole subtree; an invalid one still inherits.
	pub(crate) fn spellcheck_changed(&mut self, root: NodeId) {
		let spellcheck = Atom::new("spellcheck");
		let mut stack: SmallVec<[NodeId; 16]> = SmallVec::new();
		stack.push(root);
		while let Some(node) = stack.pop() {
			if node != root && self.explicit_spellcheck(node, spellcheck).is_some() {
				continue;
			}
			if self.node(node).tag().is_some_and(|tag| tag.is_text_field()) {
				self.recheck_field_spelling(node);
			}
			stack.extend_from_slice(self.children(node));
		}
	}

	/// An attribute changed this field's eligibility. Hide marks if it
	/// stopped checking; start checking on focus, never on creation.
	pub(crate) fn recheck_field_spelling(&mut self, node: NodeId) {
		if self.node(node).input.field().spelling.is_some() {
			self.mark_paint(node);
		} else if self.focused() != Some(node) {
			return;
		}
		request(self, node);
	}

	/// Installs the spelling service (`None` turns spell checking off and
	/// hides every mark) and re-checks the fields checked so far and the
	/// focused one.
	pub fn set_spell_checker(&mut self, checker: Option<Arc<dyn SpellChecker>>) {
		self.input.spelling.checker = checker;
		self.recheck_spelling();
	}

	/// The installed spelling service.
	pub fn spell_checker(&self) -> Option<&Arc<dyn SpellChecker>> {
		self.input.spelling.checker.as_ref()
	}

	/// Queues a new check of every field checked so far and of the focused
	/// one (after the dictionary or checker changed);
	/// without a checker, drops every mark.
	pub fn recheck_spelling(&mut self) {
		let on = self.input.spelling.checker.is_some();
		let checked: Vec<NodeId> = self
			.nodes
			.iter()
			.filter(|(_, n)| n.input.field().spelling.is_some())
			.map(|(id, _)| id)
			.collect();
		for node in checked {
			if !on {
				let field = self.node_mut(node).input.field_mut();
				if let Some(state) = field.spelling.as_deref_mut() {
					state.ranges.clear();
				}
			}
			self.mark_paint(node);
			request(self, node);
		}
		if let Some(node) = self.focused()
			&& field::is_field(self, node)
		{
			request(self, node);
		}
		if !on {
			self.input.spelling.queued.clear();
		}
	}

	/// Takes the queued checks: one per field, with its current value and
	/// generation (fields removed or no longer checked are skipped).
	pub fn take_spell_requests(&mut self) -> Vec<SpellRequest> {
		let queued = std::mem::take(&mut self.input.spelling.queued);
		queued
			.into_iter()
			.filter(|&node| field::is_field(self, node) && active(self, node))
			.map(|node| {
				let input = self.node(node).input.field();
				SpellRequest {
					field:      node,
					text:       input.value.clone(),
					generation: input.generation,
				}
			})
			.collect()
	}

	/// Applies a check of field `field`'s text at `generation`: `ranges`
	/// become its misspellings (ranges out of bounds or off character
	/// boundaries are skipped). Returns `false`, changing nothing, when the
	/// value changed since (`generation` is stale), the field is gone, or it
	/// is no longer checked.
	pub fn apply_spelling(
		&mut self,
		field: NodeId,
		generation: u64,
		ranges: Vec<Range<usize>>,
	) -> bool {
		if !field::is_field(self, field) || !active(self, field) {
			return false;
		}
		let input = self.node_mut(field).input.field_mut();
		if input.generation != generation {
			return false;
		}
		let value = &input.value;
		let mut ranges: Vec<Range<usize>> = ranges
			.into_iter()
			.filter(|r| {
				r.start < r.end
					&& r.end <= value.len()
					&& value.is_char_boundary(r.start)
					&& value.is_char_boundary(r.end)
			})
			.collect();
		ranges.sort_unstable_by_key(|r| r.start);
		let mut end = 0;
		ranges.retain(|r| {
			let apart = r.start >= end;
			end = end.max(r.end);
			apart
		});
		let state = input.spelling.get_or_insert_default();
		if state.ranges != ranges {
			state.ranges = ranges;
			self.mark_paint(field);
		}
		true
	}

	/// Drains the queued checks and runs them on the installed checker right
	/// away (headless drivers and tests; windows check off the UI thread).
	pub fn check_spelling_now(&mut self) {
		let Some(checker) = self.input.spelling.checker.clone() else {
			self.input.spelling.queued.clear();
			return;
		};
		for request in self.take_spell_requests() {
			let ranges = checker.check(&request.text);
			self.apply_spelling(request.field, request.generation, ranges);
		}
	}

	/// The misspelled words text field `field` shows, in order.
	pub fn misspellings(&self, field: NodeId) -> Vec<Misspelling> {
		if !field::is_field(self, field) {
			return Vec::new();
		}
		let value = &self.node(field).input.field().value;
		shown(self, field)
			.into_iter()
			.map(|range| Misspelling { word: value[range.clone()].to_owned(), range })
			.collect()
	}

	/// The misspelled word text field `field` shows under viewport point
	/// `(x, y)` (the target of a context menu), if any. Needs layout.
	pub fn misspelling_at(&self, field: NodeId, x: f32, y: f32) -> Option<Misspelling> {
		if !field::is_field(self, field) {
			return None;
		}
		let at = field::offset_at(self, field, crate::gfx::Vec2::new(x, y))?;
		self
			.misspellings(field)
			.into_iter()
			.find(|m| m.range.start <= at && at <= m.range.end)
	}

	/// Replacement suggestions for `misspelling` in text field `field`, best
	/// first (empty without a checker).
	pub fn spelling_guesses(&self, field: NodeId, misspelling: &Misspelling) -> Vec<String> {
		let Some(checker) = &self.input.spelling.checker else {
			return Vec::new();
		};
		if !field::is_field(self, field) {
			return Vec::new();
		}
		let value = &self.node(field).input.field().value;
		if value.get(misspelling.range.clone()) != Some(misspelling.word.as_str()) {
			return Vec::new();
		}
		checker.guesses(value, misspelling.range.clone())
	}

	/// Replaces bytes `range` of text field `field`'s value with `text` as
	/// one undoable edit that fires `Input` (a chosen spelling guess), with
	/// the caret after it. Returns `false`, changing nothing, when `range` is
	/// not on character boundaries of the value or the field is composing.
	pub fn replace_misspelling(&mut self, field: NodeId, range: Range<usize>, text: &str) -> bool {
		if !field::is_field(self, field) {
			return false;
		}
		let input = self.node(field).input.field();
		let value = &input.value;
		if input.preedit.is_some()
			|| range.start > range.end
			|| range.end > value.len()
			|| !value.is_char_boundary(range.start)
			|| !value.is_char_boundary(range.end)
		{
			return false;
		}
		field::replace(self, field, range.start, range.end, text);
		true
	}

	/// Adds `word` to the user's dictionary through the checker ("Learn
	/// Spelling"): its marks go at once, and checked fields are re-checked.
	pub fn learn_spelling(&mut self, word: &str) {
		if let Some(checker) = self.input.spelling.checker.clone() {
			checker.learn(word);
			self.forget_misspelling(word);
		}
	}

	/// Stops marking `word` for this session through the checker ("Ignore
	/// Spelling"): its marks go at once, and checked fields are re-checked.
	pub fn ignore_spelling(&mut self, word: &str) {
		if let Some(checker) = self.input.spelling.checker.clone() {
			checker.ignore(word);
			self.forget_misspelling(word);
		}
	}

	/// Drops the marks of `word` in every field, then re-checks them.
	fn forget_misspelling(&mut self, word: &str) {
		for (_, n) in self.nodes.iter_mut() {
			if let Some(input) = n.input.held_mut().and_then(|i| i.field.as_deref_mut())
				&& let Some(state) = input.spelling.as_deref_mut()
			{
				let value = &input.value;
				state.ranges.retain(|r| &value[r.clone()] != word);
			}
		}
		self.recheck_spelling();
	}
}

#[cfg(test)]
mod tests {
	use std::{ops::Range, sync::Arc};

	use super::SpellChecker;
	use crate::{
		AttrValue, Document, Event, EventKind, InputEvent, NodeId, Tag,
		input::{EditCommand, handle},
		paint::Hits,
	};

	/// Marks the words of its list.
	struct Words(&'static [&'static str]);

	impl SpellChecker for Words {
		fn check(&self, text: &str) -> Vec<Range<usize>> {
			let mut out = Vec::new();
			let mut start = None;
			for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
				match (c.is_alphanumeric(), start) {
					(true, None) => start = Some(i),
					(false, Some(s)) => {
						if self.0.contains(&&text[s..i]) {
							out.push(s..i);
						}
						start = None;
					},
					_ => {},
				}
			}
			out
		}

		fn guesses(&self, _: &str, _: Range<usize>) -> Vec<String> {
			Vec::new()
		}

		fn learn(&self, _: &str) {}

		fn ignore(&self, _: &str) {}
	}

	struct App {
		ui:     Document,
		inputs: std::rc::Rc<std::cell::Cell<usize>>,
	}

	fn send(app: &mut App, event: InputEvent) {
		handle(&mut app.ui, event, &|_: &Document, _: f32, _: f32| Hits::default());
	}

	fn command(app: &mut App, command: EditCommand) {
		send(app, InputEvent::Command(command));
	}

	fn text(app: &mut App, text: &str) {
		send(app, InputEvent::Text(text.into()));
	}

	/// A focused `<input>` checked against `words`, counting its `Input`
	/// events.
	fn field(words: &'static [&'static str]) -> (App, NodeId) {
		let mut app =
			App { ui: Document::new(), inputs: std::rc::Rc::new(std::cell::Cell::new(0)) };
		let input = app.ui.create(Tag::Input);
		let body = app.ui.body();
		app.ui.append(body, input);
		let inputs = app.inputs.clone();
		app.ui
			.on(input, EventKind::Input, move |_, _: &mut Event| inputs.set(inputs.get() + 1));
		app.ui.set_spell_checker(Some(Arc::new(Words(words))));
		app.ui.focus(input);
		(app, input)
	}

	fn shown(app: &App, input: NodeId) -> Vec<(Range<usize>, String)> {
		app.ui
			.misspellings(input)
			.into_iter()
			.map(|m| (m.range, m.word))
			.collect()
	}

	#[test]
	fn spellcheck_attribute_and_input_types_decide_which_fields_are_checked() {
		let mut ui = Document::new();
		let body = ui.body();
		let mut field = |tag, attrs: &[(&str, AttrValue)], parent| {
			let node = ui.create(tag);
			for (name, value) in attrs {
				ui.set_attr(node, name, value.clone());
			}
			ui.append(parent, node);
			node
		};
		let textarea = field(Tag::Textarea, &[], body);
		let plain = field(Tag::Input, &[], body);
		let text = field(Tag::Input, &[("type", "text".into())], body);
		let off = field(Tag::Input, &[("spellcheck", "false".into())], body);
		let off_bool = field(Tag::Textarea, &[("spellcheck", AttrValue::Bool(false))], body);
		let readonly = field(Tag::Textarea, &[("readonly", AttrValue::Bool(true))], body);
		let quiet = field(Tag::Div, &[("spellcheck", "false".into())], body);
		let inherited = field(Tag::Textarea, &[], quiet);
		let back_on = field(Tag::Textarea, &[("spellcheck", "true".into())], quiet);
		let invalid = field(Tag::Textarea, &[("spellcheck", "maybe".into())], quiet);
		let div = field(Tag::Div, &[], body);
		for (node, on, what) in [
			(textarea, true, "textarea by default"),
			(plain, true, "input by default"),
			(text, true, "type=text"),
			(off, false, "spellcheck=false"),
			(off_bool, false, "spellcheck={false}"),
			(readonly, false, "readonly"),
			(inherited, false, "inherited false"),
			(back_on, true, "spellcheck=true inside false"),
			(invalid, false, "an invalid value inherits"),
			(div, false, "not a text field"),
		] {
			assert_eq!(ui.spellchecks(node), on, "{what}");
		}
		for kind in ["password", "email", "url", "number", "PASSWORD"] {
			let node = ui.create(Tag::Input);
			ui.set_attr(node, "type", kind);
			ui.set_attr(node, "spellcheck", "true");
			ui.append(body, node);
			assert!(!ui.spellchecks(node), "type={kind}");
		}
	}

	#[test]
	fn the_word_being_typed_is_marked_once_the_caret_leaves_it() {
		let (mut app, input) = field(&["helo"]);
		text(&mut app, "helo");
		app.ui.check_spelling_now();
		assert!(shown(&app, input).is_empty(), "the caret is still in the word");
		text(&mut app, " ");
		app.ui.check_spelling_now();
		assert_eq!(shown(&app, input), [(0..4, "helo".into())]);

		command(&mut app, EditCommand::MoveLeft { extend: false });
		command(&mut app, EditCommand::MoveLeft { extend: false });
		assert_eq!(shown(&app, input).len(), 1, "moving the caret into a marked word keeps it");
	}

	#[test]
	fn edits_shift_misspellings_after_them_and_drop_the_ones_they_touch() {
		let (mut app, input) = field(&["helo"]);
		text(&mut app, "a helo b");
		app.ui.check_spelling_now();
		assert_eq!(shown(&app, input), [(2..6, "helo".into())]);

		command(&mut app, EditCommand::MoveDocStart { extend: false });
		text(&mut app, "x");
		assert_eq!(shown(&app, input), [(3..7, "helo".into())], "shifted before any re-check");
		text(&mut app, " ");
		assert_eq!(shown(&app, input), [(4..8, "helo".into())]);

		// Caret into the word: "x a he|lo b".
		for _ in 0..4 {
			command(&mut app, EditCommand::MoveRight { extend: false });
		}
		text(&mut app, "l");
		command(&mut app, EditCommand::MoveDocEnd { extend: false });
		assert_eq!(app.ui.input_value(input), "x a hello b");
		assert!(shown(&app, input).is_empty(), "an edit inside drops the mark");
	}

	#[test]
	fn results_for_an_older_text_are_ignored() {
		let (mut app, input) = field(&["helo"]);
		text(&mut app, "helo ");
		let requests = app.ui.take_spell_requests();
		assert_eq!(requests.len(), 1);
		assert_eq!(requests[0].text, "helo ");
		text(&mut app, "x");
		let stale = &requests[0];
		let helo = 0..4;
		assert!(
			!app
				.ui
				.apply_spelling(stale.field, stale.generation, vec![helo.clone()])
		);
		assert!(shown(&app, input).is_empty());

		let fresh = app.ui.take_spell_requests();
		assert_eq!(fresh.len(), 1, "one request per field, with the latest text");
		assert_eq!(fresh[0].text, "helo x");
		assert!(
			app.ui
				.apply_spelling(input, fresh[0].generation, vec![helo])
		);
		assert_eq!(shown(&app, input), [(0..4, "helo".into())]);
	}

	#[test]
	fn replacing_a_misspelling_is_one_undo_step_that_fires_input() {
		let (mut app, input) = field(&["helo"]);
		text(&mut app, "helo world");
		app.ui.check_spelling_now();
		let misspelling = app.ui.misspellings(input).remove(0);
		app.inputs.set(0);
		assert!(
			app.ui
				.replace_misspelling(input, misspelling.range, "hello")
		);
		app.ui.dispatch_pending();
		assert_eq!(app.inputs.get(), 1);
		assert_eq!(app.ui.input_value(input), "hello world");
		assert!(shown(&app, input).is_empty());

		command(&mut app, EditCommand::Undo);
		assert_eq!(app.ui.input_value(input), "helo world");
		command(&mut app, EditCommand::Undo);
		assert_eq!(app.ui.input_value(input), "");
	}

	#[test]
	fn removing_the_checker_hides_marks_and_learning_forgets_them() {
		let (mut app, input) = field(&["helo"]);
		text(&mut app, "helo ");
		app.ui.check_spelling_now();
		app.ui.set_spell_checker(None);
		assert!(shown(&app, input).is_empty());
		assert!(app.ui.take_spell_requests().is_empty());

		app.ui.set_spell_checker(Some(Arc::new(Words(&["helo"]))));
		app.ui.check_spelling_now();
		assert_eq!(shown(&app, input).len(), 1);
		app.ui.learn_spelling("helo");
		assert!(shown(&app, input).is_empty(), "gone before the re-check");
	}
}
