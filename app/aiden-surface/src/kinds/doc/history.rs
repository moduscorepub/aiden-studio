//! Undo and redo of a `doc`'s edits: the text as it was before each change,
//! typing and deleting runs coalesced into one step.

use aiden_textbuf::EditKind;

/// Most steps kept; the oldest go first.
const MAX: usize = 200;
/// A pause longer than this (ms of document time) ends a typing run.
const RUN_MS: f64 = 1000.0;

/// The text and selection (`(anchor, head)` source offsets) of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snap {
	/// The Markdown source.
	pub text: String,
	/// The selection in it.
	pub sel:  (usize, usize),
}

/// A doc's undo and redo stacks.
#[derive(Debug, Default)]
pub struct History {
	/// Steps back, newest last.
	undo: Vec<Snap>,
	/// Steps undone, newest last.
	redo: Vec<Snap>,
	/// The typing run under way: its kind and when it last grew.
	run:  Option<(EditKind, f64)>,
}

impl History {
	/// Records a change made at `now` over `before`: a new step, unless it
	/// continues the typing or deleting run under way (`brk` forbids it).
	/// Whatever was undone is gone.
	pub fn record(&mut self, before: Snap, kind: EditKind, brk: bool, now: f64) {
		let typing = matches!(kind, EditKind::Insert | EditKind::Delete);
		let joins = !brk
			&& typing
			&& self
				.run
				.is_some_and(|(k, at)| k == kind && now - at < RUN_MS);
		if !joins {
			self.undo.push(before);
			if self.undo.len() > MAX {
				self.undo.remove(0);
			}
		}
		self.redo.clear();
		self.run = typing.then_some((kind, now));
	}

	/// The step to go to for an undo (`redo`: a redo) from `current`, which
	/// the opposite stack keeps; `None` when there is none.
	pub fn step(&mut self, redo: bool, current: Snap) -> Option<Snap> {
		let (from, to) = if redo {
			(&mut self.redo, &mut self.undo)
		} else {
			(&mut self.undo, &mut self.redo)
		};
		let snap = from.pop()?;
		to.push(current);
		self.run = None;
		Some(snap)
	}

	/// Ends the typing run under way (the caret moved).
	pub const fn break_run(&mut self) {
		self.run = None;
	}

	/// Forgets every step (the text was replaced from outside).
	pub fn clear(&mut self) {
		self.undo.clear();
		self.redo.clear();
		self.run = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn snap(text: &str) -> Snap {
		Snap { text: text.to_owned(), sel: (0, 0) }
	}

	#[test]
	fn typing_runs_coalesce_until_a_pause() {
		let mut h = History::default();
		h.record(snap(""), EditKind::Insert, false, 0.0);
		h.record(snap("a"), EditKind::Insert, false, 100.0);
		h.record(snap("ab"), EditKind::Insert, false, 2000.0);
		assert_eq!(h.step(false, snap("abc")), Some(snap("ab")));
		assert_eq!(h.step(false, snap("ab")), Some(snap("")));
		assert_eq!(h.step(false, snap("")), None);
		assert_eq!(h.step(true, snap("")), Some(snap("ab")));
	}

	#[test]
	fn a_new_change_drops_the_redo_steps() {
		let mut h = History::default();
		h.record(snap(""), EditKind::Paste, false, 0.0);
		assert_eq!(h.step(false, snap("x")), Some(snap("")));
		h.record(snap(""), EditKind::Insert, false, 10.0);
		assert_eq!(h.step(true, snap("y")), None);
	}
}
