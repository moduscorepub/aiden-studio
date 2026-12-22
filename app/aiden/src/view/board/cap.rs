//! The `board` capability plugins and built-in views are granted (`cx.cap`,
//! `ui.cap`): every board block's snapshot and shown cards, as the block's
//! model ([`super::model`]) last published them, whether or not a window shows
//! the block. With `board.write` and a user's gesture, `call(op, {pane, …})`
//! changes a block through the unified board operations (`add`, `move`,
//! `check`, `edit`, `notes`, `subtask`, `remove`, `add_lane`, `rename_lane`,
//! `move_lane`, `remove_lane`, `complete_lane`, `template`, `undo`, `redo`),
//! matching the daemon's capability contract on desktop, iOS, and `wasm32`.
//! Pane ids go both ways as Lua ids ([`lua_id`]): a remote host's tagged
//! ids are past what a Luau number holds exactly.

use std::{
	cell::{Cell, RefCell},
	collections::HashMap,
};

use serde_json::{Value as Json, json};
use aiden_board::CardId;
use aiden_thread::Wake;
use aiden_extensions::replica::cap::{Access, Capability, Reply, Signal};

use super::{
	api::{self, ReadRow},
	model::BoardModel,
};
use crate::{
	plugins::ops::{app_id, lua_id},
	view::read::Caps,
};

/// A block's snapshot and bounded read rows as of a model revision.
struct Snapshot {
	revision: u64,
	/// The model's generation: ids are only good within it.
	epoch:    u64,
	snapshot: Json,
	rows:     Vec<ReadRow>,
}

/// An edit a lease asked for, waiting for the window's render pass.
pub(super) struct Edit {
	pub pane:  u64,
	pub op:    String,
	pub args:  Json,
	pub reply: Reply,
}

/// The provider: snapshots by block, refreshed as models move on, and the
/// edits leases asked for.
#[derive(Default)]
pub(crate) struct BoardCap {
	blocks:   RefCell<HashMap<u64, Snapshot>>,
	revision: Cell<u64>,
	signal:   Signal,
	pending:  RefCell<Vec<Edit>>,
	wake:     RefCell<Wake>,
}

impl BoardCap {
	/// Binds the window's wake so capability calls trigger a render pass.
	pub(super) fn set_wake(&self, wake: Wake) {
		*self.wake.borrow_mut() = wake;
	}

	/// Takes `models`' snapshots and shown cards where their revision moved on,
	/// forgets closed blocks; whether anything changed.
	pub(super) fn refresh<'a>(&self, models: impl Iterator<Item = &'a BoardModel>) -> bool {
		let mut blocks = self.blocks.borrow_mut();
		let mut live = Vec::new();
		let mut changed = false;
		for m in models {
			live.push(m.id);
			if blocks.get(&m.id).is_some_and(|s| s.revision == m.revision) {
				continue;
			}
			let has_shown = m.mirror.shown_cards.len() == m.board.lanes.len();
			let rows: Vec<ReadRow> = m
				.board
				.lanes
				.iter()
				.enumerate()
				.filter(|(_, lane)| !m.mirror.folded.contains(&lane.id))
				.flat_map(|(l, lane)| {
					let filter_ids: Option<&Vec<CardId>> = has_shown.then(|| &m.mirror.shown_cards[l]);
					lane
						.cards
						.iter()
						.filter(move |card| filter_ids.is_none_or(|shown| shown.contains(&card.id)))
						.map(move |card| ReadRow {
							id:       card.id.0,
							lane:     lane.id.0,
							title:    lane.title.clone(),
							text:     card.text.clone(),
							done:     card.done(),
							selected: m.mirror.cursor == Some(card.id),
						})
				})
				.collect();
			let mut snapshot = api::snapshot_json(
				&m.board,
				m.epoch,
				m.missing,
				m.history.can_undo(),
				m.history.can_redo(),
			);
			snapshot["revision"] = json!(m.revision);
			blocks.insert(m.id, Snapshot { revision: m.revision, epoch: m.epoch, snapshot, rows });
			changed = true;
		}
		let before = blocks.len();
		blocks.retain(|id, _| live.contains(id));
		changed |= blocks.len() != before;
		if changed {
			self.revision.set(self.revision.get() + 1);
		}
		changed
	}

	/// Tells the instances using it to read again.
	pub(super) fn publish(&self, doc: &mut aiden_ui::Document) {
		self.signal.publish(Some(doc));
	}

	/// The edits asked for since the last pass.
	pub(super) fn take_edits(&self) -> Vec<Edit> {
		std::mem::take(&mut self.pending.borrow_mut())
	}

	/// Whether a lease asked for an edit the next pass has to apply.
	pub(super) fn has_edits(&self) -> bool {
		!self.pending.borrow().is_empty()
	}
}

