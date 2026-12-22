//! `prosemirror-model`'s tests on this schema: content expressions,
//! replacing, resolving, slicing, mark sets and nodes.

use super::{
	Fragment, Mark, MarkSet, MarkType, Node, NodeType, ReplaceError, Slice,
	content::{Match, parse},
};
use crate::edit::builder::{
	Built, a, blockquote, br, code, doc_, em, h1, h2, hr, img, li, ol, p, pre, strong, ul,
};

/// Whether `types` (space-separated) match `expr` to a valid end.
fn matches(expr: &str, types: &str) -> bool {
	let (table, start) = parse(expr);
	let mut m = Some(Match::in_table(&table, start));
	for t in types.split(' ').filter(|t| !t.is_empty()) {
		m = m.and_then(|m| m.match_type(NodeType::named(t).expect("a type")));
	}
	m.is_some_and(Match::valid_end)
}

#[test]
fn content_expressions_match_sequences() {
	let valid = |e, t| assert!(matches(e, t), "{e:?} should match {t:?}");
	let invalid = |e, t| assert!(!matches(e, t), "{e:?} should not match {t:?}");
	valid("", "");
	invalid("", "image");
	valid("image*", "");
	valid("image*", "image image image image");
	invalid("image*", "image text");
	valid("inline*", "image text");
	invalid("inline*", "paragraph");
	valid("(paragraph | heading)", "paragraph");
	invalid("(paragraph | heading)", "image");
	valid("paragraph horizontal_rule paragraph", "paragraph horizontal_rule paragraph");
	invalid("paragraph horizontal_rule", "paragraph horizontal_rule paragraph");
	invalid("paragraph horizontal_rule paragraph", "paragraph horizontal_rule");
	invalid("paragraph horizontal_rule", "horizontal_rule paragraph horizontal_rule");
	valid("heading paragraph*", "heading");
	valid("heading paragraph+", "heading paragraph paragraph");
	invalid("heading paragraph+", "heading");
	invalid("heading paragraph+", "paragraph paragraph");
	valid("image?", "image");
	valid("image?", "");
	invalid("image?", "image image");
	valid("(heading paragraph+)+", "heading paragraph heading paragraph paragraph");
	invalid(
		"(heading paragraph+)+",
		"heading paragraph heading paragraph paragraph horizontal_rule",
	);
	valid("hard_break{2}", "hard_break hard_break");
	invalid("hard_break{2}", "hard_break");
	invalid("hard_break{2}", "hard_break hard_break hard_break");
	valid("hard_break{2, 4}", "hard_break hard_break");
	valid("hard_break{2, 4}", "hard_break hard_break hard_break hard_break");
	invalid("hard_break{2, 4}", "hard_break hard_break hard_break hard_break hard_break");
	invalid("hard_break{2, 4} text*", "hard_break hard_break image");
	valid("hard_break{2, 4} image?", "hard_break hard_break image");
	valid("hard_break{2,}", "hard_break hard_break hard_break hard_break");
	invalid("hard_break{2,}", "hard_break");
}

/// What `expr` inserts between `before`'s and `after`'s content to end
/// validly.
fn fill(expr: &str, before: &Built, after: &Built) -> Option<Fragment> {
	let (table, start) = parse(expr);
	let m = Match::in_table(&table, start);
	let b = before.node().content();
	m.match_fragment(b, 0, b.child_count())?
		.fill_before(after.node().content(), true, 0)
}

#[test]
fn fill_before_inserts_what_a_sequence_needs() {
	let content = |b: Built| b.node().content().clone();
	assert_eq!(
		fill("paragraph horizontal_rule paragraph", &doc_![p![], hr()], &doc_![p![]]),
		Some(Fragment::empty())
	);
	assert_eq!(
		fill("paragraph horizontal_rule paragraph", &doc_![p![]], &doc_![p![]]),
		Some(content(doc_![hr()]))
	);
	assert_eq!(fill("hard_break*", &p![br()], &p![br()]), Some(Fragment::empty()));
	assert_eq!(fill("hard_break+", &p![], &p![]), Some(content(p![br()])));
	assert_eq!(fill("hard_break+", &p![], &p![img()]), None);
	assert_eq!(fill("heading+ paragraph+", &doc_![h1![]], &doc_![]), Some(content(doc_![p![]])));
	assert_eq!(fill("hard_break{3}", &p![br()], &p![br()]), Some(content(p![br()])));
	assert_eq!(fill("hard_break{3}", &p![br(), br()], &p![br(), br()]), None);
	assert_eq!(
		fill("code_block{2} paragraph{2}", &doc_![pre![]], &doc_![p![]]),
		Some(content(doc_![pre![], p![]]))
	);
	assert_eq!(
		fill("heading paragraph? horizontal_rule", &doc_![h1![]], &doc_![]),
		Some(content(doc_![hr()]))
	);
}

