//! Atoms: labels a host marks in a code view's text (an attachment's
//! `📷 #1` in a chat draft), each occurrence edited and drawn as one token.
//!
//! The host names the labels ([`CodeView::set_atoms`]); every occurrence of
//! one in the text is an atom, found with the rope's literal matcher when
//! they are set and then only around each edit: occurrences map through
//! the change, one whose text no longer equals its label stops being an
//! atom, and a label typed or pasted becomes one. Where two labels overlap
//! (`📷 #1` inside `📷 #10`) the earlier start wins, then the longer label.
//!
//! An atom is atomic for editing and the caret:
//!
//! - Carets and selection ends never rest inside one: a caret landing inside
//!   goes to the edge on the far side of where it came from (a step from one
//!   edge crosses the atom), else to the nearer edge; a selection end inside
//!   one moves outward, so a drag over part of an atom covers it whole.
//! - Find selects an atom whole: a match inside a label selects the label (find
//!   marks still show the match itself). Replace All edits the text literally;
//!   a label it changes stops being an atom.
//! - Deleting, typing over or pasting over part of an atom takes all of it.
//! - While an IME composition is open nothing snaps or widens: the caret lives
//!   inside the composition.
//!
//! Atoms paint as pills behind their text in a tone per [`AtomKind`]
//! ([`super::paint`]); the pointer resting on one is reported to the host
//! ([`crate::CodeAction::AtomHover`]). A view without atoms pays nothing.

use std::ops::Range;

use aiden_textbuf::{
	Bias, ChangeSet, Rope, Selection, Selections,
	search::{Matcher, Query},
};

use crate::{CodeView, Document, host::AtomHover};

/// Occurrences found at most (as find's marks are capped).
const CAP: usize = 4096;

/// An atom's kind: its pill's tone, and what a host previews for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AtomKind {
	/// A picture (`--ed-atom-image`).
	Image,
	/// A video (`--ed-atom-video`).
	Video,
	/// Pasted text or a file (`--ed-atom-text`).
	Text,
	/// An audio clip (`--ed-atom-audio`).
	Audio,
}

impl AtomKind {
	/// Its paint code in [`super::paint::Row::atoms`].
	pub const fn code(self) -> u8 {
		match self {
			Self::Image => 0,
			Self::Video => 1,
			Self::Text => 2,
			Self::Audio => 3,
		}
	}
}

/// A label the host marks: every occurrence of `label` in the text is one
/// atom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
	/// The exact text of each occurrence.
	pub label: String,
	/// Its kind.
	pub kind:  AtomKind,
}

/// One occurrence of an atom's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
	/// Document bytes it covers.
	pub range: Range<usize>,
	/// Its atom in [`Atoms::list`].
	pub atom:  usize,
}

/// A view's atoms and their occurrences.
#[derive(Debug, Default)]
pub struct Atoms {
	/// The atoms as set (empty labels left out).
	pub list:  Vec<Atom>,
	/// A literal matcher per atom.
	finders:   Vec<Matcher>,
	/// The occurrences: sorted by start, disjoint.
	pub found: Vec<Found>,
	/// Ranges of the text edits touched since the last
	/// [`Atoms::settle`], in the current text's bytes.
	dirty:     Vec<Range<usize>>,
	/// The longest label's length in bytes.
	longest:   usize,
	/// The occurrence under the pointer, as last reported to the host.
	pub hover: Option<Range<usize>>,
}

impl Atoms {
	/// Replaces the atoms and finds every occurrence in `text`.
	pub fn set(&mut self, list: Vec<Atom>, text: &Rope) {
		let mut list = list;
		list.retain(|a| !a.label.is_empty());
		self.finders = list
			.iter()
			.filter_map(|a| {
				let query = Query { pattern: a.label.clone(), case: true, ..Query::default() };
				Matcher::new(&query).ok()
			})
			.collect();
		self.longest = list.iter().map(|a| a.label.len()).max().unwrap_or(0);
		self.list = list;
		self.found.clear();
		self.dirty.clear();
		self.hover = None;
		if !self.list.is_empty() {
			self.dirty.push(0..text.len());
			self.settle(text);
		}
	}

