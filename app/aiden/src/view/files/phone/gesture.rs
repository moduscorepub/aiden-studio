//! A finger on the page's rows: tap, swipe and long press.
//!
//! - **Tap** opens what the row stands for ([`activate`]): a folder pushes its
//!   page, a file opens (files-open's page), a changed file its diff, a branch
//!   its commits. While selecting it toggles the row's check.
//! - **Swipe** (files-browse-08, -04, -05): a sideways drag the engine's
//!   gesture arena gives the row (past the slop, only toward a side with
//!   actions or back toward rest: [`eligible`]) moves the row's content 1:1
//!   over the actions under it; vertical drags and declined ways still scroll.
//!   Let go past half its actions it rests open on them; past [`FULL`] of the
//!   row's width the outermost action stretches to fill and runs on release (a
//!   rigid impact as the threshold is crossed, either way). Each swipe action
//!   is also in the long-press menu. A tap elsewhere closes an open row.
//! - **Long press** (a secondary press, what a held finger sends) lifts the row
//!   into its preview and menu ([`super::acts::lift`]).

use aiden_ui::{
	Document, EventKind, NodeId, PointerButton, Tag,
	css::{Property as P, Transform},
	ui,
};
use aiden_studio_icons::Icon;

use super::{Over, acts};
use crate::view::{
	Aiden,
	touch::{self, Haptic},
};

/// Past this share of the row's width a release runs the outermost action.
const FULL: f32 = 0.6;
/// One action's width under the row (px).
const ACT_W: f32 = 88.0;

/// What a row stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
	/// An entry of the folder (root-relative).
	Entry {
		/// Its path.
		rel: Vec<u8>,
		/// A folder.
		dir: bool,
	},
	/// A changed file of the Changed scope (repository-relative).
	Change {
		/// Its path.
		path:   String,
		/// The staged side (else the worktree's).
		staged: bool,
	},
	/// A local branch.
	Branch {
		/// Its name.
		name:    String,
		/// Checked out.
		current: bool,
	},
	/// A remote-tracking branch.
	Remote(String),
	/// A remote (its branches push).
	RemoteList(String),
	/// A stash entry.
	Stash(usize),
	/// A tag.
	Tag(String),
}

/// What a swipe reveals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
	/// Insert the path at the prompt.
	Insert,
	/// Move it (the folder picker).
	Move,
	/// Move it to the Trash.
	Delete,
	/// Stage it.
	Stage,
	/// Unstage it.
	Unstage,
	/// Discard its changes (asks).
	Discard,
	/// The long-press menu.
	More,
	/// Check the branch out.
	Checkout,
	/// Delete the branch or tag (asks).
	Remove,
	/// Apply the stash.
	Apply,
}

impl Act {
	/// Its label.
	fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Insert => aiden_i18n::tr!("files_companion.files_phone_gesture.insert_path"),
			Self::Move => aiden_i18n::tr!("files_companion.files_phone_gesture.move"),
			Self::Delete => aiden_i18n::tr!("files_companion.files_phone_gesture.delete"),
			Self::Stage => aiden_i18n::tr!("files_companion.files_phone_gesture.stage"),
			Self::Unstage => aiden_i18n::tr!("files_companion.files_phone_gesture.unstage"),
			Self::Discard => aiden_i18n::tr!("files_companion.files_phone_gesture.discard"),
			Self::More => aiden_i18n::tr!("files_companion.files_phone_gesture.more"),
			Self::Checkout => aiden_i18n::tr!("files_companion.files_phone_gesture.check_out"),
			Self::Remove => aiden_i18n::tr!("files_companion.files_phone_gesture.delete"),
			Self::Apply => aiden_i18n::tr!("files_companion.files_phone_gesture.apply"),
		}
	}

	/// Its icon.
	const fn icon(self) -> Icon {
		match self {
			Self::Insert => Icon::PathInsert,
			Self::Move => Icon::FolderGo,
			Self::Delete | Self::Remove => Icon::Trash,
			Self::Stage => Icon::Plus,
			Self::Unstage => Icon::Minus,
			Self::Discard => Icon::Undo,
			Self::More => Icon::More,
			Self::Checkout => Icon::Branch,
			Self::Apply => Icon::Stash,
		}
	}

	/// Its tone class (`.sw-*`, `files.css`).
	const fn tone(self) -> &'static str {
		match self {
			Self::Insert | Self::Checkout | Self::Apply => "sw-acc",
			Self::Move | Self::More | Self::Unstage => "sw-neu",
			Self::Delete | Self::Remove | Self::Discard => "sw-bad",
			Self::Stage => "sw-ok",
		}
	}
}

