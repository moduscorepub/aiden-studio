//! Arrows that attach to shapes, and plain lines.
//!
//! An arrow end brought onto a shape (by the arrow tool or by dragging a
//! selected arrow's end handle) attaches to it as tldraw's do: it aims at
//! the shape's center and stops at its outline, until it rests on the
//! shape for [`DWELL_MS`] or arrives there slowly, when it attaches where
//! it points (snapping to the center near it). ⌥ pins it exactly where it
//! is, ⌘ or ⌃ attaches to nothing and ⇧ holds it to 15° steps around the
//! other end.
//!
//! With a line selected, a ⇧-press with the line tool adds a point to its
//! end (as tldraw's line tool does) and drags it on; a click leaves the
//! tool armed for the next.

use std::f64::consts::PI;

use aiden_math::{DAffine2, DVec2};
use aiden_ui::{Cursor, Key, Modifiers};

use super::{
	Gesture, Input,
	geo::{Draft, stroke},
};
use crate::{
	editor::Core,
	geom,
	model::{Arrow, Bind, Change, Heads, Id, Kind, Line, Op, Route, Shape, Terminal},
};

/// A release closer than this (view px) to the press is a click: no shape.
const CLICK_PX: f64 = 2.0;
/// How far past a drawn connector's end a shape still catches it, view px
/// (a stroke that stops just short of a box).
const REACH_PX: f64 = 12.0;
/// Pointer speed under which an end arriving on a shape attaches where it
/// points, view px per ms.
const SLOW: f64 = 0.5;
/// How long an end rests on one shape (or the arrow tool's press is held
/// before dragging) until it attaches where it points, ms.
const DWELL_MS: f64 = 320.0;
/// The angle steps ⇧ holds a dragged end to, radians.
const ANGLE_STEP: f64 = PI / 12.0;
/// How near its chord a dragged bend straightens the arrow, view px.
const STRAIGHTEN_PX: f64 = 6.0;

/// Which shape a dragged arrow end attaches to, and how.
#[derive(Debug, Default)]
struct Aim {
	/// The shape under the end.
	target:  Option<Id>,
	/// The end attaches where it points instead of aiming at the center.
	precise: bool,
	/// When the end arrived on its target, ms, while the dwell clock runs.
	since:   Option<f64>,
	/// Smoothed pointer speed, view px per ms.
	speed:   f64,
	/// The latest pointer sample: view position, ms.
	last:    Option<(DVec2, f64)>,
}

impl Aim {
	/// Aiming an end attached by `bind`: an end attached where it points
	/// stays so; a center-aimed one starts the dwell clock at `now`.
	fn resume(bind: Option<Bind>, now: f64) -> Self {
		let precise = bind.is_some_and(|b| b.precise || b.anchor != DVec2::splat(0.5));
		Self {
			target: bind.map(|b| b.target),
			precise,
			since: (bind.is_some() && !precise).then_some(now),
			..Self::default()
		}
	}

	/// Notes the pointer at view point `view` at `now` (ms).
	fn track(&mut self, view: DVec2, now: f64) {
		match self.last {
			Some((_, then)) if now <= then => return,
			Some((at, then)) => {
				self.speed = f64::midpoint(self.speed, at.distance(view) / (now - then));
			},
			None => {},
		}
		self.last = Some((view, now));
	}

	/// The shape at page point `at` the end attaches to (none with ⌘ or ⌃),
	/// skipping `except`. Arriving on another shape restarts the dwell
	/// clock, or attaches where it points at once when slow.
	fn pick(&mut self, core: &Core, at: DVec2, except: &[Id], mods: Modifiers) -> Option<Id> {
		let target = if mods.primary || mods.secondary {
			None
		} else {
			core.bindable_at(at, except)
		};
		if target != self.target {
			self.target = target;
			self.precise = target.is_some() && self.speed < SLOW;
			self.since = (target.is_some() && !self.precise).then_some(core.now);
		}
		target
	}

	/// Runs the dwell clock to `now`; whether the end just turned precise.
	fn tick(&mut self, now: f64) -> bool {
		if self.since.is_some_and(|t| now - t >= DWELL_MS) {
			self.since = None;
			self.precise = true;
			return true;
		}
		false
	}

	/// Whether the dwell clock runs (the host should keep ticking).
	const fn waiting(&self) -> bool {
		self.since.is_some()
	}

	/// The attachment to `target` of an end at page point `at` whose other
	/// end is attached by `other`: aimed at the center, or where it points
	/// once precise, pinned exactly with ⌥ or when the other end is on the
	/// same shape (so the arrow never collapses onto the outline).
	fn bind(
		&self,
		core: &Core,
		target: Id,
		at: DVec2,
		other: Option<Bind>,
		mods: Modifiers,
	) -> Option<Bind> {
		let shape = core.doc.shape(target)?;
		let local = core.doc.transform(target).inverse().transform_point2(at);
		let exact = mods.alt || other.is_some_and(|o| o.target == target);
		let anchor = if exact {
			normalized(shape, local)
		} else if self.precise {
			geom::anchor_at(shape, local, core.camera.zoom)
		} else {
			DVec2::splat(0.5)
		};
		Some(Bind { target, anchor, precise: exact })
	}
}

/// Local point `p` on `shape` as an anchor: normalized to its frame.
fn normalized(shape: &Shape, p: DVec2) -> DVec2 {
	let f = geom::frame(shape);
	let size = DVec2::from(f.size()).max(DVec2::splat(f64::MIN_POSITIVE));
	((p - f.origin()) / size).clamp(DVec2::ZERO, DVec2::ONE)
}

/// The attachment of an end of `arrow` bound by `bind` once the arrow
/// moved by page `delta` without its target: the anchor travels with it
/// and the end stays attached there while that point is still on the
/// target (it is the topmost shape there it could attach to); `None` once
/// it is off, so the end lets go.
pub(super) fn moved_bind(core: &Core, arrow: Id, bind: Bind, delta: DVec2) -> Option<Bind> {
	let at = core.anchor_page(&bind)? + delta;
	if core.bindable_at(at, &[arrow]) != Some(bind.target) {
		return None;
	}
	let shape = core.doc.shape(bind.target)?;
	let local = core
		.doc
		.transform(bind.target)
		.inverse()
		.transform_point2(at);
	Some(Bind { anchor: normalized(shape, local), ..bind })
}

