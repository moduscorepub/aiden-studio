//! Input on a Workplane: the plane under the sheets pans and zooms, a
//! double-click on it opens the dispatcher there, its keys steer the
//! camera, a sheet moves by its header, and a sheet or tile is sized by
//! its right and bottom sides.
//!
//! A press on the plane or on a sheet's header captures the pointer on the
//! surface (`.tn-wp`), so the moves and the release reach it wherever the
//! pointer goes. Zoom gestures are heard on the stage before whatever lies
//! under the pointer ([`attach`]): a pinch over a sheet zooms the plane, as
//! one over the plane does.

use aiden_kit::motion::plane::Cam;
use aiden_math::{Size, Vec2};
use aiden_termview::GridMenu;
use aiden_ui::{Document, Event, EventKind, Key, NodeId, PointerButton};

use super::{
	Aiden, bar, frame_all, local, magnify, redraw, shown, smart_magnify, steer, tab_of, zoom_by,
	zoom_key,
};
use crate::{layout::Tile, view::menus};

/// How far a press travels before it pans the plane or moves a sheet (px).
const SLOP: f32 = 4.0;
/// How far an arrow key pans (px on the stage).
const KEY_PAN: f32 = 96.0;
/// How much one wheel notch zooms with ⌘ or Ctrl held: the exponent per
/// px of wheel travel.
const WHEEL_ZOOM: f32 = 0.01;

/// A press on the plane that pans it once it travels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pan {
	/// Where the pointer went down (window px).
	press: Vec2,
	/// Where the camera looked then.
	from:  Vec2,
	/// It traveled past [`SLOP`].
	moved: bool,
}

/// A press on a sheet's header that moves the sheet once it travels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
	/// The sheet.
	pub(super) pane: u64,
	/// Where the pointer went down (window px).
	press:           Vec2,
	/// Where the sheet lay then.
	from:            Vec2,
	/// Where it lies under the pointer now.
	pub(super) at:   Vec2,
	/// It traveled past [`SLOP`].
	moved:           bool,
}

/// A press on a card's resize grip that sizes the card as it travels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sizing {
	/// The sheet or tile.
	pub(super) pane: u64,
	/// It is a tile.
	pub(super) tile: bool,
	/// Where the pointer went down (window px).
	press:           Vec2,
	/// What the card measured then.
	from:            Size,
	/// The sides the grip moves: its width, its height.
	axes:            (bool, bool),
	/// What it measures under the pointer now.
	pub(super) now:  Size,
}

/// A press on a resize grip of pane `pane`, which lies on a plane.
///
/// The card is sized by its right and bottom sides (`axes`: which of them)
/// as the pointer travels. The picture in picture's grips, which every
/// pane wears, call it for a card.
pub fn size_press(app: &mut Aiden, pane: u64, axes: (bool, bool), ev: &mut Event) {
	let Some(id) = app.session.workplane_of(pane) else {
		return;
	};
	if ev.button != PointerButton::Primary {
		return;
	}
	ev.stop();
	ev.prevent();
	let from = tab_of(app, id).and_then(|tab| {
		let sheet = tab.sheet_of(pane)?;
		if sheet.pane == pane {
			return Some((sheet.size, false));
		}
		let tile = sheet.tiles.iter().find(|t| t.pane == pane)?;
		Some((tile.size, true))
	});
	let (Some((from, tile)), Some(view)) = (
		from,
		app.stage
			.registered_mut::<crate::view::workplane::WorkplaneView>(id),
	) else {
		return;
	};
	view.sizing = Some(Sizing { pane, tile, press: Vec2::new(ev.x, ev.y), from, axes, now: from });
	app.ui.set_pointer_capture(ev.current);
}

