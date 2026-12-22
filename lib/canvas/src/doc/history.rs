//! Undo and redo of a window's own edits.

use std::collections::{VecDeque, hash_map};

use aiden_hash::{HashMap, HashSet};

use crate::model::{Asset, AssetId, Change, Id, Meta, Op, Shape};

/// The most undo steps kept; older ones fall off.
const DEPTH: usize = 256;

/// The record an op writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Record {
	Shape(Id),
	Asset(AssetId),
	Meta,
}

impl Record {
	const fn of(op: &Op) -> Self {
		match op {
			Op::Put(shape) => Self::Shape(shape.id),
			Op::Remove(id) => Self::Shape(*id),
			Op::PutAsset(asset) => Self::Asset(asset.id),
			Op::RemoveAsset(id) => Self::Asset(*id),
			Op::Meta(_) => Self::Meta,
		}
	}
}

/// One undo step: what it did and what undoes it, one write per record.
///
/// Ops are whole-record writes, so a step that writes a record many times
/// (every pointer move of a drag) needs only its last write to redo and the
/// record's state before the step to undo; a step costs the records it
/// touched, however long the gesture.
#[derive(Clone, Debug, Default)]
struct Step {
	/// The last write per record, in first-write order.
	forward:  Vec<Op>,
	/// Where each record's write sits in `forward`.
	written:  HashMap<Record, usize>,
	/// Per record, the write restoring it as it was before the step, in
	/// first-write order (undo runs them reversed).
	inverse:  Vec<Op>,
	/// The records `inverse` restores.
	restored: HashSet<Record>,
}

impl Step {
	/// Folds in `forward` (applied after everything already in the step)
	/// and its `inverse`.
	fn push(&mut self, forward: Change, inverse: Change) {
		for op in forward.ops {
			match self.written.entry(Record::of(&op)) {
				hash_map::Entry::Occupied(at) => self.forward[*at.get()] = op,
				hash_map::Entry::Vacant(at) => {
					at.insert(self.forward.len());
					self.forward.push(op);
				},
			}
		}
		// An inverse lists its writes last-first: the last one per record
		// restores the state before `forward`; one already restored keeps its
		// earlier state.
		for op in inverse.ops.into_iter().rev() {
			if self.restored.insert(Record::of(&op)) {
				self.inverse.push(op);
			}
		}
	}

	fn forward(&self) -> Change {
		Change { ops: self.forward.clone() }
	}

	fn inverse(&self) -> Change {
		Change { ops: self.inverse.iter().rev().cloned().collect() }
	}
}

/// One undo step as [`History::undoable`] and [`History::redoable`] list
/// it.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a>(&'a Step);

impl<'a> Entry<'a> {
	/// Each record the step wrote, in first-write order.
	#[must_use]
	pub fn writes(self) -> Vec<Write<'a>> {
		let before: HashMap<Record, &Op> = self
			.0
			.inverse
			.iter()
			.map(|op| (Record::of(op), op))
			.collect();
		self
			.0
			.forward
			.iter()
			.filter_map(|after| Write::of(before.get(&Record::of(after))?, after))
			.collect()
	}
}

/// A record an undo step wrote, as it was before the step and after it
/// (`None`: absent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Write<'a> {
	/// A shape.
	Shape(Option<&'a Shape>, Option<&'a Shape>),
	/// An image asset.
	Asset(Option<&'a Asset>, Option<&'a Asset>),
	/// The document settings.
	Meta(&'a Meta, &'a Meta),
}

impl<'a> Write<'a> {
	/// The write from the ops that put a record `before` and `after` the
	/// step; `None` when they are about different kinds of record.
	const fn of(before: &'a Op, after: &'a Op) -> Option<Self> {
		const fn shape(op: &Op) -> Option<&Shape> {
			match op {
				Op::Put(shape) => Some(shape),
				_ => None,
			}
		}
		const fn asset(op: &Op) -> Option<&Asset> {
			match op {
				Op::PutAsset(asset) => Some(asset),
				_ => None,
			}
		}
		Some(match (before, after) {
			(Op::Put(_) | Op::Remove(_), Op::Put(_) | Op::Remove(_)) => {
				Self::Shape(shape(before), shape(after))
			},
			(Op::PutAsset(_) | Op::RemoveAsset(_), Op::PutAsset(_) | Op::RemoveAsset(_)) => {
				Self::Asset(asset(before), asset(after))
			},
			(Op::Meta(before), Op::Meta(after)) => Self::Meta(before, after),
			_ => return None,
		})
	}
}

