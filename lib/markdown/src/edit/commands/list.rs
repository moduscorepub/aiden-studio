//! List commands and to-do items.
//!
//! Ports `prosemirror-schema-list` (wrapping in a list, splitting, lifting
//! and sinking items), Tiptap's list commands
//! (`core/src/commands/{toggleList,splitListItem,joinItemBackward,
//! joinItemForward,canJoinItemsAt}.ts`) and the list keymap handlers
//! (`extension-list/src/keymap/listHelpers/*` and the branching-list
//! Delete of `extension-list/src/helpers/*`).
//!
//! The item type is always [`NodeType::ListItem`], so `ProseMirror`'s and
//! Tiptap's item-type parameters are gone. A to-do (Tiptap's `taskItem`) is
//! a list item whose [`Attrs::ListItem`] `checked` is set (GFM's `- [ ]`);
//! a task list (Tiptap's `taskList`) is a bullet list whose items all have
//! boxes ([`is_task_list`]). Where Tiptap tells lists apart by node type
//! (`bulletList`, `orderedList`, `taskList`), these commands tell them apart
//! by that flavor.

use super::{Cx, base, core};
use crate::edit::{
	model::{Attrs, Fragment, MarkSet, Node, NodeRange, NodeType, ResolvedPos, Slice},
	state::{Selection, Transaction},
	transform::{
		Mappable, ReplaceAroundStep, Step, StepError, Transform, TypeAttrs, can_join, can_split,
		find_wrapping, join_point, lift_target,
	},
};

/// The list types the keymap handlers treat as an item's wrappers
/// (Tiptap's `wrapperNames` for `listItem`).
const LIST_TYPES: [NodeType; 2] = [NodeType::BulletList, NodeType::OrderedList];

/// Runs `f` as one unit (Tiptap's `chain()…run()`): its changes are kept
/// only when it returns true. When `cx` is dry, `f` runs for real on a copy
/// of the transaction, so each part sees the changes of the parts before it
/// (Tiptap's `can().chain()` checks every part against the unchanged
/// document instead).
fn chain(cx: &mut Cx<'_>, f: impl FnOnce(&mut Cx<'_>) -> bool) -> bool {
	if cx.dry {
		let mut tr = cx.tr.clone();
		return f(&mut Cx { tr: &mut tr, dry: false, layout: cx.layout });
	}
	let cp = cx.tr.checkpoint();
	if f(cx) {
		true
	} else {
		cx.tr.rollback(cp);
		false
	}
}

/// Runs the steps `f` adds as one unit: kept when it returns `Ok(true)`,
/// rolled back otherwise (a step error is logged). When `cx` is dry, `f`
/// runs on a copy of the transaction.
fn transact(cx: &mut Cx<'_>, f: impl FnOnce(&mut Transaction) -> Result<bool, StepError>) -> bool {
	if cx.dry {
		let mut tr = cx.tr.clone();
		return f(&mut tr).unwrap_or(false);
	}
	let cp = cx.tr.checkpoint();
	match f(cx.tr) {
		Ok(true) => true,
		Ok(false) => {
			cx.tr.rollback(cp);
			false
		},
		Err(e) => {
			tracing::warn!("list command step failed: {e}");
			cx.tr.rollback(cp);
			false
		},
	}
}

/// `marks` without the marks that do not survive a block split (the
/// `splittable` filter).
fn splittable(marks: &MarkSet) -> MarkSet {
	MarkSet::from_marks(
		marks
			.iter()
			.filter(|m| m.kind.spec().keep_on_split)
			.cloned(),
	)
}

/// The marks a split or toggle carries over: the stored marks, else the
/// marks at the selection's start unless its end is at the start of its
/// block (`ProseMirror`'s `storedMarks || ($to.parentOffset &&
/// $from.marks())`).
fn carried_marks(tr: &Transaction, rf: &ResolvedPos, rt: &ResolvedPos) -> Option<MarkSet> {
	tr.stored_marks()
		.cloned()
		.or_else(|| (rt.parent_offset() > 0).then(|| rf.marks()))
}

// ---------------------------------------------------------------------------
// prosemirror-schema-list
// ---------------------------------------------------------------------------

/// Wraps the selected blocks in a list of `kind` with `attrs`.
/// At the top of a list item (not the
/// first), nests them in the item before instead.
pub fn wrap_in_list(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let Some(range) = sel.rfrom(&doc).block_range(&sel.rto(&doc), None) else {
			return false;
		};
		if cx.dry {
			return wrap_range_in_list(None, &range, kind, attrs.clone());
		}
		if !wrap_range_in_list(Some(cx.tr), &range, kind, attrs.clone()) {
			return false;
		}
		cx.tr.scroll_into_view();
		true
	}
}

/// Wraps `range` in a list of `kind` with `attrs`: whether it can; with
/// `tr`, also does it (nothing
/// changes when it cannot).
///
/// A range at the top of a list item that is not the list's first is
/// wrapped into a nested list at the end of the item before (taking the
/// rest of its own item along).
pub fn wrap_range_in_list(
	tr: Option<&mut Transaction>,
	range: &NodeRange,
	kind: NodeType,
	attrs: Option<Attrs>,
) -> bool {
	let doc = range.from.doc().clone();
	let mut range = range.clone();
	let mut outer = range.clone();
	// At the top of an existing list item.
	let join_before = range.depth >= 2
		&& range
			.from
			.node(range.depth - 1)
			.kind()
			.compatible_content(kind)
		&& range.start_index() == 0;
	if join_before {
		// Nothing to do at the top of the list.
		if range.from.index(range.depth - 1) == 0 {
			return false;
		}
		let insert = doc.resolve(range.start() - 2);
		outer = NodeRange { from: insert.clone(), to: insert, depth: range.depth };
		if range.end_index() < range.parent().child_count() {
			range = NodeRange {
				from:  range.from.clone(),
				to:    doc.resolve(range.to.end(range.depth)),
				depth: range.depth,
			};
		}
	}
	let Some(wrappers) = find_wrapping(&outer, kind, attrs, Some(&range)) else {
		return false;
	};
	let Some(tr) = tr else {
		return true;
	};
	let cp = tr.checkpoint();
	if let Err(e) = do_wrap_in_list(tr, &range, &wrappers, join_before, kind) {
		tracing::warn!("wrapping in a list failed: {e}");
		tr.rollback(cp);
		return false;
	}
	true
}

