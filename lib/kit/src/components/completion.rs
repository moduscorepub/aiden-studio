//! Caret-anchored completion lists with host-owned matching and insertion.
//!
//! A composer can detect `@`, build [`ListboxRow`]s from its file source,
//! mount a list at the caret and route editor keys through [`Completion::key`].
//! The list is a [`Listbox`](super::Listbox): the pointer highlights and
//! picks rows, which reaches the host as
//! [`ListboxAction`](super::ListboxAction)s emitted from the list. The host
//! applies accepted mentions; the popup never takes editor focus.
//!
//! ```ignore
//! let rows = files.iter().map(|name| ListboxRow {
//!     label: name.clone(), ..Default::default()
//! }).collect::<Vec<_>>();
//! let popup = Completion::mount(ui, "mentions", "Mentions", &rows, caret);
//! ui.on_action(popup.root(), |composer: &mut Composer, action: &ListboxAction| {
//!     match *action {
//!         ListboxAction::Select(i) => composer.preview_mention(i),
//!         ListboxAction::Activate(i, _) => composer.insert_mention(i),
//!     }
//!     true
//! });
//! ```

use aiden_textbuf::fuzzy::Match;
use aiden_ui::{
	Document, Event, EventKind, InlineStyle, Key, NodeId, RetainedComponent, Sheet, Tag,
	css::Property as P,
	gfx::Rect,
	placement::{Side, place},
	sheet,
};

use super::{
	Listbox, ListboxAction, ListboxHandle, ListboxQuery, ListboxReveal, ListboxRow, ListboxRowNodes,
	list_jump,
};

/// The `data-component` identity of a [`Completion`] popup.
pub const COMPLETION_HOST: &str = "completion";

/// The [`Completion`] component sheet (`:host`/`::part`).
pub const COMPLETION_SHEET: Sheet = sheet!("../../styles/kit-completion.css");

/// Default maximum number of mounted rows.
pub const LIMIT: usize = 80;
const WIDTH: f32 = 380.0;
const HEIGHT: f32 = 260.0;
const GAP: f32 = 4.0;

/// Result of routing an editor key to a completion list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
	/// The editor should handle this key.
	Ignored,
	/// Select this row.
	Select(usize),
	/// Accept this row.
	Accept(usize),
	/// Dismiss the popup.
	Dismiss,
}

/// Pointer handling for a completion list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompletionPointer {
	/// Prevent pointer presses from taking editor focus.
	#[default]
	KeepFocus,
	/// Leave pointer handling to the host.
	Host,
}

/// Whether resting the pointer on a row highlights it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompletionHover {
	/// The row under the pointer becomes the highlight (a
	/// [`ListboxAction::Select`](super::ListboxAction::Select) reaches the
	/// host).
	#[default]
	Select,
	/// The pointer leaves the highlight alone: only keys and the host move
	/// it; a click still picks its row.
	Ignore,
}

/// Props for mounting a [`Completion`] as a [`RetainedComponent`].
pub struct CompletionProps<'a> {
	/// Extra CSS class on `.cmpl`.
	pub class:    &'a str,
	/// Accessible label on the listbox.
	pub label:    &'a str,
	/// Rows to show.
	pub rows:     &'a [ListboxRow],
	/// Cap on mounted rows.
	pub max_rows: usize,
	/// Pointer focus behavior.
	pub pointer:  CompletionPointer,
	/// Pointer hover selection behavior.
	pub hover:    CompletionHover,
}

impl RetainedComponent for Completion {
	type Action = ListboxAction;
	type Props<'a> = CompletionProps<'a>;
	type State = Self;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some((COMPLETION_HOST, &COMPLETION_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: CompletionProps<'_>) -> (NodeId, Self) {
		let completion = Self::mount_in(
			doc,
			parent,
			props.class,
			props.label,
			props.rows,
			props.max_rows,
			props.pointer,
			props.hover,
		);
		(completion.root, completion)
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut Self, props: CompletionProps<'_>) {
		let shown = &props.rows[..props.rows.len().min(props.max_rows)];
		state.list.set_rows(doc, shown.to_vec(), "");
	}
}

/// A mounted completion list. Its rows are a [`Listbox`]'s, in the host's
/// order; pointer highlights and picks arrive as
/// [`ListboxAction`](super::ListboxAction)s emitted from
/// [`Self::root`]'s list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completion {
	root: NodeId,
	list: ListboxHandle,
	doc:  NodeId,
}