/// The actions a target's row reveals: those under its leading edge (a
/// swipe right), then those under its trailing edge (a swipe left),
/// outermost first.
fn acts(target: &Target) -> (Vec<Act>, Vec<Act>) {
	match target {
		Target::Entry { .. } => (vec![Act::Insert], vec![Act::Delete, Act::Move]),
		Target::Change { staged: false, .. } => (vec![Act::Stage], vec![Act::Discard, Act::More]),
		Target::Change { staged: true, .. } => (vec![Act::Unstage], vec![Act::More]),
		Target::Branch { current: false, .. } => (Vec::new(), vec![Act::Remove, Act::Checkout]),
		Target::Stash(_) => (Vec::new(), vec![Act::Remove, Act::Apply]),
		Target::Branch { current: true, .. }
		| Target::Remote(_)
		| Target::RemoteList(_)
		| Target::Tag(_) => (Vec::new(), Vec::new()),
	}
}

/// A press on a row.
#[derive(Clone, Debug)]
struct Press {
	/// The row.
	row:     NodeId,
	/// Where the finger landed.
	x0:      f32,
	/// The row's offset when the press began (an open row moves on).
	from:    f32,
	/// It became a swipe.
	swiping: bool,
	/// The offset now.
	dx:      f32,
	/// Past [`FULL`].
	full:    bool,
}

/// The rows' gesture state ([`super::Page::gesture`]).
#[derive(Default)]
pub struct State {
	/// A press in progress.
	press: Option<Press>,
	/// A row resting open on its actions, and its offset.
	open:  Option<(NodeId, f32)>,
	/// A swipe just ended: the click that follows its release is not a tap.
	ate:   bool,
}

/// Actions emitted by a row's pointer/key/timer listeners up to the phone page.
#[derive(Clone, Debug)]
pub enum GestureAction {
	Lift(NodeId),
	Down { row: NodeId, x: f32 },
	Moved { row: NodeId, x: f32 },
	Up { row: NodeId },
	Cancel,
	Click(NodeId),
	Tap(NodeId),
	Act { row: NodeId, act: Act },
	Settled { row: NodeId, closed: bool },
}

/// Marker so [`bind_doc`] attaches listeners at most once per row element.
struct GestureBound;

/// Currently open swipe row mirrored onto `body` for synchronous `PointerDown`
/// capture.
struct OpenSwipe(Option<NodeId>);

fn sync_open_swipe(app: &mut Aiden) {
	let body = super::body_node(app);
	if body != NodeId::default() {
		app.ui
			.set_state(body, OpenSwipe(app.tree.phone.gesture.open.map(|(r, _)| r)));
	}
}

/// Listens on the page for taps that close an open row and receives
/// [`GestureAction`]s.
pub fn attach(app: &mut Aiden, root: NodeId, body: NodeId) {
	app.ui.on_action::<GestureAction>(root, |doc, action| {
		let action = action.clone();
		crate::view::defer(doc, move |app| {
			handle(app, &action);
		});
		true
	});
	app.ui.set_state(body, OpenSwipe(None));
	app.ui
		.on_capture(body, EventKind::PointerDown, move |doc, ev| {
			if let Some(&OpenSwipe(Some(row))) = doc.state::<OpenSwipe>(body)
				&& !doc.ancestors(ev.target).any(|a| a == row)
				&& ev.target != row
			{
				ev.stop();
				ev.prevent();
				crate::view::defer(doc, |app| {
					close_open(app);
					app.tree.phone.gesture.ate = true;
				});
			}
		});
}

/// Binds row `row`'s gestures idempotently on `doc` (its [`Target`] lives on
/// `row`).
pub fn bind_doc(doc: &mut Document, row: NodeId) {
	if doc.state::<GestureBound>(row).is_some() {
		return;
	}
	doc.set_state(row, GestureBound);
	doc.on_event(row, EventKind::PointerDown, move |doc, ev| {
		if ev.button == PointerButton::Secondary {
			ev.prevent();
			ev.stop();
			doc.emit(row, GestureAction::Lift(row));
			return;
		}
		if ev.button != PointerButton::Primary {
			return;
		}
		doc.emit(row, GestureAction::Down { row, x: ev.x });
	});
	doc.on_event(row, EventKind::PointerMove, move |doc, ev| {
		doc.emit(row, GestureAction::Moved { row, x: ev.x });
	});
	doc.on_event(row, EventKind::PointerUp, move |doc, _ev| {
		doc.emit(row, GestureAction::Up { row });
	});
	doc.on_event(row, EventKind::PointerCancel, move |doc, _ev| {
		doc.emit(row, GestureAction::Cancel);
	});
	doc.on_event(row, EventKind::Click, move |doc, ev| {
		if doc
			.ancestors(ev.target)
			.any(|a| doc.has_class(a, "fb-acts"))
		{
			ev.stop();
			return;
		}
		doc.emit(row, GestureAction::Click(row));
	});
	doc.on_event(row, EventKind::KeyDown, move |doc, ev| {
		if ev.key == Some(aiden_ui::Key::Enter) && ev.target == ev.current {
			ev.prevent();
			doc.emit(row, GestureAction::Tap(row));
		}
	});
}