/// Wraps `range` in `wrappers` (moving it into the item before when
/// `join_before`), then splits the new list item between the range's
/// blocks where valid, so each block gets an item.
fn do_wrap_in_list(
	tr: &mut Transaction,
	range: &NodeRange,
	wrappers: &[TypeAttrs],
	join_before: bool,
	kind: NodeType,
) -> Result<(), StepError> {
	let mut content = Fragment::empty();
	for (t, a) in wrappers.iter().rev() {
		content = Fragment::from_node(t.create(a.clone(), content, MarkSet::none()));
	}
	let back = if join_before { 2 } else { 0 };
	tr.step(Step::ReplaceAround(ReplaceAroundStep {
		from:      range.start() - back,
		to:        range.end(),
		gap_from:  range.start(),
		gap_to:    range.end(),
		slice:     Slice::new(content, 0, 0),
		insert:    wrappers.len(),
		structure: true,
	}))?;
	let found = wrappers
		.iter()
		.rposition(|w| w.0 == kind)
		.map_or_default(|i| i + 1);
	let split_depth = wrappers.len() - found;
	let mut split_pos = range.start() + wrappers.len() - back;
	let parent = range.parent();
	for i in range.start_index()..range.end_index() {
		if i > range.start_index() && can_split(tr.doc(), split_pos, split_depth, None) {
			tr.split(split_pos, split_depth, None)?;
			split_pos += 2 * split_depth;
		}
		split_pos += parent.child(i).node_size();
	}
	Ok(())
}

/// Splits the list item around the selection (deleting the selection
/// first): Enter in a list item. Tiptap's `splitListItem`
/// (`core/src/commands/splitListItem.ts`), `ProseMirror`'s with Tiptap's
/// changes:
/// - the new item gets the split item's attributes through
///   [`core::get_splitted_attributes`] (a to-do's box starts unchecked), or
///   `item_attrs`; split at the very start of an item, the new (empty) item is
///   the leading one, so it gets those attributes and the trailing one keeps
///   the original's;
/// - the marks at the caret (those that survive a split) stay stored, so typing
///   continues in them.
///
/// In an empty last block of a nested item, the item moves out to the
/// outer list (after the outer item); in an empty item of a top-level list
/// it does not apply (the caller lifts the block out, as
/// `lift_empty_block` does after it).
pub fn split_list_item(item_attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		let sel = cx.selection();
		let rf = sel.rfrom(&doc);
		let rt = sel.rto(&doc);
		if sel.selected_node(&doc).is_some_and(|n| n.is_block())
			|| rf.depth() < 2
			|| !rf.same_parent(&rt)
		{
			return false;
		}
		let d = rf.depth();
		let grand = rf.node(d - 1).clone();
		if grand.kind() != NodeType::ListItem {
			return false;
		}
		if rf.parent().content().size() == 0 && grand.child_count() == rf.index_after(d - 1) {
			return split_empty_nested_item(cx, &rf, &grand, item_attrs.as_ref());
		}

		let next_type = if rt.pos() == rf.end(d) {
			grand.content_match_at(0).default_type()
		} else {
			None
		};
		let new_item_attrs = item_attrs
			.clone()
			.unwrap_or_else(|| core::get_splitted_attributes(grand.attrs()));
		let next_attrs = next_type.map(|t| {
			if rf.parent().kind() == t {
				core::get_splitted_attributes(rf.parent().attrs())
			} else {
				Attrs::default_for(t)
			}
		});
		// Split at the very start of the item, the empty new item leads
		// and the content stays in the trailing one, so that one keeps the
		// original's attributes and the leading one is reset afterwards.
		let at_item_start = rf.parent_offset() == 0 && rf.index(d - 1) == 0;
		let item_start = rf.before(d - 1);
		let trailing = if at_item_start {
			grand.attrs().clone()
		} else {
			new_item_attrs.clone()
		};
		let mut types: Vec<Option<TypeAttrs>> = vec![Some((NodeType::ListItem, Some(trailing)))];
		if let Some(t) = next_type {
			types.push(Some((t, next_attrs)));
		}
		let (from, to) = (rf.pos(), rt.pos());
		let splittable_after_delete = if from == to {
			can_split(&doc, from, 2, None)
		} else {
			let mut scratch = Transform::new(doc);
			scratch.delete(from, to).is_ok() && can_split(scratch.doc(), from, 2, None)
		};
		if !splittable_after_delete {
			return false;
		}
		if cx.dry {
			return true;
		}
		let marks = carried_marks(cx.tr, &rf, &rt);
		transact(cx, |tr| {
			tr.delete(from, to)?;
			tr.split(from, 2, Some(&types))?;
			tr.scroll_into_view();
			if at_item_start {
				tr.set_node_attrs(item_start, new_item_attrs)?;
			}
			if let Some(marks) = marks {
				tr.ensure_marks(splittable(&marks));
			}
			Ok(true)
		})
	}
}

