//! Steps: atomic, invertible, mappable document changes (`ProseMirror`'s
//! `step.ts`, `replace_step.ts`, `mark_step.ts`, `attr_step.ts`).

use super::map::{Mappable, StepMap};
use crate::edit::model::{Attrs, Fragment, Mark, Node, NodeType, ReplaceError, Slice};

/// Why a step or transform could not apply.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StepError {
	/// The replacement does not fit.
	#[error(transparent)]
	Replace(#[from] ReplaceError),
	/// A structure step would overwrite content between its ends.
	#[error("{}", aiden_i18n::tr!("step.structure"))]
	Structure,
	/// A replace-around step's gap is not a flat range.
	#[error("{}", aiden_i18n::tr!("step.gap_not_flat"))]
	GapNotFlat,
	/// A replace-around step's gap content does not fit its slice.
	#[error("{}", aiden_i18n::tr!("step.gap_does_not_fit"))]
	GapDoesNotFit,
	/// No node at the step's position.
	#[error("{}", aiden_i18n::tr!("step.no_node", position = *.0))]
	NoNode(usize),
	/// A block type change needs a textblock type.
	#[error("{}", aiden_i18n::tr!("step.not_textblock", node = format!("{:?}", .0)))]
	NotTextblock(NodeType),
	/// Wrappers that do not nest validly.
	#[error("{}", aiden_i18n::tr!("step.invalid_wrapper", node = format!("{:?}", .0)))]
	InvalidWrapper(NodeType),
}

/// Replaces `from..to` with `slice`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceStep {
	/// Start of the replaced range.
	pub from:      usize,
	/// End of the replaced range.
	pub to:        usize,
	/// The content inserted.
	pub slice:     Slice,
	/// Fail when the range holds anything but closing and opening tokens
	/// (guards rebased structural steps).
	pub structure: bool,
}

/// Replaces `from..to` with `slice`, moving the content of
/// `gap_from..gap_to` into the slice at `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceAroundStep {
	/// Start of the replaced range.
	pub from:      usize,
	/// End of the replaced range.
	pub to:        usize,
	/// Start of the kept range.
	pub gap_from:  usize,
	/// End of the kept range.
	pub gap_to:    usize,
	/// The content inserted around the gap.
	pub slice:     Slice,
	/// Where in the slice the gap's content goes.
	pub insert:    usize,
	/// See [`ReplaceStep::structure`].
	pub structure: bool,
}

/// An atomic document change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
	/// Replace a range with a slice.
	Replace(ReplaceStep),
	/// Replace a range around a kept gap.
	ReplaceAround(ReplaceAroundStep),
	/// Add `mark` to inline content in `from..to`.
	AddMark {
		/// Start.
		from: usize,
		/// End.
		to:   usize,
		/// The mark.
		mark: Mark,
	},
	/// Remove `mark` from inline content in `from..to`.
	RemoveMark {
		/// Start.
		from: usize,
		/// End.
		to:   usize,
		/// The mark.
		mark: Mark,
	},
	/// Add `mark` to the node at `pos`.
	AddNodeMark {
		/// The node's position.
		pos:  usize,
		/// The mark.
		mark: Mark,
	},
	/// Remove `mark` from the node at `pos`.
	RemoveNodeMark {
		/// The node's position.
		pos:  usize,
		/// The mark.
		mark: Mark,
	},
	/// Set the attributes of the node at `pos` (`ProseMirror`'s `AttrStep`
	/// sets one attribute; attributes here are one typed value).
	Attr {
		/// The node's position.
		pos:   usize,
		/// The new attributes.
		attrs: Attrs,
	},
}

impl Step {
	/// A plain replace step.
	pub const fn replace(from: usize, to: usize, slice: Slice) -> Self {
		Self::Replace(ReplaceStep { from, to, slice, structure: false })
	}

