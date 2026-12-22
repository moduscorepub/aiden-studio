//! Document nodes: immutable, shared, `Node` and its text nodes.

use std::{fmt, sync::Arc};

use super::{
	attrs::Attrs,
	content::ContentMatch,
	fragment::{Fragment, floor},
	mark::{Mark, MarkSet},
	replace::{ReplaceError, Slice, replace},
	resolve::ResolvedPos,
	schema::{MarkType, NodeType},
};

/// A node of a document: a block, an inline node or text. Immutable and
/// shared (cloning is a reference count); an edit makes new nodes along
/// the changed path and reuses every other subtree.
#[derive(Clone)]
pub struct Node(Arc<Data>);

/// What a node holds.
struct Data {
	/// Its type.
	kind:    NodeType,
	/// Its attributes.
	attrs:   Attrs,
	/// Its marks (inline nodes).
	marks:   MarkSet,
	/// Its children (empty for leaves and text).
	content: Fragment,
	/// A text node's text (never empty).
	text:    Option<Arc<str>>,
	/// The Markdown this exact node was parsed from (a textblock's inline
	/// source, without container prefixes): written back verbatim while
	/// the node is unchanged. Edits make new nodes, which have none.
	source:  Option<Arc<str>>,
}

impl Node {
	/// A node of `kind` (no content check; see [`NodeType::create_checked`]).
	pub fn new(kind: NodeType, attrs: Attrs, content: Fragment, marks: MarkSet) -> Self {
		debug_assert!(!kind.is_text(), "text nodes come from Node::text");
		Self(Arc::new(Data { kind, attrs, marks, content, text: None, source: None }))
	}

	/// A text node of `text` (not empty) with `marks`.
	pub fn text_node(text: impl Into<Arc<str>>, marks: MarkSet) -> Self {
		let text = text.into();
		debug_assert!(!text.is_empty(), "empty text nodes are not allowed");
		Self(Arc::new(Data {
			kind: NodeType::Text,
			attrs: Attrs::None,
			marks,
			content: Fragment::empty(),
			text: Some(text),
			source: None,
		}))
	}

	/// Its type.
	pub fn kind(&self) -> NodeType {
		self.0.kind
	}

	/// Its attributes.
	pub fn attrs(&self) -> &Attrs {
		&self.0.attrs
	}

	/// Its marks.
	pub fn marks(&self) -> &MarkSet {
		&self.0.marks
	}

	/// Its children.
	pub fn content(&self) -> &Fragment {
		&self.0.content
	}

	/// A text node's text.
	pub fn text(&self) -> Option<&str> {
		self.0.text.as_deref()
	}

	/// A text node's text (empty for other nodes).
	pub fn text_str(&self) -> &str {
		self.0.text.as_deref().unwrap_or("")
	}

	/// The Markdown this exact node was parsed from (see
	/// [`Node::with_source`]).
	pub fn source(&self) -> Option<&Arc<str>> {
		self.0.source.as_ref()
	}

	/// This node remembering `source`, the inline Markdown it was parsed
	/// from (the writer reuses it while the node is unchanged).
	#[must_use]
	pub fn with_source(self, source: Arc<str>) -> Self {
		let d = &self.0;
		Self(Arc::new(Data {
			kind:    d.kind,
			attrs:   d.attrs.clone(),
			marks:   d.marks.clone(),
			content: d.content.clone(),
			text:    d.text.clone(),
			source:  Some(source),
		}))
	}

