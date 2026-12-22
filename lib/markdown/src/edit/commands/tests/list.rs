//! List command tests: `prosemirror-schema-list/test/test-commands.ts`
//! (all of it), Tiptap's list tests that the schema can express
//! (`extension-list/src/task-item/task-item.test.ts` toggles and splits,
//! `core/src/commands/joinItemForward.test.ts` with a quote as the
//! non-isolating wrapper and a table as the isolating one), and the
//! editor's own: Enter in an empty item, Tab/Shift-Tab, to-dos, switching
//! list types, the list keymap handlers.
//!
//! Adapted: wrapInList "only splits items where valid" builds its nested
//! item as `li(p("two"))` (the original's `li("two")` is invalid content).
//! Tiptap's task-list and task-item node types are bullet lists of items
//! with boxes here (`task!`).

use crate::edit::{
	builder::{Built, a, blockquote, doc_, h1, li, ol, p, strong, table, task, td, tr, ul},
	commands::{
		Cx, base, can, first,
		list::{
			handle_backspace, handle_delete, handle_tab, has_branching_nested_list_after_cursor,
			hoist_branching_nested_list, is_task_list, join_item_backward, join_item_forward,
			lift_list_item, set_task_list, sink_list_item, split_list_item, toggle_bullet_list,
			toggle_list, toggle_ordered_list, toggle_task, toggle_task_list, unset_task_list,
			wrap_in_list,
		},
		run,
	},
	model::{MarkSet, MarkType, NodeType},
	state::{EditorState, Selection},
	transform::Step,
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

/// Runs `cmd` on `doc` with `sel`; checks the document becomes `result`
/// (unchanged and not applying for `None`) and a dry run agrees. Returns
/// the new state.
fn apply_sel(
	doc: &Built,
	sel: Selection,
	cmd: impl Fn(&mut Cx<'_>) -> bool,
	result: Option<&Built>,
) -> EditorState {
	let state = EditorState::with_selection(doc.node().clone(), sel);
	let dry = can(&state, &cmd);
	let tr = run(&state, &cmd, None);
	assert_eq!(dry, tr.is_some(), "dry run disagrees");
	let after = tr.map_or_else(|| state.clone(), |tr| state.apply(tr));
	assert_eq!(after.doc, result.unwrap_or(doc).node().clone());
	if result.is_none() {
		assert!(!dry, "command applied without changing the document");
	}
	after
}

/// [`apply_sel`] with the tagged selection; checks the selection against
/// the result's tags when it has `<a>`.
fn apply(doc: &Built, cmd: impl Fn(&mut Cx<'_>) -> bool, result: Option<&Built>) -> EditorState {
	let after = apply_sel(doc, sel_for(doc), cmd, result);
	if let Some(r) = result
		&& r.try_tag("a").is_some()
	{
		assert_eq!(after.selection, sel_for(r));
	}
	after
}

// wrapInList

#[test]
fn wrap_can_wrap_a_paragraph() {
	apply(
		&doc_![p!["<a>foo"]],
		wrap_in_list(NodeType::BulletList, None),
		Some(&doc_![ul![li![p!["foo"]]]]),
	);
}

#[test]
fn wrap_can_wrap_a_nested_paragraph() {
	apply(
		&doc_![blockquote![p!["<a>foo"]]],
		wrap_in_list(NodeType::OrderedList, None),
		Some(&doc_![blockquote![ol![li![p!["foo"]]]]]),
	);
}

#[test]
fn wrap_can_wrap_multiple_paragraphs() {
	apply(
		&doc_![p!["foo"], p!["ba<a>r"], p!["ba<b>z"]],
		wrap_in_list(NodeType::BulletList, None),
		Some(&doc_![p!["foo"], ul![li![p!["bar"]], li![p!["baz"]]]]),
	);
}

#[test]
fn wrap_does_not_wrap_the_first_paragraph_in_a_list_item() {
	apply(&doc_![ul![li![p!["<a>foo"]]]], wrap_in_list(NodeType::BulletList, None), None);
}

#[test]
fn wrap_does_not_wrap_the_first_paragraph_in_a_different_list() {
	apply(&doc_![ol![li![p!["<a>foo"]]]], wrap_in_list(NodeType::OrderedList, None), None);
}

#[test]
fn wrap_does_wrap_the_second_paragraph_in_a_list_item() {
	apply(
		&doc_![ul![li![p!["foo"], p!["<a>bar"]]]],
		wrap_in_list(NodeType::BulletList, None),
		Some(&doc_![ul![li![p!["foo"], ul![li![p!["bar"]]]]]]),
	);
}

#[test]
fn wrap_joins_with_the_list_item_above() {
	apply(
		&doc_![ul![li![p!["foo"]], li![p!["<a>bar"]], li![p!["baz"]]]],
		wrap_in_list(NodeType::OrderedList, None),
		Some(&doc_![ul![li![p!["foo"], ol![li![p!["bar"]]]], li![p!["baz"]]]]),
	);
}

#[test]
fn wrap_only_splits_items_where_valid() {
	apply(
		&doc_![p!["<a>one"], ol![li![p!["two"]]], p!["three<b>"]],
		wrap_in_list(NodeType::OrderedList, None),
		Some(&doc_![ol![li![p!["one"], ol![li![p!["two"]]]], li![p!["three"]]]]),
	);
}

// splitListItem

#[test]
fn split_has_no_effect_outside_a_list() {
	apply(&doc_![p!["foo<a>bar"]], split_list_item(None), None);
}

#[test]
fn split_has_no_effect_on_the_top_level() {
	apply(&doc_!["<a>", p!["foobar"]], split_list_item(None), None);
}

#[test]
fn split_can_split_a_list_item() {
	apply(
		&doc_![ul![li![p!["foo<a>bar"]]]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["foo"]], li![p!["bar"]]]]),
	);
}