	/// Whether no atom is set.
	pub const fn is_empty(&self) -> bool {
		self.list.is_empty()
	}

	/// Maps the occurrences through an edit and notes where it changed the
	/// text ([`Atoms::settle`] checks those places against the text after
	/// every change).
	pub fn map(&mut self, changes: &ChangeSet) {
		if self.list.is_empty() || changes.is_empty() {
			return;
		}
		let (mut starts, mut ends) = (changes.mapper(), changes.mapper());
		for f in &mut self.found {
			let start = starts.map(f.range.start, Bias::After);
			let end = ends.map(f.range.end, Bias::Before).max(start);
			f.range = start..end;
		}
		for r in &mut self.dirty {
			let start = changes.map(r.start, Bias::Before);
			let end = changes.map(r.end, Bias::After).max(start);
			*r = start..end;
		}
		let mut delta = 0isize;
		for e in changes.edits() {
			let start = e.range.start.wrapping_add_signed(delta);
			self.dirty.push(start..start + e.text.len());
			delta += e.text.len() as isize - e.range.len() as isize;
		}
	}

	/// Bytes `range` were appended at the text's old end (a loaded chunk).
	pub fn appended(&mut self, range: Range<usize>) {
		if !self.list.is_empty() {
			self.dirty.push(range);
		}
	}

	/// Starts over on new text: every occurrence is found again at the next
	/// [`Atoms::settle`].
	pub fn rescan(&mut self, len: usize) {
		if self.list.is_empty() {
			return;
		}
		self.found.clear();
		self.dirty.clear();
		self.dirty.push(0..len);
	}

	/// After edits: drops occurrences whose text no longer equals their
	/// label and finds labels around the edited places.
	pub fn settle(&mut self, text: &Rope) {
		if self.dirty.is_empty() {
			return;
		}
		let len = text.len();
		let list = &self.list;
		self.found.retain(|f| {
			f.range.end <= len
				&& f.range.len() == list[f.atom].label.len()
				&& equals(text, f.range.clone(), &list[f.atom].label)
		});
		let reach = self.longest.saturating_sub(1);
		let mut dirty = std::mem::take(&mut self.dirty);
		for r in &mut dirty {
			r.start = text.floor_char(r.start.min(len).saturating_sub(reach));
			r.end = text.ceil_char(r.end.saturating_add(reach).min(len));
		}
		dirty.sort_by_key(|r| r.start);
		let mut merged: Vec<Range<usize>> = Vec::with_capacity(dirty.len());
		for r in dirty {
			match merged.last_mut() {
				Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
				_ => merged.push(r),
			}
		}
		let mut fresh = Vec::new();
		for window in &merged {
			for (atom, finder) in self.finders.iter().enumerate() {
				for range in finder.matches(text, window.clone()) {
					if fresh.len() >= CAP {
						break;
					}
					fresh.push(Found { range, atom });
				}
			}
		}
		if !fresh.is_empty() {
			self.found.append(&mut fresh);
			self.found.sort_by(|a, b| {
				a.range
					.start
					.cmp(&b.range.start)
					.then(b.range.end.cmp(&a.range.end))
			});
			// Labels are never empty: the first occurrence always stays.
			let mut end = 0;
			self.found.retain(|f| {
				let keep = f.range.start >= end;
				if keep {
					end = f.range.end;
				}
				keep
			});
			self.found.truncate(CAP);
		}
		// Keep the buffer for the next edit.
		merged.clear();
		self.dirty = merged;
	}

	/// The occurrence `at` falls strictly inside of (a caret there would
	/// split it).
	pub fn inside(&self, at: usize) -> Option<Range<usize>> {
		let i = self.found.partition_point(|f| f.range.end <= at);
		self
			.found
			.get(i)
			.filter(|f| f.range.start < at)
			.map(|f| f.range.clone())
	}

	/// The occurrence covering the character at byte `at` (the pointer).
	pub fn under(&self, at: usize) -> Option<&Found> {
		let i = self.found.partition_point(|f| f.range.end <= at);
		self.found.get(i).filter(|f| f.range.start <= at)
	}