	/// Whether both are the same node (not just equal).
	pub fn ptr_eq(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.0, &other.0)
	}

	/// Its size in positions: a text's length, 1 for other leaves, its
	/// content's size plus 2 otherwise.
	pub fn node_size(&self) -> usize {
		match &self.0.text {
			Some(t) => t.len(),
			None if self.is_leaf() => 1,
			None => self.0.content.size() + 2,
		}
	}

	/// The number of children.
	pub fn child_count(&self) -> usize {
		self.0.content.child_count()
	}

	/// Child `i` (panics out of range).
	pub fn child(&self, i: usize) -> &Self {
		self.0.content.child(i)
	}

	/// Child `i`, if any.
	pub fn maybe_child(&self, i: usize) -> Option<&Self> {
		self.0.content.maybe_child(i)
	}

	/// The first child.
	pub fn first_child(&self) -> Option<&Self> {
		self.0.content.first_child()
	}

	/// The last child.
	pub fn last_child(&self) -> Option<&Self> {
		self.0.content.last_child()
	}

	/// Calls `f` for every descendant overlapping `from..to` (offsets into
	/// this node's content) with its position, parent and index; `f`
	/// returning false skips the node's children.
	pub fn nodes_between<F>(&self, from: usize, to: usize, f: &mut F)
	where
		F: FnMut(&Self, usize, Option<&Self>, usize) -> bool,
	{
		self.0.content.nodes_between(from, to, f, 0, Some(self));
	}

	/// Calls `f` for every descendant (see [`Self::nodes_between`]).
	pub fn descendants<F>(&self, f: &mut F)
	where
		F: FnMut(&Self, usize, Option<&Self>, usize) -> bool,
	{
		self.nodes_between(0, self.0.content.size(), f);
	}

	/// The text a leaf contributes to [`Self::text_between`] (a hard break
	/// is a line ending; other leaves none).
	pub fn leaf_text(&self) -> &'static str {
		match self.0.kind {
			NodeType::HardBreak => "\n",
			_ => "",
		}
	}

	/// All its text (see [`Fragment::text_between`]).
	pub fn text_content(&self) -> String {
		match &self.0.text {
			Some(t) => t.to_string(),
			None => self
				.0
				.content
				.text_between(0, self.0.content.size(), Some(""), None),
		}
	}

	/// The text between `from` and `to` (see [`Fragment::text_between`]).
	pub fn text_between(
		&self,
		from: usize,
		to: usize,
		block_sep: Option<&str>,
		leaf: Option<&str>,
	) -> String {
		match &self.0.text {
			Some(t) => t[floor(t, from)..floor(t, to)].to_owned(),
			None => self.0.content.text_between(from, to, block_sep, leaf),
		}
	}

	/// Whether both have the same type, attributes and marks.
	pub fn same_markup(&self, other: &Self) -> bool {
		self.has_markup(other.kind(), Some(other.attrs()), Some(other.marks()))
	}

	/// Whether it has type `kind`, attributes `attrs` (`None`: the type's
	/// defaults) and marks `marks` (`None`: none).
	pub fn has_markup(
		&self,
		kind: NodeType,
		attrs: Option<&Attrs>,
		marks: Option<&MarkSet>,
	) -> bool {
		self.0.kind == kind
			&& match attrs {
				Some(a) => self.0.attrs == *a,
				None => self.0.attrs == Attrs::default_for(kind),
			}
			&& match marks {
				Some(m) => self.0.marks.same(m),
				None => self.0.marks.is_empty(),
			}
	}

	/// The same markup holding `content` (this node when it already does).
	#[must_use]
	pub fn copy(&self, content: Fragment) -> Self {
		if content.ptr_eq(&self.0.content) {
			return self.clone();
		}
		Self::new(self.0.kind, self.0.attrs.clone(), content, self.0.marks.clone())
	}

	/// This node with `marks` instead of its own.
	#[must_use]
	pub fn mark(&self, marks: MarkSet) -> Self {
		if marks.same(&self.0.marks) {
			return self.clone();
		}
		let d = &self.0;
		Self(Arc::new(Data {
			kind: d.kind,
			attrs: d.attrs.clone(),
			marks,
			content: d.content.clone(),
			text: d.text.clone(),
			source: None,
		}))
	}

	/// This text node with `text` instead.
	#[must_use]
	pub fn with_text(&self, text: &str) -> Self {
		if self.text() == Some(text) {
			return self.clone();
		}
		Self::text_node(text, self.0.marks.clone())
	}

	/// The node with only the content between `from` and `to` (offsets in
	/// its content, or bytes of a text node's text).
	#[must_use]
	pub fn cut(&self, from: usize, to: usize) -> Self {
		if let Some(t) = &self.0.text {
			if from == 0 && to == t.len() {
				return self.clone();
			}
			return self.with_text(&t[floor(t, from)..floor(t, to)]);
		}
		if from == 0 && to == self.0.content.size() {
			return self.clone();
		}
		self.copy(self.0.content.cut(from, to))
	}

	/// The part between `from` and `to` as a slice: open as deep as the
	/// positions go below their shared ancestor (or below the root with
	/// `include_parents`).
	pub fn slice(&self, from: usize, to: usize, include_parents: bool) -> Slice {
		if from == to {
			return Slice::empty();
		}
		let rf = self.resolve(from);
		let rt = self.resolve(to);
		let depth = if include_parents {
			0
		} else {
			rf.shared_depth(to)
		};
		let start = rf.start(depth);
		let node = rf.node(depth);
		let content = node.content().cut(rf.pos() - start, rt.pos() - start);
		Slice::new(content, rf.depth() - depth, rt.depth() - depth)
	}

	/// The document with `from..to` replaced by `slice`, whose open sides
	/// must fit the content around the positions.
	///
	/// # Errors
	///
	/// [`ReplaceError`] when the slice does not fit.
	pub fn replace(&self, from: usize, to: usize, slice: &Slice) -> Result<Self, ReplaceError> {
		replace(&self.resolve(from), &self.resolve(to), slice)
	}

	/// The node directly after position `pos` (inside this node's content).
	pub fn node_at(&self, mut pos: usize) -> Option<Self> {
		let mut node = self.clone();
		loop {
			let (index, offset) = node.content().find_index(pos);
			let child = node.maybe_child(index)?.clone();
			if offset == pos || child.is_text() {
				return Some(child);
			}
			pos -= offset + 1;
			node = child;
		}
	}

	/// The child after offset `pos`, its index and its offset.
	pub fn child_after(&self, pos: usize) -> (Option<&Self>, usize, usize) {
		let (index, offset) = self.0.content.find_index(pos);
		(self.maybe_child(index), index, offset)
	}

	/// The child before offset `pos`, its index and its offset.
	pub fn child_before(&self, pos: usize) -> (Option<&Self>, usize, usize) {
		if pos == 0 {
			return (None, 0, 0);
		}
		let (index, offset) = self.0.content.find_index(pos);
		if offset < pos {
			return (Some(self.child(index)), index, offset);
		}
		let node = self.child(index - 1);
		(Some(node), index - 1, offset - node.node_size())
	}

	/// Position `pos` in this document resolved to its context.
	///
	/// # Panics
	///
	/// When `pos` is outside the document.
	pub fn resolve(&self, pos: usize) -> ResolvedPos {
		ResolvedPos::resolve(self, pos)
	}

	/// Whether a mark of type `kind` occurs between `from` and `to`.
	pub fn range_has_mark(&self, from: usize, to: usize, kind: MarkType) -> bool {
		let mut found = false;
		if to > from {
			self.nodes_between(from, to, &mut |n, _, _, _| {
				if n.marks().has(kind) {
					found = true;
				}
				!found
			});
		}
		found
	}

	/// Whether `mark` (type and attributes) occurs between `from` and `to`.
	pub fn range_has_exact_mark(&self, from: usize, to: usize, mark: &Mark) -> bool {
		let mut found = false;
		if to > from {
			self.nodes_between(from, to, &mut |n, _, _, _| {
				if mark.is_in_set(n.marks()) {
					found = true;
				}
				!found
			});
		}
		found
	}

	/// A block.
	pub fn is_block(&self) -> bool {
		self.0.kind.is_block()
	}

	/// A block holding inline content.
	pub fn is_textblock(&self) -> bool {
		self.0.kind.is_textblock()
	}

	/// Holds inline content.
	pub fn inline_content(&self) -> bool {
		self.0.kind.inline_content()
	}

	/// An inline node.
	pub fn is_inline(&self) -> bool {
		self.0.kind.is_inline()
	}

	/// A text node.
	pub fn is_text(&self) -> bool {
		self.0.text.is_some()
	}

	/// Holds no content.
	pub fn is_leaf(&self) -> bool {
		self.0.kind.is_leaf()
	}

	/// Edited as a unit.
	pub fn is_atom(&self) -> bool {
		self.0.kind.is_atom()
	}

	/// The content automaton's state after its first `index` children.
	///
	/// # Panics
	///
	/// When its content is invalid (a model bug).
	pub fn content_match_at(&self, index: usize) -> ContentMatch {
		self
			.0
			.kind
			.content_match()
			.match_fragment(&self.0.content, 0, index)
			.unwrap_or_else(|| panic!("invalid content in {:?}", self.0.kind))
	}

	/// Whether replacing children `from..to` with `replacement`'s children
	/// `start..end` leaves valid content.
	pub fn can_replace(
		&self,
		from: usize,
		to: usize,
		replacement: &Fragment,
		start: usize,
		end: usize,
	) -> bool {
		let Some(one) = self
			.content_match_at(from)
			.match_fragment(replacement, start, end)
		else {
			return false;
		};
		let Some(two) = one.match_fragment(&self.0.content, to, self.child_count()) else {
			return false;
		};
		two.valid_end()
			&& (start..end).all(|i| self.0.kind.allows_marks(replacement.child(i).marks()))
	}

	/// Whether replacing children `from..to` with a node of `kind` (with
	/// `marks`) leaves valid content.
	pub fn can_replace_with(
		&self,
		from: usize,
		to: usize,
		kind: NodeType,
		marks: Option<&MarkSet>,
	) -> bool {
		if marks.is_some_and(|m| !self.0.kind.allows_marks(m)) {
			return false;
		}
		self
			.content_match_at(from)
			.match_type(kind)
			.and_then(|m| m.match_fragment(&self.0.content, to, self.child_count()))
			.is_some_and(ContentMatch::valid_end)
	}

	/// Whether `other`'s content could be appended to this node's (an
	/// empty `other` needs a type compatible with this one).
	pub fn can_append(&self, other: &Self) -> bool {
		if other.content().size() > 0 {
			let n = self.child_count();
			self.can_replace(n, n, other.content(), 0, other.child_count())
		} else {
			self.0.kind.compatible_content(other.kind())
		}
	}

	/// Checks that this node and its descendants follow the schema.
	///
	/// # Errors
	///
	/// [`ReplaceError::Content`] at the first invalid node,
	/// [`ReplaceError::Marks`] for a mark set that is not sorted or holds
	/// exclusive marks.
	pub fn check(&self) -> Result<(), ReplaceError> {
		self.0.kind.check_content(&self.0.content)?;
		let rebuilt = MarkSet::from_marks(self.0.marks.iter().cloned());
		if !rebuilt.same(&self.0.marks) {
			return Err(ReplaceError::Marks(self.0.kind));
		}
		self.0.content.iter().try_for_each(Self::check)
	}
}