#[test]
fn split_can_split_a_list_item_at_the_end() {
	apply(
		&doc_![ul![li![p!["foobar<a>"]]]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["foobar"]], li![p![]]]]),
	);
}

#[test]
fn split_deletes_selected_content() {
	apply(
		&doc_![ul![li![p!["foo<a>ba<b>r"]]]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["foo"]], li![p!["r"]]]]),
	);
}

#[test]
fn split_splits_when_lifting_from_a_nested_list() {
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["b"]], li![p!["<a>"]]]]], p!["x"]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["a"], ul![li![p!["b"]]]], li![p!["<a>"]]], p!["x"]]),
	);
}

#[test]
fn split_can_lift_from_a_continued_nested_list_item() {
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["b"]], li![p!["ok"], p!["<a>"]]]]], p!["x"]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["a"], ul![li![p!["b"]], li![p!["ok"]]]], li![p!["<a>"]]], p!["x"]]),
	);
}

#[test]
fn split_correctly_lifts_an_entirely_empty_sublist() {
	apply(
		&doc_![ul![li![p!["one"], ul![li![p!["<a>"]]], p!["two"]]]],
		split_list_item(None),
		Some(&doc_![ul![li![p!["one"]], li![p!["<a>"]], li![p!["two"]]]]),
	);
}

#[test]
fn split_task_at_start_keeps_the_box_on_the_half_with_the_text() {
	apply(
		&doc_![ul![task!(true; p!["<a>Task"])]],
		split_list_item(None),
		Some(&doc_![ul![task!(false; p![]), task!(true; p!["Task"])]]),
	);
}

#[test]
fn split_task_mid_text_resets_the_trailing_box() {
	apply(
		&doc_![ul![task!(true; p!["Ta<a>sk"])]],
		split_list_item(None),
		Some(&doc_![ul![task!(true; p!["Ta"]), task!(false; p!["sk"])]]),
	);
}

