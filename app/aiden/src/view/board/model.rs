//! The board provider: one thin file, history, and capability model per
//! board block, alive while the block is in the session whether or not a
//! window shows it.
//!
//! Filtering, selection, cursor stepping, inline edits, details/notes/subtask
//! formatting, and command routing all live in `board.luau`. This model owns
//! the file binding and watch ([`io`]), the parsed `Board`, its undo history,
//! and a lightweight [`UiMirror`] synced from `board.luau` so synchronous
//! window readers (`applies`, `pane_items`, `copy`, `state`, `read`) and
//! block reopen ([`Retired`]) see current UI state.

use std::{
	cell::RefCell,
	collections::{HashMap, HashSet, VecDeque},
	path::PathBuf,
	rc::Rc,
};

use serde_json::{Map, Value, json};
use aiden_board::{Board, CardId, History, LaneId};
use aiden_textbuf::Rope;
use aiden_thread::Wake;
use aiden_extensions::replica::ServiceSink;

use super::io;
use crate::{
	session::{Pane, board::BoardBlock, hosts::HostId},
	view::{
		Aiden,
		file::{DocHandle, FileRef, SaveState},
	},
};

/// How many closed blocks keep their view state for a reopen.
const RETIRED: usize = 16;

/// Where a block's file stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Phase {
	/// Not read yet.
	Loading,
	/// Read (or missing: the template shows): the cards show.
	Ready,
	/// The file couldn't be read: the reason.
	Failed(String),
}

impl Phase {
	/// Its name in `state`, `read` and the renderer's props.
	pub(super) const fn code(&self) -> &'static str {
		match self {
			Self::Loading => "loading",
			Self::Ready => "ready",
			Self::Failed(_) => "failed",
		}
	}
}

/// UI state mirrored by `board.luau` (`ui.publish.ui(json)`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct UiMirror {
	pub cursor:      Option<CardId>,
	pub lane:        usize,
	pub query:       String,
	pub editing:     Option<String>,
	pub edit_card:   Option<CardId>,
	pub edit_lane:   Option<LaneId>,
	pub edit_at:     Option<usize>,
	pub draft:       Option<String>,
	pub details:     Option<CardId>,
	pub moving:      Option<CardId>,
	pub folded:      HashSet<LaneId>,
	pub onscreen:    Option<LaneId>,
	pub shown_cards: Vec<Vec<CardId>>,
	pub can_undo:    bool,
	pub can_redo:    bool,
}

impl UiMirror {
	/// Updates the mirror from `board.luau`'s `ui` sync JSON.
	pub(super) fn apply_json(&mut self, v: &Value) {
		self.cursor = v.get("cursor").and_then(Value::as_u64).map(CardId);
		self.lane = v
			.get("lane")
			.and_then(Value::as_u64)
			.and_then(|n| usize::try_from(n).ok())
			.unwrap_or(0);
		self.query = v
			.get("filter")
			.and_then(Value::as_str)
			.unwrap_or("")
			.to_owned();
		self.editing = v.get("editing").and_then(Value::as_str).map(str::to_owned);
		self.edit_card = v.get("editCard").and_then(Value::as_u64).map(CardId);
		self.edit_lane = v.get("editLane").and_then(Value::as_u64).map(LaneId);
		self.edit_at = v
			.get("editAt")
			.and_then(Value::as_u64)
			.and_then(|n| usize::try_from(n).ok());
		self.draft = v.get("draft").and_then(Value::as_str).map(str::to_owned);
		self.details = v.get("details").and_then(Value::as_u64).map(CardId);
		self.moving = v.get("moving").and_then(Value::as_u64).map(CardId);
		self.folded = v
			.get("folded")
			.and_then(Value::as_array)
			.map(|arr| arr.iter().filter_map(|x| x.as_u64().map(LaneId)).collect())
			.unwrap_or_default();
		self.onscreen = v.get("onscreen").and_then(Value::as_u64).map(LaneId);
		self.can_undo = v.get("canUndo").and_then(Value::as_bool).unwrap_or(false);
		self.can_redo = v.get("canRedo").and_then(Value::as_bool).unwrap_or(false);
		self.shown_cards = v
			.get("shown")
			.and_then(Value::as_array)
			.map(|lanes| {
				lanes
					.iter()
					.map(|cards| {
						cards
							.as_array()
							.into_iter()
							.flatten()
							.filter_map(|c| c.as_u64().map(CardId))
							.collect()
					})
					.collect()
			})
			.unwrap_or_default();
	}

