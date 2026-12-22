//! Core commands (`core/src/commands`) and helpers
//! (`core/src/helpers`).
//!
//! Wrappers of the generic commands live in [`base`]; this module
//! holds the commands implemented here itself. Typed attributes replace
//! Tiptap's attribute objects: where Tiptap matches a partial object
//! (`objectIncludes`), [`attrs_include`] and [`mark_attrs_include`] compare
//! what the attributes mean, not how the source wrote the node.

use std::mem::discriminant;

use super::{Cx, base};
use crate::edit::{
	model::{
		Attrs, ContentMatch, Fragment, Mark, MarkAttrs, MarkSet, MarkType, Node, NodeType,
		ResolvedPos, Slice,
	},
	state::{EditorState, Selection, selection_to_insertion_end},
	transform::{Mappable, MarkRemoval, TypeAttrs, can_split, lift_target},
};

/// Content to insert (Tiptap's `Content | PMNode | Fragment`; strings are
/// parsed by the Markdown source layer before they get here).
#[derive(Clone, Debug)]
pub enum Content {
	/// One node.
	Node(Node),
	/// A run of nodes.
	Fragment(Fragment),
	/// A slice: closed slices insert like their content, open ones are
	/// fitted into the range.
	Slice(Slice),
}

impl Content {
	/// Its top-level nodes.
	fn nodes(&self) -> Vec<Node> {
		match self {
			Self::Node(n) => vec![n.clone()],
			Self::Fragment(f) => f.iter().cloned().collect(),
			Self::Slice(s) => s.content.iter().cloned().collect(),
		}
	}
}

/// Where [`insert_content_at`] inserts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InsertAt {
	/// At a position.
	Pos(usize),
	/// Over a range (replacing it).
	Range(usize, usize),
}

/// Options of [`insert_content_at`] (Tiptap's `InsertContentAtOptions`).
/// The editor has no paste rules, so Tiptap's `applyPasteRules` is absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InsertOptions {
	/// Put the caret after the inserted content.
	pub update_selection:  bool,
	/// Run input rules over the inserted text (sets
	/// [`Meta::apply_input_rules`](crate::edit::state::Meta::apply_input_rules)).
	pub apply_input_rules: bool,
}

impl Default for InsertOptions {
	fn default() -> Self {
		Self { update_selection: true, apply_input_rules: false }
	}
}

/// Options of [`insert_default_block`].
#[derive(Clone, Debug)]
pub struct InsertDefaultBlockOptions {
	/// Where to insert (`None`: the selection's start).
	pub pos:              Option<usize>,
	/// The block's attributes (ignored unless they suit the default block).
	pub attrs:            Option<Attrs>,
	/// The block's content.
	pub content:          Option<Content>,
	/// Put the caret in the new block.
	pub update_selection: bool,
}

impl Default for InsertDefaultBlockOptions {
	fn default() -> Self {
		Self {
			pos:              None,
			attrs:            None,
			content:          None,
			update_selection: true,
		}
	}
}

/// What [`is_active`] checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Active {
	/// A node type, with attributes to match (`None`: any).
	Node(NodeType, Option<Attrs>),
	/// A mark type, with attributes to match (`None`: any).
	Mark(MarkType, Option<MarkAttrs>),
}

/// An ancestor found by [`find_parent_node_closest_to_pos`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentNode {
	/// The position before it.
	pub pos:   usize,
	/// The position where its content starts.
	pub start: usize,
	/// Its depth.
	pub depth: usize,
	/// The node.
	pub node:  Node,
}

// ---------------------------------------------------------------------------
// Helpers (`core/src/helpers`)
// ---------------------------------------------------------------------------

/// Whether node attributes `have` include `want` (Tiptap's
/// `objectIncludes` over the attributes a caller names).
///
/// [`Attrs::None`] asks for nothing; a heading compares its level, a code
/// block its
/// language (an empty info string asks for any), an ordered list its start;
/// source markup (setext underline, fence, bullet, delimiter, tightness) is
/// not compared.
pub fn attrs_include(have: &Attrs, want: &Attrs) -> bool {
	match (have, want) {
		(_, Attrs::None) | (Attrs::BulletList { .. }, Attrs::BulletList { .. }) => true,
		(Attrs::Heading { level: a, .. }, Attrs::Heading { level: b, .. }) => a == b,
		(Attrs::Code { .. }, Attrs::Code { .. }) => {
			want.language().is_none() || have.language() == want.language()
		},
		(Attrs::OrderedList { start: a, .. }, Attrs::OrderedList { start: b, .. }) => a == b,
		_ => have == want,
	}
}

/// Whether mark attributes `have` include `want`: [`MarkAttrs::None`]
/// asks for nothing (`{}` upstream), anything else must be equal.
pub fn mark_attrs_include(have: &MarkAttrs, want: &MarkAttrs) -> bool {
	matches!(want, MarkAttrs::None) || have == want
}

/// Whether `attrs` are the variant nodes of `kind` take.
fn fits(kind: NodeType, attrs: &Attrs) -> bool {
	discriminant(attrs) == discriminant(&Attrs::default_for(kind))
}