#[test]
fn split_task_at_end_resets_the_trailing_box() {
	apply(
		&doc_![ul![task!(true; p!["Task<a>"])]],
		split_list_item(None),
		Some(&doc_![ul![task!(true; p!["Task"]), task!(false; p![])]]),
	);
}

#[test]
fn split_plain_item_at_start_does_not_move_its_content() {
	apply(
		&doc_![ul![li![p!["<a>Item"]]]],
		split_list_item(None),
		Some(&doc_![ul![li![p![]], li![p!["Item"]]]]),
	);
}

#[test]
fn split_keeps_the_marks_at_the_caret() {
	let state = EditorState::with_selection(
		doc_![ul![li![p![strong!["foo<a>"]]]]].node().clone(),
		sel_for(&doc_![ul![li![p![strong!["foo<a>"]]]]]),
	);
	let tr = run(&state, split_list_item(None), None).expect("splits");
	assert_eq!(
		tr.stored_marks(),
		Some(&MarkSet::one(crate::edit::builder::plain(MarkType::Strong)))
	);
}

#[test]
fn split_drops_marks_that_do_not_survive_a_split() {
	let doc = doc_![ul![li![p![a!("x"; "foo<a>")]]]];
	let state = EditorState::with_selection(doc.node().clone(), sel_for(&doc));
	let tr = run(&state, split_list_item(None), None).expect("splits");
	assert_eq!(tr.stored_marks(), None);
}

// liftListItem

#[test]
fn lift_from_a_nested_list() {
	apply(
		&doc_![ul![li![p!["hello"], ul![li![p!["o<a><b>ne"]], li![p!["two"]]]]]],
		lift_list_item,
		Some(&doc_![ul![li![p!["hello"]], li![p!["one"], ul![li![p!["two"]]]]]]),
	);
}

#[test]
fn lift_two_items_from_a_nested_list() {
	apply(
		&doc_![ul![li![p!["hello"], ul![li![p!["o<a>ne"]], li![p!["two<b>"]]]]]],
		lift_list_item,
		Some(&doc_![ul![li![p!["hello"]], li![p!["one"]], li![p!["two"]]]]),
	);
}

#[test]
fn lift_two_items_from_a_nested_three_item_list() {
	apply(
		&doc_![ul![li![p!["hello"], ul![li![p!["o<a>ne"]], li![p!["two<b>"]], li![p!["three"]]]]]],
		lift_list_item,
		Some(&doc_![ul![li![p!["hello"]], li![p!["one"]], li![p!["two"], ul![li![p!["three"]]]]]]),
	);
}

#[test]
fn lift_an_item_out_of_a_list() {
	apply(
		&doc_![p!["a"], ul![li![p!["b<a>"]]], p!["c"]],
		lift_list_item,
		Some(&doc_![p!["a"], p!["b"], p!["c"]]),
	);
}

#[test]
fn lift_two_items_out_of_a_list() {
	apply(
		&doc_![p!["a"], ul![li![p!["b<a>"]], li![p!["c<b>"]]], p!["d"]],
		lift_list_item,
		Some(&doc_![p!["a"], p!["b"], p!["c"], p!["d"]]),
	);
}

#[test]
fn lift_three_items_from_the_middle_of_a_list() {
	apply(
		&doc_![ul![li![p!["a"]], li![p!["b<a>"]], li![p!["c"]], li![p!["d<b>"]], li![p!["e"]]]],
		lift_list_item,
		Some(&doc_![ul![li![p!["a"]]], p!["b"], p!["c"], p!["d"], ul![li![p!["e"]]]]),
	);
}

#[test]
fn lift_the_first_item_from_a_list() {
	apply(
		&doc_![ul![li![p!["a<a>"]], li![p!["b"]], li![p!["c"]]]],
		lift_list_item,
		Some(&doc_![p!["a"], ul![li![p!["b"]], li![p!["c"]]]]),
	);
}

