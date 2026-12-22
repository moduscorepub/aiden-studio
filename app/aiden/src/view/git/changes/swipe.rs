//! Swiping a working-tree row on the phone (git-changes-03).
//!
//! The row follows the finger sideways 1:1 over the actions lying under it.
//! Right is the positive action: Stage (Unstage on a staged row, Resolved on
//! a conflict); past half the row's width it stretches across with a medium
//! impact, and letting go runs it. Left reveals Stash and, on an unstaged
//! row, Discard…; let go past the reveal and the row rests open on them, a
//! tap on one runs it; swiped on past the full threshold it asks to discard
//! at once. Each action is also on the row: the trailing button stages, the
//! long press opens the file's sheet with Stash and Discard.
//!
//! A vertical move is the list's: the engine's gesture arena gives the row
//! only a sideways press past the slop, and only toward a side with actions
//! (or back toward rest from an open side); anything else pans the list and
//! the row sees a cancel.

use aiden_git::ops::Op;
use aiden_i18n::tr;
use aiden_math::Vec2;
use aiden_ui::{Document, EventKind, NodeId, Tag, TimerId, css::Property as P, ui};
use aiden_studio_icons::Icon;

use super::files::{ListKind, Sheet};
use crate::view::{
	Aiden, git,
	touch::{self, Haptic},
};

/// One revealed action's width (px).
const ACTION: f32 = 88.0;
/// The share of the row's width past which a swipe runs its action.
const FULL: f32 = 0.5;
/// How long the row takes to settle back (ms; `.kp-settle` in
/// git-phone.css).
const SETTLE_MS: f64 = 350.0;

/// A row being swiped, or resting open on its actions.
pub struct Swipe {
	/// The row (`.kp-row`).
	row:      NodeId,
	/// Its sheet.
	sheet:    Sheet,
	/// The row is in the staged list.
	staged:   bool,
	/// The file is conflicted.
	conflict: bool,
	/// The file.
	path:     String,
	/// Where the finger went down.
	start:    Vec2,
	/// The row's offset (px; right positive).
	dx:       f32,
	/// The offset it had when the finger went down (open rows start there).
	from:     f32,
	/// The row's width.
	width:    f32,
	/// The finger moves the row (the arena gave it the press).
	live:     bool,
	/// The offset is past the full threshold.
	past:     bool,
	/// The finger is down.
	down:     bool,
}

#[derive(Clone, Copy)]
enum SwipeAction {
	Stash,
	Discard,
}

/// The actions live under the translated row, in its virtual slot. They
/// belong to that keyed row, not to the next file that occupies the slot.
struct Layer(NodeId);

struct Settling(TimerId);

pub(super) fn remove_layer(doc: &mut Document, slot: NodeId) {
	if let Some(Layer(node)) = doc.take_state::<Layer>(slot) {
		doc.remove(node);
	}
}

/// Installed once, when a keyed working-tree file row mounts.
pub fn attach(
	doc: &mut Document,
	sheet: Sheet,
	row: NodeId,
	kind: &ListKind,
	path: &str,
	conflict: bool,
) {
	let staged = *kind == ListKind::Staged;
	let path = path.to_owned();
	// Right stages or unstages; a conflict has no actions to its left.
	doc.set_attr(row, "data-gesture-drag", if !staged && conflict { "right" } else { "x" });
	doc.on(row, EventKind::PointerDown, move |doc, ev| {
		if ev.button != aiden_ui::PointerButton::Primary {
			return;
		}
		let point = Vec2::new(ev.x, ev.y);
		let path = path.clone();
		crate::view::defer(doc, move |app| {
			down(app, sheet, row, staged, conflict, path, point);
		});
	});
	doc.on(row, EventKind::PointerMove, move |doc, ev| {
		let x = ev.x;
		let won = doc.gesture_won(row);
		crate::view::defer(doc, move |app| moved(app, row, x, won));
	});
	doc.on(row, EventKind::PointerUp, move |doc, _| {
		crate::view::defer(doc, move |app| up(app, row));
	});
	doc.on(row, EventKind::PointerCancel, move |doc, _| {
		crate::view::defer(doc, move |app| cancel(app, row));
	});
}

