//! The minimap (tldraw's `Minimap`): a glass panel by the view pill showing
//! the page's shapes as filled boxes (the selection's in the accent) and the
//! view as a framed rectangle, fit to the union of the content and the view
//! ([`Map`]). The pill's map button and the zoom menu toggle it; the tiny
//! layout hides it. Hosts keep the choice ([`CanvasEvent::Minimap`],
//! [`super::CanvasView::set_minimap`]).
//!
//! A press outside the view's rectangle glides the view there and a drag
//! from it keeps the view's center under the
//! pointer; a press inside grabs the rectangle and a drag moves it with the
//! pointer. Either way the view's center stays within half a view of the
//! content (tldraw's bounds). The fit holds still from the press until the
//! pointer lets go, so the rectangle tracks the pointer exactly. Wheel and
//! pinch over the panel do nothing.
//!
//! The boxes are two retained paths in page units ([`Boxes`]), rebuilt only
//! when the document's revision or the selection changes. A camera move only
//! changes the transform they fill with, into a layer `gfx` caches by its
//! content, so while the fit holds a pan re-composites the cached raster and
//! only the view's rectangle draws anew.

use std::rc::Rc;

use aiden_gfx as gfx;
use aiden_hash::HashSet;
use aiden_math::{Affine2, DVec2, Mat4, Vec2};
use aiden_path::{Path, PathBuilder};
use aiden_ui::{Document, Event, EventKind, NodeId, PaintCx, Painted, VarColor};

use super::{CanvasEvent, Inner, chrome, inner_of, input, settle};
use crate::{doc::Doc, editor::Button, geom::DRect, model::Id};

/// Room between the panel's edge and what it shows, CSS px.
const INSET: f64 = 6.0;
/// The panel's corner radius (`.cv-mini`), CSS px.
const RADIUS: f32 = 12.0;
/// How far (squared CSS px) a press may jitter before it drags, so a click's
/// glide is not cut short (tldraw's `CLICK_JITTER_THRESHOLD_SQ`).
const JITTER_SQ: f64 = 4.0;
/// The thinnest box, as a share of the content's longer side: lines and
/// dots keep a sliver while the content fills the panel.
const LEAST: f64 = 1.0 / 240.0;
/// The colors the panel reads off `.cv-mini`: shapes, selected shapes, the
/// view's fill and its frame.
const TOKENS: [&str; 4] = ["--cv-mini-shape", "--cv-mini-pick", "--cv-mini-view", "--cv-mini-edge"];

/// How page units map into the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Map {
	/// The page point at the panel's top-left.
	origin: DVec2,
	/// Panel px per page unit.
	scale:  f64,
}

impl Map {
	/// The fit of `content` and the `view`'s page area together into a panel
	/// of `size` CSS px, centered, [`INSET`] inside its edge; `None` while the
	/// panel or the area has no size.
	pub(super) fn fit(content: Option<DRect>, view: DRect, size: DVec2) -> Option<Self> {
		let area = content.map_or(view, |c| c.union(&view));
		let room = size - 2.0 * INSET;
		if room.x <= 0.0 || room.y <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
			return None;
		}
		let scale = (room / DVec2::from(area.size())).min_element();
		Some(Self { origin: area.center() - size * 0.5 / scale, scale })
	}

	/// The panel point showing page point `p`.
	pub(super) fn to_panel(self, p: DVec2) -> DVec2 {
		(p - self.origin) * self.scale
	}

	/// The page point under panel point `at`.
	pub(super) fn to_page(self, at: DVec2) -> DVec2 {
		at / self.scale + self.origin
	}
}

/// What a drag from a press moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grab {
	/// The press landed in the view's rectangle: the view's center keeps this
	/// offset from the pointer (page units).
	View(DVec2),
	/// It landed outside: the view's center follows the pointer.
	Point,
}

/// `center` moved the least that keeps the view (`view`, page units) within
/// half a view of the content; anywhere on an empty page.
fn clamp(center: DVec2, content: Option<DRect>, view: DVec2) -> DVec2 {
	content.map_or(center, |c| {
		let lo = c.origin() - view * 0.5;
		center.clamp(lo, lo + DVec2::from(c.size()) + view)
	})
}

/// A press at panel point `at` under `map` while the view shows page area
/// `view`: what a drag moves, and where the view's center glides first
/// (`None`: it stays).
pub(super) fn press(
	map: Map,
	content: Option<DRect>,
	view: DRect,
	at: DVec2,
) -> (Grab, Option<DVec2>) {
	let page = map.to_page(at);
	if view.contains_inclusive(page) {
		return (Grab::View(view.center() - page), None);
	}
	let size = DVec2::from(view.size());
	(Grab::Point, Some(clamp(page, content, size)))
}

