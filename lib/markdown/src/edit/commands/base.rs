//! Generic editing commands (`prosemirror-commands`).
//!
//! Deleting and joining across block boundaries, lifting, splitting,
//! wrapping, block types, marks, selection moves, and the base keymaps.
//!
//! `ProseMirror`'s `GapCursor` and `AllSelection` are [`Selection::Gap`] and
//! [`Selection::All`] here; the commands treat them as `ProseMirror` does
//! (neither has a `$cursor`; an all-selection is deleted before a split).

use super::{Command, Cx, Dir, core::default_block_at};
use crate::edit::{
	model::{
		Attrs, ContentMatch, Fragment, Mark, MarkSet, MarkType, Node, NodeType, ResolvedPos, Slice,
	},
	state::Selection,
	transform::{
		Mappable, MarkRemoval, ReplaceAroundStep, Step, TypeAttrs, can_join, can_split,
		find_wrapping, join_point, lift_target, replace_step,
	},
};

/// Deletes the selection, if it is not empty.
pub fn delete_selection(cx: &mut Cx<'_>) -> bool {
	if cx.selection().empty() {
		return false;
	}
	if !cx.dry {
		cx.tr.delete_selection().scroll_into_view();
	}
	true
}

/// The caret when it is at the start of its textblock (per the layout
/// when there is one).
fn at_block_start(cx: &Cx<'_>) -> Option<ResolvedPos> {
	let cursor = cx.tr.doc().resolve(cx.selection().cursor()?);
	let at_start = match cx.end_of_textblock(Dir::Backward) {
		Some(end) => end,
		None => cursor.parent_offset() == 0,
	};
	at_start.then_some(cursor)
}

/// The caret when it is at the end of its textblock (per the layout when
/// there is one).
fn at_block_end(cx: &Cx<'_>) -> Option<ResolvedPos> {
	let cursor = cx.tr.doc().resolve(cx.selection().cursor()?);
	let at_end = match cx.end_of_textblock(Dir::Forward) {
		Some(end) => end,
		None => cursor.parent_offset() >= cursor.parent().content().size(),
	};
	at_end.then_some(cursor)
}

/// Whether edits stop at `node`'s boundary.
fn is_isolating(node: &Node) -> bool {
	node.kind().spec().isolating
}

/// The replaced range of a replace step.
fn replaced(step: &Step) -> Option<(usize, usize, usize)> {
	match step {
		Step::Replace(s) => Some((s.from, s.to, s.slice.size())),
		Step::ReplaceAround(s) => Some((s.from, s.to, s.slice.size())),
		_ => None,
	}
}

/// Whether `step` removes more than it inserts (actually deletes).
fn shrinks(step: &Step) -> bool {
	replaced(step).is_some_and(|(from, to, size)| size < to - from)
}

/// Joins the caret's textblock with what is before it (Backspace).
///
/// If the selection is empty and at the start of a textblock, reduces the
/// distance between that block and the one before it: joins them if it
/// can, else lifts the block out of its parent or moves it into a parent
/// of the previous block; deletes an empty block before a selectable
/// node (selecting that node) and an atom before the block.
pub fn join_backward(cx: &mut Cx<'_>) -> bool {
	let Some(cursor) = at_block_start(cx) else {
		return false;
	};
	let doc = cx.doc();
	let Some(cut) = find_cut_before(&cursor) else {
		// Nothing before this block: try to lift it.
		let Some(range) = cursor.block_range(&cursor, None) else {
			return false;
		};
		let Some(target) = lift_target(&range) else {
			return false;
		};
		return cx.apply(|tr| {
			tr.lift(&range, target)?;
			tr.scroll_into_view();
			Ok(())
		});
	};
	let Some(before) = cut.node_before() else {
		return false;
	};
	if delete_barrier(cx, &cut, -1) {
		return true;
	}

	// An empty block after a selectable node: delete it and select that.
	let before_text = textblock_at(&before, false, false);
	if cursor.parent().content().size() == 0 && (before_text || Selection::is_selectable(&before)) {
		let mut depth = cursor.depth();
		loop {
			if let Some(step) =
				replace_step(&doc, cursor.before(depth), cursor.after(depth), &Slice::empty())
				&& shrinks(&step)
			{
				let cut_pos = cut.pos();
				let size = before.node_size();
				return cx.apply(|tr| {
					let n = tr.steps().len();
					tr.step(step)?;
					let sel = if before_text {
						let pos = tr.mapping().slice_from(n).map(cut_pos, -1);
						let rp = tr.doc().resolve(pos);
						Selection::find_from(&rp, -1, false).unwrap_or_else(|| Selection::near(&rp, -1))
					} else {
						Selection::node(tr.doc(), cut_pos - size)
					};
					tr.set_selection(sel).scroll_into_view();
					Ok(())
				});
			}
			if depth == 1 || cursor.node(depth - 1).child_count() > 1 {
				break;
			}
			depth -= 1;
		}
	}

	// An atom before: delete it.
	if before.is_atom() && cut.depth() + 1 == cursor.depth() {
		let pos = cut.pos();
		return cx.apply(|tr| {
			tr.delete(pos - before.node_size(), pos)?;
			tr.scroll_into_view();
			Ok(())
		});
	}
	false
}