	/// Applies the step to `doc`.
	///
	/// # Errors
	///
	/// [`StepError`] when it does not apply to this document.
	pub fn apply(&self, doc: &Node) -> Result<Node, StepError> {
		match self {
			Self::Replace(s) => {
				if s.structure && content_between(doc, s.from, s.to) {
					return Err(StepError::Structure);
				}
				Ok(doc.replace(s.from, s.to, &s.slice)?)
			},
			Self::ReplaceAround(s) => {
				if s.structure
					&& (content_between(doc, s.from, s.gap_from) || content_between(doc, s.gap_to, s.to))
				{
					return Err(StepError::Structure);
				}
				let gap = doc.slice(s.gap_from, s.gap_to, false);
				if gap.open_start > 0 || gap.open_end > 0 {
					return Err(StepError::GapNotFlat);
				}
				let inserted = s
					.slice
					.insert_at(s.insert, &gap.content)
					.ok_or(StepError::GapDoesNotFit)?;
				Ok(doc.replace(s.from, s.to, &inserted)?)
			},
			Self::AddMark { from, to, mark } => {
				let old = doc.slice(*from, *to, false);
				let rf = doc.resolve(*from);
				let parent = rf.node(rf.shared_depth(*to)).clone();
				let content = map_fragment(
					&old.content,
					&|node, parent| {
						if !node.is_atom() || !parent.kind().allows_mark_type(mark.kind) {
							return node.clone();
						}
						node.mark(mark.add_to_set(node.marks()))
					},
					&parent,
				);
				Ok(doc.replace(*from, *to, &Slice::new(content, old.open_start, old.open_end))?)
			},
			Self::RemoveMark { from, to, mark } => {
				let old = doc.slice(*from, *to, false);
				let content = map_fragment(
					&old.content,
					&|node, _| node.mark(mark.remove_from_set(node.marks())),
					doc,
				);
				Ok(doc.replace(*from, *to, &Slice::new(content, old.open_start, old.open_end))?)
			},
			Self::AddNodeMark { pos, mark } => {
				let node = doc.node_at(*pos).ok_or(StepError::NoNode(*pos))?;
				let marks = mark.add_to_set(node.marks());
				replace_markup(doc, *pos, &node, node.attrs().clone(), marks)
			},
			Self::RemoveNodeMark { pos, mark } => {
				let node = doc.node_at(*pos).ok_or(StepError::NoNode(*pos))?;
				let marks = mark.remove_from_set(node.marks());
				replace_markup(doc, *pos, &node, node.attrs().clone(), marks)
			},
			Self::Attr { pos, attrs } => {
				let node = doc.node_at(*pos).ok_or(StepError::NoNode(*pos))?;
				replace_markup(doc, *pos, &node, attrs.clone(), node.marks().clone())
			},
		}
	}

	/// The map of the positions it changes.
	pub fn get_map(&self) -> StepMap {
		match self {
			Self::Replace(s) => StepMap::new(&[s.from, s.to - s.from, s.slice.size()]),
			Self::ReplaceAround(s) => StepMap::new(&[
				s.from,
				s.gap_from - s.from,
				s.insert,
				s.gap_to,
				s.to - s.gap_to,
				s.slice.size() - s.insert,
			]),
			_ => StepMap::empty(),
		}
	}