/// The undo history of local edits.
///
/// Only the changes this window makes enter it ([`History::record`]):
/// changes relayed from other windows or replicas never do, so undo takes
/// back the user's own edits and nobody else's. Recorded changes squash
/// into an open step until [`History::mark`] seals it, so a gesture (a
/// drag, a typing run, a paste) undoes as one step.
///
/// [`History::undo`] and [`History::redo`] return the change to apply; the
/// caller applies it to the document without recording it.
#[derive(Clone, Debug, Default)]
pub struct History {
	done:   VecDeque<Step>,
	undone: Vec<Step>,
	open:   Option<Step>,
}

impl History {
	/// An empty history.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Records a local edit, `forward`, already applied, and the change
	/// `inverse` that undoes it ([`crate::doc::Doc::apply`]'s result). It
	/// joins the open step and makes the undone steps unreachable.
	pub fn record(&mut self, forward: Change, inverse: Change) {
		if forward.is_empty() && inverse.is_empty() {
			return;
		}
		self.undone.clear();
		self.open.get_or_insert_default().push(forward, inverse);
	}

	/// Seals the open step: the next recorded change starts a new one.
	pub fn mark(&mut self) {
		if let Some(step) = self.open.take() {
			self.done.push_back(step);
			if self.done.len() > DEPTH {
				self.done.pop_front();
			}
		}
	}

	/// Takes back the newest step (sealing the open one first) and returns
	/// the change that undoes it; `None` when there is nothing to undo.
	pub fn undo(&mut self) -> Option<Change> {
		self.mark();
		let step = self.done.pop_back()?;
		let inverse = step.inverse();
		self.undone.push(step);
		Some(inverse)
	}

	/// Repeats the newest undone step and returns its change; `None` when
	/// nothing was undone or a change was recorded since.
	pub fn redo(&mut self) -> Option<Change> {
		self.mark();
		let step = self.undone.pop()?;
		let forward = step.forward();
		self.done.push_back(step);
		if self.done.len() > DEPTH {
			self.done.pop_front();
		}
		Some(forward)
	}

	/// Abandons the open step (a cancelled gesture) and returns the change
	/// that takes it back; `None` when no step is open.
	pub fn bail(&mut self) -> Option<Change> {
		self.open.take().map(|step| step.inverse())
	}

