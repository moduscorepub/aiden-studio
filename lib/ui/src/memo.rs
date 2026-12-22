//! Layout state that outlives the elements of virtualized items.
//!
//! A keyed item keeps the remembered sizes of its mounted
//! `content-visibility: auto` descendants by structural path. Nested keyed
//! items have their own memos, with their own content stamps and constraint
//! epochs: changing an inner item cannot make an older size fresh merely
//! because the outer item stayed the same.
//!
//! [`leaving`] snapshots only mounted metadata, before teardown changes
//! child indices. It never copies a logical size model. When a nested
//! container itself goes, [`unmounted`] moves its actual [`Extents`] and
//! its item memos into the containing item's memo. Descendant containers
//! must be handed over before their owning models are removed.
//! Ordinary window shifts touch no unmounted part of a logical sequence.
//!
//! [`restore`] returns that owned model once a replacement container is
//! linked and its enclosing item is registered. A changed enclosing stamp
//! or container identity rejects an unrelated replacement; a changed
//! constraint keeps measurements as inexact stand-ins. The replacement's
//! own keys and stamps are reconciled once at binding, including logical
//! deletions. [`synced`] prunes item memos on subsequent logical edits.

use std::hash::{Hash, Hasher};

use smallvec::SmallVec;
use aiden_hash::HashMap;

use crate::{Document, Extents, NodeId, gfx};

type ItemMemos = HashMap<u64, Memo>;

/// What the items of virtual containers left behind ([`crate::memo`]).
#[derive(Default)]
pub struct Memos {
	/// By live keyed container, then by logical item key.
	items:              HashMap<NodeId, ItemMemos>,
	/// Mounted containers' original locations, before bottom-up teardown
	/// can shift their sibling indices. Removed with the container.
	sites:              HashMap<NodeId, Site>,
	/// Elements that may take state back before the next layout.
	pub(crate) pending: Vec<NodeId>,
}

/// A structural fingerprint and the content-box size it measured.
type RememberedSize = (u64, gfx::Size);

/// What one item's elements left behind, by path within that item.
#[derive(Default)]
struct Memo {
	stamp: u64,
	epoch: u32,
	/// Snapshot only once per layout, while the item is still as laid out.
	pass:  Option<u64>,
	sizes: HashMap<u64, RememberedSize>,
	lists: HashMap<u64, Retained>,
}

impl Memo {
	fn prepare(&mut self, stamp: u64, epoch: u32) {
		if self.stamp != stamp {
			// The same path in different content is not a list identity.
			self.lists.clear();
		}
		if (self.stamp, self.epoch) != (stamp, epoch) {
			self.sizes.clear();
			self.pass = None;
		}
		(self.stamp, self.epoch) = (stamp, epoch);
	}
}

/// A removed container, owned rather than copied. Its children keep their
/// own provenance; invalidating this model makes their old epochs stale.
struct Retained {
	site:    Site,
	extents: Extents<u64>,
	items:   ItemMemos,
}

/// Where an element lies in a keyed item holding it.
#[derive(Clone, Copy, Debug)]
struct Spot {
	item:      NodeId,
	container: NodeId,
	key:       u64,
	stamp:     u64,
	epoch:     u32,
	path:      u64,
}

#[derive(Clone, Copy)]
struct Site {
	spot:  Spot,
	print: u64,
	fresh: bool,
}

/// One step down through a child that is not a keyed item. Keyed item
/// boundaries start their own memo instead of extending this path.
fn step(path: u64, index: u64) -> u64 {
	let mut h = aiden_hash::hasher();
	h.write_u64(path);
	h.write_u64(index);
	h.finish()
}

/// Ordinary child indices, built once per parent per snapshot/restore.
#[derive(Default)]
struct Indices(HashMap<NodeId, HashMap<NodeId, u64>>);

impl Indices {
	fn index(&mut self, doc: &Document, parent: NodeId, child: NodeId) -> u64 {
		let map = self.0.entry(parent).or_insert_with(|| {
			let v = doc.virtuals.get(&parent);
			doc.children(parent)
				.iter()
				.copied()
				.filter(|&c| doc.nodes[c].pseudo.is_none() && v.is_none_or(|v| v.key_of(c).is_none()))
				.zip(0..)
				.collect()
		});
		map.get(&child).copied().unwrap_or(u64::MAX)
	}
}

