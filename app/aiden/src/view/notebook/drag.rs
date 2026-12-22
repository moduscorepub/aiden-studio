//! Reordering cells by dragging their gutter: the cell lifts and follows
//! the pointer, a line shows where it lands, and on release it moves there
//! (one undoable move) while its neighbours glide to their new places
//! (FLIP). A press that doesn't travel is a click: it selects the cell (⇧
//! extends the selection).
//!
//! On the phone the handle is the ≡ in the cell's card header (a selected
//! Markdown or raw cell, which has none, wears it on its top right corner,
//! `notebook-phone.css`): the press
//! selects the cell, past the slop it lifts (1.03 and a shadow,
//! `notebook-phone.css`) with a light impact, and instead of a line its
//! neighbours slide aside to open the slot it would land in (on snappy, the
//! CSS transition of `.nb-cells.reordering`). On release the neighbours are
//! already where the move puts them; the cell settles into its slot on
//! smooth, with a light impact.

use std::collections::HashMap;

use aiden_kit::{
	drag::{self, Arm, AutoScroll, Axis},
	motion::{FlipMotion, OUT, flip_spring, timing},
};
use aiden_ui::{
	NodeId,
	anim::Fill,
	css::{Property as P, Transform},
	gfx::{Rect, Vec2},
};

use super::{Focus, NotebookView, cells::CellAction};
use crate::view::{
	Aiden, phone,
	touch::{self, Haptic},
};

/// How far (px) a press travels before it is a drag.
const SLOP: f32 = 4.0;

/// How long neighbours glide into place (ms).
const GLIDE_MS: f64 = 260.0;

/// Snappy (.4 s, bounce .15) as stiffness and damping (unit mass: ω = 2π /
/// .4, ζ = .85): the phone's moves (↑ ↓, Move up / down) glide on it.
const SNAPPY: (f64, f64) = (246.74, 26.70);

/// Smooth (.5 s, no bounce): a dropped cell settles into its slot on it.
const SMOOTH: (f64, f64) = (157.91, 25.13);

/// A gutter press in progress.
pub struct Drag {
	/// The cell pressed.
	key:     u32,
	/// The pointer's y at the press.
	y0:      f32,
	/// The armed press and its movement threshold.
	arm:     Arm,
	/// It became a drag.
	moving:  bool,
	/// The index it would land at.
	target:  usize,
	/// ⇧ was held at the press.
	shift:   bool,
	/// The last pointer position and edge-scroll timer state.
	pointer: Vec2,
	/// Edge-scroll state.
	scroll:  AutoScroll,
	/// The phone's slide-aside reorder (`None`: the desktop's line).
	slide:   Option<Slide>,
}

impl Drag {
	/// Whether the press passed slop and is actively dragging.
	pub(super) const fn is_moving(&self) -> bool {
		self.moving
	}
}

/// The phone's drag: the cells' places at the pickup and how far each
/// neighbour slid aside.
struct Slide {
	/// The pointer's y at the press, in the list's px.
	y0:      f32,
	/// Each cell's top and height in the list's px at the pickup, in order
	/// (empty until the press became a drag).
	slots:   Vec<(u32, f32, f32)>,
	/// How far a neighbour slides to make room: the dragged cell's height
	/// and the gap after it.
	room:    f32,
	/// The offsets set on the neighbours.
	offsets: HashMap<u32, f32>,
}

/// A press on cell `key`'s gutter (on the phone, its card's ≡) of block
/// `id`. The press handler already captured the pointer.
pub fn down(app: &mut Aiden, id: u64, key: u32, x: f32, y: f32, shift: bool) {
	let on_phone = phone::on(app);
	let list_y = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
		.map_or(0.0, |v| {
			let list = v.list(&app.ui);
			app.ui.rect(list).raw().y
		});
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
	else {
		return;
	};
	if on_phone
		&& let Some(model) = &mut view.model
		&& let Some(index) = model.index(key)
	{
		// The handle moves its own cell: the cell becomes the selection.
		model.select(index);
	}
	view.drag = Some(Drag {
		key,
		y0: y,
		arm: Arm::new(Vec2::new(x, y), SLOP, Axis::Vertical),
		moving: false,
		target: 0,
		shift,
		pointer: Vec2::new(x, y),
		scroll: AutoScroll::default(),
		slide: on_phone.then(|| Slide {
			y0:      y - list_y,
			slots:   Vec::new(),
			room:    0.0,
			offsets: HashMap::new(),
		}),
	});
	if on_phone {
		app.render();
	}
}