/// The board block `args.pane` names, a Lua id ([`app_id`]).
fn pane(args: &Json) -> Option<u64> {
	args.get("pane").and_then(Json::as_i64).map(app_id)
}

/// Whether `cx` may reach board block `pane`: its own connection's.
fn reach(cx: &Access, pane: u64) -> Result<(), String> {
	cx.same_host(u64::from(crate::session::hosts::host_of(pane)))
}

impl Capability for BoardCap {
	/// `blocks`: the board blocks on the caller's connection and their
	/// revisions. `read {pane, from?, rows?, chars?}`: a page of a block's
	/// shown cards. `snapshot {pane}`: full raw board snapshot for `board.luau`.
	fn request(&self, cx: &Access, op: &str, args: &Json) -> Result<Json, String> {
		let blocks = self.blocks.borrow();
		match op {
			"blocks" => {
				let mut list: Vec<_> = blocks
					.iter()
					.filter(|(id, _)| reach(cx, **id).is_ok())
					.map(|(id, s)| (*id, s.revision))
					.collect();
				list.sort_unstable();
				Ok(Json::Array(
					list
						.into_iter()
						.map(|(pane, revision)| json!({ "pane": lua_id(pane), "revision": revision }))
						.collect(),
				))
			},
			"read" => {
				let pane = pane(args).ok_or("read takes a board block's pane id")?;
				reach(cx, pane)?;
				let block = blocks.get(&pane).ok_or("no such board block")?;
				Ok(api::read_rows_json(&block.rows, block.revision, block.epoch, &Caps::clamp(args)))
			},
			"snapshot" => {
				let pane = pane(args).ok_or("snapshot takes a board block's pane id")?;
				reach(cx, pane)?;
				let block = blocks.get(&pane).ok_or("no such board block")?;
				Ok(block.snapshot.clone())
			},
			_ => Err(format!("unknown request: {op}")),
		}
	}

	/// `read` or a typed edit of block `args.pane`: `board.write`, a gesture,
	/// the caller's own connection and a block it can read.
	fn call(&self, cx: &Access, op: &str, args: &Json, reply: Reply) {
		if op == "read" {
			reply.settle(self.request(cx, "read", args));
			return;
		}
		let checked = (|| {
			if !api::EDITS.contains(&op) {
				return Err(format!("unknown call: {op}"));
			}
			cx.write("board")?;
			let pane = pane(args).ok_or("name a board block's pane")?;
			reach(cx, pane)?;
			if !self.blocks.borrow().contains_key(&pane) {
				return Err("no such board block".to_owned());
			}
			Ok(pane)
		})();
		match checked {
			Ok(pane) => {
				self.pending.borrow_mut().push(Edit {
					pane,
					op: op.to_owned(),
					args: args.clone(),
					reply,
				});
				self.wake.borrow().wake();
			},
			Err(error) => reply.settle(Err(error)),
		}
	}

	fn revision(&self) -> u64 {
		self.revision.get()
	}