#[test]
fn lift_the_last_item_from_a_list() {
	apply(
		&doc_![ul![li![p!["a"]], li![p!["b"]], li![p!["c<a>"]]]],
		lift_list_item,
		Some(&doc_![ul![li![p!["a"]], li![p!["b"]]], p!["c"]]),
	);
}

#[test]
fn lift_joins_adjacent_lists_when_lifting_an_item_with_subitems() {
	apply(
		&doc_![ol![li![p!["a"], ol![li![p!["<a>b<b>"], ol![li![p!["c"]]]], li![p!["d"]]]], li![p![
			"e"
		]]]],
		lift_list_item,
		Some(&doc_![ol![li![p!["a"]], li![p!["b"], ol![li![p!["c"]], li![p!["d"]]]], li![p!["e"]]]]),
	);
}

#[test]
fn lift_only_joins_adjacent_lists_of_the_same_type() {
	apply(
		&doc_![ol![li![p!["a"], ul![li![p!["<a>b<b>"], ol![li![p!["c"]]]], li![p!["d"]]]]]],
		lift_list_item,
		Some(&doc_![ol![li![p!["a"]], li![p!["b"], ol![li![p!["c"]]], ul![li![p!["d"]]]]]]),
	);
}

// sinkListItem

#[test]
fn sink_can_wrap_a_simple_item_in_a_list() {
	apply(
		&doc_![ul![li![p!["one"]], li![p!["t<a><b>wo"]], li![p!["three"]]]],
		sink_list_item,
		Some(&doc_![ul![li![p!["one"], ul![li![p!["two"]]]], li![p!["three"]]]]),
	);
}

#[test]
fn sink_wont_wrap_the_first_item_in_a_sublist() {
	apply(&doc_![ul![li![p!["o<a><b>ne"]], li![p!["two"]], li![p!["three"]]]], sink_list_item, None);
}

#[test]
fn sink_moves_an_items_content_into_the_item_above() {
	apply(
		&doc_![ul![li![p!["one"]], li![p!["..."], ul![li![p!["two"]]]], li![p!["t<a><b>hree"]]]],
		sink_list_item,
		Some(&doc_![ul![li![p!["one"]], li![p!["..."], ul![li![p!["two"]], li![p!["three"]]]]]]),
	);
}

// Enter, Tab, Shift-Tab

/// Enter as the list item and core keymaps run it: split the item, else
/// lift an empty block.
fn enter(cx: &mut Cx<'_>) -> bool {
	first(cx, &[&split_list_item(None), &base::lift_empty_block])
}

#[test]
fn enter_in_an_empty_item_lifts_it_out_of_the_list() {
	apply(&doc_![ul![li![p!["<a>"]]]], enter, Some(&doc_![p!["<a>"]]));
	apply(
		&doc_![ul![li![p!["a"]], li![p!["<a>"]]]],
		enter,
		Some(&doc_![ul![li![p!["a"]]], p!["<a>"]]),
	);
}

#[test]
fn enter_in_an_empty_nested_item_outdents_it() {
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["<a>"]]]]]],
		enter,
		Some(&doc_![ul![li![p!["a"]], li![p!["<a>"]]]]),
	);
}

#[test]
fn enter_in_text_splits_the_item() {
	apply(
		&doc_![ul![li![p!["ab<a>cd"]]]],
		enter,
		Some(&doc_![ul![li![p!["ab"]], li![p!["<a>cd"]]]]),
	);
}

#[test]
fn tab_sinks_and_shift_tab_lifts() {
	let sunk = apply(
		&doc_![ul![li![p!["a"]], li![p!["<a>b"]]]],
		|cx: &mut Cx<'_>| first(cx, &[&sink_list_item, &handle_tab]),
		Some(&doc_![ul![li![p!["a"], ul![li![p!["<a>b"]]]]]]),
	);
	let back = run(&sunk, lift_list_item, None).expect("lifts");
	assert_eq!(sunk.apply(back).doc, doc_![ul![li![p!["a"]], li![p!["b"]]]].node().clone());
}

