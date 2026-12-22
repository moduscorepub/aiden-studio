//! Fitting a slice into a gap of a document, and the range-level replace
//! and delete operations built on it (`ProseMirror`'s `replace.ts`).

use smallvec::SmallVec;

use super::{
	step::{ReplaceAroundStep, Step, StepError},
	structure::insert_point,
	transform::Transform,
};
use crate::edit::model::{
	Attrs, ContentMatch, Fragment, MarkSet, Node, NodeType, ResolvedPos, Slice,
};

/// A step inserting `slice` over `from..to`, with the slice's content
/// fitted to the document (wrapping, closing or dropping nodes as needed);
/// `None` when nothing meaningful fits or it would change nothing.
pub fn replace_step(doc: &Node, from: usize, to: usize, slice: &Slice) -> Option<Step> {
	if from == to && slice.size() == 0 {
		return None;
	}
	let rf = doc.resolve(from);
	let rt = doc.resolve(to);
	if fits_trivially(&rf, &rt, slice) {
		return Some(Step::replace(from, to, slice.clone()));
	}
	Fitter::new(rf, rt, slice.clone()).fit()
}

/// Whether `slice` fits between the positions as is.
fn fits_trivially(rf: &ResolvedPos, rt: &ResolvedPos, slice: &Slice) -> bool {
	slice.open_start == 0
		&& slice.open_end == 0
		&& rf.start(rf.depth()) == rt.start(rt.depth())
		&& rf.parent().can_replace(
			rf.index(rf.depth()),
			rt.index(rt.depth()),
			&slice.content,
			0,
			slice.content.child_count(),
		)
}

/// Where some of the unplaced content can go.
struct Fittable {
	/// The depth in the unplaced slice the content comes from.
	slice_depth:    usize,
	/// The frontier depth it goes to.
	frontier_depth: usize,
	/// The slice node holding it (none at the slice's top).
	parent:         Option<Node>,
	/// Nodes to insert before it.
	inject:         Option<Fragment>,
	/// Wrappers to open around it.
	wrap:           Option<SmallVec<[NodeType; 4]>>,
}

/// One open node along the placed content's end.
#[derive(Clone, Copy)]
struct Frontier {
	/// Its type.
	kind: NodeType,
	/// The content match after what was placed in it.
	m:    ContentMatch,
}

/// Where [`Fitter::close`] can close the frontier to meet `$to`.
struct CloseLevel {
	/// The frontier depth.
	depth: usize,
	/// Nodes to add there first.
	fit:   Fragment,
	/// The end position to close to.
	mv:    ResolvedPos,
}

/// Places a slice's content into the gap between two positions: content
/// open on the left is placed piece by piece along a frontier that starts
/// at `$from`, then the frontier is closed to meet `$to`.
struct Fitter {
	/// The gap's start.
	from:     ResolvedPos,
	/// The gap's end.
	to:       ResolvedPos,
	/// What remains to place.
	unplaced: Slice,
	/// The open nodes along the placed content's end.
	frontier: Vec<Frontier>,
	/// The placed content (open at the start as deep as `$from`).
	placed:   Fragment,
}

impl Fitter {
	/// A fitter of `unplaced` into `from..to`.
	fn new(from: ResolvedPos, to: ResolvedPos, unplaced: Slice) -> Self {
		let frontier = (0..=from.depth())
			.map(|i| {
				let node = from.node(i);
				Frontier { kind: node.kind(), m: node.content_match_at(from.index_after(i)) }
			})
			.collect();
		let mut placed = Fragment::empty();
		for i in (1..=from.depth()).rev() {
			placed = Fragment::from_node(from.node(i).copy(placed));
		}
		Self { from, to, unplaced, frontier, placed }
	}

	/// The frontier's depth.
	const fn depth(&self) -> usize {
		self.frontier.len() - 1
	}