/// Structural identity without mounted child counts: a container's window
/// may be empty when it resumes. Class order is immaterial.
fn identity(doc: &Document, node: NodeId) -> u64 {
	let n = &doc.nodes[node];
	let mut h = aiden_hash::hasher();
	n.tag().hash(&mut h);
	let classes = n.classes.iter().fold(0_u64, |sum, class| {
		let mut h = aiden_hash::hasher();
		class.hash(&mut h);
		sum.wrapping_add(h.finish())
	});
	h.write_u64(classes);
	h.write_usize(n.classes.len());
	h.finish()
}

/// Remembered CV sizes additionally require the same child structure.
fn fingerprint(doc: &Document, node: NodeId) -> u64 {
	let mut h = aiden_hash::hasher();
	h.write_u64(identity(doc, node));
	doc.nodes[node]
		.children
		.iter()
		.filter(|&&c| doc.nodes[c].pseudo.is_none())
		.count()
		.hash(&mut h);
	h.finish()
}

/// Finds the nearest enclosing item, or the outermost one for a snapshot
/// that must preserve all mounted sibling paths before teardown begins.
fn locate(doc: &Document, node: NodeId, indices: &mut Indices, outermost: bool) -> Option<Spot> {
	let mut steps: SmallVec<[u64; 24]> = SmallVec::new();
	let mut root = None;
	let mut at = node;
	while let Some(parent) = doc.nodes[at].parent {
		if let Some(key) = doc.virtuals.get(&parent).and_then(|v| v.key_of(at)) {
			let (stamp, epoch) = doc.virtuals.get(&parent)?.item_state(key)?;
			root = Some(Spot { item: at, container: parent, key, stamp, epoch, path: 0 });
			if !outermost {
				break;
			}
		} else if !outermost {
			// The outermost item's spot has no path: its steps go unread.
			steps.push(indices.index(doc, parent, at));
		}
		at = parent;
	}
	let mut spot = root?;
	if !outermost {
		spot.path = steps.iter().rev().fold(0, |path, &index| step(path, index));
	}
	Some(spot)
}

/// A remembered box cannot be called fresh after its owner was restamped
/// or invalidated but before that new state finished layout.
fn fresh(doc: &Document, spot: Spot) -> bool {
	doc.virtuals
		.get(&spot.container)
		.and_then(crate::items::Virtual::keyed_extents)
		.is_some_and(|e| e.index(&spot.key).is_some_and(|i| e.exact(i)))
}

struct Snapshot {
	spot:  Spot,
	fresh: bool,
	sizes: SmallVec<[(u64, RememberedSize); 8]>,
}

/// Clearing leaves `id` in its slot: no sibling's path changes. An ordinary
/// subtree with no memo state can therefore be emptied without locating or
/// visiting its enclosing item. Include `id`: clearing can change its own
/// remembered box's child-count fingerprint.
pub fn clearing(doc: &mut Document, id: NodeId) {
	if doc.virtuals.is_empty()
		|| !doc
			.children(id)
			.iter()
			.any(|&child| doc.nodes[child].pseudo.is_none())
	{
		return;
	}
	let mut stack = SmallVec::<[NodeId; 16]>::new();
	stack.push(id);
	while let Some(node) = stack.pop() {
		let n = &doc.nodes[node];
		if n.pseudo.is_some() {
			continue;
		}
		if (n.visibility.auto && n.visibility.remembered.is_some())
			|| doc
				.virtuals
				.get(&node)
				.and_then(crate::items::Virtual::keyed_extents)
				.is_some()
		{
			leaving(doc, id);
			return;
		}
		stack.extend_from_slice(&n.children);
	}
}

