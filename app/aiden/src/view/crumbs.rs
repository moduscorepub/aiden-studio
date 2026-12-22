//! A file block's breadcrumbs: where they start ([`Crumbs::trail`]) and the
//! picker a crumb opens, as VS Code's breadcrumb picker.
//!
//! The crumbs (`aiden_editor::Status::crumbs`, drawn in the file
//! toolbar) name the folders holding the file: below its git checkout's
//! root (the root itself not shown, the same rule Copy Relative Path uses)
//! when it is on this machine inside one, else from `~` (this machine's
//! home) or the filesystem root. A remote file's path keeps its spelling, so
//! `~/src/x.rs` starts at `~`.
//!
//! A click on a crumb ([`aiden_editor::EditorHost::crumb`]) opens a glass
//! card under it listing the folder holding what the crumb names, that
//! entry selected: the folder's siblings for a folder crumb, the file's for
//! the name crumb. Folders expand inline, listed when first opened (a remote
//! host's listings arrive through [`poll`]); a file opens in the block (⌥:
//! beside it). Dotfiles show when the Files pane shows them (⇧⌘.), and
//! always on the crumb's own path. The crumb wears `.open` while its card
//! shows; a second click on it closes the card. A right-click opens a menu
//! instead: a folder crumb's for that folder, the name's for the file
//! ([`super::file::menu`]).
//!
//! The filter at the top keeps focus; typing narrows the rows listed so far
//! by fuzzy match on their names (hits tinted), a match keeping its folders
//! in view.
//!
//! | keys | action |
//! |---|---|
//! | ↑ ↓, ⌃P ⌃N | move (wrapping) |
//! | ⇞ ⇟ | move a page |
//! | → | expand a folder; on an open one, go to its first child (empty filter) |
//! | ← | collapse an open folder, else go to the parent (empty filter) |
//! | ↵ | open the file, or expand / collapse the folder |
//! | ⌥↵ | open the file beside the block |
//! | Esc | clear the filter, else close |
//!
//! Hover selects, a click opens a file or toggles a folder (⌥-click opens
//! beside), the wheel scrolls, input outside it and its crumb closes it
//! ([`dismissible`]). The card also closes when its block goes or shows
//! another file, and when the window loses focus.

use std::{
	collections::HashMap,
	path::{Component, Path, PathBuf},
};

use aiden_editor::Crumb;
use aiden_i18n::tr;
use aiden_icons::Entry as IconEntry;
use aiden_kit::{
	AttachedPopover, FieldHandle, ListboxRow, Popover, PopoverDismiss, SearchField, Selection,
	TreeNav, TreeNavAction, TreeNavRow, match_listbox_rows,
};
use aiden_ui::{
	Document, Event, EventKind, InlineStyle, Key, NodeId, ScrollBlock, Tag, css::Property as P, ui,
};
use aiden_studio_icons::Icon;

use super::{
	Aiden,
	reactive::{self, Change, Phase, Reaction},
	services::Capability,
};
use crate::{
	browse::{self, Entry, Listing, Source},
	session::{
		Pane,
		file::{FileRef, Open as OpenFile, Where},
		hosts::on_this_machine,
	},
};

#[cfg(native)]
pub mod world;

/// Most rows mounted at once; the rest are a filter away.
const LIMIT: usize = 500;

/// Between the crumb and the card (the sheet's px).
const GAP: f32 = 4.0;

/// The card keeps this far from the window's edges (px).
const EDGE: f32 = 8.0;

/// The card's tallest (the sheet's px).
const MAX_HEIGHT: f32 = 360.0;

/// From the card's left edge to a top-level row's twisty (the sheet's px):
/// the list's padding and the row's (`styles/crumbs.css`).
const INSET: f32 = 8.0;

/// Indent per level (the sheet's px).
const INDENT: f32 = 14.0;

/// Checkout roots remembered before the cache starts over.
const ROOTS: usize = 256;

/// One folder crumb of a file's location: what it says and the folder it
/// names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
	/// The crumb's text (`src`, `~`, `/`).
	pub label: String,
	/// The folder, absolute (a remote `~` as spelled).
	pub path:  PathBuf,
}

#[derive(Clone, Copy)]
enum CrumbsAction {
	FinishPlace { fresh: bool },
	Row { node: usize, activate: Option<bool> },
}

const CRUMBS: aiden_ui::Sheet = aiden_ui::sheet!("../../styles/crumbs.css");

impl Reaction for Crumbs {
	type Props = ();

	const PHASE: Phase = Phase::Effects;
	const SHEET: Option<(&'static str, &'static aiden_ui::Sheet)> = Some(("tn-crumbs", &CRUMBS));

	fn react(app: &mut Aiden, _: NodeId, _: &(), _: Change) {
		sync(app);
	}
}

pub(in crate::view) fn install(app: &mut Aiden) {
	let root = app.crumbs.root;
	reactive::install::<Crumbs>(&mut app.ui, root, ());
	app.subscribe(root, &[Capability::Browse], poll);
}

/// The mounted picker, the open one and the checkout roots looked up.
#[derive(Default)]
pub struct Crumbs {
	/// `.tn-crumbs`, the glass card; `[hidden]` while closed.
	root:    NodeId,
	/// The field wrapper and clear button.
	field:   Option<FieldHandle>,
	/// Registered overlay.
	popover: Option<AttachedPopover>,
	/// The open picker (`None`: closed).
	open:    Option<Open>,
	/// Each directory's checkout root (`None`: in none), as
	/// [`crate::gitinfo::root_of`] found it.
	roots:   HashMap<PathBuf, Option<PathBuf>>,
}

