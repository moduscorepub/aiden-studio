//! `board …` world commands: board blocks in scenarios and goldens.
//!
//! They open boards (fixtures, a project without a task file, a file),
//! switch the view and hide-done, select cards and lanes, run any board
//! chord, type into the inline editor, filter, fold sections, open the card
//! and lane menus, the card page and the Move sheet, drag a card with the
//! pointer (optionally still held, for a shot of the drag), and write the
//! file as another program would. Everything but typing and dragging goes
//! through the renderer's own typed commands ([`Command`]); typing fills the
//! renderer's field, dragging moves the pointer over its nodes.
//! `state.board_blocks` describes the models.

use std::{fmt, path::PathBuf, str::FromStr};

use serde_json::json;
use aiden_board::CardId;
use aiden_harness::{CommandError, Settle};
use aiden_i18n::tr;
use aiden_ui::{InputEvent, Modifiers, NodeId, Pointer, PointerButton, PointerType};
use aiden_window::grammar::{Arg, Grammar, OnOff};

use super::{BoardView, model::Phase, view};
use crate::{
	session::{
		Pane,
		board::View,
		file::{FileRef, Where},
		hosts,
	},
	view::{Aiden, keymap::BoardChord},
};

/// Where the committed board fixtures live, under the crate.
const FIXTURES: &str = "goldens/fixtures/board";

/// How long a command's effect gets to show (ms).
const SETTLE_MS: f64 = 350.0;

/// A `board` world command.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Script {
	/// Opens a fresh copy of a board fixture beside the focused pane.
	///
	/// Fixture `NAME` is `goldens/fixtures/board/NAME.md`, copied into the
	/// session's scratch directory as `board/NAME/TODO.md`.
	#[op("board fixture {name}")]
	Fixture(String),
	/// Opens a board block on an empty folder in the session's scratch
	/// directory, `board/new` (no task file yet).
	#[op("board new")]
	New,
	/// Opens a board block on a file beside the focused pane.
	#[op("board open {path}")]
	Open(String),
	/// Shows the focused board as a board or a list.
	#[op("board view {view}")]
	View(View),
	/// Hides or shows the focused board's done cards.
	#[op("board hide-done {on}")]
	HideDone(OnOff),
	/// Selects the first card whose title holds the text.
	#[op("board select {text}")]
	Select(String),
	/// Selects a lane (0-based) with no card selected.
	#[op("board lane {lane}")]
	Lane(usize),
	/// Runs a board chord by its id (`board.ID`'s: `move_right`, `toggle`).
	#[op("board key {chord}")]
	Key(Chord),
	/// Replaces the inline editor's text.
	#[op("board type {text}")]
	Type(String),
	/// Keeps the inline editor's text (as leaving the field does).
	#[op("board commit")]
	Commit,
	/// Filters the focused board's cards.
	#[op("board filter {text}")]
	Filter(String),
	/// Folds (or unfolds) a section (0-based) of the list view.
	#[op("board fold {lane}")]
	Fold(usize),
	/// Opens the selected card's menu, or with `lane` the selected lane's.
	#[op("board menu [lane]")]
	Menu {
		/// The lane's menu rather than the card's.
		lane: bool,
	},
	/// Drags the card whose title holds the text into a lane at a slot among
	/// its shown cards, with the pointer.
	///
	/// `hold` keeps it lifted over the slot, for a shot of the drag.
	#[op("board drag {lane} {slot} [hold] {card}")]
	Drag {
		/// Lane to drop into.
		lane: usize,
		/// Slot among its shown cards.
		slot: usize,
		/// Keep holding it.
		hold: bool,
		/// The card's title (a part of it).
		card: String,
	},
	/// Opens the details (the phone's card page) of the first card whose
	/// title holds the text.
	#[op("board page {card}")]
	Page(String),
	/// Opens the Move sheet for the selected card (the details' card while
	/// they show).
	#[op("board move-sheet")]
	MoveSheet,
	/// Swipes the card whose title holds the text with a finger (the
	/// phone): right marks it done, `left` rests open on Move and Delete.
	#[op("board swipe [left] {card}")]
	Swipe {
		/// Reveal the actions rather than mark it done.
		left: bool,
		/// The card's title (a part of it).
		card: String,
	},
	/// Taps the lane chip of a lane (0-based): its section scrolls to the
	/// top.
	#[op("board chip {lane}")]
	Chip(usize),
	/// Writes the focused board's file as another program would, then waits
	/// for the reload.
	#[op("board write {markdown}")]
	Write(Markdown),
	/// Waits until the focused board's file is read and shown.
	#[op("board wait")]
	Wait,
}