/// [`split_list_item`] in an empty last block of a list item: when the
/// item is the last of a list nested at the end of an outer item, it moves
/// out to become the outer item's next sibling (the blocks after it in the
/// outer item follow it).
fn split_empty_nested_item(
	cx: &mut Cx<'_>,
	rf: &ResolvedPos,
	grand: &Node,
	item_attrs: Option<&Attrs>,
) -> bool {
	let d = rf.depth();
	if d == 2
		|| rf.node(d - 3).kind() != NodeType::ListItem
		|| rf.index(d - 2) + 1 != rf.node(d - 2).child_count()
	{
		return false;
	}
	if cx.dry {
		return true;
	}
	let depth_before = if rf.index(d - 1) > 0 {
		1
	} else if rf.index(d - 2) > 0 {
		2
	} else {
		3
	};
	// Empty versions of the structure from the outer list item down to
	// the cursor's parent.
	let mut wrap = Fragment::empty();
	for dd in (d - 3..=d - depth_before).rev() {
		wrap = Fragment::from_node(rf.node(dd).copy(wrap));
	}
	let depth_after = if rf.index_after(d - 1) < rf.node(d - 2).child_count() {
		1
	} else if rf.index_after(d - 2) < rf.node(d - 3).child_count() {
		2
	} else {
		3
	};
	// A second list item with an empty default start block.
	let next = NodeType::ListItem
		.content_match()
		.default_type()
		.and_then(|t| {
			let attrs = if rf.parent().kind() == t {
				core::get_splitted_attributes(rf.parent().attrs())
			} else {
				Attrs::default_for(t)
			};
			t.create_and_fill(Some(attrs), Fragment::empty(), MarkSet::none())
		});
	let attrs = item_attrs
		.cloned()
		.unwrap_or_else(|| core::get_splitted_attributes(grand.attrs()));
	let item = NodeType::ListItem.create_and_fill(
		Some(attrs),
		next.map_or_else(Fragment::empty, Fragment::from_node),
		MarkSet::none(),
	);
	if let Some(item) = item {
		wrap = wrap.append(&Fragment::from_node(item));
	}
	let start = rf.before(d - (depth_before - 1));
	let end = rf.after(d - depth_after);
	transact(cx, |tr| {
		tr.replace(start, end, &Slice::new(wrap, 4 - depth_before, 0))?;
		let doc = tr.doc().clone();
		let mut caret = None;
		doc.nodes_between(start, doc.content().size(), &mut |node, pos, _, _| {
			if caret.is_some() {
				return false;
			}
			if node.is_textblock() && node.content().size() == 0 {
				caret = Some(pos + 1);
			}
			true
		});
		if let Some(pos) = caret {
			tr.set_selection(Selection::near(&doc.resolve(pos), 1));
		}
		tr.scroll_into_view();
		Ok(true)
	})
}

/// The range of list items around the selection: the block range in the
/// deepest list holding both ends.
fn item_range(doc: &Node, sel: Selection) -> Option<NodeRange> {
	sel.rfrom(doc).block_range(
		&sel.rto(doc),
		Some(&|n: &Node| {
			n.first_child()
				.is_some_and(|c| c.kind() == NodeType::ListItem)
		}),
	)
}

/// Lifts the list items around the selection out of their list: into the
/// outer list when nested, else out of the list altogether (Shift-Tab).
///
/// When dry, it reports whether the lift succeeds (`ProseMirror` answers
/// true whenever there are items to lift).
pub fn lift_list_item(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let Some(range) = item_range(&doc, cx.selection()) else {
		return false;
	};
	let nested = range.depth > 0 && range.from.node(range.depth - 1).kind() == NodeType::ListItem;
	transact(cx, |tr| {
		if nested {
			lift_to_outer_list(tr, range)
		} else {
			lift_out_of_list(tr, &range)
		}
	})
}

/// Lifts the items of `range` (in a list nested in an item) into the outer
/// list; the items after them in their list become a nested list of the
/// last lifted item.
fn lift_to_outer_list(tr: &mut Transaction, range: NodeRange) -> Result<bool, StepError> {
	let start_steps = tr.steps().len();
	let end = range.end();
	let end_of_list = range.to.end(range.depth);
	let mut range = range;
	if end < end_of_list {
		// Siblings after the lifted items become children of the last.
		let item = NodeType::ListItem.create(
			None,
			Fragment::from_node(range.parent().copy(Fragment::empty())),
			MarkSet::none(),
		);
		tr.step(Step::ReplaceAround(ReplaceAroundStep {
			from:      end - 1,
			to:        end_of_list,
			gap_from:  end,
			gap_to:    end_of_list,
			slice:     Slice::new(Fragment::from_node(item), 1, 0),
			insert:    1,
			structure: true,
		}))?;
		range = NodeRange {
			from:  tr.doc().resolve(range.from.pos()),
			to:    tr.doc().resolve(end_of_list),
			depth: range.depth,
		};
	}
	let Some(target) = lift_target(&range) else {
		return Ok(false);
	};
	tr.lift(&range, target)?;
	let mapped = tr.mapping().slice_from(start_steps).map(end, -1);
	let after = tr.doc().resolve(mapped - 1);
	if can_join(tr.doc(), after.pos())
		&& after.node_before().map(|n| n.kind()) == after.node_after().map(|n| n.kind())
	{
		tr.join(after.pos(), 1)?;
	}
	tr.scroll_into_view();
	Ok(true)
}

