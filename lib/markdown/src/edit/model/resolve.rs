//! Resolved positions: a position with the path of ancestors down to it.

use std::fmt;

use smallvec::SmallVec;

use super::{mark::MarkSet, node::Node};

/// One level of a resolved position's path.
#[derive(Clone)]
struct Level {
	/// The ancestor at this depth.
	node:  Node,
	/// The index of the child the position is in (or before).
	index: usize,
	/// The position before that child.
	start: usize,
}

/// A position resolved in a document: its ancestors (the document at depth
/// 0 down to the [`parent`](Self::parent) it points into), the index into
/// each, and the offset into the parent.
///
/// Depth arguments count from the document (0); pass `depth() - 1` for
/// `ProseMirror`'s `-1`.
#[derive(Clone)]
pub struct ResolvedPos {
	/// The position.
	pos:           usize,
	/// The path, the document first.
	path:          SmallVec<[Level; 6]>,
	/// The offset into the parent.
	parent_offset: usize,
}

impl ResolvedPos {
	/// Resolves `pos` in `doc`.
	///
	/// # Panics
	///
	/// When `pos` is outside the document's content.
	pub(crate) fn resolve(doc: &Node, pos: usize) -> Self {
		let size = doc.content().size();
		assert!(pos <= size, "position {pos} out of range (document size {size})");
		let mut path = SmallVec::new();
		let mut start = 0;
		let mut parent_offset = pos;
		let mut node = doc.clone();
		loop {
			let (index, offset) = node.content().find_index(parent_offset);
			let rem = parent_offset - offset;
			path.push(Level { node: node.clone(), index, start: start + offset });
			if rem == 0 {
				break;
			}
			let child = node.child(index).clone();
			if child.is_text() {
				break;
			}
			parent_offset = rem - 1;
			start += offset + 1;
			node = child;
		}
		Self { pos, path, parent_offset }
	}

	/// The position.
	pub const fn pos(&self) -> usize {
		self.pos
	}

	/// The offset into the parent.
	pub const fn parent_offset(&self) -> usize {
		self.parent_offset
	}

	/// The parent's depth (0: the document).
	pub fn depth(&self) -> usize {
		self.path.len() - 1
	}

	/// The node the position points into (text is never a parent).
	pub fn parent(&self) -> &Node {
		&self.path[self.path.len() - 1].node
	}

	/// The document.
	pub fn doc(&self) -> &Node {
		&self.path[0].node
	}

	/// The ancestor at `depth`.
	pub fn node(&self, depth: usize) -> &Node {
		&self.path[depth].node
	}

	/// The index into the ancestor at `depth`.
	pub fn index(&self, depth: usize) -> usize {
		self.path[depth].index
	}

	/// The index after the position in the ancestor at `depth`.
	pub fn index_after(&self, depth: usize) -> usize {
		self.index(depth) + usize::from(!(depth == self.depth() && self.text_offset() == 0))
	}

	/// The position where the ancestor at `depth`'s content starts.
	pub fn start(&self, depth: usize) -> usize {
		if depth == 0 {
			0
		} else {
			self.path[depth - 1].start + 1
		}
	}

	/// The position where the ancestor at `depth`'s content ends.
	pub fn end(&self, depth: usize) -> usize {
		self.start(depth) + self.node(depth).content().size()
	}

	/// The position before the ancestor at `depth` (the position itself at
	/// `depth() + 1`).
	///
	/// # Panics
	///
	/// At depth 0: nothing is before the document.
	pub fn before(&self, depth: usize) -> usize {
		assert!(depth > 0, "there is no position before the top-level node");
		if depth == self.depth() + 1 {
			self.pos
		} else {
			self.path[depth - 1].start
		}
	}

	/// The position after the ancestor at `depth` (the position itself at
	/// `depth() + 1`).
	///
	/// # Panics
	///
	/// At depth 0: nothing is after the document.
	pub fn after(&self, depth: usize) -> usize {
		assert!(depth > 0, "there is no position after the top-level node");
		if depth == self.depth() + 1 {
			self.pos
		} else {
			self.path[depth - 1].start + self.path[depth].node.node_size()
		}
	}

	/// The distance into the text node the position is in (0 between nodes).
	pub fn text_offset(&self) -> usize {
		self.pos - self.path[self.path.len() - 1].start
	}

	/// The node after the position (the rest of a text node it is in).
	pub fn node_after(&self) -> Option<Node> {
		let parent = self.parent();
		let index = self.index(self.depth());
		let child = parent.maybe_child(index)?;
		let off = self.text_offset();
		Some(if off > 0 {
			child.cut(off, child.node_size())
		} else {
			child.clone()
		})
	}

	/// The node before the position (the start of a text node it is in).
	pub fn node_before(&self) -> Option<Node> {
		let index = self.index(self.depth());
		let off = self.text_offset();
		if off > 0 {
			return Some(self.parent().child(index).cut(0, off));
		}
		(index > 0).then(|| self.parent().child(index - 1).clone())
	}