	/// The step undoing this one; `doc_before` is the document it applied
	/// to.
	///
	/// # Panics
	///
	/// For an attribute step when `doc_before` has no node at its position
	/// (it did not apply there).
	pub fn invert(&self, doc_before: &Node) -> Self {
		match self {
			Self::Replace(s) => Self::Replace(ReplaceStep {
				from:      s.from,
				to:        s.from + s.slice.size(),
				slice:     doc_before.slice(s.from, s.to, false),
				structure: false,
			}),
			Self::ReplaceAround(s) => {
				let gap = s.gap_to - s.gap_from;
				let slice = doc_before
					.slice(s.from, s.to, false)
					.remove_between(s.gap_from - s.from, s.gap_to - s.from)
					.expect("an applied replace-around step's gap is flat");
				Self::ReplaceAround(ReplaceAroundStep {
					from: s.from,
					to: s.from + s.slice.size() + gap,
					gap_from: s.from + s.insert,
					gap_to: s.from + s.insert + gap,
					slice,
					insert: s.gap_from - s.from,
					structure: s.structure,
				})
			},
			Self::AddMark { from, to, mark } => {
				Self::RemoveMark { from: *from, to: *to, mark: mark.clone() }
			},
			Self::RemoveMark { from, to, mark } => {
				Self::AddMark { from: *from, to: *to, mark: mark.clone() }
			},
			Self::AddNodeMark { pos, mark } => {
				if let Some(node) = doc_before.node_at(*pos) {
					let new_set = mark.add_to_set(node.marks());
					if new_set.len() == node.marks().len() {
						if let Some(old) = node.marks().iter().find(|m| !m.is_in_set(&new_set)) {
							return Self::AddNodeMark { pos: *pos, mark: old.clone() };
						}
						return Self::AddNodeMark { pos: *pos, mark: mark.clone() };
					}
				}
				Self::RemoveNodeMark { pos: *pos, mark: mark.clone() }
			},
			Self::RemoveNodeMark { pos, mark } => match doc_before.node_at(*pos) {
				Some(node) if mark.is_in_set(node.marks()) => {
					Self::AddNodeMark { pos: *pos, mark: mark.clone() }
				},
				_ => self.clone(),
			},
			Self::Attr { pos, .. } => {
				let node = doc_before
					.node_at(*pos)
					.expect("an applied attribute step has its node");
				Self::Attr { pos: *pos, attrs: node.attrs().clone() }
			},
		}
	}

	/// The step with its positions mapped through `mapping`; `None` when
	/// the mapping deleted what it applies to.
	pub fn map<M: Mappable + ?Sized>(&self, mapping: &M) -> Option<Self> {
		match self {
			Self::Replace(s) => {
				let to = mapping.map_result(s.to, -1);
				let from = mapping.map_result(s.from, 1);
				if from.deleted_across() && to.deleted_across() {
					return None;
				}
				Some(Self::Replace(ReplaceStep {
					from:      from.pos,
					to:        from.pos.max(to.pos),
					slice:     s.slice.clone(),
					structure: s.structure,
				}))
			},
			Self::ReplaceAround(s) => {
				let from = mapping.map_result(s.from, 1);
				let to = mapping.map_result(s.to, -1);
				let gap_from = if s.from == s.gap_from {
					from.pos
				} else {
					mapping.map(s.gap_from, -1)
				};
				let gap_to = if s.to == s.gap_to {
					to.pos
				} else {
					mapping.map(s.gap_to, 1)
				};
				if (from.deleted_across() && to.deleted_across())
					|| gap_from < from.pos
					|| gap_to > to.pos
				{
					return None;
				}
				Some(Self::ReplaceAround(ReplaceAroundStep {
					from: from.pos,
					to: to.pos,
					gap_from,
					gap_to,
					slice: s.slice.clone(),
					insert: s.insert,
					structure: s.structure,
				}))
			},
			Self::AddMark { from, to, mark } | Self::RemoveMark { from, to, mark } => {
				let f = mapping.map_result(*from, 1);
				let t = mapping.map_result(*to, -1);
				if (f.deleted() && t.deleted()) || f.pos >= t.pos {
					return None;
				}
				let (from, to, mark) = (f.pos, t.pos, mark.clone());
				Some(if matches!(self, Self::AddMark { .. }) {
					Self::AddMark { from, to, mark }
				} else {
					Self::RemoveMark { from, to, mark }
				})
			},
			Self::AddNodeMark { pos, mark } | Self::RemoveNodeMark { pos, mark } => {
				let p = mapping.map_result(*pos, 1);
				if p.deleted_after() {
					return None;
				}
				let (pos, mark) = (p.pos, mark.clone());
				Some(if matches!(self, Self::AddNodeMark { .. }) {
					Self::AddNodeMark { pos, mark }
				} else {
					Self::RemoveNodeMark { pos, mark }
				})
			},
			Self::Attr { pos, attrs } => {
				let p = mapping.map_result(*pos, 1);
				(!p.deleted_after()).then(|| Self::Attr { pos: p.pos, attrs: attrs.clone() })
			},
		}
	}

