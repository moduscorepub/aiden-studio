//! Native shell completion (protocol: [`aiden_term::completion`]).
//!
//! The focused pane's shell sends its Tab candidates (`cmp;q`); the session
//! acks them and queues them ([`Completing`]), and this popover shows them
//! under the terminal cursor (over it when there is no room below), the
//! words' first column lined up with the word being completed. Rows carry
//! an icon by kind (a file's by its name), the word in mono with its fuzzy
//! hits tinted and the parent of a path dim, and the description muted on
//! the right; several groups get headings. Words leave out the directory
//! they all share with the word being completed ([`shared`]; the head
//! shows it), so `/work/src/` lists `main.rs`, not `/work/src/main.rs`,
//! and the filter matches what the rows show. Unfiltered, the rows are listed
//! as the shell would list them: its groups in turn, a sorted group's words
//! in order. Keys stay here while it is open:
//! the filter field under its head takes focus.
//!
//! | keys | action |
//! |---|---|
//! | ↑ ↓, ⌃P ⌃N | move |
//! | ⇧⇥ | move up |
//! | ⇞ ⇟ | move a page (stopping at the ends) |
//! | ⇥, ↵, → | accept (`cmp;pick`) |
//! | Esc, ⌃G | dismiss (`cmp;none`) |
//! | letters, ⌫ | edit the filter; ⌫ on an empty one dismisses, then erases on the line |
//! | Space | dismisses, then types a space on the line (the word is done) |
//! | ⌃W | clear the filter |
//!
//! ⇥ accepts, as an editor's completion list does, rather than cycling
//! the line through candidates as a shell's own menu does: the list never
//! stays open over a line that already holds its pick.
//!
//! Hover selects, a click accepts, the wheel scrolls, input outside
//! dismisses. Every reply carries `q`, the word as the user left it (the
//! request's prefix and what they typed), so dismissing never loses typing.
//! The popover closes without a reply when the shell moves on (a command
//! starts or finishes, or its widget stops waiting, `cmp;end`), the pane's
//! program ends or the pane closes, or a new request replaces it; it
//! dismisses (replying, so the shell unblocks) when focus leaves the pane or
//! the window.
//!
//! A shell sends at most 2000 candidates (`more` when it had others). The
//! filter then asks its widget, when it can (`finds`), for all those it
//! matches (`cmp;find`), one ask at a time, and the rows switch to its
//! answer (`cmp;found`) when it comes; a narrower filter asks again only
//! when that answer was cut short too.
//!
//! No preview panel: Quick Look peeks at file blocks in their own overlay,
//! which a popover cannot host.
//!
//! On the phone ([`super::phone::on`]) the popover is a sheet docked on the
//! key row instead ([`dock`]), full width, under the command line: a
//! grabber, `Complete fe · 8` and Done over 44pt rows, the groups headed as
//! the shell names them, the typed prefix in accent. It rises out of the
//! row, its groups' rows following 20ms apart, and sinks back into it when
//! it closes. At most four and a half rows show; the pane lifts when the
//! sheet would cover the cursor's row. ⇥ moves the selection there, as ↑ ↓
//! do (a selection tick each), ↵ or a tap inserts (a light impact), Done
//! or Esc closes; a press on the key row is input inside it.

use std::cmp::Ordering;

use aiden_effects::glyph::DocumentGlyphEffects as _;
use aiden_files::sort::natural_cmp;
use aiden_i18n::tr;
use aiden_icons::Entry;
use aiden_kit::{
	Completion, CompletionHover, CompletionPointer, KeyOutcome, ListboxAction, ListboxReveal,
	ListboxRow,
};
use aiden_term::completion::{self, Found, Item, ItemKind, Request};
use aiden_textbuf::fuzzy::fuzzy;
use aiden_ui::{
	Document, Event, EventKind, Held, InlineStyle, Key, NodeId,
	css::{Length, Property as P},
	placement::Side,
	top_layer::{Anchor, AnchorPlacement, AnchorSizing},
	ui,
};
use aiden_studio_icons::Icon;

use super::{
	Aiden, phone,
	reactive::{self, Change, Phase, Reaction},
	touch::{self, Haptic},
};
use crate::session::Completing;

/// Most rows listed at once; the rest are a filter away.
const LIMIT: usize = 2000;

/// From the popover's left edge to its words' first column (the sheet's
/// px, times the zoom in window px): the list's padding, the row's, the
/// icon and the gap after it (`styles/complete.css`).
const WORD_INSET: f32 = 36.0;

/// Between the cursor's cell and the popover (the sheet's px).
const GAP: f32 = 4.0;

/// The popover keeps this far from the window's edges (px).
const EDGE: f32 = 8.0;

/// The phone sheet's grabber and head over its rows (px,
/// `styles/complete.css`).
const SHEET_HEAD: f32 = 62.0;

/// How many rows the phone sheet shows at most; the rest scroll.
const SHEET_ROWS: f32 = 4.5;

/// Between the cursor's row and the phone sheet (px).
const SHEET_GAP: f32 = 6.0;

/// How long the phone sheet takes to sink into the key row (ms,
/// `styles/complete.css`).
const SINK_MS: f64 = 250.0;

/// The mounted popover and the request it shows.
#[derive(Default)]
pub struct Complete {
	/// `#cmp`, the glass card; `[hidden]` while closed.
	root:   NodeId,
	/// The filter field; it keeps focus across changes of the shell's list.
	input:  NodeId,
	/// The mounted completion list.
	list:   Option<Completion>,
	/// The open request (`None`: closed).
	open:   Option<Open>,
	/// The pane whose body the phone sheet lifts clear of the cursor's row
	/// (`.tn-pane.cmp-lift`).
	lifted: Option<u64>,
}

const COMPLETE: aiden_ui::Sheet = aiden_ui::sheet!("../../styles/complete.css", effects);

impl Reaction for Complete {
	type Props = ();

	const PHASE: Phase = Phase::Effects;
	const SHEET: Option<(&'static str, &'static aiden_ui::Sheet)> =
		Some(("tn-complete", &COMPLETE));

	fn react(app: &mut Aiden, _: NodeId, _: &(), _: Change) {
		sync(app);
	}
}