/// Tiptap's `{ ...attributesToCopy, ...attributes }` for typed attributes:
/// the given attributes, else the copied ones, when they suit `kind`.
fn merge_attrs(kind: NodeType, copy: Option<&Attrs>, attrs: Option<Attrs>) -> Option<Attrs> {
	attrs
		.filter(|a| fits(kind, a))
		.or_else(|| copy.filter(|a| fits(kind, a)).cloned())
}

/// The attributes `setNode`/`toggleNode` copy: the parent's, when anchor
/// and head share it.
fn copied_attrs(doc: &Node, sel: Selection) -> Option<Attrs> {
	let anchor = sel.ranchor(doc);
	let head = sel.rhead(doc);
	anchor
		.same_parent(&head)
		.then(|| anchor.parent().attrs().clone())
}

/// `mark` with `old`'s attributes when it brings none (Tiptap's
/// `{ ...oldAttributes, ...attributes }`).
fn merge_mark(old: Option<&MarkAttrs>, mark: &Mark) -> Mark {
	match (&mark.attrs, old) {
		(MarkAttrs::None, Some(old)) => Mark { kind: mark.kind, attrs: old.clone() },
		_ => mark.clone(),
	}
}

/// `s` cut to at most `n` bytes, on a char boundary.
fn prefix(s: &str, n: usize) -> &str {
	&s[..s.floor_char_boundary(n)]
}

/// Whether `node` is empty.
///
/// Empty means text without characters, a non-atom node without
/// children, or (with
/// `check_children`) one whose children are all empty. With
/// `ignore_whitespace`, whitespace text and hard breaks count as empty.
pub fn is_node_empty(node: &Node, check_children: bool, ignore_whitespace: bool) -> bool {
	if ignore_whitespace {
		if node.kind() == NodeType::HardBreak {
			return true;
		}
		if let Some(t) = node.text() {
			return t.chars().all(char::is_whitespace);
		}
	}
	if let Some(t) = node.text() {
		return t.is_empty();
	}
	if node.is_atom() || node.is_leaf() {
		return false;
	}
	if node.child_count() == 0 {
		return true;
	}
	check_children
		&& node
			.content()
			.iter()
			.all(|c| is_node_empty(c, check_children, ignore_whitespace))
}

/// Whether a node or mark is active in the selection.
pub fn is_active(
	doc: &Node,
	sel: Selection,
	stored_marks: Option<&MarkSet>,
	active: Active,
) -> bool {
	match active {
		Active::Node(kind, attrs) => is_node_active(doc, sel, kind, attrs.as_ref()),
		Active::Mark(kind, attrs) => is_mark_active(doc, sel, stored_marks, kind, attrs.as_ref()),
	}
}

/// Whether a node of `kind` (with `attrs`, see [`attrs_include`]) is
/// around the caret, or covers the whole selection.
pub fn is_node_active(doc: &Node, sel: Selection, kind: NodeType, attrs: Option<&Attrs>) -> bool {
	let (from, to) = (sel.from(), sel.to());
	let mut matched = false;
	let mut covered = 0;
	doc.nodes_between(from, to, &mut |node, pos, _, _| {
		if node.is_text() {
			return true;
		}
		if node.kind() == kind && attrs.is_none_or(|a| attrs_include(node.attrs(), a)) {
			matched = true;
			covered += to.min(pos + node.node_size()) - from.max(pos);
		}
		true
	});
	if sel.empty() {
		return matched;
	}
	covered >= to - from
}

/// Whether a mark of `kind` is active.
///
/// Active means (with `attrs`, see [`mark_attrs_include`]) in the stored
/// marks or at the caret, or over all the selected text that may carry
/// it; text a mark that excludes `kind` covers counts once some matches.
pub fn is_mark_active(
	doc: &Node,
	sel: Selection,
	stored_marks: Option<&MarkSet>,
	kind: MarkType,
	attrs: Option<&MarkAttrs>,
) -> bool {
	let wanted = |m: &Mark| m.kind == kind && attrs.is_none_or(|a| mark_attrs_include(&m.attrs, a));
	if sel.empty() {
		let marks = stored_marks
			.cloned()
			.unwrap_or_else(|| sel.rfrom(doc).marks());
		return marks.iter().any(wanted);
	}
	let (from, to) = (sel.from(), sel.to());
	let mut selected = 0;
	let mut matched = 0;
	let mut excluded = 0;
	doc.nodes_between(from, to, &mut |node, pos, _, _| {
		if node.inline_content() && !node.kind().allows_mark_type(kind) {
			return false;
		}
		if !node.is_text() && node.marks().is_empty() {
			return true;
		}
		let len = to.min(pos + node.node_size()) - from.max(pos);
		selected += len;
		for m in node.marks() {
			if wanted(m) {
				matched += len;
			}
			if m.kind != kind && m.kind.excludes(kind) {
				excluded += len;
			}
		}
		true
	});
	if selected == 0 {
		return false;
	}
	let range = if matched > 0 {
		matched + excluded
	} else {
		matched
	};
	range >= selected
}