/// A board chord named by its id ([`BoardChord::id`]): what `board key`
/// runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord(pub BoardChord);

impl FromStr for Chord {
	type Err = String;

	fn from_str(id: &str) -> Result<Self, String> {
		BoardChord::from_id(id)
			.map(Self)
			.ok_or_else(|| tr!("blocks.board.not_a_board_chord_s_id_move_right_toggle").into_owned())
	}
}

impl fmt::Display for Chord {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.0.id())
	}
}

impl Arg for Chord {}

/// File text `board write` writes: one argument where `\n` stands for a
/// newline, so the command stays one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Markdown(pub String);

impl FromStr for Markdown {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, String> {
		Ok(Self(text.replace("\\n", "\n")))
	}
}

impl fmt::Display for Markdown {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0.replace('\n', "\\n"))
	}
}

impl Arg for Markdown {}

impl Script {
	/// Runs it (`fixture`, `new`, `open`: a new block; the rest on the
	/// focused board block).
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		let opened = match self {
			Self::Fixture(name) => Some(fixture(name).map_err(CommandError::Failed)?),
			Self::New => {
				let dir = crate::session::scratch_dir().join("board").join("new");
				// A project without a task file.
				let _ = std::fs::remove_dir_all(&dir);
				std::fs::create_dir_all(&dir).map_err(|e| CommandError::Failed(e.to_string()))?;
				Some(dir.join(super::NEW_FILES[0]))
			},
			Self::Open(path) => Some(PathBuf::from(path)),
			_ => None,
		};
		if let Some(path) = opened {
			let file = FileRef { host: hosts::LOCAL, path };
			super::open_path(app, &file, Where::Beside).ok_or_else(|| {
				CommandError::Failed(tr!("blocks.board.this_machine_is_not_attached").into_owned())
			})?;
			return Ok(Settle::Until { done: loaded, then: SETTLE_MS });
		}
		let id = super::focused(app).ok_or_else(|| {
			CommandError::Failed(tr!("blocks.board.no_board_block_has_focus").into_owned())
		})?;
		app.render();
		match self {
			Self::Fixture(_) | Self::New | Self::Open(_) => {},
			Self::View(view) => app.session.set_board_view(id, *view),
			Self::HideDone(on) => app.session.set_board_hide_done(id, on.on()),
			Self::Select(text) => {
				let card = find(app, id, text)?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "select", "card": card.0 }).to_string(),
				);
			},
			Self::Lane(lane) => {
				let _ = lane_id(app, id, *lane)?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "select_lane", "lane": lane }).to_string(),
				);
			},
			Self::Key(Chord(chord)) => super::chord_in(app, id, *chord),
			Self::Type(text) => {
				let field = editor(app, id)?;
				app.ui.set_input_value(field, text);
				view::dispatch_event(
					app,
					id,
					"board",
					"input",
					&json!({ "cmd": "type", "text": text }).to_string(),
				);
			},
			Self::Commit => {
				let field = editor(app, id)?;
				let text = app.ui.input_value(field).to_owned();
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "commit", "text": text }).to_string(),
				);
			},
			Self::Filter(text) => {
				view::dispatch_event(
					app,
					id,
					"board",
					"input",
					&json!({ "cmd": "filter", "text": text }).to_string(),
				);
			},
			Self::Fold(lane) => {
				let _ = lane_id(app, id, *lane)?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "fold", "lane": lane }).to_string(),
				);
			},
			Self::Menu { lane } => {
				let m = app.boards.models.get(id).ok_or_else(gone)?;
				if *lane {
					let idx = m.mirror.lane;
					super::open_lane_menu(app, id, idx, None);
				} else {
					let card = m.mirror.cursor.ok_or_else(|| {
						CommandError::Failed(tr!("blocks.board.no_card_is_selected").into_owned())
					})?;
					let node = node(app, id, &format!(".bd-card[data-card=\"{}\"]", card.0))?;
					let r = app.ui.rect(node).raw();
					super::card_menu(app, id, card, r.x + r.w * 0.6, r.y + r.h * 0.6);
				}
				return Ok(Settle::After(SETTLE_MS));
			},
			Self::Drag { lane, slot, hold, card } => {
				drag_card(app, id, card, *lane, *slot, *hold)?;
				return Ok(Settle::After(SETTLE_MS));
			},
			Self::Write(Markdown(text)) => {
				let path = app
					.session
					.pane(id)
					.and_then(Pane::board)
					.map(|b| b.path.clone())
					.ok_or_else(gone)?;
				std::fs::write(&path, text).map_err(|e| CommandError::Failed(e.to_string()))?;
				return Ok(Settle::Until { done: caught_up, then: SETTLE_MS });
			},
			Self::Page(text) => {
				let card = find(app, id, text)?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "page", "card": card.0 }).to_string(),
				);
			},
			Self::MoveSheet => {
				let m = app.boards.models.get(id).ok_or_else(gone)?;
				let card = m.mirror.details.or(m.mirror.cursor).ok_or_else(|| {
					CommandError::Failed(tr!("blocks.board.no_card_is_selected").into_owned())
				})?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "move_sheet", "card": card.0 }).to_string(),
				);
			},
			Self::Swipe { left, card } => {
				swipe_card(app, id, card, *left)?;
				return Ok(Settle::After(SETTLE_MS * 2.0));
			},
			Self::Chip(lane) => {
				let _ = lane_id(app, id, *lane)?;
				view::dispatch_event(
					app,
					id,
					"board",
					"click",
					&json!({ "cmd": "chip", "lane": lane }).to_string(),
				);
				return Ok(Settle::After(SETTLE_MS * 2.0));
			},
			Self::Wait => return Ok(Settle::Until { done: loaded, then: SETTLE_MS }),
		}
		app.render();
		Ok(Settle::After(SETTLE_MS))
	}
}

