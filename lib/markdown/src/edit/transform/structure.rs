//! Structural edits: lifting, wrapping, changing block types, splitting
//! and joining, and finding where they apply (`ProseMirror`'s
//! `structure.ts`).

use super::{
	map::Mappable,
	mark::clear_incompatible,
	step::{ReplaceAroundStep, ReplaceStep, Step, StepError},
	transform::{Transform, TypeAttrs},
};
use crate::edit::model::{
	Attrs, Fragment, MarkSet, Node, NodeRange, NodeType, ReplaceError, Slice,
};

/// Whether `node` stays valid with its children cut at `start` and `end`.
fn can_cut(node: &Node, start: usize, end: usize) -> bool {
	let empty = Fragment::empty();
	(start == 0 || node.can_replace(start, node.child_count(), &empty, 0, 0))
		&& (end == node.child_count() || node.can_replace(0, end, &empty, 0, 0))
}

/// The depth `range`'s content can be lifted to (not across isolating
/// nodes); `None` when it cannot.
pub fn lift_target(range: &NodeRange) -> Option<usize> {
	let parent = range.parent();
	let content = parent
		.content()
		.cut_by_index(range.start_index(), range.end_index());
	let (mut before, mut after) = (0, 0);
	let mut depth = range.depth;
	loop {
		let node = range.from.node(depth);
		let index = range.from.index(depth) + before;
		let end_index = range.to.index_after(depth) - after;
		if depth < range.depth
			&& node.can_replace(index, end_index, &content, 0, content.child_count())
		{
			return Some(depth);
		}
		if depth == 0 || node.kind().spec().isolating || !can_cut(node, index, end_index) {
			return None;
		}
		if index > 0 {
			before = 1;
		}
		if end_index < node.child_count() {
			after = 1;
		}
		depth -= 1;
	}
}

/// See [`Transform::lift`].
pub(super) fn lift(tr: &mut Transform, range: &NodeRange, target: usize) -> Result<(), StepError> {
	let (rf, rt, depth) = (&range.from, &range.to, range.depth);
	let gap_start = rf.before(depth + 1);
	let gap_end = rt.after(depth + 1);
	let (mut start, mut end) = (gap_start, gap_end);

	let mut before = Fragment::empty();
	let mut open_start = 0;
	let mut splitting = false;
	for d in (target + 1..=depth).rev() {
		if splitting || rf.index(d) > 0 {
			splitting = true;
			before = Fragment::from_node(rf.node(d).copy(before));
			open_start += 1;
		} else {
			start -= 1;
		}
	}
	let mut after = Fragment::empty();
	let mut open_end = 0;
	let mut splitting = false;
	for d in (target + 1..=depth).rev() {
		if splitting || rt.after(d + 1) < rt.end(d) {
			splitting = true;
			after = Fragment::from_node(rt.node(d).copy(after));
			open_end += 1;
		} else {
			end += 1;
		}
	}
	let insert = before.size() - open_start;
	tr.step(Step::ReplaceAround(ReplaceAroundStep {
		from: start,
		to: end,
		gap_from: gap_start,
		gap_to: gap_end,
		slice: Slice::new(before.append(&after), open_start, open_end),
		insert,
		structure: true,
	}))
}

/// The wrappers (outermost first) that put `range` (or `inner`'s content)
/// into a node of `kind` with `attrs`, adding nodes around and inside it
/// as needed; `None` when no wrapping is valid.
pub fn find_wrapping(
	range: &NodeRange,
	kind: NodeType,
	attrs: Option<Attrs>,
	inner: Option<&NodeRange>,
) -> Option<Vec<TypeAttrs>> {
	let around = find_wrapping_outside(range, kind)?;
	let inside = find_wrapping_inside(inner.unwrap_or(range), kind)?;
	let mut out: Vec<TypeAttrs> = around.into_iter().map(|t| (t, None)).collect();
	out.push((kind, attrs));
	out.extend(inside.into_iter().map(|t| (t, None)));
	Some(out)
}

/// The wrappers needed around a `kind` node in place of `range`.
fn find_wrapping_outside(
	range: &NodeRange,
	kind: NodeType,
) -> Option<smallvec::SmallVec<[NodeType; 4]>> {
	let parent = range.parent();
	let around = parent
		.content_match_at(range.start_index())
		.find_wrapping(kind)?;
	let outer = around.first().copied().unwrap_or(kind);
	parent
		.can_replace_with(range.start_index(), range.end_index(), outer, None)
		.then_some(around)
}

