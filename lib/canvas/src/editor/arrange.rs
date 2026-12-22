//! Arranging the selection: paint order, alignment, distribution,
//! stacking, packing, stretching, grouping, locking, rotating and
//! flipping. Each operation is one undo step and returns whether it
//! changed anything.

use std::f64::consts::FRAC_PI_2;

use aiden_hash::HashSet;
use aiden_math::{DAffine2, DVec2};

use super::{Core, transform};
use crate::{
	geom::DRect,
	model::{Change, Id, Kind, Op, Shape, ZIndex},
};

/// A paint-order move among siblings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
	/// Above every sibling.
	Front,
	/// Above the next sibling up.
	Forward,
	/// Below the next sibling down.
	Backward,
	/// Below every sibling.
	Back,
}

/// The gap [`stack`] and [`pack`] leave between shapes (page units).
pub const GAP: f64 = 16.0;

/// The step [`rotate`] turns by: 15°.
const ROTATE_STEP: f64 = FRAC_PI_2 / 6.0;

/// Commits `ops` as one undo step; whether there were any.
fn step(core: &mut Core, ops: Vec<Op>) -> bool {
	if ops.is_empty() {
		return false;
	}
	core.mark();
	core.commit(Change { ops });
	core.mark();
	true
}

/// The selected shapes that may change (unlocked), top-level only.
fn movable(core: &Core) -> Vec<Id> {
	core
		.roots(&core.selection)
		.into_iter()
		.filter(|&id| !core.locked(id))
		.collect()
}

/// The movable selection with each shape's page box, for laying out:
/// shapes without a box (empty groups) and arrows bound at an end (they
/// follow their shapes) left out.
fn boxes(core: &Core) -> Vec<(Id, DRect)> {
	movable(core)
		.into_iter()
		.filter(|&id| match core.doc.shape(id).map(|s| &s.kind) {
			Some(Kind::Arrow(a)) => a.start.bind.is_none() && a.end.bind.is_none(),
			_ => true,
		})
		.filter_map(|id| Some((id, core.page_frame(id)?)))
		.collect()
}

/// One axis of page boxes: horizontal (x, width) or vertical (y, height).
#[derive(Clone, Copy)]
struct Axis(bool);

impl Axis {
	/// Where `r` starts along the axis.
	const fn start(self, r: DRect) -> f64 {
		if self.0 { r.x } else { r.y }
	}

	/// How long `r` is along the axis.
	const fn len(self, r: DRect) -> f64 {
		if self.0 { r.w } else { r.h }
	}

	/// Where `r` ends along the axis.
	fn end(self, r: DRect) -> f64 {
		self.start(r) + self.len(r)
	}

	/// A page move of `d` along the axis.
	const fn along(self, d: f64) -> DVec2 {
		if self.0 {
			DVec2::new(d, 0.0)
		} else {
			DVec2::new(0.0, d)
		}
	}
}

/// Moves the selection in paint order among its siblings, rewriting as
/// few keys as it can.
pub fn reorder(core: &mut Core, order: Order) -> bool {
	let selected: HashSet<Id> = movable(core).into_iter().collect();
	let mut parents: Vec<Option<Id>> = selected.iter().map(|&id| core.parent(id)).collect();
	parents.sort_unstable();
	parents.dedup();
	let mut ops = Vec::new();
	for parent in parents {
		let before: Vec<Id> = core.doc.children(parent).to_vec();
		let picked = |id: &Id| selected.contains(id);
		let mut after = before.clone();
		match order {
			Order::Front => {
				after.sort_by_key(|id| picked(id));
			},
			Order::Back => {
				after.sort_by_key(|id| !picked(id));
			},
			Order::Forward => {
				for i in (0..after.len().saturating_sub(1)).rev() {
					if picked(&after[i]) && !picked(&after[i + 1]) {
						after.swap(i, i + 1);
					}
				}
			},
			Order::Backward => {
				for i in 1..after.len() {
					if picked(&after[i]) && !picked(&after[i - 1]) {
						after.swap(i, i - 1);
					}
				}
			},
		}
		if after == before {
			continue;
		}
		ops.extend(rekey(core, &after, &picked));
	}
	step(core, ops)
}