/// Lifts the items of `range` out of their (top-level) list: merges them
/// into one item, then strips the item and the list around its content,
/// leaving the list's other items in lists before and after.
fn lift_out_of_list(tr: &mut Transaction, range: &NodeRange) -> Result<bool, StepError> {
	let start_steps = tr.steps().len();
	let list = range.parent().clone();
	// Merge the list items into a single big item.
	let mut pos = range.end();
	for i in (range.start_index() + 1..range.end_index()).rev() {
		pos -= list.child(i).node_size();
		tr.delete(pos - 1, pos + 1)?;
	}
	let rs = tr.doc().resolve(range.start());
	let Some(item) = rs.node_after() else {
		return Ok(false);
	};
	if tr.mapping().slice_from(start_steps).map(range.end(), 1) != range.start() + item.node_size() {
		return Ok(false);
	}
	let at_start = range.start_index() == 0;
	let at_end = range.end_index() == list.child_count();
	let Some(pd) = rs.depth().checked_sub(1) else {
		return Ok(false);
	};
	let parent = rs.node(pd);
	let index_before = rs.index(pd);
	let rest = if at_end {
		Fragment::empty()
	} else {
		Fragment::from_node(list.clone())
	};
	let replacement = item.content().append(&rest);
	if !parent.can_replace(
		index_before + usize::from(!at_start),
		index_before + 1,
		&replacement,
		0,
		replacement.child_count(),
	) {
		return Ok(false);
	}
	let start = rs.pos();
	let end = start + item.node_size();
	// Strip off the surrounding list. Where the range is not at the list's
	// end, the list is closed; where it is, it is overwritten to its end.
	let closed = || Fragment::from_node(list.copy(Fragment::empty()));
	let before = if at_start {
		Fragment::empty()
	} else {
		closed()
	};
	let after = if at_end { Fragment::empty() } else { closed() };
	tr.step(Step::ReplaceAround(ReplaceAroundStep {
		from:      start - usize::from(at_start),
		to:        end + usize::from(at_end),
		gap_from:  start + 1,
		gap_to:    end - 1,
		slice:     Slice::new(before.append(&after), usize::from(!at_start), usize::from(!at_end)),
		insert:    usize::from(!at_start),
		structure: false,
	}))?;
	tr.scroll_into_view();
	Ok(true)
}

/// Sinks the list items around the selection into a list nested in the
/// item before them (Tab). Not for a list's
/// first item.
pub fn sink_list_item(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let Some(range) = item_range(&doc, cx.selection()) else {
		return false;
	};
	let start_index = range.start_index();
	if start_index == 0 {
		return false;
	}
	let parent = range.parent();
	let node_before = parent.child(start_index - 1);
	if node_before.kind() != NodeType::ListItem {
		return false;
	}
	if cx.dry {
		return true;
	}
	let nested_before = node_before
		.last_child()
		.is_some_and(|c| c.kind() == parent.kind());
	let inner = if nested_before {
		Fragment::from_node(NodeType::ListItem.create(None, Fragment::empty(), MarkSet::none()))
	} else {
		Fragment::empty()
	};
	let list = parent.kind().create(None, inner, MarkSet::none());
	let item = NodeType::ListItem.create(None, Fragment::from_node(list), MarkSet::none());
	let open = if nested_before { 3 } else { 1 };
	let slice = Slice::new(Fragment::from_node(item), open, 0);
	let (before, after) = (range.start(), range.end());
	transact(cx, |tr| {
		tr.step(Step::ReplaceAround(ReplaceAroundStep {
			from: before - open,
			to: after,
			gap_from: before,
			gap_to: after,
			slice,
			insert: 1,
			structure: true,
		}))?;
		tr.scroll_into_view();
		Ok(true)
	})
}

// ---------------------------------------------------------------------------
// Toggling lists, task lists
// ---------------------------------------------------------------------------

/// A list's flavor: the kind of list the toggles tell apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flavor {
	/// A bullet list (not all of whose items are to-dos).
	Bullet,
	/// A numbered list.
	Ordered,
	/// A bullet list of to-dos.
	Task,
}

impl Flavor {
	/// The flavor of `list`, if it is a list.
	fn of(list: &Node) -> Option<Self> {
		match list.kind() {
			NodeType::BulletList if is_task_list(list) => Some(Self::Task),
			NodeType::BulletList => Some(Self::Bullet),
			NodeType::OrderedList => Some(Self::Ordered),
			_ => None,
		}
	}

	/// The node type of a list of this flavor.
	const fn list_type(self) -> NodeType {
		match self {
			Self::Bullet | Self::Task => NodeType::BulletList,
			Self::Ordered => NodeType::OrderedList,
		}
	}
}

/// Whether `list` is a task list: a bullet list whose items all have a
/// box.
pub fn is_task_list(list: &Node) -> bool {
	list.kind() == NodeType::BulletList
		&& list.child_count() > 0
		&& list
			.content()
			.iter()
			.all(|item| item.attrs().checked().is_some())
}

/// The attributes a list of `kind` gets when converted from one with
/// `old`: kept for the same kind, else the defaults with the old
/// tightness (how the Markdown is spaced).
fn converted_list_attrs(kind: NodeType, old: &Attrs) -> Attrs {
	let tight = old.tight().unwrap_or(true);
	match (kind, old) {
		(NodeType::BulletList, Attrs::BulletList { .. })
		| (NodeType::OrderedList, Attrs::OrderedList { .. }) => old.clone(),
		(NodeType::BulletList, _) => Attrs::BulletList { bullet: b'-', tight },
		(NodeType::OrderedList, _) => Attrs::OrderedList { start: 1, delim: b'.', tight },
		_ => Attrs::default_for(kind),
	}
}

/// The list the toggle acts on: the nearest list around the
/// selection when the selected blocks are its items (or their blocks), or
/// the document's only node when it is a list and everything is selected.
struct CurrentList {
	/// The list's position.
	pos:       usize,
	/// The list.
	node:      Node,
	/// Found through a whole-document selection.
	whole_doc: bool,
}

/// The list the selection is in for the toggles, if any (`isInsideExistingList`
/// / `allSelectionList`).
fn current_list(doc: &Node, sel: Selection, range: &NodeRange) -> Option<CurrentList> {
	let parent = core::find_parent_node(doc, sel, |n| core::is_list(n.kind()));
	if let Some(p) = &parent
		&& range.depth >= 1
		&& range.depth <= p.depth + 1
	{
		return Some(CurrentList { pos: p.pos, node: p.node.clone(), whole_doc: false });
	}
	let all = sel.from() == 0 && sel.to() == doc.content().size();
	(all && doc.child_count() == 1 && core::is_list(doc.child(0).kind())).then(|| CurrentList {
		pos:       0,
		node:      doc.child(0).clone(),
		whole_doc: true,
	})
}