/// A new `arrow` placed on the page by `to_page`, its bound ends resolved.
/// An elbow runs vertical first (its middle leg level halfway between
/// the ends) when what its ends attach to lies further apart down than
/// across, else horizontal first.
fn place(core: &Core, mut arrow: Arrow, to_page: DAffine2) -> Arrow {
	if arrow.route != Route::Elbow {
		return core.resolve(&arrow, to_page, None);
	}
	arrow.bend = None;
	arrow.waypoints.clear();
	let to_local = to_page.inverse();
	let aim = |t: &Terminal| {
		t.bind
			.and_then(|b| core.anchor_page(&b))
			.map_or(t.point, |p| to_local.transform_point2(p))
	};
	let (from, to) = (aim(&arrow.start), aim(&arrow.end));
	let d = to - from;
	if d.y.abs() > d.x.abs() {
		arrow.waypoints = geom::vertical_elbow(from, to, f64::midpoint(from.y, to.y));
	}
	let mut out = core.resolve(&arrow, to_page, None);
	if !out.waypoints.is_empty() {
		let (s, e) = (out.start.point, out.end.point);
		out.waypoints = geom::vertical_elbow(s, e, f64::midpoint(s.y, e.y));
	}
	out
}

/// `to` turned about `from` to the nearest 15° step.
fn snap_angle(from: DVec2, to: DVec2) -> DVec2 {
	let d = to - from;
	let angle = (d.y.atan2(d.x) / ANGLE_STEP).round() * ANGLE_STEP;
	from + DVec2::from_angle(angle) * d.length()
}

/// Arrows that attach to shapes, and plain lines.
#[derive(Debug)]
pub struct Connector {
	line:    bool,
	drag:    Option<Drag>,
	/// ⇧ pressed with a line selected: the point it added to the line's
	/// end, where the press was (view) and whether the point follows the
	/// pointer yet (once it leaves the press by [`CLICK_PX`]).
	extend:  Option<(HandleDrag, DVec2, bool)>,
	created: bool,
}

/// A connector being dragged out.
#[derive(Debug)]
struct Drag {
	draft:   Draft,
	/// The press, page, and when it was.
	start:   DVec2,
	pressed: f64,
	/// The shape under the press.
	target:  Option<Id>,
	/// The start's attachment, settled once the drag leaves the press.
	from:    Option<Bind>,
	settled: bool,
	/// The end's aim.
	aim:     Aim,
	/// The latest pointer, page, and its modifiers.
	at:      DVec2,
	mods:    Modifiers,
}

impl Connector {
	/// The tool.
	pub const fn new(line: bool) -> Self {
		Self { line, drag: None, extend: None, created: false }
	}

	/// ⇧ pressed at page point `page` with a lone unlocked line selected
	/// (tldraw's line tool): the line gets a new end there, its old end
	/// becoming a point between, unless the new end or the old end's last
	/// span would be under [`CLICK_PX`] (then the end moves there). The
	/// new end then follows the pointer. `None` (nothing changed) without
	/// such a line.
	fn extend(core: &mut Core, page: DVec2) -> Option<HandleDrag> {
		let [id] = core.selection[..] else {
			return None;
		};
		let shape = core.doc.shape(id).filter(|_| !core.locked(id))?;
		let Kind::Line(line) = &shape.kind else {
			return None;
		};
		let mut out = shape.clone();
		let mut next = line.clone();
		let at = core.doc.transform(id).inverse().transform_point2(page);
		let points = geom::line_points(line);
		let near = CLICK_PX / core.camera.zoom;
		let last = points.len() - 1;
		if points[last].distance(points[last - 1]) >= near && at.distance(points[last]) >= near {
			next.waypoints.push(next.end);
		}
		next.end = at;
		out.kind = Kind::Line(next);
		core.mark();
		core.commit(Change::from(Op::Put(out.clone())));
		Some(HandleDrag::new(core, out, Grip::End(1)))
	}

	/// Points the draft from its start to the pointer, attaching an arrow's
	/// ends to the shapes under them.
	fn aim(&mut self, core: &mut Core) {
		let Some(drag) = &mut self.drag else {
			return;
		};
		let end = if drag.mods.shift {
			snap_angle(drag.start, drag.at)
		} else {
			drag.at
		};
		let local = end - drag.start;
		let (kind, target) = match drag.draft.kind() {
			Kind::Line(line) => (Kind::Line(Line { end: local, ..line.clone() }), None),
			Kind::Arrow(arrow) => {
				let target = drag.aim.pick(core, end, &[], drag.mods);
				// The start aims at its shape's center unless the press
				// rested before the drag (or ⌥ pins it).
				let left = end.distance(drag.start) * core.camera.zoom >= CLICK_PX;
				let pressed = Aim { precise: core.now - drag.pressed >= DWELL_MS, ..Aim::default() };
				if !drag.settled {
					drag.from = drag
						.target
						.and_then(|t| pressed.bind(core, t, drag.start, None, drag.mods));
					drag.settled = left;
				}
				let from = drag.from;
				let tip = target.and_then(|t| drag.aim.bind(core, t, end, from, drag.mods));
				let next = Arrow {
					start: Terminal { point: DVec2::ZERO, bind: from },
					end: Terminal { point: local, bind: tip },
					..arrow.clone()
				};
				(Kind::Arrow(place(core, next, DAffine2::from_translation(drag.start))), target)
			},
			other => (other.clone(), None),
		};
		core.overlay.targets = target.into_iter().collect();
		*drag.draft.kind_mut() = kind;
		core.overlay.previews = vec![drag.draft.preview(1.0)];
	}

	fn clear(core: &mut Core) {
		core.overlay.previews.clear();
		core.overlay.targets.clear();
	}
}