#[test]
fn handle_tab_moves_a_block_after_a_list_into_its_last_item() {
	apply(
		&doc_![ul![li![p!["a"]]], p!["<a>b"]],
		handle_tab,
		Some(&doc_![ul![li![p!["a"], p!["<a>b"]]]]),
	);
}

#[test]
fn handle_tab_does_not_apply_inside_items_or_mid_text() {
	apply(&doc_![ul![li![p!["a"]], li![p!["<a>b"]]]], handle_tab, None);
	apply(&doc_![ul![li![p!["a"]]], p!["b<a>c"]], handle_tab, None);
	apply(&doc_![p!["a"], p!["<a>b"]], handle_tab, None);
}

// Backspace, Delete

#[test]
fn handle_backspace_lifts_an_item_at_its_start() {
	apply(
		&doc_![ul![li![p!["a"]], li![p!["<a>b"]]]],
		handle_backspace,
		Some(&doc_![ul![li![p!["a"]]], p!["<a>b"]]),
	);
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["<a>b"]]]]]],
		handle_backspace,
		Some(&doc_![ul![li![p!["a"]], li![p!["<a>b"]]]]),
	);
}

#[test]
fn handle_backspace_does_not_apply_mid_text_or_in_later_blocks() {
	apply(&doc_![ul![li![p!["a<a>b"]]]], handle_backspace, None);
	apply(&doc_![ul![li![p!["a"], p!["<a>b"]]]], handle_backspace, None);
	apply(&doc_![p!["a"], p!["<a>b"]], handle_backspace, None);
}

#[test]
fn handle_backspace_joins_a_block_after_a_list_into_its_last_item() {
	apply(
		&doc_![ul![li![p!["a"]], li![p!["b"]]], p!["<a>c"]],
		handle_backspace,
		Some(&doc_![ul![li![p!["a"]], li![p!["b<a>c"]]]]),
	);
}

#[test]
fn handle_delete_joins_the_next_item() {
	apply(
		&doc_![ul![li![p!["a<a>"]], li![p!["b"]]]],
		handle_delete,
		Some(&doc_![ul![li![p!["a<a>b"]]]]),
	);
}

#[test]
fn handle_delete_joins_a_shallower_next_item() {
	// `joinForward` then `joinBackward`: from an empty block, the next
	// item's content joins the outer item and the block lifts out of its
	// nested list.
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["<a>"]]]], li![p!["c"]]]],
		handle_delete,
		Some(&doc_![ul![li![p!["a"], p!["<a>"], p!["c"]]]]),
	);
	// From text, `joinBackward` does not apply, so neither does the chain
	// (Tiptap dispatches the half-done chain; commands here are atomic).
	apply(&doc_![ul![li![p!["a"], ul![li![p!["b<a>"]]]], li![p!["c"]]]], handle_delete, None);
}

#[test]
fn handle_delete_leaves_a_nested_list_after_the_block_to_the_core() {
	// Not at the end of the item: the core
	// keymap's `joinForward` handles it.
	apply(&doc_![ul![li![p!["a<a>"], ul![li![p!["b"]]]]]], handle_delete, None);
}

#[test]
fn handle_delete_does_not_apply_mid_text_or_outside_lists() {
	apply(&doc_![ul![li![p!["a<a>b"]]]], handle_delete, None);
	apply(&doc_![p!["a<a>"], p!["b"]], handle_delete, None);
}

