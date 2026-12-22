//! Swipe a row aside on the phone (the drawer's tab and pane rows, the Hosts
//! page's hosts).
//!
//! A finger moving it left reveals its actions under it, following
//! 1:1 and rubber-banding past them. Let go past half of them (or thrown
//! left) it stays open on them, a light impact as it snaps; short of that
//! it closes. Dragged past [`FULL`] of its width, the last action (Close,
//! Disconnect) arms with a rigid impact and runs on release. A tap on the
//! open row ([`swallow`]), or a press on another, closes it; a swipe's release
//! clicks nothing. Nothing is swipe-only: a tab's and a host's actions are also
//! in the row's long-press menu, a pane's among the search pill's actions once
//! it has focus.
//!
//! Rows opt in with [`wrap`] (the clip box the row and its actions sit in)
//! and [`actions`] (the buttons under the row); [`wire`] subscribes a box
//! mounted another way. One row swipes at a time
//! (the state lives in [`Swipes`], a field of the phone shell). The engine's
//! gesture arena ([`data-gesture-drag`](aiden_ui::Document::gesture_won))
//! holds the press once the finger passes its slop sideways, so vertical
//! drags and the drawer's own drag still scroll and pan.

use std::{borrow::Cow, rc::Rc};

use aiden_math::Vec2;
use aiden_ui::{
	Document, Event, EventKind, NodeId, PointerButton, Tag,
	css::{Property as P, Transform},
	ui,
};

use super::{
	Aiden,
	touch::{self, Haptic},
};

/// The share of the row's width past which the last action arms.
const FULL: f32 = 0.6;
/// How fast a release moving left keeps the row open, however far (px/ms).
const FLING: f32 = 0.35;
/// How far a swipe moves past the actions for each px the finger goes on,
/// beyond them.
const RUBBER: f32 = 0.35;

/// One action under a row.
pub struct Act {
	/// Its label.
	label: Cow<'static, str>,
	/// Its tone class (`park`, `close`, …; `phone.css`).
	tone:  &'static str,
	/// What it does.
	run:   Rc<dyn Fn(&mut Aiden)>,
}

impl Act {
	/// An action labelled `label`, toned `tone`, running `run`.
	pub fn new(
		label: impl Into<Cow<'static, str>>,
		tone: &'static str,
		run: impl Fn(&mut Aiden) + 'static,
	) -> Self {
		Self { label: label.into(), tone, run: Rc::new(run) }
	}
}

/// The row a finger swipes, and the one left open.
#[derive(Default)]
pub struct Swipes {
	/// A press on a row that may become a swipe, or the swipe under way.
	press: Option<Press>,
	/// The row left open on its actions: its wrap.
	open:  Option<NodeId>,
}

/// A press on a row.
#[derive(Clone, Copy)]
struct Press {
	/// The row's wrap.
	wrap:   NodeId,
	/// The row.
	row:    NodeId,
	/// Where it started.
	x0:     f32,
	y0:     f32,
	/// Where the row was (px, ≤ 0: open on its actions).
	from:   f32,
	/// Where it is.
	at:     f32,
	/// Moving sideways: a swipe.
	moving: bool,
	/// Past [`FULL`]: the last action runs on release.
	armed:  bool,
	/// The last move's position and time, for the release's speed.
	last:   (f32, f64),
	/// The release's speed (px/ms, negative: left).
	v:      f32,
}

/// Mounts the clip box a swipeable row and its actions sit in, into
/// `parent`. A fresh box each call (never retained by site), so a caller
/// reconciling many rows gets one per row.
pub fn wrap(ui: &mut Document, parent: NodeId) -> NodeId {
	let node = ui.create(Tag::Div);
	ui.append(parent, node);
	ui!(patch ui, node => <div class="ph-sw"/>);
	wire(ui, node);
	node
}

/// Subscribes an existing clip box `wrap` to the swipe's pointer events,
/// at most once (a reused box keeps its listening). [`wrap`] calls it as it
/// mounts one; its row and actions go in with [`actions`].
pub fn wire(ui: &mut Document, wrap: NodeId) {
	if ui.state::<Wired>(wrap).is_some() {
		return;
	}
	ui.set_state(wrap, Wired);
	ui.on_event(wrap, EventKind::PointerDown, down);
	ui.on_event(wrap, EventKind::PointerMove, moved);
	ui.on_event(wrap, EventKind::PointerUp, up);
	ui.on_event(wrap, EventKind::PointerCancel, cancel);
}