	/// Places everything and builds the step.
	fn fit(mut self) -> Option<Step> {
		while self.unplaced.size() > 0 {
			if let Some(fit) = self.find_fittable() {
				self.place_nodes(fit)?;
			} else if !self.open_more() {
				self.drop_node();
			}
		}
		let move_inline = self.must_move_inline();
		let placed_size = self.placed.size() - self.depth() - self.from.depth();
		let target = match move_inline {
			Some(p) => self.from.doc().resolve(p),
			None => self.to.clone(),
		};
		let rt = self.close(target)?;
		let mut content = self.placed.clone();
		let (mut open_start, mut open_end) = (self.from.depth(), rt.depth());
		while open_start > 0 && open_end > 0 && content.child_count() == 1 {
			content = content.first_child()?.content().clone();
			open_start -= 1;
			open_end -= 1;
		}
		let slice = Slice::new(content, open_start, open_end);
		if let Some(mv) = move_inline {
			return Some(Step::ReplaceAround(ReplaceAroundStep {
				from: self.from.pos(),
				to: mv,
				gap_from: self.to.pos(),
				gap_to: self.to.end(self.to.depth()),
				slice,
				insert: placed_size,
				structure: false,
			}));
		}
		(slice.size() > 0 || self.from.pos() != self.to.pos())
			.then(|| Step::replace(self.from.pos(), rt.pos(), slice))
	}

	/// A place on the unplaced slice's start spine with content that fits
	/// somewhere on the frontier.
	fn find_fittable(&self) -> Option<Fittable> {
		let mut start_depth = self.unplaced.open_start;
		let mut cur = self.unplaced.content.clone();
		let mut open_end = self.unplaced.open_end;
		for d in 0..start_depth {
			let node = cur.first_child()?.clone();
			if cur.child_count() > 1 {
				open_end = 0;
			}
			if node.kind().spec().isolating && open_end <= d {
				start_depth = d;
				break;
			}
			cur = node.content().clone();
		}
		// Wrapping (pass 2) only after no place without it was found.
		for pass in 1..=2 {
			let top = if pass == 1 {
				start_depth
			} else {
				self.unplaced.open_start
			};
			for slice_depth in (0..=top).rev() {
				let (fragment, parent) = if slice_depth > 0 {
					let parent = content_at(&self.unplaced.content, slice_depth - 1)
						.first_child()?
						.clone();
					(parent.content().clone(), Some(parent))
				} else {
					(self.unplaced.content.clone(), None)
				};
				let first = fragment.first_child();
				for frontier_depth in (0..=self.depth()).rev() {
					let Frontier { kind, m } = self.frontier[frontier_depth];
					if pass == 1 {
						let found = match first {
							Some(first) => {
								if m.match_type(first.kind()).is_some() {
									Some(None)
								} else {
									m.fill_before(&Fragment::from_node(first.clone()), false, 0)
										.map(Some)
								}
							},
							None => parent
								.as_ref()
								.is_some_and(|p| kind.compatible_content(p.kind()))
								.then_some(None),
						};
						if let Some(inject) = found {
							return Some(Fittable {
								slice_depth,
								frontier_depth,
								parent,
								inject,
								wrap: None,
							});
						}
					} else if let Some(first) = first
						&& let Some(wrap) = m.find_wrapping(first.kind())
					{
						return Some(Fittable {
							slice_depth,
							frontier_depth,
							parent,
							inject: None,
							wrap: Some(wrap),
						});
					}
					if parent
						.as_ref()
						.is_some_and(|p| m.match_type(p.kind()).is_some())
					{
						break;
					}
				}
			}
		}
		None
	}

	/// Opens the unplaced slice one level deeper; false when it cannot.
	fn open_more(&mut self) -> bool {
		let Slice { content, open_start, open_end } = &self.unplaced;
		let inner = content_at(content, *open_start);
		match inner.first_child() {
			Some(first) if !first.is_leaf() => {},
			_ => return false,
		}
		let end = if inner.size() + open_start >= content.size() - open_end {
			open_start + 1
		} else {
			0
		};
		self.unplaced = Slice::new(content.clone(), open_start + 1, (*open_end).max(end));
		true
	}

	/// Drops the first node of the unplaced slice at its open depth.
	fn drop_node(&mut self) {
		let Slice { content, open_start, open_end } = &self.unplaced;
		let (open_start, open_end) = (*open_start, *open_end);
		let inner = content_at(content, open_start);
		self.unplaced = if inner.child_count() <= 1 && open_start > 0 {
			let open_at_end = content.size() - open_start <= open_start + inner.size();
			Slice::new(
				drop_from_fragment(content, open_start - 1, 1),
				open_start - 1,
				if open_at_end {
					open_start - 1
				} else {
					open_end
				},
			)
		} else {
			Slice::new(drop_from_fragment(content, open_start, 1), open_start, open_end)
		};
	}

