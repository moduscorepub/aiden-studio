//! The slash palette: a `/` typed at an empty block or after a space (or
//! the block handle's `+`, [`open_at`]) lists the blocks to insert, under
//! their sections while nothing is typed and best match first once a query
//! filters them (kit's `fuzzy` over each label and its search words).
//!
//! The editor owns the trigger ([`EditorEvent::Trigger`] while the caret is
//! in a `/query` range, [`EditorEvent::TriggerExit`] when it leaves it, Esc,
//! or the text stops triggering); the palette follows it, steers with ↑ ↓
//! `PageUp` `PageDown` `Home` `End` (stopping at either end, never wrapping),
//! and ⏎ or Tab choose: one
//! [`Editor::run`](aiden_markdown::edit::Editor::run) deletes the `/query`
//! range and makes the block.
//!
//! It reads as a macOS menu on kit glass: the glass (`div.pop.mde-slash`)
//! holds the padding and clips; its list (`div.mde-slash-list`) is the only
//! thing that scrolls, so rows never cross the rounded edge and a highlighted
//! row keeps its inset at both ends. Keys keep the highlighted row visible
//! with the least scrolling; the highlight follows the pointer only when it
//! really moves (rows sliding under a resting pointer while the list
//! scrolls do not take it); a wheel over the palette never scrolls the
//! document. It is placed with [`place`]: below the caret, above it when
//! there is no room below, as tall as the room (at most 360 px) and shifted
//! to stay inside the pane, again on every scroll and resize.

use std::ops::Range;

use aiden_icons::Icon;
use aiden_kit::{Completion, CompletionHover, CompletionPointer, ListboxReveal, ListboxRow};
use aiden_markdown::{
	CalloutKind,
	edit::{
		Attrs, EditorEvent, NodeType, TriggerRange,
		commands::{Cx, blocks, core, list},
		state::Selection,
	},
};
use aiden_math::Vec2;
use aiden_textbuf::fuzzy::fuzzy;
use aiden_ui::{
	Document, Event, EventKind, Key, KeyPress, NodeId, PointerButton, Tag,
	css::Property as P,
	gfx::Rect,
	placement::{Side, place},
	top_layer::{InputTrap, LayerTier},
};

use super::{
	super::{
		MarkdownEditor, hooks,
		input::{Did, report, with},
	},
	place, source,
};

/// The palette's tallest (CSS px).
const MAX_H: f32 = 360.0;
/// Its distance from the caret (CSS px).
const GAP: f32 = 6.0;
/// The least distance it keeps from the pane's edges (CSS px).
const MARGIN: f32 = 8.0;
/// What a Mermaid diagram starts with.
const MERMAID: &str = "graph TD\n  A --> B";

/// What an entry makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
	/// A paragraph.
	Text,
	/// A heading of this level.
	Heading(u8),
	/// A bulleted list.
	Bullet,
	/// A numbered list.
	Numbered,
	/// A to-do list.
	Todo,
	/// A quote.
	Quote,
	/// A code block.
	Code,
	/// A math block (its source opens).
	Math,
	/// A mermaid fence (its source opens).
	Mermaid,
	/// A two-column table.
	Table,
	/// A divider.
	Divider,
	/// An image from the host's picker.
	Image,
	/// A callout of this kind.
	Callout(CalloutKind),
}

/// One entry: its section, label, search words, icon, the Markdown it is
/// written with, and what it makes.
struct Entry {
	/// The section it is listed under while nothing is typed.
	section:   &'static str,
	/// The label’s catalog key.
	label_key: &'static str,
	/// The expected English label for the slash menu fixtures.
	#[cfg(test)]
	label:     &'static str,
	/// Extra words the filter matches.
	words:     &'static str,
	/// The icon.
	icon:      Icon,
	/// The Markdown that writes it, shown where a menu shows a key
	/// equivalent (empty: none worth teaching).
	syntax:    &'static str,
	/// What it makes.
	block:     Block,
}