/// Marker so [`wire`] attaches a wrap's listeners at most once.
struct Wired;

/// Mounts `acts` under `row` (in `wrap`), right to left as listed; the last
/// is the full swipe's.
pub fn actions(ui: &mut Document, wrap: NodeId, row: NodeId, acts: Vec<Act>) {
	let under = ui.create(Tag::Div);
	ui.append(wrap, under);
	ui.insert_before(wrap, under, Some(row));
	ui!(patch ui, under => <div class="ph-sw-acts" aria-hidden="true"/>);
	ui.add_class(row, "ph-sw-row");
	for act in acts {
		let Act { label, tone, run } = act;
		let b = ui.create(Tag::Button);
		ui.append(under, b);
		ui!(patch ui, b =>
			<button class="ph-sw-act" data-tone={tone} tabindex="-1">{label.to_string()}</button>
		);
		ui.on_event(b, EventKind::Click, move |doc, ev| {
			ev.stop();
			let run = Rc::clone(&run);
			crate::view::defer(doc, move |app| {
				close(app);
				run(app);
			});
		});
	}
}

/// Whether a tap on a row closes the row left open instead of acting.
pub fn swallow(app: &mut Aiden) -> bool {
	if app.phone_ui.bar.swipes.open.is_some() {
		close(app);
		return true;
	}
	false
}

/// Closes the open row.
pub fn close(app: &mut Aiden) {
	if let Some(wrap) = app.phone_ui.bar.swipes.open.take()
		&& let Some(row) = row_of(&app.ui, wrap)
	{
		settle(app, wrap, row, 0.0);
	}
}

/// The row in `wrap`.
fn row_of(doc: &Document, wrap: NodeId) -> Option<NodeId> {
	doc.children(wrap)
		.iter()
		.copied()
		.find(|&c| doc.has_class(c, "ph-sw-row"))
}

/// How wide `wrap`'s actions are (px).
fn reach(app: &mut Aiden, wrap: NodeId) -> f32 {
	let acts = app
		.ui
		.children(wrap)
		.iter()
		.copied()
		.find(|&c| app.ui.has_class(c, "ph-sw-acts"));
	acts.map_or(0.0, |a| app.ui.rect(a).raw().w)
}

/// A press on a row: may become a swipe; another row left open closes.
fn down(doc: &mut Document, ev: &mut Event) {
	if ev.button != PointerButton::Primary {
		return;
	}
	let wrap = ev.current;
	if row_of(doc, wrap).is_none() {
		return;
	}
	// The drawer's own sideways drag stays off a row a finger swipes.
	ev.stop();
	let (x, y, time) = (ev.x, ev.y, ev.time);
	crate::view::defer(doc, move |app| swipe_down(app, wrap, x, y, time));
}

/// The finger moving: once the gesture arena gave the row the press, it
/// follows it, and its release clicks nothing.
fn moved(doc: &mut Document, ev: &mut Event) {
	let wrap = ev.current;
	let won = doc.gesture_won(wrap);
	let (x, y, time) = (ev.x, ev.y, ev.time);
	crate::view::defer(doc, move |app| swipe_moved(app, wrap, x, y, time, won));
}

/// The finger lifted: an armed full swipe runs the last action; else the
/// row settles open (past half its actions, or thrown left) or closed.
fn up(doc: &mut Document, _: &mut Event) {
	crate::view::defer(doc, swipe_up);
}

/// The system took the pointer: the row goes back where it was.
fn cancel(doc: &mut Document, _: &mut Event) {
	crate::view::defer(doc, swipe_cancel);
}

/// Sets up a press on `wrap`'s row: what the row was, and the ways the
/// arena may give the finger the press.
fn swipe_down(app: &mut Aiden, wrap: NodeId, x: f32, y: f32, time: f64) {
	if !app.ui.contains(wrap) {
		return;
	}
	let Some(row) = row_of(&app.ui, wrap) else {
		return;
	};
	if app.phone_ui.bar.swipes.open.is_some_and(|w| w != wrap) {
		close(app);
	}
	let from = if app.phone_ui.bar.swipes.open == Some(wrap) {
		-reach(app, wrap)
	} else {
		0.0
	};
	// Toward the actions, or back to rest from an open row.
	app.ui
		.set_attr(wrap, "data-gesture-drag", if from < 0.0 { "x" } else { "left" });
	app.phone_ui.bar.swipes.press = Some(Press {
		wrap,
		row,
		x0: x,
		y0: y,
		from,
		at: from,
		moving: false,
		armed: false,
		last: (x, time),
		v: 0.0,
	});
}

