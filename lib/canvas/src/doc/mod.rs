//! A document's records with what the editor and renderer derive from them,
//! kept current as [`Change`]s apply.
//!
//! Everything derived is updated incrementally: a change costs work in
//! proportion to the shapes it touches (and their descendants and
//! ancestors), never a pass over the document. Paint order alone is rebuilt
//! whole, lazily, and only after a structural change (a shape added,
//! removed, reparented or reordered), never after moves or edits.

mod history;
mod spatial;

use std::sync::{
	OnceLock,
	atomic::{AtomicU64, Ordering},
};

use smallvec::SmallVec;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{DAffine2, DSize, DVec2};

pub use self::history::{Entry, History, Write};
use self::spatial::Grid;
use crate::{
	geom::{self, DRect},
	model::{Asset, AssetId, Change, Id, Kind, Meta, Op, Records, Shape, Snapshot},
};

/// The next document's first clock value. Each document takes its own
/// 2^32-wide range, so a replaced document's versions never repeat an
/// earlier one's (render caches keyed by version outlive a reset).
static EPOCHS: AtomicU64 = AtomicU64::new(0);
/// The clock range each document takes.
const EPOCH: u64 = 1 << 32;

/// A live document.
///
/// Besides the records it keeps, per shape: its children in paint order,
/// its page transform and page bounds, a version that changes whenever
/// anything it paints changes (render caches key on it), the arrows bound
/// to it, and a spatial index over page bounds. A shape whose parent is
/// missing (a concurrent delete) sits on the page.
#[derive(Debug)]
pub struct Doc {
	records: Records,
	derived: Derived,
}

impl Doc {
	/// A document holding `snapshot`.
	#[must_use]
	pub fn new(snapshot: Snapshot) -> Self {
		let _span = tracing::debug_span!("doc_new", shapes = snapshot.shapes.len()).entered();
		let records = Records::from(snapshot);
		let mut derived =
			Derived { clock: EPOCHS.fetch_add(EPOCH, Ordering::Relaxed), ..Derived::default() };
		let touched: Vec<(Id, Option<&Shape>)> = records.shapes().map(|s| (s.id, None)).collect();
		derived.update(&records, &touched, false);
		Self { records, derived }
	}

	/// The records.
	#[must_use]
	pub const fn records(&self) -> &Records {
		&self.records
	}

	/// The settings.
	#[must_use]
	pub const fn meta(&self) -> &Meta {
		self.records.meta()
	}

	/// Shape `id`.
	#[must_use]
	pub fn shape(&self, id: Id) -> Option<&Shape> {
		self.records.shape(id)
	}

	/// Asset `id`.
	#[must_use]
	pub fn asset(&self, id: AssetId) -> Option<&Asset> {
		self.records.asset(id)
	}

	/// Applies `change` and returns the change that undoes it, updating
	/// everything derived.
	pub fn apply(&mut self, change: &Change) -> Change {
		let old_look = self.records.meta().look;
		let undo = self.records.apply(change);
		// The undo ops in reverse are in forward order; the first one per
		// record holds its state before the change.
		let mut seen = HashSet::default();
		let mut touched = Vec::with_capacity(undo.ops.len());
		for op in undo.ops.iter().rev() {
			let entry = match op {
				Op::Put(shape) => (shape.id, Some(shape)),
				Op::Remove(id) => (*id, None),
				Op::PutAsset(_) | Op::RemoveAsset(_) | Op::Meta(_) => continue,
			};
			if seen.insert(entry.0) {
				touched.push(entry);
			}
		}
		let look_changed = self.records.meta().look != old_look;
		self.derived.update(&self.records, &touched, look_changed);
		undo
	}

	/// The group shape `id` sits in as [`Doc::children`] lists it: its
	/// recorded parent when that is a present group, with cycles of parent
	/// links broken; `None` on the page or when absent.
	#[must_use]
	pub fn parent(&self, id: Id) -> Option<Id> {
		self.derived.nodes.get(&id).and_then(|n| n.parent)
	}

	/// The children of `parent` (`None`: the page), back to front.
	#[must_use]
	pub fn children(&self, parent: Option<Id>) -> &[Id] {
		self
			.derived
			.children
			.get(&parent)
			.map_or_default(Vec::as_slice)
	}

	/// Every non-group shape, back to front as painted (a group's children
	/// paint where the group sits).
	#[must_use]
	pub fn paint_order(&self) -> &[Id] {
		&self.paint().order
	}