/// The error for a focused board block whose model went away.
fn gone() -> CommandError {
	CommandError::Failed(tr!("blocks.board.the_board_block_has_no_view").into_owned())
}

/// Whether the focused board block read its file and its renderer shows it.
fn loaded(app: &Aiden) -> bool {
	let Some(id) = super::focused(app) else {
		return false;
	};
	let ready = app
		.boards
		.models
		.get(id)
		.is_some_and(|m| m.phase != Phase::Loading);
	ready
		&& app
			.stage
			.registered::<BoardView>(id)
			.is_some_and(|view| view.holds_nodes(&app.ui, ".bd-lanes, .bd-state .bd-card-state"))
}

/// Whether the focused board block shows what its file holds now (after
/// another program wrote it), or saw it change during an edit (it catches
/// up once that ends).
fn caught_up(app: &Aiden) -> bool {
	let Some(m) = super::focused(app).and_then(|id| app.boards.models.get(id)) else {
		return false;
	};
	if m.stale {
		return true;
	}
	let path = app
		.session
		.pane(m.id)
		.and_then(Pane::board)
		.map(|b| &b.path);
	let disk = path.and_then(|p| std::fs::read_to_string(p).ok());
	disk.is_some_and(|disk| m.base == disk.as_str())
}

/// Copies fixture `name` (`goldens/fixtures/board/NAME.md`) to a fresh
/// `board/NAME/TODO.md` in the session's scratch directory
/// ([`crate::session::scratch_dir`]).
fn fixture(name: &str) -> Result<PathBuf, String> {
	let source = aiden_harness::fixture_root!()
		.map_err(|e| e.to_string())?
		.join(FIXTURES)
		.join(format!("{name}.md"));
	let dir = crate::session::scratch_dir().join("board").join(name);
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
	let path = dir.join(super::NEW_FILES[0]);
	std::fs::copy(&source, &path).map_err(|e| format!("{}: {e}", source.display()))?;
	Ok(path)
}

/// Block `id`'s first card whose title holds `text`.
fn find(app: &Aiden, id: u64, text: &str) -> Result<CardId, CommandError> {
	let m = app.boards.models.get(id).ok_or_else(gone)?;
	m.board
		.lanes
		.iter()
		.find_map(|lane| {
			lane
				.cards
				.iter()
				.find(|c| c.text.contains(text))
				.map(|c| c.id)
		})
		.ok_or_else(|| {
			CommandError::Failed(tr!(
				"blocks.board.no_card_s_title_holds_text",
				text = format!("{text:?}")
			))
		})
}

/// Block `id`'s lane at index `lane`.
fn lane_id(app: &Aiden, id: u64, lane: usize) -> Result<aiden_board::LaneId, CommandError> {
	let m = app.boards.models.get(id).ok_or_else(gone)?;
	m.board.lanes.get(lane).map(|l| l.id).ok_or_else(|| {
		CommandError::Failed(tr!(
			"blocks.board.there_is_no_lane_lane",
			lane = aiden_i18n::Arg::display(&lane)
		))
	})
}

/// The renderer's first node in block `id` matching `selector`.
fn node(app: &Aiden, id: u64, selector: &str) -> Result<NodeId, CommandError> {
	app.stage
		.registered::<BoardView>(id)
		.and_then(|view| view.node(&app.ui, selector))
		.ok_or_else(gone)
}

/// The inline editor's field.
fn editor(app: &Aiden, id: u64) -> Result<NodeId, CommandError> {
	node(app, id, ".bd-edit").map_err(|_| {
		CommandError::Failed(tr!("blocks.board.no_inline_edit_is_under_way").into_owned())
	})
}