/// The pointer holding a resize grip of card `pane` moved: the card
/// measures what the pointer asks, within its limits.
pub fn size_move(app: &mut Aiden, pane: u64, ev: &mut Event) {
	let Some(id) = app.session.workplane_of(pane) else {
		return;
	};
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	let k = view.cam.k;
	let Some(sizing) = view.sizing.as_mut().filter(|s| s.pane == pane) else {
		return;
	};
	ev.stop();
	let by = (Vec2::new(ev.x, ev.y) - sizing.press) / k;
	// A tile's column stays centered on its sheet: it grows up as far as
	// down, so its bottom side keeps under the pointer at twice the travel.
	let tall = if sizing.tile { 2.0 } else { 1.0 };
	let want = Size::new(
		if sizing.axes.0 {
			sizing.from.w + by.x
		} else {
			sizing.from.w
		},
		if sizing.axes.1 {
			sizing.from.h + by.y * tall
		} else {
			sizing.from.h
		},
	);
	sizing.now = if sizing.tile { Tile::fit(want) } else { want };
	redraw(app, id);
}

/// The resize grip of card `pane` was let go: the session keeps the size.
pub fn size_release(app: &mut Aiden, pane: u64) {
	let Some(id) = app.session.workplane_of(pane) else {
		return;
	};
	let sizing = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
		.and_then(|view| view.sizing.take_if(|s| s.pane == pane));
	if let Some(sizing) = sizing {
		app.session.resize_card(pane, sizing.now);
		app.render();
	}
}

/// Wires Workplane `id`'s surface `root`: presses, moves and releases (its
/// own and a sheet header's, captured), the wheel, double-clicks and keys.
pub(super) fn install(ui: &mut Document, root: NodeId, id: u64) {
	ui.on(root, EventKind::PointerDown, move |doc, ev| {
		let secondary =
			ev.button == PointerButton::Secondary || (cfg!(target_os = "macos") && ev.mods.secondary);
		if secondary {
			ev.stop();
		} else if ev.button == PointerButton::Primary {
			doc.set_pointer_capture(root);
		}
		let (button, mods, x, y) = (ev.button, ev.mods, ev.x, ev.y);
		super::super::defer(doc, move |app| press(app, id, button, mods, x, y));
	});
	ui.on(root, EventKind::PointerMove, move |doc, ev| {
		let (x, y) = (ev.x, ev.y);
		super::super::defer(doc, move |app| moved(app, id, x, y));
	});
	for kind in [EventKind::PointerUp, EventKind::PointerCancel] {
		ui.on(root, kind, move |doc, _| {
			super::super::defer(doc, move |app| release(app, id));
		});
	}
	ui.on(root, EventKind::Wheel, move |doc, ev| {
		// The trackpad's scroll pans the plane instead of becoming a swipe.
		ev.prevent();
		let by = ev.delta;
		super::super::defer(doc, move |app| {
			steer(app, id, |view| {
				let k = view.cam.k;
				Cam { x: view.cam.x + by.x / k, y: view.cam.y + by.y / k, k }
			});
		});
	});
	ui.on(root, EventKind::DblClick, move |doc, ev| {
		let (x, y) = (ev.x, ev.y);
		super::super::defer(doc, move |app| {
			if let Some(at) = local(app, id, x, y) {
				bar::open(app, id, at, "");
			}
		});
	});
	ui.on(root, EventKind::KeyDown, move |doc, ev| {
		key(doc, root, id, ev);
	});
}