/// Dispatches [`GestureAction`]s emitted by rows and swipe settle timers.
pub fn handle(app: &mut Aiden, action: &GestureAction) -> bool {
	match *action {
		GestureAction::Lift(row) => {
			if app.tree.phone.picked.is_none()
				&& app.tree.phone.rename.is_none()
				&& let Some(target) = app.ui.state::<Target>(row).cloned()
			{
				close_open(app);
				acts::lift(app, row, target);
			}
		},
		GestureAction::Down { row, x } => down(app, row, x),
		GestureAction::Moved { row, x } => moved(app, row, x),
		GestureAction::Up { row } => up(app, row),
		GestureAction::Cancel => cancel(app),
		GestureAction::Click(row) => click(app, row),
		GestureAction::Tap(row) => tap(app, row),
		GestureAction::Act { row, act } => {
			app.tree.phone.gesture.ate = false;
			close_open(app);
			if let Some(target) = app.ui.state::<Target>(row).cloned() {
				run(app, row, &target, act, false);
			}
		},
		GestureAction::Settled { row, closed } => settled(app, row, closed),
	}
	true
}

/// Drops every press and open row (a navigation, the page closing).
pub fn reset(app: &mut Aiden) {
	let g = &mut app.tree.phone.gesture;
	g.press = None;
	g.ate = false;
	if let Some((row, _)) = g.open.take() {
		settle(app, row, 0.0);
		sync_open_swipe(app);
	}
}

/// The row's sliding content.
fn slide(app: &Aiden, row: NodeId) -> Option<NodeId> {
	app.ui
		.children(row)
		.iter()
		.copied()
		.find(|&c| app.ui.has_class(c, "fb-slide"))
}

/// A primary press on a row.
fn down(app: &mut Aiden, row: NodeId, x: f32) {
	if app.tree.phone.rename.is_some() {
		// Renaming, no row swipes.
		app.ui.remove_attr(row, "data-gesture-drag");
		return;
	}
	let from = match app.tree.phone.gesture.open {
		Some((open, dx)) if open == row => dx,
		_ => 0.0,
	};
	app.tree.phone.gesture.ate = false;
	let ways = eligible(app, row, from);
	if ways.is_empty() {
		app.ui.remove_attr(row, "data-gesture-drag");
	} else {
		app.ui.set_attr(row, "data-gesture-drag", ways);
	}
	app.tree.phone.gesture.press =
		Some(Press { row, x0: x, from, swiping: false, dx: from, full: false });
}

/// The ways the gesture arena may give row `row` a press (resting at
/// offset `from`): toward a side with actions under it, or back toward rest
/// from an open side; none while picking.
fn eligible(app: &Aiden, row: NodeId, from: f32) -> &'static str {
	let Some(target) = app.ui.state::<Target>(row) else {
		return "";
	};
	if app.tree.phone.picked.is_some() {
		return "";
	}
	let (lead, trail) = acts(target);
	// A finger moving right shows the leading actions; left, the trailing.
	match (!lead.is_empty() || from < 0.0, !trail.is_empty() || from > 0.0) {
		(true, true) => "x",
		(true, false) => "right",
		(false, true) => "left",
		(false, false) => "",
	}
}

