//! Drag and drop in the Files block.
//!
//! **Out.** A primary press on an item arms a drag of the selection when the
//! item is in it, else of the item ([`files::drag::arm_paths`]). It is the
//! file tree's own drag, so terminals, editor blocks, the New tab button,
//! the tree and other Files blocks take it as they take the tree's rows.
//!
//! **In.** A folder's item takes a drop into that folder; elsewhere a
//! Miller column takes it into the folder it lists and the stage into the
//! folder it shows ([`items::drop_target`]). Files of the block's host from
//! the tree or a Files block move (⌥ copies); files from outside move within
//! a volume and copy across (⌥ copy, ⌘ move), and upload onto a remote
//! host's block ([`files::drag::landing`]). The target wears `.drop`, a
//! folder's item opens after [`SPRING_MS`] of rest, and the scroller under
//! the pointer scrolls within [`EDGE`] px of its top or bottom. Moves and
//! copies run as the block's own operations, undone with ⌘Z.
//!
//! [`files::drag::arm_paths`]: crate::view::files::drag::arm_paths
//! [`files::drag::landing`]: crate::view::files::drag::landing

use std::path::{Path, PathBuf};

use aiden_kit::drag::{self as kit, AutoScroll};
use aiden_ui::{
	Document, DragOps, DropOp, Event, EventKind, Modifiers, NodeId, TimerId, gfx::Vec2,
};

use super::{
	ExplorerView,
	items::{self, DropTarget},
	model::EntryItem,
	ops,
};
use crate::{
	session::hosts,
	view::{
		Aiden,
		files::drag::{self as files, Restore},
	},
};

/// How long a drag rests on a folder's item before it opens (ms).
const SPRING_MS: f64 = 600.0;
/// The band (the sheet's px) at a scroller's top and bottom edges that
/// scrolls.
const EDGE: f32 = 24.0;
/// The fastest edge scroll (the sheet's px per tick).
const SCROLL_MAX: f32 = 14.0;
/// The stage's scrollers: List, Grid, a Miller column, the Gallery strip.
const SCROLLERS: [&str; 4] = ["ex-list-body", "ex-grid-scroll", "ex-col", "ex-gal-strip"];

/// A drag over the block (on [`ExplorerView::drop`]).
#[derive(Default)]
pub(super) struct DropState {
	/// The element the drag entered last; its `DragLeave` is the drag
	/// leaving the block.
	under:    Option<NodeId>,
	/// The element wearing `.drop`.
	lit:      Option<NodeId>,
	/// The modifiers at the last `DragOver` (a `Drop` carries none).
	mods:     Modifiers,
	/// The folder waiting to open, and its timer.
	spring:   Option<(PathBuf, TimerId)>,
	/// The scroller under the pointer, and its edge scroll.
	scroller: Option<NodeId>,
	scroll:   AutoScroll,
}

/// Makes Files block `pane`'s root take drops.
pub(super) fn attach(doc: &mut Document, root: NodeId, pane: u64) {
	doc.on(root, EventKind::DragEnter, move |doc, ev| over(doc, pane, ev, true));
	doc.on(root, EventKind::DragOver, move |doc, ev| over(doc, pane, ev, false));
	doc.on(root, EventKind::DragLeave, move |doc, ev| {
		let left = ev.target;
		crate::view::defer_tracked(doc, move |app| leave(app, pane, left));
	});
	doc.on(root, EventKind::Drop, move |doc, ev| dropped(doc, pane, ev));
}