/// New keys for the picked shapes so they sort in `order` among the rest:
/// each run of picked shapes takes keys between its unpicked neighbours,
/// unless its keys already fit there.
fn rekey(core: &Core, order: &[Id], picked: &dyn Fn(&Id) -> bool) -> Vec<Op> {
	let key = |id: Id| core.doc.shape(id).map(|s| s.index.clone());
	let mut ops = Vec::new();
	let mut i = 0;
	while i < order.len() {
		if !picked(&order[i]) {
			i += 1;
			continue;
		}
		let start = i;
		while i < order.len() && picked(&order[i]) {
			i += 1;
		}
		let run = &order[start..i];
		let lo = start.checked_sub(1).and_then(|j| key(order[j]));
		let hi = order.get(i).and_then(|&id| key(id));
		let keys: Vec<Option<ZIndex>> = run.iter().map(|&id| key(id)).collect();
		let fits = keys.is_sorted_by(|a, b| a < b)
			&& keys.first().is_some_and(|k| lo.is_none() || *k > lo)
			&& keys
				.last()
				.is_some_and(|k| hi.is_none() || k.as_ref() < hi.as_ref());
		if fits {
			continue;
		}
		let fresh = ZIndex::n_between(lo.as_ref(), hi.as_ref(), run.len());
		for (&id, index) in run.iter().zip(fresh) {
			if let Some(shape) = core.doc.shape(id) {
				ops.push(Op::Put(Shape { index, ..shape.clone() }));
			}
		}
	}
	ops
}

/// Which edge or center [`align`] lines up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
	/// Left edges.
	Left,
	/// Horizontal centers.
	Center,
	/// Right edges.
	Right,
	/// Top edges.
	Top,
	/// Vertical middles.
	Middle,
	/// Bottom edges.
	Bottom,
}

/// Lines up two or more selected shapes on the union box's `edge`.
pub fn align(core: &mut Core, edge: Edge) -> bool {
	let boxes = boxes(core);
	if boxes.len() < 2 {
		return false;
	}
	let Some(all) = boxes.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b)) else {
		return false;
	};
	let ops = boxes
		.iter()
		.filter_map(|&(id, b)| {
			let d = match edge {
				Edge::Left => DVec2::new(all.x - b.x, 0.0),
				Edge::Center => DVec2::new(all.center().x - b.center().x, 0.0),
				Edge::Right => DVec2::new(all.max().x - b.max().x, 0.0),
				Edge::Top => DVec2::new(0.0, all.y - b.y),
				Edge::Middle => DVec2::new(0.0, all.center().y - b.center().y),
				Edge::Bottom => DVec2::new(0.0, all.max().y - b.max().y),
			};
			moved(core, id, d)
		})
		.collect();
	step(core, ops)
}

/// The record of `id` moved by page `d`; `None` for a negligible move.
fn moved(core: &Core, id: Id, d: DVec2) -> Option<Op> {
	if d.length() <= 1e-9 {
		return None;
	}
	Some(Op::Put(transform::translate(core, core.doc.shape(id)?, d)))
}