#[test]
fn the_schema_has_no_dead_ends_and_fills_with_paragraphs() {
	for t in NodeType::ALL {
		let m = t.content_match();
		if !m.valid_end() {
			assert!(m.default_type().is_some(), "{} cannot be filled", t.name());
		}
	}
	assert_eq!(NodeType::Doc.content_match().default_type(), Some(NodeType::Paragraph));
	let filled = NodeType::ListItem
		.create_and_fill(None, Fragment::empty(), MarkSet::none())
		.expect("fills");
	assert_eq!(format!("{filled:?}"), "list_item(paragraph)");
	assert!(NodeType::Paragraph.is_textblock());
	assert!(NodeType::CodeBlock.is_textblock() && NodeType::CodeBlock.is_code());
	assert!(NodeType::HardBreak.is_leaf() && NodeType::Image.is_atom());
	assert!(!NodeType::CodeBlock.allows_mark_type(MarkType::Strong));
	// A paragraph wraps into a list through its item.
	let wrap = NodeType::BulletList
		.content_match()
		.find_wrapping(NodeType::Paragraph)
		.expect("wraps");
	assert_eq!(&wrap[..], &[NodeType::ListItem]);
}

/// Replaces `<a>..<b>` of `d` with `<a>..<b>` of `insert` (or nothing).
fn rpl(d: &Built, insert: Option<&Built>) -> Result<Node, ReplaceError> {
	let slice = insert.map_or_else(Slice::empty, |i| i.node().slice(i.tag("a"), i.tag("b"), false));
	d.node().replace(d.tag("a"), d.tag("b"), &slice)
}

#[test]
fn replace_joins_merges_and_splits() {
	let ok = |d: Built, insert: Option<Built>, expected: Built| {
		assert_eq!(rpl(&d, insert.as_ref()).expect("fits"), *expected.node());
	};
	ok(doc_![p!["on<a>e"], p!["t<b>wo"]], None, doc_![p!["onwo"]]);
	ok(doc_![p!["on<a>e"], p!["t<b>wo"]], Some(doc_![p!["xx<a>xx"], p!["yy<b>yy"]]), doc_![
		p!["onxx"],
		p!["yywo"]
	]);
	ok(doc_![p!["on<a>e"], p!["t<b>wo"]], Some(doc_![p!["<a>H<b>"]]), doc_![p!["onHwo"]]);
	ok(doc_![p!["before"], p!["on<a><b>e"], p!["after"]], Some(doc_![p!["<a>H<b>"]]), doc_![
		p!["before"],
		p!["onHe"],
		p!["after"]
	]);
	ok(doc_![p!["on<a>e"], p!["t<b>wo"]], Some(doc_![h1!["<a>H<b>"]]), doc_![p!["onHwo"]]);
	ok(
		doc_![blockquote![blockquote![p!["on<a>e"], p!["t<b>wo"]]]],
		Some(doc_![p!["<a>H<b>"]]),
		doc_![blockquote![blockquote![p!["onHwo"]]]],
	);
	ok(doc_![blockquote![p!["a<a>bc<b>d"]]], Some(doc_![p!["x<a>y<b>z"]]), doc_![blockquote![p![
		"ayd"
	]]]);
	ok(
		doc_![blockquote![blockquote![p!["on<a>e"], p!["two"], "<b>", p!["three"]]]],
		Some(doc_![blockquote![p!["aa<a>aa"], p!["bb"], p!["cc"], "<b>", p!["dd"]]]),
		doc_![blockquote![blockquote![p!["onaa"], p!["bb"], p!["cc"], p!["three"]]]],
	);
	ok(
		doc_![blockquote![blockquote![p!["on<a>e"], p!["two"], p!["three"]], "<b>", p!["x"]]],
		Some(doc_![blockquote![p!["aa<a>aa"], p!["bb"], p!["cc"]], "<b>", p!["dd"]]),
		doc_![blockquote![blockquote![p!["onaa"], p!["bb"], p!["cc"]], p!["x"]]],
	);
	ok(
		doc_![blockquote![blockquote![p!["hell<a>o"]]], blockquote![blockquote![p!["<b>a"]]]],
		None,
		doc_![blockquote![blockquote![p!["hella"]]]],
	);
	ok(
		doc_![blockquote![blockquote![p!["hell<a>o"]]], blockquote![blockquote![p!["<b>a"]]]],
		Some(doc_![p!["<a>i<b>"]]),
		doc_![blockquote![blockquote![p!["hellia"]]]],
	);
	ok(doc_![p!["foo<a><b>bar"]], Some(doc_![p!["<a>x"], p!["y<b>"]]), doc_![p!["foox"], p![
		"ybar"
	]]);
	ok(
		doc_![blockquote![p!["foo<a>x<b>bar"]]],
		Some(doc_![blockquote![p!["<a>x"]], blockquote![p!["y<b>"]]]),
		doc_![blockquote![p!["foox"]], blockquote![p!["ybar"]]],
	);
	ok(
		doc_![blockquote![p!["foo<a>u"], p!["v<b>bar"]]],
		Some(doc_![blockquote![p!["<a>x"]], blockquote![p!["y<b>"]]]),
		doc_![blockquote![p!["foox"]], blockquote![p!["ybar"]]],
	);
	ok(doc_![h1!["foo<a>bar"], "<b>"], Some(doc_![p!["foo<a>baz"], "<b>"]), doc_![h1!["foobaz"]]);
	ok(doc_![h1!["<a>bar"], "<b>"], Some(doc_![p!["foo<a>baz"], "<b>"]), doc_![h1!["baz"]]);
	ok(doc_![h2!["a<a>b"], p!["c<b>d"]], Some(doc_![p!["<a>", code!["x"], "<b>"]]), doc_![h2![
		"a",
		code!["x"],
		"d"
	]]);
}