impl Crumbs {
	fn input(&self) -> NodeId {
		self.field.expect("mounted crumbs filter").input
	}
}

/// An open picker.
struct Open {
	/// The file block whose crumb opened it.
	block:   u64,
	/// The file it showed then.
	file:    FileRef,
	/// Which crumb.
	at:      Crumb,
	/// The crumb's button (marked `.open`).
	crumb:   NodeId,
	/// Where the folders are listed.
	source:  Source,
	/// The listed folder.
	dir:     PathBuf,
	/// What the crumb names: kept when hidden, selected when listed.
	target:  PathBuf,
	/// Whether dotfiles show.
	hidden:  bool,
	/// Every listed entry; folders hold their children's indices.
	nodes:   Vec<Node>,
	/// The listed folder's children.
	top:     Kids,
	/// Listings under way.
	pending: Vec<Pending>,
	/// Selectable entries in tree order, by their stable index in `nodes`.
	rows:    Vec<usize>,
	/// Stable selected node.
	sel:     Selection<usize>,
	/// Keyboard tree controller.
	nav:     TreeNav,
	/// Select the target's row once its listing lands.
	reveal:  bool,
	/// Opens above the crumb.
	up:      bool,
	/// The card's widest so far (window px): it never narrows while open.
	width:   f32,
}

/// A listed file or folder.
struct Node {
	/// Its name.
	name:   String,
	/// Its path.
	path:   PathBuf,
	/// A folder.
	dir:    bool,
	/// Its level below the listed folder (0: in it).
	depth:  usize,
	/// The folder holding it (`None`: the listed folder).
	parent: Option<usize>,
	/// An expanded folder.
	open:   bool,
	/// A folder's children.
	kids:   Kids,
}

/// A folder's children.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kids {
	/// Not asked for yet.
	Unlisted,
	/// Being listed.
	Loading,
	/// These nodes.
	Listed(Vec<usize>),
	/// The listing failed.
	Failed(String),
}

/// A listing under way.
struct Pending {
	/// The folder it lists (`None`: the listed folder).
	slot:    Option<usize>,
	/// The listing.
	listing: Listing,
	/// What arrived so far.
	got:     Vec<Entry>,
}

/// A shown line of the tree.
enum Line {
	/// A node's row; `hits` are its name's matched chars, `matched` whether
	/// the filter matched it (not just a folder kept for a match inside).
	Row { node: usize, hits: Vec<usize>, matched: bool, expanded: bool },
	/// A dim line at `depth`: loading, empty, an error, no matches.
	Note { depth: usize, text: String },
}

/// Where focus goes as the picker closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refocus {
	/// The block's view (Esc).
	Block,
	/// Wherever the user turned (a press, a file opening): the filter just
	/// gives it up.
	Leave,
	/// The focused pane, when the filter had it (the block went).
	Pane,
}

impl Crumbs {
	/// The folder crumbs of `file`'s location, outermost first.
	pub fn trail(&mut self, file: &FileRef) -> Vec<Step> {
		if file.is_note() || file.path.is_empty() {
			return Vec::new();
		}
		let local = on_this_machine(file.host);
		let checkout = local
			.then(|| file.path.parent())
			.flatten()
			.filter(|dir| !dir.is_empty())
			.and_then(|dir| self.root_of(dir));
		let home = local.then(crate::session::home_dir);
		steps(&file.path, checkout.as_deref(), home.as_deref())
	}

	/// The root of the checkout holding `dir`, remembered.
	fn root_of(&mut self, dir: &Path) -> Option<PathBuf> {
		if let Some(root) = self.roots.get(dir) {
			return root.clone();
		}
		if self.roots.len() >= ROOTS {
			self.roots.clear();
		}
		let root = crate::gitinfo::root_of(dir);
		self.roots.insert(dir.to_path_buf(), root.clone());
		root
	}
}

/// The folder crumbs of `file`: the folders below `checkout` when it holds
/// the file (none at its root), else from `home` (`~`) when under it, else
/// from the filesystem root (`/`, a Windows drive as one crumb) or, for a
/// relative spelling such as a remote `~/src`, its first part.
fn steps(file: &Path, checkout: Option<&Path>, home: Option<&Path>) -> Vec<Step> {
	let Some(dir) = file.parent().filter(|d| !d.is_empty()) else {
		return Vec::new();
	};
	if let Some(root) = checkout
		&& let Ok(rest) = dir.strip_prefix(root)
	{
		return below(root, rest, Vec::new());
	}
	if let Some(home) = home.filter(|h| h.parent().is_some())
		&& let Ok(rest) = dir.strip_prefix(home)
	{
		let first = Step { label: String::from("~"), path: home.to_path_buf() };
		return below(home, rest, vec![first]);
	}
	let mut out = Vec::new();
	let mut path = PathBuf::new();
	let mut parts = dir.components().peekable();
	while let Some(part) = parts.next() {
		path.push(part);
		let label = match part {
			Component::Prefix(prefix) => {
				if parts.peek() == Some(&Component::RootDir) {
					path.push(Component::RootDir);
					parts.next();
				}
				prefix.as_os_str().to_string_lossy().into_owned()
			},
			Component::RootDir => String::from("/"),
			other => other.as_os_str().to_string_lossy().into_owned(),
		};
		out.push(Step { label, path: path.clone() });
	}
	out
}