#[test]
fn delete_hoists_a_branching_nested_list() {
	let doc = doc_![ul![li![p!["Item 1<a>"], ul![li![p!["A"], ul![li![p!["A1"]]]], li![p!["B"]]]]]];
	assert!(has_branching_nested_list_after_cursor(doc.node(), sel_for(&doc)));
	let want = doc_![ul![li![p!["Item 1<a>"]], li![p!["A"], ul![li![p!["A1"]]]], li![p!["B"]]]];
	apply(&doc, hoist_branching_nested_list, Some(&want));
	apply(&doc, handle_delete, Some(&want));
}

#[test]
fn no_hoist_without_branching_items() {
	let doc = doc_![ul![li![p!["Item 1<a>"], ul![li![p!["A"]], li![p!["B"]]]]]];
	assert!(!has_branching_nested_list_after_cursor(doc.node(), sel_for(&doc)));
	apply(&doc, hoist_branching_nested_list, None);
}

// joinItemBackward / joinItemForward

#[test]
fn join_item_forward_joins_adjacent_non_isolating_wrappers() {
	apply(
		&doc_![blockquote![p!["hello<a>"]], blockquote![p!["world"]]],
		join_item_forward,
		Some(&doc_![blockquote![p!["hello<a>world"]]]),
	);
}

#[test]
fn join_item_forward_does_not_join_isolating_nodes() {
	apply(&doc_![table![tr![td!["hello<a>"]]], table![tr![td!["whoops"]]]], join_item_forward, None);
}

#[test]
fn join_item_backward_does_not_join_isolating_nodes() {
	apply(
		&doc_![table![tr![td!["hello"]]], table![tr![td!["<a>whoops"]]]],
		join_item_backward,
		None,
	);
}

#[test]
fn join_item_backward_joins_list_items() {
	apply(
		&doc_![ul![li![p!["a"]], li![p!["<a>b"]]]],
		join_item_backward,
		Some(&doc_![ul![li![p!["a<a>b"]]]]),
	);
}

// toggleList

#[test]
fn toggle_bullet_list_wraps_and_unwraps() {
	apply(&doc_![p!["<a>a"]], toggle_bullet_list, Some(&doc_![ul![li![p!["<a>a"]]]]));
	apply(&doc_![ul![li![p!["<a>a"]]]], toggle_bullet_list, Some(&doc_![p!["<a>a"]]));
}

#[test]
fn toggle_list_clears_blocks_that_cannot_be_wrapped() {
	apply(&doc_![h1!["<a>a"]], toggle_bullet_list, Some(&doc_![ul![li![p!["<a>a"]]]]));
}

#[test]
fn toggle_switches_between_bullet_and_ordered() {
	apply(&doc_![ul![li![p!["<a>a"]]]], toggle_ordered_list, Some(&doc_![ol![li![p!["<a>a"]]]]));
	apply(&doc_![ol![li![p!["<a>a"]]]], toggle_bullet_list, Some(&doc_![ul![li![p!["<a>a"]]]]));
	apply(
		&doc_![ul![li![p!["<a>a"]]]],
		toggle_list(NodeType::OrderedList, false, None),
		Some(&doc_![ol![li![p!["<a>a"]]]]),
	);
}

#[test]
fn toggle_joins_with_a_list_of_the_new_type() {
	apply(
		&doc_![ol![li![p!["a"]]], ul![li![p!["<a>b"]]]],
		toggle_ordered_list,
		Some(&doc_![ol![li![p!["a"]], li![p!["<a>b"]]]]),
	);
	apply(
		&doc_![ul![li![p!["a"]]], p!["<a>b"], ul![li![p!["c"]]]],
		toggle_bullet_list,
		Some(&doc_![ul![li![p!["a"]], li![p!["<a>b"]], li![p!["c"]]]]),
	);
}

#[test]
fn toggle_list_does_not_apply_to_non_list_types() {
	apply(&doc_![p!["<a>a"]], toggle_list(NodeType::Paragraph, false, None), None);
}