/// The range of the mark of `kind` at `rp`.
///
/// Looks at the node after `rp`, then the one before, and grows over
/// neighbours carrying a matching mark (`attrs`: see
/// [`mark_attrs_include`]; `None`: the found mark's own attributes).
pub fn get_mark_range(
	rp: &ResolvedPos,
	kind: MarkType,
	attrs: Option<&MarkAttrs>,
) -> Option<(usize, usize)> {
	let parent = rp.parent();
	let off = rp.parent_offset();
	let mut start = parent.child_after(off);
	if start.0.is_none_or(|n| !n.marks().has(kind)) {
		start = parent.child_before(off);
	}
	let (Some(node), index, offset) = start else {
		return None;
	};
	let first = node.marks().get(kind)?;
	let want = attrs.unwrap_or(&first.attrs);
	let matches = |n: &Node| {
		n.marks()
			.iter()
			.any(|m| m.kind == kind && mark_attrs_include(&m.attrs, want))
	};
	if !matches(node) {
		return None;
	}
	let mut start_index = index;
	let mut start_pos = rp.start(rp.depth()) + offset;
	let mut end_index = index + 1;
	let mut end_pos = start_pos + node.node_size();
	while start_index > 0 && matches(parent.child(start_index - 1)) {
		start_index -= 1;
		start_pos -= parent.child(start_index).node_size();
	}
	while end_index < parent.child_count() && matches(parent.child(end_index)) {
		end_pos += parent.child(end_index).node_size();
		end_index += 1;
	}
	Some((start_pos, end_pos))
}

/// Every mark in `from..to` with the range it covers there; for an empty
/// range, the marks at `from` with their whole ranges.
pub fn get_marks_between(from: usize, to: usize, doc: &Node) -> Vec<(Mark, usize, usize)> {
	let mut out = Vec::new();
	if from == to {
		let rp = doc.resolve(from);
		for mark in &rp.marks() {
			if let Some((a, b)) = get_mark_range(&rp, mark.kind, None) {
				out.push((mark.clone(), a, b));
			}
		}
	} else {
		doc.nodes_between(from, to, &mut |node, pos, _, _| {
			for mark in node.marks() {
				out.push((mark.clone(), pos, pos + node.node_size()));
			}
			true
		});
	}
	out
}

/// The attributes of the first mark of `kind` in the stored marks and at
/// the head (empty selection) or on the selected nodes (`None` where
/// upstream gives `{}`).
pub fn get_mark_attributes(
	doc: &Node,
	sel: Selection,
	stored_marks: Option<&MarkSet>,
	kind: MarkType,
) -> Option<MarkAttrs> {
	if sel.empty() {
		return stored_marks
			.and_then(|s| s.get(kind).cloned())
			.or_else(|| sel.rhead(doc).marks().get(kind).cloned())
			.map(|m| m.attrs);
	}
	let mut found = None;
	doc.nodes_between(sel.from(), sel.to(), &mut |node, _, _, _| {
		if found.is_none() {
			found = node.marks().get(kind).map(|m| m.attrs.clone());
		}
		found.is_none()
	});
	found
}

/// The attributes of the last (innermost) node of `kind` in the selection
/// (`None` where upstream gives `{}`).
pub fn get_node_attributes(doc: &Node, sel: Selection, kind: NodeType) -> Option<Attrs> {
	let mut found = None;
	doc.nodes_between(sel.from(), sel.to(), &mut |node, _, _, _| {
		if node.kind() == kind {
			found = Some(node.attrs().clone());
		}
		true
	});
	found
}

/// The innermost ancestor of `rp` (not the document) matching `pred`.
pub fn find_parent_node_closest_to_pos(
	rp: &ResolvedPos,
	pred: impl Fn(&Node) -> bool,
) -> Option<ParentNode> {
	(1..=rp.depth()).rev().find_map(|depth| {
		let node = rp.node(depth);
		pred(node).then(|| ParentNode {
			pos: rp.before(depth),
			start: rp.start(depth),
			depth,
			node: node.clone(),
		})
	})
}

/// The innermost ancestor of the selection's start matching `pred`.
pub fn find_parent_node(
	doc: &Node,
	sel: Selection,
	pred: impl Fn(&Node) -> bool,
) -> Option<ParentNode> {
	find_parent_node_closest_to_pos(&sel.rfrom(doc), pred)
}

/// Whether the selection is a caret at the start of its parent.
pub fn is_at_start_of_node(doc: &Node, sel: Selection) -> bool {
	sel.empty() && sel.rfrom(doc).parent_offset() == 0
}

/// Whether the selection is a caret at the end of its parent, or, with
/// `kind`, whether the anchor is one before the end of the closest
/// ancestor of that type's content.
pub fn is_at_end_of_node(doc: &Node, sel: Selection, kind: Option<NodeType>) -> bool {
	if let Some(kind) = kind {
		let Some(parent) = find_parent_node(doc, sel, |n| n.kind() == kind) else {
			return false;
		};
		let rp = doc.resolve(parent.pos + 1);
		return sel.anchor() + 1 == rp.end(rp.depth());
	}
	let rt = sel.rto(doc);
	sel.empty() && rt.parent_offset() >= rt.parent().content().size()
}

/// The first textblock type that can be created at `m`.
pub fn default_block_at(m: ContentMatch) -> Option<NodeType> {
	(0..m.edge_count())
		.map(|i| m.edge(i).0)
		.find(|t| t.is_textblock() && !t.has_required_attrs())
}

