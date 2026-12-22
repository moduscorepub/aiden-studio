//! A node's children ([`Fragment`]): shared, immutable, with each child's
//! end offset stored so a position finds its child by binary search.

use std::{fmt, sync::Arc};

use super::node::Node;

/// A child and the offset where it ends in its fragment.
#[derive(Clone)]
struct Kid {
	/// The child.
	node: Node,
	/// The offset after it.
	end:  u32,
}

/// The children of a node: immutable and shared (cloning is a reference
/// count). Edits build new fragments that reuse the unchanged children.
///
/// Adjacent text nodes with the same marks are joined wherever fragments
/// are built from pieces ([`Fragment::from_vec`], [`Fragment::append`]); the
/// model relies on it.
#[derive(Clone, Default)]
pub struct Fragment(Option<Arc<[Kid]>>);

impl Fragment {
	/// The empty fragment.
	pub const fn empty() -> Self {
		Self(None)
	}

	/// A fragment of one node.
	pub fn from_node(node: Node) -> Self {
		let end = node.node_size() as u32;
		Self(Some(Arc::from([Kid { node, end }])))
	}

	/// A fragment of `nodes`, joining adjacent text nodes with the same
	/// marks.
	pub fn from_vec(nodes: Vec<Node>) -> Self {
		let mut joined: Vec<Node> = Vec::with_capacity(nodes.len());
		for node in nodes {
			match joined.last_mut() {
				Some(last) if node.is_text() && last.same_markup(&node) => {
					*last = last.with_text(&format!("{}{}", last.text_str(), node.text_str()));
				},
				_ => joined.push(node),
			}
		}
		Self::new(joined)
	}

	/// A fragment of `nodes` as given (callers keep text joined).
	pub(crate) fn new(nodes: Vec<Node>) -> Self {
		if nodes.is_empty() {
			return Self(None);
		}
		let mut end = 0u32;
		let kids: Arc<[Kid]> = nodes
			.into_iter()
			.map(|node| {
				end += node.node_size() as u32;
				Kid { node, end }
			})
			.collect();
		Self(Some(kids))
	}

	/// The children with their ends.
	fn kids(&self) -> &[Kid] {
		self.0.as_deref().unwrap_or(&[])
	}

	/// The total size of the children.
	pub fn size(&self) -> usize {
		self.kids().last().map_or_default(|k| k.end as usize)
	}

	/// The number of children.
	pub fn child_count(&self) -> usize {
		self.kids().len()
	}

	/// Child `i` (panics out of range).
	pub fn child(&self, i: usize) -> &Node {
		&self.kids()[i].node
	}

	/// Child `i`, if there is one.
	pub fn maybe_child(&self, i: usize) -> Option<&Node> {
		self.kids().get(i).map(|k| &k.node)
	}

	/// The first child.
	pub fn first_child(&self) -> Option<&Node> {
		self.kids().first().map(|k| &k.node)
	}

	/// The last child.
	pub fn last_child(&self) -> Option<&Node> {
		self.kids().last().map(|k| &k.node)
	}

	/// The children in order.
	pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Node> + ExactSizeIterator {
		self.kids().iter().map(|k| &k.node)
	}

	/// The children in order with their start offsets and indices.
	pub fn iter_offsets(&self) -> impl DoubleEndedIterator<Item = (&Node, usize, usize)> {
		self
			.kids()
			.iter()
			.enumerate()
			.map(|(i, k)| (&k.node, k.end as usize - k.node.node_size(), i))
	}

	/// The offset where child `i` starts (`i` may be the child count: the
	/// end).
	pub fn offset(&self, i: usize) -> usize {
		if i == 0 {
			0
		} else {
			self.kids()[i - 1].end as usize
		}
	}