	/// `r` widened to cover every atom it reaches into (an edit takes an
	/// atom whole); an empty `r` stays.
	pub fn widen(&self, r: Range<usize>) -> Range<usize> {
		if r.is_empty() {
			return r;
		}
		let start = self.inside(r.start).map_or(r.start, |a| a.start);
		let end = self.inside(r.end).map_or(r.end, |a| a.end);
		start..end
	}

	/// `at`, or the nearer edge of the atom it falls inside (the start on a
	/// tie).
	pub fn outside(&self, at: usize) -> usize {
		match self.inside(at) {
			Some(a) if a.end - at < at - a.start => a.end,
			Some(a) => a.start,
			None => at,
		}
	}

	/// `sels` with no end inside an atom (see the module docs); `prev` are
	/// the selections they replace, telling which way each moved (used
	/// when there are as many).
	pub fn snap(&self, sels: &Selections, prev: Option<&Selections>) -> Selections {
		let mut out = sels.clone();
		if self.found.is_empty() {
			return out;
		}
		let prev = prev
			.filter(|p| p.len() == sels.len())
			.map(Selections::as_slice);
		let mut i = 0;
		out.transform(|s| {
			let old = prev.and_then(|p| p.get(i)).map(|o| o.head);
			i += 1;
			self.snap_one(s, old)
		});
		out
	}

	/// One selection snapped out of the atoms; `old` is where its head
	/// was.
	fn snap_one(&self, s: Selection, old: Option<usize>) -> Selection {
		let head_in = self.inside(s.head);
		let anchor_in = self.inside(s.anchor);
		if head_in.is_none() && anchor_in.is_none() {
			return s;
		}
		// A head stepping off an edge crosses the atom.
		let crossed = |a: &Range<usize>| match old {
			Some(h) if h == a.start => Some(a.end),
			Some(h) if h == a.end => Some(a.start),
			_ => None,
		};
		if s.is_empty() {
			let Some(a) = head_in else {
				return s;
			};
			let at = crossed(&a).unwrap_or_else(|| self.outside(s.head));
			return Selection { anchor: at, head: at, goal: s.goal };
		}
		let forward = s.head > s.anchor;
		if let (Some(a), Some(h)) = (&anchor_in, &head_in)
			&& a == h
		{
			let (anchor, head) = if forward {
				(a.start, a.end)
			} else {
				(a.end, a.start)
			};
			return Selection { anchor, head, goal: s.goal };
		}
		let anchor = anchor_in.map_or(s.anchor, |a| if forward { a.start } else { a.end });
		let head =
			head_in.map_or(s.head, |a| crossed(&a).unwrap_or(if forward { a.end } else { a.start }));
		Selection { anchor, head, goal: s.goal }
	}
}

/// A change of the atom under the pointer, for the host
/// ([`crate::CodeAction::AtomHover`]): the one now (`None`: none).
pub struct Hovered(pub Option<AtomHover>);

/// Whether `range` of `text` reads `label`, without copying it.
fn equals(text: &Rope, range: Range<usize>, label: &str) -> bool {
	let mut rest = label.as_bytes();
	for chunk in text.chunks_in(range) {
		let Some(tail) = rest.strip_prefix(chunk.as_bytes()) else {
			return false;
		};
		rest = tail;
	}
	rest.is_empty()
}

impl CodeView {
	/// Replaces the view's atoms (empty clears them): every occurrence of
	/// each label edits and draws as one token, and the host hears when
	/// the pointer rests on one ([`crate::CodeAction::AtomHover`]). They
	/// follow later edits until the next call.
	pub fn set_atoms(&mut self, ui: &mut aiden_ui::Document, doc: &Document, atoms: Vec<Atom>) {
		self.catch_up(doc);
		self.atoms.set(atoms, &doc.text);
		self.snap_selections(None);
		self.layout(ui, doc);
	}

	/// The atoms set ([`Self::set_atoms`]).
	pub fn atoms(&self) -> &[Atom] {
		&self.atoms.list
	}

	/// Every atom occurrence in the text now (document bytes), in order.
	pub fn atom_ranges(&self) -> impl Iterator<Item = (Range<usize>, &Atom)> {
		self
			.atoms
			.found
			.iter()
			.map(|f| (f.range.clone(), &self.atoms.list[f.atom]))
	}