/// The attributes a node split off one with `attrs` keeps: a task's
/// box starts unchecked; everything else is kept.
pub fn get_splitted_attributes(attrs: &Attrs) -> Attrs {
	match attrs {
		Attrs::ListItem { checked: Some(_) } => Attrs::ListItem { checked: Some(false) },
		other => other.clone(),
	}
}

/// Whether `kind` is a list (the `list` group).
pub const fn is_list(kind: NodeType) -> bool {
	matches!(kind, NodeType::BulletList | NodeType::OrderedList)
}

/// The text of `rp`'s parent before it, from at most 500 bytes back:
/// hard breaks give a line break,
/// other leaves `%leaf%`.
pub fn get_text_content_from_nodes(rp: &ResolvedPos) -> String {
	/// How far back to look.
	const MAX_MATCH: usize = 500;
	let end = rp.parent_offset();
	let mut out = String::new();
	rp.parent()
		.nodes_between(end.saturating_sub(MAX_MATCH), end, &mut |node, pos, _, _| {
			let content;
			let chunk = if node.kind() == NodeType::HardBreak {
				"\n"
			} else {
				content = node.text_content();
				if content.is_empty() {
					"%leaf%"
				} else {
					content.as_str()
				}
			};
			if node.is_atom() && !node.is_text() {
				out.push_str(chunk);
			} else {
				out.push_str(prefix(chunk, end.saturating_sub(pos)));
			}
			true
		});
	out
}

/// Every descendant of `node` matching `pred`, with its position.
pub fn find_children(node: &Node, pred: impl Fn(&Node) -> bool) -> Vec<(Node, usize)> {
	let mut out = Vec::new();
	node.descendants(&mut |child, pos, _, _| {
		if pred(child) {
			out.push((child.clone(), pos));
		}
		true
	});
	out
}

/// Every descendant of `node` overlapping `from..to` matching `pred`, with
/// its position.
pub fn find_children_in_range(
	node: &Node,
	from: usize,
	to: usize,
	pred: impl Fn(&Node) -> bool,
) -> Vec<(Node, usize)> {
	let mut out = Vec::new();
	node.nodes_between(from, to, &mut |child, pos, _, _| {
		if pred(child) {
			out.push((child.clone(), pos));
		}
		true
	});
	out
}

// ---------------------------------------------------------------------------
// Commands (`core/src/commands`)
// ---------------------------------------------------------------------------

/// Runs `cmd` as a dry run on `cx`'s transaction.
fn check(cx: &mut Cx<'_>, cmd: impl Fn(&mut Cx<'_>) -> bool) -> bool {
	cmd(&mut Cx { tr: &mut *cx.tr, dry: true, layout: cx.layout })
}

/// Runs `f`, rolling the transaction back when it returns false (a chain
/// that fails part way leaves nothing behind).
fn atomic(cx: &mut Cx<'_>, f: impl FnOnce(&mut Cx<'_>) -> bool) -> bool {
	let cp = cx.tr.checkpoint();
	if f(cx) {
		true
	} else {
		cx.tr.rollback(cp);
		false
	}
}

/// Turns the textblocks in the selection into the default block and lifts
/// every block in it out of its wrappers.
pub fn clear_nodes(cx: &mut Cx<'_>) -> bool {
	if cx.dry {
		return true;
	}
	let sel = cx.selection();
	let doc = cx.doc();
	let start = cx.tr.steps().len();
	let mut nodes = Vec::new();
	doc.nodes_between(sel.from(), sel.to(), &mut |node, pos, _, _| {
		if !node.is_text() {
			nodes.push((node.clone(), pos));
		}
		true
	});
	for (node, pos) in nodes {
		let tr = &mut *cx.tr;
		let mapping = tr.mapping().slice_from(start);
		let (from, to) = (mapping.map(pos, 1), mapping.map(pos + node.node_size(), 1));
		let rf = tr.doc().resolve(from);
		let rt = tr.doc().resolve(to);
		let Some(range) = rf.block_range(&rt, None) else {
			continue;
		};
		let target = lift_target(&range);
		if node.is_textblock() {
			let default = rf
				.parent()
				.content_match_at(rf.index(rf.depth()))
				.default_type();
			if let Err(e) = tr.set_node_markup(range.start(), default, None, None) {
				tracing::warn!("clearing a block's type failed: {e}");
			}
		}
		if let Some(target) = target
			&& let Err(e) = tr.lift(&range, target)
		{
			tracing::warn!("lifting a cleared block failed: {e}");
		}
	}
	true
}

/// Turns the selected textblocks into `kind` (a textblock type), clearing
/// wrappers first when they do not allow it. Without
/// `attrs`, the parent's attributes are copied when they suit `kind`.
pub fn set_node(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		if !kind.is_textblock() {
			tracing::warn!("set_node only supports textblock types, not {kind:?}");
			return false;
		}
		let copy = copied_attrs(&cx.doc(), cx.selection());
		let attrs = merge_attrs(kind, copy.as_ref(), attrs.clone());
		let set = base::set_block_type(kind, attrs);
		atomic(cx, |cx| (check(cx, &set) || clear_nodes(cx)) && set(cx))
	}
}