/// Captures mounted metadata, never logical extents. Call before unlinking
/// an element or extracting its children, even during bottom-up teardown.
pub fn leaving(doc: &mut Document, id: NodeId) {
	// A generated child neither owns a memo path nor shifts ordinary indices.
	// Text children, on the other hand, do count in `Indices`.
	if doc.virtuals.is_empty() || !doc.contains(id) || doc.nodes[id].pseudo.is_some() {
		return;
	}
	let mut indices = Indices::default();
	// A newly created container can appear after this pass's snapshot.
	// Explicit model replacement must still be able to discard its site.
	if doc
		.virtuals
		.get(&id)
		.and_then(crate::items::Virtual::keyed_extents)
		.is_some()
		&& !doc.memos.sites.contains_key(&id)
		&& let Some(spot) = locate(doc, id, &mut indices, false)
	{
		let print = identity(doc, id);
		let fresh = fresh(doc, spot);
		doc.memos.sites.insert(id, Site { spot, print, fresh });
	}
	// An item leaving its container's window shifts no path outside it
	// (item boundaries start paths of their own): only its subtree goes.
	// Walking from the outermost item instead would cost the whole of it
	// on every window shift of a list nested in it (a code block's rows in
	// a long transcript held by one item).
	let item = doc.nodes[id]
		.parent
		.and_then(|parent| doc.virtuals.get(&parent))
		.is_some_and(|v| v.key_of(id).is_some());
	if let Some(spot) = locate(doc, id, &mut indices, !item) {
		snapshot(doc, spot, !item);
	} else if let Some(v) = doc.virtuals.get(&id) {
		// Taking every child of a top-level container keeps its logical
		// model: capture each mounted item's metadata before they go.
		let roots: SmallVec<[Spot; 8]> = doc
			.children(id)
			.iter()
			.filter_map(|&item| {
				let key = v.key_of(item)?;
				let (stamp, epoch) = v.item_state(key)?;
				Some(Spot { item, container: id, key, stamp, epoch, path: 0 })
			})
			.collect();
		for spot in roots {
			snapshot(doc, spot, true);
		}
	}
}

/// Records what the mounted item at `spot` and the items nested in it
/// remembered, once per layout pass. `root`: the item's memo is kept even
/// when it remembered nothing, marking the pass; otherwise only one that
/// already exists is updated.
fn snapshot(doc: &mut Document, spot: Spot, root: bool) {
	let pass = doc.layout.pass();
	if doc
		.memos
		.items
		.get(&spot.container)
		.and_then(|m| m.get(&spot.key))
		.is_some_and(|m| m.pass == Some(pass) && (m.stamp, m.epoch) == (spot.stamp, spot.epoch))
	{
		return;
	}
	let mut snapshots = vec![Snapshot { spot, fresh: fresh(doc, spot), sizes: SmallVec::new() }];
	let mut sites = Vec::new();
	let mut stack = vec![(spot.item, 0, 0)];
	while let Some((node, path, owner)) = stack.pop() {
		let n = &doc.nodes[node];
		if snapshots[owner].fresh
			&& n.visibility.auto
			&& let Some(size) = n.visibility.remembered
		{
			snapshots[owner]
				.sizes
				.push((path, (fingerprint(doc, node), size)));
		}
		let v = doc.virtuals.get(&node);
		if v.and_then(crate::items::Virtual::keyed_extents).is_some() {
			let spot = Spot { path, ..snapshots[owner].spot };
			sites.push((node, Site {
				spot,
				print: identity(doc, node),
				fresh: snapshots[owner].fresh,
			}));
		}
		let mut index = 0;
		for &child in doc.children(node) {
			if doc.nodes[child].pseudo.is_some() {
				continue;
			}
			if let Some(key) = v.and_then(|v| v.key_of(child)) {
				let Some((stamp, epoch)) = v.and_then(|v| v.item_state(key)) else {
					continue;
				};
				let spot = Spot { item: child, container: node, key, stamp, epoch, path: 0 };
				stack.push((child, 0, snapshots.len()));
				snapshots.push(Snapshot { spot, fresh: fresh(doc, spot), sizes: SmallVec::new() });
			} else {
				stack.push((child, step(path, index), owner));
				index += 1;
			}
		}
	}
	for (i, Snapshot { spot, sizes, .. }) in snapshots.into_iter().enumerate() {
		let known = || {
			doc.memos
				.items
				.get(&spot.container)
				.is_some_and(|m| m.contains_key(&spot.key))
		};
		if sizes.is_empty() && (i != 0 || !(root || known())) {
			continue;
		}
		let memo = doc
			.memos
			.items
			.entry(spot.container)
			.or_default()
			.entry(spot.key)
			.or_default();
		memo.prepare(spot.stamp, spot.epoch);
		memo.pass = Some(pass);
		memo.sizes.extend(sizes);
	}
	doc.memos.sites.extend(sites);
}