impl Completion {
	/// Mounts rows at the viewport caret with the default cap.
	pub fn mount(
		doc: &mut Document,
		class: &str,
		label: &str,
		rows: &[ListboxRow],
		caret: Rect,
	) -> Self {
		Self::mount_capped(doc, class, label, rows, caret, LIMIT)
	}

	/// Mounts rows at the viewport caret with a caller-selected cap.
	pub fn mount_capped(
		doc: &mut Document,
		class: &str,
		label: &str,
		rows: &[ListboxRow],
		caret: Rect,
		max_rows: usize,
	) -> Self {
		Self::mount_with_pointer(
			doc,
			class,
			label,
			rows,
			caret,
			max_rows,
			CompletionPointer::KeepFocus,
			CompletionHover::Select,
		)
	}

	/// Mounts a capped list with host-selected pointer handling.
	pub fn mount_with_pointer(
		doc: &mut Document,
		class: &str,
		label: &str,
		rows: &[ListboxRow],
		caret: Rect,
		max_rows: usize,
		pointer: CompletionPointer,
		hover: CompletionHover,
	) -> Self {
		let body = doc.body();
		let completion = Self::mount_in(doc, body, class, label, rows, max_rows, pointer, hover);
		let z = doc.zoom_of(completion.root);
		let bounds = Rect { x: 0.0, y: 0.0, w: doc.viewport.w, h: doc.viewport.h };
		let p =
			place(caret, [z.window(WIDTH), z.window(HEIGHT)].into(), bounds, GAP, 8.0, Side::Below);
		doc.set_style(
			completion.root,
			InlineStyle::new()
				.with(P::Left, z.local(p.x))
				.with(P::Top, z.local(p.y))
				.with(P::MaxHeight, z.local(p.max_h)),
		);
		completion
	}