/// Turns the selected textblocks into `kind`, or into `toggle_kind` when
/// they already are `kind` with `attrs`.
pub fn toggle_node(
	kind: NodeType,
	toggle_kind: NodeType,
	attrs: Option<Attrs>,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let copy = copied_attrs(&doc, sel);
		if is_node_active(&doc, sel, kind, attrs.as_ref()) {
			set_node(toggle_kind, copy.filter(|a| fits(toggle_kind, a)))(cx)
		} else {
			set_node(kind, merge_attrs(kind, copy.as_ref(), attrs.clone()))(cx)
		}
	}
}

/// Lifts the selection out of `kind` when inside one with `attrs`, else
/// wraps it in one.
pub fn toggle_wrap(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		if is_node_active(&cx.doc(), cx.selection(), kind, attrs.as_ref()) {
			lift(kind, None)(cx)
		} else {
			base::wrap_in(kind, attrs.clone())(cx)
		}
	}
}

/// Lifts the selection out of its wrapper when a node of `kind` with
/// `attrs` is active.
pub fn lift(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| is_node_active(&cx.doc(), cx.selection(), kind, attrs.as_ref()) && base::lift(cx)
}

/// Whether a mark of `kind` can be set on the selection: the caret's parent
/// allows it and no current mark excludes it, or some selected inline node
/// could take it.
fn can_set_mark(doc: &Node, sel: Selection, stored: Option<&MarkSet>, kind: MarkType) -> bool {
	let compatible =
		|marks: &MarkSet| marks.has(kind) || !marks.iter().any(|m| m.kind.excludes(kind));
	if let Some(caret) = sel.cursor() {
		let rp = doc.resolve(caret);
		let current = stored.cloned().unwrap_or_else(|| rp.marks());
		return rp.parent().kind().allows_mark_type(kind) && compatible(&current);
	}
	let mut found =
		sel.rfrom(doc).depth() == 0 && doc.inline_content() && doc.kind().allows_mark_type(kind);
	doc.nodes_between(sel.from(), sel.to(), &mut |node, _, parent, _| {
		if found {
			return false;
		}
		if node.is_inline() {
			found = parent.is_none_or(|p| p.kind().allows_mark_type(kind)) && compatible(node.marks());
		}
		!found
	});
	found
}

/// Adds `mark` to the selection, or to the stored marks at a caret.
///
/// A mark without attributes keeps the attributes
/// of the mark of its type already there. Checked before changing
/// anything (Tiptap checks after, on the same state).
pub fn set_mark(mark: Mark) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let stored = cx.tr.stored_marks().cloned();
		if !can_set_mark(&doc, sel, stored.as_ref(), mark.kind) {
			return false;
		}
		if cx.dry {
			return true;
		}
		if sel.empty() {
			let old = get_mark_attributes(&doc, sel, stored.as_ref(), mark.kind);
			cx.tr.add_stored_mark(&merge_mark(old.as_ref(), &mark));
			return true;
		}
		let (from, to) = (sel.from(), sel.to());
		let mut adds = Vec::new();
		doc.nodes_between(from, to, &mut |node, pos, _, _| {
			let old = node.marks().get(mark.kind).map(|m| &m.attrs);
			adds.push((pos.max(from), (pos + node.node_size()).min(to), merge_mark(old, &mark)));
			true
		});
		cx.apply(|tr| {
			for (a, b, m) in adds {
				tr.add_mark(a, b, m)?;
			}
			Ok(())
		})
	}
}

/// Removes marks of `kind` from the selection and the stored marks; at a
/// caret with `extend_empty_mark_range`, from the whole mark around it.
pub fn unset_mark(kind: MarkType, extend_empty_mark_range: bool) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		if cx.dry {
			return true;
		}
		let sel = cx.selection();
		let (mut from, mut to) = (sel.from(), sel.to());
		if sel.empty() && extend_empty_mark_range {
			let rp = sel.rfrom(cx.tr.doc());
			let attrs = rp.marks().get(kind).map(|m| m.attrs.clone());
			if let Some((a, b)) = get_mark_range(&rp, kind, attrs.as_ref()) {
				(from, to) = (a, b);
			}
		}
		let ok = cx.apply(|tr| {
			tr.remove_mark(from, to, MarkRemoval::Type(kind))?;
			Ok(())
		});
		if ok {
			cx.tr.remove_stored_mark_type(kind);
		}
		ok
	}
}

/// Removes `mark`'s type when such a mark (with its attributes, see
/// [`mark_attrs_include`]) is active, else sets `mark`.
pub fn toggle_mark(mark: Mark, extend_empty_mark_range: bool) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let active =
			is_mark_active(&doc, cx.selection(), cx.tr.stored_marks(), mark.kind, Some(&mark.attrs));
		if active {
			unset_mark(mark.kind, extend_empty_mark_range)(cx)
		} else {
			set_mark(mark.clone())(cx)
		}
	}
}