/// A finger on a row: another row resting open closes; this one (open or
/// not) waits to see which way the finger goes.
fn down(
	app: &mut Aiden,
	sheet: Sheet,
	row: NodeId,
	staged: bool,
	conflict: bool,
	path: String,
	start: Vec2,
) {
	if !app.ui.contains(row) {
		return;
	}
	let Some(slot) = app.ui.parent(row) else {
		return;
	};
	if let Some(Settling(timer)) = app.ui.take_state::<Settling>(row) {
		app.ui.cancel_timer_for(row, timer);
		app.ui.remove_class(row, "kp-settle");
		remove_layer(&mut app.ui, slot);
		if app.git.changes.swallow == Some(row) {
			app.git.changes.swallow = None;
		}
	}
	let from = match app.git.changes.swipe.take() {
		Some(s) if s.row == row => s.dx,
		Some(s) => {
			close(app, s);
			0.0
		},
		None => 0.0,
	};
	let width = app.ui.rect_now(row).raw().w.max(1.0);
	app.git.changes.swipe = Some(Swipe {
		row,
		sheet,
		staged,
		conflict,
		path,
		start,
		dx: from,
		from,
		width,
		live: false,
		past: false,
		down: true,
	});
}

/// The finger moving: once the arena gave the row the press, it follows.
fn moved(app: &mut Aiden, row: NodeId, x: f32, won: bool) {
	let Some(mut s) = app.git.changes.swipe.take_if(|s| s.row == row && s.down) else {
		return;
	};
	if !app.ui.contains(row) {
		return;
	}
	let mx = x - s.start.x;
	if !s.live {
		if !won {
			app.git.changes.swipe = Some(s);
			return;
		}
		s.live = true;
		app.ui.add_class(row, "kp-drag");
		app.ui.remove_class(row, "kp-settle");
	}
	let reach = if s.staged || s.conflict { 1.0 } else { 2.0 };
	s.dx = (s.from + mx).clamp(-s.width * 0.9, s.width * 0.75);
	if !s.staged && s.conflict && s.dx < 0.0 {
		s.dx = 0.0;
	}
	let past = if s.dx > 0.0 {
		s.dx > s.width * FULL
	} else {
		!s.staged && -s.dx > (s.width * 0.6).max(reach * ACTION + 40.0)
	};
	if past != s.past {
		s.past = past;
		if past {
			touch::haptic(app, Haptic::Medium);
		}
	}
	layer(app, &s);
	app.ui
		.style(row)
		.set(P::Transform, aiden_ui::css::Transform::translate_x(s.dx));
	app.git.changes.swipe = Some(s);
}

/// Shows the actions under the row for the way it is swiped.
fn layer(app: &mut Aiden, s: &Swipe) {
	let lead = s.dx > 0.0;
	let Some(slot) = app.ui.parent(s.row) else {
		return;
	};
	let doc = &mut app.ui;
	let row = s.row;
	let node = if let Some(&Layer(node)) = doc.state::<Layer>(slot) {
		if doc.has_class(node, "kp-swl") == lead {
			doc.toggle_class(node, "full", s.past);
			return;
		}
		node
	} else {
		let node = doc.create(Tag::Div);
		// The row is the slot's keyed first child; its z-index keeps this
		// absolutely positioned sibling behind it during a reveal.
		doc.append(slot, node);
		doc.set_state(slot, Layer(node));
		doc.on_action::<SwipeAction>(node, move |doc, &action| {
			crate::view::defer(doc, move |app| {
				let Some(s) = app
					.git
					.changes
					.swipe
					.as_ref()
					.filter(|s| s.row == row && !s.down && s.from < 0.0 && app.ui.contains(node))
				else {
					return;
				};
				let (sheet, path) = (s.sheet, s.path.clone());
				match action {
					SwipeAction::Stash => stash(app, sheet, &path),
					SwipeAction::Discard => discard(app, sheet, &path),
				}
			});
			true
		});
		node
	};
	ui!(patch doc, node =>
		<div class:kp-swl={lead} class:kp-swt={!lead} class:full={s.past}
			aria-hidden={lead.then_some("true")}>
			if lead {
				<span class="kp-swa ok">
					{if s.staged {
						tr!("git.changes_swipe.unstage")
					} else if s.conflict {
						tr!("git.changes_swipe.resolved")
					} else {
						tr!("git.changes_swipe.stage")
					}}
				</span>
			} else {
				<button class="kp-swa more" tabindex="-1" on:click={|doc, ev| {
					ev.stop();
					doc.emit(ev.current, SwipeAction::Stash);
				}}><i:stash/>{tr!("git.changes_swipe.stash")}</button>
				if !s.staged {
					<button class="kp-swa bad" tabindex="-1" on:click={|doc, ev| {
						ev.stop();
						doc.emit(ev.current, SwipeAction::Discard);
					}}><i:trash/>{tr!("git.changes_swipe.discard")}</button>
				}
			}
		</div>
	);
}