/// The finger moving: once the arena gave the row the press, the row
/// follows it.
fn moved(app: &mut Aiden, current: NodeId, x: f32) {
	let Some(mut press) = app.tree.phone.gesture.press.clone() else {
		return;
	};
	if press.row != current {
		return;
	}
	let dx = x - press.x0;
	if !press.swiping {
		if !app.ui.gesture_won(press.row) {
			return;
		}
		let Some(target) = app.ui.state::<Target>(press.row).cloned() else {
			return;
		};
		press.swiping = true;
		if app
			.tree
			.phone
			.gesture
			.open
			.is_some_and(|(r, _)| r != press.row)
		{
			close_open(app);
		}
		under(app, press.row, &target);
		app.ui.add_class(press.row, "swiping");
	}
	let width = app.ui.rect(press.row).raw().w.max(1.0);
	let Some(target) = app.ui.state::<Target>(press.row).cloned() else {
		return;
	};
	let (lead, trail) = acts(&target);
	let mut at = press.from + dx;
	// No side without actions; past the actions, rubber-banded.
	if lead.is_empty() {
		at = at.min(0.0);
	}
	if trail.is_empty() {
		at = at.max(0.0);
	}
	let full = at.abs() > width * FULL;
	if full != press.full {
		// Staging lifts the row into another group: a medium impact; every
		// other full swipe is a rigid one.
		let feel = if matches!(target, Target::Change { .. }) && at > 0.0 {
			Haptic::Medium
		} else {
			Haptic::Rigid
		};
		touch::haptic(app, feel);
		let ui = &mut app.ui;
		ui.toggle_class(press.row, "full", full);
		// The outer action's fill springs over the strip (files.css
		// `.fb-act.outer`).
		ui.style(press.row)
			.var("--v", if full { 1.0f32 } else { 0.0 });
	}
	press.full = full;
	press.dx = at;
	if let Some(s) = slide(app, press.row) {
		app.ui
			.style(s)
			.set(P::Transform, Transform::translate_x(at));
	}
	app.ui
		.style(press.row)
		.var("--fb-dx", aiden_ui::css::Length::Px(at.abs()));
	app.tree.phone.gesture.press = Some(press);
}

/// The finger lifted: a swipe rests open, closes or runs its outermost
/// action.
fn up(app: &mut Aiden, current: NodeId) {
	let Some(press) = app.tree.phone.gesture.press.take() else {
		return;
	};
	if !press.swiping || press.row != current {
		return;
	}
	app.tree.phone.gesture.ate = true;
	let row = press.row;
	let Some(target) = app.ui.state::<Target>(row).cloned() else {
		settle(app, row, 0.0);
		return;
	};
	let (lead, trail) = acts(&target);
	let side = if press.dx > 0.0 { &lead } else { &trail };
	if press.full {
		let act = side[0];
		settle(app, row, 0.0);
		app.tree.phone.gesture.open = None;
		sync_open_swipe(app);
		run(app, row, &target, act, true);
		return;
	}
	let room = ACT_W * side.len() as f32;
	if press.dx.abs() > room * 0.5 {
		let at = room.copysign(press.dx);
		settle(app, row, at);
		app.tree.phone.gesture.open = Some((row, at));
	} else {
		settle(app, row, 0.0);
		app.tree.phone.gesture.open = None;
	}
	sync_open_swipe(app);
}

/// The system took the finger: the row goes back where it was.
fn cancel(app: &mut Aiden) {
	if let Some(press) = app.tree.phone.gesture.press.take()
		&& press.swiping
	{
		settle(app, press.row, press.from);
	}
}

/// A click on a row: a tap, unless a swipe ended in it.
fn click(app: &mut Aiden, row: NodeId) {
	if std::mem::take(&mut app.tree.phone.gesture.ate) {
		return;
	}
	tap(app, row);
}

/// A tap on row `row`.
fn tap(app: &mut Aiden, row: NodeId) {
	let Some(target) = app.ui.state::<Target>(row).cloned() else {
		return;
	};
	if app.tree.phone.rename.is_some() {
		return;
	}
	if let (Some(_), Target::Entry { rel, .. }) = (&app.tree.phone.picked, &target) {
		acts::toggle_pick(app, rel.clone());
		return;
	}
	activate(app, &target);
}

/// Opens what `target` stands for.
pub fn activate(app: &mut Aiden, target: &Target) {
	match target {
		Target::Entry { rel, dir: true } => super::push(app, rel.clone()),
		Target::Entry { rel, dir: false } => acts::open_file(app, rel),
		Target::Change { path, staged } => super::changed::show_diff(app, path, *staged),
		Target::Branch { name, .. } | Target::Remote(name) | Target::Tag(name) => {
			super::branches::show_commits(app, name);
		},
		Target::Stash(i) => super::branches::show_stash(app, *i),
		Target::RemoteList(remote) => super::push_over(app, Over::Branches(Some(remote.clone()))),
	}
}

