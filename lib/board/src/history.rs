//! Undo and redo over whole-board snapshots.

use std::collections::VecDeque;

use crate::Board;

/// How many edits undo reaches back.
const LIMIT: usize = 200;

/// Undo and redo stacks of board snapshots, the oldest dropped past
/// [`LIMIT`].
#[derive(Clone, Debug, Default)]
pub struct History {
	/// Boards before each edit, the latest last.
	undo: VecDeque<Board>,
	/// Boards undone, the latest last.
	redo: Vec<Board>,
}

impl History {
	/// Empty history.
	pub const fn new() -> Self {
		Self { undo: VecDeque::new(), redo: Vec::new() }
	}

	/// Records the board as it was before an edit; redo is lost.
	pub fn record(&mut self, before: Board) {
		self.redo.clear();
		self.push_undo(before);
	}

	/// The board before the last edit, given the board now; `None` with
	/// nothing to undo.
	pub fn undo(&mut self, now: Board) -> Option<Board> {
		let before = self.undo.pop_back()?;
		self.redo.push(now);
		Some(before)
	}

	/// The board the last undo left, given the board now; `None` with
	/// nothing to redo.
	pub fn redo(&mut self, now: Board) -> Option<Board> {
		let after = self.redo.pop()?;
		self.push_undo(now);
		Some(after)
	}

	/// Forgets every edit.
	pub fn clear(&mut self) {
		self.undo.clear();
		self.redo.clear();
	}

	/// Whether there is an edit to undo.
	pub const fn can_undo(&self) -> bool {
		!self.undo.is_empty()
	}

	/// Whether there is an undone edit to redo.
	pub const fn can_redo(&self) -> bool {
		!self.redo.is_empty()
	}

	/// Pushes an undo snapshot, dropping the oldest past the limit.
	fn push_undo(&mut self, board: Board) {
		if self.undo.len() == LIMIT {
			self.undo.pop_front();
		}
		self.undo.push_back(board);
	}
}
