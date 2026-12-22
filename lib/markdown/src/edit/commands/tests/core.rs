//! Tests of the core commands and helpers (ported from
//! `core/src/commands/*.test.ts`, `core/src/helpers/*.test.ts` and
//! `core/__tests__/splitBlock.spec.ts`, adapted to the Markdown schema).

use std::sync::Arc;

use crate::{
	CalloutKind,
	edit::{
		Attrs, Fragment, Mark, MarkAttrs, MarkSet, MarkType, Node, NodeType, Slice,
		builder::{
			Built, a, blockquote, br, callout, doc_, em, h, h1, h2, heading, hr, img, item, li, link,
			p, pre, strong, task, ul,
		},
		commands::{Cx, can, core::*, run},
		state::{EditorState, RuleUndo, Selection},
		transform::{Step, Transform},
	},
};

/// The selection a test document's tags describe: `<a>` (to `<b>`) as text
/// in inline content, else the node after `<a>`; the start without tags.
fn sel_for(b: &Built) -> Selection {
	let doc = b.node();
	match b.try_tag("a") {
		Some(a) if doc.resolve(a).parent().inline_content() => {
			Selection::text(a, b.try_tag("b").unwrap_or(a))
		},
		Some(a) => Selection::node(doc, a),
		None => Selection::at_start(doc),
	}
}

/// A state of `b` with its tagged selection.
fn state(b: &Built) -> EditorState {
	EditorState::with_selection(b.node().clone(), sel_for(b))
}