#[test]
fn replace_rejects_what_does_not_fit() {
	let bad = |d: Built, insert: Option<Built>| rpl(&d, insert.as_ref()).unwrap_err();
	assert_eq!(
		bad(doc_![p!["<a><b>"]], Some(doc_![blockquote![p!["<a>"]], "<b>"])),
		ReplaceError::TooDeep
	);
	assert_eq!(bad(doc_![p!["<a><b>"]], Some(doc_!["<a>", p!["<b>"]])), ReplaceError::OpenDepths);
	assert!(matches!(
		bad(doc_!["<a><b>"], Some(doc_![p!["<a>foo<b>"]])),
		ReplaceError::Content(NodeType::Doc)
	));
	assert!(matches!(
		bad(doc_![ul![li![p!["a"]], "<a>"], "<b>"], Some(doc_![p!["foo", "<a>"], "<b>"])),
		ReplaceError::Join(..)
	));
	assert!(matches!(
		bad(doc_![blockquote![p!["a"], "<a>"], ul!["<b>", li![p!["b"]]]], None),
		ReplaceError::Join(..)
	));
	assert!(matches!(
		bad(doc_![blockquote!["<a>", p!["hi"]], "<b>"], Some(doc_![blockquote!["hi", "<a>"], "<b>"])),
		ReplaceError::Content(_)
	));
}