	/// Mounts a capped list inside a host-owned container without positioning
	/// it. The focused element, if any, is its anchor
	/// ([`Self::attach_anchor`]).
	pub fn mount_in(
		doc: &mut Document,
		parent: NodeId,
		class: &str,
		label: &str,
		rows: &[ListboxRow],
		max_rows: usize,
		pointer: CompletionPointer,
		hover: CompletionHover,
	) -> Self {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "cmpl");
		doc.append(parent, root);
		let keep_focus = matches!(pointer, CompletionPointer::KeepFocus);
		if keep_focus {
			doc.on_event(root, EventKind::PointerDown, |_, ev| {
				ev.prevent();
				ev.stop();
			});
		}
		doc.add_class(root, class);
		let shown = &rows[..rows.len().min(max_rows)];
		let mut builder = Listbox::new(shown.to_vec())
			.class("cmpl-list")
			.row_class("cmpl-row")
			.keep_focus(keep_focus)
			.hover_select(hover == CompletionHover::Select)
			// The host matched and ordered the rows.
			.matcher(|_, rows| (0..rows.len()).map(|i| (i, Match::default())).collect())
			// The host fills an empty list (`status_slot`).
			.empty(|_, _| {})
			.row_slot(|doc, row, _| {
				let parts = row_parts(doc, row);
				doc.add_class(parts.lead, "cmpl-ic");
				doc.add_class(parts.label, "cmpl-w");
			})
			.group_slot(|doc, head, _| {
				doc.add_class(head, "cmpl-group");
			});
		if let Some(anchor) = doc.focused() {
			builder = builder.input(anchor);
		}
		let list = builder.mount(doc, root);
		doc.set_attr(list.root, "part", "list");
		doc.set_attr(list.root, "aria-label", label.to_owned());
		doc.on_event(list.root, EventKind::Wheel, |_, ev| ev.stop());
		if rows.len() > max_rows {
			let more = aiden_i18n::tr!("completion.more", count = rows.len() - max_rows);
			let node = doc.create(Tag::Div);
			doc.add_class(node, "cmpl-more");
			doc.append_text(node, &more);
			doc.append(list.root, node);
		}
		let line = doc.create(Tag::Div);
		doc.add_class(line, "cmpl-doc");
		doc.set_attr(line, "part", "doc");
		doc.append(root, line);
		let completion = Self { root, list, doc: line };
		doc.attach_component::<Self>(root, completion);
		completion
	}

	/// Connects a focused input or custom editor node to this popup: it
	/// controls the list and names the highlighted row as its active
	/// descendant from now on, the pointer's highlights included. The
	/// previous anchor loses what this popup set on it.
	pub fn attach_anchor(&self, doc: &mut Document, anchor: NodeId) {
		self.list.set_anchor(doc, Some(anchor));
	}

	/// Returns the popup root for host composition and action receivers.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// The list.
	pub const fn list(&self) -> ListboxHandle {
		self.list
	}

	/// Returns a mounted option's parts (root, lead, label, detail) for
	/// host-provided row decoration.
	pub fn row(&self, doc: &Document, i: usize) -> Option<ListboxRowNodes> {
		let node = self
			.list
			.shown_nodes(doc)
			.into_iter()
			.find_map(|(index, node)| (index == i).then_some(node))?;
		Some(row_parts(doc, node))
	}

	/// Returns the list container for host-provided loading or empty children.
	pub const fn status_slot(&self) -> NodeId {
		self.list.root
	}

	/// Returns the leading slot for a row, making it available to custom
	/// content.
	pub fn lead_slot(&self, doc: &mut Document, i: usize) -> Option<NodeId> {
		let lead = self.row(doc, i)?.lead;
		doc.remove_attr(lead, "hidden");
		Some(lead)
	}

	/// Interprets unmodified navigation, accept and dismiss keys.
	pub fn key(&self, doc: &Document, event: &Event) -> KeyOutcome {
		if event.mods.shift || event.mods.primary || event.mods.secondary || event.mods.alt {
			return KeyOutcome::Ignored;
		}
		let (sel, len) = (self.sel(doc), self.list.len(doc));
		if matches!(event.key, Some(Key::Up | Key::Down | Key::PageUp | Key::PageDown))
			&& let Some(index) = list_jump(event, sel, len, ListboxQuery::NonEmpty)
		{
			return KeyOutcome::Select(index);
		}
		match event.key {
			Some(Key::Enter | Key::Tab) if len > 0 => KeyOutcome::Accept(sel),
			Some(Key::Escape) => KeyOutcome::Dismiss,
			_ => KeyOutcome::Ignored,
		}
	}

	/// Returns the selected row index.
	pub fn sel(&self, doc: &Document) -> usize {
		self.list.selected(doc).unwrap_or(0)
	}

	/// Selects a row and optionally reveals it; returns whether it changed.
	/// A change emits [`ListboxAction::Select`](super::ListboxAction::Select).
	pub fn select(&self, doc: &mut Document, i: usize, reveal: ListboxReveal) -> bool {
		if i >= self.list.len(doc) || self.list.selected(doc) == Some(i) {
			return false;
		}
		self.list.select(doc, Some(i), reveal);
		true
	}

	/// Computes a wrapped single-step or clamped page-step target.
	pub fn step_to(&self, doc: &Document, by: isize) -> usize {
		let len = isize::try_from(self.list.len(doc))
			.unwrap_or(isize::MAX)
			.max(1);
		let at = isize::try_from(self.sel(doc)).unwrap_or(0) + by;
		let to = if by.abs() == 1 {
			at.rem_euclid(len)
		} else {
			at.clamp(0, len - 1)
		};
		usize::try_from(to).unwrap_or(0)
	}

	/// Shows a documentation line, or hides it when text is absent.
	pub fn set_doc(&self, doc: &mut Document, text: Option<&str>) {
		doc.toggle_class(self.doc, "on", text.is_some());
		doc.set_text(self.doc, text.unwrap_or(""));
	}

	/// Disconnects the editor and unmounts the list.
	pub fn remove(self, doc: &mut Document) {
		self.list.set_anchor(doc, None);
		doc.remove(self.root);
	}
}