pub(in crate::view) fn install(app: &mut Aiden) {
	reactive::install::<Complete>(&mut app.ui, app.complete.root, ());
	let list = app.complete.list.expect("mounted completion list");
	app.ui
		.attach_component_sheets(list.root(), aiden_kit::COMPLETION_HOST, &[COMPLETE]);
	// The rows are the nested listbox's: its scope needs the sheet too.
	app.ui
		.attach_component_sheets(list.list().root, "listbox", &[COMPLETE]);
}

/// An open popover.
struct Open {
	/// The pane whose shell asked.
	pane:      u64,
	/// What it asked with, the candidates the shell found for `found_for`
	/// in place of its own.
	request:   Request,
	/// How many candidates the request carried (the count after `of`).
	total:     usize,
	/// The filter the candidates in `request` are for (empty: the shell's
	/// first list).
	found_for: String,
	/// Whether a [`completion::find`] waits for its answer.
	finding:   bool,
	/// The rows shown, in order.
	hits:      Vec<Hit>,
}

/// A candidate the filter matches.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
	/// Its index in the request's items.
	item: usize,
	/// Matched char indices into its word past the shared directory
	/// ([`shared`]).
	word: Vec<usize>,
	/// Matched char indices into its description (when only it matched).
	desc: Vec<usize>,
}

/// What a key does while the popover is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
	/// Re-rank the list for the filter.
	Filter,
	/// Move the selection this many rows (wrapping).
	Move(isize),
	/// Pick the selected candidate.
	Accept,
	/// Close, keeping what was typed.
	Dismiss,
	/// Dismiss, then erase a character on the shell's line (⌫ on an empty
	/// filter).
	Erase,
	/// Dismiss, then type a space on the shell's line: the word is done
	/// (a filter never holds spaces; a shell word escapes its own).
	Space,
	/// Empty the filter.
	Clear,
}

#[derive(Clone, Copy)]
struct HidePopup;

/// Mounts the hidden popover into `<body>`.
pub fn mount(app: &mut Aiden) {
	let ui = &mut app.ui;
	let body = ui.body();
	let root = ui!(retain ui, body =>
		<div id="cmp" class="tn-cmp" role="dialog" aria-label={tr!("stage.complete.completions")} hidden>
			<div class="tn-cmp-grab" aria-hidden="true"/>
		</div>
	);
	let input = header(ui, root, "", 0, "", false);
	let list = Completion::mount_in(
		ui,
		root,
		"tn-cmp-completion",
		&tr!("stage.complete.completions"),
		&[],
		LIMIT,
		CompletionPointer::Host,
		CompletionHover::Select,
	);
	list.list().set_anchor(ui, None);
	ui.on(root, EventKind::PointerDown, move |doc, ev| keep_focus(doc, ev, input));
	ui.on(input, EventKind::KeyDown, move |doc, ev| keydown(doc, ev, list, input));
	ui.on_action::<Act>(root, |doc, &action| {
		super::defer(doc, move |app| run(app, action));
		true
	});
	ui.on_action::<ListboxAction>(list.root(), |doc, action| {
		if let ListboxAction::Activate(i, _) = *action {
			super::defer(doc, move |app| accept(app, i));
		}
		true
	});
	ui.on_action::<HidePopup>(root, |doc, _| {
		super::defer(doc, |app| {
			if app.complete.open.is_none() {
				hide(app);
			}
		});
		true
	});
	app.complete = Complete { root, input, list: Some(list), ..Complete::default() };
}

/// Keep the editable field and the numeric-effect slots across refinements.
fn header(
	ui: &mut Document,
	root: NodeId,
	prefix: &str,
	count: usize,
	rest: &str,
	fresh: bool,
) -> NodeId {
	let (mut input, mut found, mut of) = (None, None, None);
	ui!(retain ui, root =>
		<div class="tn-cmp-q">
			<i:search/>
			<span class="tn-cmp-title">{tr!("stage.complete.complete")}</span>
			<span class="tn-cmp-pre">{prefix}</span>
			<input ref={&mut input} autocomplete="off" spellcheck="false"
				aria-label={tr!("stage.complete.filter_completions")} on:input={Act::Filter}/>
			<span class="tn-cmp-n">
				<span class="tn-cmp-dot" aria-hidden="true">"·"</span>
				<span ref={&mut found}>{count}</span><span ref={&mut of}>{rest}</span>
			</span>
			<button class="tn-cmp-done tp-press tp-btn" on:click={Act::Dismiss}>{tr!("stage.complete.done")}</button>
		</div>
	);
	if fresh {
		ui.clear_glyph_effects(found.expect("match count"));
		ui.clear_glyph_effects(of.expect("total count"));
	}
	input.expect("completion filter")
}

/// Whether the popover shows.
pub const fn is_open(app: &Aiden) -> bool {
	app.complete.open.is_some()
}

/// Whether the popover shows and its rows are the shell's for the filter:
/// no [`completion::find`] waits for its answer (the `completing` scenario
/// op).
pub const fn is_settled(app: &Aiden) -> bool {
	matches!(&app.complete.open, Some(o) if !o.finding)
}

/// Applies the session's completion traffic, then closes a popover whose
/// pane is gone or ended and dismisses one whose pane lost focus.
pub fn sync(app: &mut Aiden) {
	let _span = tracing::trace_span!("completion_sync").entered();
	for event in app.session.out.take_completions() {
		match event {
			Completing::Asked { pane, request } => open(app, pane, request),
			Completing::Moved(pane) => {
				if app.complete.open.as_ref().is_some_and(|o| o.pane == pane) {
					close(app);
				}
			},
			Completing::Found { pane, found } => fill(app, pane, found),
			Completing::Ended { pane, id } => {
				if app
					.complete
					.open
					.as_ref()
					.is_some_and(|o| o.pane == pane && o.request.id == id)
				{
					close(app);
				}
			},
		}
	}
	let Some(pane) = app.complete.open.as_ref().map(|o| o.pane) else {
		return;
	};
	if app.session.pane(pane).is_none_or(|p| p.term.is_none()) {
		close(app);
	} else if app.session.focus_id() != Some(pane) || !app.session.window_focused {
		dismiss(app);
	}
}