/// Moves a removed keyed container into its owner's memo. Call after
/// removing it from `doc.virtuals`, deepest container first. Only the
/// owning model must still exist: [`leaving`] captured the original path.
pub fn unmounted(doc: &mut Document, container: NodeId, extents: Extents<u64>) {
	let items = doc.memos.items.remove(&container).unwrap_or_default();
	let Some(site) = doc.memos.sites.remove(&container) else {
		return;
	};
	let spot = site.spot;
	let Some((stamp, _)) = doc
		.virtuals
		.get(&spot.container)
		.and_then(|v| v.item_state(spot.key))
	else {
		return;
	};
	if stamp != spot.stamp {
		return;
	}
	let memo = doc
		.memos
		.items
		.entry(spot.container)
		.or_default()
		.entry(spot.key)
		.or_default();
	if memo.stamp != stamp {
		memo.prepare(stamp, spot.epoch);
	}
	memo
		.lists
		.insert(spot.path, Retained { site, extents, items });
}

/// An element became CV-auto or keyed: it may bind after its enclosing
/// item is attached and registered, before the next layout.
pub fn arrived(doc: &mut Document, node: NodeId) {
	if !doc.memos.items.is_empty() {
		doc.memos.pending.push(node);
	}
}

/// Restores ancestors before descendants, so a moved container's item
/// memos are available when its own nested containers or CV boxes bind.
pub fn restore(doc: &mut Document) {
	if doc.memos.pending.is_empty() {
		return;
	}
	let mut pending = std::mem::take(&mut doc.memos.pending);
	pending.retain(|&node| doc.contains(node));
	pending.sort_unstable_by_key(|&node| {
		let mut depth = 0;
		let mut at = node;
		while let Some(parent) = doc.nodes[at].parent {
			depth += 1;
			at = parent;
		}
		depth
	});
	let mut indices = Indices::default();
	for node in pending {
		let Some(spot) = locate(doc, node, &mut indices, false) else {
			continue;
		};
		let print = fingerprint(doc, node);
		let keyed = doc
			.virtuals
			.get(&node)
			.and_then(crate::items::Virtual::keyed_extents)
			.is_some();
		let Some(memo) = doc
			.memos
			.items
			.get_mut(&spot.container)
			.and_then(|m| m.get_mut(&spot.key))
		else {
			continue;
		};
		let current = (memo.stamp, memo.epoch) == (spot.stamp, spot.epoch);
		let size = memo
			.sizes
			.get(&spot.path)
			.filter(|&&(was, _)| current && was == print)
			.map(|&(_, size)| size);
		let list = if keyed {
			memo.lists.remove(&spot.path)
		} else {
			None
		};
		let v = &mut doc.nodes[node].visibility;
		if v.auto
			&& v.remembered.is_none()
			&& let Some(size) = size
		{
			v.remembered = Some(size);
			doc.mark_layout(node);
		}
		if let Some(mut list) = list {
			let print = identity(doc, node);
			if list.site.spot.stamp != spot.stamp || list.site.print != print {
				continue;
			}
			if !list.site.fresh || list.site.spot.epoch != spot.epoch {
				list.extents.invalidate();
			}
			doc.restore_items(node, list.extents);
			let fresh = fresh(doc, spot);
			doc.memos.sites.insert(node, Site { spot, print, fresh });
			if let Some(current) = doc.memos.items.remove(&node) {
				list.items.extend(current);
			}
			if !list.items.is_empty() {
				doc.memos.items.insert(node, list.items);
			}
			synced(doc, node);
		}
	}
}

