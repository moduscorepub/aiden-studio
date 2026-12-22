//! Keyboard navigation between shapes (tldraw's): Tab and ⇧Tab step
//! through the shapes at the selection's level in reading order, ⌘ with an
//! arrow goes to the nearest shape that way, ⌘⇧↓ goes into the selected
//! group and ⌘⇧↑ back out. Locked shapes are reachable, so the keyboard
//! can select them to unlock them. A shape out of view glides into it.

use std::f64::consts::PI;

use aiden_math::DVec2;

use super::{Core, commands};
use crate::{
	geom::DRect,
	model::{Id, Kind},
};

/// Centers closer than this vertically (page units) read as one row.
const ROW: f64 = 100.0;

/// Within a row, the shape after next goes first when it is this much
/// closer and at most this far off level (radians, 20°).
const SHALLOW: f64 = PI / 9.0;

/// The shapes at the selection's level (the entered group's children, or
/// the selection's siblings) with their page boxes.
fn level(core: &Core) -> Vec<(Id, DRect)> {
	let parent = core
		.selection
		.first()
		.map_or(core.focus, |&id| core.parent(id));
	boxed(core, core.doc.children(parent))
}

/// `ids` with their page boxes, those without one left out.
fn boxed(core: &Core, ids: &[Id]) -> Vec<(Id, DRect)> {
	ids.iter()
		.filter_map(|&id| Some((id, core.page_frame(id)?)))
		.collect()
}

/// `shapes` in reading order: rows top to bottom by their centers, each
/// left to right.
fn reading(shapes: &[(Id, DRect)]) -> Vec<Id> {
	let mut items: Vec<(Id, DVec2)> = shapes.iter().map(|&(id, r)| (id, r.center())).collect();
	items.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.0.cmp(&b.0)));
	let mut rows: Vec<Vec<(Id, DVec2)>> = Vec::new();
	for item in items {
		let row = rows.iter_mut().rev().find(|row| {
			row.last()
				.is_some_and(|last| (item.1.y - last.1.y).abs() < ROW)
		});
		match row {
			Some(row) => row.push(item),
			None => rows.push(vec![item]),
		}
	}
	for row in &mut rows {
		row.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.0.cmp(&b.0)));
		for i in 0..row.len().saturating_sub(2) {
			let (at, next, after) = (row[i].1, row[i + 1].1, row[i + 2].1);
			let off = (after - at).to_angle().abs();
			if at.distance_squared(after) < at.distance_squared(next) * 0.9 && off <= SHALLOW {
				row.swap(i + 1, i + 2);
			}
		}
	}
	rows.into_iter().flatten().map(|(id, _)| id).collect()
}

/// Selects `id` alone and glides it into view when it is not wholly in
/// it (at the current zoom when it fits).
fn reveal(core: &mut Core, id: Id) {
	core.set_selection(vec![id]);
	let Some(bounds) = core.page_frame(id) else {
		return;
	};
	let (lo, hi) = (core.page(DVec2::ZERO), core.page(core.view));
	let view = DRect::from_corners(lo, hi);
	if !view.contains_rect(&bounds) {
		commands::frame(core, bounds, core.camera.zoom);
	}
}

/// Tab: selects the next shape in reading order (`forward`), else the
/// previous, wrapping; from no selection, the first (or last). Whether
/// there was a shape to go to.
pub fn step(core: &mut Core, forward: bool) -> bool {
	let order = reading(&level(core));
	if order.is_empty() {
		return false;
	}
	let at = order.iter().position(|id| core.selection.contains(id));
	let n = order.len();
	let next = match (at, forward) {
		(Some(i), true) => (i + 1) % n,
		(Some(i), false) => (i + n - 1) % n,
		(None, true) => 0,
		(None, false) => n - 1,
	};
	reveal(core, order[next]);
	true
}

/// ⌘ with an arrow: selects the shape nearest the selected one in
/// direction `dir` (a unit axis), favoring shapes in line with it. Whether
/// a shape was selected (nothing lies that way: the selection stays).
pub fn toward(core: &mut Core, dir: DVec2) -> bool {
	let shapes = level(core);
	let Some(current) = reading(&shapes)
		.into_iter()
		.find(|id| core.selection.contains(id))
	else {
		return false;
	};
	let Some(from) = shapes
		.iter()
		.find(|(id, _)| *id == current)
		.map(|(_, r)| r.center())
	else {
		return false;
	};
	let best = shapes
		.iter()
		.filter(|(id, _)| *id != current)
		.filter_map(|&(id, r)| {
			let d = r.center() - from;
			let along = d.dot(dir);
			let across = d.perp_dot(dir).abs();
			// Ahead, and within about 63° of the direction.
			(along > 0.0 && across < along * 2.0).then(|| {
				let distance = d.length();
				let degrees = d.angle_to(dir).abs().to_degrees();
				let score = distance + across * 2.0 + (distance - along) * 1.5 + degrees * 0.5;
				(id, score)
			})
		})
		.min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
	match best {
		Some((id, _)) => {
			reveal(core, id);
			true
		},
		None => false,
	}
}

/// ⌘⇧↓: enters the selected group and selects its first child in reading
/// order. Whether the selection was a group with children.
pub fn into_group(core: &mut Core) -> bool {
	let [group] = core.selection.as_slice() else {
		return false;
	};
	let group = *group;
	if !matches!(core.doc.shape(group).map(|s| &s.kind), Some(Kind::Group)) {
		return false;
	}
	let Some(&first) = reading(&boxed(core, core.doc.children(Some(group)))).first() else {
		return false;
	};
	core.focus = Some(group);
	reveal(core, first);
	true
}

/// ⌘⇧↑: leaves the entered group, selecting it. Whether there was one.
pub fn out_of_group(core: &mut Core) -> bool {
	let Some(group) = core.focus else {
		return false;
	};
	core.focus = core.parent(group);
	reveal(core, group);
	true
}