	/// Moves content from the unplaced slice to the frontier.
	fn place_nodes(&mut self, fit: Fittable) -> Option<()> {
		let Fittable { slice_depth, frontier_depth, parent, inject, wrap } = fit;
		while self.depth() > frontier_depth {
			self.close_frontier_node()?;
		}
		if let Some(wrap) = wrap {
			for t in wrap {
				self.open_frontier_node(t, None, None)?;
			}
		}
		let slice = self.unplaced.clone();
		let fragment = parent
			.as_ref()
			.map_or_else(|| slice.content.clone(), |p| p.content().clone());
		let open_start = slice.open_start - slice_depth;
		let mut taken = 0;
		let mut add = Vec::new();
		let Frontier { kind, mut m } = self.frontier[frontier_depth];
		if let Some(inject) = inject {
			add.extend(inject.iter().cloned());
			m = m.match_fragment(&inject, 0, inject.child_count())?;
		}
		// Open nodes at the fragment's end: 0 the parent only, negative none.
		let mut open_end_count = (fragment.size() + slice_depth) as isize
			- (slice.content.size() - slice.open_end) as isize;
		while taken < fragment.child_count() {
			let next = fragment.child(taken);
			let Some(matches) = m.match_type(next.kind()) else {
				break;
			};
			taken += 1;
			// Drop empty open nodes.
			if taken > 1 || open_start == 0 || next.content().size() > 0 {
				m = matches;
				let start = if taken == 1 { open_start as isize } else { 0 };
				let end = if taken == fragment.child_count() {
					open_end_count
				} else {
					-1
				};
				add.push(close_node_start(&next.mark(kind.allowed_marks(next.marks())), start, end)?);
			}
		}
		let to_end = taken == fragment.child_count();
		if !to_end {
			open_end_count = -1;
		}
		self.placed = add_to_fragment(&self.placed, frontier_depth, &Fragment::from_vec(add));
		self.frontier[frontier_depth].m = m;
		// A fully moved, closed node of the frontier's type closes it.
		if to_end
			&& open_end_count < 0
			&& parent
				.as_ref()
				.is_some_and(|p| p.kind() == self.frontier[self.depth()].kind)
			&& self.frontier.len() > 1
		{
			self.close_frontier_node()?;
		}
		let mut cur = fragment;
		for _ in 0..open_end_count.max(0) {
			let node = cur.last_child()?.clone();
			self
				.frontier
				.push(Frontier { kind: node.kind(), m: node.content_match_at(node.child_count()) });
			cur = node.content().clone();
		}
		self.unplaced = if !to_end {
			Slice::new(
				drop_from_fragment(&slice.content, slice_depth, taken),
				slice.open_start,
				slice.open_end,
			)
		} else if slice_depth == 0 {
			Slice::empty()
		} else {
			Slice::new(
				drop_from_fragment(&slice.content, slice_depth - 1, 1),
				slice_depth - 1,
				if open_end_count < 0 {
					slice.open_end
				} else {
					slice_depth - 1
				},
			)
		};
		Some(())
	}

	/// With inline content right after both the frontier and `$to`, the
	/// end of `$to`'s textblock to fit to (the step then pulls that content
	/// in with a replace-around).
	fn must_move_inline(&self) -> Option<usize> {
		if !self.to.parent().is_textblock() {
			return None;
		}
		let top = self.frontier[self.depth()];
		if !top.kind.is_textblock()
			|| content_after_fits(&self.to, self.to.depth(), top.kind, top.m, false).is_none()
			|| (self.to.depth() == self.depth()
				&& self
					.find_close_level(&self.to)
					.is_some_and(|l| l.depth == self.depth()))
		{
			return None;
		}
		let mut depth = self.to.depth();
		let mut after = self.to.after(depth);
		while depth > 1 {
			depth -= 1;
			if after != self.to.end(depth) {
				break;
			}
			after += 1;
		}
		Some(after)
	}