/// Grows the selection over the mark of `kind` (with `attrs`, see
/// [`get_mark_range`]) at its start, when that mark covers it.
pub fn extend_mark_range(kind: MarkType, attrs: Option<MarkAttrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		if !cx.dry {
			let sel = cx.selection();
			let range = get_mark_range(&sel.rfrom(cx.tr.doc()), kind, attrs.as_ref());
			if let Some((from, to)) = range
				&& from <= sel.from()
				&& to >= sel.to()
			{
				cx.tr.set_selection(Selection::text(from, to));
			}
		}
		true
	}
}

/// Removes every mark from the selection (every
/// mark here is clearable).
pub fn unset_all_marks(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	if sel.empty() {
		return true;
	}
	cx.apply(|tr| {
		for kind in MarkType::ALL {
			tr.remove_mark(sel.from(), sel.to(), MarkRemoval::Type(kind))?;
		}
		Ok(())
	})
}

/// Deletes the selected range and leaves a caret near its start. Its
/// widening over inline nodes with text content never applies here: no
/// inline node has content.
pub fn delete_selection(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	if sel.empty() {
		return false;
	}
	cx.apply(|tr| {
		tr.delete_range(sel.from(), sel.to())?;
		let after = tr.selection();
		if !after.empty() {
			let near = Selection::near(&tr.doc().resolve(after.from()), 1);
			tr.set_selection(near);
		}
		tr.scroll_into_view();
		Ok(())
	})
}

/// Deletes the innermost ancestor of `rp` of type `kind`.
fn delete_ancestor(cx: &mut Cx<'_>, rp: &ResolvedPos, kind: NodeType) -> bool {
	let Some(depth) = (1..=rp.depth()).rev().find(|&d| rp.node(d).kind() == kind) else {
		return false;
	};
	let (from, to) = (rp.before(depth), rp.after(depth));
	cx.apply(|tr| {
		tr.delete(from, to)?;
		tr.scroll_into_view();
		Ok(())
	})
}

/// Deletes the empty node the anchor is in.
pub fn delete_current_node(cx: &mut Cx<'_>) -> bool {
	let rp = cx.selection().ranchor(cx.tr.doc());
	let current = rp.parent();
	if current.content().size() > 0 {
		return false;
	}
	let kind = current.kind();
	// Cells line up in columns: one gone would shift the rest of its row
	// under other headers (`blocks::delete_empty_row` deletes whole rows).
	if matches!(kind, NodeType::TableCell | NodeType::TableHeader) {
		return false;
	}
	delete_ancestor(cx, &rp, kind)
}

/// Deletes the innermost node of `kind` around the anchor.
pub fn delete_node(kind: NodeType) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let rp = cx.selection().ranchor(cx.tr.doc());
		delete_ancestor(cx, &rp, kind)
	}
}

/// Deletes `from..to`.
pub fn delete_range(from: usize, to: usize) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		cx.apply(|tr| {
			tr.delete(from, to)?;
			Ok(())
		})
	}
}

/// Undoes the input rule the state's last transaction applied.
///
/// Inverts the rule's steps, last first, then puts the
/// typed text back over its range (with the marks there) or deletes the
/// range when no text was typed.
pub fn undo_input_rule(cx: &mut Cx<'_>) -> bool {
	let Some(undo) = cx.tr.rule_undo().cloned() else {
		return false;
	};
	cx.apply(|tr| {
		let rule = &undo.transform;
		for (step, before) in rule.steps().iter().zip(rule.docs()).rev() {
			tr.step(step.invert(before))?;
		}
		if undo.text.is_empty() {
			tr.delete(undo.from, undo.to)?;
		} else {
			let marks = tr.doc().resolve(undo.from).marks();
			let text = Node::text_node(undo.text.as_str(), marks);
			tr.replace_with(undo.from, undo.to, Fragment::from_node(text))?;
		}
		Ok(())
	})
}

/// Inserts `content` at a position or over a range.
///
/// Plain unmarked text goes in as typed text (taking
/// the marks there); block content replaces an empty textblock it is
/// inserted into, and goes before a non-empty textblock it is inserted at
/// the start of. An open [`Content::Slice`] is fitted into the range
/// instead. Invalid content does not
/// apply.
pub fn insert_content_at(
	at: InsertAt,
	content: Content,
	options: InsertOptions,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let nodes = content.nodes();
		if let Some(e) = nodes.iter().find_map(|n| n.check().err()) {
			tracing::warn!("not inserting invalid content: {e}");
			return false;
		}
		let (mut from, mut to) = match at {
			InsertAt::Pos(p) => (p, p),
			InsertAt::Range(a, b) => (a, b),
		};
		cx.apply(|tr| {
			let text = match &content {
				Content::Slice(s) if s.open_start > 0 || s.open_end > 0 => {
					tr.replace_range(from, to, s)?;
					s.content
						.text_between(0, s.content.size(), Some("\n"), None)
				},
				_ => {
					let only_text = nodes.iter().all(|n| n.is_text() && n.marks().is_empty());
					let only_blocks = nodes.iter().all(Node::is_block);
					if from == to && only_blocks {
						let rp = tr.doc().resolve(from);
						let parent = rp.parent();
						if parent.is_textblock() && !parent.kind().is_code() && parent.child_count() == 0
						{
							from -= 1;
							to += 1;
						}
					}
					if only_text {
						let text: String = nodes.iter().filter_map(Node::text).collect();
						tr.insert_text(&text, Some((from, to)));
						text
					} else {
						let frag = Fragment::from_vec(nodes.clone());
						let rp = tr.doc().resolve(from);
						let parent = rp.parent();
						if rp.parent_offset() == 0
							&& parent.is_textblock()
							&& parent.content().size() > 0
							&& only_blocks
						{
							from = from.saturating_sub(1);
						}
						let text = frag.text_between(0, frag.size(), Some("\n"), None);
						tr.replace_with(from, to, frag)?;
						text
					}
				},
			};
			if options.update_selection {
				let last = tr.steps().len().saturating_sub(1);
				selection_to_insertion_end(tr, last, -1);
			}
			if options.apply_input_rules {
				tr.meta.apply_input_rules = Some((from, text));
			}
			Ok(())
		})
	}
}