	/// Whether both share storage (one was derived from the other unchanged).
	pub fn ptr_eq(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(Some(a), Some(b)) => Arc::ptr_eq(a, b),
			_ => false,
		}
	}

	/// Calls `f` for every descendant overlapping `from..to` (offsets in
	/// this fragment), with its position (counted from `node_start`), its
	/// parent and its index. `f` returning false skips the node's children.
	pub fn nodes_between<F>(
		&self,
		from: usize,
		to: usize,
		f: &mut F,
		node_start: usize,
		parent: Option<&Node>,
	) where
		F: FnMut(&Node, usize, Option<&Node>, usize) -> bool,
	{
		let kids = self.kids();
		let first = kids.partition_point(|k| k.end as usize <= from);
		for (i, kid) in kids.iter().enumerate().skip(first) {
			let pos = kid.end as usize - kid.node.node_size();
			if pos >= to {
				break;
			}
			let child = &kid.node;
			if f(child, node_start + pos, parent, i) && child.content().size() > 0 {
				let start = pos + 1;
				child.content().nodes_between(
					from.saturating_sub(start),
					child.content().size().min(to.saturating_sub(start)),
					f,
					node_start + start,
					Some(child),
				);
			}
		}
	}

	/// Calls `f` for every descendant (see [`Self::nodes_between`]).
	pub fn descendants<F>(&self, f: &mut F)
	where
		F: FnMut(&Node, usize, Option<&Node>, usize) -> bool,
	{
		self.nodes_between(0, self.size(), f, 0, None);
	}

	/// The text between `from` and `to`: `block_sep` between textblocks
	/// (and text-producing block leaves), `leaf` for inline leaves (`None`:
	/// each type's own leaf text, [`Node::leaf_text`]).
	pub fn text_between(
		&self,
		from: usize,
		to: usize,
		block_sep: Option<&str>,
		leaf: Option<&str>,
	) -> String {
		let mut text = String::new();
		let mut first = true;
		self.nodes_between(
			from,
			to,
			&mut |node, pos, _, _| {
				let piece: &str = if let Some(t) = node.text() {
					let a = from.saturating_sub(pos).min(t.len());
					let b = (to - pos).min(t.len());
					&t[floor(t, a)..floor(t, b)]
				} else if !node.is_leaf() {
					""
				} else {
					leaf.unwrap_or_else(|| node.leaf_text())
				};
				if node.is_block()
					&& (node.is_leaf() && !piece.is_empty() || node.is_textblock())
					&& let Some(sep) = block_sep
				{
					if first {
						first = false;
					} else {
						text.push_str(sep);
					}
				}
				text.push_str(piece);
				true
			},
			0,
			None,
		);
		text
	}

	/// This fragment followed by `other` (adjacent text with the same
	/// marks joins).
	#[must_use]
	pub fn append(&self, other: &Self) -> Self {
		if other.size() == 0 && other.child_count() == 0 {
			return self.clone();
		}
		if self.child_count() == 0 {
			return other.clone();
		}
		let mut nodes: Vec<Node> = self.iter().cloned().collect();
		let mut rest = other.iter();
		if let (Some(last), Some(first)) = (self.last_child(), other.first_child())
			&& last.is_text()
			&& last.same_markup(first)
		{
			let joined = last.with_text(&format!("{}{}", last.text_str(), first.text_str()));
			*nodes.last_mut().expect("non-empty") = joined;
			rest.next();
		}
		nodes.extend(rest.cloned());
		Self::new(nodes)
	}

	/// The part between offsets `from` and `to`, cutting through children.
	#[must_use]
	pub fn cut(&self, from: usize, to: usize) -> Self {
		if from == 0 && to == self.size() {
			return self.clone();
		}
		let mut out = Vec::new();
		if to > from {
			let kids = self.kids();
			let first = kids.partition_point(|k| k.end as usize <= from);
			for kid in &kids[first..] {
				let pos = kid.end as usize - kid.node.node_size();
				if pos >= to {
					break;
				}
				let end = kid.end as usize;
				let mut child = kid.node.clone();
				if pos < from || end > to {
					child = if child.is_text() {
						let len = child.text_str().len();
						child.cut(from.saturating_sub(pos), len.min(to - pos))
					} else {
						let size = child.content().size();
						child.cut(from.saturating_sub(pos + 1), size.min(to.saturating_sub(pos + 1)))
					};
				}
				out.push(child);
			}
		}
		Self::new(out)
	}

	/// Children `from..to`.
	#[must_use]
	pub fn cut_by_index(&self, from: usize, to: usize) -> Self {
		if from == to {
			return Self::empty();
		}
		if from == 0 && to == self.child_count() {
			return self.clone();
		}
		Self::new(self.iter().skip(from).take(to - from).cloned().collect())
	}

	/// The fragment with child `i` replaced by `node`.
	#[must_use]
	pub fn replace_child(&self, i: usize, node: Node) -> Self {
		if self.child(i).ptr_eq(&node) {
			return self.clone();
		}
		let mut nodes: Vec<Node> = self.iter().cloned().collect();
		nodes[i] = node;
		Self::new(nodes)
	}

	/// The fragment with `node` prepended.
	#[must_use]
	pub fn add_to_start(&self, node: Node) -> Self {
		let mut nodes = Vec::with_capacity(self.child_count() + 1);
		nodes.push(node);
		nodes.extend(self.iter().cloned());
		Self::new(nodes)
	}

	/// The fragment with `node` appended.
	#[must_use]
	pub fn add_to_end(&self, node: Node) -> Self {
		let mut nodes: Vec<Node> = self.iter().cloned().collect();
		nodes.push(node);
		Self::new(nodes)
	}

	/// The child holding offset `pos` and the offset where it starts; at a
	/// boundary, the child after it (`index` may be the child count).
	///
	/// # Panics
	///
	/// When `pos` is past the end.
	pub fn find_index(&self, pos: usize) -> (usize, usize) {
		let size = self.size();
		assert!(pos <= size, "position {pos} outside fragment of size {size}");
		if pos == 0 {
			return (0, 0);
		}
		if pos == size {
			return (self.child_count(), size);
		}
		let kids = self.kids();
		// The first child ending at or after `pos`.
		let i = kids.partition_point(|k| (k.end as usize) < pos);
		let end = kids[i].end as usize;
		if end == pos {
			(i + 1, end)
		} else {
			(i, end - kids[i].node.node_size())
		}
	}

	/// The first position (from `pos`) where this and `other` differ;
	/// `None` when they are the same.
	pub fn find_diff_start(&self, other: &Self, mut pos: usize) -> Option<usize> {
		for i in 0.. {
			if i == self.child_count() || i == other.child_count() {
				return (self.child_count() != other.child_count()).then_some(pos);
			}
			let (a, b) = (self.child(i), other.child(i));
			if a.ptr_eq(b) {
				pos += a.node_size();
				continue;
			}
			if !a.same_markup(b) {
				return Some(pos);
			}
			if let (Some(ta), Some(tb)) = (a.text(), b.text())
				&& ta != tb
			{
				let same = ta
					.bytes()
					.zip(tb.bytes())
					.take_while(|(x, y)| x == y)
					.count();
				return Some(pos + floor(ta, same));
			}
			if (a.content().size() > 0 || b.content().size() > 0)
				&& let Some(inner) = a.content().find_diff_start(b.content(), pos + 1)
			{
				return Some(inner);
			}
			pos += a.node_size();
		}
		None
	}

	/// The last positions (from `pos_a` in this, `pos_b` in `other`, going
	/// back) where the two differ; `None` when they are the same.
	pub fn find_diff_end(
		&self,
		other: &Self,
		mut pos_a: usize,
		mut pos_b: usize,
	) -> Option<(usize, usize)> {
		let (mut ia, mut ib) = (self.child_count(), other.child_count());
		loop {
			if ia == 0 || ib == 0 {
				return (ia != ib).then_some((pos_a, pos_b));
			}
			ia -= 1;
			ib -= 1;
			let (a, b) = (self.child(ia), other.child(ib));
			let size = a.node_size();
			if a.ptr_eq(b) {
				pos_a -= size;
				pos_b -= size;
				continue;
			}
			if !a.same_markup(b) {
				return Some((pos_a, pos_b));
			}
			if let (Some(ta), Some(tb)) = (a.text(), b.text())
				&& ta != tb
			{
				let mut same = ta
					.bytes()
					.rev()
					.zip(tb.bytes().rev())
					.take_while(|(x, y)| x == y)
					.count();
				while !ta.is_char_boundary(ta.len() - same) || !tb.is_char_boundary(tb.len() - same) {
					same -= 1;
				}
				return Some((pos_a - same, pos_b - same));
			}
			if (a.content().size() > 0 || b.content().size() > 0)
				&& let Some(inner) = a.content().find_diff_end(b.content(), pos_a - 1, pos_b - 1)
			{
				return Some(inner);
			}
			pos_a -= size;
			pos_b -= size;
		}
	}
}

/// `at` moved back to a character boundary of `s`.
pub const fn floor(s: &str, at: usize) -> usize {
	s.floor_char_boundary(at)
}

impl PartialEq for Fragment {
	fn eq(&self, other: &Self) -> bool {
		self.ptr_eq(other)
			|| (self.child_count() == other.child_count()
				&& self.iter().zip(other.iter()).all(|(a, b)| a == b))
	}
}

impl Eq for Fragment {}

impl fmt::Debug for Fragment {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "<")?;
		self.fmt_inner(f)?;
		write!(f, ">")
	}
}

impl Fragment {
	/// The children separated by commas.
	pub(crate) fn fmt_inner(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		for (i, n) in self.iter().enumerate() {
			if i > 0 {
				write!(f, ", ")?;
			}
			write!(f, "{n:?}")?;
		}
		Ok(())
	}
}