	/// The deepest frontier level that can close to meet `to`.
	fn find_close_level(&self, to: &ResolvedPos) -> Option<CloseLevel> {
		'scan: for i in (0..=self.depth().min(to.depth())).rev() {
			let Frontier { kind, m } = self.frontier[i];
			let drop_inner = i < to.depth() && to.end(i + 1) == to.pos() + (to.depth() - (i + 1));
			let Some(fit) = content_after_fits(to, i, kind, m, drop_inner) else {
				continue;
			};
			for d in (0..i).rev() {
				let f = self.frontier[d];
				match content_after_fits(to, d, f.kind, f.m, true) {
					Some(x) if x.child_count() == 0 => {},
					_ => continue 'scan,
				}
			}
			let mv = if drop_inner {
				to.doc().resolve(to.after(i + 1))
			} else {
				to.clone()
			};
			return Some(CloseLevel { depth: i, fit, mv });
		}
		None
	}

	/// Closes the frontier to meet `to`; the position closed to.
	fn close(&mut self, to: ResolvedPos) -> Option<ResolvedPos> {
		let close = self.find_close_level(&to)?;
		while self.depth() > close.depth {
			self.close_frontier_node()?;
		}
		if close.fit.child_count() > 0 {
			self.placed = add_to_fragment(&self.placed, close.depth, &close.fit);
		}
		let to = close.mv;
		for d in close.depth + 1..=to.depth() {
			let node = to.node(d);
			let add = node
				.kind()
				.content_match()
				.fill_before(node.content(), true, to.index(d))?;
			self.open_frontier_node(node.kind(), Some(node.attrs().clone()), Some(add))?;
		}
		Some(to)
	}

	/// Opens a node of `kind` on the frontier.
	fn open_frontier_node(
		&mut self,
		kind: NodeType,
		attrs: Option<Attrs>,
		content: Option<Fragment>,
	) -> Option<()> {
		let depth = self.depth();
		let top = &mut self.frontier[depth];
		top.m = top.m.match_type(kind)?;
		let node = kind.create(attrs, content.unwrap_or_default(), MarkSet::none());
		self.placed = add_to_fragment(&self.placed, depth, &Fragment::from_node(node));
		self
			.frontier
			.push(Frontier { kind, m: kind.content_match() });
		Some(())
	}

	/// Closes the innermost frontier node, filling required content.
	fn close_frontier_node(&mut self) -> Option<()> {
		let open = self.frontier.pop()?;
		let add = open.m.fill_before(&Fragment::empty(), true, 0)?;
		if add.child_count() > 0 {
			self.placed = add_to_fragment(&self.placed, self.frontier.len(), &add);
		}
		Some(())
	}
}

/// `fragment` without the first `count` children at `depth` (along the
/// start spine).
fn drop_from_fragment(fragment: &Fragment, depth: usize, count: usize) -> Fragment {
	if depth == 0 {
		return fragment.cut_by_index(count, fragment.child_count());
	}
	let first = fragment.child(0);
	fragment.replace_child(0, first.copy(drop_from_fragment(first.content(), depth - 1, count)))
}

/// `fragment` with `content` appended at `depth` (along the end spine).
fn add_to_fragment(fragment: &Fragment, depth: usize, content: &Fragment) -> Fragment {
	if depth == 0 {
		return fragment.append(content);
	}
	let i = fragment.child_count() - 1;
	let last = fragment.child(i);
	fragment.replace_child(i, last.copy(add_to_fragment(last.content(), depth - 1, content)))
}

/// The content `depth` levels down the start spine.
fn content_at(fragment: &Fragment, depth: usize) -> Fragment {
	let mut fragment = fragment.clone();
	for _ in 0..depth {
		fragment = fragment.child(0).content().clone();
	}
	fragment
}

/// `node` with its open start (and end, when `open_end` ≤ 0) closed by
/// filling required content.
fn close_node_start(node: &Node, open_start: isize, open_end: isize) -> Option<Node> {
	if open_start <= 0 {
		return Some(node.clone());
	}
	let mut frag = node.content().clone();
	if open_start > 1 {
		let end = if frag.child_count() == 1 {
			open_end - 1
		} else {
			0
		};
		frag = frag.replace_child(0, close_node_start(frag.first_child()?, open_start - 1, end)?);
	}
	let start = node.kind().content_match();
	frag = start.fill_before(&frag, false, 0)?.append(&frag);
	if open_end <= 0 {
		let after = start
			.match_fragment(&frag, 0, frag.child_count())?
			.fill_before(&Fragment::empty(), true, 0)?;
		frag = frag.append(&after);
	}
	Some(node.copy(frag))
}