/// The wrappers needed inside a `kind` node around `range`'s content.
fn find_wrapping_inside(
	range: &NodeRange,
	kind: NodeType,
) -> Option<smallvec::SmallVec<[NodeType; 4]>> {
	let parent = range.parent();
	let inner = parent.child(range.start_index());
	let inside = kind.content_match().find_wrapping(inner.kind())?;
	let last = inside.last().copied().unwrap_or(kind);
	let mut m = last.content_match();
	for i in range.start_index()..range.end_index() {
		m = m.match_type(parent.child(i).kind())?;
	}
	m.valid_end().then_some(inside)
}

/// See [`Transform::wrap`].
pub(super) fn wrap(
	tr: &mut Transform,
	range: &NodeRange,
	wrappers: &[TypeAttrs],
) -> Result<(), StepError> {
	let mut content = Fragment::empty();
	for (kind, attrs) in wrappers.iter().rev() {
		if content.size() > 0
			&& !kind
				.content_match()
				.match_fragment(&content, 0, content.child_count())
				.is_some_and(|m| m.valid_end())
		{
			return Err(StepError::InvalidWrapper(*kind));
		}
		content = Fragment::from_node(kind.create(attrs.clone(), content, MarkSet::none()));
	}
	let (start, end) = (range.start(), range.end());
	tr.step(Step::ReplaceAround(ReplaceAroundStep {
		from:      start,
		to:        end,
		gap_from:  start,
		gap_to:    end,
		slice:     Slice::new(content, 0, 0),
		insert:    wrappers.len(),
		structure: true,
	}))
}

/// See [`Transform::set_block_type`].
pub(super) fn set_block_type(
	tr: &mut Transform,
	from: usize,
	to: usize,
	kind: NodeType,
	attrs: &dyn Fn(&Node) -> Option<Attrs>,
) -> Result<(), StepError> {
	if !kind.is_textblock() {
		return Err(StepError::NotTextblock(kind));
	}
	let map_from = tr.steps().len();
	let doc = tr.doc().clone();
	let mut result = Ok(());
	doc.nodes_between(from, to, &mut |node, pos, _, _| {
		if result.is_err() {
			return false;
		}
		let attrs_here = attrs(node);
		if node.is_textblock()
			&& !node.has_markup(kind, attrs_here.as_ref(), None)
			&& can_change_type(tr.doc(), tr.mapping().slice_from(map_from).map(pos, 1), kind)
		{
			result = (|| {
				let at = tr.mapping().slice_from(map_from).map(pos, 1);
				clear_incompatible(tr, at, kind, None, true)?;
				let mapping = tr.mapping().slice_from(map_from);
				let start = mapping.map(pos, 1);
				let end = mapping.map(pos + node.node_size(), 1);
				let wrapper = kind.create(attrs_here, Fragment::empty(), node.marks().clone());
				tr.step(Step::ReplaceAround(ReplaceAroundStep {
					from:      start,
					to:        end,
					gap_from:  start + 1,
					gap_to:    end - 1,
					slice:     Slice::new(Fragment::from_node(wrapper), 0, 0),
					insert:    1,
					structure: true,
				}))
			})();
			return false;
		}
		true
	});
	result
}

/// Whether the node at `pos` may become a `kind`.
fn can_change_type(doc: &Node, pos: usize, kind: NodeType) -> bool {
	let rp = doc.resolve(pos);
	let index = rp.index(rp.depth());
	rp.parent().can_replace_with(index, index + 1, kind, None)
}

/// See [`Transform::set_node_markup`].
pub(super) fn set_node_markup(
	tr: &mut Transform,
	pos: usize,
	kind: Option<NodeType>,
	attrs: Option<Attrs>,
	marks: Option<MarkSet>,
) -> Result<(), StepError> {
	let node = tr.doc().node_at(pos).ok_or(StepError::NoNode(pos))?;
	let kind = kind.unwrap_or_else(|| node.kind());
	let new_node =
		kind.create(attrs, Fragment::empty(), marks.unwrap_or_else(|| node.marks().clone()));
	if node.is_leaf() {
		tr.replace_with(pos, pos + node.node_size(), Fragment::from_node(new_node))?;
		return Ok(());
	}
	if !kind.valid_content(node.content()) {
		return Err(ReplaceError::Content(kind).into());
	}
	tr.step(Step::ReplaceAround(ReplaceAroundStep {
		from:      pos,
		to:        pos + node.node_size(),
		gap_from:  pos + 1,
		gap_to:    pos + node.node_size() - 1,
		slice:     Slice::new(Fragment::from_node(new_node), 0, 0),
		insert:    1,
		structure: true,
	}))
}