/// Wires the zoom gestures of whichever Workplane `stage` shows, in the
/// capture phase: a pinch, a two-finger double tap or a wheel turned with
/// ⌘ or Ctrl held zooms the plane wherever on its tab the pointer is, and
/// never reaches the sheet under it.
pub(super) fn attach(ui: &mut Document, stage: NodeId) {
	ui.on_capture(stage, EventKind::Magnify, move |doc, ev| {
		if !on_plane_doc(doc, stage, ev.target) {
			return;
		}
		ev.stop();
		ev.prevent();
		let (x, y, scale, phase) = (ev.x, ev.y, ev.scale, ev.phase);
		super::super::defer(doc, move |app| {
			if let Some(id) = shown(app)
				&& let Some(at) = local(app, id, x, y)
			{
				magnify(app, id, scale, phase, at);
			}
		});
	});
	ui.on_capture(stage, EventKind::SmartMagnify, move |doc, ev| {
		if !on_plane_doc(doc, stage, ev.target) {
			return;
		}
		ev.stop();
		ev.prevent();
		let (x, y) = (ev.x, ev.y);
		super::super::defer(doc, move |app| {
			if let Some(id) = shown(app)
				&& let Some(at) = local(app, id, x, y)
			{
				smart_magnify(app, id, at);
			}
		});
	});
	ui.on_capture(stage, EventKind::Wheel, move |doc, ev| {
		if !(ev.mods.primary || ev.mods.secondary) || !on_plane_doc(doc, stage, ev.target) {
			return;
		}
		ev.stop();
		ev.prevent();
		let (x, y, dy) = (ev.x, ev.y, ev.delta.y);
		super::super::defer(doc, move |app| {
			if let Some(id) = shown(app)
				&& let Some(at) = local(app, id, x, y)
			{
				zoom_by(app, id, (-dy * WHEEL_ZOOM).exp(), at);
			}
		});
	});
}

/// Whether `stage` currently shows a Workplane that should capture zoom
/// gestures targeting `target`: active over layer visible, not opening an
/// expanded surface, and not targeting the dispatcher or a glimpse.
fn on_plane_doc(doc: &Document, stage: NodeId, target: NodeId) -> bool {
	if doc
		.closest(target, ".tn-wp-bar, .tn-pane.glimpse")
		.is_some()
	{
		return false;
	}
	doc.query_all_in(stage, ".tn-wp-over:not(.off):not(.xp)")
		.is_ok_and(|overs| !overs.is_empty())
}

/// A press on the plane: the Workplane takes the focus and the keys; the
/// primary button starts a pan, the secondary opens the block's menu.
fn press(
	app: &mut Aiden,
	id: u64,
	button: PointerButton,
	mods: aiden_ui::Modifiers,
	x: f32,
	y: f32,
) {
	if app.session.focus_id() != Some(id) {
		app.session.focus(id);
		app.render();
	}
	if let Some(view) = app
		.stage
		.registered::<crate::view::workplane::WorkplaneView>(id)
	{
		view.focus(&mut app.ui);
	}
	let secondary =
		button == PointerButton::Secondary || (cfg!(target_os = "macos") && mods.secondary);
	if secondary {
		menus::pane_menu(app, id, GridMenu { x, y, ..GridMenu::default() });
		return;
	}
	if button != PointerButton::Primary {
		return;
	}
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	// A hand on the plane stops a flight where it is.
	view.flight = None;
	view.pan =
		Some(Pan { press: Vec2::new(x, y), from: Vec2::new(view.cam.x, view.cam.y), moved: false });
	app.ui.set_pointer_capture(view.root);
}

/// A press on the header of pane `pane`, which lies on a plane.
///
/// The pane takes the focus, and a sheet held by the primary button moves
/// with the pointer once it travels (a tile stays with its sheet). The
/// stage calls it in place of arming a drag between splits.
pub fn grab(app: &mut Aiden, pane: u64, ev: &mut Event) {
	let Some(id) = app.session.workplane_of(pane) else {
		return;
	};
	if app.session.focus_id() != Some(pane) {
		app.session.focus(pane);
		app.render();
	}
	let at = app
		.session
		.tabs
		.iter()
		.find_map(|t| t.sheet(pane))
		.map(|s| s.at);
	let (Some(at), Some(view)) = (
		at,
		app.stage
			.registered_mut::<crate::view::workplane::WorkplaneView>(id),
	) else {
		return;
	};
	if ev.button != PointerButton::Primary || ev.mods.secondary {
		return;
	}
	view.drag = Some(Drag { pane, press: Vec2::new(ev.x, ev.y), from: at, at, moved: false });
	app.ui.set_pointer_capture(view.root);
}