/// What must be added at `depth` for the content after `to` there to fit
/// a node of `kind` matched up to `m`; `None` when it cannot.
fn content_after_fits(
	to: &ResolvedPos,
	depth: usize,
	kind: NodeType,
	m: ContentMatch,
	open: bool,
) -> Option<Fragment> {
	let node = to.node(depth);
	let index = if open {
		to.index_after(depth)
	} else {
		to.index(depth)
	};
	if index == node.child_count() && !kind.compatible_content(node.kind()) {
		return None;
	}
	let fit = m.fill_before(node.content(), true, index)?;
	let invalid = (index..node.child_count()).any(|i| !kind.allows_marks(node.child(i).marks()));
	(!invalid).then_some(fit)
}

/// See [`Transform::replace_range`].
pub(super) fn replace_range(
	tr: &mut Transform,
	from: usize,
	to: usize,
	slice: &Slice,
) -> Result<(), StepError> {
	if slice.size() == 0 {
		return delete_range(tr, from, to);
	}
	let rf = tr.doc().resolve(from);
	let rt = tr.doc().resolve(to);
	if fits_trivially(&rf, &rt, slice) {
		return tr.step(Step::replace(from, to, slice.clone()));
	}
	let mut target_depths: Vec<isize> = covered_depths(&rf, &rt)
		.into_iter()
		.map(|d| d as isize)
		.collect();
	// The whole document cannot be replaced.
	target_depths.pop_if(|d| *d == 0);
	// Negative: not expanding over the node at that depth, but replacing
	// from `$from.before(-d)` to `to`.
	let mut preferred_target = -(rf.depth() as isize + 1);
	target_depths.insert(0, preferred_target);
	let mut pos = rf.pos() as isize - 1;
	for d in (1..=rf.depth()).rev() {
		let spec = rf.node(d).kind().spec();
		if spec.defining || spec.isolating {
			break;
		}
		if target_depths.contains(&(d as isize)) {
			preferred_target = d as isize;
		} else if rf.before(d) as isize == pos {
			target_depths.insert(1, -(d as isize));
		}
		pos -= 1;
	}
	let preferred_index = target_depths
		.iter()
		.position(|&d| d == preferred_target)
		.unwrap_or(0);

	let mut left_nodes: Vec<Node> = Vec::new();
	let mut content = slice.content.clone();
	for i in 0.. {
		let Some(node) = content.first_child().cloned() else {
			break;
		};
		left_nodes.push(node.clone());
		if i == slice.open_start {
			break;
		}
		content = node.content().clone();
	}
	// Back up to cover defining textblocks directly above, possibly
	// skipping a non-defining textblock.
	let mut preferred_depth = slice.open_start;
	for d in (0..slice.open_start).rev() {
		let Some(left) = left_nodes.get(d) else {
			continue;
		};
		let def = left.kind().spec().defining;
		if def && !left.same_markup(rf.node(preferred_target.unsigned_abs() - 1)) {
			preferred_depth = d;
		} else if def || !left.kind().is_textblock() {
			break;
		}
	}

	for j in (0..=slice.open_start).rev() {
		let open_depth = (j + preferred_depth + 1) % (slice.open_start + 1);
		let Some(insert) = left_nodes.get(open_depth) else {
			continue;
		};
		for i in 0..target_depths.len() {
			let target = target_depths[(i + preferred_index) % target_depths.len()];
			let expand = target >= 0;
			let target = target.unsigned_abs();
			let parent = rf.node(target - 1);
			let index = rf.index(target - 1);
			if parent.can_replace_with(index, index, insert.kind(), Some(insert.marks()))
				&& let Some(content) =
					close_fragment(&slice.content, 0, slice.open_start, open_depth, None)
			{
				let end = if expand { rt.after(target) } else { to };
				tr.replace(rf.before(target), end, &Slice::new(content, open_depth, slice.open_end))?;
				return Ok(());
			}
		}
	}

	let start_steps = tr.steps().len();
	let (mut from, mut to) = (from, to);
	for &depth in target_depths.iter().rev() {
		tr.replace(from, to, slice)?;
		if tr.steps().len() > start_steps {
			break;
		}
		if depth < 0 {
			continue;
		}
		from = rf.before(depth as usize);
		to = rt.after(depth as usize);
	}
	Ok(())
}