impl PartialEq for Node {
	fn eq(&self, other: &Self) -> bool {
		self.ptr_eq(other)
			|| (self.same_markup(other)
				&& self.0.text == other.0.text
				&& self.0.content == other.0.content)
	}
}

impl Eq for Node {}

impl fmt::Debug for Node {
	/// `ProseMirror`'s notation: `paragraph("a", strong("b"))`.
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		for m in &self.0.marks {
			write!(f, "{}(", m.kind.name())?;
		}
		if let Some(t) = &self.0.text {
			write!(f, "{t:?}")?;
		} else {
			write!(f, "{}", self.0.kind.name())?;
			if self.0.content.size() > 0 {
				write!(f, "(")?;
				self.0.content.fmt_inner(f)?;
				write!(f, ")")?;
			}
		}
		for _ in &self.0.marks {
			write!(f, ")")?;
		}
		Ok(())
	}
}

impl NodeType {
	/// A node of this type (`attrs` `None`: the defaults), unchecked.
	pub fn create(self, attrs: Option<Attrs>, content: Fragment, marks: MarkSet) -> Node {
		Node::new(self, attrs.unwrap_or_else(|| Attrs::default_for(self)), content, marks)
	}

	/// A node of this type whose content is checked.
	///
	/// # Errors
	///
	/// [`ReplaceError::Content`] when `content` is not valid for the type.
	pub fn create_checked(
		self,
		attrs: Option<Attrs>,
		content: Fragment,
		marks: MarkSet,
	) -> Result<Node, ReplaceError> {
		self.check_content(&content)?;
		Ok(self.create(attrs, content, marks))
	}

