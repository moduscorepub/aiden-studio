//! Slices and replacing a range of a document with one (`ProseMirror`'s
//! `replace.ts`).

use super::{fragment::Fragment, node::Node, resolve::ResolvedPos, schema::NodeType};

/// A replacement that does not fit where it goes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplaceError {
	/// The slice is open deeper than the position it goes to.
	#[error("{}", aiden_i18n::tr!("replace.too_deep"))]
	TooDeep,
	/// The two ends' depths do not match the slice's open sides.
	#[error("{}", aiden_i18n::tr!("replace.open_depths"))]
	OpenDepths,
	/// Two nodes that cannot join meet at an open side.
	#[error(
		"{}",
		aiden_i18n::tr!("replace.join", left = format!("{:?}", .0), right = format!("{:?}", .1))
	)]
	Join(NodeType, NodeType),
	/// A node would end up with content its type does not allow.
	#[error("{}", aiden_i18n::tr!("replace.content", node = format!("{:?}", .0)))]
	Content(NodeType),
	/// A node's marks are not a valid set.
	#[error("{}", aiden_i18n::tr!("replace.marks", node = format!("{:?}", .0)))]
	Marks(NodeType),
	/// A gap to remove or fill is not flat.
	#[error("{}", aiden_i18n::tr!("replace.non_flat"))]
	NonFlat,
}

/// A piece cut out of a document: a fragment and how deep each side is
/// open (cut through). An open side's nodes continue the content they are
/// placed next to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slice {
	/// The content.
	pub content:    Fragment,
	/// How deep the start is open.
	pub open_start: usize,
	/// How deep the end is open.
	pub open_end:   usize,
}

impl Slice {
	/// A slice of `content` open `open_start` and `open_end` deep.
	pub const fn new(content: Fragment, open_start: usize, open_end: usize) -> Self {
		Self { content, open_start, open_end }
	}

	/// The empty slice.
	pub const fn empty() -> Self {
		Self { content: Fragment::empty(), open_start: 0, open_end: 0 }
	}

	/// The size it adds where inserted.
	pub fn size(&self) -> usize {
		self.content.size() - self.open_start - self.open_end
	}

	/// The slice with `fragment` inserted at `pos` (relative to the slice's
	/// start); `None` when it does not fit there.
	pub fn insert_at(&self, pos: usize, fragment: &Fragment) -> Option<Self> {
		let content = insert_into(&self.content, pos + self.open_start, fragment, None)?;
		Some(Self::new(content, self.open_start, self.open_end))
	}

	/// The slice without `from..to` (relative to its start).
	///
	/// # Errors
	///
	/// [`ReplaceError::NonFlat`] when the range is not flat.
	pub fn remove_between(&self, from: usize, to: usize) -> Result<Self, ReplaceError> {
		let content = remove_range(&self.content, from + self.open_start, to + self.open_start)?;
		Ok(Self::new(content, self.open_start, self.open_end))
	}

	/// `fragment` as a slice open as deep as it goes on both sides
	/// (stopping at isolating nodes unless `open_isolating`).
	pub fn max_open(fragment: Fragment, open_isolating: bool) -> Self {
		let mut open_start = 0;
		let mut n = fragment.first_child().cloned();
		while let Some(node) =
			n.filter(|n| !n.is_leaf() && (open_isolating || !n.kind().spec().isolating))
		{
			open_start += 1;
			n = node.first_child().cloned();
		}
		let mut open_end = 0;
		let mut n = fragment.last_child().cloned();
		while let Some(node) =
			n.filter(|n| !n.is_leaf() && (open_isolating || !n.kind().spec().isolating))
		{
			open_end += 1;
			n = node.last_child().cloned();
		}
		Self::new(fragment, open_start, open_end)
	}
}