/// An entry. The English fixture is only part of the test build.
macro_rules! entry {
	(
		$section:literal,
		$label_key:literal,
		$label:literal,
		$words:literal,
		$icon:expr,
		$syntax:literal,
		$block:expr $(,)?
	) => {
		Entry {
			section:            $section,
			label_key:          $label_key,
			#[cfg(test)]
			label:              $label,
			words:              $words,
			icon:               $icon,
			syntax:             $syntax,
			block:              $block,
		}
	};
}

/// The entries, in order, by section.
const ENTRIES: [Entry; 19] = [
	entry!(
		"markdown_slash.text_group",
		"markdown_block.text",
		"Text",
		"markdown_slash.text_keywords",
		Icon::Type,
		"",
		Block::Text
	),
	entry!(
		"markdown_slash.text_group",
		"markdown_block.heading_1",
		"Heading 1",
		"markdown_slash.heading_1_keywords",
		Icon::Heading1,
		"#",
		Block::Heading(1)
	),
	entry!(
		"markdown_slash.text_group",
		"markdown_block.heading_2",
		"Heading 2",
		"markdown_slash.heading_2_keywords",
		Icon::Heading2,
		"##",
		Block::Heading(2)
	),
	entry!(
		"markdown_slash.text_group",
		"markdown_block.heading_3",
		"Heading 3",
		"markdown_slash.heading_3_keywords",
		Icon::Heading3,
		"###",
		Block::Heading(3)
	),
	entry!(
		"markdown_slash.lists_group",
		"markdown_block.bulleted_list",
		"Bulleted list",
		"markdown_slash.bulleted_list_keywords",
		Icon::List,
		"-",
		Block::Bullet
	),
	entry!(
		"markdown_slash.lists_group",
		"markdown_block.numbered_list",
		"Numbered list",
		"markdown_slash.numbered_list_keywords",
		Icon::ListOrdered,
		"1.",
		Block::Numbered
	),
	entry!(
		"markdown_slash.lists_group",
		"markdown_block.to_do_list",
		"To-do list",
		"markdown_slash.to_do_list_keywords",
		Icon::ListChecks,
		"[ ]",
		Block::Todo
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.quote",
		"Quote",
		"markdown_slash.quote_keywords",
		Icon::TextQuote,
		">",
		Block::Quote
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.code",
		"Code",
		"markdown_slash.code_keywords",
		Icon::Code,
		"```",
		Block::Code
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.math_block",
		"Math block",
		"markdown_slash.math_block_keywords",
		Icon::Sigma,
		"$$",
		Block::Math
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.mermaid_diagram",
		"Mermaid diagram",
		"markdown_slash.mermaid_diagram_keywords",
		Icon::Diagram,
		"",
		Block::Mermaid
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.table",
		"Table",
		"markdown_slash.table_keywords",
		Icon::Table,
		"|",
		Block::Table
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.divider",
		"Divider",
		"markdown_slash.divider_keywords",
		Icon::Minus,
		"---",
		Block::Divider
	),
	entry!(
		"markdown_slash.blocks_group",
		"markdown_block.image",
		"Image",
		"markdown_slash.image_keywords",
		Icon::Image,
		"![]",
		Block::Image
	),
	entry!(
		"markdown_slash.callouts_group",
		"markdown_block.note",
		"Note",
		"markdown_slash.note_keywords",
		Icon::Info,
		"",
		Block::Callout(CalloutKind::Note)
	),
	entry!(
		"markdown_slash.callouts_group",
		"markdown_block.tip",
		"Tip",
		"markdown_slash.tip_keywords",
		Icon::Lightbulb,
		"",
		Block::Callout(CalloutKind::Tip)
	),
	entry!(
		"markdown_slash.callouts_group",
		"markdown_block.important",
		"Important",
		"markdown_slash.important_keywords",
		Icon::Message,
		"",
		Block::Callout(CalloutKind::Important)
	),
	entry!(
		"markdown_slash.callouts_group",
		"markdown_block.warning",
		"Warning",
		"markdown_slash.warning_keywords",
		Icon::Warn,
		"",
		Block::Callout(CalloutKind::Warning)
	),
	entry!(
		"markdown_slash.callouts_group",
		"markdown_block.caution",
		"Caution",
		"markdown_slash.caution_keywords",
		Icon::OctagonAlert,
		"",
		Block::Callout(CalloutKind::Caution),
	),
];