/// Builds the actions under row `row` for `target` (once per swipe).
fn under(app: &mut Aiden, row: NodeId, target: &Target) {
	let (lead, trail) = acts(target);
	let old: Vec<NodeId> = app
		.ui
		.children(row)
		.iter()
		.copied()
		.filter(|&c| app.ui.has_class(c, "fb-acts"))
		.collect();
	for node in old {
		app.ui.remove(node);
	}
	let first = app.ui.children(row).first().copied();
	app.ui.add_class(row, "armed");
	let doc = &mut app.ui;
	for (side, list) in [("lead", lead), ("trail", trail)] {
		if list.is_empty() {
			continue;
		}
		let host = doc.create(Tag::Div);
		doc.insert_before(row, host, first);
		// The outermost action sits at the row's edge.
		let ordered: Vec<Act> = if side == "lead" {
			list.clone()
		} else {
			list.iter().rev().copied().collect()
		};
		let outer = list[0];
		ui!(patch doc, host =>
			<div class={format!("fb-acts {side}")}>
				for &act in &ordered, key = act as u8 {
					<button class={format!("fb-act {}", act.tone())} class:outer={act == outer}
						type="button" on:click={GestureAction::Act { row, act }}>
						<span class="fb-act-i" aria-hidden="true">
							<Icon props={act.icon()}/>
						</span>
						<span class="fb-act-l">{act.label()}</span>
					</button>
				}
			</div>
		);
	}
}

/// Moves row `row`'s content to `at` on a snappy spring (0: closed).
fn settle(app: &mut Aiden, row: NodeId, at: f32) {
	if !app.ui.contains(row) {
		return;
	}
	let Some(s) = slide(app, row) else {
		return;
	};
	let ui = &mut app.ui;
	ui.remove_class(row, "swiping");
	ui.remove_class(row, "full");
	ui.style(row).var("--v", 0.0f32);
	ui.add_class(s, "settle");
	if at == 0.0 {
		ui.style(s).clear(P::Transform);
	} else {
		ui.style(s).set(P::Transform, Transform::translate_x(at));
	}
	ui.style(row)
		.var("--fb-dx", aiden_ui::css::Length::Px(at.abs()));
	let closed = at == 0.0;
	app.ui.after_for(row, 450.0, move |doc| {
		if doc.contains(s) {
			doc.remove_class(s, "settle");
		}
		doc.emit(row, GestureAction::Settled { row, closed });
	});
}

/// Cleans up `.fb-acts` after the row settles closed.
fn settled(app: &mut Aiden, row: NodeId, closed: bool) {
	if closed && app.tree.phone.gesture.open.is_none_or(|(r, _)| r != row) {
		let gone: Vec<NodeId> = app
			.ui
			.children(row)
			.iter()
			.copied()
			.filter(|&c| app.ui.has_class(c, "fb-acts"))
			.collect();
		for node in gone {
			app.ui.remove(node);
		}
		if app.ui.contains(row) {
			app.ui.remove_class(row, "armed");
		}
	}
}

/// Closes the row resting open.
pub fn close_open(app: &mut Aiden) {
	if let Some((row, _)) = app.tree.phone.gesture.open.take() {
		settle(app, row, 0.0);
		sync_open_swipe(app);
	}
}

/// Runs swipe action `act` on `target` (row `row`); `full`: a full swipe
/// let go.
fn run(app: &mut Aiden, row: NodeId, target: &Target, act: Act, full: bool) {
	match (act, target) {
		(Act::Insert, Target::Entry { rel, .. }) => {
			acts::insert(app, std::slice::from_ref(rel), !full);
		},
		(Act::Move, Target::Entry { rel, .. }) => acts::move_picker(app, vec![rel.clone()]),
		(Act::Delete, Target::Entry { rel, .. }) => acts::trash(app, vec![rel.clone()], Some(row)),
		(Act::Stage, Target::Change { path, .. }) => super::changed::stage(app, path, true),
		(Act::Unstage, Target::Change { path, .. }) => super::changed::stage(app, path, false),
		(Act::Discard, Target::Change { path, .. }) => super::changed::confirm_discard(app, path),
		(Act::More, _) => acts::lift(app, row, target.clone()),
		(Act::Checkout, Target::Branch { name, .. }) => super::branches::checkout(app, name),
		(Act::Remove, Target::Branch { name, .. }) => super::branches::confirm_delete(app, name),
		(Act::Remove, Target::Stash(i)) => super::branches::stash_drop(app, *i),
		(Act::Apply, Target::Stash(i)) => super::branches::stash_apply(app, *i),
		_ => {},
	}
}