/// Where the view's center goes as the pointer drags to panel point `at`;
/// `view` is the view's size in page units.
pub(super) fn drag(map: Map, content: Option<DRect>, view: DVec2, grab: Grab, at: DVec2) -> DVec2 {
	let page = map.to_page(at);
	let center = match grab {
		Grab::View(offset) => page + offset,
		Grab::Point => page,
	};
	clamp(center, content, view)
}

/// The shapes as filled boxes, in page units from `anchor`: two retained
/// paths kept until the document or the selection changes.
#[derive(Debug, Default)]
pub(super) struct Boxes {
	/// The document revision and the selection they were built for.
	key:    Option<(u64, Vec<Id>)>,
	/// The page point the paths are relative to (the content's corner), so
	/// far-off pages keep their precision in `f32`.
	anchor: DVec2,
	/// The shapes outside the selection.
	rest:   Option<Path>,
	/// The selected shapes and their groups' members.
	picked: Option<Path>,
}

impl Boxes {
	/// Brings the boxes up to date with `doc` and `selection`; whether they
	/// were rebuilt.
	pub(super) fn sync(&mut self, doc: &Doc, selection: &[Id]) -> bool {
		let revision = doc.revision();
		if self
			.key
			.as_ref()
			.is_some_and(|(r, s)| *r == revision && s.as_slice() == selection)
		{
			return false;
		}
		self.key = Some((revision, selection.to_vec()));
		self.rest = None;
		self.picked = None;
		let Some(content) = doc.content() else {
			return true;
		};
		self.anchor = content.origin();
		let least = content.w.max(content.h) * LEAST;
		let chosen: HashSet<Id> = selection.iter().copied().collect();
		let mut rest = PathBuilder::new();
		let mut picked = PathBuilder::new();
		for &id in doc.paint_order() {
			let b = doc.bounds(id);
			let grow = (DVec2::splat(least) - DVec2::from(b.size())).max(DVec2::ZERO) * 0.5;
			let at = b.origin() - grow - self.anchor;
			let size = DVec2::from(b.size()) + grow * 2.0;
			let rect = gfx::Rect::from_origin_size(at.as_vec2(), gfx::Size::from(size.as_vec2()));
			let (right, bottom) = (rect.right(), rect.bottom());
			if !(right.is_finite() && bottom.is_finite() && right > rect.x && bottom > rect.y) {
				continue;
			}
			let selected = !chosen.is_empty()
				&& std::iter::successors(Some(id), |&s| doc.parent(s)).any(|s| chosen.contains(&s));
			let path = if selected { &mut picked } else { &mut rest };
			path.push_rect(rect.x, rect.y, rect.w, rect.h, 0.0, 0.0);
		}
		self.rest = rest.finish();
		self.picked = picked.finish();
		true
	}
}

/// A press being dragged.
#[derive(Clone, Copy, Debug)]
struct Drag {
	/// The pointer.
	id:    u32,
	/// The fit at the press, held until the release.
	map:   Map,
	/// What the drag moves.
	grab:  Grab,
	/// Where it pressed, panel px.
	from:  DVec2,
	/// It has moved past [`JITTER_SQ`].
	moved: bool,
}

/// The minimap's state.
#[derive(Debug, Default)]
pub(super) struct Local {
	/// It shows.
	pub(super) on: bool,
	/// The cached shapes.
	boxes:         Boxes,
	/// The press under way.
	drag:          Option<Drag>,
	/// [`TOKENS`]' colors.
	colors:        [VarColor; 4],
}

/// The minimap's nodes (made with the chrome).
pub(super) struct Panel {
	/// `.cv-mini`, the painter.
	pub(super) root:   NodeId,
	/// The pill's toggle.
	pub(super) toggle: NodeId,
}

/// The panel's content: the boxes, then the view's rectangle, from the
/// view's shared state.
struct Minimap(Rc<Inner>);