	/// Serializes the mirror for mounting/remounting `board.luau`. Absent
	/// optional fields are omitted rather than emitted as JSON nulls.
	pub(super) fn to_json(&self) -> Value {
		let mut map = Map::new();
		if let Some(c) = self.cursor {
			map.insert("cursor".into(), json!(c.0));
		}
		map.insert("lane".into(), json!(self.lane));
		if !self.query.is_empty() {
			map.insert("filter".into(), json!(self.query));
		}
		if let Some(edit) = &self.editing {
			map.insert("editing".into(), json!(edit));
		}
		if let Some(c) = self.edit_card {
			map.insert("editCard".into(), json!(c.0));
		}
		if let Some(l) = self.edit_lane {
			map.insert("editLane".into(), json!(l.0));
		}
		if let Some(at) = self.edit_at {
			map.insert("editAt".into(), json!(at));
		}
		if let Some(draft) = &self.draft {
			map.insert("draft".into(), json!(draft));
		}
		if let Some(d) = self.details {
			map.insert("details".into(), json!(d.0));
		}
		if let Some(m) = self.moving {
			map.insert("moving".into(), json!(m.0));
		}
		let folded: Vec<u64> = self.folded.iter().map(|l| l.0).collect();
		if !folded.is_empty() {
			map.insert("folded".into(), json!(folded));
		}
		if let Some(on) = self.onscreen {
			map.insert("onscreen".into(), json!(on.0));
		}
		Value::Object(map)
	}
}

/// One board block's model.
pub(crate) struct BoardModel {
	/// The block.
	pub(crate) id:       u64,
	/// Where the file stands.
	pub(super) phase:    Phase,
	/// The board.
	pub(super) board:    Board,
	/// Its undo and redo.
	pub(super) history:  History,
	/// Invalidates API card and lane references when the file reloads.
	pub(super) epoch:    u64,
	/// The block's file and its document (`None` until bound).
	pub(super) doc:      Option<(FileRef, DocHandle)>,
	/// The text the board was last read from or wrote.
	pub(super) base:     Rope,
	/// The document's version (`DocState::version`) that `base` matches.
	pub(super) seen:     u64,
	/// The file doesn't exist: the template shows and the first change
	/// creates it.
	pub(super) missing:  bool,
	/// The board's last change, waiting for the hub to save it.
	pub(super) unsaved:  Option<io::Unsaved>,
	/// The save state [`io::settle`] last told about.
	pub(super) settled:  SaveState,
	/// Another writer changed the text while an edit was under way: the
	/// board catches up once it ends.
	pub(super) stale:    bool,
	/// Bumped by every change of the board or file state.
	pub(super) rev:      u64,
	/// Published snapshot revision.
	pub(crate) revision: u64,
	/// What [`BoardModel::revision`] was last computed from.
	shown:               Option<(u64, BoardBlock, bool)>,
	/// UI state mirrored by `board.luau`.
	pub(super) mirror:   UiMirror,
	/// A lane chip was tapped: its section scrolls to the top at the next
	/// render.
	pub(super) jump:     Option<LaneId>,
	/// The selection scrolls into view at the next render.
	pub(super) reveal:   bool,
	/// The cards' area takes keyboard focus at the next render.
	pub(super) refocus:  bool,
	/// Shown on the phone shell.
	pub(super) phone:    bool,
}

impl BoardModel {
	/// A read board of `text` for block 1, for tests.
	#[cfg(test)]
	pub(super) fn ready(text: &str) -> Self {
		let mut model = Self::new(1);
		model.board = Board::parse(text);
		model.phase = Phase::Ready;
		model
	}

	fn new(id: u64) -> Self {
		Self {
			id,
			phase: Phase::Loading,
			board: Board::template(),
			history: History::new(),
			epoch: super::api::epoch(),
			doc: None,
			base: Rope::new(),
			seen: 0,
			missing: false,
			unsaved: None,
			settled: SaveState::Idle,
			stale: false,
			rev: 0,
			revision: 0,
			shown: None,
			mirror: UiMirror::default(),
			jump: None,
			reveal: false,
			refocus: false,
			phone: false,
		}
	}