	/// Shape `id`'s position in [`Doc::paint_order`] (groups: their topmost
	/// descendant's); `None` when absent.
	///
	/// A group without descendants takes the position of the last shape
	/// painted before it (`0` when none is).
	#[must_use]
	pub fn depth(&self, id: Id) -> Option<usize> {
		self.paint().depth.get(&id).copied()
	}

	/// Shape `id`'s local → page transform (identity when absent).
	#[must_use]
	pub fn transform(&self, id: Id) -> DAffine2 {
		self
			.derived
			.nodes
			.get(&id)
			.map_or(DAffine2::IDENTITY, |n| n.transform)
	}

	/// Shape `id`'s page bounds: its local [`crate::geom::bounds`] under its
	/// page transform, a group's its descendants' union.
	///
	/// A group without descendants has an empty rectangle at its origin; an
	/// absent shape the default rectangle.
	#[must_use]
	pub fn bounds(&self, id: Id) -> DRect {
		self.derived.nodes.get(&id).map_or_default(|n| {
			n.bounds.unwrap_or_else(|| {
				let origin = n.transform.translation;
				DRect::from_origin_size(origin, DSize::ZERO)
			})
		})
	}

	/// The page box around everything on the page (each shape's
	/// [`Doc::bounds`]); `None` when nothing has bounds. Kept until the next
	/// change, so the camera asks it on every input for free.
	#[must_use]
	pub fn content(&self) -> Option<DRect> {
		*self.derived.content.get_or_init(|| {
			self
				.children(None)
				.iter()
				.filter_map(|id| self.derived.nodes.get(id).and_then(|n| n.bounds))
				.reduce(|a, b| a.union(&b))
		})
	}

	/// The non-group shapes whose page bounds meet `area`, appended to `out`
	/// in no particular order.
	pub fn query(&self, area: DRect, out: &mut Vec<Id>) {
		self.derived.grid.query(area, out);
	}

	/// The arrows with an end bound to `target`, sorted by id.
	#[must_use]
	pub fn bound_to(&self, target: Id) -> &[Id] {
		self
			.derived
			.bound
			.get(&target)
			.map_or_default(Vec::as_slice)
	}

	/// A number that changes whenever anything shape `id` paints changes:
	/// its record, an ancestor's transform or opacity, the document look.
	///
	/// Versions only grow, and a newer document's (one made later by
	/// [`Doc::new`]) are above every version an older one gave out, so a
	/// cache keyed by version survives replacing the document; an absent
	/// shape's is `0`.
	#[must_use]
	pub fn version(&self, id: Id) -> u64 {
		self
			.derived
			.nodes
			.get(&id)
			.map_or_default(|n| n.stamp.max(self.derived.look_stamp))
	}

	/// A number that changes with every [`Doc::apply`] and differs between
	/// documents, so caches of the whole page (the minimap's) key on it.
	#[must_use]
	pub const fn revision(&self) -> u64 {
		self.derived.clock
	}

	/// The document as a snapshot.
	#[must_use]
	pub fn snapshot(&self) -> Snapshot {
		self.records.to_snapshot()
	}

	fn paint(&self) -> &Paint {
		self
			.derived
			.paint
			.get_or_init(|| self.derived.build_paint(&self.records))
	}
}

/// What is derived per shape.
#[derive(Clone, Copy, Debug)]
struct Node {
	/// The group it sits in after resolving missing parents and cycles.
	parent:    Option<Id>,
	/// Local → page.
	transform: DAffine2,
	/// Page bounds; `None` for a group without descendants.
	bounds:    Option<DRect>,
	/// The clock when anything it paints last changed.
	stamp:     u64,
}

/// The paint order and each shape's position in it.
#[derive(Debug, Default)]
struct Paint {
	order: Vec<Id>,
	depth: HashMap<Id, usize>,
}

/// Everything [`Doc`] derives from its records.
#[derive(Debug, Default)]
struct Derived {
	nodes:      HashMap<Id, Node>,
	/// Resolved parent → children sorted by `(index, id)`.
	children:   HashMap<Option<Id>, Vec<Id>>,
	/// Recorded parent → the shapes naming it, whether or not it exists or
	/// is a group: who to re-resolve when it comes, goes or changes kind.
	kids:       HashMap<Id, Vec<Id>>,
	/// Target → arrows bound to it, sorted.
	bound:      HashMap<Id, Vec<Id>>,
	grid:       Grid,
	/// Shapes on a cycle of parent links (normally none).
	on_cycle:   HashSet<Id>,
	paint:      OnceLock<Paint>,
	/// [`Doc::content`], computed on first ask after a change.
	content:    OnceLock<Option<DRect>>,
	clock:      u64,
	look_stamp: u64,
}