/// The finger lifted: a swipe past the threshold runs its action; a left
/// swipe past the reveal rests open; anything else settles back.
fn up(app: &mut Aiden, row: NodeId) {
	let Some(mut s) = app.git.changes.swipe.take_if(|s| s.row == row && s.down) else {
		return;
	};
	if !app.ui.contains(row) {
		return;
	}
	s.down = false;
	if !s.live {
		// A tap: an open row closes instead of opening the diff.
		if s.from != 0.0 {
			s.live = true;
			settle(app, s, 0.0);
		}
		return;
	}
	s.live = true;
	if s.dx > 0.0 && s.past {
		let op = if s.staged {
			Op::Unstage(vec![s.path.clone()])
		} else {
			Op::Stage(vec![s.path.clone()])
		};
		if let Some(origin) = s.sheet.origin(app) {
			git::run(app, &origin, op);
		}
		settle(app, s, 0.0);
		app.render();
	} else if s.dx < 0.0 && s.past {
		let (sheet, path) = (s.sheet, s.path.clone());
		settle(app, s, 0.0);
		discard(app, sheet, &path);
	} else if s.dx < -ACTION * 0.5 {
		let open = if s.staged { ACTION } else { ACTION * 2.0 };
		settle(app, s, -open);
	} else {
		settle(app, s, 0.0);
	}
}

/// The engine took the finger (the list pans): the row settles back.
fn cancel(app: &mut Aiden, row: NodeId) {
	if let Some(mut s) = app.git.changes.swipe.take_if(|s| s.row == row && s.down) {
		s.down = false;
		let to = if s.from < 0.0 { s.from } else { 0.0 };
		settle(app, s, to);
	}
}

/// Springs the row to `to`: open (kept as the resting swipe) or closed.
fn settle(app: &mut Aiden, mut s: Swipe, to: f32) {
	let row = s.row;
	if !app.ui.contains(row) {
		return;
	}
	app.ui.remove_class(row, "kp-drag");
	app.ui.add_class(row, "kp-settle");
	app.ui
		.style(row)
		.set(P::Transform, aiden_ui::css::Transform::translate_x(to));
	s.dx = to;
	s.from = to;
	s.past = false;
	if to != 0.0 {
		app.git.changes.swipe = Some(s);
		return;
	}
	// Swallow the click this lift sends. A new press cancels this cleanup
	// before it can remove the next gesture's layer.
	app.git.changes.swallow = Some(row);
	let timer = app.ui.after_for(row, SETTLE_MS, move |doc| {
		let _ = doc.take_state::<Settling>(row);
		if let Some(slot) = doc.parent(row) {
			remove_layer(doc, slot);
		}
		doc.remove_class(row, "kp-settle");
		crate::view::defer(doc, move |app| {
			if app.git.changes.swallow == Some(row) {
				app.git.changes.swallow = None;
			}
		});
	});
	app.ui.set_state(row, Settling(timer));
}

/// Closes swipe `s` (another row went down, or the list rebuilt).
fn close(app: &mut Aiden, s: Swipe) {
	settle(app, s, 0.0);
}

/// Whether a click on `row` ends a swipe rather than opening its file.
pub fn swallow(app: &mut Aiden, row: NodeId) -> bool {
	if app.git.changes.swallow == Some(row) {
		app.git.changes.swallow = None;
		return true;
	}
	app.git
		.changes
		.swipe
		.as_ref()
		.is_some_and(|s| s.row == row && s.from != 0.0)
}

/// Stash: stashes the file's changes (both sides).
fn stash(app: &mut Aiden, sheet: Sheet, path: &str) {
	if let Some(s) = app.git.changes.swipe.take() {
		close(app, s);
	}
	if let Some(origin) = sheet.origin(app) {
		git::run(app, &origin, Op::StashFile(path.to_owned()));
	}
	touch::haptic(app, Haptic::Light);
	app.render();
}

/// Discard…: asks before discarding the file's unstaged changes.
fn discard(app: &mut Aiden, sheet: Sheet, path: &str) {
	if let Some(s) = app.git.changes.swipe.take() {
		close(app, s);
	}
	if let Some(origin) = sheet.origin(app) {
		super::confirm_discard(app, &origin, &[path.to_owned()]);
	}
}