/// Spaces three or more selected shapes with equal gaps between the one
/// that starts first and the one that ends last, horizontally or
/// vertically (a shape spanning all the others stays out of it).
pub fn distribute(core: &mut Core, horizontal: bool) -> bool {
	let axis = Axis(horizontal);
	let mut items = boxes(core);
	let (first, last) = loop {
		if items.len() < 3 {
			return false;
		}
		let least = |key: &dyn Fn(DRect) -> f64| {
			(0..items.len())
				.min_by(|&i, &j| key(items[i].1).total_cmp(&key(items[j].1)))
				.unwrap_or(0)
		};
		let first = least(&|r| axis.start(r));
		let last = least(&|r| -axis.end(r));
		if first != last {
			break (first, last);
		}
		items.swap_remove(first);
	};
	let (first_box, last_box) = (items[first].1, items[last].1);
	let mut middle: Vec<(Id, DRect)> = items
		.iter()
		.enumerate()
		.filter(|&(i, _)| i != first && i != last)
		.map(|(_, &item)| item)
		.collect();
	middle.sort_by(|a, b| {
		axis
			.start(a.1)
			.total_cmp(&axis.start(b.1))
			.then(a.0.cmp(&b.0))
	});
	let room = axis.start(last_box) - axis.end(first_box);
	let filled: f64 = middle.iter().map(|&(_, r)| axis.len(r)).sum();
	let gap = (room - filled) / (middle.len() + 1) as f64;
	let mut at = axis.end(first_box) + gap;
	let ops = middle
		.iter()
		.filter_map(|&(id, r)| {
			let d = at - axis.start(r);
			at += axis.len(r) + gap;
			moved(core, id, axis.along(d))
		})
		.collect();
	step(core, ops)
}

/// Lines two or more selected shapes up in their order along the axis,
/// each [`GAP`] after the one before, the first staying put.
pub fn stack(core: &mut Core, horizontal: bool) -> bool {
	let axis = Axis(horizontal);
	let mut items = boxes(core);
	if items.len() < 2 {
		return false;
	}
	items.sort_by(|a, b| {
		axis
			.start(a.1)
			.total_cmp(&axis.start(b.1))
			.then(a.0.cmp(&b.0))
	});
	let mut at = axis.end(items[0].1) + GAP;
	let ops = items[1..]
		.iter()
		.filter_map(|&(id, r)| {
			let d = at - axis.start(r);
			at += axis.len(r) + GAP;
			moved(core, id, axis.along(d))
		})
		.collect();
	step(core, ops)
}

/// Packs two or more selected shapes into a compact, roughly square block
/// [`GAP`] apart, centered where they were (tallest first, each in the
/// first free space that holds it: potpack's shelf packing).
pub fn pack(core: &mut Core) -> bool {
	let mut items = boxes(core);
	if items.len() < 2 {
		return false;
	}
	let Some(all) = items.iter().map(|(_, r)| *r).reduce(|a, b| a.union(&b)) else {
		return false;
	};
	let area: f64 = items.iter().map(|(_, r)| r.w * r.h).sum();
	items.sort_by(|a, b| {
		b.1.h
			.total_cmp(&a.1.h)
			.then(b.1.w.total_cmp(&a.1.w))
			.then(a.0.cmp(&b.0))
	});
	let widest = items.iter().map(|(_, r)| r.w).fold(0.0, f64::max);
	let width = (area / 0.95).sqrt().ceil().max(widest);
	// A space may shrink below zero width as items are placed; keep the raw box.
	let mut spaces = vec![DRect { w: width, h: f64::INFINITY, ..all }];
	let mut placed: Vec<(Id, DRect, DVec2)> = Vec::with_capacity(items.len());
	for &(id, r) in &items {
		let Some(i) = (0..spaces.len())
			.rev()
			.find(|&i| r.w <= spaces[i].w && r.h <= spaces[i].h)
		else {
			continue;
		};
		let s = spaces[i];
		placed.push((id, r, s.origin()));
		let fits = |a: f64, b: f64| (a - b).abs() < 1e-9;
		if fits(r.w, s.w) && fits(r.h, s.h) {
			spaces.swap_remove(i);
		} else if fits(r.h, s.h) {
			spaces[i].x += r.w + GAP;
			spaces[i].w -= r.w + GAP;
		} else if fits(r.w, s.w) {
			spaces[i].y += r.h + GAP;
			spaces[i].h -= r.h + GAP;
		} else {
			spaces.push(DRect { x: s.x + r.w + GAP, w: s.w - (r.w + GAP), ..s });
			spaces[i].y += r.h + GAP;
			spaces[i].h -= r.h + GAP;
		}
	}
	let Some(after) = placed
		.iter()
		.map(|&(_, r, at)| DRect::from_origin_size(at, r.size()))
		.reduce(|a, b| a.union(&b))
	else {
		return false;
	};
	let recenter = all.center() - after.center();
	let ops = placed
		.iter()
		.filter_map(|&(id, r, at)| moved(core, id, at - r.origin() + recenter))
		.collect();
	step(core, ops)
}