/// Joins the nodes around `rp` when they are compatible, or deletes the
/// one before when it is empty.
fn join_maybe_clear(cx: &mut Cx<'_>, rp: &ResolvedPos) -> bool {
	let (Some(before), Some(after)) = (rp.node_before(), rp.node_after()) else {
		return false;
	};
	let index = rp.index(rp.depth());
	if !before.kind().compatible_content(after.kind()) {
		return false;
	}
	let pos = rp.pos();
	let empty = Fragment::empty();
	if before.content().size() == 0 && rp.parent().can_replace(index - 1, index, &empty, 0, 0) {
		return cx.apply(|tr| {
			tr.delete(pos - before.node_size(), pos)?;
			tr.scroll_into_view();
			Ok(())
		});
	}
	if !rp.parent().can_replace(index, index + 1, &empty, 0, 0)
		|| !(after.is_textblock() || can_join(cx.tr.doc(), pos))
	{
		return false;
	}
	cx.apply(|tr| {
		tr.join(pos, 1)?;
		tr.scroll_into_view();
		Ok(())
	})
}

/// The joining algorithm of [`join_backward`] and [`join_forward`] at the
/// block boundary `cut`: join or clear (see [`join_maybe_clear`]), wrap
/// the node after into the end of the node before, lift the content after
/// the cut, or move the textblock after into the textblock ending the node
/// before (`dir` is the deletion's direction).
fn delete_barrier(cx: &mut Cx<'_>, cut: &ResolvedPos, dir: i8) -> bool {
	let doc = cx.doc();
	let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else {
		return false;
	};
	let isolated = is_isolating(&before) || is_isolating(&after);
	if !isolated && join_maybe_clear(cx, cut) {
		return true;
	}
	let cut_pos = cut.pos();
	let index = cut.index(cut.depth());
	let can_del_after = !isolated
		&& cut
			.parent()
			.can_replace(index, index + 1, &Fragment::empty(), 0, 0);

	// Wrap the node after into what the node before can end with.
	if can_del_after {
		let m = before.content_match_at(before.child_count());
		if let Some(conn) = m.find_wrapping(after.kind())
			&& m
				.match_type(conn.first().copied().unwrap_or_else(|| after.kind()))
				.is_some_and(ContentMatch::valid_end)
		{
			return cx.apply(|tr| {
				let end = cut_pos + after.node_size();
				let mut wrap = Fragment::empty();
				for t in conn.iter().rev() {
					wrap = Fragment::from_node(t.create(None, wrap, MarkSet::none()));
				}
				let wrap = Fragment::from_node(before.copy(wrap));
				tr.step(Step::ReplaceAround(ReplaceAroundStep {
					from:      cut_pos - 1,
					to:        end,
					gap_from:  cut_pos,
					gap_to:    end,
					slice:     Slice::new(wrap, 1, 0),
					insert:    conn.len(),
					structure: true,
				}))?;
				let join_at = tr.doc().resolve(end + 2 * conn.len());
				if join_at
					.node_after()
					.is_some_and(|n| n.kind() == before.kind())
					&& can_join(tr.doc(), join_at.pos())
				{
					tr.join(join_at.pos(), 1)?;
				}
				tr.scroll_into_view();
				Ok(())
			});
		}
	}

	// Lift the content after the cut.
	let sel_after = if is_isolating(&after) || (dir > 0 && isolated) {
		None
	} else {
		Selection::find_from(cut, 1, false)
	};
	if let Some(range) = sel_after.and_then(|s| s.rfrom(&doc).block_range(&s.rto(&doc), None))
		&& let Some(target) = lift_target(&range)
		&& target >= cut.depth()
	{
		return cx.apply(|tr| {
			tr.lift(&range, target)?;
			tr.scroll_into_view();
			Ok(())
		});
	}

	// Move the textblock after into the textblock ending the node before.
	if can_del_after && textblock_at(&after, true, true) && textblock_at(&before, false, false) {
		let mut at = before.clone();
		let mut wrap = Vec::new();
		loop {
			wrap.push(at.clone());
			if at.is_textblock() {
				break;
			}
			let Some(last) = at.last_child().cloned() else {
				return false;
			};
			at = last;
		}
		let mut after_text = after.clone();
		let mut after_depth = 1;
		while !after_text.is_textblock() {
			let Some(first) = after_text.first_child().cloned() else {
				return false;
			};
			after_text = first;
			after_depth += 1;
		}
		let content = after_text.content();
		if at.can_replace(at.child_count(), at.child_count(), content, 0, content.child_count()) {
			return cx.apply(|tr| {
				let mut end = Fragment::empty();
				for w in wrap.iter().rev() {
					end = Fragment::from_node(w.copy(end));
				}
				tr.step(Step::ReplaceAround(ReplaceAroundStep {
					from:      cut_pos - wrap.len(),
					to:        cut_pos + after.node_size(),
					gap_from:  cut_pos + after_depth,
					gap_to:    cut_pos + after.node_size() - after_depth,
					slice:     Slice::new(end, wrap.len(), 0),
					insert:    0,
					structure: true,
				}))?;
				tr.scroll_into_view();
				Ok(())
			});
		}
	}
	false
}