	fn signal(&self) -> &Signal {
		&self.signal
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::session::board::BoardBlock;

	#[test]
	fn board_capability_pages_shown_cards_without_folded_or_hidden_ones() {
		let mut m = BoardModel::ready("## A\n- [ ] One\n- [x] Done\n## B\n- [ ] Two\n");
		let one = m.board.lanes[0].cards[0].id;
		let two = m.board.lanes[1].cards[0].id;
		m.mirror.shown_cards = vec![vec![one], vec![two]];
		let block = BoardBlock { hide_done: true, ..BoardBlock::new("t.md".into()) };
		m.refresh(&block, false);
		let cap = BoardCap::default();
		let cx = Access::new("", "", 0, None, Vec::new());
		assert!(cap.refresh(std::iter::once(&m)));
		assert!(!cap.refresh(std::iter::once(&m)), "same revision, nothing new");
		let page = cap.request(&cx, "read", &json!({ "pane": m.id })).unwrap();
		let texts: Vec<&str> = page["rows"]
			.as_array()
			.unwrap()
			.iter()
			.map(|r| r["text"].as_str().unwrap())
			.collect();
		assert_eq!(texts, ["One", "Two"]);
		let b = m.board.lanes[1].id;
		m.mirror.folded.insert(b);
		m.touch();
		m.refresh(&block, false);
		assert!(cap.refresh(std::iter::once(&m)));
		assert_eq!(cap.request(&cx, "read", &json!({ "pane": m.id })).unwrap()["total"], json!(1));
		assert!(cap.refresh(std::iter::empty()), "a closed block goes");
		assert!(cap.request(&cx, "read", &json!({ "pane": m.id })).is_err());
	}

	#[test]
	fn board_writes_need_the_write_scope_a_gesture_and_the_same_connection() {
		let mut m = BoardModel::ready("## A\n- [ ] One\n");
		m.refresh(&BoardBlock::new("t.md".into()), false);
		let cap = BoardCap::default();
		cap.refresh(std::iter::once(&m));
		let inbox: aiden_extensions::replica::cap::Inbox = Default::default();
		let check = json!({ "pane": m.id, "generation": m.epoch, "card": 1, "done": true });
		let call =
			|cx: &Access, op: &str, ticket: u64| cap.call(cx, op, &check, Reply::new(ticket, &inbox));
		let read_only = Access::new("p", "main", 0, None, vec!["board".into()]);
		call(&read_only, "check", 1);
		let writer = Access::new("p", "main", 0, None, vec!["board".into(), "board.write".into()]);
		call(&writer, "check", 2);
		let remote = Access::new("p", "main", 1, None, vec!["board".into(), "board.write".into()]);
		assert!(
			cap.request(&remote, "read", &json!({ "pane": m.id }))
				.is_err(),
			"another connection's board"
		);
		assert_eq!(cap.request(&remote, "blocks", &Json::Null).unwrap(), json!([]));
		let refused: Vec<u64> = inbox
			.borrow()
			.iter()
			.filter(|(_, r)| r.is_err())
			.map(|(t, _)| *t)
			.collect();
		assert_eq!(refused, [1, 2], "no write scope, then no gesture");
		assert!(cap.take_edits().is_empty());
		writer.during_gesture(|| call(&writer, "check", 3));
		remote.during_gesture(|| call(&remote, "check", 4));
		let edits = cap.take_edits();
		assert_eq!(
			edits
				.iter()
				.map(|e| (e.pane, e.op.as_str()))
				.collect::<Vec<_>>(),
			[(m.id, "check")]
		);
		writer.revoke();
		writer.during_gesture(|| call(&writer, "check", 5));
		assert!(cap.take_edits().is_empty(), "a revoked lease writes nothing");
		let refused: Vec<u64> = inbox
			.borrow()
			.iter()
			.filter(|(_, r)| r.is_err())
			.map(|(t, _)| *t)
			.collect();
		assert_eq!(refused, [1, 2, 4, 5]);
	}
}