/// Converts the list at `pos` to `target`'s type, with `attrs` (`None`:
/// [`converted_list_attrs`]); with `deep`, also gives (task) or takes
/// (other flavors) every item's box and converts the lists nested in the
/// items the same way (Tiptap's cross-item-type `convertListItems`, with
/// nesting kept). Attribute and markup steps only, so positions stay.
fn convert_list(
	tr: &mut Transaction,
	pos: usize,
	list: &Node,
	target: Flavor,
	attrs: Option<Attrs>,
	deep: bool,
) -> Result<(), StepError> {
	let kind = target.list_type();
	let attrs = attrs.unwrap_or_else(|| converted_list_attrs(kind, list.attrs()));
	if list.kind() != kind || *list.attrs() != attrs {
		tr.set_node_markup(pos, Some(kind), Some(attrs), None)?;
	}
	if !deep {
		return Ok(());
	}
	let mut item_pos = pos + 1;
	for item in list.content().iter() {
		let checked = (target == Flavor::Task).then(|| item.attrs().checked().unwrap_or(false));
		if item.kind() == NodeType::ListItem && item.attrs().checked() != checked {
			tr.set_node_attrs(item_pos, Attrs::ListItem { checked })?;
		}
		let mut child_pos = item_pos + 1;
		for child in item.content().iter() {
			if core::is_list(child.kind()) {
				convert_list(tr, child_pos, child, target, None, true)?;
			}
			child_pos += child.node_size();
		}
		item_pos += item.node_size();
	}
	Ok(())
}

/// Gives every item of the nearest bullet list around the selection a box
/// (unchecked) unless it has one: makes a freshly wrapped list a task list.
fn box_items(tr: &mut Transaction) -> Result<(), StepError> {
	let doc = tr.doc().clone();
	let Some(list) =
		core::find_parent_node(&doc, tr.selection(), |n| n.kind() == NodeType::BulletList)
	else {
		return Ok(());
	};
	let mut item_pos = list.pos + 1;
	for item in list.node.content().iter() {
		if item.attrs().checked().is_none() {
			tr.set_node_attrs(item_pos, Attrs::ListItem { checked: Some(false) })?;
		}
		item_pos += item.node_size();
	}
	Ok(())
}

/// Whether two adjacent lists may join after a toggle: the same flavor
/// (Tiptap's `areListTypesCompatible` with node types standing in for
/// flavors).
fn compatible(a: &Node, b: &Node) -> bool {
	Flavor::of(a) == Flavor::of(b)
}

/// Joins the nearest list of `target`'s type around the selection with a
/// compatible list right before it.
fn join_list_backwards(tr: &mut Transaction, target: Flavor) -> Result<(), StepError> {
	let doc = tr.doc().clone();
	let kind = target.list_type();
	let Some(list) = core::find_parent_node(&doc, tr.selection(), |n| n.kind() == kind) else {
		return Ok(());
	};
	let rp = doc.resolve(list.pos.saturating_sub(1));
	if list.depth > rp.depth() + 1 {
		return Ok(());
	}
	let before = rp.before(list.depth);
	let Some(node_before) = doc.node_at(before) else {
		return Ok(());
	};
	if node_before.kind() == list.node.kind()
		&& can_join(&doc, list.pos)
		&& compatible(&list.node, &node_before)
	{
		tr.join(list.pos, 1)?;
	}
	Ok(())
}

/// Joins the nearest list of `target`'s type around the selection with a
/// compatible list right after it.
fn join_list_forwards(tr: &mut Transaction, target: Flavor) -> Result<(), StepError> {
	let doc = tr.doc().clone();
	let kind = target.list_type();
	let Some(list) = core::find_parent_node(&doc, tr.selection(), |n| n.kind() == kind) else {
		return Ok(());
	};
	let after = doc.resolve(list.start).after(list.depth);
	let Some(node_after) = doc.node_at(after) else {
		return Ok(());
	};
	if node_after.kind() == list.node.kind()
		&& can_join(&doc, after)
		&& compatible(&list.node, &node_after)
	{
		tr.join(after, 1)?;
	}
	Ok(())
}

/// The toggle for a list flavor (see [`toggle_list`]).
fn toggle(cx: &mut Cx<'_>, target: Flavor, keep_marks: bool, attrs: Option<&Attrs>) -> bool {
	let doc = cx.doc();
	let sel = cx.selection();
	let rf = sel.rfrom(&doc);
	let rt = sel.rto(&doc);
	let Some(range) = rf.block_range(&rt, None) else {
		return false;
	};
	let marks = carried_marks(cx.tr, &rf, &rt);
	if let Some(current) = current_list(&doc, sel, &range) {
		let flavor = Flavor::of(&current.node);
		if flavor == Some(target) {
			// Remove the list.
			if current.whole_doc {
				let size = current.node.node_size();
				return chain(cx, |cx| {
					let doc = cx.doc();
					cx.tr
						.set_selection(Selection::between(&doc, 1, size - 1, None));
					lift_list_item(cx)
				});
			}
			return lift_list_item(cx);
		}
		// Change the list's type; to or from to-dos, its items' boxes too.
		let deep = target == Flavor::Task || flavor == Some(Flavor::Task);
		return transact(cx, |tr| {
			convert_list(tr, current.pos, &current.node, target, attrs.cloned(), deep)?;
			join_list_backwards(tr, target)?;
			join_list_forwards(tr, target)?;
			Ok(true)
		});
	}
	chain(cx, |cx| {
		let kind = target.list_type();
		let wrap = wrap_in_list(kind, attrs.cloned());
		// Turn the blocks into paragraphs first when they cannot be
		// wrapped as they are.
		let can_wrap = wrap(&mut Cx { tr: &mut *cx.tr, dry: true, layout: cx.layout });
		if !can_wrap && !core::clear_nodes(cx) {
			return false;
		}
		if !wrap(cx) {
			return false;
		}
		transact(cx, |tr| {
			if target == Flavor::Task {
				box_items(tr)?;
			}
			join_list_backwards(tr, target)?;
			join_list_forwards(tr, target)?;
			if keep_marks && let Some(marks) = &marks {
				tr.ensure_marks(splittable(marks));
			}
			Ok(true)
		})
	})
}

