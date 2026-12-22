//! Tests ported from `prosemirror-commands/test/test-commands.ts`, adapted to
//! the Markdown schema (`image` → `img()`, `horizontal_rule` → `hr()`,
//! `code_block` → `pre!`, list items hold `paragraph block*`).
//!
//! Skipped cases (the Markdown schema cannot express them):
//! - joinBackward "can join single-textblock-child nodes": needs a custom
//!   schema (`block` holding exactly one `para`).
//! - splitBlock "splits a paragraph from a heading when a double heading isn't
//!   allowed", "won't try to reset the type of an empty leftover when the
//!   schema forbids it", "can split an inline node", "prefers textblocks": need
//!   custom schemas (`doc: heading block*`, inline nodes with content, `doc:
//!   para* section*`).
//! - toggleMark "enters inline atoms by default", "doesn't enter inline
//!   atoms…", "can apply styles inside inline atoms", "can add a mark even if
//!   already active inside an inline atom", "doesn't enter inline atoms to
//!   remove a mark…": need an inline atom with content (a footnote); this
//!   schema's inline atoms are leaves.
//!
//! Adapted: joinBackward "doesn't return true on empty blocks that can't be
//! deleted" builds its nested item as `li(p("b"))` (the original's `li("b")`
//! is invalid content).

use crate::edit::{
	builder::{
		Built, blockquote, code_attrs, doc_, em, h1, heading, hr, img, li, ol, p, plain, pre, strong,
		ul,
	},
	commands::{
		Cx,
		base::{
			ToggleMarkOptions, auto_join, create_paragraph_near, delete_selection, join_backward,
			join_down, join_forward, join_textblock_backward, join_textblock_forward, join_up, lift,
			lift_empty_block, select_node_backward, select_node_forward, select_parent_node,
			select_textblock_end, select_textblock_start, set_block_type, split_block, split_block_as,
			split_block_keep_marks, toggle_mark, wrap_in,
		},
		run,
	},
	model::{MarkType, Node, NodeType},
	state::{EditorState, Selection},
};

/// The selection `<a>` (and `<b>`) describe: text in inline content, a
/// node selection otherwise; the document start without tags.
fn sel_for(doc: &Built) -> Selection {
	let node = doc.node();
	match doc.try_tag("a") {
		Some(a) => {
			if node.resolve(a).parent().inline_content() {
				Selection::text(a, doc.try_tag("b").unwrap_or(a))
			} else {
				Selection::node(node, a)
			}
		},
		None => Selection::at_start(node),
	}
}

/// A state of `doc` with its tagged selection.
fn mk_state(doc: &Built) -> EditorState {
	EditorState::with_selection(doc.node().clone(), sel_for(doc))
}