/// Logical edits discard deleted keys and changed-content descendants.
/// Window changes must not call this: no logical membership changed.
pub fn synced(doc: &mut Document, container: NodeId) {
	let Some(memos) = doc.memos.items.get_mut(&container) else {
		return;
	};
	let Some(v) = doc.virtuals.get(&container) else {
		doc.memos.items.remove(&container);
		return;
	};
	memos.retain(|&key, memo| {
		v.item_state(key)
			.is_some_and(|(stamp, _)| stamp == memo.stamp)
	});
}

/// A point content edit discards only this item's descendants. Unlike a
/// sequence sync, it must not walk every retained item.
pub fn restamped(memos: &mut Memos, container: NodeId, key: u64) {
	if let Some(items) = memos.items.get_mut(&container) {
		items.remove(&key);
	}
}

/// Explicitly discards a model, unlike unmounting its element. Capture its
/// site with [`leaving`] first so a pending predecessor at that path also
/// goes; a later unrelated model must not inherit it.
pub fn dropped(memos: &mut Memos, container: NodeId) {
	memos.items.remove(&container);
	if let Some(site) = memos.sites.remove(&container)
		&& let Some(memo) = memos
			.items
			.get_mut(&site.spot.container)
			.and_then(|m| m.get_mut(&site.spot.key))
	{
		memo.lists.remove(&site.spot.path);
	}
}

#[cfg(test)]
mod tests {
	use crate::{Document, Extents, NodeId, Tag};

	fn element(doc: &mut Document, parent: NodeId) -> NodeId {
		let node = doc.create(Tag::Div);
		doc.append(parent, node);
		node
	}

	/// One outer item, an ordinary sibling before its nested list, and one
	/// mounted CV row. No layout is needed to exercise ownership/provenance.
	fn nested(len: u64) -> (Document, NodeId, NodeId, NodeId, NodeId, NodeId) {
		let mut doc = Document::new();
		let body = doc.body();
		let outer = element(&mut doc, body);
		doc.sync_items(outer, crate::ItemSelection::Mount, [(7, 10)], |_, _| 100.0);
		let item = element(&mut doc, outer);
		let before = element(&mut doc, item);
		doc.nodes[before].visibility.auto = true;
		doc.nodes[before].visibility.remembered = Some(aiden_math::Size::new(80.0, 20.0));
		let list = element(&mut doc, item);
		doc.sync_items(list, crate::ItemSelection::Mount, (0..len).map(|key| (key, 0)), |_, _| 10.0);
		let row = element(&mut doc, list);
		doc.nodes[row].visibility.auto = true;
		doc.nodes[row].visibility.remembered = Some(aiden_math::Size::new(80.0, 80.0));
		doc.set_mounted_items(list, 0, &[row]);
		doc.set_mounted_items(outer, 0, &[item]);
		let mut owner = Extents::default();
		owner.sync([(7, 10)], |_, _| 100.0);
		owner.record(&7, 100.0, 0.0);
		doc.restore_items(outer, owner);
		let mut model = Extents::default();
		model.sync((0..len).map(|key| (key, 0)), |_, _| 10.0);
		model.record(&0, 80.0, 0.0);
		model.record(&(len - 1), 27.0, 0.0);
		doc.restore_items(list, model);
		(doc, outer, item, before, list, row)
	}

	/// Build descendants before the outer item is linked/registered and
	/// queue a child before its list, as application builders may do.
	fn remount(doc: &mut Document, outer: NodeId, len: u64, stamp: u64) -> (NodeId, NodeId, NodeId) {
		let item = doc.create(Tag::Div);
		let before = element(doc, item);
		doc.nodes[before].visibility.auto = true;
		super::arrived(doc, before);
		let list = element(doc, item);
		let row = element(doc, list);
		doc.nodes[row].visibility.auto = true;
		super::arrived(doc, row);
		doc.sync_items(
			list,
			crate::ItemSelection::Mount,
			(0..len).map(|key| (key, if key == 0 { stamp } else { 0 })),
			|_, _| 10.0,
		);
		doc.set_mounted_items(list, 0, &[row]);
		doc.append(outer, item);
		doc.set_mounted_items(outer, 0, &[item]);
		super::restore(doc);
		(before, list, row)
	}

