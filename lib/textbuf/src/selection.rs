//! Selections: carets and ranges in byte offsets, kept sorted and merged.
//!
//! One caret is the common case, so [`Selections`] stores inline up to one
//! and allocates only for multi-cursor. Every constructor and mutation
//! normalizes: sorted by start, overlapping ranges merged, and a caret
//! touching a range (or another caret) merged into it. Two non-empty ranges
//! that only touch stay separate (⌘D on adjacent matches). The primary
//! selection (the one the view follows and IME composes at) survives
//! sorting and merging.

use std::ops::Range;

use smallvec::SmallVec;

use crate::{
	change::{Bias, ChangeSet},
	rope::Rope,
};

/// Whether `next` (starting at or after `cur`) merges into `cur`: they
/// overlap, or touch with a caret on either side.
const fn joins(cur: &Selection, next: &Selection) -> bool {
	let (end, start) = (cur.end(), next.start());
	start < end || (start == end && (cur.is_empty() || next.is_empty()))
}

/// A caret (`anchor == head`) or a range from `anchor` to `head`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
	/// The fixed end (where the drag started).
	pub anchor: usize,
	/// The moving end (the caret).
	pub head:   usize,
	/// Display column vertical motion aims for.
	pub goal:   Option<u32>,
}

impl Selection {
	/// A range from `anchor` to `head`.
	#[must_use]
	pub const fn new(anchor: usize, head: usize) -> Self {
		Self { anchor, head, goal: None }
	}

	/// A caret at `at`.
	#[must_use]
	pub const fn caret(at: usize) -> Self {
		Self::new(at, at)
	}

	/// The smaller end.
	#[must_use]
	pub const fn start(&self) -> usize {
		if self.anchor < self.head {
			self.anchor
		} else {
			self.head
		}
	}

	/// The larger end.
	#[must_use]
	pub const fn end(&self) -> usize {
		if self.anchor > self.head {
			self.anchor
		} else {
			self.head
		}
	}

	/// `start()..end()`.
	#[must_use]
	pub const fn range(&self) -> Range<usize> {
		self.start()..self.end()
	}

	/// Whether this is a caret.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.anchor == self.head
	}

	/// Whether the head is before the anchor.
	#[must_use]
	pub const fn is_backward(&self) -> bool {
		self.head < self.anchor
	}

	/// The same direction over `start..end`.
	#[must_use]
	pub const fn with_range(self, start: usize, end: usize) -> Self {
		if self.is_backward() {
			Self { anchor: end, head: start, goal: self.goal }
		} else {
			Self { anchor: start, head: end, goal: self.goal }
		}
	}
}

/// One or more selections, sorted and merged, with a primary.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Selections {
	/// Sorted by start, disjoint.
	ranges:  SmallVec<[Selection; 1]>,
	/// Index of the primary selection.
	primary: usize,
}

impl Default for Selections {
	fn default() -> Self {
		Self::caret(0)
	}
}

impl Selections {
	/// One selection.
	#[must_use]
	pub fn single(sel: Selection) -> Self {
		Self { ranges: smallvec::smallvec![sel], primary: 0 }
	}

	/// One caret at `at`.
	#[must_use]
	pub fn caret(at: usize) -> Self {
		Self::single(Selection::caret(at))
	}

	/// Selections from `sels` (at least one) with `sels[primary]` primary,
	/// normalized.
	///
	/// # Panics
	///
	/// When `sels` is empty or `primary` is out of range.
	#[must_use]
	pub fn new(sels: impl IntoIterator<Item = Selection>, primary: usize) -> Self {
		let ranges: SmallVec<[Selection; 1]> = sels.into_iter().collect();
		assert!(primary < ranges.len(), "primary {primary} out of {} selections", ranges.len());
		let mut out = Self { ranges, primary };
		out.normalize();
		out
	}

	/// The selections, sorted by start.
	#[must_use]
	pub fn as_slice(&self) -> &[Selection] {
		&self.ranges
	}