/// The entries matching `query`, as indexes into [`ENTRIES`]: all in order
/// while it is blank, else the matches best first (a label match ranks
/// above a search-word match).
fn matching(query: &str) -> Vec<usize> {
	let q = query.trim();
	if q.is_empty() {
		return (0..ENTRIES.len()).collect();
	}
	let mut scored: Vec<(f64, usize)> = ENTRIES
		.iter()
		.enumerate()
		.filter_map(|(k, e)| {
			let label = fuzzy(q, &aiden_i18n::tr!(e.label_key)).map(|m| m.score + 1.0);
			label
				.or_else(|| fuzzy(q, &aiden_i18n::tr!(e.words)).map(|m| m.score))
				.map(|s| (s, k))
		})
		.collect();
	scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
	scored.into_iter().map(|(_, k)| k).collect()
}

/// The slash palette's state ([`super::Chrome::slash`]).
#[derive(Default)]
pub(in crate::markdown) struct Slash {
	/// The open palette.
	open: Option<Open>,
}

/// An open palette.
struct Open {
	/// The `/query` range the choice replaces (document positions).
	range:   TriggerRange,
	/// What was typed after the `/`.
	query:   String,
	/// `div.pop.mde-slash`, the glass.
	pop:     NodeId,
	/// `div.mde-slash-list`, the scroller.
	list:    NodeId,
	/// The entries shown, best first (indexes into [`ENTRIES`]).
	shown:   Vec<usize>,
	/// Their rows.
	rows:    Vec<NodeId>,
	/// The section title above each row that starts a section.
	heads:   Vec<Option<NodeId>>,
	/// The highlighted row.
	index:   usize,
	/// Where the pointer last moved over the palette (viewport px).
	pointer: Option<Vec2>,
	/// The caret and pane rects it was last placed for.
	placed:  Option<(Rect, Rect)>,
}

#[cfg(test)]
impl Slash {
	/// Whether the palette is open.
	const fn is_open(&self) -> bool {
		self.open.is_some()
	}
}

/// A slash trigger event opens, re-filters or closes the palette.
pub(super) fn event(ed: &mut MarkdownEditor, ui: &mut Document, ev: &EditorEvent) -> bool {
	match ev {
		EditorEvent::Trigger { id, range, query } if id == "slash" => {
			let Some(live) = range.resolve(&ed.editor) else {
				return true;
			};
			if in_code(ed, live.start) {
				close(ed, ui);
			} else {
				show(ed, ui, *range, query);
			}
			true
		},
		EditorEvent::TriggerExit { id } if id == "slash" => {
			close(ed, ui);
			true
		},
		_ => false,
	}
}

/// Whether position `pos` is in code (a code block or front matter), where
/// a `/` (or `[[`) is text.
pub(super) fn in_code(ed: &MarkdownEditor, pos: usize) -> bool {
	let doc = &ed.editor.state().doc;
	let pos = pos.min(doc.content().size());
	matches!(doc.resolve(pos).parent().kind(), NodeType::CodeBlock | NodeType::FrontMatter)
}

/// Opens the palette at position `pos` (the block handle's `+`, in the
/// empty block it made): types a `/` there, so the editor's trigger opens
/// it and everything after behaves as for a typed `/`. Only queues the
/// editor's events: the caller drains them (which opens the palette).
/// False when not editable or `pos` is not in text.
pub(in crate::markdown) fn open_at(ed: &mut MarkdownEditor, ui: &mut Document, pos: usize) -> bool {
	let hooks = hooks(ui, ed.root);
	let typed = move |cx: &mut Cx<'_>| {
		let doc = cx.doc();
		if pos > doc.content().size() || !doc.resolve(pos).parent().inline_content() {
			return false;
		}
		cx.apply(|tr| {
			tr.set_selection(Selection::cursor_at(pos));
			tr.insert_text("/", None).scroll_into_view();
			Ok(())
		})
	};
	ed.editor
		.run(ui, typed, &mut ed.kit.views(&hooks))
		.is_some()
}