const fn is_group(shape: &Shape) -> bool {
	matches!(shape.kind, Kind::Group)
}

/// The group a shape names as its parent, if that exists and is a group.
fn group_parent(records: &Records, id: Id) -> Option<Id> {
	let parent = records.shape(id)?.parent?;
	records
		.shape(parent)
		.filter(|p| is_group(p))
		.map(|_| parent)
}

/// The arrow ends' targets of `shape`, each once.
fn targets(shape: Option<&Shape>) -> SmallVec<[Id; 2]> {
	let mut out = SmallVec::new();
	if let Some(Shape { kind: Kind::Arrow(arrow), .. }) = shape {
		for bind in [arrow.start.bind, arrow.end.bind].into_iter().flatten() {
			if !out.contains(&bind.target) {
				out.push(bind.target);
			}
		}
	}
	out
}

fn local(shape: &Shape) -> DAffine2 {
	DAffine2::from_angle_translation(shape.rotation, DVec2::new(shape.x, shape.y))
}

/// Inserts `item` into a sorted vector unless present.
fn insert_sorted(list: &mut Vec<Id>, item: Id) {
	if let Err(at) = list.binary_search(&item) {
		list.insert(at, item);
	}
}

/// Removes `item` from the list under `key`, dropping the emptied list.
fn unlist<K: std::hash::Hash + Eq + Copy>(map: &mut HashMap<K, Vec<Id>>, key: K, item: Id) {
	if let Some(list) = map.get_mut(&key) {
		if let Some(at) = list.iter().position(|&x| x == item) {
			list.remove(at);
		}
		if list.is_empty() {
			map.remove(&key);
		}
	}
}

/// A resolved parent decision for one shape.
#[expect(clippy::option_option, reason = "absent versus present on the page")]
struct Placement {
	id:     Id,
	/// Resolved parent before (`None`: the shape was absent).
	before: Option<Option<Id>>,
	/// Resolved parent after (`None`: the shape is absent).
	after:  Option<Option<Id>>,
	/// Whether it leaves and re-enters a children list.
	relist: bool,
}

impl Derived {
	/// The resolved parent of present shape `id`: its recorded parent when
	/// that is a present group, unless the link closes a cycle of parent
	/// links and `id` has the smallest id on it (so every replica breaks a
	/// cycle at the same link). Also returns the cycle's members when `id`
	/// is on one.
	fn resolve(records: &Records, id: Id) -> (Option<Id>, Option<SmallVec<[Id; 8]>>) {
		let Some(parent) = group_parent(records, id) else {
			return (None, None);
		};
		let mut members: SmallVec<[Id; 8]> = SmallVec::new();
		members.push(id);
		let limit = records.shapes().len();
		let mut at = parent;
		loop {
			if at == id {
				let breaker = members.iter().copied().min();
				let resolved = if breaker == Some(id) {
					None
				} else {
					Some(parent)
				};
				return (resolved, Some(members));
			}
			// The chain runs into a cycle `id` is not on: that cycle is
			// broken by its own members.
			if members.len() > limit {
				return (Some(parent), None);
			}
			members.push(at);
			match group_parent(records, at) {
				Some(next) => at = next,
				None => return (Some(parent), None),
			}
		}
	}