/// Runs `cmd` on `doc`: it must give `result` (with `result`'s tagged
/// selection, when tagged), or not apply when `result` is `None`.
fn apply(doc: &Built, cmd: impl Fn(&mut Cx<'_>) -> bool, result: Option<&Built>) {
	let st = state(doc);
	match (run(&st, cmd, None), result) {
		(Some(tr), Some(want)) => {
			assert_eq!(tr.doc(), want.node());
			if want.try_tag("a").is_some() {
				let (got, exp) = (tr.selection(), sel_for(want));
				assert_eq!((got.from(), got.to()), (exp.from(), exp.to()), "selection");
			}
		},
		(None, None) => {},
		(Some(tr), None) => panic!("command applied: {:?}", tr.doc()),
		(None, Some(_)) => panic!("command did not apply"),
	}
}

/// The state after running `cmd` on `st`.
fn after(st: &EditorState, cmd: impl Fn(&mut Cx<'_>) -> bool) -> EditorState {
	st.apply(run(st, cmd, None).expect("command applies"))
}

/// A state of `doc` with a text selection `from..to`.
fn with_text(doc: &Built, from: usize, to: usize) -> EditorState {
	EditorState::with_selection(doc.node().clone(), Selection::text(from, to))
}

/// The selection's ends.
const fn range(st: &EditorState) -> (usize, usize) {
	(st.selection.from(), st.selection.to())
}

// --- isNodeEmpty ---------------------------------------------------------

#[test]
fn node_empty_ignoring_whitespace() {
	let ws = Node::text_node(" \n\t\r\n", MarkSet::none());
	assert!(is_node_empty(&ws, true, true));
	let text = Node::text_node("Hello\n\nWorld", MarkSet::none());
	assert!(!is_node_empty(&text, true, true));
	assert!(is_node_empty(p![" \n\t\r\n"].node(), true, true));
	assert!(is_node_empty(br().node(), true, true));
	assert!(is_node_empty(p![br()].node(), true, true));
}

#[test]
fn node_empty_by_content() {
	assert!(!is_node_empty(&Node::text_node("Hello world!", MarkSet::none()), true, false));
	assert!(!is_node_empty(p!["Hello world!"].node(), true, false));
	assert!(!is_node_empty(p![br()].node(), true, false));
	assert!(!is_node_empty(p![img()].node(), true, false));
	assert!(is_node_empty(p![].node(), true, false));
	assert!(is_node_empty(h2![].node(), true, false));
	assert!(!is_node_empty(doc_![p!["Hello world!"]].node(), true, false));
	assert!(is_node_empty(doc_![p![]].node(), true, false));
	assert!(!is_node_empty(doc_![h1!["Hello world!"]].node(), true, false));
	assert!(!is_node_empty(doc_![h1![], p!["Hello world!"]].node(), true, false));
	assert!(is_node_empty(doc_![h1![], p![]].node(), true, false));
	assert!(is_node_empty(doc_![h2![]].node(), true, false));
	assert!(!is_node_empty(doc_![hr(), h1![]].node(), true, false));
	assert!(!is_node_empty(doc_![h1![], p![]].node(), false, false));
}

// --- isActive / isNodeActive / isMarkActive --------------------------------

#[test]
fn active_node_at_start() {
	let st = EditorState::new(doc_![p![]].node().clone());
	assert!(is_active(&st.doc, st.selection, None, Active::Node(NodeType::Paragraph, None)));
	assert!(!is_active(&st.doc, st.selection, None, Active::Node(NodeType::Heading, None)));
}

#[test]
fn active_mark_attributes() {
	let d = doc_![p![a!("https://tiptap.dev"; "te<a>xt")]];
	let st = state(&d);
	let is = |attrs: Option<MarkAttrs>| {
		is_active(&st.doc, st.selection, None, Active::Mark(MarkType::Link, attrs))
	};
	assert!(is(Some(link("https://tiptap.dev").attrs)));
	assert!(!is(Some(link("https://example.com").attrs)));
	assert!(is(Some(MarkAttrs::None)));
	assert!(is(None));
}

#[test]
fn active_mark_skips_code_blocks() {
	let d = doc_![pre!["code"], p![a!("x"; "text")]];
	let check = |from, to| {
		let st = with_text(&d, from, to);
		is_mark_active(&st.doc, st.selection, None, MarkType::Link, None)
	};
	assert!(check(1, 9));
	assert!(!check(1, 3));
}

#[test]
fn active_mark_over_partial_selection() {
	let d = doc_![p![strong!["ab"], "cd"]];
	let check = |from, to| {
		let st = with_text(&d, from, to);
		is_mark_active(&st.doc, st.selection, None, MarkType::Strong, None)
	};
	assert!(check(1, 3));
	assert!(!check(1, 4));
	let st = with_text(&d, 4, 4);
	let stored = MarkSet::one(Mark::new(MarkType::Em));
	assert!(is_mark_active(&st.doc, st.selection, Some(&stored), MarkType::Em, None));
	assert!(!is_mark_active(&st.doc, st.selection, None, MarkType::Em, None));
}

#[test]
fn active_node_with_attributes() {
	let d = doc_![h!(2; "a<a>b"), p!["c"]];
	let st = state(&d);
	assert!(is_node_active(&st.doc, st.selection, NodeType::Heading, Some(&heading(2))));
	assert!(!is_node_active(&st.doc, st.selection, NodeType::Heading, Some(&heading(1))));
	let setext = Attrs::Heading { level: 2, setext: true };
	assert!(is_node_active(&st.doc, st.selection, NodeType::Heading, Some(&setext)));
	// A selection reaching into the paragraph is not all heading.
	let st = with_text(&d, 2, 6);
	assert!(!is_node_active(&st.doc, st.selection, NodeType::Heading, None));
	assert!(!is_node_active(&st.doc, st.selection, NodeType::Paragraph, None));
}

// --- getMarkRange / getMarksBetween ----------------------------------------

/// `This is a [linked](https://tiptap.dev) text.`
fn linked() -> Built {
	doc_![p!["This is a ", a!("https://tiptap.dev"; "linked"), " text."]]
}

#[test]
fn mark_range_inside_and_at_edges() {
	let d = linked();
	let doc = d.node();
	for pos in [14, 11, 17] {
		assert_eq!(
			get_mark_range(&doc.resolve(pos), MarkType::Link, None),
			Some((11, 17)),
			"at {pos}"
		);
	}
	assert_eq!(get_mark_range(&doc.resolve(6), MarkType::Link, None), None);
}

#[test]
fn mark_range_stays_in_its_block() {
	let d = doc_![p!["This is a text with a ", a!("https://tiptap.dev"; "link.")], p![
		"This is a text without a link."
	],];
	let doc = d.node();
	assert_eq!(get_mark_range(&doc.resolve(28), MarkType::Link, None), Some((23, 28)));
	assert_eq!(get_mark_range(&doc.resolve(30), MarkType::Link, None), None);

	let d = doc_![p!["This is a text without a link."], p![
		a!("https://tiptap.dev"; "A link"),
		" is at the start of this paragraph."
	],];
	let doc = d.node();
	assert_eq!(get_mark_range(&doc.resolve(32), MarkType::Link, None), None);
	assert_eq!(get_mark_range(&doc.resolve(33), MarkType::Link, None), Some((33, 39)));
}

#[test]
fn mark_range_distinguishes_attributes() {
	let d = doc_![
		p![
			"This is a text with a ",
			a!("https://tiptap.dev"; "link."),
			a!("https://tiptap.dev/invalid"; "another link"),
		],
		p!["This is a text without a link."],
	];
	let doc = d.node();
	let want = link("https://tiptap.dev").attrs;
	assert_eq!(get_mark_range(&doc.resolve(27), MarkType::Link, Some(&want)), Some((23, 28)));
	assert_eq!(get_mark_range(&doc.resolve(28), MarkType::Link, None), Some((28, 40)));
	assert_eq!(
		get_mark_range(&doc.resolve(27), MarkType::Link, Some(&MarkAttrs::None)),
		Some((23, 40))
	);
}

#[test]
fn mark_range_defaults_to_the_found_marks_attributes() {
	let d = doc_![p![
		a!("https://tiptap.dev"; strong!["Highlighted "], "link."),
		a!("https://tiptap.dev/invalid"; "another link"),
	]];
	assert_eq!(get_mark_range(&d.node().resolve(5), MarkType::Link, None), Some((1, 18)));
}

#[test]
fn marks_between() {
	let d = doc_![p!["a", strong!["bc"], "d"]];
	let doc = d.node();
	let strong = Mark::new(MarkType::Strong);
	assert_eq!(get_marks_between(1, 5, doc), vec![(strong.clone(), 2, 4)]);
	assert_eq!(get_marks_between(3, 3, doc), vec![(strong, 2, 4)]);
	assert!(get_marks_between(1, 2, doc).is_empty());
}

#[test]
fn mark_and_node_attributes() {
	let d = doc_![ul![task!(true; p!["a<a>b"])]];
	let st = state(&d);
	assert_eq!(
		get_node_attributes(&st.doc, st.selection, NodeType::ListItem),
		Some(item(Some(true)))
	);
	assert_eq!(get_node_attributes(&st.doc, st.selection, NodeType::Heading), None);
	let d = doc_![p![a!("x"; "a<a>b")]];
	let st = state(&d);
	assert_eq!(
		get_mark_attributes(&st.doc, st.selection, None, MarkType::Link),
		Some(link("x").attrs)
	);
	assert_eq!(get_mark_attributes(&st.doc, st.selection, None, MarkType::Strong), None);
}

// --- other helpers ---------------------------------------------------------

#[test]
fn text_content_before_position() {
	let d = doc_![p!["Start ", br(), " End"]];
	let doc = d.node();
	assert_eq!(get_text_content_from_nodes(&doc.resolve(12)), "Start \n End");
	assert_eq!(get_text_content_from_nodes(&doc.resolve(4)), "Sta");
	let d = doc_![p!["Start ", img(), " End"]];
	assert_eq!(get_text_content_from_nodes(&d.node().resolve(12)), "Start %leaf% End");
}

#[test]
fn parent_nodes_and_node_edges() {
	let d = doc_![blockquote![p!["ab<a>c"]]];
	let st = state(&d);
	let found = find_parent_node(&st.doc, st.selection, |n| n.kind() == NodeType::Blockquote)
		.expect("in a quote");
	assert_eq!((found.pos, found.start, found.depth), (0, 1, 1));
	assert!(find_parent_node(&st.doc, st.selection, |n| n.kind() == NodeType::ListItem).is_none());
	assert!(!is_at_start_of_node(&st.doc, st.selection));
	assert!(!is_at_end_of_node(&st.doc, st.selection, None));
	let at = |pos| Selection::cursor_at(pos);
	assert!(is_at_start_of_node(&st.doc, at(2)));
	assert!(is_at_end_of_node(&st.doc, at(5), None));
	assert!(is_at_end_of_node(&st.doc, at(5), Some(NodeType::Blockquote)));
	assert!(!is_at_end_of_node(&st.doc, at(4), Some(NodeType::Blockquote)));
}

#[test]
fn default_blocks_split_attributes_and_lists() {
	let d = doc_![blockquote![p!["a"]]];
	let quote = d.node().child(0);
	assert_eq!(default_block_at(quote.content_match_at(0)), Some(NodeType::Paragraph));
	assert_eq!(default_block_at(p!["a"].node().content_match_at(0)), None);
	assert_eq!(get_splitted_attributes(&item(Some(true))), item(Some(false)));
	assert_eq!(get_splitted_attributes(&item(None)), item(None));
	assert_eq!(get_splitted_attributes(&heading(3)), heading(3));
	assert!(is_list(NodeType::BulletList) && is_list(NodeType::OrderedList));
	assert!(!is_list(NodeType::ListItem));
}

#[test]
fn children() {
	let d = doc_![p!["a"], blockquote![p!["b"]], p!["c"]];
	let doc = d.node();
	let paras = find_children(doc, |n| n.kind() == NodeType::Paragraph);
	assert_eq!(paras.iter().map(|c| c.1).collect::<Vec<_>>(), vec![0, 4, 8]);
	let inside = find_children_in_range(doc, 4, 8, |n| n.kind() == NodeType::Paragraph);
	assert_eq!(inside.iter().map(|c| c.1).collect::<Vec<_>>(), vec![4]);
}

// --- setNode / toggleNode / toggleWrap / lift / clearNodes
// --------------------

#[test]
fn set_node_changes_textblocks() {
	apply(
		&doc_![p!["fo<a>o"]],
		set_node(NodeType::Heading, Some(heading(2))),
		Some(&doc_![h2!["foo"]]),
	);
	apply(
		&doc_![blockquote![p!["fo<a>o"]]],
		set_node(NodeType::Heading, Some(heading(1))),
		Some(&doc_![blockquote![h1!["foo"]]]),
	);
	apply(&doc_![h2!["fo<a>o"]], set_node(NodeType::Paragraph, None), Some(&doc_![p!["foo"]]));
	apply(&doc_![p!["fo<a>o"]], set_node(NodeType::Blockquote, None), None);
}

#[test]
fn set_node_clears_wrappers_that_refuse_it() {
	apply(
		&doc_![ul![li![p!["fo<a>o"]]]],
		set_node(NodeType::Heading, Some(heading(2))),
		Some(&doc_![h2!["foo"]]),
	);
}

#[test]
fn set_node_copies_attributes() {
	// Without attributes, a heading's own attributes stay.
	apply(&doc_![h2!["fo<a>o"]], set_node(NodeType::Heading, None), Some(&doc_![h2!["foo"]]));
}

#[test]
fn toggle_node_switches_types() {
	let toggle = || toggle_node(NodeType::Heading, NodeType::Paragraph, Some(heading(1)));
	apply(&doc_![p!["fo<a>o"]], toggle(), Some(&doc_![h1!["foo"]]));
	apply(&doc_![h1!["fo<a>o"]], toggle(), Some(&doc_![p!["foo"]]));
	apply(&doc_![h2!["fo<a>o"]], toggle(), Some(&doc_![h1!["foo"]]));
}

#[test]
fn toggle_wrap_wraps_and_lifts() {
	apply(
		&doc_![p!["fo<a>o"]],
		toggle_wrap(NodeType::Blockquote, None),
		Some(&doc_![blockquote![p!["foo"]]]),
	);
	apply(
		&doc_![blockquote![p!["fo<a>o"]]],
		toggle_wrap(NodeType::Blockquote, None),
		Some(&doc_![p!["foo"]]),
	);
}

#[test]
fn lift_needs_an_active_node() {
	apply(
		&doc_![blockquote![p!["fo<a>o"]]],
		lift(NodeType::Blockquote, None),
		Some(&doc_![p!["foo"]]),
	);
	apply(&doc_![p!["fo<a>o"]], lift(NodeType::Blockquote, None), None);
}

#[test]
fn clear_nodes_resets_blocks() {
	apply(&doc_![blockquote![h1!["a<a>b"]]], clear_nodes, Some(&doc_![p!["ab"]]));
	apply(&doc_![ul![li![p!["a<a>b"]]]], clear_nodes, Some(&doc_![p!["ab"]]));
	assert!(can(&state(&doc_![h1!["a<a>b"]]), clear_nodes));
}

// --- marks -----------------------------------------------------------------

#[test]
fn toggle_mark_over_a_selection() {
	let bold = || toggle_mark(Mark::new(MarkType::Strong), false);
	apply(&doc_![p!["a<a>bc<b>d"]], bold(), Some(&doc_![p!["a", strong!["bc"], "d"]]));
	apply(&doc_![p!["a", strong!["<a>bc<b>"], "d"]], bold(), Some(&doc_![p!["abcd"]]));
	// Partly bold: the whole selection becomes bold.
	apply(&doc_![p!["<a>a", strong!["bc<b>"], "d"]], bold(), Some(&doc_![p![strong!["abc"], "d"]]));
}

#[test]
fn toggle_mark_at_a_caret_sets_stored_marks() {
	let st = state(&doc_![p!["ab<a>c"]]);
	let st = after(&st, toggle_mark(Mark::new(MarkType::Em), false));
	assert!(
		st.stored_marks
			.as_ref()
			.is_some_and(|m| m.has(MarkType::Em))
	);
	let st = after(&st, toggle_mark(Mark::new(MarkType::Em), false));
	assert!(
		st.stored_marks
			.as_ref()
			.is_some_and(|m| !m.has(MarkType::Em))
	);
}

#[test]
fn set_mark_in_code_fails() {
	apply(&doc_![pre!["a<a>b<b>c"]], set_mark(Mark::new(MarkType::Strong)), None);
	apply(&doc_![pre!["a<a>bc"]], set_mark(Mark::new(MarkType::Strong)), None);
}

#[test]
fn set_mark_replaces_attributes_over_a_range() {
	apply(
		&doc_![p![a!("x"; "a<a>b"), "c<b>d"]],
		set_mark(link("y")),
		Some(&doc_![p![a!("x"; "a"), a!("y"; "bc"), "d"]]),
	);
}

#[test]
fn unset_mark_extends_over_an_empty_range() {
	let d = doc_![p!["a", a!("x"; "b<a>c"), "d"]];
	apply(&d, unset_mark(MarkType::Link, true), Some(&doc_![p!["abcd"]]));
	apply(&d, unset_mark(MarkType::Link, false), Some(&doc_![p!["a", a!("x"; "bc"), "d"]]));
}

#[test]
fn unset_all_marks_clears_the_selection() {
	let d = doc_![p![strong![em!["<a>hello<b>"]]]];
	apply(&d, unset_all_marks, Some(&doc_![p!["hello"]]));
	assert!(can(&state(&doc_![p!["<a>hello<b>"]]), unset_all_marks));
	assert!(can(&state(&doc_![p!["he<a>llo"]]), unset_all_marks));
}

/// `texttext[foo]text[bar]text` (links).
fn two_links() -> Built {
	doc_![p!["text", a!("foo"; "text"), a!("bar"; "text"), "text"]]
}

#[test]
fn extend_mark_range_cases() {
	let ext = |from, to, attrs: Option<MarkAttrs>| {
		let st = with_text(&doc_![p!["text", a!("foo"; "text"), "text"]], from, to);
		range(&after(&st, extend_mark_range(MarkType::Link, attrs)))
	};
	assert_eq!(ext(7, 7, None), (5, 9));
	let ext2 = |from, to, attrs: Option<MarkAttrs>| {
		let st = with_text(&two_links(), from, to);
		range(&after(&st, extend_mark_range(MarkType::Link, attrs)))
	};
	assert_eq!(ext2(7, 7, Some(link("foo").attrs)), (5, 9));
	assert_eq!(ext2(2, 2, None), (2, 2));
	assert_eq!(ext2(7, 11, Some(link("foo").attrs)), (7, 11));
	assert_eq!(ext2(7, 7, None), (5, 9));
	assert_eq!(ext2(7, 7, Some(MarkAttrs::None)), (5, 13));
	let d = doc_![p![
		a!("https://tiptap.dev"; strong!["Highlighted "], "link."),
		a!("https://tiptap.dev/invalid"; "another link"),
	]];
	let st = with_text(&d, 5, 5);
	assert_eq!(range(&after(&st, extend_mark_range(MarkType::Link, None))), (1, 18));
}

// --- deleting --------------------------------------------------------------

#[test]
fn delete_selection_cases() {
	apply(&doc_![p!["hel<a>lo"]], delete_selection, None);
	apply(&doc_![p!["<a>hello <b>world"]], delete_selection, Some(&doc_![p!["<a>world"]]));
	apply(&doc_![p!["o<a>ne"], p!["t<b>wo"]], delete_selection, Some(&doc_![p!["o<a>wo"]]));
	let d = doc_![p!["hello world"]];
	let st = EditorState::with_selection(d.node().clone(), Selection::all(d.node()));
	let st = after(&st, delete_selection);
	assert_eq!(st.doc, *doc_![p![]].node());
	assert!(st.selection.empty() && !st.selection.is_all());
}

#[test]
fn delete_current_node_removes_an_empty_block() {
	apply(&doc_![p!["a"], p!["<a>"], p!["b"]], delete_current_node, Some(&doc_![p!["a"], p!["b"]]));
	apply(&doc_![p!["a<a>"]], delete_current_node, None);
}

#[test]
fn delete_node_removes_the_ancestor() {
	apply(
		&doc_![p!["a"], blockquote![p!["b<a>"]]],
		delete_node(NodeType::Blockquote),
		Some(&doc_![p!["a"]]),
	);
	apply(&doc_![p!["a<a>"]], delete_node(NodeType::Blockquote), None);
}

#[test]
fn delete_range_deletes() {
	apply(&doc_![p!["abcd"]], delete_range(2, 4), Some(&doc_![p!["ad"]]));
}

// --- undoInputRule ---------------------------------------------------------

/// The state after the heading rule turned a typed `# ` into an empty
/// heading, with its undo record (the typed space at 2..3).
fn after_heading_rule() -> EditorState {
	let typed = doc_![p!["# "]];
	let mut rule = Transform::new(typed.node().clone());
	rule.delete(1, 3).expect("delete the markup");
	rule
		.set_block_type(1, 1, NodeType::Heading, Some(heading(1)))
		.expect("make a heading");
	assert_eq!(rule.doc(), doc_![h1![]].node());
	let mut st = EditorState::with_selection(rule.doc().clone(), Selection::cursor_at(1));
	st.rule_undo = Some(Arc::new(RuleUndo {
		transform: rule,
		from:      2,
		to:        3,
		text:      " ".into(),
	}));
	st
}

#[test]
fn undo_input_rule_restores_the_typed_text() {
	let st = after(&after_heading_rule(), undo_input_rule);
	assert_eq!(st.doc, *doc_![p!["# "]].node());
	assert_eq!(st.selection, Selection::cursor_at(3));
}

#[test]
fn undo_input_rule_needs_a_record() {
	assert!(!can(&state(&doc_![h1!["<a>"]]), undo_input_rule));
	assert!(can(&after_heading_rule(), undo_input_rule));
}

#[test]
fn undo_input_rule_without_text_deletes_the_range() {
	let typed = doc_![p!["ab"]];
	let mut rule = Transform::new(typed.node().clone());
	rule
		.add_mark(1, 3, Mark::new(MarkType::Strong))
		.expect("bold");
	let mut st = EditorState::with_selection(rule.doc().clone(), Selection::cursor_at(3));
	st.rule_undo = Some(Arc::new(RuleUndo {
		transform: rule,
		from:      2,
		to:        3,
		text:      String::new(),
	}));
	let st = after(&st, undo_input_rule);
	assert_eq!(st.doc, *doc_![p!["a"]].node());
}

// --- insertContent / insertContentAt ---------------------------------------

/// Plain text.
fn text(s: &str) -> Node {
	Node::text_node(s, MarkSet::none())
}

#[test]
fn insert_text_node() {
	let st = with_text(&doc_![p!["hello"]], 6, 6);
	let st = after(&st, insert_content(Content::Node(text("world")), InsertOptions::default()));
	assert_eq!(st.doc, *doc_![p!["helloworld"]].node());
	assert_eq!(st.selection, Selection::cursor_at(11));
}

#[test]
fn insert_block_splits_or_goes_before() {
	let d = doc_![p!["HelloWorld"]];
	let rule = || Content::Node(hr().node().clone());
	let st = after(&with_text(&d, 6, 6), insert_content(rule(), InsertOptions::default()));
	assert_eq!(st.doc, *doc_![p!["Hello"], hr(), p!["World"]].node());
	let st = after(&with_text(&d, 1, 1), insert_content(rule(), InsertOptions::default()));
	assert_eq!(st.doc, *doc_![hr(), p!["HelloWorld"]].node());
}

#[test]
fn insert_block_replaces_an_empty_textblock() {
	let d = doc_![p!["a"], p!["<a>"]];
	apply(
		&d,
		insert_content(Content::Node(hr().node().clone()), InsertOptions::default()),
		Some(&doc_![p!["a"], hr()]),
	);
}

#[test]
fn insert_content_at_adjusts_from_only_for_blocks() {
	let d = doc_![p!["first"], p!["second"]];
	let first_step_from = |content: Content| {
		let st = with_text(&d, 1, 1);
		let tr =
			run(&st, insert_content_at(InsertAt::Pos(8), content, InsertOptions::default()), None)
				.expect("inserts");
		match &tr.steps()[0] {
			Step::Replace(s) => s.from,
			other => panic!("unexpected step {other:?}"),
		}
	};
	let bold = Node::text_node("hello", MarkSet::one(Mark::new(MarkType::Strong)));
	assert_eq!(first_step_from(Content::Fragment(Fragment::from_node(bold))), 8);
	assert_eq!(first_step_from(Content::Node(p!["new"].node().clone())), 7);
}

#[test]
fn insert_content_at_start_of_paragraph() {
	let d = doc_![p!["existing text"]];
	let at = |content| {
		let st = with_text(&d, 1, 1);
		after(&st, insert_content_at(InsertAt::Pos(1), content, InsertOptions::default())).doc
	};
	let bold = Node::text_node("hello", MarkSet::one(Mark::new(MarkType::Strong)));
	assert_eq!(at(Content::Node(bold)), *doc_![p![strong!["hello"], "existing text"]].node());
	assert_eq!(
		at(Content::Node(p!["new paragraph"].node().clone())),
		*doc_![p!["new paragraph"], p!["existing text"]].node()
	);
	assert_eq!(at(Content::Node(text("hello"))), *doc_![p!["helloexisting text"]].node());
}

#[test]
fn insert_open_slice_fits_into_the_range() {
	let slice =
		Slice::new(Fragment::from_vec(vec![p!["x"].node().clone(), p!["y"].node().clone()]), 1, 1);
	apply(
		&doc_![p!["a<a>b"]],
		insert_content(Content::Slice(slice), InsertOptions::default()),
		Some(&doc_![p!["ax"], p!["y<a>b"]]),
	);
}

#[test]
fn insert_content_keeps_the_selection_when_asked() {
	let options = InsertOptions { update_selection: false, ..InsertOptions::default() };
	let st = with_text(&doc_![p!["ab"]], 2, 2);
	let st = after(&st, insert_content_at(InsertAt::Pos(1), Content::Node(text("xy")), options));
	assert_eq!(st.doc, *doc_![p!["xyab"]].node());
	assert_eq!(st.selection, Selection::cursor_at(4));
}

#[test]
fn insert_content_marks_text_for_input_rules() {
	let options = InsertOptions { apply_input_rules: true, ..InsertOptions::default() };
	let st = with_text(&doc_![p!["ab"]], 3, 3);
	let tr = run(&st, insert_content(Content::Node(text("-")), options), None).expect("inserts");
	assert_eq!(tr.meta.apply_input_rules, Some((3, "-".into())));
}

#[test]
fn insert_invalid_content_fails() {
	let bad = NodeType::BulletList.create(None, Fragment::empty(), MarkSet::none());
	apply(&doc_![p!["a<a>"]], insert_content(Content::Node(bad), InsertOptions::default()), None);
}

// --- setContent / clearContent ---------------------------------------------

#[test]
fn set_and_clear_content() {
	apply(
		&doc_![p!["a"], p!["b"]],
		set_content(Content::Node(doc_![h1!["x"]].node().clone())),
		Some(&doc_![h1!["x"]]),
	);
	apply(&doc_![h1!["a"], p!["b"]], clear_content, Some(&doc_![p![]]));
}

// --- insertDefaultBlock ----------------------------------------------------

/// [`insert_default_block`] at `pos` with `content`.
fn default_block(pos: Option<usize>, content: Option<Content>) -> impl Fn(&mut Cx<'_>) -> bool {
	insert_default_block(InsertDefaultBlockOptions {
		pos,
		content,
		..InsertDefaultBlockOptions::default()
	})
}

#[test]
fn insert_default_block_positions() {
	let d = doc_![p!["hello world"]];
	apply(
		&doc_!["<a>", p!["hello world"]],
		default_block(None, None),
		Some(&doc_![p![], p!["hello world"]]),
	);
	apply(&d, default_block(Some(0), None), Some(&doc_![p![], p!["hello world"]]));
	apply(&doc_![p!["h<a>ello world"]], default_block(None, None), None);
	apply(&d, default_block(Some(13), None), Some(&doc_![p!["hello world"], p![]]));
}

#[test]
fn insert_default_block_in_a_quote() {
	let d = doc_![blockquote![p!["quote"]]];
	apply(&d, default_block(Some(1), None), Some(&doc_![blockquote![p![], p!["quote"]]]));
	apply(&d, default_block(Some(2), None), None);
	apply(
		&d,
		default_block(Some(1), Some(Content::Node(text("new content")))),
		Some(&doc_![blockquote![p!["new content"], p!["quote"]]]),
	);
}

#[test]
fn insert_default_block_content_and_attributes() {
	let d = doc_![p!["hello world"]];
	let bold = Node::text_node("bold", MarkSet::one(Mark::new(MarkType::Strong)));
	apply(
		&d,
		default_block(Some(0), Some(Content::Node(bold))),
		Some(&doc_![p![strong!["bold"]], p!["hello world"]]),
	);
	// Heading attributes do not suit a paragraph.
	let options = InsertDefaultBlockOptions {
		pos: Some(0),
		attrs: Some(heading(2)),
		..InsertDefaultBlockOptions::default()
	};
	apply(&d, insert_default_block(options), Some(&doc_![p![], p!["hello world"]]));
}

#[test]
fn insert_default_block_selection() {
	let d = doc_![p!["hello world"]];
	let st = with_text(&d, 1, 1);
	let st = after(&st, default_block(Some(0), Some(Content::Node(text("Hello")))));
	assert_eq!(st.selection, Selection::cursor_at(6));
	let options = InsertDefaultBlockOptions {
		pos: Some(0),
		update_selection: false,
		..InsertDefaultBlockOptions::default()
	};
	let st = after(&with_text(&d, 1, 1), insert_default_block(options));
	assert_eq!(st.selection.from(), 3);
}

// --- selections ------------------------------------------------------------

#[test]
fn set_text_selection_clamps() {
	let st = state(&doc_![p!["hello"]]);
	assert_eq!(range(&after(&st, set_text_selection(0, 100))), (1, 6));
	assert_eq!(range(&after(&st, set_text_selection(2, 4))), (2, 4));
}

#[test]
fn set_node_selection_selects_the_node_after() {
	let st = state(&doc_![p!["a"], hr()]);
	let st2 = after(&st, set_node_selection(3));
	assert_eq!(st2.selection, Selection::Node { from: 3, to: 4 });
	assert!(!can(&st, set_node_selection(100)));
}

// --- attributes ------------------------------------------------------------

#[test]
fn update_attributes_at_a_caret_takes_the_innermost() {
	let checked = |a: &Attrs| match a {
		Attrs::ListItem { .. } => item(Some(true)),
		other => other.clone(),
	};
	apply(
		&doc_![ul![li![p!["a"], ul![li![p!["b<a>"]]]]]],
		update_attributes(NodeType::ListItem, checked),
		Some(&doc_![ul![li![p!["a"], ul![task!(true; p!["b"])]]]]),
	);
	apply(&doc_![p!["a<a>"]], update_attributes(NodeType::ListItem, checked), None);
}

#[test]
fn update_attributes_over_a_range() {
	let level3 = |_: &Attrs| heading(3);
	apply(
		&doc_![h1!["a<a>b"], p!["c"], h2!["d<b>e"]],
		update_attributes(NodeType::Heading, level3),
		Some(&doc_![h!(3; "ab"), p!["c"], h!(3; "de")]),
	);
}

#[test]
fn update_mark_attributes_changes_marks_starting_in_the_selection() {
	let to_y = |_: &MarkAttrs| link("y").attrs;
	apply(
		&doc_![p!["<a>a", a!("x"; "bc"), "d<b>"]],
		update_mark_attributes(MarkType::Link, to_y),
		Some(&doc_![p!["a", a!("y"; "bc"), "d"]]),
	);
	apply(&doc_![p![a!("x"; "a<a>bc")]], update_mark_attributes(MarkType::Link, to_y), None);
}

#[test]
fn reset_attributes_restores_defaults() {
	apply(&doc_![h!(3; "a<a>b")], reset_attributes(NodeType::Heading), Some(&doc_![h1!["ab"]]));
	apply(&doc_![p!["a<a>b"]], reset_attributes(NodeType::Heading), None);
}

// --- splitBlock ------------------------------------------------------------

#[test]
fn split_block_at_the_caret() {
	apply(&doc_![p!["one<a>two"]], split_block(true), Some(&doc_![p!["one"], p!["<a>two"]]));
}

#[test]
fn split_block_deletes_the_selection_first() {
	apply(&doc_![p!["on<a>e"], p!["t<b>wo"]], split_block(true), Some(&doc_![p!["on"], p!["wo"]]));
}

#[test]
fn split_block_fails_cleanly_when_the_deletion_leaves_no_split() {
	let d = doc_![p!["<a>one"], p!["<b>two"]];
	apply(&d, split_block(true), None);
	assert!(!can(&state(&d), split_block(true)));
	let d = doc_![p!["<a>one"], callout!(CalloutKind::Note; p!["<b>two"])];
	let _ = run(&state(&d), split_block(true), None);
}

#[test]
fn split_block_at_heading_edges() {
	apply(&doc_![h1!["abc<a>"]], split_block(true), Some(&doc_![h1!["abc"], p!["<a>"]]));
	apply(&doc_![h1!["<a>abc"]], split_block(true), Some(&doc_![p![], h1!["abc"]]));
	apply(&doc_![h1!["a<a>bc"]], split_block(true), Some(&doc_![h1!["a"], h1!["bc"]]));
}

#[test]
fn split_block_keeps_splittable_marks() {
	let st = state(&doc_![p![strong![a!("x"; "ab<a>")], "c"]]);
	let kept = after(&st, split_block(true))
		.stored_marks
		.expect("marks kept");
	assert!(kept.has(MarkType::Strong) && !kept.has(MarkType::Link));
	assert!(after(&st, split_block(false)).stored_marks.is_none());
}

#[test]
fn split_block_in_a_list_item_splits_its_paragraph() {
	apply(
		&doc_![ul![task!(true; p!["a<a>"])]],
		split_block(true),
		Some(&doc_![ul![task!(true; p!["a"], p![])]]),
	);
}

#[test]
fn split_block_splits_around_a_selected_block() {
	apply(
		&doc_![blockquote![p!["a"], "<a>", p!["b"]]],
		split_block(true),
		Some(&doc_![blockquote![p!["a"]], blockquote![p!["b"]]]),
	);
	apply(&doc_![blockquote!["<a>", p!["b"]]], split_block(true), None);
}