/// A more limited [`join_backward`]: only joins the caret's textblock to
/// the one before it, when the caret is at its start.
pub fn join_textblock_backward(cx: &mut Cx<'_>) -> bool {
	let Some(cursor) = at_block_start(cx) else {
		return false;
	};
	match find_cut_before(&cursor) {
		Some(cut) => join_textblocks_around(cx, &cut),
		None => false,
	}
}

/// A more limited [`join_forward`]: only joins the caret's textblock to
/// the one after it, when the caret is at its end.
pub fn join_textblock_forward(cx: &mut Cx<'_>) -> bool {
	let Some(cursor) = at_block_end(cx) else {
		return false;
	};
	match find_cut_after(&cursor) {
		Some(cut) => join_textblocks_around(cx, &cut),
		None => false,
	}
}

/// Joins the textblocks nearest either side of `cut` (the last one inside
/// the node before, the first inside the node after), unless an isolating
/// node is in the way; the caret goes to the join.
fn join_textblocks_around(cx: &mut Cx<'_>, cut: &ResolvedPos) -> bool {
	let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else {
		return false;
	};
	let mut before_text = before;
	let mut before_pos = cut.pos() - 1;
	while !before_text.is_textblock() {
		if is_isolating(&before_text) {
			return false;
		}
		let Some(child) = before_text.last_child().cloned() else {
			return false;
		};
		before_text = child;
		before_pos -= 1;
	}
	let mut after_text = after;
	let mut after_pos = cut.pos() + 1;
	while !after_text.is_textblock() {
		if is_isolating(&after_text) {
			return false;
		}
		let Some(child) = after_text.first_child().cloned() else {
			return false;
		};
		after_text = child;
		after_pos += 1;
	}
	let Some(step) = replace_step(cx.tr.doc(), before_pos, after_pos, &Slice::empty()) else {
		return false;
	};
	match &step {
		Step::Replace(s) if s.from != before_pos || s.slice.size() >= after_pos - before_pos => {
			return false;
		},
		Step::ReplaceAround(s) if s.from != before_pos => return false,
		_ => {},
	}
	cx.apply(|tr| {
		tr.step(step)?;
		tr.set_selection(Selection::cursor_at(before_pos))
			.scroll_into_view();
		Ok(())
	})
}

/// Whether a textblock is reached from `node` down its first (`start`) or
/// last children; with `only`, every node on the way has one child.
fn textblock_at(node: &Node, start: bool, only: bool) -> bool {
	let mut scan = Some(node.clone());
	while let Some(n) = scan {
		if n.is_textblock() {
			return true;
		}
		if only && n.child_count() != 1 {
			return false;
		}
		scan = if start {
			n.first_child()
		} else {
			n.last_child()
		}
		.cloned();
	}
	false
}

/// Node-selects the node before the caret's textblock.
///
/// When the selection is empty and at the start of a textblock, selects
/// the node before that textblock if it is selectable (a fallback after
/// [`join_backward`] for when the schema forbids the deletion). With a
/// gap cursor, selects the node before it.
pub fn select_node_backward(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	if !sel.empty() {
		return false;
	}
	let doc = cx.doc();
	let head = sel.rhead(&doc);
	let cut = if head.parent().is_textblock() {
		let not_at_start = match cx.end_of_textblock(Dir::Backward) {
			Some(end) => !end,
			None => head.parent_offset() > 0,
		};
		if not_at_start {
			return false;
		}
		find_cut_before(&head)
	} else {
		Some(head)
	};
	let Some(cut) = cut else {
		return false;
	};
	let Some(node) = cut.node_before().filter(Selection::is_selectable) else {
		return false;
	};
	if !cx.dry {
		cx.tr
			.set_selection(Selection::node(&doc, cut.pos() - node.node_size()))
			.scroll_into_view();
	}
	true
}

/// The position before the nearest ancestor of `rp` that has a sibling
/// before it, unless an isolating node is crossed on the way.
fn find_cut_before(rp: &ResolvedPos) -> Option<ResolvedPos> {
	if !is_isolating(rp.parent()) {
		for i in (0..rp.depth()).rev() {
			if rp.index(i) > 0 {
				return Some(rp.doc().resolve(rp.before(i + 1)));
			}
			if is_isolating(rp.node(i)) {
				break;
			}
		}
	}
	None
}