/// The finger on `wrap` moving to (`x`, `y`); `won`: the arena gave it the
/// press.
fn swipe_moved(app: &mut Aiden, wrap: NodeId, x: f32, y: f32, time: f64, won: bool) {
	let Some(mut p) = app.phone_ui.bar.swipes.press else {
		return;
	};
	if p.wrap != wrap {
		return;
	}
	let d = Vec2::new(x, y) - Vec2::new(p.x0, p.y0);
	if !p.moving {
		if !won {
			return;
		}
		p.moving = true;
		app.ui.add_class(p.row, "ph-sw-drag");
	}
	if !app.ui.contains(p.row) || !app.ui.contains(p.wrap) {
		return;
	}
	let reach = reach(app, p.wrap);
	let width = app.ui.rect(p.wrap).raw().w.max(1.0);
	let raw = (p.from + d.x).min(0.0);
	// Past its actions the row moves on more slowly (rubber band).
	p.at = if raw < -reach {
		-reach + (raw + reach) * RUBBER
	} else {
		raw
	};
	let armed = -raw > width * FULL;
	if armed != p.armed {
		p.armed = armed;
		app.ui.toggle_class(p.wrap, "ph-sw-full", armed);
		if armed {
			touch::haptic(app, Haptic::Rigid);
		}
	}
	let dt = (time - p.last.1).max(1.0) as f32;
	p.v = (x - p.last.0) / dt;
	p.last = (x, time);
	app.ui
		.style(p.row)
		.set(P::Transform, Transform::translate_x(p.at));
	app.phone_ui.bar.swipes.press = Some(p);
}

/// The finger lifted [`swipe_moved`] to: an armed full swipe runs the last
/// action; else the row settles open (past half its actions, or thrown
/// left) or closed.
fn swipe_up(app: &mut Aiden) {
	let Some(p) = app.phone_ui.bar.swipes.press.take() else {
		return;
	};
	if !p.moving {
		return;
	}
	app.ui.remove_class(p.row, "ph-sw-drag");
	app.ui.remove_class(p.wrap, "ph-sw-full");
	if p.armed {
		settle(app, p.wrap, p.row, 0.0);
		app.phone_ui.bar.swipes.open = None;
		let last = app
			.ui
			.children(p.wrap)
			.iter()
			.copied()
			.find(|&c| app.ui.has_class(c, "ph-sw-acts"))
			.and_then(|a| app.ui.children(a).last().copied());
		if let Some(last) = last {
			app.ui.click(last);
		}
		return;
	}
	let reach = reach(app, p.wrap);
	let open = p.v < -FLING || (p.v <= FLING && -p.at > reach / 2.0);
	if open {
		settle(app, p.wrap, p.row, -reach);
		if app.phone_ui.bar.swipes.open != Some(p.wrap) {
			touch::haptic(app, Haptic::Light);
		}
		app.phone_ui.bar.swipes.open = Some(p.wrap);
	} else {
		settle(app, p.wrap, p.row, 0.0);
		app.phone_ui.bar.swipes.open = None;
	}
}

/// The system took the pointer: the row goes back where it was.
fn swipe_cancel(app: &mut Aiden) {
	let Some(p) = app.phone_ui.bar.swipes.press.take() else {
		return;
	};
	app.ui.remove_class(p.row, "ph-sw-drag");
	app.ui.remove_class(p.wrap, "ph-sw-full");
	settle(app, p.wrap, p.row, p.from);
}

/// Moves `row` to `at` on its spring (`phone.css`), its wrap marked open
/// while it rests on its actions.
fn settle(app: &mut Aiden, wrap: NodeId, row: NodeId, at: f32) {
	if !app.ui.contains(wrap) || !app.ui.contains(row) {
		return;
	}
	app.ui.toggle_class(wrap, "ph-sw-open", at < 0.0);
	if at == 0.0 {
		app.ui.style(row).clear(P::Transform);
	} else {
		app.ui
			.style(row)
			.set(P::Transform, Transform::translate_x(at));
	}
}