/// Toggles a list of type `list` (a bullet or numbered list) with `attrs`
/// around the selection:
/// - in a list of that flavor (or with the whole document, a list, selected):
///   lifts the items out of it;
/// - in another list: changes its type (bullet ↔ numbered keeps the items; from
///   a task list, the boxes go, in nested lists too);
/// - elsewhere: turns the blocks into paragraphs if they cannot be wrapped as
///   they are, and wraps them in a new list.
///
/// The changed or new list then joins compatible lists right before and
/// after it. With `keep_marks`, the marks at the caret stay stored
/// (Tiptap stores them before wrapping, where the wrap's steps clear
/// them again; here they are stored after). A `list` that is not a list
/// type never applies.
pub fn toggle_list(
	list: NodeType,
	keep_marks: bool,
	attrs: Option<Attrs>,
) -> impl Fn(&mut Cx<'_>) -> bool {
	let flavor = match list {
		NodeType::BulletList => Some(Flavor::Bullet),
		NodeType::OrderedList => Some(Flavor::Ordered),
		_ => None,
	};
	move |cx| flavor.is_some_and(|f| toggle(cx, f, keep_marks, attrs.as_ref()))
}

/// Toggles a bullet list (defaults: no
/// `keepMarks`).
pub fn toggle_bullet_list(cx: &mut Cx<'_>) -> bool {
	toggle(cx, Flavor::Bullet, false, None)
}

/// Toggles a numbered list.
pub fn toggle_ordered_list(cx: &mut Cx<'_>) -> bool {
	toggle(cx, Flavor::Ordered, false, None)
}

/// Toggles a to-do list.
///
/// In a task list, lifts the items out of it; in another list, makes it a
/// bullet list and gives
/// its items (and those of the lists nested in them) boxes; elsewhere,
/// wraps the blocks in a bullet list of unchecked to-dos.
pub fn toggle_task_list(cx: &mut Cx<'_>) -> bool {
	toggle(cx, Flavor::Task, false, None)
}

/// Makes the selection a to-do list.
///
/// Gives the items of the list it is in boxes (as [`toggle_task_list`]
/// does), or wraps its blocks in a bullet list of unchecked to-dos. Does
/// not apply in a task list already.
pub fn set_task_list(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let sel = cx.selection();
	let Some(range) = sel.rfrom(&doc).block_range(&sel.rto(&doc), None) else {
		return false;
	};
	if let Some(current) = current_list(&doc, sel, &range)
		&& Flavor::of(&current.node) == Some(Flavor::Task)
	{
		return false;
	}
	toggle(cx, Flavor::Task, false, None)
}

/// Takes the boxes from the items of the list around the selection and of
/// the lists nested in them, leaving a plain list. Does not apply when none
/// has a box.
pub fn unset_task_list(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let sel = cx.selection();
	let Some(range) = sel.rfrom(&doc).block_range(&sel.rto(&doc), None) else {
		return false;
	};
	let Some(current) = current_list(&doc, sel, &range) else {
		return false;
	};
	transact(cx, |tr| unbox(tr, current.pos, &current.node))
}

/// Takes the boxes from the items of the list at `pos` and of the lists
/// nested in them: whether any had one.
fn unbox(tr: &mut Transaction, pos: usize, list: &Node) -> Result<bool, StepError> {
	let mut changed = false;
	let mut item_pos = pos + 1;
	for item in list.content().iter() {
		if item.attrs().checked().is_some() {
			tr.set_node_attrs(item_pos, Attrs::ListItem { checked: None })?;
			changed = true;
		}
		let mut child_pos = item_pos + 1;
		for child in item.content().iter() {
			if core::is_list(child.kind()) {
				changed |= unbox(tr, child_pos, child)?;
			}
			child_pos += child.node_size();
		}
		item_pos += item.node_size();
	}
	Ok(changed)
}

/// Checks or unchecks the to-do at `pos` (the position before the item).
///
/// One attribute step, so the Markdown changes by one byte (`[ ]` ↔
/// `[x]`). Does not apply to anything but a to-do. The selection stays.
pub fn toggle_task(pos: usize) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let doc = cx.doc();
		if pos >= doc.content().size() {
			return false;
		}
		let Some(item) = doc.node_at(pos) else {
			return false;
		};
		if item.kind() != NodeType::ListItem {
			return false;
		}
		let Some(checked) = item.attrs().checked() else {
			return false;
		};
		cx.apply(|tr| {
			tr.set_node_attrs(pos, Attrs::ListItem { checked: Some(!checked) })?;
			Ok(())
		})
	}
}

// ---------------------------------------------------------------------------
// Join item backward / forward
// ---------------------------------------------------------------------------

/// Whether the nodes around `pos` may be joined as items: both exist and
/// neither is isolating.
pub fn can_join_items_at(doc: &Node, pos: usize) -> bool {
	let rp = doc.resolve(pos);
	match (rp.node_before(), rp.node_after()) {
		(Some(before), Some(after)) => {
			!before.kind().spec().isolating && !after.kind().spec().isolating
		},
		_ => false,
	}
}

/// Joins the item (or other wrapper) around the selection's start with the
/// one before it, two levels deep (its first block merges into the
/// previous one's last).
pub fn join_item_backward(cx: &mut Cx<'_>) -> bool {
	join_item(cx, -1)
}

/// Joins the item (or other wrapper) around the selection's start with the
/// one after it, two levels deep.
pub fn join_item_forward(cx: &mut Cx<'_>) -> bool {
	join_item(cx, 1)
}

/// [`join_item_backward`] (`dir` < 0) and [`join_item_forward`].
fn join_item(cx: &mut Cx<'_>, dir: i8) -> bool {
	let doc = cx.doc();
	let Some(point) = join_point(&doc, cx.selection().from(), dir) else {
		return false;
	};
	if !can_join_items_at(&doc, point) {
		return false;
	}
	transact(cx, |tr| {
		tr.join(point, 2)?;
		Ok(true)
	})
}