	/// A node of this type holding `content`, with whatever must come
	/// before and after it to be valid added; `None` when nothing can.
	pub fn create_and_fill(
		self,
		attrs: Option<Attrs>,
		content: Fragment,
		marks: MarkSet,
	) -> Option<Node> {
		let start = self.content_match();
		let content = if content.size() > 0 || content.child_count() > 0 {
			start.fill_before(&content, false, 0)?.append(&content)
		} else {
			content
		};
		let after = start
			.match_fragment(&content, 0, content.child_count())?
			.fill_before(&Fragment::empty(), true, 0)?;
		Some(self.create(attrs, content.append(&after), marks))
	}

	/// Whether `content` is valid for this type (children and their marks).
	pub fn valid_content(self, content: &Fragment) -> bool {
		self
			.content_match()
			.match_fragment(content, 0, content.child_count())
			.is_some_and(ContentMatch::valid_end)
			&& content.iter().all(|c| self.allows_marks(c.marks()))
	}

	/// Checks that `content` is valid for this type.
	///
	/// # Errors
	///
	/// [`ReplaceError::Content`] when it is not.
	pub fn check_content(self, content: &Fragment) -> Result<(), ReplaceError> {
		self
			.valid_content(content)
			.ok_or(ReplaceError::Content(self))
	}
}