/// Stretches two or more selected shapes along the axis to the span of
/// their union box, keeping their other extent. Shapes turned off the
/// axes stay as they are (a stretch would shear them).
pub fn stretch(core: &mut Core, horizontal: bool) -> bool {
	let axis = Axis(horizontal);
	let items = boxes(core);
	if items.len() < 2 {
		return false;
	}
	let Some(all) = items.iter().map(|(_, r)| *r).reduce(|a, b| a.union(&b)) else {
		return false;
	};
	let square = |id: Id| {
		let turns = core.page_rotation(Some(id)) / FRAC_PI_2;
		(turns - turns.round()).abs() < 1e-6
	};
	let mut ops = Vec::new();
	for &(id, r) in &items {
		let leaves = core.leaves(&[id]);
		if axis.len(r) <= 1e-9 || !leaves.iter().all(|&l| square(l)) {
			continue;
		}
		let k = axis.len(all) / axis.len(r);
		if (k - 1.0).abs() < 1e-9 && (axis.start(all) - axis.start(r)).abs() < 1e-9 {
			continue;
		}
		// Page x (or y) from `r`'s span onto `all`'s.
		let (s, o) = (axis.start(r), axis.start(all));
		let m = if horizontal {
			DAffine2::from_cols_array(&[k, 0.0, 0.0, 1.0, o - s * k, 0.0])
		} else {
			DAffine2::from_cols_array(&[1.0, 0.0, 0.0, k, 0.0, o - s * k])
		};
		for leaf in leaves {
			if let Some(shape) = core.doc.shape(leaf) {
				let t = core.doc.transform(leaf);
				ops.push(Op::Put(transform::scale(core, shape, t, &m, false)));
			}
		}
	}
	step(core, ops)
}

/// Turns the selection a 15° step about its box's center, clockwise or
/// not: a selection turned off the steps first lands on the next one.
pub fn rotate(core: &mut Core, clockwise: bool) -> bool {
	let ids = movable(core);
	let Some(corners) = core.box_corners(&ids) else {
		return false;
	};
	let pivot = (corners[0] + corners[2]) * 0.5;
	let offset = (corners[1] - corners[0]).to_angle().rem_euclid(ROTATE_STEP);
	let on_step = offset < 1e-6 || ROTATE_STEP - offset < 1e-6;
	let angle = match (clockwise, on_step) {
		(true, true) => ROTATE_STEP,
		(true, false) => ROTATE_STEP - offset,
		(false, true) => -ROTATE_STEP,
		(false, false) => -offset,
	};
	let ops = ids
		.iter()
		.filter_map(|&id| core.doc.shape(id))
		.map(|s| Op::Put(transform::rotate(core, s, pivot, angle)))
		.collect();
	step(core, ops)
}

/// Groups two or more selected siblings: a group at the members' box
/// corner, at the topmost member's place in paint order, members rebased
/// into it. Selects the group.
pub fn group(core: &mut Core) -> bool {
	let ids = movable(core);
	if ids.len() < 2 {
		return false;
	}
	let parent = core.parent(ids[0]);
	if ids.iter().any(|&id| core.parent(id) != parent) {
		return false;
	}
	let to_parent = core.parent_transform(parent).inverse();
	let corner = ids
		.iter()
		.filter_map(|&id| core.page_frame(id))
		.flat_map(|r| r.corners())
		.map(|p| to_parent.transform_point2(p))
		.reduce(DVec2::min)
		.unwrap_or_default();
	let mut members: Vec<Shape> = ids
		.iter()
		.filter_map(|&id| core.doc.shape(id).cloned())
		.collect();
	members.sort_by(|a, b| a.index.cmp(&b.index).then(a.id.cmp(&b.id)));
	let Some(top) = members.last() else {
		return false;
	};
	let mut g = Shape::new(core.ids.mint(), top.index.clone(), Kind::Group);
	g.parent = parent;
	g.x = corner.x;
	g.y = corner.y;
	let mut ops = vec![Op::Put(g.clone())];
	for m in members {
		ops.push(Op::Put(Shape { parent: Some(g.id), x: m.x - g.x, y: m.y - g.y, ..m }));
	}
	let done = step(core, ops);
	core.set_selection(vec![g.id]);
	done
}