/// Shows `request` from pane `pane`'s shell, replacing an open popover (its
/// widget asked again, so it waits no more). Input outside it dismisses it.
fn open(app: &mut Aiden, pane: u64, request: Request) {
	let c = &app.complete;
	let (root, input) = (c.root, c.input);
	let ui = &mut app.ui;
	c.list
		.expect("mounted completion list")
		.attach_anchor(ui, input);
	ui.set_input_value(input, "");
	ui.set_style(root, "");
	ui.remove_attr(root, "hidden");
	ui.remove_class(root, "out");
	// On a touch client the key row under the sheet types into it: input
	// there is no input outside.
	let keys = phone::client(app)
		.then(|| app.ui.query_all("#tn-ph-keys").ok())
		.flatten()
		.and_then(|n| n.first().copied());
	app.ui.show_top_layer(
		root,
		aiden_ui::top_layer::LayerTier::Popover,
		aiden_ui::top_layer::InputTrap::None,
	);
	app.ui
		.set_layer_key_scope(root, aiden_ui::top_layer::KeyScope::Local);
	app.ui
		.on_layer_dismiss(root, |doc| crate::view::defer(doc, dismiss));
	app.ui.set_layer_light_dismiss(root, keys);
	app.complete.open = Some(Open {
		pane,
		total: request.items.len(),
		request,
		found_for: String::new(),
		finding: false,
		hits: Vec::new(),
	});
	render(app, true);
	position(app);
	if phone::on(app) {
		app.ui.add_class(root, "rise");
		stagger(app);
	}
	app.ui.focus(input);
}

/// The phone sheet's rows rise after it by group, 20ms apart
/// (`--cmp-g`, `styles/complete.css`).
fn stagger(app: &mut Aiden) {
	let Some(list) = &app.complete.list else {
		return;
	};
	let slot = list.status_slot();
	let mut group = 0_u16;
	for node in app.ui.children(slot).to_vec() {
		if app.ui.has_class(node, "cmpl-group") {
			group += 1;
		}
		app.ui.style(node).var("--cmp-g", group);
	}
}

/// Places the popover under the cursor's cell (over it when there is more
/// room above), its words lined up with the word being completed, and
/// keeps its width while the filter narrows it. Without a visible cursor it
/// floats near the top of the window. It follows the font size
/// (`super::zoom`): its sheet's px are window px over the zoom, so the
/// window px measured here are written divided by it.
fn position(app: &mut Aiden) {
	if phone::on(app) {
		app.ui.set_layer_anchor(app.complete.root, None);
		dock(app);
		return;
	}
	let Some(o) = &app.complete.open else {
		return;
	};
	let (pane, back) = (o.pane, o.request.prefix.chars().count());
	let Aiden { ui, stage, session, complete, .. } = app;
	let root = complete.root;
	let cell = session
		.pane(pane)
		.and_then(|p| p.term.as_ref())
		.and_then(|t| t.screen().cursor_cell());
	let anchor = cell.and_then(|(row, col)| {
		let start = col.saturating_sub(u16::try_from(back).unwrap_or(u16::MAX));
		let (node, rect) = stage.grid(ui, pane)?.cell_anchor(ui, row, start, 1)?;
		Some(Anchor::Local { node, rect, offset: [-WORD_INSET, 0.0].into() })
	});
	let (anchor, sizing, gap) = anchor
		.map_or((Anchor::Viewport([0.5, 0.2].into()), AnchorSizing::CenterFit, 0.0), |a| {
			(a, AnchorSizing::Fit, GAP * ui.node(root).style().computed.zoom())
		});
	ui.observe_layer_anchor(root, |doc, node, p| {
		doc.toggle_class(node, "up", p.side == Side::Above);
		doc.style(node).set(P::MinWidth, p.bounds.w / p.zoom);
	});
	ui.set_layer_anchor_sizing(
		root,
		Some(AnchorPlacement { anchor, prefer: Side::Below, gap, margin: EDGE }),
		sizing,
	);
}

/// Docks the phone sheet on the key row (over the home indicator without
/// one), full width, at most [`SHEET_ROWS`] rows tall and never past the
/// top of the pane, then lifts the pane's body (`.tn-pane.cmp-lift`) as far
/// as the sheet would cover the cursor's row.
fn sheet_metrics(app: &mut Aiden, pane: u64) -> (f32, f32, f32, Option<aiden_math::Rect>) {
	let Aiden { ui, stage, session, regions, home_indicator, .. } = app;
	let vh = ui.viewport.h;
	let panel = ui.rect(regions.panel).raw();
	let bottom = (vh - (panel.y + panel.h)).max(*home_indicator as f32);
	let cell = session
		.pane(pane)
		.and_then(|p| p.term.as_ref())
		.and_then(|t| t.screen().cursor_cell())
		.and_then(|(row, col)| {
			let (node, rect) = stage.grid(ui, pane)?.cell_anchor(ui, row, col, 1)?;
			Some(ui.map_box_rect(node, rect).raw())
		});
	let row_h = cell.map_or(touch::ROW / 2.0, |c| c.h);
	// The cursor's row stays in sight under the top of the pane.
	let room = vh - bottom - panel.y - row_h - SHEET_GAP;
	let max_h = SHEET_HEAD.max(room.min(SHEET_HEAD + SHEET_ROWS * touch::ROW));
	(vh, bottom, max_h, cell)
}

fn dock(app: &mut Aiden) {
	let Some(pane) = app.complete.open.as_ref().map(|o| o.pane) else {
		return;
	};
	let typed = app
		.ui
		.input_value(app.complete.input)
		.chars()
		.count()
		.max(1);
	app.ui
		.style(app.complete.input)
		.set(P::Width, Length::Ch(typed as f32));
	let (_, bottom, max_h, _) = sheet_metrics(app, pane);
	let root = app.complete.root;
	app.ui.set_style(
		root,
		InlineStyle::new()
			.with(P::Bottom, bottom)
			.with(P::MaxHeight, max_h),
	);
	dock_lift(app);
	app.ui
		.after_layout(root, |doc| super::defer(doc, dock_lift));
}