/// Inserts `content` over the selection.
pub fn insert_content(content: Content, options: InsertOptions) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		insert_content_at(InsertAt::Range(sel.from(), sel.to()), content.clone(), options)(cx)
	}
}

/// Replaces the document's content with `content` (a document node gives
/// its children).
pub fn set_content(content: Content) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let nodes = match &content {
			Content::Node(n) if n.kind() == NodeType::Doc => n.content().clone(),
			other => Fragment::from_vec(other.nodes()),
		};
		cx.apply(|tr| {
			let size = tr.doc().content().size();
			tr.replace_with(0, size, nodes)?;
			Ok(())
		})
	}
}

/// Replaces the document's content with one empty paragraph.
pub fn clear_content(cx: &mut Cx<'_>) -> bool {
	let Some(doc) = NodeType::Doc.create_and_fill(None, Fragment::empty(), MarkSet::none()) else {
		return false;
	};
	set_content(Content::Node(doc))(cx)
}

/// Inserts the default textblock of the parent at a position: fails
/// where no textblock can go (inside a textblock).
pub fn insert_default_block(options: InsertDefaultBlockOptions) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let rp = match options.pos {
			Some(pos) => doc.resolve(pos),
			None => cx.selection().rfrom(&doc),
		};
		let Some(kind) = default_block_at(rp.parent().content_match_at(rp.index(rp.depth()))) else {
			return false;
		};
		let attrs = options.attrs.clone().filter(|a| fits(kind, a));
		let content = options
			.content
			.as_ref()
			.map_or_else(Fragment::empty, |c| Fragment::from_vec(c.nodes()));
		let Some(node) = kind.create_and_fill(attrs, content, MarkSet::none()) else {
			return false;
		};
		let pos = rp.pos();
		let update = options.update_selection;
		cx.apply(|tr| {
			tr.insert(pos, Fragment::from_node(node))?;
			if update {
				let last = tr.steps().len().saturating_sub(1);
				selection_to_insertion_end(tr, last, -1);
			}
			Ok(())
		})
	}
}

/// Selects `from..to` as text, clamped to the document's first and last
/// selectable positions.
pub fn set_text_selection(from: usize, to: usize) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		if !cx.dry {
			let doc = cx.tr.doc();
			let min = Selection::at_start(doc).from();
			let max = Selection::at_end(doc).to();
			let clamp = |p: usize| p.max(min).min(max);
			cx.tr.set_selection(Selection::text(clamp(from), clamp(to)));
		}
		true
	}
}

/// Selects the node after `pos` (clamped to the document). Fails when no node
/// follows (`ProseMirror` throws).
pub fn set_node_selection(pos: usize) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let from = pos.min(doc.content().size());
		if doc.resolve(from).node_after().is_none() {
			return false;
		}
		if !cx.dry {
			cx.tr.set_selection(Selection::node(&doc, from));
		}
		true
	}
}

/// Changes the attributes of the nodes of `kind` in the selection to
/// `f(old)` for node types.
///
/// At a caret, the innermost one around it; over a range, the
/// ones starting in it and the innermost one it starts in. Uses attribute
/// steps.
pub fn update_attributes(
	kind: NodeType,
	f: impl Fn(&Attrs) -> Attrs,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let (from, to) = (sel.from(), sel.to());
		let mut targets = Vec::new();
		let mut last: Option<(usize, Attrs)> = None;
		doc.nodes_between(from, to, &mut |node, pos, _, _| {
			if node.kind() != kind {
				return true;
			}
			if sel.empty() || pos < from {
				last = Some((pos, node.attrs().clone()));
			} else if pos <= to {
				targets.push((pos, f(node.attrs())));
			}
			true
		});
		if let Some((pos, attrs)) = last {
			targets.push((pos, f(&attrs)));
		}
		if targets.is_empty() {
			return false;
		}
		cx.apply(|tr| {
			for (pos, attrs) in targets {
				tr.set_node_attrs(pos, attrs)?;
			}
			Ok(())
		})
	}
}