/// Dissolves the selected groups: their children move to each group's
/// parent where it sat in paint order, keeping their page placement and
/// opacity. Selects the released children.
pub fn ungroup(core: &mut Core) -> bool {
	let groups: Vec<Id> = movable(core)
		.into_iter()
		.filter(|&id| matches!(core.doc.shape(id).map(|s| &s.kind), Some(Kind::Group)))
		.collect();
	let mut ops = Vec::new();
	let mut released = Vec::new();
	for gid in &groups {
		let Some(g) = core.doc.shape(*gid).cloned() else {
			continue;
		};
		let parent = core.parent(*gid);
		let siblings = core.doc.children(parent);
		let at = siblings.iter().position(|id| id == gid).unwrap_or(0);
		let key = |i: Option<usize>| {
			i.and_then(|i| siblings.get(i))
				.and_then(|&id| core.doc.shape(id))
				.map(|s| s.index.clone())
		};
		let (lo, hi) = (key(at.checked_sub(1)), key(Some(at + 1)));
		let kids: Vec<Id> = core.doc.children(Some(*gid)).to_vec();
		let keys = ZIndex::n_between(lo.as_ref(), hi.as_ref(), kids.len());
		let place = DAffine2::from_angle_translation(g.rotation, DVec2::new(g.x, g.y));
		for (kid, index) in kids.iter().zip(keys) {
			let Some(k) = core.doc.shape(*kid) else {
				continue;
			};
			let p = place.transform_point2(DVec2::new(k.x, k.y));
			ops.push(Op::Put(Shape {
				parent,
				index,
				x: p.x,
				y: p.y,
				rotation: k.rotation + g.rotation,
				opacity: k.opacity * g.opacity,
				..k.clone()
			}));
			released.push(*kid);
		}
		ops.push(Op::Remove(*gid));
	}
	let done = step(core, ops);
	if done {
		core.set_selection(released);
	}
	done
}

/// Locks the selection and lets go of it (locked shapes ignore the
/// pointer), or unlocks it when every selected shape is locked.
pub fn toggle_lock(core: &mut Core) -> bool {
	let ids = core.roots(&core.selection);
	let lock = !ids
		.iter()
		.all(|&id| core.doc.shape(id).is_some_and(|s| s.locked));
	let ops = ids
		.iter()
		.filter_map(|&id| core.doc.shape(id))
		.filter(|s| s.locked != lock)
		.map(|s| Op::Put(Shape { locked: lock, ..s.clone() }))
		.collect();
	let done = step(core, ops);
	if done && lock {
		core.set_selection(Vec::new());
	}
	done
}

/// Whether any shape on the canvas is locked.
#[must_use]
pub fn any_locked(core: &Core) -> bool {
	core.doc.records().shapes().any(|s| s.locked)
}

/// Unlocks every locked shape on the canvas.
pub fn unlock_all(core: &mut Core) -> bool {
	let ops = core
		.doc
		.records()
		.shapes()
		.filter(|s| s.locked)
		.map(|s| Op::Put(Shape { locked: false, ..s.clone() }))
		.collect();
	step(core, ops)
}

/// Mirrors the selection about its box's center.
pub fn flip(core: &mut Core, horizontal: bool) -> bool {
	let ids = movable(core);
	let Some(center) = core.union_frame(&ids).map(|r| r.center()) else {
		return false;
	};
	let ops = core
		.leaves(&ids)
		.into_iter()
		.filter_map(|id| core.doc.shape(id))
		.map(|s| Op::Put(transform::flip(core, s, horizontal, center)))
		.collect();
	step(core, ops)
}