	/// Marks a change of the model or file state.
	pub(super) const fn touch(&mut self) {
		self.rev += 1;
	}

	/// Bumps [`BoardModel::revision`] when the board, block settings, or phone
	/// shell changed. Whether it did.
	pub(super) fn refresh(&mut self, block: &BoardBlock, phone: bool) -> bool {
		if self
			.shown
			.as_ref()
			.is_some_and(|(rev, shown, on)| *rev == self.rev && shown == block && *on == phone)
		{
			return false;
		}
		self.shown = Some((self.rev, block.clone(), phone));
		self.phone = phone;
		self.mirror.lane = self
			.mirror
			.lane
			.min(self.board.lanes.len().saturating_sub(1));
		if self
			.mirror
			.cursor
			.is_some_and(|c| self.board.card(c).is_none())
		{
			self.mirror.cursor = None;
		}
		if self
			.mirror
			.details
			.is_some_and(|c| self.board.card(c).is_none())
		{
			self.mirror.details = None;
		}
		if self
			.mirror
			.moving
			.is_some_and(|c| self.board.card(c).is_none())
		{
			self.mirror.moving = None;
		}
		self.revision += 1;
		true
	}

	/// The view state a reopen of the same file takes back.
	fn retire(self) -> Retired {
		Retired { board: self.board, mirror: self.mirror }
	}
}

/// A closed block's view state, for a block reopened on the same file: the
/// cards keep their ids ([`Board::keep_ids`]), so the selection, details,
/// folded sections, and unfinished draft come back.
pub(super) struct Retired {
	board:  Board,
	mirror: UiMirror,
}

impl Retired {
	/// Gives `model` this state back over the board it just read.
	pub(super) fn restore(self, model: &mut BoardModel) {
		model.board.keep_ids(&self.board);
		let card = |c: Option<CardId>| c.filter(|&c| model.board.card(c).is_some());
		let mut mirror = self.mirror;
		mirror.cursor = card(mirror.cursor);
		mirror.details = card(mirror.details);
		mirror.moving = card(mirror.moving);
		mirror.lane = mirror.lane.min(model.board.lanes.len().saturating_sub(1));
		mirror
			.folded
			.retain(|f| model.board.lanes.iter().any(|l| l.id == *f));
		model.mirror = mirror;
		model.touch();
	}
}

/// Events the renderers sent to the window, applied on its next turn.
pub(super) type Queue = Rc<RefCell<VecDeque<(u64, String, String)>>>;

/// The window's board models and what they share.
#[derive(Default)]
pub(crate) struct Models {
	/// Every board block's model, by block.
	pub(super) blocks:  HashMap<u64, BoardModel>,
	/// Closed blocks' view state, by file, oldest first.
	pub(super) retired: VecDeque<((HostId, PathBuf), Retired)>,
	/// What renderers asked.
	pub(super) queue:   Queue,
	/// Wakes the window for a queued event or capability edit.
	pub(super) wake:    Wake,
	/// The `board` capability over these models.
	cap:                Rc<super::cap::BoardCap>,
	/// It is in the window's capabilities.
	granted:            bool,
}

impl Models {
	/// Block `id`'s model.
	pub(crate) fn get(&self, id: u64) -> Option<&BoardModel> {
		self.blocks.get(&id)
	}

	/// Block `id`'s model, mutably.
	pub(crate) fn get_mut(&mut self, id: u64) -> Option<&mut BoardModel> {
		self.blocks.get_mut(&id)
	}

	/// Every model.
	pub(crate) fn iter(&self) -> impl Iterator<Item = &BoardModel> {
		self.blocks.values()
	}

	/// Ensures the `board` capability is registered and shares our wake handle.
	pub(super) fn ensure_cap(&mut self, capabilities: &mut aiden_extensions::replica::cap::Caps) {
		self.cap.set_wake(self.wake.clone());
		if !self.granted {
			self.granted = true;
			capabilities.grant("board", self.cap.clone());
		}
	}