/// Joins the caret's textblock with what is after it (Delete).
///
/// If the selection is empty and the caret is at the end of a textblock,
/// reduces or removes the boundary between that block and the one after
/// it: joins them or moves the other block closer in the tree; deletes an
/// empty block before a selectable node (selecting that node) and an atom
/// after the block.
pub fn join_forward(cx: &mut Cx<'_>) -> bool {
	let Some(cursor) = at_block_end(cx) else {
		return false;
	};
	let doc = cx.doc();
	let Some(cut) = find_cut_after(&cursor) else {
		return false;
	};
	let Some(after) = cut.node_after() else {
		return false;
	};
	if delete_barrier(cx, &cut, 1) {
		return true;
	}

	// An empty block before a selectable node: delete it and select that.
	let after_text = textblock_at(&after, true, false);
	if cursor.parent().content().size() == 0 && (after_text || Selection::is_selectable(&after)) {
		let depth = cursor.depth();
		if let Some(step) =
			replace_step(&doc, cursor.before(depth), cursor.after(depth), &Slice::empty())
			&& shrinks(&step)
		{
			let cut_pos = cut.pos();
			return cx.apply(|tr| {
				let n = tr.steps().len();
				tr.step(step)?;
				let pos = tr.mapping().slice_from(n).map(cut_pos, 1);
				let sel = if after_text {
					let rp = tr.doc().resolve(pos);
					Selection::find_from(&rp, 1, false).unwrap_or_else(|| Selection::near(&rp, 1))
				} else {
					Selection::node(tr.doc(), pos)
				};
				tr.set_selection(sel).scroll_into_view();
				Ok(())
			});
		}
	}

	// An atom after: delete it.
	if after.is_atom() && cut.depth() + 1 == cursor.depth() {
		let pos = cut.pos();
		return cx.apply(|tr| {
			tr.delete(pos, pos + after.node_size())?;
			tr.scroll_into_view();
			Ok(())
		});
	}
	false
}

/// When the selection is empty and at the end of a textblock, selects the
/// node after that textblock if it is selectable (a fallback after
/// [`join_forward`]). With a gap cursor, selects the node after it.
pub fn select_node_forward(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	if !sel.empty() {
		return false;
	}
	let doc = cx.doc();
	let head = sel.rhead(&doc);
	let cut = if head.parent().is_textblock() {
		let not_at_end = match cx.end_of_textblock(Dir::Forward) {
			Some(end) => !end,
			None => head.parent_offset() < head.parent().content().size(),
		};
		if not_at_end {
			return false;
		}
		find_cut_after(&head)
	} else {
		Some(head)
	};
	let Some(cut) = cut else {
		return false;
	};
	if !cut
		.node_after()
		.is_some_and(|n| Selection::is_selectable(&n))
	{
		return false;
	}
	if !cx.dry {
		cx.tr
			.set_selection(Selection::node(&doc, cut.pos()))
			.scroll_into_view();
	}
	true
}

/// The position after the nearest ancestor of `rp` that has a sibling
/// after it, unless an isolating node is crossed on the way.
fn find_cut_after(rp: &ResolvedPos) -> Option<ResolvedPos> {
	if !is_isolating(rp.parent()) {
		for i in (0..rp.depth()).rev() {
			let parent = rp.node(i);
			if rp.index(i) + 1 < parent.child_count() {
				return Some(rp.doc().resolve(rp.after(i + 1)));
			}
			if is_isolating(parent) {
				break;
			}
		}
	}
	None
}

/// Joins the selected block, or the closest ancestor of the selection
/// that can be joined, with the sibling above it.
pub fn join_up(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let node_sel = sel.is_node();
	let point = if node_sel {
		if sel.selected_node(&doc).is_none_or(|n| n.is_textblock()) || !can_join(&doc, sel.from()) {
			return false;
		}
		sel.from()
	} else {
		let Some(point) = join_point(&doc, sel.from(), -1) else {
			return false;
		};
		point
	};
	cx.apply(|tr| {
		tr.join(point, 1)?;
		if node_sel {
			let size = doc
				.resolve(point)
				.node_before()
				.map_or_default(|n| n.node_size());
			let sel = Selection::node(tr.doc(), point - size);
			tr.set_selection(sel);
		}
		tr.scroll_into_view();
		Ok(())
	})
}

/// Joins the selected block, or the closest ancestor of the selection
/// that can be joined, with the sibling after it.
pub fn join_down(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let point = if sel.is_node() {
		if sel.selected_node(&doc).is_none_or(|n| n.is_textblock()) || !can_join(&doc, sel.to()) {
			return false;
		}
		sel.to()
	} else {
		let Some(point) = join_point(&doc, sel.to(), 1) else {
			return false;
		};
		point
	};
	cx.apply(|tr| {
		tr.join(point, 1)?;
		tr.scroll_into_view();
		Ok(())
	})
}

/// Lifts the selected block, or the closest ancestor block of the
/// selection that can be lifted, out of its parent.
pub fn lift(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let Some(range) = sel.rfrom(&doc).block_range(&sel.rto(&doc), None) else {
		return false;
	};
	let Some(target) = lift_target(&range) else {
		return false;
	};
	cx.apply(|tr| {
		tr.lift(&range, target)?;
		tr.scroll_into_view();
		Ok(())
	})
}