	fn model(doc: &Document, list: NodeId) -> &Extents<u64> {
		doc.virtuals[&list].keyed_extents().expect("keyed")
	}

	#[test]
	fn leaving_one_of_a_hundred_thousand_rows_does_not_copy_the_model() {
		let (mut doc, outer, item, _, list, row) = nested(100_000);
		let storage = model(&doc, list).key(0) as *const u64;
		doc.remove(row);
		assert_eq!(model(&doc, list).key(0) as *const u64, storage);
		assert_eq!(model(&doc, list).len(), 100_000);
		assert!(
			doc.memos
				.items
				.get(&outer)
				.is_none_or(|m| !m.contains_key(&7)),
			"a row leaving its window walks itself, not the item holding its list"
		);
		assert_eq!(doc.memos.items[&list].len(), 1, "only the mounted CV row left metadata");
		assert_eq!(doc.memos.items[&list][&0].sizes.len(), 1);
		assert!(
			doc.memos.sites.is_empty(),
			"sites are taken as containers go (still mounted here), never for logical rows"
		);
		// Its item going later still hands the list's model to the item's memo.
		doc.remove(item);
		assert_eq!(doc.memos.items[&outer][&7].lists.len(), 1, "the list's model is kept");
	}

	#[test]
	fn bottom_up_teardown_moves_the_model_at_its_original_path() {
		let (mut doc, outer, item, before, list, _) = nested(4);
		let storage = model(&doc, list).key(0) as *const u64;
		let serial = model(&doc, list).serial(0);
		doc.remove(before);
		doc.remove(list);
		doc.remove(item);
		assert_eq!(doc.memos.items[&outer][&7].lists.len(), 1);
		assert!(!doc.memos.items.contains_key(&list));
		assert!(doc.memos.sites.is_empty());
		let (before, list, row) = remount(&mut doc, outer, 4, 1);
		assert_eq!(model(&doc, list).key(0) as *const u64, storage);
		assert_eq!(model(&doc, list).serial(0), serial);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert!(!model(&doc, list).exact(0), "changed nested stamp keeps only an inexact size");
		assert_eq!(
			doc.nodes[before].visibility.remembered,
			Some(aiden_math::Size::new(80.0, 20.0))
		);
		assert_eq!(
			doc.nodes[row].visibility.remembered, None,
			"outer freshness cannot refresh an inner stamp"
		);
		assert!(doc.memos.items[&outer][&7].lists.is_empty(), "restoration consumes ownership");
	}

	#[test]
	fn removing_an_item_preserves_the_measured_extent_two_lists_deep() {
		let (mut doc, outer, item, _, _, row) = nested(4);
		let inner = element(&mut doc, row);
		doc.sync_items(inner, crate::ItemSelection::Mount, [(99, 0)], |_, _| 12.0);
		let mut measured = Extents::default();
		measured.sync([(99, 0)], |_, _| 12.0);
		measured.record(&99, 147.0, 0.0);
		doc.restore_items(inner, measured);

		doc.remove(item);
		let (_, _, row) = remount(&mut doc, outer, 4, 0);
		let inner = element(&mut doc, row);
		doc.sync_items(inner, crate::ItemSelection::Mount, [(99, 0)], |_, _| 12.0);
		super::restore(&mut doc);
		assert_eq!(model(&doc, inner).extent(0), 147.0);
	}

	#[test]
	fn an_owned_model_can_unmount_again_before_another_layout() {
		let (mut doc, outer, item, ..) = nested(4);
		doc.remove(item);
		let (_, list, row) = remount(&mut doc, outer, 4, 0);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert_eq!(doc.nodes[row].visibility.remembered, Some(aiden_math::Size::new(80.0, 80.0)));
		let item = doc.parent(list).expect("remounted item under the window");
		doc.remove(item);
		let (_, list, _) = remount(&mut doc, outer, 4, 0);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert!(model(&doc, list).exact(0));
	}