/// Changes the attributes of the marks of `kind` to `f(old)` for mark types.
///
/// Only nodes starting in the selection change: a caret, or text starting
/// before the selection, is not updated.
pub fn update_mark_attributes(
	kind: MarkType,
	f: impl Fn(&MarkAttrs) -> MarkAttrs,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		if sel.empty() {
			return false;
		}
		let doc = cx.doc();
		let (from, to) = (sel.from(), sel.to());
		let mut adds = Vec::new();
		doc.nodes_between(from, to, &mut |node, pos, _, _| {
			if pos >= from
				&& pos <= to
				&& let Some(m) = node.marks().get(kind)
			{
				let mark = Mark { kind, attrs: f(&m.attrs) };
				adds.push((pos, (pos + node.node_size()).min(to), mark));
			}
			true
		});
		if adds.is_empty() {
			return false;
		}
		cx.apply(|tr| {
			for (a, b, m) in adds {
				tr.add_mark(a, b, m)?;
			}
			Ok(())
		})
	}
}

/// Resets the attributes of the nodes of `kind` in the selection to the
/// type's defaults (with every attribute).
pub fn reset_attributes(kind: NodeType) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		let targets: Vec<usize> =
			find_children_in_range(cx.tr.doc(), sel.from(), sel.to(), |n| n.kind() == kind)
				.into_iter()
				.map(|(_, pos)| pos)
				.collect();
		if targets.is_empty() {
			return false;
		}
		cx.apply(|tr| {
			for pos in targets {
				tr.set_node_attrs(pos, Attrs::default_for(kind))?;
			}
			Ok(())
		})
	}
}

/// The marks a split keeps: the
/// stored marks, or the marks at the start unless the end is at its
/// parent's start, less those not kept on split.
fn split_marks(stored: Option<&MarkSet>, rf: &ResolvedPos, rt: &ResolvedPos) -> Option<MarkSet> {
	let marks = match stored {
		Some(m) => m.clone(),
		None if rt.parent_offset() > 0 => rf.marks(),
		None => return None,
	};
	Some(MarkSet::from_marks(
		marks
			.iter()
			.filter(|m| m.kind.spec().keep_on_split)
			.cloned(),
	))
}

/// Splits the textblock at the selection, deleting the selection first.
///
/// At a block's end the new block is the default
/// block with the attributes kept on split; at its start the block before
/// becomes the default block; a selected block splits its parent. With
/// `keep_marks`, typed text keeps the marks kept on split. Unlike Tiptap
/// it leaves the transaction untouched when it cannot split.
pub fn split_block(keep_marks: bool) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let rf = sel.rfrom(&doc);
		let rt = sel.rto(&doc);
		let kept = if keep_marks {
			split_marks(cx.tr.stored_marks(), &rf, &rt)
		} else {
			None
		};
		if sel.selected_node(&doc).is_some_and(|n| n.is_block()) {
			if rf.parent_offset() == 0 || !can_split(&doc, rf.pos(), 1, None) {
				return false;
			}
			return cx.apply(|tr| {
				if let Some(marks) = kept {
					tr.ensure_marks(marks);
				}
				tr.split(rf.pos(), 1, None)?;
				tr.scroll_into_view();
				Ok(())
			});
		}
		if !rf.parent().is_block() {
			return false;
		}
		let new_attrs = get_splitted_attributes(rf.parent().attrs());
		let typed = |t: NodeType| -> Vec<Option<TypeAttrs>> {
			vec![Some((t, Some(new_attrs.clone()).filter(|a| fits(t, a))))]
		};
		let at_end = rt.parent_offset() == rt.parent().content().size();
		let deflt = if rf.depth() == 0 {
			None
		} else {
			let d = rf.depth() - 1;
			default_block_at(rf.node(d).content_match_at(rf.index_after(d)))
		};
		let mut types = if at_end { deflt.map(typed) } else { None };
		// Check the split against the document as the deletion leaves it,
		// on a scratch transaction.
		let (split_doc, split_pos) = if sel.is_text() && !sel.empty() {
			let mut scratch = EditorState::with_selection(doc, sel).tr();
			scratch.delete_selection();
			(scratch.doc().clone(), scratch.mapping().map(rf.pos(), 1))
		} else {
			(doc, rf.pos())
		};
		let mut can = can_split(&split_doc, split_pos, 1, types.as_deref());
		if types.is_none()
			&& !can
			&& can_split(&split_doc, split_pos, 1, deflt.map(|t| vec![Some((t, None))]).as_deref())
		{
			can = true;
			types = deflt.map(typed);
		}
		if !can {
			return false;
		}
		cx.apply(|tr| {
			let map_from = tr.steps().len();
			if sel.is_text() {
				tr.delete_selection();
			}
			let pos = tr.mapping().slice_from(map_from).map(rf.pos(), 1);
			tr.split(pos, 1, types.as_deref())?;
			if let Some(d) = deflt
				&& !at_end
				&& rf.parent_offset() == 0
				&& rf.parent().kind() != d
			{
				let first = tr
					.mapping()
					.slice_from(map_from)
					.map(rf.before(rf.depth()), 1);
				let rfirst = tr.doc().resolve(first);
				let index = rfirst.index(rfirst.depth());
				if rf
					.node(rf.depth() - 1)
					.can_replace_with(index, index + 1, d, None)
				{
					tr.set_node_markup(first, Some(d), None, None)?;
				}
			}
			if let Some(marks) = kept {
				tr.ensure_marks(marks);
			}
			tr.scroll_into_view();
			Ok(())
		})
	}
}