	/// Updates everything derived after `touched` (each written shape with
	/// its record before the change) changed in `records`.
	fn update(&mut self, records: &Records, touched: &[(Id, Option<&Shape>)], look_changed: bool) {
		self.clock += 1;
		let now = self.clock;
		if look_changed {
			self.look_stamp = now;
		}

		// 1. Bookkeeping by record: parent links, bindings, who to re-resolve.
		let mut resolve: Vec<Id> = Vec::with_capacity(touched.len());
		let mut queued: HashSet<Id> = HashSet::default();
		let mut reorder: HashSet<Id> = HashSet::default();
		for &(id, old) in touched {
			let new = records.shape(id);
			let (old_parent, new_parent) = (old.and_then(|s| s.parent), new.and_then(|s| s.parent));
			if old_parent != new_parent {
				if let Some(p) = old_parent {
					unlist(&mut self.kids, p, id);
				}
				if let Some(p) = new_parent {
					self.kids.entry(p).or_default().push(id);
				}
			}
			let (old_targets, new_targets) = (targets(old), targets(new));
			if old_targets != new_targets {
				for &t in &old_targets {
					unlist(&mut self.bound, t, id);
				}
				for &t in &new_targets {
					insert_sorted(self.bound.entry(t).or_default(), id);
				}
			}
			if queued.insert(id) {
				resolve.push(id);
			}
			// Its children's resolution depends on it being a present group.
			if old.is_some_and(is_group) != new.is_some_and(is_group)
				&& let Some(kids) = self.kids.get(&id)
			{
				resolve.extend(kids.iter().copied().filter(|&k| queued.insert(k)));
			}
			// Leaving a cycle restores the link its breaker lost.
			if self.on_cycle.contains(&id) {
				let mut at = old_parent;
				while let Some(p) = at.filter(|&p| queued.insert(p)) {
					resolve.push(p);
					at = group_parent(records, p);
				}
			}
			if let (Some(o), Some(n)) = (old, new)
				&& o.index != n.index
			{
				reorder.insert(id);
			}
		}

		// 2. Resolve parents; decide who moves between children lists.
		let mut placements = Vec::with_capacity(resolve.len());
		let mut i = 0;
		while i < resolve.len() {
			let id = resolve[i];
			i += 1;
			let before = self.nodes.get(&id).map(|n| n.parent);
			let after = records.shape(id).map(|_| {
				let (parent, cycle) = Self::resolve(records, id);
				match cycle {
					Some(members) => {
						for m in members {
							self.on_cycle.insert(m);
							if queued.insert(m) {
								resolve.push(m);
							}
						}
					},
					None => {
						self.on_cycle.remove(&id);
					},
				}
				parent
			});
			let relist = before != after || reorder.contains(&id);
			placements.push(Placement { id, before, after, relist });
		}

		// 3. Children lists: removals, then insertions in sorted order.
		let structural = placements.iter().any(|p| p.relist);
		let mut dirty: HashSet<Id> = HashSet::default();
		let mut leaving: HashMap<Option<Id>, HashSet<Id>> = HashMap::default();
		let mut entering: HashMap<Option<Id>, Vec<Id>> = HashMap::default();
		for p in placements.iter().filter(|p| p.relist) {
			if let Some(before) = p.before {
				leaving.entry(before).or_default().insert(p.id);
				dirty.extend(before);
			}
			if let Some(after) = p.after {
				entering.entry(after).or_default().push(p.id);
			}
		}
		for (parent, gone) in leaving {
			if let Some(list) = self.children.get_mut(&parent) {
				list.retain(|id| !gone.contains(id));
				if list.is_empty() {
					self.children.remove(&parent);
				}
			}
		}
		let key = |id: &Id| (records.shape(*id).map(|s| &s.index), *id);
		for (parent, mut ids) in entering {
			let list = self.children.entry(parent).or_default();
			if ids.len() > 16 {
				list.append(&mut ids);
				list.sort_unstable_by(|a, b| key(a).cmp(&key(b)));
			} else {
				for id in ids {
					let at = list.partition_point(|x| key(x) < key(&id));
					list.insert(at, id);
				}
			}
		}

		// 4. Nodes: drop the removed, create the new, set resolved parents.
		let mut roots: Vec<Id> = Vec::new();
		for p in &placements {
			match p.after {
				None => {
					self.forget(p.id);
				},
				Some(parent) => {
					let node = self.nodes.entry(p.id).or_insert(Node {
						parent,
						transform: DAffine2::IDENTITY,
						bounds: None,
						stamp: now,
					});
					if p.before != p.after {
						node.parent = parent;
						roots.push(p.id);
					}
				},
			}
		}
		for &(id, old) in touched {
			let Some(new) = records.shape(id) else {
				continue;
			};
			let placed = old.is_some_and(|o| {
				o.x == new.x
					&& o.y == new.y
					&& o.rotation == new.rotation
					&& o.opacity == new.opacity
					&& o.parent == new.parent
			});
			if placed {
				// An edit in place: its own look and bounds only.
				let node = self.nodes.get_mut(&id).expect("present shapes have nodes");
				node.stamp = now;
				let node = *node;
				self.refresh_bounds(new, id, node, &mut dirty);
			} else {
				roots.push(id);
			}
		}

		// 5. Transforms down from each root, ancestors first, each shape once.
		if !roots.is_empty() {
			let mut by_depth: Vec<(usize, Id)> =
				roots.iter().map(|&id| (self.chain_len(id), id)).collect();
			by_depth.sort_unstable();
			by_depth.dedup();
			let mut done: HashSet<Id> = HashSet::default();
			let mut stack: Vec<Id> = Vec::new();
			for (_, root) in by_depth {
				if done.contains(&root) {
					continue;
				}
				stack.push(root);
				while let Some(id) = stack.pop() {
					if !done.insert(id) {
						continue;
					}
					let (Some(shape), Some(node)) = (records.shape(id), self.nodes.get(&id)) else {
						continue;
					};
					let base = node
						.parent
						.and_then(|p| self.nodes.get(&p))
						.map_or(DAffine2::IDENTITY, |n| n.transform);
					let node = self.nodes.get_mut(&id).expect("checked above");
					node.transform = base * local(shape);
					node.stamp = now;
					let node = *node;
					self.refresh_bounds(shape, id, node, &mut dirty);
					if let Some(kids) = self.children.get(&Some(id)) {
						stack.extend_from_slice(kids);
					}
				}
			}
		}

		// 6. Group bounds, deepest first, for every group whose descendants
		// changed and its ancestors.
		let mut groups: HashSet<Id> = HashSet::default();
		for id in dirty {
			let mut at = Some(id);
			while let Some(g) = at {
				if !groups.insert(g) {
					break;
				}
				at = self.nodes.get(&g).and_then(|n| n.parent);
			}
		}
		let mut groups: Vec<(usize, Id)> = groups
			.into_iter()
			.filter(|&g| records.shape(g).is_some_and(is_group))
			.map(|g| (self.chain_len(g), g))
			.collect();
		groups.sort_unstable_by(|a, b| b.cmp(a));
		for (_, g) in groups {
			let bounds = self.children.get(&Some(g)).and_then(|kids| {
				kids
					.iter()
					.filter_map(|k| self.nodes.get(k).and_then(|n| n.bounds))
					.reduce(|a, b| a.union(&b))
			});
			if let Some(node) = self.nodes.get_mut(&g) {
				node.bounds = bounds;
			}
		}

		if structural {
			self.paint = OnceLock::new();
		}
		self.content = OnceLock::new();
	}