	/// This step and `other` (applied right after it) as one step, when
	/// they can merge.
	pub fn merge(&self, other: &Self) -> Option<Self> {
		match (self, other) {
			(Self::Replace(a), Self::Replace(b)) => {
				if a.structure || b.structure {
					return None;
				}
				let empty = a.slice.size() + b.slice.size() == 0;
				if a.from + a.slice.size() == b.from && a.slice.open_end == 0 && b.slice.open_start == 0
				{
					let slice = if empty {
						Slice::empty()
					} else {
						Slice::new(
							a.slice.content.append(&b.slice.content),
							a.slice.open_start,
							b.slice.open_end,
						)
					};
					Some(Self::Replace(ReplaceStep {
						from: a.from,
						to: a.to + (b.to - b.from),
						slice,
						structure: false,
					}))
				} else if b.to == a.from && a.slice.open_start == 0 && b.slice.open_end == 0 {
					let slice = if empty {
						Slice::empty()
					} else {
						Slice::new(
							b.slice.content.append(&a.slice.content),
							b.slice.open_start,
							a.slice.open_end,
						)
					};
					Some(Self::Replace(ReplaceStep { from: b.from, to: a.to, slice, structure: false }))
				} else {
					None
				}
			},
			(
				Self::AddMark { from: f1, to: t1, mark: m1 },
				Self::AddMark { from: f2, to: t2, mark: m2 },
			) if m1 == m2 && f1 <= t2 && t1 >= f2 => {
				Some(Self::AddMark { from: *f1.min(f2), to: *t1.max(t2), mark: m1.clone() })
			},
			(
				Self::RemoveMark { from: f1, to: t1, mark: m1 },
				Self::RemoveMark { from: f2, to: t2, mark: m2 },
			) if m1 == m2 && f1 <= t2 && t1 >= f2 => {
				Some(Self::RemoveMark { from: *f1.min(f2), to: *t1.max(t2), mark: m1.clone() })
			},
			_ => None,
		}
	}
}

/// `doc` with the node at `pos` given new attributes and marks (its
/// content kept by opening the slice's end into it).
fn replace_markup(
	doc: &Node,
	pos: usize,
	node: &Node,
	attrs: Attrs,
	marks: crate::edit::model::MarkSet,
) -> Result<Node, StepError> {
	let updated = Node::new(node.kind(), attrs, Fragment::empty(), marks);
	let open_end = usize::from(!node.is_leaf());
	Ok(doc.replace(pos, pos + 1, &Slice::new(Fragment::from_node(updated), 0, open_end))?)
}

/// `fragment` with every inline descendant passed through `f` (with its
/// parent).
fn map_fragment(fragment: &Fragment, f: &dyn Fn(&Node, &Node) -> Node, parent: &Node) -> Fragment {
	let mapped = fragment
		.iter()
		.map(|child| {
			let mut child = child.clone();
			if child.content().size() > 0 {
				child = child.copy(map_fragment(child.content(), f, &child));
			}
			if child.is_inline() {
				child = f(&child, parent);
			}
			child
		})
		.collect();
	Fragment::from_vec(mapped)
}

/// Whether `from..to` holds anything besides closing then opening tokens.
fn content_between(doc: &Node, from: usize, to: usize) -> bool {
	let rf = doc.resolve(from);
	let mut dist = to - from;
	let mut depth = rf.depth();
	while dist > 0 && depth > 0 && rf.index_after(depth) == rf.node(depth).child_count() {
		depth -= 1;
		dist -= 1;
	}
	if dist > 0 {
		let mut next = rf.node(depth).maybe_child(rf.index_after(depth)).cloned();
		while dist > 0 {
			match next {
				Some(n) if !n.is_leaf() => next = n.first_child().cloned(),
				_ => return true,
			}
			dist -= 1;
		}
	}
	false
}