	/// The view state a closed block on `file` left, taken.
	pub(super) fn take_retired(&mut self, file: &(HostId, PathBuf)) -> Option<Retired> {
		let at = self.retired.iter().position(|(f, _)| f == file)?;
		self.retired.remove(at).map(|(_, r)| r)
	}

	/// A sink a renderer of block `id` sends its events into.
	pub(super) fn sink(&self, id: u64) -> ServiceSink {
		let (queue, wake) = (self.queue.clone(), self.wake.clone());
		Rc::new(move |ev: &aiden_extensions::replica::UiEvent| {
			if ev.key == "board" {
				queue
					.borrow_mut()
					.push_back((id, ev.name.clone(), ev.value.clone()));
				wake.wake();
			}
		})
	}
}

/// Applies `f` to block `id`'s board; when the board changed, the old one goes
/// onto the undo stack and the file is written. Returns `None` before the
/// board is read or when its file takes no change.
pub(super) fn change_result<R>(
	app: &mut Aiden,
	id: u64,
	f: impl FnOnce(&mut Board) -> R,
) -> Option<(R, Result<bool, String>)> {
	let m = app.boards.models.get_mut(id)?;
	if m.phase != Phase::Ready {
		return None;
	}
	let before = m.board.clone();
	let out = f(&mut m.board);
	if m.board == before {
		return Some((out, Ok(false)));
	}
	if !io::writable(app, id) {
		if let Some(m) = app.boards.models.get_mut(id) {
			m.board = before;
		}
		return None;
	}
	if let Some(m) = app.boards.models.get_mut(id) {
		m.history.record(before);
		m.rev += 1;
	}
	Some((out, io::write(app, id)))
}

/// Applies `undo` or `redo` on block `id`'s board, recording the write via
/// [`io::write`].
fn history_op(
	app: &mut Aiden,
	id: u64,
	undo: bool,
	generation: Option<u64>,
) -> Result<Value, String> {
	let m = app
		.boards
		.models
		.get(id)
		.ok_or_else(|| String::from("no such board block"))?;
	if m.phase != Phase::Ready {
		return Err(String::from("board has not loaded"));
	}
	if let Some(g) = generation
		&& g != m.epoch
	{
		return Err(String::from("stale card id; read the board again"));
	}
	if let Some(why) = io::read_only(app, id) {
		return Err(why);
	}
	let m = app.boards.models.get_mut(id).expect("board model");
	let before = m.board.clone();
	let swapped = if undo {
		m.history.undo(before.clone())
	} else {
		m.history.redo(before.clone())
	};
	let Some(next) = swapped else {
		return Ok(json!(false));
	};
	m.board = next;
	m.rev += 1;
	if let Err(err) = io::write(app, id) {
		if let Some(m) = app.boards.models.get_mut(id) {
			m.board = before;
			m.rev += 1;
		}
		return Err(err);
	}
	Ok(json!(true))
}

/// Hands the window's wake to the board models (`Doc::waker`).
pub(crate) fn set_wake(app: &mut Aiden, wake: Wake) {
	app.boards.models.wake = wake.clone();
	app.boards.models.cap.set_wake(wake);
}

/// Whether any board block exists (the provider runs).
pub(super) fn needed(app: &Aiden) -> bool {
	app.session.panes.iter().any(|p| p.board().is_some()) || !app.boards.models.blocks.is_empty()
}