#[test]
fn resolve_reflects_the_document_structure() {
	let d = doc_![p!["ab"], blockquote![p![em!["cd"], "ef"]]];
	let d = d.node();
	// (position, depth, parent offset, text before, text after)
	let expected: [(usize, usize, usize, &str, &str); 13] = [
		(0, 0, 0, "", "ab"),
		(1, 1, 0, "", "ab"),
		(2, 1, 1, "a", "b"),
		(3, 1, 2, "ab", ""),
		(4, 0, 4, "ab", "cdef"),
		(5, 1, 0, "", "cdef"),
		(6, 2, 0, "", "cd"),
		(7, 2, 1, "c", "d"),
		(8, 2, 2, "cd", "ef"),
		(9, 2, 3, "e", "f"),
		(10, 2, 4, "ef", ""),
		(11, 1, 6, "cdef", ""),
		(12, 0, 12, "cdef", ""),
	];
	for (pos, depth, offset, before, after) in expected {
		let r = d.resolve(pos);
		assert_eq!(r.depth(), depth, "depth at {pos}");
		assert_eq!(r.parent_offset(), offset, "offset at {pos}");
		let text = |n: Option<Node>| n.map_or_default(|n| n.text_content());
		assert_eq!(text(r.node_before()), before, "before {pos}");
		assert_eq!(text(r.node_after()), after, "after {pos}");
	}
	let r = d.resolve(8);
	assert_eq!((r.start(1), r.end(1), r.before(1), r.after(1)), (5, 11, 4, 12));
	assert_eq!((r.start(2), r.end(2), r.before(2), r.after(2)), (6, 10, 5, 11));
	let d = doc_![blockquote![p!["one"], blockquote![p!["two ", em!["three"]], p!["four"]]]];
	let r = d.node().resolve(12);
	assert_eq!([r.pos_at_index(0, 3), r.pos_at_index(1, 3), r.pos_at_index(2, 3)], [8, 12, 17]);
	assert_eq!([r.pos_at_index(0, 2), r.pos_at_index(1, 2), r.pos_at_index(2, 2)], [7, 18, 24]);
	assert_eq!([r.pos_at_index(0, 1), r.pos_at_index(1, 1), r.pos_at_index(2, 1)], [1, 6, 25]);
	assert_eq!([r.pos_at_index(0, 0), r.pos_at_index(1, 0)], [0, 26]);
}

#[test]
fn slices_cut_and_report_open_depths() {
	let t = |d: Built, expect: Built, open: (usize, usize)| {
		let end = d.try_tag("b").unwrap_or_else(|| d.node().content().size());
		let s = d.node().slice(d.try_tag("a").unwrap_or(0), end, false);
		assert_eq!(s.content, *expect.node().content(), "{:?}", d.node());
		assert_eq!((s.open_start, s.open_end), open, "{:?}", d.node());
	};
	t(doc_![p!["hello<b> world"]], doc_![p!["hello"]], (0, 1));
	t(doc_![p!["hello<b> world"], p!["rest"]], doc_![p!["hello"]], (0, 1));
	t(doc_![p!["hello ", em!["WOR<b>LD"]]], doc_![p!["hello ", em!["WOR"]]], (0, 1));
	t(doc_![p!["a"], "<b>", p!["b"]], doc_![p!["a"]], (0, 0));
	t(
		doc_![blockquote![ul![li![p!["a"]], li![p!["b<b>"]]]]],
		doc_![blockquote![ul![li![p!["a"]], li![p!["b"]]]]],
		(0, 4),
	);
	t(doc_![ol![li![p!["a<b>b"]]]], doc_![ol![li![p!["a"]]]], (0, 3));
	t(doc_![p!["hello<a> world"]], doc_![p![" world"]], (1, 0));
	t(doc_![p!["foo"], p!["bar<a>baz"]], doc_![p!["baz"]], (1, 0));
	t(
		doc_![p!["a sentence with an ", em!["emphasized ", a!["u"; "li<a>nk"]], " in it"]],
		doc_![p![em![a!["u"; "nk"]], " in it"]],
		(1, 0),
	);
	t(doc_![p!["hell<a>o wo<b>rld"]], p!["o wo"], (0, 0));
	t(doc_![p!["on<a>e"], p!["t<b>wo"]], doc_![p!["e"], p!["t"]], (1, 1));
	t(
		doc_![ul![li![p!["hello"]], li![p!["wo<a>rld"]], li![p!["x"]]], p![em!["bo<b>o"]]],
		doc_![ul![li![p!["rld"]], li![p!["x"]]], p![em!["bo"]]],
		(3, 1),
	);
	t(
		doc_![blockquote![p!["foo<a>bar"], ul![li![p!["a"]], li![p!["b"], "<b>", p!["c"]]], p!["d"]]],
		blockquote![p!["bar"], ul![li![p!["a"]], li![p!["b"]]]],
		(1, 2),
	);
	let d = doc_![blockquote![p!["fo<a>o"], p!["bar<b>"]]];
	let s = d.node().slice(d.tag("a"), d.tag("b"), true);
	assert_eq!(format!("{:?}", s.content), "<blockquote(paragraph(\"o\"), paragraph(\"bar\"))>");
	assert_eq!((s.open_start, s.open_end), (2, 2));
}