/// Lifts the pane body once the phone sheet and cursor cell have laid out.
fn dock_lift(app: &mut Aiden) {
	let Some(pane) = app.complete.open.as_ref().map(|o| o.pane) else {
		return;
	};
	let (vh, bottom, max_h, cell) = sheet_metrics(app, pane);
	let Aiden { ui, stage, complete, .. } = app;
	let root = complete.root;
	let top = vh - bottom - ui.rect(root).raw().h.min(max_h);
	let body = stage.pane_root(pane).and_then(|p| {
		let body = ui
			.children(p)
			.iter()
			.copied()
			.find(|&n| ui.has_class(n, "tn-body"))?;
		Some((p, body))
	});
	let lift = match (cell, body) {
		(Some(cell), Some((p, body))) => {
			// Where the cursor's row is with the body unlifted: its layout
			// offset in the pane less where it shows now.
			let shown = ui.rect(body).raw().y - ui.rect(p).raw().y;
			let laid = ui.offset_in(body, p)[1];
			(cell.y + cell.h + (laid - shown) + SHEET_GAP - top).max(0.0)
		},
		_ => 0.0,
	};
	let lifted = (lift > 0.0).then_some(pane);
	if let Some(old) = complete.lifted.filter(|&p| Some(p) != lifted) {
		unlift(ui, stage, old);
	}
	complete.lifted = lifted;
	if let Some((p, _)) = body.filter(|_| lift > 0.0) {
		ui.add_class(p, "cmp-lift");
		ui.style(p).var("--cmp-lift", Length::Px(lift));
	}
}

/// Puts pane `pane`'s body back where it was before the phone sheet lifted
/// it.
fn unlift(ui: &mut Document, stage: &super::stage::Stage, pane: u64) {
	if let Some(p) = stage.pane_root(pane) {
		ui.remove_class(p, "cmp-lift");
		ui.style(p).clear_var("--cmp-lift");
	}
}

/// Hides the popover without replying; focus returns to the pane. The
/// phone sheet sinks into the key row first ([`SINK_MS`]).
fn close(app: &mut Aiden) {
	if app.complete.open.take().is_none() {
		return;
	}
	let root = app.complete.root;
	app.ui.hide_top_layer(root);
	if let Some(pane) = app.complete.lifted.take() {
		unlift(&mut app.ui, &app.stage, pane);
	}
	if phone::on(app) {
		app.ui.add_class(root, "out");
		app.ui.debounce(root, SINK_MS, move |doc| {
			doc.emit(root, HidePopup);
		});
	} else {
		hide(app);
	}
	app.ui.blur();
	super::stage::focus_grid(app);
}

/// Releases this request's rows; the next request reuses the controller.
fn hide(app: &mut Aiden) {
	let list = app.complete.list.expect("mounted completion list").list();
	list.set_anchor(&mut app.ui, None);
	list.set_rows(&mut app.ui, Vec::new(), "");
	let (root, input) = (app.complete.root, app.complete.input);
	app.ui.remove_class(root, "out");
	app.ui.set_attr(root, "hidden", true);
	app.ui.style(input).clear(P::Width);
}

/// The word as the user left it: the request's prefix and the filter.
fn query(app: &Aiden, request: &Request) -> String {
	format!("{}{}", request.prefix, app.ui.input_value(app.complete.input))
}

/// Writes `bytes` to pane `pane`'s program.
fn send(app: &mut Aiden, pane: u64, bytes: &[u8]) {
	if let Some(term) = app.session.pane_mut(pane).and_then(|p| p.term.as_mut()) {
		term.write(bytes);
	}
}

/// Closes, telling the shell nothing was picked (`cmp;none`) and what the
/// word became.
fn dismiss(app: &mut Aiden) {
	let Some(o) = &app.complete.open else {
		return;
	};
	let (pane, bytes) = (o.pane, completion::dismiss(o.request.id, &query(app, &o.request)));
	close(app);
	send(app, pane, &bytes);
}

/// Picks row `i` (`cmp;pick`); with no rows, dismisses.
fn accept(app: &mut Aiden, i: usize) {
	let Some(o) = &app.complete.open else {
		return;
	};
	let pane = o.pane;
	let picked = o.hits.get(i).map(|h| {
		completion::pick(o.request.id, &o.request.items[h.item].word, &query(app, &o.request))
	});
	match picked {
		Some(bytes) => {
			touch::haptic(app, Haptic::Light);
			close(app);
			send(app, pane, &bytes);
		},
		None => dismiss(app),
	}
}

/// The filter changed: asks the shell for the candidates it left out when
/// the filter needs them ([`refine`]) and rebuilds the rows meanwhile (the
/// phone sheet docks again for their height).
fn narrow(app: &mut Aiden) {
	refine(app);
	render(app, false);
	if phone::on(app) {
		let root = app.complete.root;
		app.ui.remove_class(root, "rise");
		dock(app);
	}
}

/// Whether candidates found for the filter `found` hold every candidate
/// `filter` matches: it is the same filter, or a narrower one (each
/// candidate it matches also matches `found`) when the shell left none out
/// (`more`).
fn covers(found: &str, more: bool, filter: &str) -> bool {
	filter == found || (!more && filter.starts_with(found))
}

/// Asks the shell for the candidates the filter matches
/// ([`completion::find`]) when those shown may lack some ([`covers`]) and
/// its widget answers ([`Request::finds`]). One ask at a time: its answer
/// ([`fill`]) asks again if the filter moved on meanwhile.
fn refine(app: &mut Aiden) {
	let filter = app.ui.input_value(app.complete.input);
	let Some(o) = &mut app.complete.open else {
		return;
	};
	if !o.request.finds || o.finding || covers(&o.found_for, o.request.more, filter) {
		return;
	}
	o.finding = true;
	let (pane, bytes) = (o.pane, completion::find(o.request.id, filter));
	send(app, pane, &bytes);
}

/// Shows the candidates pane `pane`'s shell found for a filter
/// ([`refine`]) in place of those of its request.
fn fill(app: &mut Aiden, pane: u64, found: Found) {
	let Some(o) = &mut app.complete.open else {
		return;
	};
	if o.pane != pane || o.request.id != found.id {
		return;
	}
	o.finding = false;
	o.request.groups = found.groups;
	o.request.items = found.items;
	o.request.more = found.more;
	o.found_for = found.filter;
	narrow(app);
}