	/// Snaps the selections out of the atoms (`prev`: the selections they
	/// replace); nothing while an IME composition is open.
	pub(crate) fn snap_selections(&mut self, prev: Option<&Selections>) {
		if self.atoms.found.is_empty() || self.input.preedit.is_some() {
			return;
		}
		self.sels = self.atoms.snap(&self.sels, prev);
	}

	/// The atoms an edit widens through, unless there are none or an IME
	/// composition is open.
	pub(crate) fn edit_atoms(&self) -> Option<&Atoms> {
		(!self.atoms.found.is_empty() && self.input.preedit.is_none()).then_some(&self.atoms)
	}

	/// The pointer at viewport (`x`, `y`) (`None`: it left): the atom under
	/// it, when that changed since the last report.
	pub(crate) fn hover_atom(
		&mut self,
		ui: &mut aiden_ui::Document,
		doc: &Document,
		at: Option<(f32, f32)>,
	) -> Option<Hovered> {
		if self.atoms.found.is_empty() && self.atoms.hover.is_none() {
			return None;
		}
		let over = at
			.and_then(|(x, y)| self.hit_at(ui, doc, x, y))
			.and_then(|(_, row, col)| {
				let cell = self.text.map.hit(&doc.text, row, col.floor());
				self.atoms.under(cell).cloned()
			});
		let range = over.as_ref().map(|f| f.range.clone());
		if range == self.atoms.hover {
			return None;
		}
		self.atoms.hover = range;
		let Some(f) = over else {
			return Some(Hovered(None));
		};
		let atom = &self.atoms.list[f.atom];
		let (label, kind) = (atom.label.clone(), atom.kind);
		let rect = self.range_box(ui, doc, f.range)?;
		Some(Hovered(Some(AtomHover { label, kind, rect })))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn atoms(text: &Rope, labels: &[&str]) -> Atoms {
		let mut a = Atoms::default();
		let list = labels
			.iter()
			.map(|l| Atom { label: (*l).to_owned(), kind: AtomKind::Image })
			.collect();
		a.set(list, text);
		a
	}

	fn ranges(a: &Atoms) -> Vec<Range<usize>> {
		a.found.iter().map(|f| f.range.clone()).collect()
	}

	#[test]
	fn atom_every_occurrence_is_found_and_the_earlier_longer_wins() {
		let text = Rope::from("a #1 b #10 #1");
		let a = atoms(&text, &["#1", "#10"]);
		assert_eq!(ranges(&a), [2..4, 7..10, 11..13]);
		assert_eq!(a.found[1].atom, 1);
	}

	#[test]
	fn atom_follows_edits_and_a_split_label_stops_being_one() {
		let mut text = Rope::from("x #1 y");
		let mut a = atoms(&text, &["#1"]);
		let cs = ChangeSet::insert(text.len(), 0, "ab");
		cs.apply(&mut text);
		a.map(&cs);
		a.settle(&text);
		assert_eq!(ranges(&a), vec![4..6]);
		let cs = ChangeSet::insert(text.len(), 5, "z");
		cs.apply(&mut text);
		a.map(&cs);
		a.settle(&text);
		assert!(a.found.is_empty(), "{:?}", a.found);
		// Deleting the split joins the label again.
		let cs = ChangeSet::delete(text.len(), 5..6);
		cs.apply(&mut text);
		a.map(&cs);
		a.settle(&text);
		assert_eq!(ranges(&a), vec![4..6]);
	}

	#[test]
	fn atom_widen_and_outside() {
		let text = Rope::from("ab📷 #1cd");
		let a = atoms(&text, &["📷 #1"]);
		assert_eq!(ranges(&a), vec![2..9]);
		assert_eq!(a.widen(1..3), 1..9);
		assert_eq!(a.widen(8..9), 2..9);
		assert_eq!(a.widen(2..9), 2..9);
		assert_eq!(a.outside(3), 2);
		assert_eq!(a.outside(8), 9);
		assert_eq!(a.outside(2), 2);
	}
}