	#[test]
	fn enclosing_constraint_changes_propagate_without_refreshing_nested_metadata() {
		let (mut doc, outer, item, ..) = nested(4);
		doc.remove(item);
		doc.constrain_items(outer, 100.0, 17.0);
		doc.constrain_items(outer, 200.0, 17.0);
		let (before, list, row) = remount(&mut doc, outer, 4, 0);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert!(!model(&doc, list).exact(0));
		assert_eq!(doc.nodes[before].visibility.remembered, None);
		assert_eq!(doc.nodes[row].visibility.remembered, None);
	}

	#[test]
	fn changed_enclosing_content_does_not_lend_a_model_to_a_replacement_list() {
		let (mut doc, outer, item, ..) = nested(4);
		doc.remove(item);
		doc.sync_items(outer, crate::ItemSelection::Mount, [(7, 11)], |_, _| 100.0);
		assert!(doc.memos.items[&outer].is_empty());
		let (_, list, row) = remount(&mut doc, outer, 4, 0);
		assert_eq!(model(&doc, list).extent(0), 10.0);
		assert_eq!(doc.nodes[row].visibility.remembered, None);
	}

	#[test]
	fn restamping_before_teardown_cannot_refresh_an_old_remembered_box() {
		let (mut doc, outer, item, _, list, row) = nested(4);
		doc.restamp_item(list, 0, 1, || 10.0);
		doc.remove(row);
		doc.remove(item);
		let (_, list, row) = remount(&mut doc, outer, 4, 1);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert!(!model(&doc, list).exact(0));
		assert_eq!(doc.nodes[row].visibility.remembered, None);
	}

	#[test]
	fn logical_deletion_prunes_nested_retention_before_the_container_unmounts() {
		let (mut doc, outer, item, _, list, row) = nested(4);
		let deeper = element(&mut doc, row);
		doc.sync_items(deeper, crate::ItemSelection::Mount, [(99, 0)], |_, _| 12.0);
		doc.remove(deeper);
		assert_eq!(doc.memos.items[&list][&0].lists.len(), 1);
		doc.sync_items(list, crate::ItemSelection::Mount, (1..4).map(|key| (key, 0)), |_, _| 10.0);
		assert!(!doc.memos.items[&list].contains_key(&0));
		doc.remove(row);
		assert!(
			!doc.memos.items[&list].contains_key(&0),
			"tearing down a deleted key cannot resurrect it"
		);
		doc.remove(item);
		let retained = doc.memos.items[&outer][&7]
			.lists
			.values()
			.next()
			.expect("retained list");
		assert!(retained.items.is_empty());
		assert_eq!(retained.extents.index(&0), None);
		doc.sync_items(outer, crate::ItemSelection::Mount, [], |_, _| 100.0);
		assert!(
			doc.memos.items[&outer].is_empty(),
			"deleting the owner frees the whole retained subtree"
		);
	}

	#[test]
	fn clearing_a_remembered_box_keeps_its_pre_clear_fingerprint() {
		let (mut doc, outer, item, before, ..) = nested(4);
		let content = doc.append_text(before, "content");
		doc.remove(content);
		doc.remove(item);
		// Restore runs only after the replacement has its original children.
		let item = element(&mut doc, outer);
		let before = element(&mut doc, item);
		doc.append_text(before, "content");
		doc.nodes[before].visibility.auto = true;
		super::arrived(&mut doc, before);
		doc.set_mounted_items(outer, 0, &[item]);
		super::restore(&mut doc);
		assert_eq!(
			doc.nodes[before].visibility.remembered,
			Some(aiden_math::Size::new(80.0, 20.0))
		);
	}

	#[test]
	fn clearing_a_top_level_window_captures_paths_before_extracting_children() {
		let (mut doc, outer, item, ..) = nested(4);
		doc.remove(item);
		let (_, list, row) = remount(&mut doc, outer, 4, 0);
		assert_eq!(model(&doc, list).extent(0), 80.0);
		assert!(model(&doc, list).exact(0));
		assert_eq!(doc.nodes[row].visibility.remembered, Some(aiden_math::Size::new(80.0, 80.0)));
	}
}