impl Painted for Minimap {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let mut guard = self.0.state.borrow_mut();
		let st = &mut *guard;
		let content = cx.content.raw();
		if content.is_empty() {
			return;
		}
		let editor = &st.editor;
		let local = &mut st.minimap;
		for (color, name) in local.colors.iter_mut().zip(TOKENS) {
			color.sync(cx.style, name);
		}
		let fallback = aiden_color::Rgba([0.5, 0.5, 0.5, 0.5]);
		let [shape, pick, fill, edge] = local.colors.each_ref().map(|c| c.get(fallback));
		local.boxes.sync(editor.doc(), editor.selection());
		let view = editor.camera().visible(editor.view());
		let size = DVec2::from(content.size().as_dsize());
		let map = match local.drag {
			Some(drag) => Some(drag.map),
			None => Map::fit(editor.doc().content(), view, size),
		};
		if editor.moving() {
			cx.request_frame();
		}
		let Some(map) = map else {
			return;
		};
		cx.scene.push_clip(content, gfx::Radii::all(RADIUS));
		// The boxes, in a layer whose raster outlives pans while the fit holds.
		let bounds = gfx::Rect::from_origin_size(Vec2::ZERO, content.size());
		cx.scene.push_layer(gfx::Layer {
			transform: Mat4::from_translation(content.origin().extend(0.0)),
			..gfx::Layer::new(bounds)
		});
		let boxes = &local.boxes;
		let shift = map.to_panel(boxes.anchor).as_vec2();
		let m = Affine2::from_scale_angle_translation(Vec2::splat(map.scale as f32), 0.0, shift);
		for (path, color) in [(&boxes.rest, shape), (&boxes.picked, pick)] {
			if let Some(path) = path {
				cx.scene
					.fill_path(path, gfx::FillRule::NonZero, m, &gfx::Paint::Solid(color));
			}
		}
		cx.scene.pop_layer();
		let lo = map.to_panel(view.origin()).as_vec2();
		let hi = map.to_panel(view.max()).as_vec2();
		let frame = gfx::Rect::from_origin_size(content.origin() + lo, gfx::Size::from(hi - lo));
		let radii = gfx::Radii::all(3.0_f32.min(frame.w * 0.25).min(frame.h * 0.25));
		cx.scene.fill(frame, radii, &gfx::Paint::Solid(fill));
		cx.scene.ring(frame, radii, 1.0, &gfx::Paint::Solid(edge));
		cx.scene.pop_clip();
	}
}

/// Gives the panel its painter and input (after the view's state exists).
pub(super) fn wire(doc: &mut Document, inner: &Rc<Inner>) {
	let Some(chrome) = &inner.chrome else {
		return;
	};
	let node = chrome.minimap.root;
	doc.set_painted(node, Minimap(Rc::clone(inner)));
	let cv_root = inner.root;
	for kind in [
		EventKind::PointerDown,
		EventKind::PointerMove,
		EventKind::PointerUp,
		EventKind::PointerCancel,
		EventKind::LostPointerCapture,
	] {
		doc.on_event(node, kind, move |doc, ev| pointer_event(doc, cv_root, ev));
	}
	// Scrolls and gestures over the panel stay with it.
	for kind in [EventKind::Wheel, EventKind::Magnify, EventKind::SmartMagnify, EventKind::Rotate] {
		doc.on_event(node, kind, |_, ev| {
			ev.prevent();
			ev.stop();
		});
	}
}

/// A pointer on the panel: a press glides or grabs, a drag pans.
fn pointer_event(doc: &mut Document, cv_root: NodeId, ev: &mut Event) {
	let Some(inner) = inner_of(doc, cv_root) else {
		return;
	};
	let Some(node) = inner.chrome.as_ref().map(|c| c.minimap.root) else {
		return;
	};
	if ev.kind == EventKind::PointerDown {
		// A finger resizes the panel for touch before it is measured.
		chrome::pointer(doc, &inner, ev.pointer.kind);
	}
	let r = doc.rect(node).raw();
	let at = (Vec2::new(ev.x, ev.y) - r.origin()).as_dvec2();
	let mut full = true;
	match ev.kind {
		EventKind::PointerDown => {
			if input::button(ev) != Some(Button::Primary) {
				return;
			}
			// Raw contacts: no long-press menu, no scrolling, focus stays.
			ev.prevent();
			ev.keep_focus();
			inner.sync_size(doc);
			let size = DVec2::from(doc.box_size(node).as_dsize());
			let mut st = inner.state.borrow_mut();
			let st = &mut *st;
			let view = st.editor.camera().visible(st.editor.view());
			let content = st.editor.doc().content();
			let Some(map) = Map::fit(content, view, size) else {
				return;
			};
			doc.set_pointer_capture(node);
			let (grab, glide) = press(map, content, view, at);
			st.minimap.drag = Some(Drag { id: ev.pointer.id, map, grab, from: at, moved: false });
			if let Some(center) = glide {
				st.editor.center_on(center, false, ev.time);
			}
		},
		EventKind::PointerMove => {
			let mut st = inner.state.borrow_mut();
			let st = &mut *st;
			let Some(drag) = st.minimap.drag.as_mut().filter(|d| d.id == ev.pointer.id) else {
				return;
			};
			if !drag.moved && at.distance_squared(drag.from) <= JITTER_SQ {
				return;
			}
			drag.moved = true;
			let drag = *drag;
			let view = st.editor.camera().visible(st.editor.view());
			let content = st.editor.doc().content();
			let center = self::drag(drag.map, content, DVec2::from(view.size()), drag.grab, at);
			st.editor.center_on(center, true, ev.time);
			full = false;
		},
		EventKind::PointerUp | EventKind::PointerCancel | EventKind::LostPointerCapture => {
			let mut st = inner.state.borrow_mut();
			let lost = ev.kind == EventKind::LostPointerCapture;
			if !st
				.minimap
				.drag
				.is_some_and(|d| lost || d.id == ev.pointer.id)
			{
				return;
			}
			st.minimap.drag = None;
			if !lost {
				doc.release_pointer_capture();
			}
		},
		_ => return,
	}
	settle(doc, &inner, full);
}