/// `out` and a step for each folder of `rest` below `base`.
fn below(base: &Path, rest: &Path, mut out: Vec<Step>) -> Vec<Step> {
	let mut path = base.to_path_buf();
	for part in rest.components() {
		path.push(part);
		out.push(Step {
			label: part.as_os_str().to_string_lossy().into_owned(),
			path:  path.clone(),
		});
	}
	out
}

/// Mounts the hidden picker into `<body>`.
pub fn mount(app: &mut Aiden) {
	let ui = &mut app.ui;
	let body = ui.body();
	let mut field_host = None;
	let root = ui!(retain ui, body =>
		<div class="tn-crumbs" role="dialog" aria-label={tr!("stage.crumbs.browse_folder")} hidden>
			<div ref={&mut field_host} class="tn-crumbs-q"></div>
			<div id="tn-crumbs-tree" class="tn-crumbs-list" role="tree" aria-label={tr!("stage.crumbs.files")}/>
		</div>
	);
	let field_host = field_host.expect("crumbs field host");
	let field = SearchField::<()>::default()
		.placeholder(tr!("stage.crumbs.filter"))
		.label(tr!("stage.crumbs.filter_files"))
		.host_escape(true)
		.render(ui, field_host);
	ui.set_attr(field.input, "aria-controls", "tn-crumbs-tree");
	let input = field.input;
	ui.on_event(root, EventKind::PointerDown, move |doc, ev| keep_focus(doc, ev, input));
	ui.on_action::<aiden_kit::FieldAction>(field_host, |doc, action| match action {
		aiden_kit::FieldAction::Input(_) => {
			super::defer(doc, filtered);
			true
		},
		_ => false,
	});
	ui.on_event(input, EventKind::KeyDown, move |doc, ev| keydown(doc, ev, input));
	ui.on_action::<CrumbsAction>(root, |doc, action| {
		let action = *action;
		super::defer(doc, move |app| match action {
			CrumbsAction::FinishPlace { fresh } => finish_place(app, fresh),
			CrumbsAction::Row { node, activate: click } => {
				let Some(at) = app
					.crumbs
					.open
					.as_ref()
					.and_then(|o| o.rows.iter().position(|&n| n == node))
				else {
					return;
				};
				select(app, at, false);
				if let Some(beside) = click {
					activate(app, beside);
				}
			},
		});
		true
	});
	app.crumbs.root = root;
	app.crumbs.field = Some(field);
}

/// Whether the picker shows.
pub const fn is_open(app: &Aiden) -> bool {
	app.crumbs.open.is_some()
}

/// Opens the picker on crumb `at` of file block `block` (`crumb`, its
/// button), replacing an open one; a second click on the open crumb
/// closes it.
pub fn open(app: &mut Aiden, block: u64, at: Crumb, crumb: NodeId) {
	let Some(file) = app
		.session
		.pane(block)
		.and_then(Pane::file)
		.map(|b| b.file.clone())
	else {
		return;
	};
	if file.is_note() {
		return;
	}
	if app
		.crumbs
		.open
		.as_ref()
		.is_some_and(|o| o.block == block && o.at == at)
	{
		close(app, Refocus::Block);
		return;
	}
	close(app, Refocus::Leave);
	let target = match at {
		Crumb::Folder(i) => match app.crumbs.trail(&file).into_iter().nth(i) {
			Some(step) => step.path,
			None => return,
		},
		Crumb::File => file.path.clone(),
	};
	let dir = target
		.parent()
		.filter(|p| !p.is_empty())
		.map_or_else(|| target.clone(), Path::to_path_buf);
	let source = app.session.source_of(block);
	let hidden = app.session.settings.file_tree.hidden;
	let listing = source.children(&dir, false, true);
	app.crumbs.open = Some(Open {
		block,
		file,
		at,
		crumb,
		source,
		dir,
		target,
		hidden,
		nodes: Vec::new(),
		top: Kids::Loading,
		pending: vec![Pending { slot: None, listing, got: Vec::new() }],
		rows: Vec::new(),
		sel: Selection::new(),
		nav: TreeNav::default().wrap(true),
		reveal: true,
		up: false,
		width: 0.0,
	});
	mark(&mut app.ui, crumb, true);
	let (root, input) = (app.crumbs.root, app.crumbs.input());
	if let Some(field) = app.crumbs.field {
		field.set_value(&mut app.ui, "");
	}
	app.ui.set_style(root, "");
	app.ui.remove_attr(root, "hidden");
	dismissible(app, crumb);
	drain(app);
	render(app, None);
	place(app, true);
	app.ui.focus(input);
}

/// Light-dismisses the open picker, toggled by `crumb` (its crumb's
/// button): input outside both closes it.
fn dismissible(app: &mut Aiden, crumb: NodeId) {
	if let Some(popover) = app.crumbs.popover.take() {
		popover.close(&mut app.ui);
	}
	let root = app.crumbs.root;
	app.crumbs.popover = Some(
		Popover::new()
			.dismiss(PopoverDismiss::Light { invoker: Some(crumb) })
			.attach_with(&mut app.ui, root, |doc| {
				super::defer(doc, |app| close(app, Refocus::Leave));
			}),
	);
	app.ui
		.set_layer_key_scope(root, aiden_ui::top_layer::KeyScope::Local);
}