/// The pointer moved with the gutter held: past the slop the cell lifts
/// and follows it; the drop line marks the gap it would land in (on the
/// phone, the neighbours slide aside to open it).
pub fn moved(app: &mut Aiden, id: u64, x: f32, y: f32) {
	let mut lifted = false;
	{
		let Aiden { ui, stage, .. } = &mut *app;
		let Some(view) = stage.registered_mut::<crate::view::notebook::NotebookView>(id) else {
			return;
		};
		let list = view.list(ui);
		let scroll = view.scroll(ui);
		let NotebookView { drag, views, model, .. } = view;
		let (Some(drag), Some(model)) = (drag.as_mut(), model.as_ref()) else {
			return;
		};
		let dy = y - drag.y0;
		if !drag.moving && !drag.arm.advance(Vec2::new(x, y)) {
			return;
		}
		let Some(me) = views.get(drag.key).map(|v| v.root) else {
			return;
		};
		if !drag.moving {
			drag.moving = true;
			lifted = true;
			ui.add_class(me, "lifted");
			ui.focus(scroll);
			if let Some(slide) = &mut drag.slide {
				let origin = ui.rect(list).raw().y;
				slide.slots = model
					.cells
					.iter()
					.filter_map(|c| {
						let r = ui.rect(views.get(c.key)?.root).raw();
						Some((c.key, r.y - origin, r.h))
					})
					.collect();
				let mut laid = slide.slots.iter().filter(|s| s.2 > 0.0);
				let gap = laid
					.next()
					.zip(laid.next())
					.map_or(0.0, |(first, next)| (next.1 - first.1 - first.2).max(0.0));
				let h = slide
					.slots
					.iter()
					.find(|s| s.0 == drag.key)
					.map_or(0.0, |s| s.2);
				slide.room = h + gap;
				ui.add_class(list, "reordering");
			}
		}
		if let Some(slide) = &mut drag.slide {
			let origin = ui.rect(list).raw().y;
			let zoom = ui.current_zoom(list).max(0.01);
			let py = y - origin;
			ui.style(me)
				.set(P::Transform, Transform::translate_y((py - slide.y0) / zoom));
			drag.target = slide_target(slide, drag.key, py);
			let from = slide.slots.iter().position(|s| s.0 == drag.key);
			for (j, &(key, _, h)) in slide.slots.iter().enumerate() {
				if key == drag.key || h <= 0.0 {
					continue;
				}
				let offset = match from {
					Some(from) if from < j && j < drag.target => -slide.room,
					Some(from) if drag.target <= j && j < from => slide.room,
					_ => 0.0,
				};
				let was = slide.offsets.get(&key).copied().unwrap_or(0.0);
				if (was - offset).abs() < 0.5 {
					continue;
				}
				slide.offsets.insert(key, offset);
				if let Some(cv) = views.get(key) {
					ui.style(cv.root)
						.set(P::Transform, Transform::translate_y(offset / zoom));
				}
			}
		} else {
			ui.style(me).set(P::Transform, Transform::translate_y(dy));
			// The gap under the pointer: before the first cell whose middle is
			// below it.
			let mut target = model.cells.len();
			let mut line_y = None;
			for (i, cell) in model.cells.iter().enumerate() {
				let Some(cv) = views.get(cell.key) else {
					continue;
				};
				if cell.key == drag.key {
					continue;
				}
				let r = ui.rect(cv.root).raw();
				if r.h <= 0.0 {
					continue;
				}
				if drag::row_zone(y, r.y, r.h, 0.0) == drag::Zone::Before {
					target = i;
					line_y = Some(r.y);
					break;
				}
				line_y = Some(r.y + r.h);
			}
			drag.target = target;
			let origin = ui.rect(list).raw();
			drop_line(ui, list, line_y.map(|y| y - origin.y - 1.0));
		}
		let r = ui.rect(scroll).raw();
		let zoom = ui.zoom_of(scroll);
		drag.pointer = Vec2::new(x, y);
		let speed = drag::edge_speed(y, r.y, r.h, zoom.factor(), 24.0, 14.0);
		drag.scroll.update(ui, me, speed, move |doc| {
			doc.emit(me, CellAction::DragScroll);
		});
	}
	if lifted {
		super::sync_assist(app, id);
		touch::haptic(app, Haptic::Light);
	}
}