	/// Iterates in order.
	pub fn iter(&self) -> std::slice::Iter<'_, Selection> {
		self.ranges.iter()
	}

	/// Number of selections (≥ 1).
	#[must_use]
	pub fn len(&self) -> usize {
		self.ranges.len()
	}

	/// Always false: there is at least one selection.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		false
	}

	/// The primary selection.
	#[must_use]
	pub fn primary(&self) -> Selection {
		self.ranges[self.primary]
	}

	/// Index of the primary selection in [`Selections::as_slice`].
	#[must_use]
	pub const fn primary_index(&self) -> usize {
		self.primary
	}

	/// Adds `sel` and makes it primary.
	pub fn push(&mut self, sel: Selection) {
		self.ranges.push(sel);
		self.primary = self.ranges.len() - 1;
		self.normalize();
	}

	/// Keeps only the primary selection.
	pub fn collapse_to_primary(&mut self) {
		let p = self.primary();
		self.ranges.clear();
		self.ranges.push(p);
		self.primary = 0;
	}

	/// Replaces every selection by `f(sel)` and normalizes.
	pub fn transform(&mut self, mut f: impl FnMut(Selection) -> Selection) {
		for s in &mut self.ranges {
			*s = f(*s);
		}
		self.normalize();
	}

	/// Whether both hold the same ranges and directions (goals ignored).
	#[must_use]
	pub fn same_ranges(&self, other: &Self) -> bool {
		self.ranges.len() == other.ranges.len()
			&& self
				.ranges
				.iter()
				.zip(&other.ranges)
				.all(|(a, b)| a.anchor == b.anchor && a.head == b.head)
	}

	/// Maps through `changes` (made against the text these select in): carets
	/// move after text inserted at them, ranges do not grow at their edges.
	pub fn map(&mut self, changes: &ChangeSet) {
		if changes.is_empty() {
			return;
		}
		let (mut starts, mut ends) = (changes.mapper(), changes.mapper());
		for s in &mut self.ranges {
			if s.is_empty() {
				let at = starts.map(s.head, Bias::After);
				*s = Selection { anchor: at, head: at, goal: s.goal };
			} else {
				let start = starts.map(s.start(), Bias::After);
				let end = ends.map(s.end(), Bias::Before).max(start);
				*s = s.with_range(start, end);
			}
		}
		self.normalize();
	}

	/// A mapped copy, see [`Selections::map`].
	#[must_use]
	pub fn mapped(&self, changes: &ChangeSet) -> Self {
		let mut out = self.clone();
		out.map(changes);
		out
	}

	/// Clamps every offset into `text`, down to a char boundary: offsets from
	/// outside (a script, a stale caller) may land inside a character, which
	/// slicing the text there would panic on.
	pub fn clamp(&mut self, text: &Rope) {
		self.transform(|s| Selection {
			anchor: text.floor_char(s.anchor),
			head:   text.floor_char(s.head),
			goal:   s.goal,
		});
	}

	/// Sorts, merges and re-finds the primary.
	fn normalize(&mut self) {
		if self.ranges.len() == 1 {
			self.primary = 0;
			return;
		}
		let primary = self.primary;
		let mut tagged: SmallVec<[(Selection, bool); 4]> = self
			.ranges
			.iter()
			.enumerate()
			.map(|(i, s)| (*s, i == primary))
			.collect();
		tagged.sort_by_key(|(s, _)| (s.start(), s.end()));
		self.ranges.clear();
		self.primary = 0;
		let mut cur: Option<(Selection, bool)> = None;
		for (s, p) in tagged {
			cur = match cur {
				Some((c, cp)) if joins(&c, &s) => {
					Some((c.with_range(c.start(), c.end().max(s.end())), cp || p))
				},
				Some((c, cp)) => {
					if cp {
						self.primary = self.ranges.len();
					}
					self.ranges.push(c);
					Some((s, p))
				},
				None => Some((s, p)),
			};
		}
		if let Some((c, cp)) = cur {
			if cp {
				self.primary = self.ranges.len();
			}
			self.ranges.push(c);
		}
	}
}

impl<'a> IntoIterator for &'a Selections {
	type IntoIter = std::slice::Iter<'a, Selection>;
	type Item = &'a Selection;

	fn into_iter(self) -> Self::IntoIter {
		self.ranges.iter()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn normalizing_sorts_merges_and_keeps_the_primary() {
		let sels = Selections::new(
			[Selection::caret(9), Selection::new(6, 2), Selection::caret(4), Selection::new(9, 12)],
			2,
		);
		assert_eq!(sels.as_slice(), [Selection::new(6, 2), Selection::new(9, 12)]);
		assert_eq!(sels.primary(), Selection::new(6, 2), "the caret merged into the primary's range");
		let touching = Selections::new([Selection::new(0, 2), Selection::new(2, 4)], 1);
		assert_eq!(touching.len(), 2, "touching ranges stay separate");
		assert_eq!(touching.primary_index(), 1);
	}

	#[test]
	fn clamping_lands_on_char_boundaries_within_the_text() {
		let text = Rope::from("aь拿");
		let mut sels = Selections::new([Selection::new(2, 5), Selection::caret(99)], 0);
		sels.clamp(&text);
		assert_eq!(sels.as_slice(), [Selection::new(1, 3), Selection::caret(6)]);
	}

	#[test]
	fn mapping_moves_carets_after_inserts_and_keeps_ranges_tight() {
		let mut sels = Selections::new([Selection::caret(2), Selection::new(5, 8)], 0);
		let mut b = ChangeSet::builder(10);
		b.insert(2, "ab").insert(5, "X").insert(8, "Y");
		sels.map(&b.finish());
		assert_eq!(sels.as_slice(), [Selection::caret(4), Selection::new(8, 11)]);
	}
}