/// Takes what the listings under way delivered; re-renders when any landed.
pub fn poll(app: &mut Aiden) {
	if app
		.crumbs
		.open
		.as_ref()
		.is_none_or(|o| o.pending.is_empty())
	{
		return;
	}
	if drain(app) {
		let keep = selected(app);
		render(app, keep);
		place(app, false);
	}
}

/// Closes the picker when its block is gone or shows another file, or the
/// window lost focus; finds the crumb again when the toolbar re-rendered
/// it.
pub fn sync(app: &mut Aiden) {
	let Some(o) = &app.crumbs.open else {
		return;
	};
	let (block, at, crumb) = (o.block, o.at, o.crumb);
	let same = app
		.session
		.pane(block)
		.and_then(Pane::file)
		.is_some_and(|b| b.file == o.file);
	if !same {
		close(app, Refocus::Pane);
		return;
	}
	if !app.session.window_focused {
		close(app, Refocus::Leave);
		return;
	}
	if !app.ui.contains(crumb)
		&& let Some(now) = app
			.stage
			.registered::<aiden_editor::FileHandle>(block)
			.and_then(|handle| handle.view(&app.ui))
			.and_then(|view| view.crumb(at))
	{
		mark(&mut app.ui, now, true);
		if let Some(o) = &mut app.crumbs.open {
			o.crumb = now;
		}
		dismissible(app, now);
	}
}

/// The picker's state for `state.crumbs`: whether it is open, the listed
/// folder, the filter, the selected row's path and the rows (indented two
/// spaces a level, folders ending in `/`, open ones in `/ ▾`).
pub fn state(app: &Aiden) -> serde_json::Value {
	let Some(o) = &app.crumbs.open else {
		return serde_json::json!({ "open": false });
	};
	let rows: Vec<String> = o
		.rows
		.iter()
		.map(|&n| {
			let node = &o.nodes[n];
			let pad = "  ".repeat(node.depth);
			match (node.dir, node.open) {
				(true, true) => format!("{pad}{}/ ▾", node.name),
				(true, false) => format!("{pad}{}/", node.name),
				(false, _) => format!("{pad}{}", node.name),
			}
		})
		.collect();
	let sel = o
		.sel
		.cursor()
		.map(|&n| o.nodes[n].path.to_string_lossy().into_owned());
	serde_json::json!({
		"open": true,
		"block": o.block,
		"crumb": match o.at {
			Crumb::Folder(i) => serde_json::json!(i),
			Crumb::File => serde_json::json!("file"),
		},
		"dir": o.dir.to_string_lossy(),
		"filter": app.ui.input_value(app.crumbs.input()),
		"selected": sel,
		"rows": rows,
		"loading": !o.pending.is_empty(),
	})
}

/// Marks crumb `node` open or not (when it is still there).
fn mark(ui: &mut Document, node: NodeId, open: bool) {
	if !ui.contains(node) {
		return;
	}
	ui.toggle_class(node, "open", open);
	ui.set_attr(node, "aria-expanded", if open { "true" } else { "false" });
}

/// Hides the picker and drops its listings; focus goes per `refocus`.
fn close(app: &mut Aiden, refocus: Refocus) {
	let Some(o) = app.crumbs.open.take() else {
		return;
	};
	let (root, input) = (app.crumbs.root, app.crumbs.input());
	if let Some(popover) = app.crumbs.popover.take() {
		popover.close(&mut app.ui);
	}
	mark(&mut app.ui, o.crumb, false);
	if let Some(now) = app
		.stage
		.registered::<aiden_editor::FileHandle>(o.block)
		.and_then(|handle| handle.view(&app.ui))
		.and_then(|view| view.crumb(o.at))
		&& now != o.crumb
	{
		mark(&mut app.ui, now, false);
	}
	app.ui.set_attr(root, "hidden", true);
	patch_tree(&mut app.ui, &[], &[]);
	let had = app.ui.focused() == Some(input);
	match refocus {
		Refocus::Block => {
			let Aiden { ui, stage, .. } = app;
			if let Some(handle) = stage.registered::<aiden_editor::FileHandle>(o.block) {
				handle.with_view(ui, |ui, view| view.focus(ui));
			}
		},
		Refocus::Leave if had => app.ui.blur(),
		Refocus::Pane if had => {
			app.ui.blur();
			super::stage::focus_grid(app);
		},
		Refocus::Leave | Refocus::Pane => {},
	}
}

/// Takes what the listings delivered, landing those that finished;
/// whether any did.
fn drain(app: &mut Aiden) -> bool {
	let Some(o) = &mut app.crumbs.open else {
		return false;
	};
	let mut landed = false;
	let mut i = 0;
	while i < o.pending.len() {
		let p = &mut o.pending[i];
		let (entries, done) = p.listing.drain();
		p.got.extend(entries);
		let error = p.listing.error();
		if !done && error.is_none() {
			i += 1;
			continue;
		}
		let p = o.pending.swap_remove(i);
		land(o, p.slot, p.got, error);
		landed = true;
	}
	landed
}