/// Patch the filter's options by candidate identity; select the first.
fn render(app: &mut Aiden, fresh: bool) {
	let _span = tracing::trace_span!("completion_render").entered();
	let filter = app.ui.input_value(app.complete.input);
	let on_phone = phone::on(app);
	let c = &mut app.complete;
	let Some(o) = &mut c.open else {
		return;
	};
	let cut = shared(&o.request);
	let mut hits = rank(&o.request, cut, filter);
	if on_phone {
		// The phone tints the typed prefix too, not only the filter's hits.
		let prefix = &o.request.prefix[cut..];
		for hit in &mut hits {
			lead_hits(&o.request.items[hit.item].word[cut..], prefix, &mut hit.word);
		}
	}
	let found = hits.len();
	hits.truncate(LIMIT);
	let groups = hits.first().is_some_and(|first| {
		let group = o.request.items[first.item].group;
		hits
			.iter()
			.skip(1)
			.any(|h| o.request.items[h.item].group != group)
	});
	let rows: Vec<ListboxRow> = hits
		.iter()
		.map(|hit| {
			let item = &o.request.items[hit.item];
			let group = if groups {
				item
					.group
					.and_then(|g| o.request.groups.get(g))
					.map_or_else(
						|| tr!("stage.complete.other").into_owned(),
						|g| heading(&g.name).to_owned(),
					)
			} else {
				String::new()
			};
			let group = if on_phone { capitalized(&group) } else { group };
			let word = &item.word[cut..];
			let name = if is_path(item.kind) {
				last_part(word)
			} else {
				word
			};
			let split = word[..word.len() - name.len()].chars().count();
			ListboxRow {
				group,
				key: Some(aiden_hash::hash((&item.word, item.kind, item.group))),
				revision: aiden_hash::hash((&hit.desc, &hit.word, &item.desc, cut, on_phone)),
				icon: Some(aiden_icons::IconSet::any(icon(item))),
				label: name.to_owned(),
				detail: if hit.desc.is_empty() {
					item.desc.clone().unwrap_or_default()
				} else {
					String::new()
				},
				marks: Some(
					hit.word
						.iter()
						.filter_map(|h| h.checked_sub(split))
						.collect(),
				),
				..Default::default()
			}
		})
		.collect();
	let total = o.total;
	let (n, rest) = if filter.is_empty() {
		(total, String::new())
	} else {
		(found, tr!("stage.complete.of_total", total = total))
	};
	let ui = &mut app.ui;
	header(ui, c.root, &o.request.prefix, n, &rest, fresh);
	let list = c.list.expect("mounted completion list").list();
	list.clear_selection(ui);
	ui.set_scroll(list.root, 0.0, 0.0);
	list.set_rows(ui, rows, "");
	for (i, row) in list.shown_nodes(ui) {
		let hit = &hits[i];
		let item = &o.request.items[hit.item];
		ui.toggle_class(row, "tp-press", on_phone);
		if is_path(item.kind) {
			let word = &item.word[cut..];
			let parent = &word[..word.len() - last_part(word).len()];
			if !parent.is_empty() {
				let label = ui.children(row)[1];
				let before = ui.children(label).first().copied();
				let dim = ui!(retain ui, label => <span class="dim"/>);
				super::picker::patch_hits(ui, dim, parent, &hit.word, 0);
				if before != Some(dim) {
					ui.insert_before(label, dim, before);
				}
			}
		}
		if !hit.desc.is_empty()
			&& let Some(desc) = &item.desc
		{
			let detail = ui!(retain ui, row => <span class="ck-sub"/>);
			super::picker::patch_hits(ui, detail, desc, &hit.desc, 0);
		}
	}
	let empty = hits.is_empty();
	let message: std::borrow::Cow<'_, str> = if empty && o.finding {
		tr!("stage.complete.searching")
	} else if empty {
		tr!("stage.complete.no_matches")
	} else if found > hits.len() {
		tr!("stage.complete.more_type_to_narrow", count = found - hits.len()).into()
	} else if o.request.more {
		tr!("stage.complete.the_shell_sent_the_first_ones_type")
	} else {
		"".into()
	};
	let status = ui!(retain ui, list.root =>
		<div class:tn-cmp-empty={empty} class:cmpl-more={!empty} hidden={message.is_empty()}>{message}</div>
	);
	ui.append(list.root, status);
	o.hits = hits;
}

/// Selects an option through the completion controller.
fn select(app: &mut Aiden, i: usize, reveal: ListboxReveal) {
	if let Some(list) = app.complete.list {
		list.select(&mut app.ui, i, reveal);
	}
}

/// The filter's keys (see the module docs); the rest edit it.
fn keydown(doc: &mut Document, ev: &mut Event, list: Completion, input: NodeId) {
	if doc.has_class(doc.root(), "tn-phone") && ev.key == Some(Key::Tab) {
		let held = ev.mods.physical(super::keymap::keyboard().keymap());
		if !(held.ctrl || held.meta || held.alt) {
			// The phone sheet's ⇥ moves, as ↓ does: ↵ or a tap inserts.
			ev.prevent();
			ev.stop();
			let by = if held.shift { -1 } else { 1 };
			doc.emit(input, Act::Move(by));
			return;
		}
	}
	let outcome = list.key(doc, ev);
	if outcome != KeyOutcome::Ignored {
		ev.prevent();
		ev.stop();
		crate::view::defer(doc, move |app| match outcome {
			KeyOutcome::Select(i) => {
				touch::haptic(app, Haptic::Selection);
				select(app, i, ListboxReveal::Nearest);
			},
			KeyOutcome::Accept(i) => accept(app, i),
			KeyOutcome::Dismiss => dismiss(app),
			KeyOutcome::Ignored => {},
		});
		return;
	}
	let Some(key) = ev.key else {
		return;
	};
	let empty = doc.input_value(input).is_empty();
	let held = ev.mods.physical(super::keymap::keyboard().keymap());
	let Some(act) = act(key, held, empty) else {
		return;
	};
	ev.prevent();
	ev.stop();
	doc.emit(input, act);
}