/// The index the dragged cell `key` would land at with the pointer at `y`
/// (the list's px): before the first other cell whose middle, where it was
/// at the pickup, is below the pointer.
fn slide_target(slide: &Slide, key: u32, y: f32) -> usize {
	slide
		.slots
		.iter()
		.position(|&(k, top, h)| k != key && h > 0.0 && y < top + h / 2.0)
		.unwrap_or(slide.slots.len())
}

/// A retained overlay of the cell list, separate from its keyed rows.
fn drop_line(doc: &mut aiden_ui::Document, list: NodeId, y: Option<f32>) {
	let mut line = None;
	aiden_ui::ui!(patch doc, list =>
		<div>
			if y.is_some() {
				<div ref={&mut line} class="nb-drop" aria-hidden="true"/>
			}
		</div>
	);
	if let (Some(line), Some(y)) = (line, y) {
		doc.style(line).set(P::Top, y);
	}
}

/// Scrolls and refreshes the target while the pointer stays at an edge.
pub(super) fn tick(app: &mut Aiden, id: u64, key: u32, owner: NodeId) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
	else {
		return;
	};
	let scroll = view.scroll(&app.ui);
	let Some(drag) = view.drag.as_mut().filter(|drag| drag.key == key) else {
		return;
	};
	let speed = drag.scroll.tick();
	if speed == 0.0 || !drag.moving {
		return;
	}
	if drag::scroll(&mut app.ui, scroll, speed) {
		app.ui.after_layout(owner, move |doc| {
			doc.emit(owner, CellAction::DragRefresh);
		});
		return;
	}
	refresh(app, id, key);
}

/// Re-read the pointer after layout: a newer move or a release may already
/// have superseded the one that started the scroll.
pub(super) fn refresh(app: &mut Aiden, id: u64, key: u32) {
	if let Some(drag) = app
		.stage
		.registered::<NotebookView>(id)
		.and_then(|view| view.drag.as_ref())
		.filter(|drag| drag.key == key && drag.moving)
	{
		let pointer = drag.pointer;
		moved(app, id, pointer.x, pointer.y);
	}
}

/// Retire the capture and clear offsets before a reload, undo or deletion
/// unmounts the pressed generation of the keyed cell.
pub(super) fn cancel_replaced(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<NotebookView>(id) else {
		return;
	};
	let Some(drag) = &view.drag else {
		return;
	};
	if view
		.model
		.as_ref()
		.and_then(|m| m.get(drag.key))
		.is_none_or(|cell| {
			view
				.views
				.get(drag.key)
				.is_none_or(|cv| cv.generation != cell.generation)
		}) {
		cancel(app, id);
	}
}

/// Cancels a gutter press or drag without changing the model.
pub fn cancel(app: &mut Aiden, id: u64) -> bool {
	let Some(drag) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.drag.take())
	else {
		return false;
	};
	let moving = drag.moving;
	super::sync_assist(app, id);
	finish(app, id, drag::Finish::Cancel(drag));
	moving
}

/// The gutter released: a drag moves the cell where its line was; a click
/// selects the cell.
pub fn up(app: &mut Aiden, id: u64) {
	let Some(drag) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.drag.take())
	else {
		return;
	};
	super::sync_assist(app, id);
	finish(app, id, drag::Finish::Commit(drag));
}

/// Dispatches the drag's model action or cancellation.
fn finish(app: &mut Aiden, id: u64, outcome: drag::Finish<Drag>) {
	drag::finish(
		app,
		outcome,
		move |app, drag| commit(app, id, drag),
		move |app, drag| {
			clean(app, id, &drag);
			app.ui.release_pointer_capture();
		},
		None,
	);
}

/// Removes the drop line and lifted styling, and puts slid neighbours
/// back.
fn clean(app: &mut Aiden, id: u64, drag: &Drag) {
	let mut scroll = drag.scroll;
	scroll.stop(&mut app.ui);
	let Some(view) = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
	else {
		return;
	};
	let list = view.list(&app.ui);
	if let Some(slide) = &drag.slide {
		// Off before the offsets go, so the neighbours don't glide back.
		app.ui.remove_class(list, "reordering");
		for cell in slide.offsets.keys().filter_map(|k| view.views.get(*k)) {
			app.ui.style(cell.root).clear(P::Transform);
		}
	} else if drag.moving {
		drop_line(&mut app.ui, list, None);
	}
	if let Some(cell) = view.views.get(drag.key) {
		app.ui.remove_class(cell.root, "lifted");
		app.ui.style(cell.root).clear(P::Transform);
	}
}