/// A primary press on `entry` at `x`,`y`: arms a drag of the selection when
/// the entry is in it, else of the entry.
pub(super) fn arm(app: &mut Aiden, pane: u64, entry: &EntryItem, mods: Modifiers, x: f32, y: f32) {
	if mods.secondary {
		return;
	}
	let Some(view) = app.stage.registered::<ExplorerView>(pane) else {
		return;
	};
	let (paths, restore) = if view.selected.contains(&entry.path) {
		// The press selects the entry alone; a drag puts back the selection
		// it carries.
		let restore = (view.selected.len() > 1).then(|| -> Restore {
			let selected = view.selected.clone();
			Box::new(move |app| {
				if let Some(view) = app.stage.registered_mut::<ExplorerView>(pane) {
					view.selected = selected;
				}
				app.render();
			})
		});
		(view.selected_paths(), restore)
	} else {
		(vec![entry.path.clone()], None)
	};
	files::arm_paths(app, hosts::host_of(pane), paths, Vec2::new(x, y), restore);
}

/// A drag entered (`entered`) or moved over the block: answers it with the
/// operation a drop on its target would perform.
fn over(doc: &mut Document, pane: u64, ev: &mut Event, entered: bool) {
	let Some(src) = files::source(doc, ev) else {
		return;
	};
	ev.stop();
	let host = hosts::host_of(pane);
	let target = items::drop_target(doc, ev.target)
		.and_then(|t| Some((files::answer(&src, host, &t.dir, ev.allowed, ev.mods)?, t)));
	ev.set_drop_operation(target.as_ref().map(|(op, _)| *op));
	let (at, mods, y) = (ev.target, ev.mods, ev.y);
	crate::view::defer_tracked(doc, move |app| {
		hover(app, pane, at, entered, target.map(|(_, t)| t), mods, y);
	});
}

/// Lights the accepted `target` of a drag over element `at`, keeps a
/// folder's item waiting to open and scrolls near the scroller's edges.
fn hover(
	app: &mut Aiden,
	pane: u64,
	at: NodeId,
	entered: bool,
	target: Option<DropTarget>,
	mods: Modifiers,
	y: f32,
) {
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<ExplorerView>(pane) else {
		return;
	};
	let (root, d) = (view.root, &mut view.drop);
	if entered {
		d.under = Some(at);
	}
	d.mods = mods;
	light(ui, d, target.as_ref().map(|t| t.node));
	let spring_dir = target
		.as_ref()
		.filter(|t| t.folder)
		.map(|t| t.dir.as_path());
	spring(ui, root, pane, d, spring_dir);
	edge_scroll(ui, pane, d, at, y);
}

/// The drag left element `left`: when no element of the block took it
/// over, it left the block.
fn leave(app: &mut Aiden, pane: u64, left: NodeId) {
	let Aiden { ui, stage, .. } = app;
	if let Some(view) = stage.registered_mut::<ExplorerView>(pane)
		&& view.drop.under == Some(left)
	{
		clear(ui, view.root, &mut view.drop);
	}
}

/// A drop on the block: records where it lands for [`drop_into`].
fn dropped(doc: &mut Document, pane: u64, ev: &mut Event) {
	let Some(src) = files::source(doc, ev) else {
		return;
	};
	let files = ev.data.as_ref().map_or_default(|d| d.files.clone());
	if matches!(src, files::Source::Outside) && files.is_empty() {
		return;
	}
	ev.stop();
	let target = items::drop_target(doc, ev.target);
	let (performed, allowed) = (ev.drop_operation(), ev.allowed);
	crate::view::defer(doc, move |app| drop_into(app, pane, target, files, performed, allowed));
}

/// Moves or copies the dropped files into `target`'s folder as the block's
/// own undoable operation (or uploads them there, onto a remote host).
fn drop_into(
	app: &mut Aiden,
	pane: u64,
	target: Option<DropTarget>,
	files: Vec<PathBuf>,
	performed: Option<DropOp>,
	allowed: DragOps,
) {
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<ExplorerView>(pane) else {
		return;
	};
	let mods = view.drop.mods;
	clear(ui, view.root, &mut view.drop);
	let (Some(target), Some(performed)) = (target, performed) else {
		return;
	};
	let host = hosts::host_of(pane);
	let Some((op, items)) = files::landing(app, host, &target.dir, files, performed, allowed, mods)
	else {
		return;
	};
	if let Some(view) = app.stage.registered_mut::<ExplorerView>(pane) {
		view.backend.run_op(files::file_op(op, items, target.dir));
	}
	app.render();
}