// ---------------------------------------------------------------------------
// List keymap (`extension-list/src/keymap/listHelpers`)
// ---------------------------------------------------------------------------

/// The nearest list item around the selection's start and its depth, with
/// a position one token before the start for each level climbed (as
/// [`find_list_item_pos`] computes them).
pub fn find_list_item_pos(doc: &Node, sel: Selection) -> Option<(ResolvedPos, usize)> {
	let rf = sel.rfrom(doc);
	let mut depth = rf.depth();
	let mut pos = rf.pos();
	while depth > 0 {
		if rf.node(depth).kind() == NodeType::ListItem {
			return Some((doc.resolve(pos), depth));
		}
		depth -= 1;
		pos -= 1;
	}
	None
}

/// The depth of the next list item.
///
/// That is the deepest list item four tokens after [`find_list_item_pos`]
/// (where a list nested right after the item's first block puts its first
/// item's content); `None` without one.
pub fn get_next_list_depth(doc: &Node, sel: Selection) -> Option<usize> {
	let (rp, _) = find_list_item_pos(doc, sel)?;
	let pos = rp.pos() + 4;
	if pos > doc.content().size() {
		return None;
	}
	let rp = doc.resolve(pos);
	(1..=rp.depth())
		.rev()
		.find(|&d| rp.node(d).kind() == NodeType::ListItem)
}

/// Whether the block the anchor is at the start of directly follows a list.
pub fn has_list_before(doc: &Node, sel: Selection) -> bool {
	let prev = sel.anchor().saturating_sub(2);
	LIST_TYPES.contains(&doc.resolve(prev).parent().kind())
}

/// Whether a list item follows the one the anchor's block is the first
/// block of.
pub fn has_list_item_after(doc: &Node, sel: Selection) -> bool {
	let anchor = sel.ranchor(doc);
	let Some(pos) = (anchor.pos() - anchor.parent_offset()).checked_sub(2) else {
		return false;
	};
	let target = doc.resolve(pos);
	if target.index(target.depth()) + 1 == target.parent().child_count() {
		return false;
	}
	target
		.node_after()
		.is_some_and(|n| n.kind() == NodeType::ListItem)
}

/// Whether a list item precedes the one the anchor is at the start of.
pub fn has_list_item_before(doc: &Node, sel: Selection) -> bool {
	let target = doc.resolve(sel.anchor().saturating_sub(2));
	if target.index(target.depth()) == 0 {
		return false;
	}
	target
		.node_before()
		.is_some_and(|n| n.kind() == NodeType::ListItem)
}

/// Whether `node` holds a list item.
pub fn list_item_has_sub_list(node: &Node) -> bool {
	let mut found = false;
	node.descendants(&mut |child, _, _, _| {
		found |= child.kind() == NodeType::ListItem;
		!found
	});
	found
}

/// Whether the list after the caret's item block is nested deeper than
/// the item.
pub fn next_list_is_deeper(doc: &Node, sel: Selection) -> bool {
	match (get_next_list_depth(doc, sel), find_list_item_pos(doc, sel)) {
		(Some(next), Some((_, depth))) => next > depth,
		_ => false,
	}
}

/// Whether the list item after the caret's item is less deeply nested.
pub fn next_list_is_higher(doc: &Node, sel: Selection) -> bool {
	match (get_next_list_depth(doc, sel), find_list_item_pos(doc, sel)) {
		(Some(next), Some((_, depth))) => next < depth,
		_ => false,
	}
}

/// Moves `from..to` (a whole block) to `target` (a position in the
/// document before the move) and puts the caret one token before it.
fn cut(cx: &mut Cx<'_>, from: usize, to: usize, target: usize) -> bool {
	transact(cx, |tr| {
		let start = tr.steps().len();
		let content = tr.doc().slice(from, to, false).content;
		tr.delete_range(from, to)?;
		let at = tr.mapping().slice_from(start).map(target, 1);
		tr.insert(at, content)?;
		tr.set_selection(Selection::cursor_at(at.saturating_sub(1)));
		Ok(true)
	})
}

/// Backspace in and after lists.
///
/// Undoes an input rule just applied; at the start of a
/// block right after a list, moves the block into the list's last item and
/// joins it to the block before; at the start of an item's first block,
/// lifts the item.
pub fn handle_backspace(cx: &mut Cx<'_>) -> bool {
	if core::undo_input_rule(cx) {
		return true;
	}
	let doc = cx.doc();
	let sel = cx.selection();
	if sel.from() != sel.to() {
		return false;
	}
	let in_item = core::is_node_active(&doc, sel, NodeType::ListItem, None);
	if !in_item && has_list_before(&doc, sel) {
		let anchor = sel.ranchor(&doc);
		let ad = anchor.depth();
		if ad == 0 {
			return false;
		}
		let list_pos = doc.resolve(anchor.before(ad) - 1);
		let mut last = None;
		list_pos.parent().descendants(&mut |node, pos, _, _| {
			if node.kind() == NodeType::ListItem {
				last = Some(pos);
			}
			true
		});
		let Some(last) = last else {
			return false;
		};
		let last_item = doc.resolve(list_pos.start(list_pos.depth()) + last + 1);
		let target = last_item.end(last_item.depth());
		let (from, to) = (anchor.start(ad) - 1, anchor.end(ad) + 1);
		return chain(cx, |cx| cut(cx, from, to, target) && base::join_forward(cx));
	}
	if !in_item || !core::is_at_start_of_node(&doc, sel) {
		return false;
	}
	// Only at the start of the item's first block.
	let rf = sel.rfrom(&doc);
	let Some(item_depth) = rf.depth().checked_sub(1) else {
		return false;
	};
	if rf.node(item_depth).kind() != NodeType::ListItem || rf.index(item_depth) != 0 {
		return false;
	}
	chain(cx, lift_list_item)
}