#[test]
fn mark_sets_keep_rank_order_and_replace_themselves() {
	let em_ = Mark::new(MarkType::Em);
	let strong_ = Mark::new(MarkType::Strong);
	let code_ = Mark::new(MarkType::Code);
	let link = |h: &str| Mark::link(h, None);
	let set = |marks: Vec<Mark>| MarkSet::from_sorted(marks);
	assert_eq!(em_.add_to_set(&MarkSet::none()), set(vec![em_.clone()]));
	assert_eq!(em_.add_to_set(&set(vec![em_.clone()])), set(vec![em_.clone()]));
	assert_eq!(em_.add_to_set(&set(vec![strong_.clone()])), set(vec![strong_.clone(), em_.clone()]));
	assert_eq!(
		link("http://bar").add_to_set(&set(vec![link("http://foo"), em_.clone()])),
		set(vec![link("http://bar"), em_.clone()])
	);
	assert_eq!(
		code_.add_to_set(&set(vec![link("x"), strong_.clone(), em_.clone()])),
		set(vec![link("x"), strong_.clone(), em_.clone(), code_.clone()])
	);
	assert_eq!(
		strong_.add_to_set(&set(vec![em_.clone(), code_.clone()])),
		set(vec![strong_.clone(), em_.clone(), code_.clone()])
	);
	assert_ne!(link("http://foo"), Mark::link("http://foo", Some("t")));
	let s = set(vec![strong_.clone(), em_.clone()]);
	assert_eq!(em_.remove_from_set(&s), set(vec![strong_]));
	assert_eq!(code_.remove_from_set(&s), s);
	// A link is not inclusive: text typed at its end leaves it.
	let d = doc_![p![a!["u"; "link"], "<a>"]];
	assert!(d.node().resolve(5).marks().is_empty());
	let d = doc_![p![em!["x"], "y"]];
	assert!(d.node().resolve(2).marks().has(MarkType::Em));
}

#[test]
fn nodes_cut_compare_and_report_text() {
	let d = doc_![p!["foo", em!["bar", strong!["baz"]], " "], p!["two"]];
	let d = d.node();
	assert_eq!(
		format!("{d:?}"),
		"doc(paragraph(\"foo\", em(\"bar\"), strong(em(\"baz\")), \" \"), paragraph(\"two\"))"
	);
	assert_eq!(d.text_between(1, 12, Some("|"), None), "foobarbaz ");
	assert_eq!(d.text_between(0, d.content().size(), Some("|"), None), "foobarbaz |two");
	assert_eq!(*d.cut(2, 8).content(), *doc_![p!["oo", em!["bar", strong!["b"]]]].node().content());
	let joined = Fragment::from_vec(vec![
		Node::text_node("a", MarkSet::none()),
		Node::text_node("b", MarkSet::none()),
	]);
	assert_eq!(joined.child_count(), 1);
	assert_eq!(joined.child(0).text(), Some("ab"));
	assert_eq!(d.node_at(2).and_then(|n| n.text().map(str::to_owned)), Some("foo".to_owned()));
	assert_eq!(d.node_at(4).and_then(|n| n.text().map(str::to_owned)), Some("bar".to_owned()));
	assert!(d.check().is_ok());
	let bad = NodeType::Doc.create(
		None,
		Fragment::from_node(Node::text_node("x", MarkSet::none())),
		MarkSet::none(),
	);
	assert!(bad.check().is_err());
	// Byte positions: a multi-byte character counts its UTF-8 length.
	let d = doc_![p!["é<a>x"]];
	assert_eq!(d.tag("a"), 3);
	assert_eq!(d.node().resolve(3).text_offset(), 2);
}

#[test]
fn fragments_find_children_and_differences() {
	let d = doc_![p!["a"], p!["bc"], p!["d"]];
	let c = d.node().content();
	assert_eq!(c.find_index(0), (0, 0));
	assert_eq!(c.find_index(3), (1, 3));
	assert_eq!(c.find_index(4), (1, 3));
	assert_eq!(c.find_index(7), (2, 7));
	assert_eq!(c.find_index(10), (3, 10));
	let e = doc_![p!["a"], p!["bxc"], p!["d"]];
	assert_eq!(c.find_diff_start(e.node().content(), 0), Some(5));
	assert_eq!(c.find_diff_end(e.node().content(), 10, 11), Some((5, 6)));
	assert_eq!(c.find_diff_start(c, 0), None);
}