/// Does what a key asked for.
fn run(app: &mut Aiden, act: Act) {
	match act {
		Act::Filter => narrow(app),
		Act::Move(by) => {
			if let Some(list) = app.complete.list {
				let to = list.step_to(&app.ui, by);
				touch::haptic(app, Haptic::Selection);
				select(app, to, ListboxReveal::Nearest);
			}
		},
		Act::Accept => {
			let sel = app.complete.list.map_or(0, |list| list.sel(&app.ui));
			accept(app, sel);
		},
		Act::Dismiss => dismiss(app),
		Act::Erase => {
			let pane = app.complete.open.as_ref().map(|o| o.pane);
			dismiss(app);
			if let Some(pane) = pane {
				send(app, pane, b"\x7f");
			}
		},
		Act::Space => {
			let pane = app.complete.open.as_ref().map(|o| o.pane);
			dismiss(app);
			if let Some(pane) = pane {
				send(app, pane, b" ");
			}
		},
		Act::Clear => {
			let input = app.complete.input;
			app.ui.set_input_value(input, "");
			narrow(app);
		},
	}
}

/// A mouse or tablet pen press inside the popover keeps focus in the filter
/// (rows still click); a finger's (or a pen's that touches as one) is left
/// alone, so it pans the list, keeping focus too on the phone, so the
/// keyboard stays up under the sheet.
fn keep_focus(doc: &mut Document, ev: &mut Event, input: NodeId) {
	if ev.target == input {
		return;
	}
	if !doc.direct(ev.pointer) {
		ev.prevent();
	} else if doc.has_class(doc.root(), "tn-phone") {
		ev.keep_focus();
	}
}

/// Adds the chars of `prefix` that `word` starts with (ignoring case) to
/// its `hits`, kept sorted.
fn lead_hits(word: &str, prefix: &str, hits: &mut Vec<usize>) {
	if prefix.is_empty() || !starts_with(word, prefix) {
		return;
	}
	hits.extend(0..prefix.chars().count());
	hits.sort_unstable();
	hits.dedup();
}