/// Folder `slot`'s listing (`None`: the listed folder's) arrived:
/// `entries`, or `error`.
fn land(o: &mut Open, slot: Option<usize>, mut entries: Vec<Entry>, error: Option<String>) {
	let kids = if let Some(error) = error {
		Kids::Failed(error)
	} else {
		browse::sort_entries(&mut entries);
		let (base, depth) = match slot {
			Some(n) => (o.nodes[n].path.clone(), o.nodes[n].depth + 1),
			None => (o.dir.clone(), 0),
		};
		let mut ids = Vec::with_capacity(entries.len());
		for e in entries {
			let path = base.join(&e.rel);
			let name = e.name().to_owned();
			if !o.hidden && name.starts_with('.') && !o.target.starts_with(&path) {
				continue;
			}
			ids.push(o.nodes.len());
			o.nodes.push(Node {
				name,
				path,
				dir: e.dir,
				depth,
				parent: slot,
				open: false,
				kids: Kids::Unlisted,
			});
		}
		Kids::Listed(ids)
	};
	match slot {
		Some(n) => o.nodes[n].kids = kids,
		None => o.top = kids,
	}
}

/// The selected row's node.
fn selected(app: &Aiden) -> Option<usize> {
	app.crumbs.open.as_ref()?.sel.cursor().copied()
}

/// The filter changed: the rows narrow, the selection goes to the first
/// match.
fn filtered(app: &mut Aiden) {
	render(app, None);
}

/// The shown lines for `filter`: the tree as expanded, or with a filter
/// the loaded rows matching it and the folders holding them.
fn lines(o: &Open, filter: &str) -> Vec<Line> {
	let mut out = Vec::new();
	if filter.is_empty() {
		walk(o, &o.top, 0, &mut out);
		return out;
	}
	let candidates: Vec<_> = o
		.nodes
		.iter()
		.map(|node| ListboxRow { label: node.name.clone(), ..ListboxRow::default() })
		.collect();
	let mut hits = vec![None; o.nodes.len()];
	for (index, matched) in match_listbox_rows(filter, &candidates) {
		hits[index] = Some(matched.hits);
	}
	// A folder shows when anything inside it matched (children come after
	// their parents, so one pass from the end settles every level).
	let mut keep: Vec<bool> = hits.iter().map(Option::is_some).collect();
	for n in (0..o.nodes.len()).rev() {
		if keep[n]
			&& let Some(p) = o.nodes[n].parent
		{
			keep[p] = true;
		}
	}
	matching(o, &o.top, &keep, &mut hits, &mut out);
	if out.is_empty() {
		out.push(Line::Note { depth: 0, text: tr!("stage.crumbs.no_matches").into_owned() });
	}
	out
}

/// The unfiltered lines of `kids` at `depth`, open folders' children after
/// them.
fn walk(o: &Open, kids: &Kids, depth: usize, out: &mut Vec<Line>) {
	let ids = match kids {
		Kids::Unlisted | Kids::Loading => {
			out.push(Line::Note { depth, text: tr!("stage.crumbs.loading").into_owned() });
			return;
		},
		Kids::Failed(error) => {
			out.push(Line::Note { depth, text: error.clone() });
			return;
		},
		Kids::Listed(ids) if ids.is_empty() => {
			out.push(Line::Note { depth, text: tr!("stage.crumbs.empty").into_owned() });
			return;
		},
		Kids::Listed(ids) => ids,
	};
	for &n in ids {
		let node = &o.nodes[n];
		let expanded = node.dir && node.open;
		out.push(Line::Row { node: n, hits: Vec::new(), matched: true, expanded });
		if expanded {
			walk(o, &node.kids, depth + 1, out);
		}
	}
}

/// The filtered lines of `kids`: those kept, a kept folder's listed
/// children after it.
fn matching(
	o: &Open,
	kids: &Kids,
	keep: &[bool],
	hits: &mut [Option<Vec<usize>>],
	out: &mut Vec<Line>,
) {
	let Kids::Listed(ids) = kids else {
		return;
	};
	for &n in ids.iter().filter(|&&n| keep[n]) {
		let node = &o.nodes[n];
		let inside = matches!(&node.kids, Kids::Listed(k) if k.iter().any(|&k| keep[k]));
		let found = hits[n].take();
		out.push(Line::Row {
			node:     n,
			matched:  found.is_some(),
			hits:     found.unwrap_or_default(),
			expanded: node.dir && (node.open || inside),
		});
		if inside {
			matching(o, &node.kids, keep, hits, out);
		}
	}
}

/// Rebuilds the rows. The selection stays on node `keep` when it shows,
/// else goes to the target's row (once, as it is first listed), the first
/// match of a filter, or the first row.
fn render(app: &mut Aiden, keep: Option<usize>) {
	let _span = tracing::trace_span!("crumbs_render").entered();
	let input = app.crumbs.input();
	let filter = app.ui.input_value(input);
	let Some(o) = &mut app.crumbs.open else {
		return;
	};
	let mut shown = lines(o, filter);
	let filtering = !filter.is_empty();
	if shown.len() > LIMIT {
		let more = tr!("stage.crumbs.more_type_to_narrow", count = shown.len() - LIMIT);
		shown.truncate(LIMIT);
		shown.push(Line::Note { depth: 0, text: more });
	}
	let mut first_match = None;
	let rows = &mut o.rows;
	rows.clear();
	for line in &shown {
		if let Line::Row { node, matched, .. } = line {
			if *matched && first_match.is_none() {
				first_match = Some(rows.len());
			}
			rows.push(*node);
		}
	}
	app.ui.remove_attr(input, "aria-activedescendant");
	patch_tree(&mut app.ui, &o.nodes, &shown);
	let target = o
		.reveal
		.then(|| rows.iter().position(|&n| o.nodes[n].path == o.target))
		.flatten();
	if target.is_some() || !o.pending.iter().any(|p| p.slot.is_none()) {
		o.reveal = false;
	}
	let sel = keep
		.and_then(|k| rows.iter().position(|&n| n == k))
		.or(target)
		.or(if filtering { first_match } else { None })
		.or_else(|| (!rows.is_empty()).then_some(0));
	if let Some(sel) = sel {
		select(app, sel, true);
	} else {
		o.sel.clear();
	}
}