/// Whether the selection's head and anchor are in the same code block.
fn in_code(cx: &Cx<'_>) -> Option<ResolvedPos> {
	let sel = cx.selection();
	let doc = cx.tr.doc();
	let head = sel.rhead(doc);
	(head.parent().kind().is_code() && head.same_parent(&sel.ranchor(doc))).then_some(head)
}

/// In a code block, replaces the selection with a newline.
pub fn newline_in_code(cx: &mut Cx<'_>) -> bool {
	if in_code(cx).is_none() {
		return false;
	}
	if !cx.dry {
		cx.tr.insert_text("\n", None).scroll_into_view();
	}
	true
}

/// In a code block, creates a default block after it and moves the caret
/// there.
pub fn exit_code(cx: &mut Cx<'_>) -> bool {
	let Some(head) = in_code(cx) else {
		return false;
	};
	let above = head.node(head.depth() - 1);
	let after = head.index_after(head.depth() - 1);
	let Some(kind) = default_block_at(above.content_match_at(after)) else {
		return false;
	};
	if !above.can_replace_with(after, after, kind, None) {
		return false;
	}
	let Some(node) = kind.create_and_fill(None, Fragment::empty(), MarkSet::none()) else {
		return false;
	};
	let pos = head.after(head.depth());
	cx.apply(|tr| {
		tr.replace_with(pos, pos, Fragment::from_node(node))?;
		let sel = Selection::near(&tr.doc().resolve(pos), 1);
		tr.set_selection(sel).scroll_into_view();
		Ok(())
	})
}

/// With a block node selected (or a gap cursor), creates an empty
/// paragraph before it (when it is its parent's first child) or after it.
pub fn create_paragraph_near(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let (from, to) = (sel.rfrom(&doc), sel.rto(&doc));
	if sel.is_all() || from.parent().inline_content() || to.parent().inline_content() {
		return false;
	}
	let Some(kind) = default_block_at(to.parent().content_match_at(to.index_after(to.depth())))
	else {
		return false;
	};
	if !kind.is_textblock() {
		return false;
	}
	let Some(node) = kind.create_and_fill(None, Fragment::empty(), MarkSet::none()) else {
		return false;
	};
	let side = if from.parent_offset() == 0 && to.index(to.depth()) < to.parent().child_count() {
		from.pos()
	} else {
		to.pos()
	};
	cx.apply(|tr| {
		tr.insert(side, Fragment::from_node(node))?;
		tr.set_selection(Selection::cursor_at(side + 1))
			.scroll_into_view();
		Ok(())
	})
}

/// With the caret in an empty textblock that can be lifted, lifts it (or,
/// when it has siblings after it, splits its parent there).
pub fn lift_empty_block(cx: &mut Cx<'_>) -> bool {
	let Some(pos) = cx.selection().cursor() else {
		return false;
	};
	let doc = cx.doc();
	let cursor = doc.resolve(pos);
	if cursor.parent().content().size() > 0 {
		return false;
	}
	let depth = cursor.depth();
	if depth > 1 && cursor.after(depth) != cursor.end(depth - 1) {
		let before = cursor.before(depth);
		if can_split(&doc, before, 1, None) {
			return cx.apply(|tr| {
				tr.split(before, 1, None)?;
				tr.scroll_into_view();
				Ok(())
			});
		}
	}
	let Some(range) = cursor.block_range(&cursor, None) else {
		return false;
	};
	let Some(target) = lift_target(&range) else {
		return false;
	};
	cx.apply(|tr| {
		tr.lift(&range, target)?;
		tr.scroll_into_view();
		Ok(())
	})
}

/// [`split_block`] with `split_node` choosing the type of the split-off
/// block from the block being split, whether the split is at its end, and
/// the selection's start (`None`: the default).
pub fn split_block_as(
	split_node: impl Fn(&Node, bool, &ResolvedPos) -> Option<TypeAttrs>,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| split_block_with(cx, &split_node)
}