/// `text` with its first char upper case (a shell's `local branch` heads
/// the phone sheet's group as `Local branch`).
fn capitalized(text: &str) -> String {
	let mut chars = text.chars();
	chars
		.next()
		.map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// What `key` with physical keys `held` does in the filter; `empty`: the
/// filter is empty.
const fn act(key: Key, held: Held, empty: bool) -> Option<Act> {
	let ctrl = held.ctrl && !held.meta && !held.alt;
	let plain = !(held.ctrl || held.meta || held.alt || held.shift);
	Some(match key {
		Key::Tab if held.shift => Act::Move(-1),
		Key::Tab | Key::Enter if plain => Act::Accept,
		Key::Char('p') if ctrl => Act::Move(-1),
		Key::Char('n') if ctrl => Act::Move(1),
		Key::Right if plain => Act::Accept,
		Key::Char('g') if ctrl => Act::Dismiss,
		Key::Char('w') if ctrl => Act::Clear,
		Key::Backspace if empty && plain => Act::Erase,
		Key::Space if !(held.ctrl || held.meta || held.alt) => Act::Space,
		_ => return None,
	})
}

/// A group's heading without the decoration a shell's format put around it
/// (`-- external command --`); a name that is all decoration stays whole.
fn heading(name: &str) -> &str {
	let deco = |c: char| c.is_whitespace() || matches!(c, '-' | '=' | '*' | ':');
	match name.trim_matches(deco) {
		"" => name,
		plain => plain,
	}
}

/// Each candidate's place in the list the shell would show (by index in
/// `request.items`): the groups in the order they first come, a sorted
/// group's words in natural order ignoring case, the others' (and
/// ungrouped ones) as they came.
fn listed(request: &Request) -> Vec<usize> {
	let items = &request.items;
	let mut groups: Vec<Option<usize>> = Vec::new();
	let turn: Vec<usize> = items
		.iter()
		.map(|item| {
			groups
				.iter()
				.position(|&g| g == item.group)
				.unwrap_or_else(|| {
					groups.push(item.group);
					groups.len() - 1
				})
		})
		.collect();
	let sorted = |i: usize| {
		items[i]
			.group
			.and_then(|g| request.groups.get(g))
			.is_some_and(|g| g.sorted)
	};
	let mut order: Vec<usize> = (0..items.len()).collect();
	order.sort_by(|&a, &b| {
		turn[a]
			.cmp(&turn[b])
			.then_with(|| {
				if sorted(a) {
					natural_cmp(items[a].word.as_bytes(), items[b].word.as_bytes())
				} else {
					Ordering::Equal
				}
			})
			.then(a.cmp(&b))
	});
	let mut place = vec![0; items.len()];
	for (at, &i) in order.iter().enumerate() {
		place[i] = at;
	}
	place
}

/// The candidates `filter` matches, best first within groups, the groups
/// in the order of their best candidate. Without a filter, every
/// candidate as the shell would list it ([`listed`]). Ranked in tiers:
/// words the typing continues (`prefix` + `filter`), words (or their last
/// path part) starting with the filter, other fuzzy hits in words, hits in
/// descriptions; by fuzzy score within a tier, then as listed. Words and
/// the prefix are matched past their first `cut` bytes, the directory they
/// share ([`shared`]): what the rows show.
fn rank(request: &Request, cut: usize, filter: &str) -> Vec<Hit> {
	let _span = tracing::trace_span!("completion_rank", count = request.items.len()).entered();
	let place = listed(request);
	let prefix = &request.prefix[cut..];
	let typed = format!("{prefix}{filter}");
	let skip = prefix.chars().count();
	let width = filter.chars().count();
	let mut ranked: Vec<((u8, f64, usize), Hit)> = request
		.items
		.iter()
		.enumerate()
		.filter_map(|(i, item)| {
			let word = &item.word[cut..];
			let at = place[i];
			if filter.is_empty() {
				return Some(((0, 0.0, at), Hit { item: i, word: Vec::new(), desc: Vec::new() }));
			}
			if starts_with(word, &typed) {
				let hits = (skip..skip + width).collect();
				return Some(((0, 0.0, at), Hit { item: i, word: hits, desc: Vec::new() }));
			}
			if let Some(m) = fuzzy(filter, word) {
				let tier = if starts_with(word, filter) || starts_with(last_part(word), filter) {
					1
				} else {
					2
				};
				return Some(((tier, -m.score, at), Hit { item: i, word: m.hits, desc: Vec::new() }));
			}
			let m = fuzzy(filter, item.desc.as_deref()?)?;
			Some(((3, -m.score, at), Hit { item: i, word: Vec::new(), desc: m.hits }))
		})
		.collect();
	ranked.sort_by(|(a, _), (b, _)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
	let mut order: Vec<Option<usize>> = Vec::new();
	for (_, hit) in &ranked {
		let group = request.items[hit.item].group;
		if !order.contains(&group) {
			order.push(group);
		}
	}
	let mut hits: Vec<Hit> = ranked.into_iter().map(|(_, hit)| hit).collect();
	hits.sort_by_key(|h| order.iter().position(|&g| g == request.items[h.item].group));
	hits
}

/// Bytes of the directory every candidate's word shares with the prefix
/// (`/work/src/ma` with `/work/src/main.rs` and `/work/src/map/` → 10),
/// which the rows leave out. Words that split inside the prefix's
/// directory (the shell matched it ignoring case) share the directories
/// before the split; a word that is the directory itself keeps it all.
fn shared(request: &Request) -> usize {
	let prefix = request.prefix.as_bytes();
	let dir = |len: usize| {
		prefix[..len]
			.iter()
			.rposition(|&b| b == b'/')
			.map_or(0, |at| at + 1)
	};
	request.items.iter().fold(dir(prefix.len()), |end, item| {
		let word = item.word.as_bytes();
		if end == 0 || (word.len() > end && word.starts_with(&prefix[..end])) {
			return end;
		}
		let same = prefix[..end]
			.iter()
			.zip(word)
			.take_while(|(a, b)| a == b)
			.count();
		dir(same.min(end - 1))
	})
}

/// Whether `word` starts with `start`, ignoring case.
fn starts_with(word: &str, start: &str) -> bool {
	let mut chars = word.chars().flat_map(char::to_lowercase);
	start
		.chars()
		.flat_map(char::to_lowercase)
		.all(|c| chars.next() == Some(c))
}

/// A path's last part (`src/view/` → `view/`).
fn last_part(word: &str) -> &str {
	let body = word.strip_suffix('/').unwrap_or(word);
	body.rfind('/').map_or(word, |at| &word[at + 1..])
}

/// Whether words of `kind` are paths.
const fn is_path(kind: ItemKind) -> bool {
	matches!(kind, ItemKind::File | ItemKind::Dir | ItemKind::Link | ItemKind::Exec)
}

/// A candidate's icon: a file's or folder's by its name (the Files pane's
/// icons), else its kind's.
fn icon(item: &Item) -> Icon {
	let entry = match item.kind {
		ItemKind::File => Entry::File { exec: false },
		ItemKind::Exec => Entry::File { exec: true },
		ItemKind::Dir => Entry::Folder { open: false },
		ItemKind::Link => return Icon::Link,
		ItemKind::Command => return Icon::Terminal,
		ItemKind::Builtin => return Icon::Prompt,
		ItemKind::Alias => return Icon::CornerDownRight,
		ItemKind::Function => return Icon::Code,
		ItemKind::Option => return Icon::Sliders,
		ItemKind::Value => return Icon::Hash,
		ItemKind::Branch => return Icon::Branch,
		ItemKind::Tag => return Icon::Tag,
		ItemKind::Remote => return Icon::Globe,
		ItemKind::Host => return Icon::Server,
		ItemKind::User => return Icon::User,
		ItemKind::Process => return Icon::Activity,
		ItemKind::Env => return Icon::Key,
		ItemKind::Other => return Icon::Type,
	};
	Icon::from(aiden_icons::Icon::for_entry(last_part(&item.word).trim_end_matches('/'), entry))
}

#[cfg(test)]
mod tests {
	use aiden_term::completion::{Group, Item, ItemKind, Request};
	use aiden_ui::{Held, Key};

	use super::{Act, Hit, act, capitalized, covers, heading, lead_hits, rank, shared};

	fn item(word: &str, desc: Option<&str>, group: Option<usize>) -> Item {
		Item {
			word: word.to_owned(),
			desc: desc.map(str::to_owned),
			group,
			kind: ItemKind::Branch,
			suffix: None,
		}
	}

	fn request(prefix: &str, items: Vec<Item>, groups: &[&str]) -> Request {
		Request {
			id: 1,
			prefix: prefix.to_owned(),
			line: String::new(),
			cursor: 0,
			groups: groups
				.iter()
				.map(|g| Group { name: (*g).to_owned(), sorted: true })
				.collect(),
			items,
			more: false,
			finds: false,
		}
	}

	fn hits(r: &Request, filter: &str) -> Vec<Hit> {
		rank(r, shared(r), filter)
	}

	fn words(r: &Request, filter: &str) -> Vec<String> {
		hits(r, filter)
			.into_iter()
			.map(|h| r.items[h.item].word.clone())
			.collect()
	}

	#[test]
	fn no_filter_keeps_the_shells_order_and_a_filter_ranks_continuations_then_fuzzy_then_descriptions()
	 {
		let r = request(
			"fe",
			vec![
				item("feature/lens-x", None, None),
				item("fetch-all", Some("download everything"), None),
				item("feature/lens", None, None),
				item("fe-owl", Some("the lens owl"), None),
			],
			&[],
		);
		assert_eq!(words(&r, ""), ["feature/lens-x", "fetch-all", "feature/lens", "fe-owl"]);
		// "fet" continues "fetch-all"; "t" is a fuzzy hit in the features;
		// the owl has no "t" in its word, only in its description.
		assert_eq!(words(&r, "t"), ["fetch-all", "feature/lens-x", "feature/lens", "fe-owl"]);
		assert_eq!(hits(&r, "t")[0].word, [2], "the typed char continues the prefix");
		assert_eq!(hits(&r, "t")[3].desc, [0]);
		// Last path parts starting with the filter, then a description hit.
		assert_eq!(words(&r, "lens"), ["feature/lens-x", "feature/lens", "fe-owl"]);
		assert_eq!(words(&r, "zz"), Vec::<String>::new());
	}

	#[test]
	fn paths_match_past_the_directory_they_share() {
		let r = request(
			"/work/sys/sy",
			vec![
				item("/work/sys/agents.md", None, None),
				item("/work/sys/sync.md", None, None),
				item("/work/sys/system/", None, None),
			],
			&[],
		);
		// Every full path has a "y" then an "s"; one name does.
		assert_eq!(words(&r, "ys"), ["/work/sys/system/"]);
		// "sys" continues "system/": the typed char is its third.
		assert_eq!(hits(&r, "s")[0].word, [2]);
	}

	#[test]
	fn the_shared_directory_ends_where_words_split_and_never_empties_one() {
		let r = |prefix: &str, words: &[&str]| {
			shared(&request(prefix, words.iter().map(|w| item(w, None, None)).collect(), &[]))
		};
		assert_eq!(r("/work/pi/sy", &["/work/pi/sync.md", "/work/pi/system/"]), 9);
		// Matched ignoring case: the directories before the split.
		assert_eq!(r("/work/Pi/sy", &["/work/pi/sync.md", "/work/pi/system/"]), 6);
		assert_eq!(r("src/", &["src/", "src/main.rs"]), 0);
		assert_eq!(r("feature/le", &["feature/lens", "fe-owl"]), 0);
	}

	#[test]
	fn groups_stay_together_ordered_by_their_best_candidate() {
		let r = request(
			"",
			vec![
				item("main", None, Some(0)),
				item("origin/lens", None, Some(1)),
				item("doctor", None, Some(0)),
				item("origin/main", None, Some(1)),
			],
			&["local branch", "remote branch"],
		);
		assert_eq!(words(&r, ""), ["doctor", "main", "origin/lens", "origin/main"]);
		// The remote branches start with "or", the local one only has it
		// scattered: the remote group leads, whole.
		assert_eq!(words(&r, "or"), ["origin/lens", "origin/main", "doctor"]);
		// A continued word beats a last path part starting alike.
		assert_eq!(words(&r, "ma"), ["main", "origin/main"]);
	}

	#[test]
	fn sorted_groups_list_by_word_and_unsorted_ones_as_the_shell_sent_them() {
		let mut r = request(
			"l",
			vec![
				item("libnetcfg5.34", None, Some(0)),
				item("lzless", None, Some(0)),
				item("Lake", None, Some(0)),
				item("lame10", None, Some(0)),
				item("lame9", None, Some(0)),
				item("ls-last", None, Some(1)),
				item("ls-first", None, Some(1)),
			],
			&["external command", "recent"],
		);
		r.groups[1].sorted = false;
		assert_eq!(words(&r, ""), [
			"Lake",
			"lame9",
			"lame10",
			"libnetcfg5.34",
			"lzless",
			"ls-last",
			"ls-first",
		]);
		// Continuations of the typed word tie, so they keep that order,
		// sorted or as sent.
		assert_eq!(words(&r, "a"), ["Lake", "lame9", "lame10", "ls-last"]);
		assert_eq!(words(&r, "s"), ["ls-last", "ls-first", "lzless"]);
	}

	#[test]
	fn the_shell_is_asked_again_only_when_its_candidates_may_lack_some() {
		// A complete list serves every filter; a cut-short one only its own.
		assert!(covers("", false, "zq"));
		assert!(!covers("", true, "zq"));
		assert!(covers("", true, ""));
		// What a filter found serves narrower ones unless it was cut short
		// too, and never a wider or different one.
		assert!(covers("z", false, "zq"));
		assert!(!covers("z", true, "zq"));
		assert!(covers("z", true, "z"));
		assert!(!covers("zq", false, "z"));
		assert!(!covers("zq", false, ""));
		assert!(!covers("zq", false, "qz"));
	}

	#[test]
	fn headings_lose_a_formats_decoration_only() {
		assert_eq!(heading("-- external command --"), "external command");
		assert_eq!(heading("== files:"), "files");
		assert_eq!(heading("local-directories"), "local-directories");
		assert_eq!(heading("---"), "---");
	}

	#[test]
	fn the_phone_tints_the_typed_prefix_with_the_filters_hits_and_heads_groups_capitalized() {
		let mut hits = vec![2, 3];
		lead_hits("feature/lens", "fe", &mut hits);
		assert_eq!(hits, [0, 1, 2, 3]);
		let mut hits = vec![1];
		lead_hits("Feature", "fe", &mut hits);
		assert_eq!(hits, [0, 1]);
		let mut hits = vec![4];
		lead_hits("main.rs", "fe", &mut hits);
		assert_eq!(hits, [4]);
		assert_eq!(capitalized("local branch"), "Local branch");
		assert_eq!(capitalized(""), "");
	}

	#[test]
	fn keys_move_accept_dismiss_and_erase_only_on_an_empty_filter() {
		let none = Held::default();
		let ctrl = Held { ctrl: true, ..Held::default() };
		let shift = Held { shift: true, ..Held::default() };
		// ⇥ picks the selected candidate, closing the list; ⇧⇥ moves up.
		assert_eq!(act(Key::Tab, none, false), Some(Act::Accept));
		assert_eq!(act(Key::Tab, none, true), Some(Act::Accept));
		assert_eq!(act(Key::Tab, shift, false), Some(Act::Move(-1)));
		assert_eq!(act(Key::Char('p'), ctrl, false), Some(Act::Move(-1)));
		assert_eq!(act(Key::Char('p'), none, false), None, "a letter edits the filter");
		assert_eq!(act(Key::Right, none, false), Some(Act::Accept));
		assert_eq!(act(Key::Right, shift, false), None, "⇧→ selects in the field");
		assert_eq!(act(Key::Char('g'), ctrl, true), Some(Act::Dismiss));
		assert_eq!(act(Key::Char('w'), ctrl, false), Some(Act::Clear));
		assert_eq!(act(Key::Backspace, none, true), Some(Act::Erase));
		assert_eq!(act(Key::Backspace, none, false), None, "⌫ edits a non-empty filter");
		assert_eq!(act(Key::Space, none, true), Some(Act::Space), "a space ends the word");
		assert_eq!(act(Key::Space, none, false), Some(Act::Space));
		assert_eq!(act(Key::Space, ctrl, true), None);
	}
}