/// The inline indent of a line at `depth`.
fn indent(depth: usize) -> InlineStyle {
	#[expect(clippy::cast_precision_loss, reason = "tree depths are small")]
	let pad = INSET + depth as f32 * INDENT;
	InlineStyle::new().with(P::PaddingLeft, pad)
}

/// Directory entries keep their row when a filter hides their siblings.
/// A non-interactive note occupies a separate slot at its line number.
fn patch_tree(ui: &mut Document, nodes: &[Node], shown: &[Line]) {
	let list = ui
		.get_element_by_id("tn-crumbs-tree")
		.expect("mounted crumbs tree");
	let lines = shown.iter().enumerate().map(|(i, line)| {
		let key = match line {
			Line::Row { node, .. } => (false, *node),
			Line::Note { .. } => (true, i),
		};
		(list, key, line)
	});
	ui.reconcile_children(
		list,
		lines,
		|doc, parent, _, line| {
			let root = doc.create(Tag::Div);
			doc.append(parent, root);
			patch_line(doc, root, nodes, line);
			root
		},
		|doc, root, _, line| patch_line(doc, root, nodes, line),
	);
}

fn patch_line(ui: &mut Document, root: NodeId, nodes: &[Node], line: &Line) {
	match line {
		Line::Note { depth, text } => {
			ui!(patch ui, root => <div class="tn-crumbs-note" role="status">{text.as_str()}</div>);
			ui.set_style(root, indent(*depth));
		},
		Line::Row { node, hits, expanded, .. } => {
			let id = *node;
			let node = &nodes[id];
			let entry = if node.dir {
				IconEntry::Folder { open: *expanded }
			} else {
				IconEntry::File { exec: false }
			};
			let glyph = Icon::from(aiden_icons::Icon::for_entry(&node.name, entry));
			let mut name = None;
			ui!(patch ui, root =>
				<div id={row_id(id)} class="tn-crumbs-row" class:dir={node.dir} class:open={*expanded}
					role="treeitem" aria-selected="false" aria-level={(node.depth + 1).to_string()}
					title={node.path.to_string_lossy()}
					on:pointermove={CrumbsAction::Row { node: id, activate: None }}
					on:click={move |doc, ev| {
						doc.emit(ev.current, CrumbsAction::Row { node: id, activate: Some(ev.mods.alt) });
					}}>
					<span class="tw">
						if node.dir {
							<i:chev-r/>
						}
					</span>
					<span class="ic"><i:{glyph}/></span>
					<span ref={&mut name} class="nm"/>
				</div>
			);
			ui.set_style(root, indent(node.depth));
			if node.dir {
				ui.set_attr(root, "aria-expanded", if *expanded { "true" } else { "false" });
			}
			super::picker::patch_hits(ui, name.expect("crumb name"), &node.name, hits, 0);
		},
	}
}

fn row_id(node: usize) -> String {
	format!("tn-crumbs-row-{node}")
}

/// Selects row `i` (`reveal`: scrolls it into view).
fn select(app: &mut Aiden, i: usize, reveal: bool) {
	let input = app.crumbs.input();
	let Some(o) = &mut app.crumbs.open else {
		return;
	};
	let Some(&node) = o.rows.get(i) else { return };
	if o.sel.cursor() == Some(&node) && !reveal {
		return;
	}
	if let Some(&old) = o.sel.cursor()
		&& let Some(was) = app.ui.get_element_by_id(&row_id(old))
	{
		app.ui.toggle_class(was, "on", false);
		app.ui.set_attr(was, "aria-selected", "false");
	}
	o.sel.select_only(node);
	let id = row_id(node);
	let now = app.ui.get_element_by_id(&id).expect("visible crumb");
	app.ui.set_attr(input, "aria-activedescendant", id);
	app.ui.toggle_class(now, "on", true);
	app.ui.set_attr(now, "aria-selected", "true");
	if reveal {
		app.ui.scroll_into_view(now, ScrollBlock::Nearest);
	}
}

/// Places the card under the crumb, its left edge at the crumb's (over it
/// when there is more room above), within the window. A crumb the toolbar
/// left out (or gone) anchors at the file's name crumb. It follows the font
/// size (`super::zoom`): its sheet's px are window px over the zoom.
/// `fresh`: decide again whether it opens above.
fn place(app: &mut Aiden, fresh: bool) {
	let Some(o) = &app.crumbs.open else {
		return;
	};
	let was_w = o.width;
	let root = app.crumbs.root;
	let z = app.ui.zoom_of(root);
	// Its natural size: the room's cap off while measuring (its layout
	// box: the rect is mid open animation, scaled down).
	app.ui
		.set_style(root, InlineStyle::new().with(P::MinWidth, z.local(was_w)));
	app.ui.after_layout(root, move |doc| {
		doc.emit(root, CrumbsAction::FinishPlace { fresh });
	});
}

