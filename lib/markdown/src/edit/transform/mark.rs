//! Adding and removing marks over ranges, and clearing content a new
//! parent type does not allow (`ProseMirror`'s `mark.ts`).

use super::{
	step::{ReplaceStep, Step, StepError},
	transform::Transform,
};
use crate::edit::model::{ContentMatch, Fragment, Mark, MarkType, Node, NodeType, Slice};

/// What [`Transform::remove_mark`] removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkRemoval {
	/// Exactly this mark (type and attributes).
	Mark(Mark),
	/// Every mark of this type.
	Type(MarkType),
	/// Every mark.
	All,
}

/// Adds `mark` to the inline content in `from..to`: steps removing the
/// marks it excludes, then steps adding it, each merged over adjacent
/// nodes.
pub(super) fn add_mark(
	tr: &mut Transform,
	from: usize,
	to: usize,
	mark: &Mark,
) -> Result<(), StepError> {
	let mut removed: Vec<(usize, usize, Mark)> = Vec::new();
	let mut added: Vec<(usize, usize)> = Vec::new();
	let mut removing: Option<usize> = None;
	tr.doc()
		.nodes_between(from, to, &mut |node, pos, parent, _| {
			if !node.is_inline() {
				return true;
			}
			let marks = node.marks();
			if !mark.is_in_set(marks) && parent.is_some_and(|p| p.kind().allows_mark_type(mark.kind)) {
				let start = pos.max(from);
				let end = (pos + node.node_size()).min(to);
				let new_set = mark.add_to_set(marks);
				for m in marks {
					if !m.is_in_set(&new_set) {
						match removing.map(|i| &mut removed[i]) {
							Some(r) if r.1 == start && r.2 == *m => r.1 = end,
							_ => {
								removing = Some(removed.len());
								removed.push((start, end, m.clone()));
							},
						}
					}
				}
				match added.last_mut() {
					Some(a) if a.1 == start => a.1 = end,
					_ => added.push((start, end)),
				}
			}
			true
		});
	for (from, to, mark) in removed {
		tr.step(Step::RemoveMark { from, to, mark })?;
	}
	for (from, to) in added {
		tr.step(Step::AddMark { from, to, mark: mark.clone() })?;
	}
	Ok(())
}

/// Removes `mark` from the inline content in `from..to`, one step per
/// mark and run of adjacent nodes carrying it.
pub(super) fn remove_mark(
	tr: &mut Transform,
	from: usize,
	to: usize,
	mark: &MarkRemoval,
) -> Result<(), StepError> {
	/// A run of nodes carrying `style`, last seen at node number `step`.
	struct Matched {
		/// The mark.
		style: Mark,
		/// Start.
		from:  usize,
		/// End.
		to:    usize,
		/// The node number it was last extended at.
		step:  usize,
	}
	let mut matched: Vec<Matched> = Vec::new();
	let mut step = 0;
	tr.doc().nodes_between(from, to, &mut |node, pos, _, _| {
		if !node.is_inline() {
			return true;
		}
		step += 1;
		let to_remove: Vec<Mark> = match mark {
			MarkRemoval::Type(t) => node
				.marks()
				.iter()
				.filter(|m| m.kind == *t)
				.cloned()
				.collect(),
			MarkRemoval::Mark(m) => {
				if m.is_in_set(node.marks()) {
					vec![m.clone()]
				} else {
					Vec::new()
				}
			},
			MarkRemoval::All => node.marks().iter().cloned().collect(),
		};
		let end = (pos + node.node_size()).min(to);
		for style in to_remove {
			match matched
				.iter_mut()
				.rev()
				.find(|m| m.step == step - 1 && m.style == style)
			{
				Some(found) => {
					found.to = end;
					found.step = step;
				},
				None => matched.push(Matched { style, from: pos.max(from), to: end, step }),
			}
		}
		true
	});
	for m in matched {
		tr.step(Step::RemoveMark { from: m.from, to: m.to, mark: m.style })?;
	}
	Ok(())
}

/// Removes from the node at `pos` the children a `parent` (matching from
/// `start`) would not allow, marks it does not allow and (outside code)
/// line breaks in text, and fills in required content at the end.
pub(super) fn clear_incompatible(
	tr: &mut Transform,
	pos: usize,
	parent: NodeType,
	start: Option<ContentMatch>,
	clear_newlines: bool,
) -> Result<(), StepError> {
	let node: Node = tr.doc().node_at(pos).ok_or(StepError::NoNode(pos))?;
	let mut m = start.unwrap_or_else(|| parent.content_match());
	let mut repl: Vec<Step> = Vec::new();
	let mut cur = pos + 1;
	for child in node.content().iter() {
		let end = cur + child.node_size();
		match m.match_type(child.kind()) {
			None => repl.push(Step::replace(cur, end, Slice::empty())),
			Some(allowed) => {
				m = allowed;
				for mark in child.marks() {
					if !parent.allows_mark_type(mark.kind) {
						tr.step(Step::RemoveMark { from: cur, to: end, mark: mark.clone() })?;
					}
				}
				if clear_newlines
					&& !parent.is_code()
					&& let Some(text) = child.text()
				{
					let mut slice: Option<Slice> = None;
					let bytes = text.as_bytes();
					let mut i = 0;
					while i < bytes.len() {
						let len = match bytes[i] {
							b'\r' if bytes.get(i + 1) == Some(&b'\n') => 2,
							b'\r' | b'\n' => 1,
							_ => 0,
						};
						if len == 0 {
							i += 1;
							continue;
						}
						let s = slice.get_or_insert_with(|| {
							let space = Node::text_node(" ", parent.allowed_marks(child.marks()));
							Slice::new(Fragment::from_node(space), 0, 0)
						});
						repl.push(Step::Replace(ReplaceStep {
							from:      cur + i,
							to:        cur + i + len,
							slice:     s.clone(),
							structure: false,
						}));
						i += len;
					}
				}
			},
		}
		cur = end;
	}
	if !m.valid_end()
		&& let Some(fill) = m.fill_before(&Fragment::empty(), true, 0)
	{
		tr.replace(cur, cur, &Slice::new(fill, 0, 0))?;
	}
	for step in repl.into_iter().rev() {
		tr.step(step)?;
	}
	Ok(())
}