	/// The steps [`History::undo`] takes back, newest first (the open one
	/// first of all).
	pub fn undoable(&self) -> impl Iterator<Item = Entry<'_>> {
		self.open.iter().chain(self.done.iter().rev()).map(Entry)
	}

	/// The steps [`History::redo`] repeats, the next one first.
	pub fn redoable(&self) -> impl Iterator<Item = Entry<'_>> {
		self.undone.iter().rev().map(Entry)
	}

	/// Whether [`History::undo`] has something to take back.
	#[must_use]
	pub const fn can_undo(&self) -> bool {
		self.open.is_some() || !self.done.is_empty()
	}

	/// Whether [`History::redo`] has something to repeat.
	#[must_use]
	pub const fn can_redo(&self) -> bool {
		!self.undone.is_empty()
	}

	/// Forgets everything (a document replaced wholesale).
	pub fn clear(&mut self) {
		*self = Self::default();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::{Ids, Kind, Op, Records, Shape, ZIndex};

	fn put(records: &mut Records, history: &mut History, shape: &Shape) {
		let forward = Change::from(Op::Put(shape.clone()));
		let inverse = records.apply(&forward);
		history.record(forward, inverse);
	}

	fn moved(shape: &Shape, x: f64) -> Shape {
		Shape { x, ..shape.clone() }
	}

	#[test]
	fn gestures_undo_and_redo_as_one_step() {
		let mut records = Records::default();
		let mut history = History::new();
		let shape = Shape::new(Ids::new(1).mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &shape);
		history.mark();
		let created = records.clone();
		for x in [1.0, 2.0, 3.0] {
			put(&mut records, &mut history, &moved(&shape, x));
		}
		history.mark();
		let dragged = records.clone();

		records.apply(&history.undo().unwrap());
		assert_eq!(records, created, "the whole drag undoes at once");
		records.apply(&history.undo().unwrap());
		assert!(records.shape(shape.id).is_none());
		assert!(!history.can_undo() && history.undo().is_none());

		records.apply(&history.redo().unwrap());
		records.apply(&history.redo().unwrap());
		assert_eq!(records, dragged);
		assert!(!history.can_redo() && history.redo().is_none());
	}

	#[test]
	fn a_long_gesture_keeps_one_write_per_record() {
		let mut records = Records::default();
		let mut history = History::new();
		let mut ids = Ids::new(5);
		let kept = Shape::new(ids.mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &kept);
		history.mark();
		let before = records.clone();
		// One step: a shape created mid-gesture, then 1000 moves of both.
		let made = Shape::new(ids.mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &made);
		for x in 1..=1000 {
			let x = f64::from(x);
			let forward = Change { ops: vec![Op::Put(moved(&kept, x)), Op::Put(moved(&made, x))] };
			let inverse = records.apply(&forward);
			history.record(forward, inverse);
		}
		history.mark();
		let after = records.clone();

		let undo = history.undo().unwrap();
		assert_eq!(undo.ops.len(), 2, "one restoring write per record");
		records.apply(&undo);
		assert_eq!(records, before, "the made shape is gone, the kept one back");
		let redo = history.redo().unwrap();
		assert_eq!(redo.ops.len(), 2, "one final write per record");
		records.apply(&redo);
		assert_eq!(records, after);
	}

	#[test]
	fn recording_after_undo_drops_redo() {
		let mut records = Records::default();
		let mut history = History::new();
		let shape = Shape::new(Ids::new(2).mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &shape);
		history.mark();
		put(&mut records, &mut history, &moved(&shape, 5.0));
		records.apply(&history.undo().unwrap());
		assert!(history.can_redo());
		put(&mut records, &mut history, &moved(&shape, 9.0));
		assert!(!history.can_redo() && history.redo().is_none());
		records.apply(&history.undo().unwrap());
		assert_eq!(records.shape(shape.id).unwrap().x, 0.0);
	}

	#[test]
	fn bail_takes_back_only_the_open_step() {
		let mut records = Records::default();
		let mut history = History::new();
		let shape = Shape::new(Ids::new(3).mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &shape);
		history.mark();
		let before = records.clone();
		put(&mut records, &mut history, &moved(&shape, 1.0));
		put(&mut records, &mut history, &moved(&shape, 2.0));
		records.apply(&history.bail().unwrap());
		assert_eq!(records, before);
		assert!(history.bail().is_none());
		records.apply(&history.undo().unwrap());
		assert!(records.shape(shape.id).is_none(), "the sealed step is still there");
	}

	#[test]
	fn depth_is_limited() {
		let mut records = Records::default();
		let mut history = History::new();
		let shape = Shape::new(Ids::new(4).mint(), ZIndex::first(), Kind::Group);
		put(&mut records, &mut history, &shape);
		history.mark();
		for i in 1..=DEPTH + 10 {
			put(&mut records, &mut history, &moved(&shape, i as f64));
			history.mark();
		}
		let mut undone = 0;
		while let Some(change) = history.undo() {
			records.apply(&change);
			undone += 1;
		}
		assert_eq!(undone, DEPTH);
		assert_eq!(records.shape(shape.id).unwrap().x, 10.0, "the oldest steps fell off");
		history.clear();
		assert!(!history.can_undo() && !history.can_redo());
	}
}