fn finish_place(app: &mut Aiden, fresh: bool) {
	let Some(o) = &app.crumbs.open else {
		return;
	};
	let (block, crumb, was_up) = (o.block, o.crumb, o.up);
	let Aiden { ui, stage, crumbs, .. } = app;
	let root = crumbs.root;
	let z = ui.zoom_of(root);
	let gap = z.window(GAP);
	let fallback = stage
		.registered::<aiden_editor::FileHandle>(block)
		.and_then(|handle| handle.view(ui))
		.and_then(|view| view.crumb(Crumb::File));
	let mut rect = |n: NodeId| {
		ui.contains(n)
			.then(|| ui.rect(n).raw())
			.filter(|r| r.w > 0.0)
	};
	let anchor = rect(crumb).or_else(|| fallback.and_then(&mut rect));
	let aiden_ui::gfx::Size { w, h } = ui.box_size(root);
	let aiden_ui::gfx::Size { w: vw, h: vh } = ui.viewport;
	let (style, up) = if let Some(r) = anchor {
		let left = r.x.min(vw - w - EDGE).max(EDGE);
		let top = r.y + r.h + gap;
		let (below, above) = (vh - EDGE - top, r.y - gap - EDGE);
		let up = if fresh {
			h > below && above > below
		} else {
			was_up
		};
		let style = InlineStyle::new()
			.with(P::Left, z.local(left))
			.with(P::MinWidth, z.local(w));
		if up {
			let style = style
				.with(P::Bottom, z.local(vh - r.y + gap))
				.with(P::MaxHeight, z.local(above).min(MAX_HEIGHT));
			(style, true)
		} else {
			let style = style
				.with(P::Top, z.local(top))
				.with(P::MaxHeight, z.local(below).min(MAX_HEIGHT));
			(style, false)
		}
	} else {
		let style = InlineStyle::new()
			.with(P::Left, z.local(((vw - w) / 2.0).max(EDGE)))
			.with(P::Top, z.local(vh * 0.2))
			.with(P::MinWidth, z.local(w));
		(style, false)
	};
	ui.toggle_class(root, "up", up);
	ui.set_style(root, style);
	if let Some(o) = &mut crumbs.open {
		o.up = up;
		o.width = w;
	}
	if let Some(&node) = crumbs.open.as_ref().and_then(|o| o.sel.cursor())
		&& let Some(row) = ui.get_element_by_id(&row_id(node))
	{
		ui.scroll_into_view(row, ScrollBlock::Nearest);
	}
}

/// Routes tree keys while leaving text editing to the filter.
fn keydown(doc: &mut Document, ev: &mut Event, input: NodeId) {
	let Some(key) = ev.key else { return };
	if key == Key::Escape {
		if !doc.input_value(input).is_empty() {
			ev.prevent();
			ev.stop();
			super::defer(doc, |app| {
				let node = selected(app);
				if let Some(field) = app.crumbs.field {
					field.set_value(&mut app.ui, "");
				}
				render(app, node);
			});
		} else {
			ev.prevent();
			ev.stop();
			super::defer(doc, |app| close(app, Refocus::Block));
		}
		return;
	}
	let held = ev.mods.physical(super::keymap::keyboard().keymap());
	let plain = !(held.ctrl || held.meta || held.alt || held.shift);
	let ctrl = held.ctrl && !(held.meta || held.alt || held.shift);
	let alt = held.alt && !(held.ctrl || held.meta || held.shift);
	if key == Key::Enter && (plain || alt) {
		ev.prevent();
		ev.stop();
		super::defer(doc, move |app| activate(app, alt));
		return;
	}
	let key = match key {
		Key::Char('p') if ctrl => Key::Up,
		Key::Char('n') if ctrl => Key::Down,
		Key::Left | Key::Right if plain && doc.input_value(input).is_empty() => key,
		Key::Up | Key::Down | Key::PageUp | Key::PageDown if plain => key,
		_ => return,
	};
	ev.prevent();
	ev.stop();
	super::defer(doc, move |app| nav_step(app, key));
}

/// Applies one tree navigation step in the open picker.
fn nav_step(app: &mut Aiden, key: Key) {
	let Some(o) = &mut app.crumbs.open else {
		return;
	};
	let keys = &o.rows;
	let rows: Vec<_> = keys
		.iter()
		.map(|&n| {
			let node = &o.nodes[n];
			TreeNavRow {
				depth:        node.depth,
				has_children: node.dir,
				open:         node.open,
				label:        &node.name,
			}
		})
		.collect();
	let cursor = o
		.sel
		.cursor()
		.and_then(|n| keys.iter().position(|key| key == n));
	let action = o
		.nav
		.key(key, &rows, cursor, aiden_kit::LISTBOX_PAGE, 0.0);
	match action {
		TreeNavAction::Move(at) => select(app, at, true),
		TreeNavAction::Fold(open) => {
			if let Some(node) = selected(app) {
				expand(app, node, open);
			}
		},
		_ => {},
	}
}