#[test]
fn toggle_off_with_the_whole_document_selected() {
	let doc = doc_![ol![li![p!["Test item"]]]];
	let after = apply_sel(
		&doc,
		Selection::all(doc.node()),
		toggle_ordered_list,
		Some(&doc_![p!["Test item"]]),
	);
	assert_eq!((after.selection.from(), after.selection.to()), (1, 10));
	let doc = doc_![ul![li![p!["Test item"]]]];
	let after = apply_sel(
		&doc,
		Selection::all(doc.node()),
		toggle_bullet_list,
		Some(&doc_![p!["Test item"]]),
	);
	assert_eq!((after.selection.from(), after.selection.to()), (1, 10));
}

#[test]
fn toggle_off_a_multi_item_list_with_the_whole_document_selected() {
	let doc = doc_![ol![li![p!["First"]], li![p!["Second"]]]];
	let after = apply_sel(
		&doc,
		Selection::all(doc.node()),
		toggle_ordered_list,
		Some(&doc_![p!["First"], p!["Second"]]),
	);
	assert_eq!((after.selection.from(), after.selection.to()), (1, 14));
}

#[test]
fn toggle_converts_with_the_whole_document_selected() {
	let doc = doc_![ul![li![p!["Test item"]]]];
	apply_sel(
		&doc,
		Selection::all(doc.node()),
		toggle_ordered_list,
		Some(&doc_![ol![li![p!["Test item"]]]]),
	);
}

#[test]
fn toggles_are_available_with_the_whole_list_document_selected() {
	for doc in [doc_![ul![li![p!["Test item"]]]], doc_![ol![li![p!["Test item"]]]]] {
		let state = EditorState::with_selection(doc.node().clone(), Selection::all(doc.node()));
		assert!(can(&state, toggle_ordered_list));
		assert!(can(&state, toggle_bullet_list));
	}
}

// Task lists

#[test]
fn toggle_task_list_on_and_off() {
	apply(&doc_![p!["<a>a"]], toggle_task_list, Some(&doc_![ul![task!(false; p!["<a>a"])]]));
	apply(&doc_![ul![task!(false; p!["<a>a"])]], toggle_task_list, Some(&doc_![p!["<a>a"]]));
}

#[test]
fn toggle_task_list_joins_only_task_lists() {
	apply(
		&doc_![ul![task!(true; p!["a"])], p!["<a>b"]],
		toggle_task_list,
		Some(&doc_![ul![task!(true; p!["a"]), task!(false; p!["<a>b"])]]),
	);
	apply(
		&doc_![ul![li![p!["a"]]], p!["<a>b"]],
		toggle_task_list,
		Some(&doc_![ul![li![p!["a"]]], ul![task!(false; p!["<a>b"])]]),
	);
}

#[test]
fn converts_a_bullet_list_to_a_task_list() {
	apply(
		&doc_![ul![li![p!["Item 1"]]]],
		toggle_task_list,
		Some(&doc_![ul![task!(false; p!["Item 1"])]]),
	);
	apply(
		&doc_![ul![li![p!["Alpha"]], li![p!["Beta"]]]],
		toggle_task_list,
		Some(&doc_![ul![task!(false; p!["Alpha"]), task!(false; p!["Beta"])]]),
	);
}

#[test]
fn converts_a_task_list_to_a_bullet_list() {
	apply(
		&doc_![ul![task!(true; p!["Done item"])]],
		toggle_bullet_list,
		Some(&doc_![ul![li![p!["Done item"]]]]),
	);
}

#[test]
fn converts_between_ordered_and_task_lists() {
	apply(
		&doc_![ol![li![p!["A"]], li![p!["B"]]]],
		toggle_task_list,
		Some(&doc_![ul![task!(false; p!["A"]), task!(false; p!["B"])]]),
	);
	apply(
		&doc_![ul![task!(false; p!["One"]), task!(true; p!["Two"])]],
		toggle_ordered_list,
		Some(&doc_![ol![li![p!["One"]], li![p!["Two"]]]]),
	);
}