/// Body of [`split_block_as`].
fn split_block_with(
	cx: &mut Cx<'_>,
	split_node: &dyn Fn(&Node, bool, &ResolvedPos) -> Option<TypeAttrs>,
) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let (from, to) = (sel.rfrom(&doc), sel.rto(&doc));
	if sel.selected_node(&doc).is_some_and(|n| n.is_block()) {
		if from.parent_offset() == 0 || !can_split(&doc, from.pos(), 1, None) {
			return false;
		}
		let pos = from.pos();
		return cx.apply(|tr| {
			tr.split(pos, 1, None)?;
			tr.scroll_into_view();
			Ok(())
		});
	}
	if from.depth() == 0 {
		return false;
	}

	let mut types: Vec<Option<TypeAttrs>> = Vec::new();
	let mut d = from.depth();
	let (split_depth, deflt, at_end, at_start) = loop {
		if from.node(d).is_block() {
			let at_end = from.end(d) == from.pos() + (from.depth() - d);
			let at_start = from.start(d) + (from.depth() - d) == from.pos();
			let deflt = default_block_at(from.node(d - 1).content_match_at(from.index_after(d - 1)));
			let split_type = split_node(to.parent(), at_end, &from);
			let fallback = if at_end {
				deflt.map(|t| (t, None))
			} else {
				None
			};
			types.insert(0, split_type.or(fallback));
			break (d, deflt, at_end, at_start);
		}
		if d == 1 {
			return false;
		}
		types.insert(0, None);
		d -= 1;
	};

	// ProseMirror builds the transaction before knowing whether the split
	// fits; roll back here when it does not, or when this is a dry run.
	let cp = cx.tr.checkpoint();
	if sel.is_text() || sel.is_all() {
		cx.tr.delete_selection();
	}
	let n = cx.tr.steps().len();
	let split_pos = cx.tr.mapping().slice_from(n).map(from.pos(), 1);
	let mut can = can_split(cx.tr.doc(), split_pos, types.len(), Some(&types));
	if !can {
		types[0] = deflt.map(|t| (t, None));
		can = can_split(cx.tr.doc(), split_pos, types.len(), Some(&types));
	}
	if !can || cx.dry {
		cx.tr.rollback(cp);
		return can;
	}
	if let Err(e) = cx.tr.split(split_pos, types.len(), Some(&types)) {
		tracing::warn!("split failed: {e}");
		cx.tr.rollback(cp);
		return false;
	}
	if !at_end && at_start && Some(from.node(split_depth).kind()) != deflt {
		let map = cx.tr.mapping().slice_from(n);
		let first = map.map(from.before(split_depth), 1);
		let rfirst = cx.tr.doc().resolve(first);
		if let Some(deflt) = deflt
			&& from.node(split_depth - 1).can_replace_with(
				rfirst.index(rfirst.depth()),
				rfirst.index(rfirst.depth()) + 1,
				deflt,
				None,
			)
			&& let Err(e) = cx.tr.set_node_markup(first, Some(deflt), None, None)
		{
			tracing::warn!("resetting the split block's type failed: {e}");
			cx.tr.rollback(cp);
			return false;
		}
	}
	cx.tr.scroll_into_view();
	true
}

/// Splits the selection's parent block (deleting a selected range first).
pub fn split_block(cx: &mut Cx<'_>) -> bool {
	split_block_with(cx, &|_, _, _| None)
}

/// [`split_block`] keeping the marks active at the caret (stored marks,
/// or the marks of the text before it) for what is typed next.
pub fn split_block_keep_marks(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let marks = cx.tr.stored_marks().cloned().or_else(|| {
		let doc = cx.tr.doc();
		(sel.rto(doc).parent_offset() > 0).then(|| sel.rfrom(doc).marks())
	});
	if !split_block(cx) {
		return false;
	}
	if !cx.dry
		&& let Some(marks) = marks
	{
		cx.tr.ensure_marks(marks);
	}
	true
}

/// Node-selects the node around the selection (never the document).
pub fn select_parent_node(cx: &mut Cx<'_>) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let from = sel.rfrom(&doc);
	let same = from.shared_depth(sel.to());
	if same == 0 {
		return false;
	}
	if !cx.dry {
		cx.tr
			.set_selection(Selection::node(&doc, from.before(same)));
	}
	true
}

/// Selects the whole document.
pub fn select_all(cx: &mut Cx<'_>) -> bool {
	if !cx.dry {
		let sel = Selection::all(cx.tr.doc());
		cx.tr.set_selection(sel);
	}
	true
}

/// Moves the caret to the start (`side` < 0) or end of the textblock at
/// the selection's start or end.
fn select_textblock_side(cx: &mut Cx<'_>, side: i8) -> bool {
	let sel = cx.selection();
	let doc = cx.doc();
	let rp = if side < 0 {
		sel.rfrom(&doc)
	} else {
		sel.rto(&doc)
	};
	let mut depth = rp.depth();
	while rp.node(depth).is_inline() {
		if depth == 0 {
			return false;
		}
		depth -= 1;
	}
	if !rp.node(depth).is_textblock() {
		return false;
	}
	if !cx.dry {
		let pos = if side < 0 {
			rp.start(depth)
		} else {
			rp.end(depth)
		};
		cx.tr.set_selection(Selection::cursor_at(pos));
	}
	true
}

/// Moves the caret to the start of its textblock.
pub fn select_textblock_start(cx: &mut Cx<'_>) -> bool {
	select_textblock_side(cx, -1)
}

/// Moves the caret to the end of its textblock.
pub fn select_textblock_end(cx: &mut Cx<'_>) -> bool {
	select_textblock_side(cx, 1)
}

/// Wraps the selected blocks in a node of `kind` with `attrs` (`None`:
/// defaults), adding whatever wrappers it needs.
pub fn wrap_in(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		let doc = cx.doc();
		let Some(range) = sel.rfrom(&doc).block_range(&sel.rto(&doc), None) else {
			return false;
		};
		let Some(wrapping) = find_wrapping(&range, kind, attrs.clone(), None) else {
			return false;
		};
		cx.apply(|tr| {
			tr.wrap(&range, &wrapping)?;
			tr.scroll_into_view();
			Ok(())
		})
	}
}