/// Opens the selected file or toggles its folder.
fn activate(app: &mut Aiden, beside: bool) {
	let Some(o) = &app.crumbs.open else { return };
	let Some(k) = o.sel.cursor().copied() else {
		return;
	};
	if o.nodes[k].dir {
		let open = o.nodes[k].open;
		expand(app, k, !open);
	} else {
		let file = FileRef { host: o.file.host, path: o.nodes[k].path.clone() };
		let block = o.block;
		open_file(app, block, file, beside);
	}
}

/// Expands (`open`) or collapses folder `k`, listing it the first time.
fn expand(app: &mut Aiden, k: usize, open: bool) {
	let Some(o) = &mut app.crumbs.open else {
		return;
	};
	let node = &mut o.nodes[k];
	if node.open == open {
		return;
	}
	node.open = open;
	if open && node.kids == Kids::Unlisted {
		node.kids = Kids::Loading;
		let listing = o.source.children(&node.path, false, true);
		o.pending
			.push(Pending { slot: Some(k), listing, got: Vec::new() });
		drain(app);
	}
	render(app, Some(k));
	place(app, false);
}

/// Opens `file` in block `block` (beside it with `beside`), closing the
/// picker.
fn open_file(app: &mut Aiden, block: u64, file: FileRef, beside: bool) {
	close(app, Refocus::Leave);
	let how = if beside {
		Where::Beside
	} else {
		Where::Replace(block)
	};
	let open = OpenFile { file, line: None, col: None, how };
	super::file::open_from(app, open, crate::plugins::Origin::Files);
	app.render();
}

/// A mouse or tablet pen press inside the picker keeps focus in the filter
/// (rows still click); a finger's (or a pen's that touches as one) is left
/// alone, so it pans the list.
fn keep_focus(doc: &mut Document, ev: &mut Event, input: NodeId) {
	if ev.target != input && !doc.direct(ev.pointer) {
		ev.prevent();
	}
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};

	use super::{Step, steps};

	fn labels(steps: &[Step]) -> Vec<&str> {
		steps.iter().map(|s| s.label.as_str()).collect()
	}

	fn paths(steps: &[Step]) -> Vec<PathBuf> {
		steps.iter().map(|s| s.path.clone()).collect()
	}

	#[cfg(unix)]
	#[test]
	fn in_a_checkout_the_crumbs_start_below_its_root() {
		let s = steps(
			Path::new("/home/ada/aiden/crates/editor/src/file.rs"),
			Some(Path::new("/home/ada/aiden")),
			Some(Path::new("/home/ada")),
		);
		assert_eq!(labels(&s), ["crates", "editor", "src"]);
		assert_eq!(paths(&s), [
			PathBuf::from("/home/ada/aiden/crates"),
			PathBuf::from("/home/ada/aiden/crates/editor"),
			PathBuf::from("/home/ada/aiden/crates/editor/src"),
		]);
	}

	#[cfg(unix)]
	#[test]
	fn a_file_at_the_checkout_root_has_no_folder_crumbs() {
		let s = steps(
			Path::new("/home/ada/aiden/Cargo.toml"),
			Some(Path::new("/home/ada/aiden")),
			Some(Path::new("/home/ada")),
		);
		assert!(s.is_empty());
	}

	#[cfg(unix)]
	#[test]
	fn under_home_outside_a_checkout_the_crumbs_start_at_tilde() {
		let s = steps(Path::new("/home/ada/notes/today.md"), None, Some(Path::new("/home/ada")));
		assert_eq!(labels(&s), ["~", "notes"]);
		assert_eq!(paths(&s), [PathBuf::from("/home/ada"), PathBuf::from("/home/ada/notes")]);
		let s = steps(Path::new("/home/ada/.zshrc"), None, Some(Path::new("/home/ada")));
		assert_eq!(labels(&s), ["~"]);
	}

	#[cfg(unix)]
	#[test]
	fn outside_home_the_crumbs_start_at_the_root() {
		let s = steps(Path::new("/etc/nginx/nginx.conf"), None, Some(Path::new("/home/ada")));
		assert_eq!(labels(&s), ["/", "etc", "nginx"]);
		assert_eq!(paths(&s), [
			PathBuf::from("/"),
			PathBuf::from("/etc"),
			PathBuf::from("/etc/nginx")
		]);
		// No home (the filesystem root stands in): never `~`.
		let s = steps(Path::new("/etc/hosts"), None, Some(Path::new("/")));
		assert_eq!(labels(&s), ["/", "etc"]);
		let s = steps(Path::new("/hosts"), None, None);
		assert_eq!(labels(&s), ["/"]);
	}

	#[test]
	fn a_remote_tilde_path_keeps_its_spelling() {
		let s = steps(Path::new("~/src/x.rs"), None, None);
		assert_eq!(labels(&s), ["~", "src"]);
		assert_eq!(paths(&s), [PathBuf::from("~"), Path::new("~").join("src")]);
		assert!(steps(Path::new("x.rs"), None, None).is_empty());
	}

	#[cfg(windows)]
	#[test]
	fn a_windows_drive_is_one_crumb() {
		let s = steps(Path::new(r"C:\work\src\x.rs"), None, None);
		assert_eq!(labels(&s), ["C:", "work", "src"]);
		assert_eq!(s[0].path, PathBuf::from(r"C:\"));
	}
}