	/// Drops everything derived for absent shape `id`: its node, grid entry,
	/// children list and cycle mark. `kids` and `bound` keep the lists keyed
	/// by `id` (other records still name it); its own memberships there left
	/// with its record in step 1 of [`Self::update`].
	fn forget(&mut self, id: Id) {
		self.nodes.remove(&id);
		self.grid.remove(id);
		self.children.remove(&Some(id));
		self.on_cycle.remove(&id);
	}

	/// How many resolved ancestors `id` has.
	fn chain_len(&self, id: Id) -> usize {
		let mut n = 0;
		let mut at = self.nodes.get(&id).and_then(|n| n.parent);
		while let Some(p) = at {
			n += 1;
			at = self.nodes.get(&p).and_then(|n| n.parent);
		}
		n
	}

	/// Recomputes a non-group's page bounds and files them in the grid; a
	/// group's wait for the group pass. Marks the groups to recompute.
	fn refresh_bounds(&mut self, shape: &Shape, id: Id, node: Node, dirty: &mut HashSet<Id>) {
		dirty.extend(node.parent);
		if is_group(shape) {
			self.grid.remove(id);
			dirty.insert(id);
			return;
		}
		let bounds = geom::bounds(shape).transform(&node.transform);
		self.grid.set(id, bounds);
		if let Some(node) = self.nodes.get_mut(&id) {
			node.bounds = Some(bounds);
		}
	}

	fn build_paint(&self, records: &Records) -> Paint {
		let _span = tracing::debug_span!("paint_order", shapes = self.nodes.len()).entered();
		let mut paint = Paint {
			order: Vec::with_capacity(self.nodes.len()),
			depth: HashMap::with_capacity_and_hasher(self.nodes.len(), Default::default()),
		};
		let list = |parent: Option<Id>| self.children.get(&parent).map_or_default(Vec::as_slice);
		// (group being walked, its children, next child)
		let mut stack: Vec<(Option<Id>, &[Id], usize)> = vec![(None, list(None), 0)];
		while let Some((group, kids, next)) = stack.last_mut() {
			let Some(&id) = kids.get(*next) else {
				if let Some(g) = *group {
					paint.depth.insert(g, paint.order.len().saturating_sub(1));
				}
				stack.pop();
				continue;
			};
			*next += 1;
			if records.shape(id).is_some_and(is_group) {
				stack.push((Some(id), list(Some(id)), 0));
			} else {
				paint.depth.insert(id, paint.order.len());
				paint.order.push(id);
			}
		}
		paint
	}
}

#[cfg(test)]
mod tests;