/// Commits the move or the click selection.
fn commit(app: &mut Aiden, id: u64, drag: Drag) {
	if drag.moving && drag.slide.is_some() {
		settle(app, id, drag);
		return;
	}
	clean(app, id, &drag);
	if !drag.moving {
		if let Some(view) = app
			.stage
			.registered_mut::<crate::view::notebook::NotebookView>(id)
			&& let Some(model) = &mut view.model
			&& let Some(index) = model.index(drag.key)
		{
			if drag.shift {
				model.extend(index);
			} else {
				model.select(index);
			}
			view.refocus = Some(Focus::List);
		}
		app.render();
		return;
	}
	glide(app, id, |app| place(app, id, &drag));
}

/// Moves the dragged cell (with the selection it is in) to the drag's
/// target in block `id`, and renders.
fn place(app: &mut Aiden, id: u64, drag: &Drag) {
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::notebook::NotebookView>(id)
		&& let Some(model) = &mut view.model
		&& let Some(from) = model.index(drag.key)
	{
		// The selection moves with the dragged cell when it is in it.
		let range = if model.selected().contains(&from) {
			model.selected()
		} else {
			from..from + 1
		};
		let to = if drag.target > range.start {
			drag.target.saturating_sub(range.len())
		} else {
			drag.target
		};
		let delta = isize::try_from(to).unwrap_or(0) - isize::try_from(range.start).unwrap_or(0);
		if delta != 0 {
			model.shift(range.clone(), delta);
		}
		if (!range.contains(&from) || range.len() == 1)
			&& let Some(i) = model.index(drag.key)
		{
			model.select(i);
		}
		view.refocus = Some(Focus::List);
	}
	app.render();
}

/// The phone's drop: the neighbours already stand where the move puts
/// them, so they stay; the dragged cell settles from under the finger into
/// its slot.
fn settle(app: &mut Aiden, id: u64, drag: Drag) {
	let me = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
		.and_then(|v| v.views.get(drag.key))
		.map(|v| v.root);
	// Where the lifted cell shows, by its middle (it is scaled).
	let held = me.map(|n| {
		let r = app.ui.rect(n).raw();
		r.y + r.h / 2.0
	});
	clean(app, id, &drag);
	place(app, id, &drag);
	if let (Some(me), Some(held)) = (me, held) {
		let to = app.ui.rect(me).raw();
		let from = Rect { y: held - to.h / 2.0, ..to };
		let zoom = app.ui.current_zoom(me).max(0.01);
		let local = |r: Rect| Rect::from_origin_size(r.origin() / zoom, r.size() / zoom);
		flip_spring(&mut app.ui, me, local(from), local(to), SMOOTH, Fill::Backwards);
	}
	touch::haptic(app, Haptic::Light);
}

/// Runs `change` (a move) on block `id`, then every cell that changed place
/// glides from where it was, on transform alone (on the phone, on snappy);
/// returns what `change` returns.
pub fn glide<R>(app: &mut Aiden, id: u64, change: impl FnOnce(&mut Aiden) -> R) -> R {
	let Some(root) = app
		.stage
		.registered::<crate::view::notebook::NotebookView>(id)
		.map(|v| v.root)
	else {
		return change(app);
	};
	let cells = |app: &Aiden| -> Vec<(u32, NodeId)> {
		app.stage
			.registered::<crate::view::notebook::NotebookView>(id)
			.map_or_default(|v| v.views.iter().map(|(k, c)| (*k, c.root)).collect())
	};
	let before: HashMap<u32, Rect> = cells(app)
		.into_iter()
		.map(|(k, node)| (k, app.ui.rect(node).raw()))
		.collect();
	let motion = if phone::on(app) {
		FlipMotion::Spring(SNAPPY, Fill::Backwards)
	} else {
		FlipMotion::Eased(timing(GLIDE_MS, OUT, Fill::Backwards))
	};
	let out = change(app);
	if !app.ui.contains(root) {
		return out;
	}
	let zoom = app.ui.current_zoom(root);
	let local = |r: Rect| Rect::from_origin_size(r.origin() / zoom, r.size() / zoom);
	for (key, node) in cells(app) {
		let Some(&was) = before.get(&key) else {
			continue;
		};
		let at = app.ui.rect(node).raw();
		if was.h > 0.0 && at.h > 0.0 {
			motion.play(&mut app.ui, node, local(was), local(at));
		}
	}
	out
}