/// The type an entry of `types_after` gives, if any.
fn type_at(types_after: Option<&[Option<TypeAttrs>]>, i: usize) -> Option<&TypeAttrs> {
	types_after.and_then(|t| t.get(i)).and_then(Option::as_ref)
}

/// Whether splitting at `pos`, `depth` levels deep (with `types_after`
/// for the split-off nodes, outermost first), leaves valid content.
pub fn can_split(
	doc: &Node,
	pos: usize,
	depth: usize,
	types_after: Option<&[Option<TypeAttrs>]>,
) -> bool {
	let rp = doc.resolve(pos);
	let Some(base) = rp.depth().checked_sub(depth) else {
		return false;
	};
	let empty = Fragment::empty();
	let parent = rp.parent();
	let index = rp.index(rp.depth());
	let inner_type = types_after
		.and_then(<[_]>::last)
		.and_then(Option::as_ref)
		.map_or_else(|| parent.kind(), |t| t.0);
	if parent.kind().spec().isolating
		|| !parent.can_replace(index, parent.child_count(), &empty, 0, 0)
		|| !inner_type.valid_content(&parent.content().cut_by_index(index, parent.child_count()))
	{
		return false;
	}
	let mut i = depth as isize - 2;
	for d in (base + 1..rp.depth()).rev() {
		let node = rp.node(d);
		let index = rp.index(d);
		if node.kind().spec().isolating {
			return false;
		}
		let mut rest = node.content().cut_by_index(index, node.child_count());
		if let Some((t, a)) = type_at(types_after, (i + 1) as usize) {
			rest = rest.replace_child(0, t.create(a.clone(), Fragment::empty(), MarkSet::none()));
		}
		let after = usize::try_from(i)
			.ok()
			.and_then(|i| type_at(types_after, i))
			.map_or_else(|| node.kind(), |t| t.0);
		if !node.can_replace(index + 1, node.child_count(), &empty, 0, 0)
			|| !after.valid_content(&rest)
		{
			return false;
		}
		i -= 1;
	}
	let index = rp.index_after(base);
	let base_type = type_at(types_after, 0).map_or_else(|| rp.node(base + 1).kind(), |t| t.0);
	rp.node(base)
		.can_replace_with(index, index, base_type, None)
}

/// See [`Transform::split`].
pub(super) fn split(
	tr: &mut Transform,
	pos: usize,
	depth: usize,
	types_after: Option<&[Option<TypeAttrs>]>,
) -> Result<(), StepError> {
	let rp = tr.doc().resolve(pos);
	let base = rp.depth().checked_sub(depth).ok_or(ReplaceError::TooDeep)?;
	let mut before = Fragment::empty();
	let mut after = Fragment::empty();
	for (i, d) in (base + 1..=rp.depth()).rev().enumerate() {
		before = Fragment::from_node(rp.node(d).copy(before));
		after = Fragment::from_node(match type_at(types_after, depth - 1 - i) {
			Some((t, a)) => t.create(a.clone(), after, MarkSet::none()),
			None => rp.node(d).copy(after),
		});
	}
	tr.step(Step::Replace(ReplaceStep {
		from:      pos,
		to:        pos,
		slice:     Slice::new(before.append(&after), depth, depth),
		structure: true,
	}))
}

/// Whether the blocks around `pos` can join.
pub fn can_join(doc: &Node, pos: usize) -> bool {
	let rp = doc.resolve(pos);
	let index = rp.index(rp.depth());
	joinable(rp.node_before().as_ref(), rp.node_after().as_ref())
		&& rp
			.parent()
			.can_replace(index, index + 1, &Fragment::empty(), 0, 0)
}

/// Whether `b`'s content can be appended to `a`'s.
fn joinable(a: Option<&Node>, b: Option<&Node>) -> bool {
	let (Some(a), Some(b)) = (a, b) else {
		return false;
	};
	if a.is_leaf() {
		return false;
	}
	let mut m = a.content_match_at(a.child_count());
	for child in b.content().iter() {
		let Some(next) = m.match_type(child.kind()) else {
			return false;
		};
		m = next;
		if !a.kind().allows_marks(child.marks()) {
			return false;
		}
	}
	m.valid_end()
}