/// A key press while the palette is open: the moves, ⏎ and Tab. Esc is
/// the editor's (it dismisses the trigger, which closes the palette).
/// Whether it took the key.
pub(super) fn key(
	ed: &mut MarkdownEditor,
	ui: &mut Document,
	press: &KeyPress,
	out: &mut Vec<Did>,
) -> bool {
	let Some(open) = &ed.chrome.slash.open else {
		return false;
	};
	let m = press.mods;
	if m.shift || m.secondary || m.alt || m.primary {
		return false;
	}
	let (n, index) = (open.shown.len(), open.index);
	let to = match press.key {
		Key::Up => index.saturating_sub(1),
		Key::Down => index + 1,
		Key::PageUp => index.saturating_sub(page(ui, open)),
		Key::PageDown => index + page(ui, open),
		Key::Home => 0,
		Key::End => n.saturating_sub(1),
		Key::Enter | Key::Tab => {
			// Nothing matches: the key is the editor's (⏎ splits the
			// block, which ends the trigger).
			return n > 0 && choose(ed, ui, out);
		},
		_ => return false,
	};
	if n > 0
		&& let Some(open) = ed.chrome.slash.open.as_mut()
	{
		highlight(ui, open, to.min(n - 1), true);
	}
	true
}

/// How many rows `PageUp` and `PageDown` move: the rows that fit in the list
/// less one (at least one).
fn page(ui: &mut Document, open: &Open) -> usize {
	let Some(&row) = open.rows.first() else {
		return 1;
	};
	let row_h = ui.box_size(row).h;
	let list_h = ui.box_size(open.list).h;
	if row_h <= 0.0 {
		return 1;
	}
	((list_h / row_h).floor() as usize).saturating_sub(1).max(1)
}

/// Opens the palette for `range` and `query`, or re-filters the open one.
fn show(ed: &mut MarkdownEditor, ui: &mut Document, range: TriggerRange, query: &str) {
	if let Some(open) = &mut ed.chrome.slash.open {
		open.range = range;
		if open.query != query {
			query.clone_into(&mut open.query);
			fill(ui, open);
		}
		return;
	}
	let _span = tracing::debug_span!("md_slash_open", query).entered();
	let (pop, list) = mount(ui, ed.col, ed.root);
	let mut open = Open {
		range,
		query: query.to_owned(),
		pop,
		list,
		shown: Vec::new(),
		rows: Vec::new(),
		heads: Vec::new(),
		index: 0,
		pointer: None,
		placed: None,
	};
	fill(ui, &mut open);
	ed.chrome.slash.open = Some(open);
	light_dismiss(ui, ed.root, pop);
}