/// Binds a snapped connector (a held stroke recognized as an arrow or a
/// line) to the shapes its ends start and end on, as the arrow tool
/// would: an arrow binds every end on a shape; a line joining two shapes
/// becomes a head-less bound arrow, a line touching at most one stays a
/// line. Ends both on one shape bind nothing. A bound end aims at its
/// shape's center and stops at the outline, so the connector stays tidy
/// as the shapes move. The shapes it bound to.
pub(super) fn bind_figure(core: &Core, draft: &mut Draft) -> Vec<Id> {
	let (from, to, line) = match draft.kind() {
		Kind::Arrow(a) => (a.start.point, a.end.point, None),
		Kind::Line(l) => (l.start, l.end, Some((l.stroke, l.heads))),
		_ => return Vec::new(),
	};
	let m = DAffine2::from_angle_translation(draft.rotation, draft.origin);
	let ends = [m.transform_point2(from), m.transform_point2(to)];
	let out = (ends[1] - ends[0]).normalize_or_zero();
	let reach = REACH_PX / core.camera.zoom;
	let catch = |at: DVec2, out: DVec2| {
		core
			.bindable_at(at, &[])
			.or_else(|| core.bindable_at(at + out * reach, &[]))
	};
	let targets = [catch(ends[0], -out), catch(ends[1], out)];
	let bound = targets.iter().flatten().count();
	if bound == 0 || targets[0] == targets[1] || (line.is_some() && bound < 2) {
		return Vec::new();
	}
	let mut arrow = match (draft.kind(), line) {
		(Kind::Arrow(a), _) => a.clone(),
		(_, Some((stroke, heads))) => Arrow {
			start: Terminal { point: from, bind: None },
			end: Terminal { point: to, bind: None },
			route: Route::Straight,
			bend: None,
			waypoints: Vec::new(),
			stroke,
			heads,
			label: String::new(),
			label_at: 0.5,
		},
		_ => return Vec::new(),
	};
	let center = |i: usize| {
		targets[i].map(|target| Bind { target, anchor: DVec2::splat(0.5), precise: false })
	};
	arrow.start.bind = center(0);
	arrow.end.bind = center(1);
	let mut arrow = core.resolve(&arrow, m, None);
	geom::follow(&mut arrow, [from, to]);
	*draft.kind_mut() = Kind::Arrow(arrow);
	targets.into_iter().flatten().collect()
}

/// Shows the snapped `draft` as it would be created: a connector with its
/// ends already bound ([`bind_figure`]) and the shapes they bind to
/// highlighted, so the pen sees what it gets.
pub(super) fn show_bound(core: &mut Core, draft: &Draft) {
	let mut bound = draft.clone();
	core.overlay.targets = bind_figure(core, &mut bound);
	core.overlay.previews = vec![bound.preview(1.0)];
}

/// What a [`HandleDrag`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grip {
	/// An arrow's or line's end: 0 the start, 1 the end.
	End(usize),
	/// An arrow's bend.
	Bend,
	/// A line's point, by its index among all of them (0 the start).
	Point(usize),
}

/// Dragging a selected arrow's or line's end handle, a line's point or an
/// arrow's bend handle (the select tool's), or the point the line tool
/// adds to a line.
#[derive(Debug)]
pub(super) struct HandleDrag {
	original: Shape,
	grip:     Grip,
	aim:      Aim,
	/// The latest pointer, page, and its modifiers.
	at:       Option<(DVec2, Modifiers)>,
}

/// Puts `line`'s point `i` (among all its points, 0 the start) at local `p`.
fn set_point(line: &mut Line, i: usize, p: DVec2) {
	match i.checked_sub(1) {
		None => line.start = p,
		Some(w) if w < line.waypoints.len() => line.waypoints[w] = p,
		Some(_) => line.end = p,
	}
}

impl HandleDrag {
	/// Dragging `original`'s `grip`.
	pub(super) fn new(core: &Core, original: Shape, grip: Grip) -> Self {
		let bind = match (&original.kind, grip) {
			(Kind::Arrow(a), Grip::End(i)) => [a.start.bind, a.end.bind][i],
			_ => None,
		};
		Self { aim: Aim::resume(bind, core.now), original, grip, at: None }
	}

	/// Moves the handle to page point `page`: an end attaches to the shape
	/// under it and carries the bend along; a bend puts the route's middle
	/// there.
	pub(super) fn drag(&mut self, core: &mut Core, page: DVec2, mods: Modifiers) {
		self.at = Some((page, mods));
		self.aim.track(core.camera.to_view(page), core.now);
		let change = self.apply(core, page, mods);
		core.commit(change);
	}

	/// Runs the dwell clock (an end that turns precise re-attaches); whether
	/// another tick is wanted.
	pub(super) fn tick(&mut self, core: &mut Core) -> bool {
		if self.aim.tick(core.now)
			&& let Some((page, mods)) = self.at
		{
			let change = self.apply(core, page, mods);
			core.commit(change);
		}
		self.aim.waiting()
	}

	fn apply(&mut self, core: &mut Core, page: DVec2, mods: Modifiers) -> Change {
		let Self { original, grip, aim, .. } = self;
		let to_page = core.doc.transform(original.id);
		let to_local = to_page.inverse();
		let mut out = original.clone();
		core.overlay.targets.clear();
		// The line's point moved, by its index among all of them.
		let point = match (&out.kind, *grip) {
			(Kind::Line(_), Grip::End(0)) => Some(0),
			(Kind::Line(l), Grip::End(_)) => Some(l.waypoints.len() + 1),
			(Kind::Line(l), Grip::Point(i)) => Some(i.min(l.waypoints.len() + 1)),
			_ => None,
		};
		match (&mut out.kind, *grip, point) {
			(Kind::Line(l), _, Some(i)) => {
				// ⇧ holds the point to 15° steps about the one before it (the
				// start about the one after).
				let points = geom::line_points(l);
				let other = to_page.transform_point2(points[if i == 0 { 1 } else { i - 1 }]);
				let page = if mods.shift {
					snap_angle(other, page)
				} else {
					page
				};
				set_point(l, i, to_local.transform_point2(page));
			},
			(Kind::Arrow(a), Grip::Bend, _) => {
				geom::bend_to(a, to_local.transform_point2(page), STRAIGHTEN_PX / core.camera.zoom);
			},
			(Kind::Arrow(a), Grip::End(i), _) => {
				let ends = [a.start, a.end];
				let other = ends[1 - i];
				let page = if mods.shift {
					snap_angle(to_page.transform_point2(other.point), page)
				} else {
					page
				};
				let target = aim.pick(core, page, &[original.id], mods);
				let bind = target.and_then(|t| aim.bind(core, t, page, other.bind, mods));
				core.overlay.targets = target.into_iter().collect();
				*(if i == 0 { &mut a.start } else { &mut a.end }) =
					Terminal { point: to_local.transform_point2(page), bind };
				geom::follow(a, [ends[0].point, ends[1].point]);
			},
			_ => {},
		}
		Change::from(Op::Put(out))
	}
}