/// The position, at `pos` or around an ancestor of it, where a block
/// joins the one before (`dir` < 0) or after; `None` when none can.
pub fn join_point(doc: &Node, pos: usize, dir: i8) -> Option<usize> {
	let rp = doc.resolve(pos);
	let mut pos = pos;
	for d in (0..=rp.depth()).rev() {
		let mut index = rp.index(d);
		let (before, after) = if d == rp.depth() {
			(rp.node_before(), rp.node_after())
		} else if dir > 0 {
			index += 1;
			(Some(rp.node(d + 1).clone()), rp.node(d).maybe_child(index).cloned())
		} else {
			let before = index
				.checked_sub(1)
				.and_then(|i| rp.node(d).maybe_child(i))
				.cloned();
			(before, Some(rp.node(d + 1).clone()))
		};
		if before.as_ref().is_some_and(|b| !b.is_textblock())
			&& joinable(before.as_ref(), after.as_ref())
			&& rp
				.node(d)
				.can_replace(index, index + 1, &Fragment::empty(), 0, 0)
		{
			return Some(pos);
		}
		if d == 0 {
			break;
		}
		pos = if dir < 0 { rp.before(d) } else { rp.after(d) };
	}
	None
}

/// See [`Transform::join`].
pub(super) fn join(tr: &mut Transform, pos: usize, depth: usize) -> Result<(), StepError> {
	let before = tr.doc().resolve(pos - depth);
	let before_type = before.parent().kind();
	let map_from = tr.steps().len();
	if before_type.inline_content() {
		let start = before
			.parent()
			.content_match_at(before.index(before.depth()));
		clear_incompatible(tr, pos + depth - 1, before_type, Some(start), true)?;
	}
	let mapping = tr.mapping().slice_from(map_from);
	let start = mapping.map(pos - depth, 1);
	let end = mapping.map(pos + depth, -1);
	tr.step(Step::Replace(ReplaceStep {
		from:      start,
		to:        end,
		slice:     Slice::empty(),
		structure: true,
	}))
}

/// Where a node of `kind` can be inserted at or near `pos` (moving out of
/// parents `pos` is at the start or end of); `None` when nowhere.
pub fn insert_point(doc: &Node, pos: usize, kind: NodeType) -> Option<usize> {
	let rp = doc.resolve(pos);
	let index = rp.index(rp.depth());
	if rp.parent().can_replace_with(index, index, kind, None) {
		return Some(pos);
	}
	if rp.parent_offset() == 0 {
		for d in (0..rp.depth()).rev() {
			let index = rp.index(d);
			if rp.node(d).can_replace_with(index, index, kind, None) {
				return Some(rp.before(d + 1));
			}
			if index > 0 {
				return None;
			}
		}
	}
	if rp.parent_offset() == rp.parent().content().size() {
		for d in (0..rp.depth()).rev() {
			let index = rp.index_after(d);
			if rp.node(d).can_replace_with(index, index, kind, None) {
				return Some(rp.after(d + 1));
			}
			if index < rp.node(d).child_count() {
				return None;
			}
		}
	}
	None
}

/// Where `slice` can be dropped at or around `pos` (trying parents'
/// nearest boundaries, then wrapping); `None` when nowhere.
pub fn drop_point(doc: &Node, pos: usize, slice: &Slice) -> Option<usize> {
	let rp = doc.resolve(pos);
	if slice.content.size() == 0 {
		return Some(pos);
	}
	let mut content = slice.content.clone();
	for _ in 0..slice.open_start {
		content = content.first_child()?.content().clone();
	}
	let passes = if slice.open_start == 0 && slice.size() > 0 {
		2
	} else {
		1
	};
	for pass in 1..=passes {
		for d in (0..=rp.depth()).rev() {
			let bias: i8 = if d == rp.depth() {
				0
			} else if rp.pos() * 2 <= rp.start(d + 1) + rp.end(d + 1) {
				-1
			} else {
				1
			};
			let insert_pos = rp.index(d) + usize::from(bias > 0);
			let parent = rp.node(d);
			let fits = if pass == 1 {
				parent.can_replace(insert_pos, insert_pos, &content, 0, content.child_count())
			} else {
				content
					.first_child()
					.and_then(|f| parent.content_match_at(insert_pos).find_wrapping(f.kind()))
					.and_then(|w| w.first().copied())
					.is_some_and(|w| parent.can_replace_with(insert_pos, insert_pos, w, None))
			};
			if fits {
				return Some(match bias {
					0 => rp.pos(),
					b if b < 0 => rp.before(d + 1),
					_ => rp.after(d + 1),
				});
			}
		}
	}
	None
}