/// Input outside the editor (`root`) and palette `pop` closes the palette
/// and dismisses the trigger ([`Document::set_layer_light_dismiss`]); a
/// press in the document moves the caret, which the editor answers.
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
			if ed.chrome.slash.open.is_none() {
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

/// Mounts the glass and its list into column `col` of `root`, with
/// the pointer's handlers.
fn mount(ui: &mut Document, col: NodeId, root: NodeId) -> (NodeId, NodeId) {
	let pop = ui.create(Tag::Div);
	ui.append(col, pop);
	let mut list = NodeId::default();
	aiden_ui::ui!(patch ui, pop =>
		<div class="pop mde-slash">
			<div ref={&mut list} class="mde-slash-list" role="listbox" aria-label={aiden_i18n::tr!("markdown_slash.insert_block")}/>
		</div>
	);
	ui.on_event(pop, EventKind::PointerDown, move |ui, ev| pointer_down(ui, root, ev));
	ui.on_event(pop, EventKind::PointerMove, move |ui, ev| pointer_move(ui, root, ev));
	ui.on_event(pop, EventKind::Wheel, move |ui, ev| wheel(ui, root, ev));
	(pop, list)
}

/// Fills the completion with matching entries, resetting the highlight.
fn fill(ui: &mut Document, open: &mut Open) {
	if let Some(completion) = ui.take_state::<Completion>(open.pop) {
		completion.remove(ui);
	} else {
		ui.remove(open.list);
	}
	open.shown = matching(&open.query);
	open.placed = None;
	open.index = 0;
	open.pointer = None;
	let grouped = open.query.trim().is_empty();
	let rows: Vec<ListboxRow> = open
		.shown
		.iter()
		.map(|&entry| {
			let e = &ENTRIES[entry];
			ListboxRow {
				group: if grouped {
					aiden_i18n::tr!(e.section).into_owned()
				} else {
					String::new()
				},
				icon: Some(e.icon.any()),
				label: aiden_i18n::tr!(e.label_key).into_owned(),
				detail: e.syntax.to_owned(),
				..ListboxRow::default()
			}
		})
		.collect();
	let completion = Completion::mount_in(
		ui,
		open.pop,
		"mde-slash-completion",
		&aiden_i18n::tr!("markdown_slash.insert_block"),
		&rows,
		ENTRIES.len(),
		// The palette's own pointer handlers highlight and choose.
		CompletionPointer::Host,
		CompletionHover::Ignore,
	);
	let list = completion.status_slot();
	ui.add_class(list, "mde-slash-list");
	open.list = list;
	open.rows.clear();
	open.heads.clear();
	let mut previous = None;
	for (k, (&entry, data)) in open.shown.iter().zip(rows).enumerate() {
		let row = completion
			.row(ui, k)
			.expect("completion mounted every entry")
			.root;
		ui.add_class(row, "mi");
		ui.set_attr(row, "aria-label", data.label);
		let head = if grouped && previous != Some(ENTRIES[entry].section) {
			previous = Some(ENTRIES[entry].section);
			ui.children(list)
				.iter()
				.position(|&child| child == row)
				.and_then(|i| i.checked_sub(1))
				.and_then(|i| ui.children(list).get(i).copied())
		} else {
			None
		};
		open.rows.push(row);
		open.heads.push(head);
	}
	if open.shown.is_empty() {
		let none = ui.create(Tag::Div);
		ui.add_class(none, "mde-slash-none");
		ui.set_attr(none, "role", "presentation");
		ui.append_text(none, &aiden_i18n::tr!("markdown_slash.no_blocks_match"));
		ui.append(list, none);
	}
	ui.set_state(open.pop, completion);
	highlight(ui, open, 0, false);
}

/// Highlights row `index`; `reveal`: scrolls the list as little as it
/// takes to show it whole (with its section title when moving onto a
/// section's first row; the list's top for the first row).
fn highlight(ui: &mut Document, open: &mut Open, index: usize, reveal: bool) {
	let up = index < open.index;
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
		return;
	}
	if up && let Some(Some(head)) = open.heads.get(index) {
		scroll_to_show(ui, open.list, *head);
	}
	if let Some(&row) = open.rows.get(index) {
		scroll_to_show(ui, open.list, row);
	}
}

/// Scrolls `list` (only it: never the document) by the least that shows
/// `node` whole.
pub(super) fn scroll_to_show(ui: &mut Document, list: NodeId, node: NodeId) {
	// In layout px (the glass's opening scale aside).
	let y = ui.scrolled_offset_in(node, list)[1];
	let h = ui.box_size(node).h;
	let view = ui.client_size(list).h;
	let top = ui.node(list).scroll[1];
	let to = if y < 0.0 {
		top + y
	} else if y + h > view {
		top + y + h - view
	} else {
		return;
	};
	let max = ui.max_scroll(list)[1];
	ui.set_scroll(list, 0.0, to.clamp(0.0, max.max(0.0)));
}

/// After layout, follow the `/` and fit the list inside the pane.
pub(in crate::markdown) fn follow(ed: &mut MarkdownEditor, ui: &mut Document) {
	let Some(open) = &ed.chrome.slash.open else {
		return;
	};
	let Some(range) = open.range.resolve(&ed.editor) else {
		return;
	};
	let start = range.start;
	let Some(anchor) = ed.editor.coords_at_pos(ui, start, 1) else {
		return;
	};
	let pane = place::pane(ui, ed.root);
	if open.placed == Some((anchor, pane)) {
		return;
	}
	let (pop, list) = (open.pop, open.list);
	fit(ed, ui, anchor, pane, pop, list);
	if let Some(open) = &mut ed.chrome.slash.open {
		open.placed = Some((anchor, pane));
		// The highlighted row stays in view in the resized list.
		if let Some(&row) = open.rows.get(open.index)
			&& open.index > 0
		{
			ui.after_layout(row, move |ui| scroll_to_show(ui, list, row));
		}
	}
}