/// `fragment` (open `old_open` deep) closed down to `new_open`.
fn close_fragment(
	fragment: &Fragment,
	depth: usize,
	old_open: usize,
	new_open: usize,
	parent: Option<&Node>,
) -> Option<Fragment> {
	let mut fragment = fragment.clone();
	if depth < old_open {
		let first = fragment.first_child()?.clone();
		let inner = close_fragment(first.content(), depth + 1, old_open, new_open, Some(&first))?;
		fragment = fragment.replace_child(0, first.copy(inner));
	}
	if depth > new_open {
		let m = parent?.content_match_at(0);
		let start = m.fill_before(&fragment, false, 0)?.append(&fragment);
		let end = m
			.match_fragment(&start, 0, start.child_count())?
			.fill_before(&Fragment::empty(), true, 0)?;
		fragment = start.append(&end);
	}
	Some(fragment)
}

/// See [`Transform::replace_range_with`].
pub(super) fn replace_range_with(
	tr: &mut Transform,
	mut from: usize,
	mut to: usize,
	node: Node,
) -> Result<(), StepError> {
	if !node.is_inline()
		&& from == to
		&& tr.doc().resolve(from).parent().content().size() > 0
		&& let Some(point) = insert_point(tr.doc(), from, node.kind())
	{
		from = point;
		to = point;
	}
	replace_range(tr, from, to, &Slice::new(Fragment::from_node(node), 0, 0))
}

/// See [`Transform::delete_range`].
pub(super) fn delete_range(
	tr: &mut Transform,
	mut from: usize,
	mut to: usize,
) -> Result<(), StepError> {
	let mut rf = tr.doc().resolve(from);
	let mut rt = tr.doc().resolve(to);
	// From the start of one textblock to the start of another: move out of
	// the start of both.
	let (from_start, to_start) = (rf.start(rf.depth()), rt.start(rt.depth()));
	if rf.parent().is_textblock()
		&& rt.parent().is_textblock()
		&& from_start != to_start
		&& rf.parent_offset() == 0
		&& rt.parent_offset() == 0
	{
		let shared = rf.shared_depth(to);
		let iso =
			|r: &ResolvedPos| (shared + 1..=r.depth()).any(|d| r.node(d).kind().spec().isolating);
		if !iso(&rf) && !iso(&rt) {
			let mut d = rf.depth();
			while d > 0 && from == rf.start(d) {
				from = rf.before(d);
				d -= 1;
			}
			let mut d = rt.depth();
			while d > 0 && to == rt.start(d) {
				to = rt.before(d);
				d -= 1;
			}
			rf = tr.doc().resolve(from);
			rt = tr.doc().resolve(to);
		}
	}
	let covered = covered_depths(&rf, &rt);
	for (i, &depth) in covered.iter().enumerate() {
		let last = i == covered.len() - 1;
		if (last && depth == 0) || rf.node(depth).kind().content_match().valid_end() {
			tr.delete(rf.start(depth), rt.end(depth))?;
			return Ok(());
		}
		if depth > 0
			&& (last
				|| rf.node(depth - 1).can_replace(
					rf.index(depth - 1),
					rt.index_after(depth - 1),
					&Fragment::empty(),
					0,
					0,
				)) {
			tr.delete(rf.before(depth), rt.after(depth))?;
			return Ok(());
		}
	}
	for d in 1..=rf.depth().min(rt.depth()) {
		if from - rf.start(d) == rf.depth() - d
			&& to > rf.end(d)
			&& rt.end(d) - to != rt.depth() - d
			&& rf.start(d - 1) == rt.start(d - 1)
			&& rf
				.node(d - 1)
				.can_replace(rf.index(d - 1), rt.index(d - 1), &Fragment::empty(), 0, 0)
		{
			tr.delete(rf.before(d), to)?;
			return Ok(());
		}
	}
	tr.delete(from, to)?;
	Ok(())
}

/// The depths whose node's whole content `rf..rt` spans.
fn covered_depths(rf: &ResolvedPos, rt: &ResolvedPos) -> Vec<usize> {
	let mut result = Vec::new();
	for d in (0..=rf.depth().min(rt.depth())).rev() {
		let start = rf.start(d);
		if start < rf.pos() - (rf.depth() - d)
			|| rt.end(d) > rt.pos() + (rt.depth() - d)
			|| rf.node(d).kind().spec().isolating
			|| rt.node(d).kind().spec().isolating
		{
			break;
		}
		if start == rt.start(d)
			|| (d == rf.depth()
				&& d == rt.depth()
				&& rf.parent().inline_content()
				&& rt.parent().inline_content()
				&& d > 0
				&& rt.start(d - 1) == start - 1)
		{
			result.push(d);
		}
	}
	result
}