impl Gesture for Connector {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		if self.line
			&& input.pointer.mods.shift
			&& let Some(extend) = Self::extend(core, input.page)
		{
			self.extend = Some((extend, input.pointer.pos, false));
			return;
		}
		let stroke = stroke(core);
		let (kind, target) = if self.line {
			let line = Line {
				start: DVec2::ZERO,
				end: DVec2::ZERO,
				waypoints: Vec::new(),
				spline: core.style.spline,
				stroke,
				heads: Heads::default(),
			};
			(Kind::Line(line), None)
		} else {
			let open = Terminal { point: DVec2::ZERO, bind: None };
			let arrow = Arrow {
				start: open,
				end: open,
				route: core.style.route,
				bend: None,
				waypoints: Vec::new(),
				stroke,
				heads: core.style.heads,
				label: String::new(),
				label_at: 0.5,
			};
			let mods = input.pointer.mods;
			let target = (!mods.primary && !mods.secondary)
				.then(|| core.bindable_at(input.page, &[]))
				.flatten();
			(Kind::Arrow(arrow), target)
		};
		let draft = Draft::new(core, kind, input.page);
		let mut aim = Aim::default();
		aim.track(input.pointer.pos, input.pointer.time);
		self.drag = Some(Drag {
			draft,
			start: input.page,
			pressed: input.pointer.time,
			target,
			from: None,
			settled: false,
			aim,
			at: input.page,
			mods: input.pointer.mods,
		});
		self.aim(core);
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		if let Some((extend, pressed, dragging)) = &mut self.extend {
			*dragging |= pressed.distance(input.pointer.pos) >= CLICK_PX;
			if *dragging {
				extend.drag(core, input.page, input.pointer.mods);
			}
			return;
		}
		let Some(drag) = &mut self.drag else {
			// The shape a press would start the arrow on lights up.
			let mods = input.pointer.mods;
			core.overlay.targets = (!self.line && !mods.primary && !mods.secondary)
				.then(|| core.bindable_at(input.page, &[]))
				.flatten()
				.into_iter()
				.collect();
			return;
		};
		drag.aim.track(input.pointer.pos, input.pointer.time);
		drag.at = input.page;
		drag.mods = input.pointer.mods;
		self.aim(core);
	}

	fn up(&mut self, core: &mut Core, input: Input<'_>) {
		if let Some((mut extend, pressed, dragging)) = self.extend.take() {
			// A click keeps the tool, so more ⇧-clicks go on adding points;
			// a drag hands back to select like any creation, as in tldraw.
			if dragging || pressed.distance(input.pointer.pos) >= CLICK_PX {
				extend.drag(core, input.page, input.pointer.mods);
				self.created = true;
			}
			core.mark();
			return;
		}
		let Some(start) = self.drag.as_ref().map(|d| d.start) else {
			return;
		};
		if start.distance(input.page) * core.camera.zoom < CLICK_PX {
			self.cancel(core);
			return;
		}
		if let Some(drag) = &mut self.drag {
			drag.at = input.page;
			drag.mods = input.pointer.mods;
		}
		self.aim(core);
		self.finish(core);
	}

	fn cancel(&mut self, core: &mut Core) {
		if self.drag.take().is_some() {
			Self::clear(core);
		}
		if self.extend.take().is_some() {
			core.bail();
		}
	}

	fn finish(&mut self, core: &mut Core) {
		if self.extend.take().is_some() {
			core.mark();
			return;
		}
		let Some(drag) = self.drag.take() else {
			return;
		};
		Self::clear(core);
		drag.draft.create(core, None, true);
		self.created = true;
	}

	fn tick(&mut self, core: &mut Core) -> bool {
		let Some(drag) = &mut self.drag else {
			return false;
		};
		let turned = drag.aim.tick(core.now);
		let waiting = drag.aim.waiting();
		if turned {
			self.aim(core);
		}
		waiting
	}

	fn key(&mut self, core: &mut Core, key: &Key, _mods: Modifiers, down: bool) -> bool {
		if down && *key == Key::Escape && self.busy() {
			self.cancel(core);
			return true;
		}
		false
	}

	fn leave(&mut self, core: &mut Core) {
		if self.drag.is_none() {
			core.overlay.targets.clear();
		}
	}

	fn busy(&self) -> bool {
		self.drag.is_some() || self.extend.is_some()
	}

	fn created(&mut self) -> bool {
		std::mem::take(&mut self.created)
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		Cursor::Crosshair
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		editor::{
			Pointer,
			tools::geo::tests::{core, drag, feed, mouse, only},
		},
		model::{Form, Geo, Label, Stroke},
	};

	fn with(mods: Modifiers, p: Pointer) -> Pointer {
		Pointer { mods, ..p }
	}

	const NONE: Modifiers = Modifiers {
		shift:     false,
		secondary: false,
		alt:       false,
		primary:   false,
		alt_right: false,
	};
	const ALT: Modifiers = Modifiers { alt: true, ..NONE };
	const CMD: Modifiers = Modifiers { primary: true, ..NONE };
	const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };

	#[test]
	fn shift_with_a_line_selected_adds_points_to_its_end() {
		let mut core = core();
		let mut tool = Connector::new(true);
		drag(&mut tool, &mut core, &[mouse(100.0, 100.0, 0.0), mouse(200.0, 100.0, 10.0)]);
		assert!(tool.created());
		let id = only(&core).id;
		// A ⇧-click: the old end becomes a point between, and the tool stays
		// for more.
		let click = with(SHIFT, mouse(200.0, 200.0, 100.0));
		drag(&mut tool, &mut core, &[click.clone(), click]);
		assert!(!tool.created() && !tool.busy());
		// A ⇧-drag adds one more, held to 15° steps about the point before.
		drag(&mut tool, &mut core, &[
			with(SHIFT, mouse(300.0, 200.0, 200.0)),
			with(SHIFT, mouse(330.0, 260.0, 210.0)),
			with(SHIFT, mouse(302.0, 262.0, 220.0)),
		]);
		assert!(tool.created());
		let line = |core: &Core| match core.doc.shape(id).map(|s| s.kind.clone()) {
			Some(Kind::Line(l)) => l,
			other => panic!("a line, got {other:?}"),
		};
		let l = line(&core);
		assert_eq!(l.waypoints, [DVec2::new(100.0, 0.0), DVec2::new(100.0, 100.0)]);
		let d = l.end - l.waypoints[1];
		assert!((d.y.atan2(d.x) - PI / 6.0).abs() < 1e-9, "{d}");
		// Each is one undo step.
		assert!(core.undo());
		assert_eq!(line(&core).waypoints, [DVec2::new(100.0, 0.0)]);
		assert_eq!(line(&core).end, DVec2::new(100.0, 100.0));
	}

	/// An arrow from page `from` to `to` (local origin at `from`), its ends
	/// attached by `binds`, committed.
	fn put_arrow(core: &mut Core, from: DVec2, to: DVec2, binds: [Option<Bind>; 2]) -> Id {
		let arrow = Arrow {
			start:     Terminal { point: DVec2::ZERO, bind: binds[0] },
			end:       Terminal { point: to - from, bind: binds[1] },
			route:     Route::Straight,
			bend:      None,
			waypoints: Vec::new(),
			stroke:    Stroke::default(),
			heads:     Heads { end: crate::model::Head::Filled, ..Heads::default() },
			label:     String::new(),
			label_at:  0.5,
		};
		let shape = core.new_shape(Kind::Arrow(arrow), from);
		let id = shape.id;
		core.commit(Change::from(Op::Put(shape)));
		core.mark();
		id
	}

	fn arrow_of(core: &Core, id: Id) -> (Shape, Arrow) {
		let shape = core.doc.shape(id).expect("the arrow").clone();
		let Kind::Arrow(a) = &shape.kind else {
			panic!("an arrow")
		};
		let a = a.clone();
		(shape, a)
	}

	fn rect(core: &mut Core, x: f64, y: f64) -> Id {
		let geo = Geo {
			form:       Form::Rect,
			w:          100.0,
			h:          100.0,
			stroke:     Stroke::default(),
			fill:       None,
			label:      Label::default(),
			fill_style: Default::default(),
			grown:      DVec2::ZERO,
		};
		let shape = core.new_shape(Kind::Geo(geo), DVec2::new(x, y));
		let id = shape.id;
		core.commit(Change::from(Op::Put(shape)));
		core.mark();
		core.outbox.clear();
		id
	}

	fn arrows(core: &Core) -> Vec<(Shape, Arrow)> {
		core
			.doc
			.snapshot()
			.shapes
			.into_iter()
			.filter_map(|s| match &s.kind {
				Kind::Arrow(a) => Some((s.clone(), a.clone())),
				_ => None,
			})
			.collect()
	}

	#[test]
	fn an_arrow_between_two_shapes_binds_both_ends_and_is_selected() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let b = rect(&mut core, 300.0, 0.0);
		let mut tool = Connector::new(false);
		feed(&mut tool, &mut core, 'd', &mouse(50.0, 50.0, 0.0));
		feed(&mut tool, &mut core, 'm', &mouse(200.0, 50.0, 10.0));
		assert!(core.overlay.targets.is_empty(), "empty space highlights nothing");
		feed(&mut tool, &mut core, 'm', &mouse(350.0, 50.0, 20.0));
		assert_eq!(core.overlay.targets, vec![b], "the prospective end target");
		feed(&mut tool, &mut core, 'u', &mouse(350.0, 50.0, 30.0));
		let [(shape, arrow)] = arrows(&core).try_into().expect("one arrow");
		assert_eq!(arrow.start.bind.map(|b| b.target), Some(a));
		assert_eq!(arrow.end.bind.map(|b| b.target), Some(b));
		// A fast drag aims both ends at the centers: the head-less tail
		// sits on A's facing edge, the head just off B's, clear of its
		// border.
		let start = DVec2::new(shape.x, shape.y) + arrow.start.point;
		let end = DVec2::new(shape.x, shape.y) + arrow.end.point;
		let gap = geom::bind_gap(core.doc.shape(a).expect("A"), arrow.stroke.width);
		assert!(gap > 4.0);
		assert_eq!(arrow.end.bind.map(|b| b.anchor), Some(DVec2::splat(0.5)));
		assert!((start - DVec2::new(100.0, 50.0)).length() < 1e-6, "{start}");
		assert!((end - DVec2::new(300.0 - gap, 50.0)).length() < 1e-6, "{end}");
		assert_eq!(core.selection, vec![shape.id]);
		assert!(tool.created());
		assert!(core.overlay.targets.is_empty());
		assert!(core.overlay.previews.is_empty());
		assert_eq!(core.outbox.len(), 1);
	}

	#[test]
	fn both_ends_on_one_shape_never_collapse() {
		// B2: both ends near one shape's center.
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let mut tool = Connector::new(false);
		drag(&mut tool, &mut core, &[mouse(50.0, 50.0, 0.0), mouse(58.0, 50.0, 10.0)]);
		let [(_, arrow)] = arrows(&core).try_into().expect("one arrow");
		let end = arrow.end.bind.expect("bound");
		assert_eq!(end.target, a);
		assert!(end.precise, "the end pins where it was dropped");
		assert!(arrow.start.point.distance(arrow.end.point) > 1.0);
	}

	#[test]
	fn lines_never_bind_and_clicks_make_nothing() {
		let mut core = core();
		rect(&mut core, 0.0, 0.0);
		let mut line = Connector::new(true);
		drag(&mut line, &mut core, &[mouse(50.0, 50.0, 0.0), mouse(250.0, 80.0, 10.0)]);
		let lines: Vec<Line> = core
			.doc
			.snapshot()
			.shapes
			.into_iter()
			.filter_map(|s| match s.kind {
				Kind::Line(l) => Some(l),
				_ => None,
			})
			.collect();
		assert_eq!(lines.len(), 1);
		assert_eq!(lines[0].end, DVec2::new(200.0, 30.0));
		assert!(core.overlay.targets.is_empty());

		let mut core = super::super::geo::tests::core();
		let mut arrow = Connector::new(false);
		drag(&mut arrow, &mut core, &[mouse(10.0, 10.0, 0.0), mouse(11.0, 10.0, 10.0)]);
		assert!(core.doc.snapshot().shapes.is_empty(), "a degenerate click deletes the draft");
		assert!(!arrow.created() && core.outbox.is_empty());
	}

	/// Draws a stroke through `corners` with the pen, holds it until it
	/// snaps to a figure and lifts.
	fn held(core: &mut Core, corners: &[DVec2]) {
		let mut tool = super::super::draw::Draw::new(crate::model::Pen::Ink);
		let mut points = vec![corners[0]];
		for &[a, b] in corners.array_windows() {
			let n = (a.distance(b) / 10.0).ceil().max(1.0) as usize;
			points.extend((1..=n).map(|i| a.lerp(b, i as f64 / n as f64)));
		}
		let pen = |p: DVec2, time: f64| crate::editor::Pointer {
			pressure: 0.6,
			..crate::editor::tools::route::pointer(aiden_ui::PointerType::Pen, 3, p.x, p.y, time)
		};
		let mut time = 0.0;
		for (i, &p) in points.iter().enumerate() {
			time = 8.0 * i as f64;
			feed(&mut tool, core, if i == 0 { 'd' } else { 'm' }, &pen(p, time));
		}
		for t in [200.0, 520.0] {
			core.now = time + t;
			tool.tick(core);
		}
		let last = *points.last().expect("points");
		feed(&mut tool, core, 'u', &pen(last, time + 530.0));
	}

	/// The arrow's ends, page.
	fn ends(shape: &Shape, arrow: &Arrow) -> [DVec2; 2] {
		let at = DVec2::new(shape.x, shape.y);
		[at + arrow.start.point, at + arrow.end.point]
	}

	#[test]
	fn a_held_arrow_stroke_from_box_to_box_binds_both_ends_and_follows() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let b = rect(&mut core, 300.0, 0.0);
		// From inside A to just short of B, with a hooked head.
		held(&mut core, &[
			DVec2::new(50.0, 50.0),
			DVec2::new(294.0, 50.0),
			DVec2::new(270.0, 32.0),
			DVec2::new(294.0, 50.0),
			DVec2::new(270.0, 68.0),
		]);
		let [(shape, arrow)] = arrows(&core).try_into().expect("one arrow");
		assert_eq!(arrow.start.bind.map(|b| b.target), Some(a));
		assert_eq!(arrow.end.bind.map(|b| b.target), Some(b));
		let [start, end] = ends(&shape, &arrow);
		let gap = geom::bind_gap(core.doc.shape(a).expect("A"), arrow.stroke.width);
		assert!(start.distance(DVec2::new(100.0, 50.0)) < 1e-6, "on A's edge: {start}");
		assert!(end.distance(DVec2::new(300.0 - gap, 50.0)) < 1e-6, "off B's edge: {end}");
		assert_ne!(arrow.heads.end, crate::model::Head::None);

		// A moves down: the arrow follows.
		let mut moved = core.doc.shape(a).expect("A").clone();
		moved.y = 200.0;
		core.commit(Change::from(Op::Put(moved)));
		let [(shape, arrow)] = arrows(&core).try_into().expect("one arrow");
		let [start, end] = ends(&shape, &arrow);
		assert_eq!(arrow.start.bind.map(|b| b.target), Some(a));
		assert!(start.y > 100.0 && start.x >= 50.0, "left A's old place: {start}");
		assert!(end.x < 299.0 && end.x >= 300.0 - gap, "still off B's left edge: {end}");
	}

	#[test]
	fn a_held_line_binds_only_between_two_shapes() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let b = rect(&mut core, 300.0, 0.0);
		held(&mut core, &[DVec2::new(50.0, 50.0), DVec2::new(350.0, 50.0)]);
		let [(_, arrow)] = arrows(&core)
			.try_into()
			.expect("a line between shapes is an arrow");
		assert_eq!(arrow.heads, Heads::default(), "head-less");
		assert_eq!(arrow.route, Route::Straight);
		assert_eq!([arrow.start.bind.map(|b| b.target), arrow.end.bind.map(|b| b.target)], [
			Some(a),
			Some(b)
		]);

		let mut core = super::super::geo::tests::core();
		rect(&mut core, 0.0, 0.0);
		held(&mut core, &[DVec2::new(50.0, 250.0), DVec2::new(50.0, 50.0)]);
		assert!(arrows(&core).is_empty(), "touching one shape: still a line");
		let snapshot = core.doc.snapshot();
		let lines = snapshot
			.shapes
			.iter()
			.filter(|s| matches!(s.kind, Kind::Line(_)));
		assert_eq!(lines.count(), 1);
	}

	#[test]
	fn an_arrow_takes_the_style() {
		let mut core = core();
		core.style.width = 5.0;
		let mut tool = Connector::new(false);
		drag(&mut tool, &mut core, &[mouse(0.0, 0.0, 0.0), mouse(100.0, 0.0, 10.0)]);
		let shape = only(&core);
		let Kind::Arrow(arrow) = shape.kind else {
			panic!("an arrow")
		};
		assert_eq!(arrow.stroke.width, 5.0);
		assert_eq!(arrow.heads, core.style.heads);
		assert_eq!(arrow.route, core.style.route);
		assert!(arrow.label.is_empty() && core.editing.is_none(), "no label editing");
	}

	/// The end's page point and attachment of the only arrow.
	fn tip(core: &Core) -> (DVec2, Option<Bind>) {
		let [(shape, arrow)] = arrows(core).try_into().expect("one arrow");
		(DVec2::new(shape.x, shape.y) + arrow.end.point, arrow.end.bind)
	}

	#[test]
	fn an_end_resting_on_a_shape_attaches_where_it_points() {
		let mut core = core();
		let b = rect(&mut core, 300.0, 0.0);
		let mut tool = Connector::new(false);
		feed(&mut tool, &mut core, 'd', &mouse(-100.0, 50.0, 0.0));
		feed(&mut tool, &mut core, 'm', &mouse(100.0, 40.0, 10.0));
		// Arriving fast: aimed at the center.
		feed(&mut tool, &mut core, 'm', &mouse(330.0, 20.0, 20.0));
		let preview = |core: &Core| match &core.overlay.previews[0].shape.kind {
			Kind::Arrow(a) => a.end.bind.expect("bound"),
			_ => panic!("an arrow"),
		};
		assert_eq!(preview(&core).anchor, DVec2::splat(0.5));
		core.now = 200.0;
		assert!(tool.tick(&mut core), "the dwell clock runs");
		assert_eq!(preview(&core).anchor, DVec2::splat(0.5), "not yet");
		core.now = 20.0 + DWELL_MS;
		assert!(!tool.tick(&mut core), "the clock stops once precise");
		feed(&mut tool, &mut core, 'u', &mouse(330.0, 20.0, 400.0));
		let (end, bind) = tip(&core);
		let bind = bind.expect("bound");
		assert_eq!(bind.target, b);
		assert!(!bind.precise, "it still stops at the outline");
		assert!((bind.anchor - DVec2::new(0.3, 0.2)).length() < 1e-9, "{:?}", bind.anchor);
		// Aimed from the start through the anchor, short of B's left edge.
		let gap = geom::bind_gap(core.doc.shape(b).expect("B"), Stroke::default().width);
		let edge = DVec2::new(300.0, 50.0 - 30.0 * 400.0 / 430.0);
		let want = edge + (DVec2::new(-100.0, 50.0) - edge).normalize() * gap;
		assert!(end.distance(want) < 1e-6, "{end} vs {want}");
	}

	#[test]
	fn an_end_arriving_slowly_attaches_where_it_points_and_snaps_to_the_center() {
		for (x, y, anchor) in [(330.0, 20.0, DVec2::new(0.3, 0.2)), (352.0, 52.0, DVec2::splat(0.5))]
		{
			let mut core = core();
			rect(&mut core, 300.0, 0.0);
			let mut tool = Connector::new(false);
			// 0.2 view px per ms all the way.
			let (from, to) = (DVec2::new(-100.0, 50.0), DVec2::new(x, y));
			let duration = from.distance(to) / 0.2;
			let points: Vec<Pointer> = (0..=100)
				.map(|i| {
					let t = f64::from(i) / 100.0;
					let p = from.lerp(to, t);
					mouse(p.x, p.y, t * duration)
				})
				.collect();
			drag(&mut tool, &mut core, &points);
			let bind = tip(&core).1.expect("bound");
			assert!((bind.anchor - anchor).length() < 1e-9, "{:?} vs {anchor}", bind.anchor);
		}
	}

	#[test]
	fn option_pins_the_end_and_command_attaches_nothing() {
		let mut core = core();
		rect(&mut core, 300.0, 0.0);
		let mut tool = Connector::new(false);
		drag(&mut tool, &mut core, &[mouse(0.0, 50.0, 0.0), with(ALT, mouse(330.0, 20.0, 10.0))]);
		let (end, bind) = tip(&core);
		assert!(bind.expect("bound").precise);
		assert!(end.distance(DVec2::new(330.0, 20.0)) < 1e-9, "exactly where dropped: {end}");

		let mut core = super::super::geo::tests::core();
		rect(&mut core, 300.0, 0.0);
		let mut tool = Connector::new(false);
		feed(&mut tool, &mut core, 'd', &mouse(0.0, 50.0, 0.0));
		feed(&mut tool, &mut core, 'm', &with(CMD, mouse(330.0, 20.0, 10.0)));
		assert!(core.overlay.targets.is_empty(), "nothing lights up");
		feed(&mut tool, &mut core, 'u', &with(CMD, mouse(330.0, 20.0, 20.0)));
		assert_eq!(tip(&core), (DVec2::new(330.0, 20.0), None));
	}

	#[test]
	fn a_press_held_before_the_drag_starts_where_it_was_pressed() {
		for (rest, anchor) in [(0.0, DVec2::splat(0.5)), (DWELL_MS + 10.0, DVec2::new(0.2, 0.3))] {
			let mut core = core();
			rect(&mut core, 0.0, 0.0);
			let mut tool = Connector::new(false);
			drag(&mut tool, &mut core, &[
				mouse(20.0, 30.0, 0.0),
				mouse(200.0, 30.0, rest + 10.0),
				mouse(400.0, 30.0, rest + 20.0),
			]);
			let [(_, arrow)] = arrows(&core).try_into().expect("one arrow");
			let start = arrow.start.bind.expect("bound");
			assert!((start.anchor - anchor).length() < 1e-9, "rest {rest}: {:?}", start.anchor);
		}
	}

	#[test]
	fn shift_holds_a_dragged_end_to_fifteen_degree_steps() {
		for line in [false, true] {
			let mut core = core();
			let mut tool = Connector::new(line);
			drag(&mut tool, &mut core, &[mouse(0.0, 0.0, 0.0), with(SHIFT, mouse(100.0, 10.0, 10.0))]);
			let end = match only(&core).kind {
				Kind::Line(l) => l.end,
				Kind::Arrow(a) => a.end.point,
				_ => panic!("a connector"),
			};
			let length = DVec2::new(100.0, 10.0).length();
			assert!(end.distance(DVec2::new(length, 0.0)) < 1e-9, "line {line}: {end}");
		}
		// 40° rounds to 45°.
		let to = snap_angle(DVec2::ZERO, DVec2::from_angle(40f64.to_radians()) * 10.0);
		assert!(to.distance(DVec2::from_angle(PI / 4.0) * 10.0) < 1e-9);
	}

	#[test]
	fn hovering_lights_up_the_shape_an_arrow_would_start_on() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let mut tool = Connector::new(false);
		feed(&mut tool, &mut core, 'm', &mouse(50.0, 50.0, 0.0));
		assert_eq!(core.overlay.targets, vec![a]);
		feed(&mut tool, &mut core, 'm', &with(CMD, mouse(50.0, 50.0, 10.0)));
		assert!(core.overlay.targets.is_empty(), "⌘ attaches nothing");
		feed(&mut tool, &mut core, 'm', &mouse(50.0, 50.0, 20.0));
		tool.leave(&mut core);
		assert!(core.overlay.targets.is_empty());
		let mut line = Connector::new(true);
		feed(&mut line, &mut core, 'm', &mouse(50.0, 50.0, 30.0));
		assert!(core.overlay.targets.is_empty(), "lines never attach");
	}

	#[test]
	fn dragging_an_end_handle_onto_a_shape_attaches_and_off_lets_go() {
		let mut core = core();
		let b = rect(&mut core, 300.0, 0.0);
		let id = put_arrow(&mut core, DVec2::new(0.0, 50.0), DVec2::new(100.0, 50.0), [None; 2]);
		let (shape, _) = arrow_of(&core, id);
		let mut handle = HandleDrag::new(&core, shape, Grip::End(1));
		core.now = 0.0;
		handle.drag(&mut core, DVec2::new(200.0, 50.0), NONE);
		core.now = 10.0;
		handle.drag(&mut core, DVec2::new(330.0, 20.0), NONE);
		assert_eq!(core.overlay.targets, vec![b]);
		let (_, a) = arrow_of(&core, id);
		assert_eq!(a.end.bind.map(|b| b.anchor), Some(DVec2::splat(0.5)), "fast: centered");
		core.now = 10.0 + DWELL_MS;
		assert!(!handle.tick(&mut core));
		let (_, a) = arrow_of(&core, id);
		assert!((a.end.bind.expect("bound").anchor - DVec2::new(0.3, 0.2)).length() < 1e-9);
		// Off the shape it lets go, where it was dropped.
		core.now += 10.0;
		handle.drag(&mut core, DVec2::new(250.0, 200.0), NONE);
		let (s, a) = arrow_of(&core, id);
		assert!(a.end.bind.is_none() && core.overlay.targets.is_empty());
		assert_eq!(DVec2::new(s.x, s.y) + a.end.point, DVec2::new(250.0, 200.0));
		// Never onto the arrow itself.
		core.now += 10.0;
		handle.drag(&mut core, DVec2::new(50.0, 50.0), NONE);
		assert!(arrow_of(&core, id).1.end.bind.is_none());
	}

	#[test]
	fn dragging_the_bend_handle_curves_the_arrow_through_it_and_back() {
		let mut core = core();
		let id = put_arrow(&mut core, DVec2::ZERO, DVec2::new(200.0, 0.0), [None; 2]);
		let (shape, a) = arrow_of(&core, id);
		assert_eq!(geom::bend_handle(&a), Some(DVec2::new(100.0, 0.0)));
		let mut handle = HandleDrag::new(&core, shape, Grip::Bend);
		handle.drag(&mut core, DVec2::new(100.0, 60.0), NONE);
		let (_, a) = arrow_of(&core, id);
		assert_eq!(a.route, Route::Curve);
		assert!(
			geom::bend_handle(&a)
				.expect("handle")
				.distance(DVec2::new(100.0, 60.0))
				< 1e-9
		);
		let path = geom::flatten::flatten(&geom::route(&a), 0.1);
		let near = path[0]
			.points
			.array_windows()
			.map(|&[a, b]| geom::flatten::segment_distance(DVec2::new(100.0, 60.0), a, b))
			.fold(f64::INFINITY, f64::min);
		assert!(near < 0.2, "the curve passes the handle: {near}");
		handle.drag(&mut core, DVec2::new(100.0, 4.0), NONE);
		let (_, a) = arrow_of(&core, id);
		assert_eq!((a.route, a.bend), (Route::Straight, None), "straight again near the chord");
	}

	#[test]
	fn a_curved_arrow_keeps_its_bow_as_its_target_moves() {
		let mut core = core();
		let b = rect(&mut core, 300.0, 0.0);
		let center = Some(Bind { target: b, anchor: DVec2::splat(0.5), precise: false });
		let id = put_arrow(&mut core, DVec2::new(0.0, 50.0), DVec2::new(350.0, 50.0), [None, center]);
		let (shape, _) = arrow_of(&core, id);
		let mut handle = HandleDrag::new(&core, shape, Grip::Bend);
		handle.drag(&mut core, DVec2::new(150.0, -30.0), NONE);
		core.mark();
		let bow = |core: &Core| {
			let (_, a) = arrow_of(core, id);
			let (s, e) = (a.start.point, a.end.point);
			let apex = geom::bend_handle(&a).expect("handle");
			((e - s).normalize().perp_dot(apex - s) / s.distance(e), a.route)
		};
		let (before, route) = bow(&core);
		assert_eq!(route, Route::Curve);
		assert!(before < -0.1, "bowed up: {before}");
		let mut moved = core.doc.shape(b).expect("B").clone();
		moved.y = 300.0;
		core.commit(Change::from(Op::Put(moved)));
		let (after, _) = bow(&core);
		assert!((after - before).abs() < 0.02, "the same bow against the chord: {before} → {after}");
	}

	#[test]
	fn a_moved_arrow_stays_on_its_shape_while_its_anchor_is() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let bind = Bind { target: a, anchor: DVec2::splat(0.5), precise: false };
		let id =
			put_arrow(&mut core, DVec2::new(300.0, 50.0), DVec2::new(50.0, 50.0), [None, Some(bind)]);
		let moved = moved_bind(&core, id, bind, DVec2::new(10.0, 5.0)).expect("still on A");
		assert!((moved.anchor - DVec2::new(0.6, 0.55)).length() < 1e-9 && !moved.precise);
		assert_eq!(moved_bind(&core, id, bind, DVec2::new(200.0, 0.0)), None, "off A: lets go");
	}

	#[test]
	fn overlapping_shapes_leave_a_short_stub_instead_of_a_reversed_arrow() {
		let mut core = core();
		let a = rect(&mut core, 0.0, 0.0);
		let b = rect(&mut core, 60.0, 0.0);
		let center = |target| Some(Bind { target, anchor: DVec2::splat(0.5), precise: false });
		let id = put_arrow(&mut core, DVec2::new(50.0, 50.0), DVec2::new(110.0, 50.0), [
			center(a),
			center(b),
		]);
		let (_, arrow) = arrow_of(&core, id);
		let d = arrow.end.point - arrow.start.point;
		assert!(d.x > 0.0 && (d.length() - 10.0).abs() < 1e-9, "{d}");
	}

	#[test]
	fn an_elbow_between_stacked_shapes_leaves_and_enters_square() {
		let mut core = core();
		rect(&mut core, 0.0, 0.0);
		rect(&mut core, 200.0, 300.0);
		core.style.route = Route::Elbow;
		let mut tool = Connector::new(false);
		drag(&mut tool, &mut core, &[
			mouse(50.0, 50.0, 0.0),
			mouse(150.0, 200.0, 10.0),
			mouse(250.0, 350.0, 20.0),
		]);
		let [(shape, arrow)] = arrows(&core).try_into().expect("one arrow");
		let at = DVec2::new(shape.x, shape.y);
		let line = &geom::flatten::flatten(&geom::route(&arrow), 0.1)[0];
		let corners: Vec<DVec2> = line.points.iter().map(|&p| at + p).collect();
		assert_eq!(corners.len(), 4, "{corners:?}");
		assert!(
			corners[0].distance(DVec2::new(50.0, 100.0)) < 1e-6,
			"out of A's bottom: {corners:?}"
		);
		assert!((corners[1].y - corners[2].y).abs() < 1e-9, "a level middle leg: {corners:?}");
		assert!(
			(corners[3].x - 250.0).abs() < 1e-6 && corners[3].y < 300.0,
			"into B's top: {corners:?}"
		);
	}
}