/// The parts of option `row` as the list builds it: its `.ck-ic` lead,
/// `.ck-label` and `.ck-sub` detail.
fn row_parts(doc: &Document, row: NodeId) -> ListboxRowNodes {
	let children = doc.children(row);
	let find = |class: &str| children.iter().copied().find(|&n| doc.has_class(n, class));
	ListboxRowNodes {
		root:   row,
		lead:   find("ck-ic").unwrap_or(row),
		label:  find("ck-label").unwrap_or(row),
		detail: find("ck-sub"),
	}
}

#[cfg(test)]
mod tests {
	use std::{cell::RefCell, rc::Rc};

	use aiden_ui::{
		Document, InputEvent, Modifiers, NodeId, Pointer, PointerButton, Tag, gfx::Rect,
	};

	use super::{Completion, CompletionHover, CompletionPointer, LIMIT};
	use crate::{Activation, ActivationVia, ListboxAction, ListboxReveal, ListboxRow};

	/// A focused input, alone in the body.
	fn setup() -> (Document, NodeId, Rc<RefCell<Vec<ListboxAction>>>) {
		let mut doc = Document::new();
		crate::install(&mut doc, &[&crate::testing::GEIST]);
		doc.set_viewport(800.0, 600.0, 1.0);
		let input = field(&mut doc);
		doc.update(0.0);
		doc.focus(input);
		(doc, input, Rc::default())
	}

	fn field(doc: &mut Document) -> NodeId {
		let body = doc.body();
		let input = doc.create(Tag::Input);
		doc.append(body, input);
		input
	}

	/// A three-row completion under the focused input, recording its
	/// actions.
	fn popup(
		doc: &mut Document,
		got: &Rc<RefCell<Vec<ListboxAction>>>,
		hover: CompletionHover,
	) -> Completion {
		let rows: Vec<ListboxRow> = ["alpha", "beta", "gamma"]
			.into_iter()
			.map(|label| ListboxRow { label: label.to_owned(), ..ListboxRow::default() })
			.collect();
		let caret = Rect { x: 20.0, y: 20.0, w: 0.0, h: 16.0 };
		let completion = Completion::mount_with_pointer(
			doc,
			"t-cmp",
			"Test",
			&rows,
			caret,
			LIMIT,
			CompletionPointer::KeepFocus,
			hover,
		);
		let got = Rc::clone(got);
		doc.on_action(completion.root(), move |_, action: &ListboxAction| {
			got.borrow_mut().push(*action);
			true
		});
		doc.update(0.0);
		completion
	}

	fn attr(doc: &Document, node: NodeId, name: &str) -> Option<String> {
		doc.attr(node, name)
			.and_then(|value| value.text())
			.map(|text| text.into_owned())
	}

	/// The center of row `i` (viewport px).
	fn at(doc: &mut Document, completion: Completion, i: usize) -> (f32, f32) {
		let row = completion.row(doc, i).expect("every row is mounted").root;
		doc.rect(row).raw().center().into()
	}

	fn hover(doc: &mut Document, (x, y): (f32, f32)) {
		let (pointer, mods) = (Pointer::MOUSE, Modifiers::default());
		doc.handle_input(InputEvent::PointerMove { x, y, pointer, mods });
	}

	fn click(doc: &mut Document, (x, y): (f32, f32)) {
		let (pointer, mods) = (Pointer::MOUSE, Modifiers::default());
		let button = PointerButton::Primary;
		doc.handle_input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
		doc.handle_input(InputEvent::PointerUp { x, y, button, pointer, mods });
	}

	fn picked(i: usize) -> ListboxAction {
		let mods = Modifiers::default();
		ListboxAction::Activate(i, Activation { mods, via: ActivationVia::Pointer })
	}

