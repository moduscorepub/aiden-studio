//! A block's cell views: kept in model order, with a key index, so a frame
//! walks them next to the cells without looking each one up.

use std::{ops::Range, slice::IterMut};

use aiden_hash::HashMap;
use aiden_ui::{Document, NodeId};

use super::{cells::CellView, model::Model};

/// What a cell's editor marks for the search: its root, the search
/// revision and the current match.
pub type Mark = (NodeId, u64, Option<Range<usize>>);

/// The cells' views in the order of the model they last followed, each
/// with the search marks its editor shows.
#[derive(Default)]
pub struct Views {
	/// The views.
	list:  Vec<CellView>,
	/// `list`'s search marks.
	marks: Vec<Option<Mark>>,
	/// Each view's position in `list`, by cell key.
	at:    HashMap<u32, usize>,
}

impl Views {
	/// The view of the cell keyed `key`.
	pub fn get(&self, key: u32) -> Option<&CellView> {
		self.list.get(*self.at.get(&key)?)
	}

	/// The view of the cell keyed `key`, mutably.
	pub fn get_mut(&mut self, key: u32) -> Option<&mut CellView> {
		let at = *self.at.get(&key)?;
		self.list.get_mut(at)
	}

	/// The views in order.
	pub fn values(&self) -> impl Iterator<Item = &CellView> {
		self.list.iter()
	}

	/// The views with their cell keys, in order.
	pub fn iter(&self) -> impl Iterator<Item = (&u32, &CellView)> {
		self.list.iter().map(|cv| (&cv.key, cv))
	}

	/// The views in order, mutably: they pair with the model's cells one to
	/// one while [`super::NotebookView`] has synced to its revision.
	pub fn ordered_mut(&mut self) -> IterMut<'_, CellView> {
		self.list.iter_mut()
	}

	/// [`Views::ordered_mut`] with each view's search mark.
	pub fn marked_mut(&mut self) -> impl Iterator<Item = (&mut CellView, &mut Option<Mark>)> {
		self.list.iter_mut().zip(self.marks.iter_mut())
	}

	/// Follows `model`'s cells: views of cells gone or rebuilt (a type
	/// change, an undo) are removed, new cells' views mounted in `list`, and
	/// the rest keep their views, now in the model's order.
	pub fn rebuild(&mut self, doc: &mut Document, list: NodeId, block: u64, model: &Model) {
		let mut kept: HashMap<u32, (CellView, Option<Mark>)> = HashMap::default();
		for (cv, mark) in self.list.drain(..).zip(self.marks.drain(..)) {
			if model
				.get(cv.key)
				.is_some_and(|c| c.generation == cv.generation)
			{
				kept.insert(cv.key, (cv, mark));
			}
		}
		let mut fresh: HashMap<u32, CellView> = HashMap::default();
		doc.reconcile_children(
			list,
			model
				.cells
				.iter()
				.map(|cell| (list, (cell.key, cell.generation), cell)),
			|doc, parent, _key, cell| {
				if let Some((cv, _)) = kept.get(&cell.key) {
					return cv.root;
				}
				let cv = CellView::mount_doc(doc, parent, block, cell);
				let root = cv.root;
				fresh.insert(cell.key, cv);
				root
			},
			|_, _, _, _| {},
		);
		self.at.clear();
		for (i, cell) in model.cells.iter().enumerate() {
			let (cv, mark) = kept
				.remove(&cell.key)
				.unwrap_or_else(|| (fresh.remove(&cell.key).expect("mounted cell"), None));
			self.at.insert(cell.key, i);
			self.list.push(cv);
			self.marks.push(mark);
		}
	}
}