/// `content` without `from..to`.
fn remove_range(content: &Fragment, from: usize, to: usize) -> Result<Fragment, ReplaceError> {
	let (index, offset) = content.find_index(from);
	let child = content.maybe_child(index);
	let (index_to, offset_to) = content.find_index(to);
	if offset == from || child.is_some_and(Node::is_text) {
		if offset_to != to && !content.child(index_to).is_text() {
			return Err(ReplaceError::NonFlat);
		}
		return Ok(content
			.cut(0, from)
			.append(&content.cut(to, content.size())));
	}
	if index != index_to {
		return Err(ReplaceError::NonFlat);
	}
	let child = child.ok_or(ReplaceError::NonFlat)?;
	let inner = remove_range(child.content(), from - offset - 1, to - offset - 1)?;
	Ok(content.replace_child(index, child.copy(inner)))
}

/// `content` with `insert` at `dist`; `None` when `parent` cannot hold it.
fn insert_into(
	content: &Fragment,
	dist: usize,
	insert: &Fragment,
	parent: Option<&Node>,
) -> Option<Fragment> {
	let (index, offset) = content.find_index(dist);
	let child = content.maybe_child(index);
	if offset == dist || child.is_some_and(Node::is_text) {
		if parent.is_some_and(|p| !p.can_replace(index, index, insert, 0, insert.child_count())) {
			return None;
		}
		return Some(
			content
				.cut(0, dist)
				.append(insert)
				.append(&content.cut(dist, content.size())),
		);
	}
	let child = child?;
	let inner = insert_into(child.content(), dist - offset - 1, insert, Some(child))?;
	Some(content.replace_child(index, child.copy(inner)))
}

/// The document `from` and `to` are in, with the range between them
/// replaced by `slice`.
pub fn replace(from: &ResolvedPos, to: &ResolvedPos, slice: &Slice) -> Result<Node, ReplaceError> {
	if slice.open_start > from.depth() {
		return Err(ReplaceError::TooDeep);
	}
	if from.depth() - slice.open_start != to.depth() - slice.open_end {
		return Err(ReplaceError::OpenDepths);
	}
	replace_outer(from, to, slice, 0)
}

/// Rebuilds the ancestor at `depth` with the replacement inside.
fn replace_outer(
	from: &ResolvedPos,
	to: &ResolvedPos,
	slice: &Slice,
	depth: usize,
) -> Result<Node, ReplaceError> {
	let index = from.index(depth);
	let node = from.node(depth);
	if index == to.index(depth) && depth < from.depth() - slice.open_start {
		let inner = replace_outer(from, to, slice, depth + 1)?;
		return Ok(node.copy(node.content().replace_child(index, inner)));
	}
	if slice.content.size() == 0 && slice.content.child_count() == 0 {
		return close(node, replace_two_way(from, to, depth)?);
	}
	if slice.open_start == 0 && slice.open_end == 0 && from.depth() == depth && to.depth() == depth {
		let parent = from.parent();
		let content = parent.content();
		let joined = content
			.cut(0, from.parent_offset())
			.append(&slice.content)
			.append(&content.cut(to.parent_offset(), content.size()));
		return close(parent, joined);
	}
	let (start, end) = prepare_slice_for_replace(slice, from);
	close(node, replace_three_way(from, &start, &end, to, depth)?)
}

/// Fails unless `sub`'s content can join onto `main`.
fn check_join(main: &Node, sub: &Node) -> Result<(), ReplaceError> {
	sub.kind()
		.compatible_content(main.kind())
		.ok_or_else(|| ReplaceError::Join(main.kind(), sub.kind()))
}

/// The node at `depth` of `before`, if `after`'s node there can join it.
fn joinable(before: &ResolvedPos, after: &ResolvedPos, depth: usize) -> Result<Node, ReplaceError> {
	let node = before.node(depth);
	check_join(node, after.node(depth))?;
	Ok(node.clone())
}

/// Pushes `child`, joining it onto a last text node with the same marks.
fn add_node(child: Node, target: &mut Vec<Node>) {
	if let Some(last) = target.last_mut()
		&& child.is_text()
		&& child.same_markup(last)
	{
		*last = last.with_text(&format!("{}{}", last.text_str(), child.text_str()));
		return;
	}
	target.push(child);
}