/// Turns the selected textblocks into `kind` with `attrs` (`None`:
/// defaults), when at least one of them is not that already and can be.
pub fn set_block_type(kind: NodeType, attrs: Option<Attrs>) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		let doc = cx.doc();
		let (from, to) = (sel.from(), sel.to());
		let mut applicable = false;
		doc.nodes_between(from, to, &mut |node, pos, _, _| {
			if applicable {
				return false;
			}
			if !node.is_textblock() || node.has_markup(kind, attrs.as_ref(), None) {
				return true;
			}
			if node.kind() == kind {
				applicable = true;
			} else {
				let rp = doc.resolve(pos);
				let index = rp.index(rp.depth());
				applicable = rp.parent().can_replace_with(index, index + 1, kind, None);
			}
			true
		});
		if !applicable {
			return false;
		}
		cx.apply(|tr| {
			tr.set_block_type(from, to, kind, attrs.clone())?;
			tr.scroll_into_view();
			Ok(())
		})
	}
}

/// Options of [`toggle_mark`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToggleMarkOptions {
	/// When part of the range has the mark and part does not, remove it
	/// (`true`) or add it (`false`).
	pub remove_when_present: bool,
	/// Act on the content of inline atoms the range fully covers.
	pub enter_inline_atoms:  bool,
	/// Mark leading and trailing whitespace of the range too.
	pub include_whitespace:  bool,
}

impl Default for ToggleMarkOptions {
	fn default() -> Self {
		Self { remove_when_present: true, enter_inline_atoms: true, include_whitespace: false }
	}
}

/// Whether a mark of `kind` may go somewhere in `from..to`.
fn mark_applies(doc: &Node, from: usize, to: usize, kind: MarkType, enter_atoms: bool) -> bool {
	let rfrom = doc.resolve(from);
	let mut can = rfrom.depth() == 0 && doc.inline_content() && doc.kind().allows_mark_type(kind);
	doc.nodes_between(from, to, &mut |node, pos, _, _| {
		if can
			|| (!enter_atoms
				&& node.is_atom()
				&& node.is_inline()
				&& pos >= from
				&& pos + node.node_size() <= to)
		{
			return false;
		}
		can = node.inline_content() && node.kind().allows_mark_type(kind);
		true
	});
	can
}

/// `from..to` split around the content of inline atoms it fully covers.
fn remove_inline_atoms(doc: &Node, mut from: usize, to: usize) -> Vec<(usize, usize)> {
	let mut out = Vec::new();
	doc.nodes_between(from, to, &mut |node, pos, _, _| {
		if node.is_atom()
			&& node.content().size() > 0
			&& node.is_inline()
			&& pos >= from
			&& pos + node.node_size() <= to
		{
			if pos + 1 > from {
				out.push((from, pos + 1));
			}
			from = pos + 1 + node.content().size();
			return false;
		}
		true
	});
	if from < to {
		out.push((from, to));
	}
	out
}

/// Toggles `mark` on the selection.
///
/// Removes marks of its type when any is
/// there (see [`ToggleMarkOptions::remove_when_present`]), else adds it;
/// on a caret, toggles it in the stored marks. Fails when the selection
/// cannot have the mark.
pub fn toggle_mark(mark: Mark, options: ToggleMarkOptions) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let sel = cx.selection();
		let doc = cx.doc();
		let kind = mark.kind;
		let cursor = sel.cursor();
		if (sel.empty() && cursor.is_none())
			|| !mark_applies(&doc, sel.from(), sel.to(), kind, options.enter_inline_atoms)
		{
			return false;
		}
		if cx.dry {
			return true;
		}
		if let Some(pos) = cursor {
			let active = match cx.tr.stored_marks() {
				Some(m) => m.has(kind),
				None => doc.resolve(pos).marks().has(kind),
			};
			if active {
				cx.tr.remove_stored_mark_type(kind);
			} else {
				cx.tr.add_stored_mark(&mark);
			}
			return true;
		}
		let ranges = if options.enter_inline_atoms {
			vec![(sel.from(), sel.to())]
		} else {
			remove_inline_atoms(&doc, sel.from(), sel.to())
		};
		let add = if options.remove_when_present {
			!ranges.iter().any(|&(f, t)| doc.range_has_mark(f, t, kind))
		} else {
			!ranges.iter().all(|&(f, t)| {
				let mut missing = false;
				doc.nodes_between(f, t, &mut |node, pos, parent, _| {
					if missing {
						return false;
					}
					missing = !node.marks().has(kind)
						&& parent.is_some_and(|p| p.kind().allows_mark_type(kind))
						&& !(node.is_text()
							&& node
								.text_between(
									f.saturating_sub(pos),
									node.node_size().min(t.saturating_sub(pos)),
									None,
									None,
								)
								.chars()
								.all(char::is_whitespace));
					true
				});
				!missing
			})
		};
		cx.apply(|tr| {
			for &(mut from, mut to) in &ranges {
				if !add {
					tr.remove_mark(from, to, MarkRemoval::Type(kind))?;
					continue;
				}
				if !options.include_whitespace {
					let rfrom = tr.doc().resolve(from);
					let rto = tr.doc().resolve(to);
					let space_start = rfrom
						.node_after()
						.filter(Node::is_text)
						.map_or_default(|n| n.text_str().len() - n.text_str().trim_start().len());
					let space_end = rto
						.node_before()
						.filter(Node::is_text)
						.map_or_default(|n| n.text_str().len() - n.text_str().trim_end().len());
					if from + space_start < to {
						from += space_start;
						to -= space_end;
					}
				}
				tr.add_mark(from, to, mark.clone())?;
			}
			tr.scroll_into_view();
			Ok(())
		})
	}
}