/// The provider's render pass: models for new blocks, retired ones for closed
/// blocks, every model bound to its file and caught up, queued events drained,
/// pending capability writes settled, and snapshot revisions published.
pub(super) fn sync(app: &mut Aiden) {
	let _span = tracing::trace_span!("board_models").entered();
	let ids: Vec<u64> = app
		.session
		.panes
		.iter()
		.filter(|p| p.board().is_some())
		.map(|p| p.id)
		.collect();
	let gone: Vec<u64> = app
		.boards
		.models
		.blocks
		.keys()
		.copied()
		.filter(|id| !ids.contains(id))
		.collect();
	for id in gone {
		retire(app, id);
	}
	for &id in &ids {
		app.boards
			.models
			.blocks
			.entry(id)
			.or_insert_with(|| BoardModel::new(id));
		io::bind(app, id);
		io::follow(app, id);
	}
	drain(app);
	// Edits leases asked for (`board.write`, under a gesture) go through the
	// same operations as `cx.board` (plus `undo`/`redo`), so history and
	// autosave hold.
	let edits = app.boards.models.cap.take_edits();
	let answered = !edits.is_empty();
	for edit in edits {
		let result = if edit.op == "undo" || edit.op == "redo" {
			history_op(
				app,
				edit.pane,
				edit.op == "undo",
				edit.args.get("generation").and_then(Value::as_u64),
			)
		} else {
			super::api::live_by_ids(app, edit.pane, &edit.op, &edit.args)
		};
		edit.reply.settle(result);
	}
	let phone = crate::view::phone::on(app);
	for id in ids {
		let Some(block) = app.session.pane(id).and_then(Pane::board).cloned() else {
			continue;
		};
		if let Some(model) = app.boards.models.get_mut(id) {
			model.refresh(&block, phone);
		}
	}
	let Aiden { boards, capabilities, ui, .. } = app;
	boards.models.ensure_cap(capabilities);
	let cap = boards.models.cap.clone();
	if cap.refresh(boards.models.blocks.values()) || answered {
		cap.publish(ui);
	}
}

/// The provider's wake: queued renderer events, capability edits (applied by
/// the render's [`sync`]), then what the file hubs said. Renders when anything
/// changed.
pub(super) fn poll(app: &mut Aiden) {
	let mut changed = drain(app) | app.boards.models.cap.has_edits();
	let ids: Vec<u64> = app.boards.models.blocks.keys().copied().collect();
	for id in ids {
		changed |= io::follow(app, id) | io::settle(app, id);
	}
	if changed {
		app.render();
	}
}

/// Applies the queued renderer events; whether there were any.
pub(super) fn drain(app: &mut Aiden) -> bool {
	let mut any = false;
	loop {
		let next = app.boards.models.queue.borrow_mut().pop_front();
		let Some((id, op, value)) = next else {
			return any;
		};
		any = true;
		if app.boards.models.blocks.contains_key(&id) {
			let _span = tracing::debug_span!("board_ui_event", id, op = op.as_str()).entered();
			super::handle_ui_event(app, id, &op, &value);
		}
	}
}

/// Block `id` left the session: its document goes, its view state waits for a
/// reopen of the same file.
fn retire(app: &mut Aiden, id: u64) {
	let Some(mut model) = app.boards.models.blocks.remove(&id) else {
		return;
	};
	app.boards
		.models
		.queue
		.borrow_mut()
		.retain(|(block, ..)| *block != id);
	let Some((file, h)) = model.doc.take() else {
		return;
	};
	crate::view::file::close_document(app, h);
	if model.phase != Phase::Ready {
		return;
	}
	let retired = &mut app.boards.models.retired;
	retired.retain(|(f, _)| f.0 != file.host || f.1 != file.path);
	if retired.len() == RETIRED {
		retired.pop_front();
	}
	retired.push_back(((file.host, file.path), model.retire()));
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn board_model_reopen_restores_selection_details_folds_and_draft_by_card_identity() {
		let text = "## A\n- [ ] One\n- [ ] Two\n## B\n- [ ] Three\n";
		let mut closed = BoardModel::ready(text);
		let two = closed.board.lanes[0].cards[1].id;
		let b = closed.board.lanes[1].id;
		closed.mirror.cursor = Some(two);
		closed.mirror.details = Some(two);
		closed.mirror.folded.insert(b);
		closed.mirror.editing = Some(String::from("card"));
		closed.mirror.draft = Some(String::from("Two, half typed"));
		let retired = closed.retire();
		// The file changed while closed: a card went in above.
		let mut reopened =
			BoardModel::ready("## A\n- [ ] Zero\n- [ ] One\n- [ ] Two\n## B\n- [ ] Three\n");
		retired.restore(&mut reopened);
		let (lane, at) = reopened.board.find(two).expect("card kept its identity");
		assert_eq!((lane, at), (0, 2));
		assert_eq!(reopened.mirror.cursor, Some(two));
		assert_eq!(reopened.mirror.details, Some(two));
		assert!(reopened.mirror.folded.contains(&b));
		assert_eq!(reopened.mirror.editing.as_deref(), Some("card"));
		assert_eq!(reopened.mirror.draft.as_deref(), Some("Two, half typed"));
	}
}