/// Places palette `pop` (glass around its scrolling `list`) by `anchor`,
/// the caret rect of its trigger's start: below it, above it when there is
/// no room below, as tall as the room in `pane` (at most [`MAX_H`]) and
/// shifted to stay inside the pane.
pub(super) fn fit(
	ed: &MarkdownEditor,
	ui: &mut Document,
	anchor: Rect,
	pane: Rect,
	pop: NodeId,
	list: NodeId,
) {
	let z = ui.node(ed.col).style().computed.zoom();
	let z = if z > 0.0 { z } else { 1.0 };
	// Scroll height includes the clipped rows, so a growing pane can
	// restore the list's natural height without first removing its cap.
	let size = ui.box_size(pop);
	let w = size.w;
	let chrome_h = size.h - ui.box_size(list).h;
	let h = (chrome_h + ui.scroll_size(list).h).min(MAX_H * z);
	let p = place(anchor, [w, h].into(), pane, GAP * z, MARGIN * z, Side::Below);
	let max_h = p.max_h.min(MAX_H * z);
	let col = ui.rect_now(ed.col).raw();
	let aiden_ui::gfx::Vec2 { x, y } = p.local(col, z);
	ui.style(pop).set(P::Left, x).set(P::Top, y);
	ui.style(list)
		.set(P::MaxHeight, ((max_h - chrome_h) / z).floor().max(0.0));
	ui.toggle_class(pop, "above", p.side == Side::Above);
}

/// Closes the palette.
fn close(ed: &mut MarkdownEditor, ui: &mut Document) {
	if let Some(open) = ed.chrome.slash.open.take() {
		ui.hide_top_layer(open.pop);
		if let Some(completion) = ui.take_state::<Completion>(open.pop) {
			completion.remove(ui);
		}
		ui.remove(open.pop);
	}
}

/// Chooses the highlighted entry: one run deletes the `/query` range and
/// makes the block (the Image's picker is the host's, asked after the
/// borrow; math and diagrams open their source). Whether it ran; a block
/// that cannot go here leaves the palette open.
fn choose(ed: &mut MarkdownEditor, ui: &mut Document, out: &mut Vec<Did>) -> bool {
	let Some(open) = &ed.chrome.slash.open else {
		return false;
	};
	let Some(&entry) = open.shown.get(open.index) else {
		return false;
	};
	let block = ENTRIES[entry].block;
	let Some(range) = open.range.resolve(&ed.editor) else {
		close(ed, ui);
		return false;
	};
	let _span = tracing::debug_span!("md_slash_choose", ?block).entered();
	if !ed.editor.can(replace(range.clone(), block)) {
		tracing::debug!("{block:?} does not go here");
		return false;
	}
	close(ed, ui);
	let hooks = hooks(ui, ed.root);
	if ed
		.editor
		.run(ui, replace(range, block), &mut ed.kit.views(&hooks))
		.is_none()
	{
		return false;
	}
	match block {
		Block::Image => out.push(Did::PickImage),
		Block::Math | Block::Mermaid => {
			let at = ed.editor.state().selection.from();
			if let Some(pos) = made_atom(ed, block, at) {
				source::open_at(ed, ui, pos);
			}
		},
		_ => {},
	}
	true
}

/// The choice's command: deletes the `/query` `range`, then makes
/// `block`.
fn replace(range: Range<usize>, block: Block) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| core::delete_range(range.start, range.end)(cx) && make(cx, block)
}

/// Where the math block or mermaid fence a choice made starts: the code
/// block around the caret, or the empty math block nearest `near`.
fn made_atom(ed: &MarkdownEditor, block: Block, near: usize) -> Option<usize> {
	let doc = &ed.editor.state().doc;
	if block == Block::Mermaid {
		let rp = doc.resolve(near.min(doc.content().size()));
		return (rp.depth() > 0 && rp.parent().kind() == NodeType::CodeBlock)
			.then(|| rp.before(rp.depth()));
	}
	let mut best: Option<usize> = None;
	doc.descendants(&mut |node, pos, _, _| {
		if node.kind() == NodeType::MathBlock
			&& matches!(node.attrs(), Attrs::Tex(t) if t.is_empty())
			&& best.is_none_or(|b| pos.abs_diff(near) < b.abs_diff(near))
		{
			best = Some(pos);
		}
		!node.is_textblock()
	});
	best
}