/// Wraps `cmd` so that, when its steps leave two adjacent nodes of the
/// same type for which `is_joinable` holds next to each other, they are
/// joined (over the steps `cmd` added).
pub fn auto_join(
	cmd: impl Fn(&mut Cx<'_>) -> bool,
	is_joinable: impl Fn(&Node, &Node) -> bool,
) -> impl Fn(&mut Cx<'_>) -> bool {
	move |cx| {
		let start = cx.tr.steps().len();
		if !cmd(cx) {
			return false;
		}
		if cx.dry {
			return true;
		}
		// The ranges the command touched, in the final document.
		let mut ranges: Vec<usize> = Vec::new();
		for map in &cx.tr.mapping().maps()[start..] {
			for r in &mut ranges {
				*r = map.map(*r, 1);
			}
			map.for_each(|_, _, from, to| ranges.extend([from, to]));
		}
		// The joinable boundaries between children of their parents.
		let doc = cx.doc();
		let mut joinable: Vec<usize> = Vec::new();
		for &[from, to] in ranges.as_chunks::<2>().0 {
			let rfrom = doc.resolve(from);
			let depth = rfrom.shared_depth(to);
			let parent = rfrom.node(depth);
			let mut index = rfrom.index_after(depth);
			let mut pos = rfrom.after(depth + 1);
			while pos <= to {
				let Some(after) = parent.maybe_child(index) else {
					break;
				};
				if index > 0 && !joinable.contains(&pos) {
					let before = parent.child(index - 1);
					if before.kind() == after.kind() && is_joinable(before, after) {
						joinable.push(pos);
					}
				}
				pos += after.node_size();
				index += 1;
			}
		}
		joinable.sort_unstable();
		for &pos in joinable.iter().rev() {
			if can_join(cx.tr.doc(), pos)
				&& let Err(e) = cx.tr.join(pos, 1)
			{
				tracing::warn!("auto-join failed: {e}");
			}
		}
		true
	}
}

/// Enter: [`newline_in_code`], [`create_paragraph_near`],
/// [`lift_empty_block`], [`split_block`].
fn enter(cx: &mut Cx<'_>) -> bool {
	super::first(cx, &[&newline_in_code, &create_paragraph_near, &lift_empty_block, &split_block])
}

/// Backspace: [`delete_selection`], [`join_backward`],
/// [`select_node_backward`].
fn backspace(cx: &mut Cx<'_>) -> bool {
	super::first(cx, &[&delete_selection, &join_backward, &select_node_backward])
}

/// Delete: [`delete_selection`], [`join_forward`],
/// [`select_node_forward`].
fn del(cx: &mut Cx<'_>) -> bool {
	super::first(cx, &[&delete_selection, &join_forward, &select_node_forward])
}

/// [`PC_BASE_KEYMAP`]: key names (`ProseMirror`'s syntax, `Mod`
/// being Ctrl) and their commands.
pub const PC_BASE_KEYMAP: &[(&str, Command)] = &[
	("Enter", enter),
	("Mod-Enter", exit_code),
	("Backspace", backspace),
	("Mod-Backspace", backspace),
	("Shift-Backspace", backspace),
	("Delete", del),
	("Mod-Delete", del),
	("Mod-a", select_all),
];

/// [`MAC_BASE_KEYMAP`]: [`PC_BASE_KEYMAP`] (`Mod` being Cmd)
/// plus Emacs-style Ctrl-h/d/a/e and the Alt deletions.
pub const MAC_BASE_KEYMAP: &[(&str, Command)] = &[
	("Ctrl-h", backspace),
	("Alt-Backspace", backspace),
	("Ctrl-d", del),
	("Ctrl-Alt-Backspace", del),
	("Alt-Delete", del),
	("Alt-d", del),
	("Ctrl-a", select_textblock_start),
	("Ctrl-e", select_textblock_end),
	("Enter", enter),
	("Mod-Enter", exit_code),
	("Backspace", backspace),
	("Mod-Backspace", backspace),
	("Shift-Backspace", backspace),
	("Delete", del),
	("Mod-Delete", del),
	("Mod-a", select_all),
];