/// Runs `cmd` on `doc`'s state; the state after (unchanged when it fails).
fn exec(state: &EditorState, cmd: impl Fn(&mut Cx<'_>) -> bool) -> EditorState {
	match run(state, cmd, None) {
		Some(tr) => state.apply(tr),
		None => state.clone(),
	}
}

/// Runs `cmd` on `doc` and checks the document becomes `result` (unchanged
/// for `None`, where the command must also fail), with `result`'s tagged
/// selection when it has one.
fn apply(doc: &Built, cmd: impl Fn(&mut Cx<'_>) -> bool, result: Option<&Built>) {
	let state = mk_state(doc);
	let tr = run(&state, cmd, None);
	match result {
		None => {
			if let Some(tr) = tr {
				assert_eq!(tr.doc(), doc.node(), "command should not change the document");
			}
		},
		Some(want) => {
			let tr = tr.expect("command should apply");
			let after = state.apply(tr);
			assert_eq!(&after.doc, want.node());
			if want.try_tag("a").is_some() {
				assert_eq!(after.selection, sel_for(want));
			}
		},
	}
}

// ---- joinBackward ----

#[test]
fn join_backward_joins_paragraphs() {
	apply(&doc_![p!["hi"], p!["<a>there"]], join_backward, Some(&doc_![p!["hithere"]]));
}

#[test]
fn join_backward_out_of_nested_node() {
	apply(
		&doc_![p!["hi"], blockquote![p!["<a>there"]]],
		join_backward,
		Some(&doc_![p!["hi"], p!["there"]]),
	);
}

#[test]
fn join_backward_into_adjacent_wrapper() {
	apply(
		&doc_![blockquote![p!["hi"]], p!["<a>there"]],
		join_backward,
		Some(&doc_![blockquote![p!["hi"], p!["there"]]]),
	);
}

#[test]
fn join_backward_into_wrapper_from_another_wrapper() {
	apply(
		&doc_![blockquote![p!["hi"]], blockquote![p!["<a>there"]]],
		join_backward,
		Some(&doc_![blockquote![p!["hi"], p!["there"]]]),
	);
}

#[test]
fn join_backward_joins_wrapper_to_subsequent() {
	apply(
		&doc_![blockquote![p!["hi"]], p!["<a>there"], blockquote![p!["x"]]],
		join_backward,
		Some(&doc_![blockquote![p!["hi"], p!["there"], p!["x"]]]),
	);
}

#[test]
fn join_backward_into_list_item() {
	apply(
		&doc_![ul![li![p!["hi"]]], p!["<a>there"]],
		join_backward,
		Some(&doc_![ul![li![p!["hi"]], li![p!["there"]]]]),
	);
}

#[test]
fn join_backward_joins_lists() {
	apply(
		&doc_![ul![li![p!["hi"]]], ul![li![p!["<a>there"]]]],
		join_backward,
		Some(&doc_![ul![li![p!["hi"]], li![p!["there"]]]]),
	);
}

#[test]
fn join_backward_joins_list_items() {
	apply(
		&doc_![ul![li![p!["hi"]], li![p!["<a>there"]]]],
		join_backward,
		Some(&doc_![ul![li![p!["hi"], p!["there"]]]]),
	);
}

#[test]
fn join_backward_lifts_out_of_list_at_start() {
	apply(&doc_![ul![li![p!["<a>there"]]]], join_backward, Some(&doc_![p!["<a>there"]]));
}

#[test]
fn join_backward_joins_lists_before_and_after() {
	apply(
		&doc_![ul![li![p!["hi"]]], p!["<a>there"], ul![li![p!["x"]]]],
		join_backward,
		Some(&doc_![ul![li![p!["hi"]], li![p!["there"]], li![p!["x"]]]]),
	);
}

#[test]
fn join_backward_deletes_leaf_before() {
	apply(&doc_![hr(), p!["<a>there"]], join_backward, Some(&doc_![p!["there"]]));
}

#[test]
fn join_backward_lifts_before_deleting() {
	apply(&doc_![hr(), blockquote![p!["<a>there"]]], join_backward, Some(&doc_![hr(), p!["there"]]));
}

#[test]
fn join_backward_nothing_at_doc_start() {
	apply(&doc_![p!["<a>foo"]], join_backward, None);
}

#[test]
fn join_backward_not_on_undeletable_empty_block() {
	apply(&doc_![p!["a"], ul![li![p!["<a>"], ul![li![p!["b"]]]]]], join_backward, None);
}

#[test]
fn join_backward_does_not_join_different_types() {
	apply(
		&doc_![ul![li![p!["a"]]], p!["<a>"], ol![li![p!["b"]]]],
		join_backward,
		Some(&doc_![ul![li![p!["a"]], li![p!["<a>"]]], ol![li![p!["b"]]]]),
	);
}

// ---- joinTextblockBackward ----

#[test]
fn join_textblock_backward_paragraphs() {
	apply(&doc_![p!["hi"], p!["<a>there"]], join_textblock_backward, Some(&doc_![p!["hi<a>there"]]));
}

#[test]
fn join_textblock_backward_second_wrapped() {
	apply(
		&doc_![p!["hi"], ul![li![p!["<a>there"]]]],
		join_textblock_backward,
		Some(&doc_![p!["hi<a>there"]]),
	);
}

#[test]
fn join_textblock_backward_first_wrapped() {
	apply(
		&doc_![blockquote![p!["hi"]], p!["<a>there"]],
		join_textblock_backward,
		Some(&doc_![blockquote![p!["hi<a>there"]]]),
	);
}

#[test]
fn join_textblock_backward_nothing_at_doc_start() {
	apply(&doc_![p!["<a>foo"]], join_textblock_backward, None);
}

#[test]
fn join_textblock_backward_inside_nested_block() {
	apply(
		&doc_![blockquote![blockquote![p!["hi"]], p!["<a>there"]]],
		join_textblock_backward,
		Some(&doc_![blockquote![blockquote![p!["hi<a>there"]]]]),
	);
}

// ---- selectNodeBackward ----

#[test]
fn select_node_backward_selects_node_before_cut() {
	apply(
		&doc_![blockquote![p!["a"]], blockquote![p!["<a>b"]]],
		select_node_backward,
		Some(&doc_!["<a>", blockquote![p!["a"]], blockquote![p!["b"]]]),
	);
}

#[test]
fn select_node_backward_nothing_mid_textblock() {
	apply(&doc_![p!["a<a>b"]], select_node_backward, None);
}

#[test]
fn select_node_backward_from_gap_cursor() {
	let d = doc_![hr(), "<a>", hr()];
	let state = EditorState::with_selection(d.node().clone(), Selection::gap(d.tag("a")));
	let after = exec(&state, select_node_backward);
	assert_eq!(after.selection, Selection::node(d.node(), 0));
}

// ---- deleteSelection ----

#[test]
fn delete_selection_part_of_text() {
	apply(&doc_![p!["f<a>o<b>o"]], delete_selection, Some(&doc_![p!["fo"]]));
}

#[test]
fn delete_selection_across_blocks() {
	apply(&doc_![p!["f<a>oo"], p!["ba<b>r"]], delete_selection, Some(&doc_![p!["fr"]]));
}

#[test]
fn delete_selection_node() {
	apply(&doc_![p!["foo"], "<a>", hr()], delete_selection, Some(&doc_![p!["foo"]]));
}

#[test]
fn delete_selection_moves_selection_after() {
	apply(
		&doc_![p!["a"], "<a>", p!["b"], blockquote![p!["c"]]],
		delete_selection,
		Some(&doc_![p!["a"], blockquote![p!["<a>c"]]]),
	);
}

#[test]
fn delete_selection_moves_selection_before_at_end() {
	apply(&doc_![p!["a"], "<a>", p!["b"]], delete_selection, Some(&doc_![p!["a<a>"]]));
}

// ---- joinForward ----

#[test]
fn join_forward_joins_textblocks() {
	apply(&doc_![p!["foo<a>"], p!["bar"]], join_forward, Some(&doc_![p!["foobar"]]));
}

#[test]
fn join_forward_keeps_second_type_when_first_empty() {
	apply(&doc_![p!["x"], p!["<a>"], h1!["hi"]], join_forward, Some(&doc_![p!["x"], h1!["<a>hi"]]));
}

#[test]
fn join_forward_clears_disallowed_nodes() {
	apply(&doc_![pre!["foo<a>"], p!["bar", img()]], join_forward, Some(&doc_![pre!["foo<a>bar"]]));
}

#[test]
fn join_forward_nothing_at_doc_end() {
	apply(&doc_![p!["foo<a>"]], join_forward, None);
}

#[test]
fn join_forward_deletes_leaf_after() {
	apply(&doc_![p!["foo<a>"], hr(), p!["bar"]], join_forward, Some(&doc_![p!["foo"], p!["bar"]]));
}

#[test]
fn join_forward_pulls_next_block_into_item() {
	apply(
		&doc_![ul![li![p!["a<a>"]], li![p!["b"]]]],
		join_forward,
		Some(&doc_![ul![li![p!["a"], p!["b"]]]]),
	);
}

#[test]
fn join_forward_joins_blocks_in_item() {
	apply(&doc_![ul![li![p!["a<a>"], p!["b"]]]], join_forward, Some(&doc_![ul![li![p!["ab"]]]]));
}

#[test]
fn join_forward_pulls_next_block_into_quote() {
	apply(
		&doc_![blockquote![p!["foo<a>"]], p!["bar"]],
		join_forward,
		Some(&doc_![blockquote![p!["foo<a>"], p!["bar"]]]),
	);
}

#[test]
fn join_forward_joins_quotes() {
	apply(
		&doc_![blockquote![p!["hi<a>"]], blockquote![p!["there"]]],
		join_forward,
		Some(&doc_![blockquote![p!["hi"], p!["there"]]]),
	);
}

#[test]
fn join_forward_pulls_next_block_out_of_quote() {
	apply(
		&doc_![p!["foo<a>"], blockquote![p!["bar"]]],
		join_forward,
		Some(&doc_![p!["foo"], p!["bar"]]),
	);
}

#[test]
fn join_forward_joins_lists() {
	apply(
		&doc_![ul![li![p!["hi<a>"]]], ul![li![p!["there"]]]],
		join_forward,
		Some(&doc_![ul![li![p!["hi"]], li![p!["there"]]]]),
	);
}

#[test]
fn join_forward_nothing_nested_at_doc_end() {
	apply(&doc_![ul![li![p!["there<a>"]]]], join_forward, None);
}

#[test]
fn join_forward_deletes_leaf_at_doc_end() {
	apply(&doc_![p!["there<a>"], hr()], join_forward, Some(&doc_![p!["there"]]));
}

#[test]
fn join_forward_moves_before_deleting_leaf() {
	apply(
		&doc_![blockquote![p!["there<a>"]], hr()],
		join_forward,
		Some(&doc_![blockquote![p!["there"], hr()]]),
	);
}

#[test]
fn join_forward_nothing_when_cannot_join() {
	apply(&doc_![p!["foo<a>"], ul![li![p!["bar"], ul![li![p!["baz"]]]]]], join_forward, None);
}

// ---- joinTextblockForward ----

#[test]
fn join_textblock_forward_paragraphs() {
	apply(&doc_![p!["hi<a>"], p!["there"]], join_textblock_forward, Some(&doc_![p!["hi<a>there"]]));
}

#[test]
fn join_textblock_forward_second_wrapped() {
	apply(
		&doc_![p!["hi<a>"], ul![li![p!["there"]]]],
		join_textblock_forward,
		Some(&doc_![p!["hi<a>there"]]),
	);
}

#[test]
fn join_textblock_forward_first_wrapped() {
	apply(
		&doc_![blockquote![p!["hi<a>"]], p!["there"]],
		join_textblock_forward,
		Some(&doc_![blockquote![p!["hi<a>there"]]]),
	);
}

#[test]
fn join_textblock_forward_nothing_at_doc_end() {
	apply(&doc_![p!["foo<a>"]], join_textblock_forward, None);
}

// ---- selectNodeForward ----

#[test]
fn select_node_forward_selects_next_node() {
	let d = doc_![p!["foo<a>"], ul![li![p!["bar"], ul![li![p!["baz"]]]]]];
	let after = exec(&mk_state(&d), select_node_forward);
	assert_eq!(&after.doc, d.node());
	assert_eq!(after.selection, Selection::node(d.node(), 5));
}

#[test]
fn select_node_forward_nothing_at_doc_end() {
	apply(&doc_![p!["foo<a>"]], select_node_forward, None);
}

// ---- joinUp ----

#[test]
fn join_up_joins_identical_parents() {
	apply(
		&doc_![blockquote![p!["foo"]], blockquote![p!["<a>bar"]]],
		join_up,
		Some(&doc_![blockquote![p!["foo"], p!["<a>bar"]]]),
	);
}

#[test]
fn join_up_nothing_in_first_block() {
	apply(&doc_![blockquote![p!["<a>foo"]], blockquote![p!["bar"]]], join_up, None);
}

#[test]
fn join_up_joins_lists() {
	apply(
		&doc_![ul![li![p!["foo"]]], ul![li![p!["<a>bar"]]]],
		join_up,
		Some(&doc_![ul![li![p!["foo"]], li![p!["bar"]]]]),
	);
}

#[test]
fn join_up_joins_list_items() {
	apply(
		&doc_![ul![li![p!["foo"]], li![p!["<a>bar"]]]],
		join_up,
		Some(&doc_![ul![li![p!["foo"], p!["bar"]]]]),
	);
}

#[test]
fn join_up_ignores_ancestors_of_selected_block() {
	apply(&doc_![ul![li![p!["foo"]], li!["<a>", p!["bar"]]]], join_up, None);
}

#[test]
fn join_up_joins_selected_blocks() {
	apply(
		&doc_![ul![li![p!["foo"]], "<a>", li![p!["bar"]]]],
		join_up,
		Some(&doc_![ul!["<a>", li![p!["foo"], p!["bar"]]]]),
	);
}

// ---- joinDown ----

#[test]
fn join_down_joins_parents() {
	apply(
		&doc_![blockquote![p!["foo<a>"]], blockquote![p!["bar"]]],
		join_down,
		Some(&doc_![blockquote![p!["foo<a>"], p!["bar"]]]),
	);
}

#[test]
fn join_down_not_with_block_before() {
	apply(&doc_![blockquote![p!["foo"]], blockquote![p!["<a>bar"]]], join_down, None);
}

#[test]
fn join_down_joins_lists() {
	apply(
		&doc_![ul![li![p!["foo<a>"]]], ul![li![p!["bar"]]]],
		join_down,
		Some(&doc_![ul![li![p!["foo"]], li![p!["bar"]]]]),
	);
}

#[test]
fn join_down_joins_list_items() {
	apply(
		&doc_![ul![li![p!["<a>foo"]], li![p!["bar"]]]],
		join_down,
		Some(&doc_![ul![li![p!["foo"], p!["bar"]]]]),
	);
}

#[test]
fn join_down_ignores_parents_of_selected_node() {
	apply(&doc_![ul![li!["<a>", p!["foo"]], li![p!["bar"]]]], join_down, None);
}

#[test]
fn join_down_joins_selected_nodes() {
	apply(
		&doc_![ul!["<a>", li![p!["foo"]], li![p!["bar"]]]],
		join_down,
		Some(&doc_![ul!["<a>", li![p!["foo"], p!["bar"]]]]),
	);
}

// ---- lift ----

#[test]
fn lift_out_of_parent() {
	apply(&doc_![blockquote![p!["<a>foo"]]], lift, Some(&doc_![p!["<a>foo"]]));
}

#[test]
fn lift_splits_parent() {
	apply(
		&doc_![blockquote![p!["foo"], p!["<a>bar"], p!["baz"]]],
		lift,
		Some(&doc_![blockquote![p!["foo"]], p!["bar"], blockquote![p!["baz"]]]),
	);
}

#[test]
fn lift_out_of_list() {
	apply(&doc_![ul![li![p!["<a>foo"]]]], lift, Some(&doc_![p!["foo"]]));
}

#[test]
fn lift_nothing_for_top_level() {
	apply(&doc_![p!["<a>foo"]], lift, None);
}

#[test]
fn lift_out_of_innermost_parent() {
	apply(
		&doc_![blockquote![ul![li![p!["foo<a>"]]]]],
		lift,
		Some(&doc_![blockquote![p!["foo<a>"]]]),
	);
}

#[test]
fn lift_node_selection() {
	apply(
		&doc_![blockquote!["<a>", ul![li![p!["foo"]]]]],
		lift,
		Some(&doc_!["<a>", ul![li![p!["foo"]]]]),
	);
}

#[test]
fn lift_out_of_nested_list() {
	apply(
		&doc_![ul![li![p!["one"], ul![li![p!["<a>sub1"]], li![p!["sub2"]]]], li![p!["two"]]]],
		lift,
		Some(&doc_![ul![li![p!["one"], p!["<a>sub1"], ul![li![p!["sub2"]]]], li![p!["two"]]]]),
	);
}

// ---- wrapIn ----

#[test]
fn wrap_in_paragraph() {
	apply(
		&doc_![p!["fo<a>o"]],
		wrap_in(NodeType::Blockquote, None),
		Some(&doc_![blockquote![p!["foo"]]]),
	);
}

#[test]
fn wrap_in_multiple_paragraphs() {
	apply(
		&doc_![p!["fo<a>o"], p!["bar"], p!["ba<b>z"], p!["quux"]],
		wrap_in(NodeType::Blockquote, None),
		Some(&doc_![blockquote![p!["foo"], p!["bar"], p!["baz"]], p!["quux"]]),
	);
}

#[test]
fn wrap_in_already_wrapped() {
	apply(
		&doc_![blockquote![p!["fo<a>o"]]],
		wrap_in(NodeType::Blockquote, None),
		Some(&doc_![blockquote![blockquote![p!["foo"]]]]),
	);
}

#[test]
fn wrap_in_node_selection() {
	apply(
		&doc_!["<a>", ul![li![p!["foo"]]]],
		wrap_in(NodeType::Blockquote, None),
		Some(&doc_![blockquote![ul![li![p!["foo"]]]]]),
	);
}

// ---- splitBlock ----

#[test]
fn split_block_at_end() {
	apply(&doc_![p!["foo<a>"]], split_block, Some(&doc_![p!["foo"], p![]]));
}

#[test]
fn split_block_in_middle() {
	apply(&doc_![p!["foo<a>bar"]], split_block, Some(&doc_![p!["foo"], p!["bar"]]));
}

#[test]
fn split_block_paragraph_from_heading() {
	apply(&doc_![h1!["foo<a>"]], split_block, Some(&doc_![h1!["foo"], p![]]));
}

#[test]
fn split_block_heading_in_middle() {
	apply(&doc_![h1!["foo<a>bar"]], split_block, Some(&doc_![h1!["foo"], h1!["bar"]]));
}

#[test]
fn split_block_deletes_selection() {
	apply(&doc_![p!["fo<a>ob<b>ar"]], split_block, Some(&doc_![p!["fo"], p!["ar"]]));
}

#[test]
fn split_block_splits_parent_of_selected_node() {
	apply(
		&doc_![ol![li![p!["a"]], "<a>", li![p!["b"]], li![p!["c"]]]],
		split_block,
		Some(&doc_![ol![li![p!["a"]]], ol![li![p!["b"]], li![p!["c"]]]]),
	);
}

#[test]
fn split_block_not_parent_at_start() {
	apply(&doc_![ol!["<a>", li![p!["a"]], li![p!["b"]], li![p!["c"]]]], split_block, None);
}

#[test]
fn split_block_paragraph_at_textblock_start() {
	apply(&doc_![h1!["<a>foo"]], split_block, Some(&doc_![p![], h1!["foo"]]));
}

// ---- splitBlockAs ----

#[test]
fn split_block_as_type() {
	apply(
		&doc_![p!["on<a>e"]],
		split_block_as(|_, _, _| Some((NodeType::Heading, Some(heading(1))))),
		Some(&doc_![p!["on"], h1!["<a>e"]]),
	);
}

#[test]
fn split_block_as_end_flag() {
	apply(
		&doc_![p!["one<a>"]],
		split_block_as(|_, at_end, _| at_end.then_some((NodeType::CodeBlock, Some(code_attrs())))),
		Some(&doc_![p!["one"], pre!["<a>"]]),
	);
}

// ---- splitBlockKeepMarks ----

#[test]
fn split_block_keep_marks_after_marked_text() {
	let state = mk_state(&doc_![p![strong!["foo<a>"], "bar"]]);
	let state = exec(&state, split_block_keep_marks);
	assert_eq!(state.stored_marks.as_ref().map(|m| m.len()), Some(1));
}

#[test]
fn split_block_keep_marks_preserves_stored() {
	let state = mk_state(&doc_![p![em!["foo<a>"]]]);
	let state = exec(&state, toggle_mark(plain(MarkType::Strong), ToggleMarkOptions::default()));
	let state = exec(&state, split_block_keep_marks);
	assert_eq!(state.stored_marks.as_ref().map(|m| m.len()), Some(2));
}

// ---- liftEmptyBlock ----

#[test]
fn lift_empty_block_splits_parent_with_siblings_before() {
	apply(
		&doc_![blockquote![p!["foo"], p!["<a>"], p!["bar"]]],
		lift_empty_block,
		Some(&doc_![blockquote![p!["foo"]], blockquote![p![], p!["bar"]]]),
	);
}

#[test]
fn lift_empty_block_lifts_last_child() {
	apply(
		&doc_![blockquote![p!["foo"], p!["<a>"]]],
		lift_empty_block,
		Some(&doc_![blockquote![p!["foo"]], p![]]),
	);
}

#[test]
fn lift_empty_block_lifts_only_child() {
	apply(
		&doc_![blockquote![p!["foo"]], blockquote![p!["<a>"]]],
		lift_empty_block,
		Some(&doc_![blockquote![p!["foo"]], p!["<a>"]]),
	);
}

#[test]
fn lift_empty_block_respects_schema() {
	apply(&doc_![ul![li![p!["<a>foo"], blockquote![p!["bar"]]]]], lift_empty_block, None);
}

#[test]
fn lift_empty_block_out_of_list() {
	apply(
		&doc_![ul![li![p!["hi"]], li![p!["<a>"]]]],
		lift_empty_block,
		Some(&doc_![ul![li![p!["hi"]]], p![]]),
	);
}

// ---- createParagraphNear ----

#[test]
fn create_paragraph_near_before_first() {
	apply(&doc_!["<a>", hr(), hr()], create_paragraph_near, Some(&doc_![p![], hr(), hr()]));
}

#[test]
fn create_paragraph_near_after_lone_node() {
	apply(&doc_!["<a>", hr()], create_paragraph_near, Some(&doc_![hr(), p![]]));
}

#[test]
fn create_paragraph_near_after_node_not_at_start() {
	apply(&doc_![p![], "<a>", hr()], create_paragraph_near, Some(&doc_![p![], hr(), p![]]));
}

// ---- setBlockType ----

/// `setBlockType(heading, {level: 1})`.
fn set_heading(cx: &mut Cx<'_>) -> bool {
	set_block_type(NodeType::Heading, Some(heading(1)))(cx)
}

/// `setBlockType(paragraph)`.
fn set_para(cx: &mut Cx<'_>) -> bool {
	set_block_type(NodeType::Paragraph, None)(cx)
}

/// `setBlockType(code_block)`.
fn set_code(cx: &mut Cx<'_>) -> bool {
	set_block_type(NodeType::CodeBlock, Some(code_attrs()))(cx)
}

#[test]
fn set_block_type_paragraph() {
	apply(&doc_![p!["fo<a>o"]], set_heading, Some(&doc_![h1!["foo"]]));
}

#[test]
fn set_block_type_code_block() {
	apply(&doc_![pre!["fo<a>o"]], set_heading, Some(&doc_![h1!["foo"]]));
}

#[test]
fn set_block_type_heading_to_paragraph() {
	apply(&doc_![h1!["fo<a>o"]], set_para, Some(&doc_![p!["foo"]]));
}

#[test]
fn set_block_type_preserves_marks() {
	apply(&doc_![h1!["fo<a>o", em!["bar"]]], set_para, Some(&doc_![p!["foo", em!["bar"]]]));
}

#[test]
fn set_block_type_node_selection() {
	apply(&doc_!["<a>", h1!["foo"]], set_para, Some(&doc_![p!["foo"]]));
}

#[test]
fn set_block_type_to_code_block() {
	apply(&doc_![h1!["fo<a>o"]], set_code, Some(&doc_![pre!["foo"]]));
}

#[test]
fn set_block_type_clears_marks() {
	apply(&doc_![p!["fo<a>o", em!["bar"]]], set_code, Some(&doc_![pre!["foobar"]]));
}

#[test]
fn set_block_type_multiple_blocks() {
	apply(
		&doc_![p!["a<a>bc"], p!["def"], ul![li![p!["ghi"], p!["jk<b>l"]]]],
		set_code,
		Some(&doc_![pre!["a<a>bc"], pre!["def"], ul![li![p!["ghi"], pre!["jk<b>l"]]]]),
	);
}

#[test]
fn set_block_type_false_when_already() {
	apply(&doc_![pre!["a<a>bc"], pre!["de<b>f"]], set_code, None);
}

#[test]
fn set_block_type_false_when_cannot_change() {
	apply(&doc_![ul![p!["a<a>b<b>c"], p!["def"]]], set_code, None);
}

// ---- selectParentNode ----

#[test]
fn select_parent_node_textblock() {
	apply(
		&doc_![ul![li![p!["foo"], p!["b<a>ar"]], li![p!["baz"]]]],
		select_parent_node,
		Some(&doc_![ul![li![p!["foo"], "<a>", p!["bar"]], li![p!["baz"]]]]),
	);
}

#[test]
fn select_parent_node_one_level_up() {
	apply(
		&doc_![ul![li![p!["foo"], "<a>", p!["bar"]], li![p!["baz"]]]],
		select_parent_node,
		Some(&doc_![ul!["<a>", li![p!["foo"], p!["bar"]], li![p!["baz"]]]]),
	);
}

#[test]
fn select_parent_node_further_up() {
	apply(
		&doc_![ul!["<a>", li![p!["foo"], p!["bar"]], li![p!["baz"]]]],
		select_parent_node,
		Some(&doc_!["<a>", ul![li![p!["foo"], p!["bar"]], li![p!["baz"]]]]),
	);
}

#[test]
fn select_parent_node_stops_at_top() {
	apply(&doc_!["<a>", ul![li![p!["foo"], p!["bar"]], li![p!["baz"]]]], select_parent_node, None);
}

// ---- autoJoin ----

/// `["bullet_list"]` as an `isJoinable` predicate.
fn bullet_lists(a: &Node, _: &Node) -> bool {
	a.kind() == NodeType::BulletList
}

#[test]
fn auto_join_lists_deleting_paragraph_between() {
	apply(
		&doc_![ul![li![p!["a"]]], "<a>", p!["b"], ul![li![p!["c"]]]],
		auto_join(delete_selection, bullet_lists),
		Some(&doc_![ul![li![p!["a"]], li![p!["c"]]]]),
	);
}

#[test]
fn auto_join_not_deleting_item_inside() {
	apply(
		&doc_![ul![li![p!["a"]], "<a>", li![p!["b"]]], ul![li![p!["c"]]]],
		auto_join(delete_selection, bullet_lists),
		Some(&doc_![ul![li![p!["a"]]], ul![li![p!["c"]]]]),
	);
}

#[test]
fn auto_join_wrapping_after_list() {
	apply(
		&doc_![ul![li![p!["a"]]], p!["b<a>"]],
		auto_join(wrap_in(NodeType::BulletList, None), bullet_lists),
		Some(&doc_![ul![li![p!["a"]], li![p!["b"]]]]),
	);
}

#[test]
fn auto_join_wrapping_between_lists() {
	apply(
		&doc_![ul![li![p!["a"]]], p!["b<a>"], ul![li![p!["c"]]]],
		auto_join(wrap_in(NodeType::BulletList, None), bullet_lists),
		Some(&doc_![ul![li![p!["a"]], li![p!["b"]], li![p!["c"]]]]),
	);
}

#[test]
fn auto_join_lifting_list_between() {
	apply(
		&doc_![ul![li![p!["a"]]], blockquote!["<a>", ul![li![p!["b"]]]], ul![li![p!["c"]]]],
		auto_join(lift, bullet_lists),
		Some(&doc_![ul![li![p!["a"]], li![p!["b"]], li![p!["c"]]]]),
	);
}

// ---- toggleMark ----

/// `toggleMark(em)`.
fn toggle_em(cx: &mut Cx<'_>) -> bool {
	toggle_mark(plain(MarkType::Em), ToggleMarkOptions::default())(cx)
}

/// `toggleMark(strong)`.
fn toggle_strong(cx: &mut Cx<'_>) -> bool {
	toggle_mark(plain(MarkType::Strong), ToggleMarkOptions::default())(cx)
}

/// `toggleMark(em, null, {removeWhenPresent: false})`.
fn toggle_em2(cx: &mut Cx<'_>) -> bool {
	toggle_mark(plain(MarkType::Em), ToggleMarkOptions {
		remove_when_present: false,
		..ToggleMarkOptions::default()
	})(cx)
}

#[test]
fn toggle_mark_adds() {
	apply(&doc_![p!["one <a>two<b>"]], toggle_em, Some(&doc_![p!["one ", em!["two"]]]));
}

#[test]
fn toggle_mark_stacks() {
	apply(
		&doc_![p!["one <a>tw", strong!["o<b>"]]],
		toggle_em,
		Some(&doc_![p!["one ", em!["tw", strong!["o"]]]]),
	);
}

#[test]
fn toggle_mark_removes() {
	apply(&doc_![p![em!["one <a>two<b>"]]], toggle_em, Some(&doc_![p![em!["one "], "two"]]));
}

#[test]
fn toggle_mark_pending() {
	let state = mk_state(&doc_![p!["hell<a>o"]]);
	let state = exec(&state, toggle_em);
	assert_eq!(state.stored_marks.as_ref().map(|m| m.len()), Some(1));
	let state = exec(&state, toggle_strong);
	assert_eq!(state.stored_marks.as_ref().map(|m| m.len()), Some(2));
	let state = exec(&state, toggle_em);
	assert_eq!(state.stored_marks.as_ref().map(|m| m.len()), Some(1));
}

#[test]
fn toggle_mark_skips_edge_whitespace() {
	apply(
		&doc_![p!["one<a> two  <b>three"]],
		toggle_em,
		Some(&doc_![p!["one ", em!["two"], "  three"]]),
	);
}

#[test]
fn toggle_mark_whitespace_only_selection() {
	apply(&doc_![p!["one<a> <b>two"]], toggle_em, Some(&doc_![p!["one", em![" "], "two"]]));
}

#[test]
fn toggle_mark_include_whitespace() {
	apply(
		&doc_![p!["one<a> two  <b>three"]],
		toggle_mark(plain(MarkType::Em), ToggleMarkOptions {
			include_whitespace: true,
			..ToggleMarkOptions::default()
		}),
		Some(&doc_![p!["one", em![" two  "], "three"]]),
	);
}

#[test]
fn toggle_mark_adds_with_remove_when_present_off() {
	apply(&doc_![p!["<a>", em!["one"], " two<b>"]], toggle_em2, Some(&doc_![p![em!["one two"]]]));
	apply(&doc_![p!["<a>three<b>"]], toggle_em2, Some(&doc_![p![em!["three"]]]));
}

#[test]
fn toggle_mark_removes_with_remove_when_present_off() {
	apply(&doc_![p![em!["o<a>ne two<b>"]]], toggle_em2, Some(&doc_![p![em!["o"], "ne two"]]));
}

#[test]
fn toggle_mark_removes_with_trailing_space_remove_when_present_off() {
	apply(
		&doc_![p![em!["o<a>ne two"], "  <b>three"]],
		toggle_em2,
		Some(&doc_![p![em!["o"], "ne two  three"]]),
	);
}

// ---- selectTextblockStart / selectTextblockEnd ----

#[test]
fn select_textblock_side_empty_selection() {
	apply(&doc_![p!["one <a>two"]], select_textblock_start, Some(&doc_![p!["<a>one two"]]));
	apply(&doc_![p!["one <a>two"]], select_textblock_end, Some(&doc_![p!["one two<a>"]]));
}

#[test]
fn select_textblock_side_non_empty_selection() {
	apply(&doc_![p!["one <a>two<b>"]], select_textblock_start, Some(&doc_![p!["<a>one two"]]));
	apply(&doc_![p!["one <a>two<b>"]], select_textblock_end, Some(&doc_![p!["one two<a>"]]));
}

#[test]
fn select_textblock_side_across_blocks() {
	apply(
		&doc_![p!["one <a>two"], p!["three<b> four"]],
		select_textblock_start,
		Some(&doc_![p!["<a>one two"], p!["three four"]]),
	);
	apply(
		&doc_![p!["one <a>two"], p!["three<b> four"]],
		select_textblock_end,
		Some(&doc_![p!["one two"], p!["three four<a>"]]),
	);
}