/// Puts a caret at `pos`, clamped to the document's first and last
/// selectable positions.
fn focus(cx: &mut Cx<'_>, pos: usize) {
	let doc = cx.doc();
	let min = Selection::at_start(&doc).from();
	let max = Selection::at_end(&doc).to();
	cx.tr
		.set_selection(Selection::cursor_at(pos.clamp(min, max)));
}

/// Delete at the end of a list item.
///
/// After the branching-list handler [`hoist_branching_nested_list`]:
/// pulls a deeper nested list's first block up into this one, joins with a
/// shallower next item, or joins the next item into this one.
pub fn handle_delete(cx: &mut Cx<'_>) -> bool {
	if hoist_branching_nested_list(cx) {
		return true;
	}
	let doc = cx.doc();
	let sel = cx.selection();
	if !core::is_node_active(&doc, sel, NodeType::ListItem, None)
		|| !core::is_at_end_of_node(&doc, sel, Some(NodeType::ListItem))
	{
		return false;
	}
	if !sel.empty() && sel.rfrom(&doc).same_parent(&sel.rto(&doc)) {
		return false;
	}
	if next_list_is_deeper(&doc, sel) {
		let pos = sel.from() + 4;
		return chain(cx, |cx| {
			focus(cx, pos);
			core::lift(NodeType::ListItem, None)(cx) && base::join_backward(cx)
		});
	}
	if next_list_is_higher(&doc, sel) {
		return chain(cx, |cx| base::join_forward(cx) && base::join_backward(cx));
	}
	join_item_forward(cx)
}

/// Tab at the start of a block right after a list: moves the block into the
/// list's last item. Inside a list item it does not apply (that is
/// [`sink_list_item`]'s).
pub fn handle_tab(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let sel = cx.selection();
	if !sel.empty() {
		return false;
	}
	let rf = sel.rfrom(&doc);
	// Gap cursors pass the first two checks but are not in a textblock.
	if rf.parent_offset() != 0 || !rf.parent().is_textblock() {
		return false;
	}
	if core::is_node_active(&doc, sel, NodeType::ListItem, None) {
		return false;
	}
	let d = rf.depth();
	let Some(parent_depth) = d.checked_sub(1) else {
		return false;
	};
	let index = rf.index(parent_depth);
	if index == 0 {
		return false;
	}
	let previous = rf.node(parent_depth).child(index - 1);
	if !LIST_TYPES.contains(&previous.kind()) {
		return false;
	}
	let Some(last_item) = previous.last_child() else {
		return false;
	};
	if last_item.kind() != NodeType::ListItem {
		return false;
	}
	let block = rf.parent().clone();
	let count = last_item.child_count();
	if !last_item.can_replace(count, count, &Fragment::from_node(block.clone()), 0, 1) {
		return false;
	}
	let (block_start, block_end) = (rf.before(d), rf.after(d));
	// Back over the closing tokens of the list and its last item.
	let inside = block_start - 2;
	if cx.dry {
		return true;
	}
	transact(cx, |tr| {
		tr.delete(block_start, block_end)?;
		tr.insert(inside, Fragment::from_node(block))?;
		tr.set_selection(Selection::cursor_at(inside + 1));
		tr.scroll_into_view();
		Ok(true)
	})
}

/// A nested list right after the caret whose items have more than one
/// block (Tiptap's `getBranchingNestedListAtCursor`).
struct Branching {
	/// The nested list.
	nested:     Node,
	/// Its position.
	nested_pos: usize,
	/// The position after the item holding it.
	insert_pos: usize,
}

/// The branching nested list after the caret, when the caret is at the end
/// of a block of a list item followed by a nested list one of whose items
/// has more than one block.
fn branching_nested_list_at_cursor(doc: &Node, sel: Selection) -> Option<Branching> {
	if !sel.empty() {
		return None;
	}
	let rf = sel.rfrom(doc);
	if !rf.parent().is_textblock() || rf.parent_offset() != rf.parent().content().size() {
		return None;
	}
	let item_depth = (1..=rf.depth())
		.rev()
		.find(|&d| rf.node(d).kind() == NodeType::ListItem)?;
	let item = rf.node(item_depth);
	let next = item.maybe_child(rf.index(item_depth) + 1)?;
	if !LIST_TYPES.contains(&next.kind()) {
		return None;
	}
	let branching = next
		.content()
		.iter()
		.any(|c| c.kind() == NodeType::ListItem && c.child_count() > 1);
	if !branching {
		return None;
	}
	let nested_pos = rf.after(rf.depth());
	let nested = doc.resolve(nested_pos).node_after()?;
	if !LIST_TYPES.contains(&nested.kind()) || nested.child_count() == 0 {
		return None;
	}
	Some(Branching { nested, nested_pos, insert_pos: rf.after(item_depth) })
}

/// Whether Delete at the caret would hoist a branching nested list.
pub fn has_branching_nested_list_after_cursor(doc: &Node, sel: Selection) -> bool {
	branching_nested_list_at_cursor(doc, sel).is_some()
}

/// Hoists a branching nested list.
///
/// Delete at the end of a list item's block followed by a nested list with
/// multi-block items: moves the nested list's items up into the item's
/// list, after the item (what `joinForward` cannot do).
pub fn hoist_branching_nested_list(cx: &mut Cx<'_>) -> bool {
	let doc = cx.doc();
	let Some(b) = branching_nested_list_at_cursor(&doc, cx.selection()) else {
		return false;
	};
	transact(cx, |tr| {
		let start = tr.steps().len();
		tr.delete(b.nested_pos, b.nested_pos + b.nested.node_size())?;
		let at = tr.mapping().slice_from(start).map(b.insert_pos, 1);
		tr.insert(at, b.nested.content().clone())?;
		let sel = tr.selection();
		tr.set_selection(sel);
		Ok(true)
	})
}