/// Moves `.drop` to `node`, or clears it.
fn light(ui: &mut Document, d: &mut DropState, node: Option<NodeId>) {
	if d.lit == node {
		return;
	}
	if let Some(old) = d.lit.take()
		&& ui.contains(old)
	{
		ui.remove_class(old, "drop");
	}
	if let Some(new) = node {
		ui.add_class(new, "drop");
	}
	d.lit = node;
}

/// Keeps folder `dir` waiting [`SPRING_MS`] to open, or cancels the wait.
fn spring(ui: &mut Document, root: NodeId, pane: u64, d: &mut DropState, dir: Option<&Path>) {
	if d.spring.as_ref().map(|(p, _)| p.as_path()) == dir {
		return;
	}
	unspring(ui, root, d);
	let Some(dir) = dir else {
		return;
	};
	let open = dir.to_path_buf();
	let timer = ui.after_for(root, SPRING_MS, move |doc| {
		crate::view::defer(doc, move |app| spring_open(app, pane, open));
	});
	d.spring = Some((dir.to_path_buf(), timer));
}

/// Cancels the folder waiting to open.
fn unspring(ui: &mut Document, root: NodeId, d: &mut DropState) {
	if let Some((_, timer)) = d.spring.take() {
		ui.cancel_timer_for(root, timer);
	}
}

/// A drag rested on folder `dir`'s item: opens it.
fn spring_open(app: &mut Aiden, pane: u64, dir: PathBuf) {
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<ExplorerView>(pane) else {
		return;
	};
	view.drop.spring = None;
	light(ui, &mut view.drop, None);
	ops::navigate(app, pane, dir);
}

/// Sets the edge scroll speed of the scroller around element `at` for a
/// pointer at `y`, starting the tick.
fn edge_scroll(ui: &mut Document, pane: u64, d: &mut DropState, at: NodeId, y: f32) {
	let scroller = ui
		.inclusive_ancestors(at)
		.find(|&n| SCROLLERS.iter().any(|class| ui.has_class(n, class)));
	if scroller != d.scroller {
		d.scroll.stop(ui);
		d.scroller = scroller;
	}
	let Some(scroller) = scroller else {
		return;
	};
	let r = ui.rect(scroller).raw();
	let zoom = ui.current_zoom(scroller);
	let speed = kit::edge_speed(y, r.y, r.h, zoom, EDGE, SCROLL_MAX);
	d.scroll.update(ui, scroller, speed, move |doc| {
		crate::view::defer_tracked(doc, move |app| tick(app, pane));
	});
}

/// One edge scroll step. The items move under the pointer, so the target
/// goes dark until the next `DragOver` lights the one now there.
fn tick(app: &mut Aiden, pane: u64) {
	let Aiden { ui, stage, .. } = app;
	let Some(view) = stage.registered_mut::<ExplorerView>(pane) else {
		return;
	};
	let (root, d) = (view.root, &mut view.drop);
	let speed = d.scroll.tick();
	let Some(scroller) = d.scroller.filter(|_| speed != 0.0 && d.under.is_some()) else {
		return;
	};
	if kit::scroll(ui, scroller, speed) {
		light(ui, d, None);
		unspring(ui, root, d);
	}
	d.scroll.update(ui, scroller, speed, move |doc| {
		crate::view::defer_tracked(doc, move |app| tick(app, pane));
	});
}

/// Forgets the drag over the block: the light, the spring, the edge scroll.
fn clear(ui: &mut Document, root: NodeId, d: &mut DropState) {
	d.under = None;
	light(ui, d, None);
	unspring(ui, root, d);
	d.scroll.stop(ui);
	d.scroller = None;
}