/// Shows or hides the panel and marks its toggle.
pub(super) fn show(doc: &mut Document, inner: &Inner, on: bool) {
	{
		let mut st = inner.state.borrow_mut();
		st.minimap.on = on;
		st.minimap.drag = None;
	}
	let Some(chrome) = &inner.chrome else {
		return;
	};
	let panel = &chrome.minimap;
	doc.set_attr(panel.root, "hidden", !on);
	chrome::mark(doc, panel.toggle, on);
	doc.mark_paint(panel.root);
}

/// The user's toggle (the pill's button, the zoom menu): flips the panel and
/// tells the host.
pub(super) fn toggle(doc: &mut Document, inner: &Inner) {
	let on = !inner.state.borrow().minimap.on;
	show(doc, inner, on);
	doc.emit(inner.root, CanvasEvent::Minimap(on));
}

/// Repaints the panel when it shows (the camera or the document moved).
pub(super) fn refresh(doc: &mut Document, inner: &Inner) {
	if let Some(chrome) = &inner.chrome
		&& inner.state.borrow().minimap.on
	{
		doc.mark_paint(chrome.minimap.root);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		camera::Camera,
		editor::Editor,
		model::{
			Change, FillStyle, Form, Geo, Ids, Kind, Label, Op, Shape, Snapshot, Stroke, ZIndex,
		},
	};

	/// A 216×132 panel.
	const PANEL: DVec2 = DVec2::new(216.0, 132.0);

	fn close(a: DVec2, b: DVec2) -> bool {
		a.distance(b) < 1e-9
	}

	#[test]
	fn the_fit_centers_content_and_view_inside_the_inset() {
		let content = DRect::new(0.0, 0.0, 1000.0, 500.0);
		let view = DRect::new(100.0, 100.0, 400.0, 200.0);
		let map = Map::fit(Some(content), view, PANEL).expect("fits");
		// Width binds: 204 px across 1000 units.
		assert!((map.scale - 0.204).abs() < 1e-12);
		let (lo, hi) = (map.to_panel(content.origin()), map.to_panel(content.max()));
		assert!((lo.x - INSET).abs() < 1e-9 && (hi.x - (PANEL.x - INSET)).abs() < 1e-9);
		// Centered across the slack the other way.
		assert!((lo.y - (PANEL.y - hi.y)).abs() < 1e-9 && lo.y > INSET);
		let p = DVec2::new(-37.5, 812.25);
		assert!(close(map.to_page(map.to_panel(p)), p));
	}

	#[test]
	fn a_view_bigger_than_the_content_sets_the_fit() {
		let content = DRect::new(0.0, 0.0, 100.0, 100.0);
		let view = DRect::new(-1000.0, -500.0, 3000.0, 1500.0);
		let map = Map::fit(Some(content), view, PANEL).expect("fits");
		assert_eq!(map, Map::fit(None, view, PANEL).expect("fits"));
		let (lo, hi) = (map.to_panel(view.origin()), map.to_panel(view.max()));
		assert!(lo.x >= INSET - 1e-9 && hi.x <= PANEL.x - INSET + 1e-9);
		assert!(lo.y >= INSET - 1e-9 && hi.y <= PANEL.y - INSET + 1e-9);
		// The view fills the inset one way.
		assert!((hi.x - lo.x - (PANEL.x - 2.0 * INSET)).abs() < 1e-9);
		// Nothing to fit into a panel without room.
		assert_eq!(Map::fit(Some(content), view, DVec2::splat(2.0 * INSET)), None);
	}

	#[test]
	fn a_press_outside_the_view_glides_there_inside_it_grabs() {
		let content = DRect::new(0.0, 0.0, 2000.0, 1000.0);
		let view = DRect::new(0.0, 0.0, 400.0, 200.0);
		let map = Map::fit(Some(content), view, PANEL).expect("fits");
		let target = DVec2::new(1500.0, 700.0);
		let (grab, glide) = press(map, Some(content), view, map.to_panel(target));
		assert_eq!(grab, Grab::Point);
		assert!(close(glide.expect("glides"), target));
		// Past the content but within half a view of it, it goes there.
		let far = map.to_panel(DVec2::new(2190.0, -90.0));
		let (_, glide) = press(map, Some(content), view, far);
		assert!(close(glide.expect("glides"), DVec2::new(2190.0, -90.0)));
		// Farther, it stops half a view out.
		let beyond = Map { origin: DVec2::new(-5000.0, -5000.0), ..map };
		let (_, glide) = press(beyond, Some(content), view, DVec2::ZERO);
		assert!(close(glide.expect("glides"), DVec2::new(-200.0, -100.0)));
		// In the view's rectangle: no glide, the drag keeps the offset.
		let inside = DVec2::new(300.0, 50.0);
		let (grab, glide) = press(map, Some(content), view, map.to_panel(inside));
		assert_eq!(glide, None);
		match grab {
			Grab::View(offset) => assert!(close(offset, view.center() - inside)),
			Grab::Point => panic!("grabs the view"),
		}
	}

	#[test]
	fn a_drag_pans_by_the_pointer_travel_in_page_units() {
		let content = DRect::new(0.0, 0.0, 2000.0, 1000.0);
		let view = DRect::new(400.0, 300.0, 400.0, 200.0);
		let map = Map::fit(Some(content), view, PANEL).expect("fits");
		let from = map.to_panel(DVec2::new(500.0, 350.0));
		let (grab, _) = press(map, Some(content), view, from);
		let size = DVec2::from(view.size());
		let travel = DVec2::new(12.0, -5.0);
		let center = drag(map, Some(content), size, grab, from + travel);
		assert!(close(center - view.center(), travel / map.scale));
		// A drag from outside puts the center under the pointer, kept in reach.
		let at = map.to_panel(DVec2::new(5000.0, 500.0));
		let center = drag(map, Some(content), size, Grab::Point, at);
		assert!(close(center, DVec2::new(2200.0, 500.0)));
	}

	/// A 200×100 box at page (`x`, 100).
	fn boxed(ids: &mut Ids, x: f64) -> Shape {
		let mut shape = Shape::new(
			ids.mint(),
			ZIndex::first(),
			Kind::Geo(Geo {
				form:       Form::Rect,
				w:          200.0,
				h:          100.0,
				stroke:     Stroke::default(),
				fill:       None,
				fill_style: FillStyle::default(),
				label:      Label::default(),
				grown:      DVec2::ZERO,
			}),
		);
		shape.x = x;
		shape.y = 100.0;
		shape
	}

	#[test]
	fn the_boxes_rebuild_for_edits_and_selection_not_camera_moves() {
		let mut ids = Ids::new(9);
		let shape = boxed(&mut ids, 100.0);
		let id = shape.id;
		let mut editor = Editor::new(Snapshot { shapes: vec![shape], ..Snapshot::default() }, 3);
		editor.set_view(DVec2::new(800.0, 600.0));
		let mut boxes = Boxes::default();
		assert!(boxes.sync(editor.doc(), editor.selection()));
		assert!(boxes.rest.is_some() && boxes.picked.is_none());
		assert!(!boxes.sync(editor.doc(), editor.selection()));
		editor.set_camera(Camera { origin: DVec2::new(-900.0, 40.0), zoom: 0.5 });
		editor.center_on(DVec2::new(3000.0, 3000.0), false, 10.0);
		editor.tick(1000.0);
		assert!(!boxes.sync(editor.doc(), editor.selection()));
		editor.receive(&Change::from(Op::Put(boxed(&mut ids, 600.0))));
		assert!(boxes.sync(editor.doc(), editor.selection()));
		editor.select(&[id]);
		assert!(boxes.sync(editor.doc(), editor.selection()));
		assert!(boxes.rest.is_some() && boxes.picked.is_some());
	}
}