	#[test]
	fn the_pointer_highlights_and_picks_through_list_actions_keeping_focus() {
		let (mut doc, input, got) = setup();
		let completion = popup(&mut doc, &got, CompletionHover::Select);
		assert_eq!(completion.sel(&doc), 0, "the first row starts highlighted");
		let row = completion.row(&doc, 1).expect("mounted").root;
		let point = at(&mut doc, completion, 1);
		hover(&mut doc, point);
		assert_eq!(completion.sel(&doc), 1, "the row under the pointer");
		assert_eq!(
			attr(&doc, input, "aria-activedescendant"),
			attr(&doc, row, "id"),
			"the editor names the highlighted row"
		);
		click(&mut doc, point);
		assert_eq!(doc.focused(), Some(input), "a press never takes the editor's focus");
		let got = got.borrow();
		assert_eq!(got.first(), Some(&ListboxAction::Select(1)));
		assert_eq!(got.last(), Some(&picked(1)), "the click picks the row it highlighted");
	}

	#[test]
	fn an_opted_out_hover_leaves_the_highlight_to_keys_and_clicks() {
		let (mut doc, _, got) = setup();
		let completion = popup(&mut doc, &got, CompletionHover::Ignore);
		let point = at(&mut doc, completion, 2);
		hover(&mut doc, point);
		assert_eq!(completion.sel(&doc), 0, "resting on a row highlights nothing");
		assert!(got.borrow().is_empty(), "and tells the host nothing");
		click(&mut doc, point);
		assert_eq!(got.borrow().last(), Some(&picked(2)), "a click still picks its row");
	}

	#[test]
	fn a_moved_anchor_takes_the_highlight_and_the_old_one_is_released() {
		let (mut doc, first, got) = setup();
		let completion = popup(&mut doc, &got, CompletionHover::Select);
		let second = field(&mut doc);
		doc.update(0.0);
		completion.attach_anchor(&mut doc, second);
		assert_eq!(attr(&doc, first, "aria-controls"), None);
		assert_eq!(attr(&doc, first, "aria-activedescendant"), None);
		assert_eq!(attr(&doc, first, "aria-expanded").as_deref(), Some("false"));
		assert_eq!(attr(&doc, second, "aria-expanded").as_deref(), Some("true"));
		// The rows' own pointer handlers write to the anchor of now.
		let row = completion.row(&doc, 2).expect("mounted").root;
		let point = at(&mut doc, completion, 2);
		hover(&mut doc, point);
		assert_eq!(attr(&doc, second, "aria-activedescendant"), attr(&doc, row, "id"));
		assert_eq!(attr(&doc, first, "aria-activedescendant"), None, "never the old field");
		completion.remove(&mut doc);
		assert_eq!(attr(&doc, second, "aria-controls"), None);
		assert_eq!(attr(&doc, second, "aria-activedescendant"), None);
	}

	#[test]
	fn removing_a_replaced_popup_leaves_its_successors_attributes() {
		let (mut doc, input, got) = setup();
		let old = popup(&mut doc, &got, CompletionHover::Select);
		let new = popup(&mut doc, &got, CompletionHover::Select);
		let (controls, active) =
			(attr(&doc, input, "aria-controls"), attr(&doc, input, "aria-activedescendant"));
		assert!(controls.is_some() && active.is_some(), "the newer popup owns the field");
		old.remove(&mut doc);
		assert_eq!(attr(&doc, input, "aria-controls"), controls);
		assert_eq!(attr(&doc, input, "aria-activedescendant"), active);
		assert_eq!(attr(&doc, input, "aria-expanded").as_deref(), Some("true"));
		new.remove(&mut doc);
		assert_eq!(attr(&doc, input, "aria-controls"), None);
	}

	#[test]
	fn a_host_selection_reports_only_changes_and_steps_wrap() {
		let (mut doc, _, got) = setup();
		let completion = popup(&mut doc, &got, CompletionHover::Select);
		assert!(completion.select(&mut doc, 2, ListboxReveal::Nearest));
		assert!(!completion.select(&mut doc, 2, ListboxReveal::Nearest), "already there");
		assert!(!completion.select(&mut doc, 3, ListboxReveal::Nearest), "past the rows");
		assert_eq!(completion.step_to(&doc, 1), 0, "down from the last row wraps");
		assert_eq!(completion.step_to(&doc, -8), 0, "a page clamps");
		// Host selections outside a handler reach the host on the next
		// delivery, once.
		doc.run_callbacks();
		assert_eq!(*got.borrow(), [ListboxAction::Select(2)]);
	}
}
