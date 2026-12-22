//! Copying a selection in a document with the Markdown plugin installed
//! ([`aiden_markdown_view::MarkdownCopy`]): blocks apart by a blank line,
//! list markers drawn as `::before` on their items' lines, formulas as their
//! TeX.

use aiden_markdown_view::Markdown;
use aiden_ui::{
	Document, InputEvent, Modifiers, NodeId, Plugin, Pointer, PointerButton, Tag,
	input::selection_text,
};

/// A document styled by `css`, copying as Markdown does.
fn app(css: &str) -> Document {
	let mut doc = Document::new();
	<Markdown as Plugin>::install(&mut doc);
	let errors = doc.add_sheet("copy.css", css);
	assert!(errors.is_empty(), "{errors:?}");
	doc
}

fn el(doc: &mut Document, parent: NodeId, tag: Tag) -> NodeId {
	let node = doc.create(tag);
	doc.append(parent, node);
	node
}

/// A `p` holding `text` in `body`.
fn para(doc: &mut Document, text: &str) -> NodeId {
	let body = doc.body();
	let p = el(doc, body, Tag::P);
	doc.append_text(p, text);
	p
}

/// Drags from the left edge of block `from`'s first line to past the end
/// of block `to`'s last line (its text's start to its end).
fn drag(doc: &mut Document, from: NodeId, to: NodeId) {
	doc.update(0.0);
	let (first, last) = (doc.rect(from).raw(), doc.rect(to).raw());
	let (pointer, mods, button) = (Pointer::MOUSE, Modifiers::default(), PointerButton::Primary);
	let (x, y) = (first.x + 1.0, first.y + 10.0);
	doc.handle_input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
	let (x, y) = (last.x + last.w - 1.0, last.y + last.h - 10.0);
	doc.handle_input(InputEvent::PointerMove { x, y, pointer, mods });
	doc.handle_input(InputEvent::PointerUp { x, y, button, pointer, mods });
}

/// A list drawn as omp's console draws Markdown (`list-style: none`, each
/// item's `-` an absolutely positioned `::before`, its text a block
/// `span.li-t`), with a nested list of `·` items. Returns the items'
/// `span.li-t`s.
fn console_list(doc: &mut Document, parent: NodeId, items: &[(&str, &[&str])]) -> Vec<NodeId> {
	let ul = el(doc, parent, Tag::Ul);
	let mut texts = Vec::new();
	for &(text, nested) in items {
		let li = el(doc, ul, Tag::Li);
		let t = el(doc, li, Tag::Span);
		doc.add_class(t, "li-t");
		doc.append_text(t, text);
		texts.push(t);
		if !nested.is_empty() {
			console_list(doc, t, &nested.iter().map(|&n| (n, &[][..])).collect::<Vec<_>>());
		}
	}
	texts
}

const CONSOLE_LISTS: &str = "html,body{margin:0;font:16px/20px \
                             sans-serif}p{margin:0}ul{list-style:none;padding-left:0;margin:\
                             0}li{position:relative;padding-left:16px}li::before{content:'-';\
                             position:absolute;left:0;top:0}ul ul > \
                             li::before{content:'\u{b7}'}.li-t{display:block}";

/// Copied Markdown keeps its paragraphs apart by a blank line and each
/// `::before` list marker on its item's line (aiden-sdk#152).
#[test]
fn copied_markdown_keeps_paragraphs_apart_and_before_markers_on_their_lines() {
	let mut doc = app(CONSOLE_LISTS);
	let body = doc.body();
	let first = para(&mut doc, "Weekly status");
	para(&mut doc, "The import job is done and validated.");
	para(&mut doc, "Validated so far:");
	console_list(&mut doc, body, &[
		("The parser reads every record and reports bad rows.", &[]),
		("The loader retries failed batches and resumes after a restart.", &[]),
	]);
	para(&mut doc, "Next steps:");
	let last = console_list(&mut doc, body, &[("Run the full import against staging.", &[])]);
	drag(&mut doc, first, last[0]);
	assert_eq!(
		selection_text(&doc),
		"Weekly status\n\nThe import job is done and validated.\n\nValidated so far:\n\n- The \
		 parser reads every record and reports bad rows.\n- The loader retries failed batches and \
		 resumes after a restart.\n\nNext steps:\n\n- Run the full import against staging."
	);
}

/// A copied nested list drawn with `::before` markers keeps each marker on
/// its item's line, nested items indented under their parent's text.
#[test]
fn a_copied_nested_list_indents_its_items_under_their_parent() {
	let mut doc = app(CONSOLE_LISTS);
	let body = doc.body();
	let items = console_list(&mut doc, body, &[
		("item one", &["bullet item", "bullet item"]),
		("item two", &[]),
	]);
	drag(&mut doc, items[0], items[1]);
	assert_eq!(
		selection_text(&doc),
		"item one\n  \u{b7} bullet item\n  \u{b7} bullet item\n- item two"
	);
}

/// An empty item copies as its marker alone on its line; one whose nested
/// list starts on its line keeps both markers there.
#[test]
fn a_copied_empty_item_keeps_its_own_line() {
	let mut doc = app(CONSOLE_LISTS);
	let body = doc.body();
	let items =
		console_list(&mut doc, body, &[("first", &[]), ("", &[]), ("", &["nested"]), ("last", &[])]);
	drag(&mut doc, items[0], items[3]);
	assert_eq!(selection_text(&doc), "first\n-\n- \u{b7} nested\n- last");
}

/// A table between paragraphs copies as tab-separated rows set apart by
/// blank lines.
#[test]
fn a_copied_table_is_set_apart_from_its_paragraphs() {
	let mut doc = app("html,body{margin:0;font:16px/20px sans-serif}p{margin:0}");
	let body = doc.body();
	let before = para(&mut doc, "intro");
	let table = el(&mut doc, body, Tag::Table);
	let rows = [["a", "b", "c"], ["", "2", "3"], ["x", "", "z"]];
	let mut cells = Vec::new();
	for row in rows {
		let tr = el(&mut doc, table, Tag::Tr);
		for text in row {
			let td = el(&mut doc, tr, Tag::Td);
			if !text.is_empty() {
				doc.append_text(td, text);
			}
			cells.push(td);
		}
	}
	let two = el(&mut doc, cells[4], Tag::P);
	doc.append_text(two, "more");
	let after = para(&mut doc, "outro");
	drag(&mut doc, before, after);
	assert_eq!(selection_text(&doc), "intro\n\na\tb\tc\n\t2 more\t3\nx\t\tz\n\noutro");
}

/// A selection spanning a typeset formula copies its TeX in place: inline
/// within its line, a block formula on a line of its own, set apart from
/// the paragraphs around it.
#[test]
fn a_copied_formula_is_its_source() {
	let mut doc = app(
		"html,body{margin:0;font:16px/20px \
		 sans-serif}p{margin:0}.block{display:block}svg{width:20px;height:10px}",
	);
	let body = doc.body();
	let p = para(&mut doc, "area ");
	let inline = el(&mut doc, p, Tag::Svg);
	doc.set_copy_text(inline, Some("$\\pi r^2$".into()));
	doc.append_text(p, " here");
	let display = el(&mut doc, body, Tag::Div);
	let block = el(&mut doc, display, Tag::Svg);
	doc.add_class(block, "block");
	doc.set_copy_text(block, Some("$$e^{i\\pi}$$".into()));
	let after = para(&mut doc, "done");
	drag(&mut doc, p, after);
	assert_eq!(selection_text(&doc), "area $\\pi r^2$ here\n\n$$e^{i\\pi}$$\n\ndone");
}