/// Pushes the children of the node at `depth` between `start` and `end`
/// (either may be `None`: from the start, to the end), cutting partial
/// text.
fn add_range(
	start: Option<&ResolvedPos>,
	end: Option<&ResolvedPos>,
	depth: usize,
	target: &mut Vec<Node>,
) {
	let node = end.or(start).expect("one end").node(depth);
	let mut start_index = 0;
	let end_index = end.map_or_else(|| node.child_count(), |e| e.index(depth));
	if let Some(s) = start {
		start_index = s.index(depth);
		if s.depth() > depth {
			start_index += 1;
		} else if s.text_offset() > 0 {
			add_node(s.node_after().expect("inside text"), target);
			start_index += 1;
		}
	}
	for i in start_index..end_index {
		add_node(node.child(i).clone(), target);
	}
	if let Some(e) = end
		&& e.depth() == depth
		&& e.text_offset() > 0
	{
		add_node(e.node_before().expect("inside text"), target);
	}
}

/// `node` holding `content`, which must be valid for it.
fn close(node: &Node, content: Fragment) -> Result<Node, ReplaceError> {
	node.kind().check_content(&content)?;
	Ok(node.copy(content))
}

/// The content at `depth` with the document's `from`, the slice's
/// `start..end` and the document's `to` stitched together.
fn replace_three_way(
	from: &ResolvedPos,
	start: &ResolvedPos,
	end: &ResolvedPos,
	to: &ResolvedPos,
	depth: usize,
) -> Result<Fragment, ReplaceError> {
	let open_start = if from.depth() > depth {
		Some(joinable(from, start, depth + 1)?)
	} else {
		None
	};
	let open_end = if to.depth() > depth {
		Some(joinable(end, to, depth + 1)?)
	} else {
		None
	};
	let mut content = Vec::new();
	add_range(None, Some(from), depth, &mut content);
	match (&open_start, &open_end) {
		(Some(os), Some(oe)) if start.index(depth) == end.index(depth) => {
			check_join(os, oe)?;
			let inner = replace_three_way(from, start, end, to, depth + 1)?;
			add_node(close(os, inner)?, &mut content);
		},
		_ => {
			if let Some(os) = &open_start {
				add_node(close(os, replace_two_way(from, start, depth + 1)?)?, &mut content);
			}
			add_range(Some(start), Some(end), depth, &mut content);
			if let Some(oe) = &open_end {
				add_node(close(oe, replace_two_way(end, to, depth + 1)?)?, &mut content);
			}
		},
	}
	add_range(Some(to), None, depth, &mut content);
	Ok(Fragment::new(content))
}

/// The content at `depth` with everything between `from` and `to` gone.
fn replace_two_way(
	from: &ResolvedPos,
	to: &ResolvedPos,
	depth: usize,
) -> Result<Fragment, ReplaceError> {
	let mut content = Vec::new();
	add_range(None, Some(from), depth, &mut content);
	if from.depth() > depth {
		let kind = joinable(from, to, depth + 1)?;
		add_node(close(&kind, replace_two_way(from, to, depth + 1)?)?, &mut content);
	}
	add_range(Some(to), None, depth, &mut content);
	Ok(Fragment::new(content))
}

/// The slice wrapped in copies of `along`'s ancestors down to where it
/// goes, resolved at its open start and end.
fn prepare_slice_for_replace(slice: &Slice, along: &ResolvedPos) -> (ResolvedPos, ResolvedPos) {
	let extra = along.depth() - slice.open_start;
	let parent = along.node(extra);
	let mut node = parent.copy(slice.content.clone());
	for i in (0..extra).rev() {
		node = along.node(i).copy(Fragment::from_node(node));
	}
	let start = node.resolve(slice.open_start + extra);
	let end = node.resolve(node.content().size() - slice.open_end - extra);
	(start, end)
}
