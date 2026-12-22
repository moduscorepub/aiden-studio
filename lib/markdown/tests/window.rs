//! Read-only windows preserve structural geometry and definitions while
//! deferring unseen inline leaf preparation. Full parses remain authoritative.

use std::fmt::Write as _;

use aiden_markdown::{
	Block, Cell, Definitions, Document, ListItem, Options, parse_visible, parse_with,
};

/// The nested list used by the source-window regression.
fn nested<'d, 's>(doc: &'d Document<'s>) -> &'d [ListItem<'s>] {
	let Block::List { items, .. } = &doc.blocks[0] else {
		panic!("outer list");
	};
	let Block::List { items, .. } = &items[0].blocks[1] else {
		panic!("nested list");
	};
	items
}

#[test]
fn nested_list_windows_defer_unseen_inline_content_without_losing_items() {
	let source = format!(
		"- outer\n{}\n[target]: https://example.com/full\n",
		(0..10_500).fold(String::new(), |mut out, i| {
			let _ = writeln!(out, "  - item-{i:05} **strong** [reference][target]");
			out
		})
	);
	let at = source.find("item-09000").expect("match");
	let partial = parse_visible(&source, &Options::default(), &Definitions::default(), at..at + 80);
	let full = parse_with(&source, &Options::default(), &Definitions::default());
	let rows = nested(&partial);
	let expected = nested(&full);
	assert_eq!(rows.len(), 10_500, "deferred rows retain list geometry and ordinals");
	assert!(matches!(&rows[0].blocks[0], Block::Paragraph(content) if content.is_empty()));
	assert_eq!(
		rows[9000], expected[9000],
		"selected rich content and external definitions are exact"
	);
	let next_at = source.find("item-00010").expect("another match");
	let next =
		parse_visible(&source, &Options::default(), &Definitions::default(), next_at..next_at + 80);
	assert_eq!(nested(&next)[10], expected[10], "a previously deferred leaf prepares when revealed");
}

#[test]
fn quoted_table_windows_keep_rows_and_column_shape_without_unseen_inlines() {
	let source = format!(
		"> | Name | Value |\n> |---|---|\n{}",
		(0..10_500).fold(String::new(), |mut out, i| {
			let _ = writeln!(out, "> | row-{i:05} | **value-{i}** |");
			out
		})
	);
	let at = source.find("row-09000").expect("match");
	let doc = parse_visible(&source, &Options::default(), &Definitions::default(), at..at + 30);
	let Block::Quote(blocks) = &doc.blocks[0] else {
		panic!("quote");
	};
	let Block::Table { align, head, rows } = &blocks[0] else {
		panic!("table");
	};
	assert_eq!(align.len(), 2);
	assert_eq!(head.len(), 2);
	assert_eq!(rows.len(), 10_500);
	assert!(matches!(&rows[0][0], Cell::Inline(content) if content.is_empty()));
	let expected = parse_with(
		"| Name | Value |\n|---|---|\n| row-09000 | **value-9000** |\n",
		&Options::default(),
		&Definitions::default(),
	);
	let Block::Table { rows: expected, .. } = &expected.blocks[0] else {
		panic!("expected table");
	};
	assert_eq!(rows[9000], expected[0]);
}

#[test]
fn incomplete_fence_windows_keep_the_entire_copy_source_and_stream_state() {
	let source = format!("```mermaid\n{}", "graph line\n".repeat(10_500));
	let doc = parse_visible(&source, &Options::default(), &Definitions::default(), 0..50);
	let Block::Mermaid { source: body, closed, .. } = &doc.blocks[0] else {
		panic!("fence");
	};
	assert!(!closed);
	assert_eq!(body.lines().count(), 10_500, "windowing does not truncate the model's copy source");
}