#[test]
fn keeps_multiple_paragraphs_in_one_task() {
	apply(
		&doc_![ul![li![p!["First para"], p!["Second para"]]]],
		toggle_task_list,
		Some(&doc_![ul![task!(false; p!["First para"], p!["Second para"])]]),
	);
}

#[test]
fn converts_nested_lists_to_task_lists() {
	apply(
		&doc_![ul![li![p!["Parent"], ul![li![p!["Child"]]]], li![p!["Item 2"]]]],
		toggle_task_list,
		Some(&doc_![ul![
			task!(false; p!["Parent"], ul![task!(false; p!["Child"])]),
			task!(false; p!["Item 2"])
		]]),
	);
}

#[test]
fn converting_nested_lists_keeps_a_text_selection() {
	let doc = doc_![ul![li![p!["Parent"], ul![li![p!["<a>Child<b>"]]]]]];
	let after = apply(
		&doc,
		toggle_task_list,
		Some(&doc_![ul![li![p!["Parent"], ul![task!(false; p!["<a>Child<b>"])]]]]),
	);
	let text = after
		.doc
		.text_between(after.selection.from(), after.selection.to(), None, None);
	assert_eq!(text, "Child");
}

#[test]
fn set_task_list_wraps_or_boxes_and_stops_in_a_task_list() {
	apply(&doc_![p!["<a>a"]], set_task_list, Some(&doc_![ul![task!(false; p!["<a>a"])]]));
	apply(&doc_![ul![li![p!["<a>a"]]]], set_task_list, Some(&doc_![ul![task!(false; p!["<a>a"])]]));
	apply(&doc_![ul![task!(true; p!["<a>a"])]], set_task_list, None);
}

#[test]
fn unset_task_list_removes_the_boxes() {
	apply(
		&doc_![ul![task!(true; p!["<a>a"], ul![task!(false; p!["b"])]), li![p!["c"]]]],
		unset_task_list,
		Some(&doc_![ul![li![p!["<a>a"], ul![li![p!["b"]]]], li![p!["c"]]]]),
	);
	apply(&doc_![ul![li![p!["<a>a"]]]], unset_task_list, None);
	apply(&doc_![p!["<a>a"]], unset_task_list, None);
}

#[test]
fn toggle_task_flips_the_box_with_one_attr_step() {
	let doc = doc_![ul![task!(false; p!["a"]), task!(true; p!["b"])]];
	let state = EditorState::new(doc.node().clone());
	let tr = run(&state, toggle_task(1), None).expect("toggles");
	assert_eq!(tr.steps().len(), 1);
	assert!(matches!(tr.steps()[0], Step::Attr { pos: 1, .. }));
	assert_eq!(tr.doc(), doc_![ul![task!(true; p!["a"]), task!(true; p!["b"])]].node());
	let second = 1 + doc.node().child(0).child(0).node_size();
	let tr = run(&state, toggle_task(second), None).expect("toggles");
	assert_eq!(tr.doc(), doc_![ul![task!(false; p!["a"]), task!(false; p!["b"])]].node());
}

#[test]
fn toggle_task_needs_a_task() {
	let doc = doc_![ul![li![p!["a"]]], p!["b"]];
	let state = EditorState::new(doc.node().clone());
	assert!(run(&state, toggle_task(1), None).is_none());
	assert!(run(&state, toggle_task(0), None).is_none());
	assert!(run(&state, toggle_task(1000), None).is_none());
}

#[test]
fn task_list_detection() {
	assert!(is_task_list(doc_![ul![task!(false; p!["a"])]].node().child(0)));
	assert!(!is_task_list(
		doc_![ul![task!(false; p!["a"]), li![p!["b"]]]]
			.node()
			.child(0)
	));
	assert!(!is_task_list(doc_![ol![task!(false; p!["a"])]].node().child(0)));
}