	/// The position at child `index` of the ancestor at `depth`.
	pub fn pos_at_index(&self, index: usize, depth: usize) -> usize {
		self.start(depth) + self.node(depth).content().offset(index)
	}

	/// The marks at the position: inside text, its marks; between nodes,
	/// the node before's (else the node after's), less non-inclusive marks
	/// the other side lacks.
	pub fn marks(&self) -> MarkSet {
		let parent = self.parent();
		let index = self.index(self.depth());
		if parent.content().size() == 0 {
			return MarkSet::none();
		}
		if self.text_offset() > 0 {
			return parent.child(index).marks().clone();
		}
		let (mut main, mut other) =
			(index.checked_sub(1).and_then(|i| parent.maybe_child(i)), parent.maybe_child(index));
		if main.is_none() {
			std::mem::swap(&mut main, &mut other);
		}
		let Some(main) = main else {
			return MarkSet::none();
		};
		let mut marks = main.marks().clone();
		for m in main.marks() {
			if !m.kind.spec().inclusive && other.is_none_or(|o| !m.is_in_set(o.marks())) {
				marks = m.remove_from_set(&marks);
			}
		}
		marks
	}

	/// The marks after the position, less non-inclusive ones absent at
	/// `end` (what a deletion from here to `end` keeps); `None` when no
	/// inline node follows.
	pub fn marks_across(&self, end: &Self) -> Option<MarkSet> {
		let after = self.parent().maybe_child(self.index(self.depth()))?;
		if !after.is_inline() {
			return None;
		}
		let next = end.parent().maybe_child(end.index(end.depth()));
		let mut marks = after.marks().clone();
		for m in after.marks() {
			if !m.kind.spec().inclusive && next.is_none_or(|n| !m.is_in_set(n.marks())) {
				marks = m.remove_from_set(&marks);
			}
		}
		Some(marks)
	}

	/// The deepest depth whose ancestor also holds `pos`.
	pub fn shared_depth(&self, pos: usize) -> usize {
		(1..=self.depth())
			.rev()
			.find(|&d| self.start(d) <= pos && self.end(d) >= pos)
			.unwrap_or(0)
	}

	/// The range of blocks around this position and `other` in their
	/// deepest shared ancestor (around the textblock both are in, or the
	/// blocks they are in); `pred` may reject ancestors.
	pub fn block_range(
		&self,
		other: &Self,
		pred: Option<&dyn Fn(&Node) -> bool>,
	) -> Option<NodeRange> {
		if other.pos < self.pos {
			return other.block_range(self, pred);
		}
		let skip = usize::from(self.parent().inline_content() || self.pos == other.pos);
		let top = self.depth().checked_sub(skip)?;
		(0..=top)
			.rev()
			.find(|&d| other.pos <= self.end(d) && pred.is_none_or(|p| p(self.node(d))))
			.map(|d| NodeRange { from: self.clone(), to: other.clone(), depth: d })
	}

	/// Whether `other` has the same parent.
	pub const fn same_parent(&self, other: &Self) -> bool {
		self.pos - self.parent_offset == other.pos - other.parent_offset
	}

	/// The greater of the two.
	pub const fn max<'a>(&'a self, other: &'a Self) -> &'a Self {
		if other.pos > self.pos { other } else { self }
	}

	/// The smaller of the two.
	pub const fn min<'a>(&'a self, other: &'a Self) -> &'a Self {
		if other.pos < self.pos { other } else { self }
	}
}

impl fmt::Debug for ResolvedPos {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		for d in 1..=self.depth() {
			if d > 1 {
				write!(f, "/")?;
			}
			write!(f, "{}_{}", self.node(d).kind().name(), self.index(d - 1))?;
		}
		write!(f, ":{}", self.parent_offset)
	}
}

/// A flat range of content: adjacent children of one node.
#[derive(Clone, Debug)]
pub struct NodeRange {
	/// A position along the start (may be deeper than the range).
	pub from:  ResolvedPos,
	/// A position along the end.
	pub to:    ResolvedPos,
	/// The depth of the node the range is in.
	pub depth: usize,
}

impl NodeRange {
	/// The position at the range's start.
	pub fn start(&self) -> usize {
		self.from.before(self.depth + 1)
	}

	/// The position at the range's end.
	pub fn end(&self) -> usize {
		self.to.after(self.depth + 1)
	}

	/// The node the range is in.
	pub fn parent(&self) -> &Node {
		self.from.node(self.depth)
	}

	/// The index of its first child in the parent.
	pub fn start_index(&self) -> usize {
		self.from.index(self.depth)
	}

	/// The index after its last child.
	pub fn end_index(&self) -> usize {
		self.to.index_after(self.depth)
	}
}