/// Drags the card whose title holds `text` with the pointer to slot `slot`
/// among lane `lane`'s shown cards (the upper part of the card there, else
/// under the last one), dropping it unless `hold`.
fn drag_card(
	app: &mut Aiden,
	id: u64,
	text: &str,
	lane: usize,
	slot: usize,
	hold: bool,
) -> Result<(), CommandError> {
	let card = find(app, id, text)?;
	let lane = lane_id(app, id, lane)?;
	let from = node(app, id, &format!(".bd-card[data-card=\"{}\"]", card.0))?;
	let cards = node(app, id, &format!(".bd-lane[data-lane=\"{}\"] .bd-cards", lane.0))?;
	let others: Vec<NodeId> = app
		.ui
		.children(cards)
		.iter()
		.copied()
		.filter(|&c| c != from && app.ui.has_class(c, "bd-card"))
		.collect();
	let start = app.ui.rect(from).raw().center();
	let lane_box = app.ui.rect(cards).raw();
	let x = lane_box.x + lane_box.w / 2.0;
	let y = match (others.get(slot), others.last()) {
		(Some(&next), _) => app.ui.rect(next).raw().y + 4.0,
		(None, Some(&last)) => {
			let r = app.ui.rect(last).raw();
			r.y + r.h - 2.0
		},
		(None, None) => lane_box.y + 6.0,
	};
	let (pointer, mods, button) = (Pointer::MOUSE, Modifiers::default(), PointerButton::Primary);
	app.ui.handle_input(InputEvent::PointerDown {
		x: start.x,
		y: start.y,
		button,
		clicks: 1,
		pointer,
		mods,
	});
	const STEPS: u8 = 6;
	for step in 1..=STEPS {
		let t = f32::from(step) / f32::from(STEPS);
		app.ui.handle_input(InputEvent::PointerMove {
			x: start.x + (x - start.x) * t,
			y: start.y + (y - start.y) * t,
			pointer,
			mods,
		});
	}
	if !hold {
		app.ui
			.handle_input(InputEvent::PointerUp { x, y, button, pointer, mods });
	}
	Ok(())
}

/// Swipes the card whose title holds `text` with a finger: left far enough
/// to rest open (past the 144px reveal, short of half its width), or right
/// past half its width to mark it done.
fn swipe_card(app: &mut Aiden, id: u64, text: &str, left: bool) -> Result<(), CommandError> {
	let card = find(app, id, text)?;
	let node = node(app, id, &format!(".bd-card[data-card=\"{}\"]", card.0))?;
	let r = app.ui.rect(node).raw();
	let start = r.center();
	let dx = if left {
		-(r.w * 0.42).max(150.0)
	} else {
		r.w * 0.6
	};
	let pointer = Pointer { kind: PointerType::Touch, id: 7, pressure: 1.0, ..Pointer::MOUSE };
	let (mods, button) = (Modifiers::default(), PointerButton::Primary);
	app.ui.handle_input(InputEvent::PointerDown {
		x: start.x,
		y: start.y,
		button,
		clicks: 1,
		pointer,
		mods,
	});
	const STEPS: u8 = 8;
	for step in 1..=STEPS {
		let t = f32::from(step) / f32::from(STEPS);
		app.ui.handle_input(InputEvent::PointerMove {
			x: start.x + dx * t,
			y: start.y,
			pointer,
			mods,
		});
	}
	app.ui.handle_input(InputEvent::PointerUp {
		x: start.x + dx,
		y: start.y,
		button,
		pointer,
		mods,
	});
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::{Markdown, Script};

	#[test]
	fn world_commands_print_back_as_they_parse() {
		for text in [
			"board fixture launch",
			"board new",
			"board view list",
			"board hide-done on",
			"board select parser",
			"board lane 2",
			"board key move_right",
			"board type \"Ship it\"",
			"board commit",
			"board filter \"#ui\"",
			"board fold 1",
			"board menu",
			"board menu lane",
			"board drag 2 0 hold \"Write the parser\"",
			"board drag 1 3 parser",
			"board page parser",
			"board move-sheet",
			"board swipe left Pricing",
			"board swipe Pricing",
			"board chip 1",
			"board write \"- [ ] One\\\\n- [x] Two\"",
			"board wait",
		] {
			let script: Script = text.parse().expect(text);
			assert_eq!(script.to_string(), text);
		}
	}

	#[test]
	fn write_takes_backslash_n_for_newlines() {
		let script: Script = "board write \"a\\\\nb\"".parse().expect("parses");
		assert_eq!(script, Script::Write(Markdown(String::from("a\nb"))));
	}
}