/// Makes `block` at the selection (the `/query` already deleted): already
/// being that block is fine as it is.
fn make(cx: &mut Cx<'_>, block: Block) -> bool {
	match block {
		Block::Text => blocks::set_paragraph(cx) || is(cx, NodeType::Paragraph, None),
		Block::Heading(level) => {
			blocks::set_heading(level)(cx)
				|| is(cx, NodeType::Heading, Some(Attrs::Heading { level, setext: false }))
		},
		Block::Bullet => {
			list_around(cx).is_some_and(|l| l == NodeType::BulletList && !in_task_list(cx))
				|| list::toggle_bullet_list(cx)
		},
		Block::Numbered => {
			list_around(cx) == Some(NodeType::OrderedList) || list::toggle_ordered_list(cx)
		},
		Block::Todo => in_task_list(cx) || list::set_task_list(cx),
		Block::Quote => is(cx, NodeType::Blockquote, None) || blocks::toggle_blockquote(cx),
		Block::Code => blocks::set_code_block("")(cx) || is(cx, NodeType::CodeBlock, None),
		Block::Math => blocks::insert_math_block("")(cx),
		Block::Mermaid => {
			blocks::set_code_block("mermaid")(cx)
				&& cx.apply(|tr| {
					tr.insert_text(MERMAID, None);
					Ok(())
				})
		},
		Block::Table => blocks::insert_table(2, 2, true)(cx),
		Block::Divider => blocks::set_horizontal_rule(cx),
		// The `/query` goes; the picked image follows.
		Block::Image => true,
		Block::Callout(kind) => blocks::set_callout(kind)(cx),
	}
}

/// Whether a node of `kind` (with `attrs`) is around the selection.
fn is(cx: &Cx<'_>, kind: NodeType, attrs: Option<Attrs>) -> bool {
	core::is_node_active(&cx.doc(), cx.selection(), kind, attrs.as_ref())
}

/// The kind of the innermost list around the selection.
fn list_around(cx: &Cx<'_>) -> Option<NodeType> {
	innermost_list(cx).map(|(kind, _)| kind)
}

/// Whether the innermost list around the selection is a to-do list.
fn in_task_list(cx: &Cx<'_>) -> bool {
	innermost_list(cx).is_some_and(|(_, task)| task)
}

/// The innermost list around the selection: its kind and whether it is a
/// to-do list.
fn innermost_list(cx: &Cx<'_>) -> Option<(NodeType, bool)> {
	let doc = cx.doc();
	let rp = cx.selection().rfrom(&doc);
	(1..=rp.depth()).rev().find_map(|d| {
		let node = rp.node(d);
		matches!(node.kind(), NodeType::BulletList | NodeType::OrderedList)
			.then(|| (node.kind(), list::is_task_list(node)))
	})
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
		let Some(open) = ed.chrome.slash.open.as_mut() else {
			return;
		};
		let Some(k) = row_of(ui, open, target) else {
			return;
		};
		highlight(ui, open, k, false);
		if choose(ed, ui, &mut out) {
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
		let Some(open) = ed.chrome.slash.open.as_mut() else {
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
/// document (`overscroll-behavior-y: contain` keeps a scrolling list's
/// overscroll; a list with nothing to scroll, and the glass's padding,
/// take the wheel here).
fn wheel(ui: &mut Document, root: NodeId, ev: &mut Event) {
	let target = ev.target;
	let scrolls = with(ui, root, |ed, ui, _| {
		ed.chrome.slash.open.as_ref().is_some_and(|open| {
			ui.max_scroll(open.list)[1] > 0.0 && ui.closest(target, ".mde-slash-list").is_some()
		})
	});
	if scrolls != Some(true) {
		ev.prevent();
	}
	ev.stop();
}

#[cfg(test)]
mod tests;