/// The captured pointer moved: the sheet held follows it on the plane, or
/// the plane pans under it.
fn moved(app: &mut Aiden, id: u64, x: f32, y: f32) {
	let at = Vec2::new(x, y);
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	let k = view.cam.k;
	if let Some(drag) = view.drag.as_mut() {
		let by = at - drag.press;
		if !drag.moved && by.length() <= SLOP {
			return;
		}
		drag.moved = true;
		drag.at = drag.from + by / k;
		redraw(app, id);
		return;
	}
	let Some(pan) = view.pan.as_mut() else {
		return;
	};
	let by = at - pan.press;
	if !pan.moved && by.length() <= SLOP {
		return;
	}
	if !pan.moved {
		pan.moved = true;
		app.ui.add_class(view.root, "panning");
	}
	let from = pan.from;
	steer(app, id, |view| {
		let k = view.cam.k;
		Cam { x: from.x - by.x / k, y: from.y - by.y / k, k }
	});
}

/// The captured pointer let go (or was taken away): a pan ends where it
/// is, and a sheet that moved lies where it was let go.
fn release(app: &mut Aiden, id: u64) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	if view.pan.take().is_some_and(|pan| pan.moved) {
		app.ui.remove_class(view.root, "panning");
	}
	let Some(drag) = view.drag.take() else {
		return;
	};
	if drag.moved {
		app.session.move_sheet(drag.pane, drag.at);
		app.render();
	}
}

/// A key on the plane itself (not one typed into its dispatcher, and no
/// chord: those are the app's): the camera's keys, and `N` for the
/// dispatcher.
fn key(doc: &mut Document, root: NodeId, id: u64, ev: &mut Event) {
	let Some(key) = ev.key else {
		return;
	};
	if ev.target != root || ev.mods.primary || ev.mods.secondary || ev.mods.alt {
		return;
	}
	let k = key.lowercase();
	match k {
		Key::Escape => {
			let ring_open = doc
				.closest(root, ".tn-stage")
				.and_then(|st| {
					doc.query_all_in(st, ".tn-wp-over:not(.off) .wp-back.on")
						.ok()
				})
				.is_some_and(|v| !v.is_empty());
			if !doc.has_class(root, "xp") && !ring_open {
				return;
			}
		},
		Key::Char('0' | '1' | '=' | '+' | '-' | 'n')
		| Key::Left
		| Key::Right
		| Key::Up
		| Key::Down => {},
		_ => return,
	}
	ev.prevent();
	ev.stop();
	super::super::defer(doc, move |app| run_key(app, id, k));
}

/// Applies camera/dispatcher shortcut `k` on Workplane `id`.
fn run_key(app: &mut Aiden, id: u64, k: Key) {
	let Some(view) = app
		.stage
		.registered::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	let middle = Vec2::new(view.v.w, view.v.h) * 0.5;
	let pan = |app: &mut Aiden, dx: f32, dy: f32| {
		steer(app, id, |view| {
			let k = view.cam.k;
			Cam { x: view.cam.x + dx / k, y: view.cam.y + dy / k, k }
		});
	};
	match k {
		// Out of a surface the plane went into, else back to a ring's sheet.
		Key::Escape => {
			if !super::xp::close(app, id, false) {
				let _ = super::ring::back(app, id);
			}
		},
		Key::Char('0') => frame_all(app, id),
		Key::Char('1') => zoom_key(app, id, None),
		Key::Char('=' | '+') => zoom_key(app, id, Some(1)),
		Key::Char('-') => zoom_key(app, id, Some(-1)),
		Key::Char('n') => bar::open(app, id, middle, ""),
		Key::Left => pan(app, -KEY_PAN, 0.0),
		Key::Right => pan(app, KEY_PAN, 0.0),
		Key::Up => pan(app, 0.0, -KEY_PAN),
		Key::Down => pan(app, 0.0, KEY_PAN),
		_ => {},
	}
}
